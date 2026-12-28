//! Storage accounting and safe cleanup of disposable gevh scratch artifacts.
//!
//! Inspection walks only known application-data roots and never follows
//! symbolic links or junctions. Cleanup is restricted to direct children of
//! `gevh/tests` and `gevh/runtime`: an artifact must carry gevh's versioned
//! ownership marker and companion lifecycle lock, must not be retained, and
//! its lock must be acquirable before it is considered inactive. The lock is
//! held from validation through deletion, with identity/content revalidation
//! immediately before removal. Directory removal remains path-based after
//! revalidation, narrowing rather than eliminating a non-cooperative
//! same-parent replacement race. Unknown directories, links, retained
//! artifacts, active artifacts and all persistent user data are preserved.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::app_data;
use crate::pty::recording::{file_identity, file_stamp, plain_path_stamp, FileIdentity};
use crate::temp::{
    artifact_marker_contents, TemporaryRoots, ARTIFACT_LOCK, ARTIFACT_MARKER, ARTIFACT_RETAIN,
};

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StorageRoots {
    pub data_root: Option<PathBuf>,
    pub data_root_error: Option<String>,
    pub ai_sessions: Option<PathBuf>,
    pub ai_sessions_error: Option<String>,
    pub terminal_recordings: Option<PathBuf>,
    pub terminal_recordings_error: Option<String>,
    pub temp: TemporaryRoots,
}

impl StorageRoots {
    pub(crate) fn resolve() -> Self {
        Self::resolve_with(env_get, &std::env::temp_dir())
    }

    pub(crate) fn resolve_with(
        get: impl Fn(&str) -> Option<OsString>,
        fallback_temp: &Path,
    ) -> Self {
        let (data_root, terminal_recordings, data_root_error) =
            match app_data::application_data_paths_with(&get) {
                Ok(paths) => (Some(paths.root), Some(paths.terminal_recordings), None),
                Err(error) => (
                    None,
                    None,
                    Some(format!("cannot resolve application data root: {error}")),
                ),
            };
        let (ai_sessions, ai_sessions_error) = match app_data::resolve_home(&get) {
            Some(home) => match crate::pty::sessions_root_for_home(&home) {
                Ok(path) => (Some(path), None),
                Err(error) => (
                    None,
                    Some(format!("cannot resolve AI session recordings: {error}")),
                ),
            },
            None => (
                None,
                Some("cannot resolve a home directory for AI session recordings".into()),
            ),
        };
        let (terminal_recordings, terminal_recordings_error) = match terminal_recordings {
            Some(path) => (Some(path), data_root_error.clone()),
            None => (None, data_root_error.clone()),
        };
        Self {
            data_root,
            data_root_error,
            ai_sessions,
            ai_sessions_error,
            terminal_recordings,
            terminal_recordings_error,
            temp: crate::temp::temporary_roots_with(&get, fallback_temp),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(base: &Path) -> Self {
        let data_root = base.join("data");
        let temp_root = base.join("tmp");
        let gevh_owner = temp_root.join("gevh");
        Self {
            ai_sessions: Some(base.join("sessions")),
            ai_sessions_error: None,
            terminal_recordings: Some(data_root.join("terminal-recordings")),
            terminal_recordings_error: None,
            data_root: Some(data_root),
            data_root_error: None,
            temp: TemporaryRoots {
                gev_owner: temp_root.join("gev"),
                gevh_owner: gevh_owner.clone(),
                tests: gevh_owner.join("tests"),
                runtime: gevh_owner.join("runtime"),
                root: temp_root,
                used_fallback: false,
            },
        }
    }
}

fn env_get(key: &str) -> Option<OsString> {
    std::env::var_os(key)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    pub bytes: u64,
    pub files: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Measured {
    pub path: Option<PathBuf>,
    pub usage: Usage,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CleanupPreview {
    pub candidates: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CleanupReport {
    pub removed: usize,
    pub reclaimed_bytes: u64,
    pub skipped: usize,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StorageReport {
    pub roots: StorageRoots,
    pub data_root: Option<PathBuf>,
    pub data_root_error: Option<String>,
    pub ai_sessions: Measured,
    pub terminal_recordings: Measured,
    pub gev_scratch: Measured,
    pub gevh_scratch: Measured,
    pub retention: Duration,
    pub preview: CleanupPreview,
}

pub(crate) fn scan_storage(roots: &StorageRoots) -> StorageReport {
    let preview = preview_cleanup(roots);
    StorageReport {
        roots: roots.clone(),
        data_root: roots.data_root.clone(),
        data_root_error: roots.data_root_error.clone(),
        ai_sessions: measure_optional(roots.ai_sessions.as_deref(), &roots.ai_sessions_error),
        terminal_recordings: measure_optional(
            roots.terminal_recordings.as_deref(),
            &roots.terminal_recordings_error,
        ),
        gev_scratch: measure_optional(Some(&roots.temp.gev_owner), &None),
        gevh_scratch: measure_optional(Some(&roots.temp.gevh_owner), &None),
        retention: crate::pty::retention::RETENTION_AGE,
        preview,
    }
}

fn measure_optional(path: Option<&Path>, missing_error: &Option<String>) -> Measured {
    let Some(path) = path else {
        return Measured {
            path: None,
            usage: Usage::default(),
            error: Some(
                missing_error
                    .clone()
                    .unwrap_or_else(|| "path is unavailable".into()),
            ),
        };
    };
    let (usage, error) = measure_root(path);
    Measured {
        path: Some(path.to_path_buf()),
        usage,
        error,
    }
}

fn measure_root(root: &Path) -> (Usage, Option<String>) {
    let mut usage = Usage::default();
    let mut first_error = None;
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return (usage, None),
        Err(error) => {
            return (
                usage,
                Some(format!("cannot inspect {}: {error}", root.display())),
            )
        }
    };
    if is_link_metadata(&metadata) {
        return (
            usage,
            Some(format!(
                "{} is a symbolic link or junction; not followed",
                root.display()
            )),
        );
    }
    if !metadata.is_dir() {
        return (
            usage,
            Some(format!("{} is not a directory", root.display())),
        );
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(format!("cannot read {}: {error}", dir.display()));
                }
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    if first_error.is_none() {
                        first_error =
                            Some(format!("cannot read entry in {}: {error}", dir.display()));
                    }
                    continue;
                }
            };
            let path = entry.path();
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(format!("cannot inspect {}: {error}", path.display()));
                    }
                    continue;
                }
            };
            if is_link_metadata(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                stack.push(path);
            } else if metadata.is_file() {
                usage.bytes = usage.bytes.saturating_add(metadata.len());
                usage.files = usage.files.saturating_add(1);
            }
        }
    }
    (usage, first_error)
}

fn is_link_metadata(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn open_directory_handle(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn open_directory_handle(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
fn open_directory_handle(path: &Path) -> io::Result<File> {
    let _ = path;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "directory identity is unavailable on this platform",
    ))
}

fn directory_identity(path: &Path) -> io::Result<FileIdentity> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_link_metadata(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is not a plain directory",
        ));
    }
    let handle = open_directory_handle(path)?;
    let handle_metadata = handle.metadata()?;
    if !handle_metadata.is_dir() || is_link_metadata(&handle_metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is not a plain directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.dev() != handle_metadata.dev() || metadata.ino() != handle_metadata.ino() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path changed while opening",
            ));
        }
    }
    file_identity(&handle)
}

enum ArtifactContents {
    Plain(u64),
    ContainsLink,
    Special,
}

fn is_runtime_endpoint_socket(
    path: &Path,
    root: &Path,
    purpose: &str,
    metadata: &fs::Metadata,
) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        purpose == app_data::TMP_RUNTIME
            && path.parent() == Some(root)
            && path.file_name().and_then(|name| name.to_str()) == Some("terminal.sock")
            && metadata.file_type().is_socket()
    }
    #[cfg(not(unix))]
    {
        let _ = (path, root, purpose, metadata);
        false
    }
}

fn scan_artifact_contents(root: &Path, purpose: &str) -> io::Result<ArtifactContents> {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            if is_link_metadata(&metadata) {
                return Ok(ArtifactContents::ContainsLink);
            }
            if metadata.is_dir() {
                stack.push(path);
            } else if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            } else if is_runtime_endpoint_socket(&path, root, purpose, &metadata) {
                // A private Unix-domain endpoint socket is expected inside a
                // crashed IPC runtime artifact; it has no file content bytes.
            } else {
                return Ok(ArtifactContents::Special);
            }
        }
    }
    Ok(ArtifactContents::Plain(total))
}

struct PreparedArtifact {
    root: PathBuf,
    path: PathBuf,
    purpose: &'static str,
    bytes: u64,
    directory_identity: FileIdentity,
    lock_file: File,
    lock_identity: FileIdentity,
}

enum Inspection {
    Reclaimable(PreparedArtifact),
    Active,
    Retained,
    Skipped,
    Error(String),
}

fn inspect_artifact(root: &Path, path: &Path, purpose: &'static str) -> Inspection {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Inspection::Skipped,
        Err(error) => {
            return Inspection::Error(format!("cannot inspect {}: {error}", path.display()))
        }
    };
    if !metadata.is_dir() || is_link_metadata(&metadata) {
        return Inspection::Skipped;
    }
    let marker_path = path.join(ARTIFACT_MARKER);
    match fs::symlink_metadata(&marker_path) {
        Ok(metadata) if metadata.is_file() && !is_link_metadata(&metadata) => {}
        Ok(_) => return Inspection::Skipped,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Inspection::Skipped,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot inspect marker in {}: {error}",
                path.display()
            ))
        }
    }
    match fs::read_to_string(&marker_path) {
        Ok(text) if text == artifact_marker_contents(purpose) => {}
        Ok(_) => return Inspection::Skipped,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Inspection::Skipped,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot read ownership marker in {}: {error}",
                path.display()
            ))
        }
    }
    let retain_path = path.join(ARTIFACT_RETAIN);
    match fs::symlink_metadata(&retain_path) {
        Ok(metadata) if metadata.is_file() && !is_link_metadata(&metadata) => {
            return Inspection::Retained
        }
        Ok(_) => return Inspection::Skipped,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Inspection::Error(format!(
                "cannot inspect retain sentinel in {}: {error}",
                path.display()
            ))
        }
    }
    let lock_path = path.join(ARTIFACT_LOCK);
    let pre_open_stamp = match plain_path_stamp(&lock_path) {
        Ok(stamp) => stamp,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Inspection::Error(format!(
                "missing lifecycle lock; inactivity cannot be established: {}",
                path.display()
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Inspection::Skipped,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot inspect lifecycle lock in {}: {error}",
                path.display()
            ))
        }
    };
    let lock_file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(false)
        .open(&lock_path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Inspection::Error(format!(
                "{}: lifecycle lock disappeared; inactivity cannot be established",
                path.display()
            ))
        }
        Err(error) => {
            return Inspection::Error(format!(
                "cannot open lifecycle lock in {}: {error}",
                path.display()
            ))
        }
    };
    match lock_file.metadata() {
        Ok(metadata) if metadata.is_file() && !is_link_metadata(&metadata) => {}
        Ok(_) => return Inspection::Skipped,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot inspect opened lifecycle lock in {}: {error}",
                path.display()
            ))
        }
    }
    let handle_stamp = match file_stamp(&lock_file) {
        Ok(stamp) => stamp,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot inspect lifecycle lock handle in {}: {error}",
                path.display()
            ))
        }
    };
    if handle_stamp.identity != pre_open_stamp.identity {
        return Inspection::Error(format!(
            "{}: lifecycle lock was replaced during inspection; preserved",
            path.display()
        ));
    }
    match lock_file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Inspection::Active,
        Err(TryLockError::Error(error)) => {
            return Inspection::Error(format!(
                "{}: cannot establish inactivity: {error}",
                path.display()
            ))
        }
    }
    match plain_path_stamp(&lock_path) {
        Ok(stamp) if stamp.identity == handle_stamp.identity => {}
        Ok(_) => {
            return Inspection::Error(format!(
                "{}: lifecycle lock path was replaced; preserved",
                path.display()
            ))
        }
        Err(error) => {
            return Inspection::Error(format!(
                "cannot revalidate lifecycle lock in {}: {error}",
                path.display()
            ))
        }
    }
    let directory_identity = match directory_identity(path) {
        Ok(identity) => identity,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot verify artifact directory {}: {error}",
                path.display()
            ))
        }
    };
    let bytes = match scan_artifact_contents(path, purpose) {
        Ok(ArtifactContents::Plain(bytes)) => bytes,
        Ok(ArtifactContents::ContainsLink) => return Inspection::Skipped,
        Ok(ArtifactContents::Special) => return Inspection::Skipped,
        Err(error) => {
            return Inspection::Error(format!(
                "cannot inspect artifact contents {}: {error}",
                path.display()
            ))
        }
    };
    Inspection::Reclaimable(PreparedArtifact {
        root: root.to_path_buf(),
        path: path.to_path_buf(),
        purpose,
        bytes,
        directory_identity,
        lock_file,
        lock_identity: handle_stamp.identity,
    })
}

fn purpose_roots(roots: &StorageRoots) -> [(&'static str, &Path); 2] {
    [
        (app_data::TMP_TESTS, roots.temp.tests.as_path()),
        (app_data::TMP_RUNTIME, roots.temp.runtime.as_path()),
    ]
}

fn root_entries(root: &Path, errors: &mut Vec<String>) -> Option<Vec<PathBuf>> {
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            errors.push(format!("cannot inspect {}: {error}", root.display()));
            return None;
        }
    };
    if !metadata.is_dir() || is_link_metadata(&metadata) {
        errors.push(format!(
            "{}: cleanup root is not a plain directory; skipped",
            root.display()
        ));
        return None;
    }
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(format!("cannot read {}: {error}", root.display()));
            return None;
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(error) => errors.push(format!("cannot read entry in {}: {error}", root.display())),
        }
    }
    paths.sort();
    Some(paths)
}

pub(crate) fn preview_cleanup(roots: &StorageRoots) -> CleanupPreview {
    let mut preview = CleanupPreview::default();
    for (purpose, root) in purpose_roots(roots) {
        let Some(entries) = root_entries(root, &mut preview.errors) else {
            continue;
        };
        for path in entries {
            match inspect_artifact(root, &path, purpose) {
                Inspection::Reclaimable(artifact) => {
                    preview.candidates += 1;
                    preview.bytes = preview.bytes.saturating_add(artifact.bytes);
                }
                Inspection::Active | Inspection::Retained | Inspection::Skipped => {
                    preview.skipped += 1;
                }
                Inspection::Error(message) => {
                    preview.skipped += 1;
                    preview.errors.push(message);
                }
            }
        }
    }
    preview
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CleanupCheckpoint {
    BeforeRevalidate,
    BeforeDelete,
}

pub(crate) fn clean_inactive_artifacts(roots: &StorageRoots) -> CleanupReport {
    clean_inactive_artifacts_with(roots, |_, _| {})
}

fn clean_inactive_artifacts_with<F: FnMut(&Path, CleanupCheckpoint)>(
    roots: &StorageRoots,
    mut checkpoint: F,
) -> CleanupReport {
    let mut report = CleanupReport::default();
    for (purpose, root) in purpose_roots(roots) {
        let Some(entries) = root_entries(root, &mut report.errors) else {
            continue;
        };
        for path in entries {
            let Inspection::Reclaimable(artifact) = inspect_artifact(root, &path, purpose) else {
                report.skipped += 1;
                continue;
            };
            checkpoint(&artifact.path, CleanupCheckpoint::BeforeRevalidate);
            if let Err(message) = revalidate_artifact(&artifact) {
                report.skipped += 1;
                report.errors.push(message);
                continue;
            }
            checkpoint(&artifact.path, CleanupCheckpoint::BeforeDelete);
            match fs::remove_dir_all(&artifact.path) {
                Ok(()) => {
                    report.removed += 1;
                    report.reclaimed_bytes = report.reclaimed_bytes.saturating_add(artifact.bytes);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    report.skipped += 1;
                }
                Err(error) => {
                    report.skipped += 1;
                    report.errors.push(format!(
                        "cannot remove {}: {error}",
                        artifact.path.display()
                    ));
                }
            }
            // Keep the lifecycle lock held until after deletion finishes.
            drop(artifact.lock_file);
        }
    }
    report
}

fn revalidate_artifact(artifact: &PreparedArtifact) -> Result<(), String> {
    let path = &artifact.path;
    if path.parent() != Some(artifact.root.as_path()) {
        return Err(format!(
            "{}: artifact escaped its cleanup root; preserved",
            path.display()
        ));
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("{}: cannot revalidate artifact: {error}", path.display()))?;
    if !metadata.is_dir() || is_link_metadata(&metadata) {
        return Err(format!(
            "{}: artifact directory was replaced; preserved",
            path.display()
        ));
    }
    match directory_identity(path) {
        Ok(identity) if identity == artifact.directory_identity => {}
        Ok(_) => {
            return Err(format!(
                "{}: artifact directory was replaced; preserved",
                path.display()
            ))
        }
        Err(error) => {
            return Err(format!(
                "{}: cannot revalidate artifact directory: {error}",
                path.display()
            ))
        }
    }
    let marker_path = path.join(ARTIFACT_MARKER);
    let marker_metadata = fs::symlink_metadata(&marker_path)
        .map_err(|error| format!("{}: cannot revalidate marker: {error}", path.display()))?;
    if !marker_metadata.is_file() || is_link_metadata(&marker_metadata) {
        return Err(format!(
            "{}: ownership marker was replaced; preserved",
            path.display()
        ));
    }
    let marker = fs::read_to_string(&marker_path)
        .map_err(|error| format!("{}: cannot revalidate marker: {error}", path.display()))?;
    if marker != artifact_marker_contents(artifact.purpose) {
        return Err(format!(
            "{}: ownership marker changed; preserved",
            path.display()
        ));
    }
    match fs::symlink_metadata(path.join(ARTIFACT_RETAIN)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(format!(
                "{}: artifact became retained; preserved",
                path.display()
            ))
        }
        Err(error) => {
            return Err(format!(
                "{}: cannot revalidate retain sentinel: {error}",
                path.display()
            ))
        }
    }
    let lock_path = path.join(ARTIFACT_LOCK);
    let lock_stamp = plain_path_stamp(&lock_path).map_err(|error| {
        format!(
            "{}: cannot revalidate lifecycle lock: {error}",
            path.display()
        )
    })?;
    if lock_stamp.identity != artifact.lock_identity {
        return Err(format!(
            "{}: lifecycle lock was replaced; preserved",
            path.display()
        ));
    }
    match scan_artifact_contents(path, artifact.purpose) {
        Ok(ArtifactContents::Plain(bytes)) if bytes == artifact.bytes => {}
        Ok(ArtifactContents::Plain(_)) => {
            return Err(format!(
                "{}: artifact contents changed during cleanup check; preserved",
                path.display()
            ))
        }
        Ok(ArtifactContents::ContainsLink) => {
            return Err(format!(
                "{}: artifact now contains a symbolic link or junction; preserved",
                path.display()
            ))
        }
        Ok(ArtifactContents::Special) => {
            return Err(format!(
                "{}: artifact now contains a special file; preserved",
                path.display()
            ))
        }
        Err(error) => {
            return Err(format!(
                "{}: cannot revalidate artifact contents: {error}",
                path.display()
            ))
        }
    }
    Ok(())
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub(crate) fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 86_400 && seconds.is_multiple_of(86_400) {
        let days = seconds / 86_400;
        return format!("{days} day{}", if days == 1 { "" } else { "s" });
    }
    if seconds >= 3_600 && seconds.is_multiple_of(3_600) {
        let hours = seconds / 3_600;
        return format!("{hours} hour{}", if hours == 1 { "" } else { "s" });
    }
    if seconds >= 60 && seconds.is_multiple_of(60) {
        let minutes = seconds / 60;
        return format!("{minutes} minute{}", if minutes == 1 { "" } else { "s" });
    }
    format!("{seconds} second{}", if seconds == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::temp::{RuntimeDir, TestDir};

    #[cfg(unix)]
    struct ShortStorageBase {
        path: PathBuf,
    }

    #[cfg(unix)]
    impl Drop for ShortStorageBase {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[cfg(unix)]
    fn short_storage_base() -> (ShortStorageBase, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(format!(
            "/tmp/gevh-q62-c1-s-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        (ShortStorageBase { path: path.clone() }, path)
    }

    fn roots(base: &TestDir) -> StorageRoots {
        StorageRoots::for_test(base)
    }

    fn write(path: &Path, bytes: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn storage_roots_follow_environment_override_and_existing_fallback() {
        let base = TestDir::new("storage-roots");
        let home = base.join("home");
        let scratch = base.join("scratch");
        let resolved = StorageRoots::resolve_with(
            |key| match key {
                "HOME" => Some(home.clone().into_os_string()),
                "GEV_TMP_DIR" => Some(scratch.clone().into_os_string()),
                _ => None,
            },
            &base.join("fallback"),
        );
        assert_eq!(
            resolved.data_root,
            Some(
                std::path::absolute(&home)
                    .unwrap()
                    .join(".gev")
                    .join("gevh")
            )
        );
        assert_eq!(
            resolved.ai_sessions,
            Some(
                std::path::absolute(&home)
                    .unwrap()
                    .join(".gev")
                    .join("sessions")
            )
        );
        assert_eq!(
            resolved.terminal_recordings,
            Some(
                std::path::absolute(&home)
                    .unwrap()
                    .join(".gev")
                    .join("gevh")
                    .join("terminal-recordings")
            )
        );
        assert_eq!(resolved.temp.root, scratch);
        assert_eq!(resolved.temp.gev_owner, scratch.join("gev"));
        assert_eq!(resolved.temp.gevh_owner, scratch.join("gevh"));
        assert!(!resolved.temp.used_fallback);

        let fallback = StorageRoots::resolve_with(|_| None, &base.join("fallback"));
        assert!(fallback.data_root.is_none());
        assert!(fallback.data_root_error.is_some());
        assert!(fallback.ai_sessions.is_none());
        assert!(fallback.terminal_recordings.is_none());
        assert!(fallback.temp.used_fallback);
        assert_eq!(
            fallback.temp.gevh_owner,
            base.join("fallback").join("gev-tmp").join("gevh")
        );
    }

    #[test]
    fn scan_accounts_known_roots_without_following_links() {
        let base = TestDir::new("storage-accounting");
        let roots = roots(&base);
        write(
            &roots.ai_sessions.as_ref().unwrap().join("a/events.jsonl"),
            100,
        );
        write(
            &roots
                .terminal_recordings
                .as_ref()
                .unwrap()
                .join("one.jsonl"),
            30,
        );
        write(&roots.temp.gev_owner.join("artifact/data.bin"), 50);
        write(&roots.temp.tests.join("unknown/file.bin"), 20);
        let outside = base.join("outside");
        write(&outside.join("secret.bin"), 500);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, roots.ai_sessions.as_ref().unwrap().join("link"))
                .unwrap();
        }
        #[cfg(windows)]
        {
            let _ = std::os::windows::fs::symlink_dir(
                &outside,
                roots.ai_sessions.as_ref().unwrap().join("link"),
            );
        }
        let report = scan_storage(&roots);
        assert_eq!(report.ai_sessions.usage.files, 1, "{report:?}");
        assert_eq!(report.ai_sessions.usage.bytes, 100, "{report:?}");
        assert_eq!(report.terminal_recordings.usage.bytes, 30, "{report:?}");
        assert_eq!(report.gev_scratch.usage.bytes, 50, "{report:?}");
        assert_eq!(report.gevh_scratch.usage.bytes, 20, "{report:?}");
        assert_eq!(report.retention, Duration::from_secs(10 * 24 * 60 * 60));
        assert_eq!(report.preview.candidates, 0);
        assert_eq!(report.preview.skipped, 1, "unknown directory is preserved");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_duration(report.retention), "10 days");
    }

    #[test]
    fn preview_and_cleanup_remove_only_inactive_verified_artifacts() {
        let base = TestDir::new("storage-clean");
        let roots = roots(&base);
        fs::create_dir_all(&roots.temp.tests).unwrap();
        fs::create_dir_all(&roots.temp.runtime).unwrap();
        fs::create_dir_all(roots.temp.gev_owner.join("outside")).unwrap();

        let inactive_test = TestDir::test_in(&roots.temp.tests, "storage-inactive-test");
        fs::write(inactive_test.join("fixture.txt"), b"inactive-test").unwrap();
        let inactive_test_path = inactive_test.abandon();
        let retained = TestDir::test_in(&roots.temp.tests, "storage-retained");
        fs::write(retained.join("keep.txt"), b"retained").unwrap();
        let retained_path = retained.retain().unwrap();
        let active = TestDir::test_in(&roots.temp.tests, "storage-active");
        fs::write(active.join("live.txt"), b"active").unwrap();

        let runtime = RuntimeDir::test_in(&roots.temp.runtime, "storage-inactive-runtime");
        fs::write(runtime.join("scratch.bin"), b"runtime").unwrap();
        let runtime_path = runtime.abandon();

        let unknown = roots.temp.tests.join("unknown-directory");
        write(&unknown.join("notes.txt"), 7);
        let gev_marked = roots.temp.gev_owner.join("outside");
        write(&gev_marked.join("readonly.txt"), 9);

        let preview = preview_cleanup(&roots);
        assert_eq!(preview.candidates, 2, "{preview:?}");
        assert_eq!(preview.skipped, 3, "{preview:?}");
        assert!(preview.bytes > 0);
        assert!(inactive_test_path.exists() && runtime_path.exists());

        let report = clean_inactive_artifacts(&roots);
        assert_eq!(report.removed, 2, "{report:?}");
        assert_eq!(report.reclaimed_bytes, preview.bytes, "{report:?}");
        assert_eq!(report.skipped, 3, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        assert!(!inactive_test_path.exists());
        assert!(!runtime_path.exists());
        assert!(retained_path.exists(), "retained fixture must survive");
        assert!(active.path().exists(), "active artifact must survive");
        assert!(unknown.exists(), "unknown directory must survive");
        assert!(
            gev_marked.join("readonly.txt").exists(),
            "gev scratch is read-only"
        );
        drop(active);
    }

    #[test]
    fn runtime_ipc_endpoint_artifacts_are_cleaned_only_when_inactive() {
        #[cfg(unix)]
        let (_base, base_path) = short_storage_base();
        #[cfg(not(unix))]
        let base = TestDir::new("storage-ipc");
        #[cfg(not(unix))]
        let base_path = base.path().to_path_buf();
        let roots = StorageRoots::for_test(&base_path);
        fs::create_dir_all(&roots.temp.runtime).unwrap();

        let active = RuntimeDir::test_in(&roots.temp.runtime, "ipc-active");
        fs::write(active.path().join("descriptor.json"), b"{}").unwrap();
        #[cfg(unix)]
        let _active_socket =
            std::os::unix::net::UnixListener::bind(active.path().join("terminal.sock")).unwrap();

        let stale = RuntimeDir::test_in(&roots.temp.runtime, "ipc-stale");
        fs::write(stale.path().join("descriptor.json"), b"{}").unwrap();
        #[cfg(unix)]
        {
            let listener =
                std::os::unix::net::UnixListener::bind(stale.path().join("terminal.sock")).unwrap();
            drop(listener);
        }
        let stale_path = stale.abandon();

        #[cfg(unix)]
        let wrong_path = {
            let wrong_socket = RuntimeDir::test_in(&roots.temp.runtime, "ipc-wrong-socket");
            let listener =
                std::os::unix::net::UnixListener::bind(wrong_socket.path().join("other.sock"))
                    .unwrap();
            drop(listener);
            wrong_socket.abandon()
        };

        let preview = preview_cleanup(&roots);
        assert_eq!(preview.candidates, 1, "{preview:?}");
        #[cfg(unix)]
        assert!(preview.skipped >= 2, "{preview:?}");
        let report = clean_inactive_artifacts(&roots);
        assert_eq!(report.removed, 1, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        assert!(!stale_path.exists(), "stale IPC artifact is removed");
        assert!(active.path().exists(), "active IPC artifact is preserved");
        #[cfg(unix)]
        assert!(
            wrong_path.exists(),
            "unexpected special file preserves artifact"
        );
        drop(active);
    }

    #[test]
    fn symlink_junction_and_marker_mismatch_are_preserved() {
        let base = TestDir::new("storage-links");
        let roots = roots(&base);
        fs::create_dir_all(&roots.temp.tests).unwrap();
        let outside = base.join("outside");
        write(&outside.join("target.txt"), 12);

        fs::create_dir_all(&roots.temp.runtime).unwrap();
        let linked = TestDir::test_in(&roots.temp.tests, "storage-linked");
        let linked_path = linked.path().to_path_buf();
        #[cfg(unix)]
        let nested_link_ok = std::os::unix::fs::symlink(&outside, linked_path.join("link")).is_ok();
        #[cfg(windows)]
        let nested_link_ok =
            std::os::windows::fs::symlink_dir(&outside, linked_path.join("link")).is_ok();
        if !nested_link_ok {
            fs::write(linked_path.join(ARTIFACT_RETAIN), b"retained\n").unwrap();
        }
        let linked_path = linked.abandon();

        // A direct child symlink/junction in the purpose root is never followed.
        let direct_link = roots.temp.runtime.join("direct-link");
        #[cfg(unix)]
        let direct_link_ok = std::os::unix::fs::symlink(&outside, &direct_link).is_ok();
        #[cfg(windows)]
        let direct_link_ok = std::os::windows::fs::symlink_dir(&outside, &direct_link).is_ok();

        // Wrong-purpose marker is not a verified gevh artifact.
        let mismatch = roots.temp.tests.join("mismatch");
        fs::create_dir_all(&mismatch).unwrap();
        fs::write(
            mismatch.join(ARTIFACT_MARKER),
            artifact_marker_contents(app_data::TMP_RUNTIME),
        )
        .unwrap();
        fs::write(mismatch.join(ARTIFACT_LOCK), b"").unwrap();

        let report = clean_inactive_artifacts(&roots);
        assert_eq!(report.removed, 0, "{report:?}");
        assert!(
            linked_path.exists(),
            "artifact with nested link is preserved"
        );
        assert!(outside.join("target.txt").exists());
        if direct_link_ok {
            assert!(fs::symlink_metadata(&direct_link).is_ok());
        }
        assert!(mismatch.exists());
        assert!(report.skipped >= 2, "{report:?}");
    }

    #[test]
    fn replacement_and_failure_checks_preserve_candidates_and_report_errors() {
        let base = TestDir::new("storage-failure");
        let roots = roots(&base);
        fs::create_dir_all(&roots.temp.tests).unwrap();
        let artifact = TestDir::test_in(&roots.temp.tests, "storage-replaced");
        fs::write(artifact.join("data.bin"), b"payload").unwrap();
        let path = artifact.abandon();
        let hooked = path.clone();
        let report = clean_inactive_artifacts_with(&roots, |path, point| {
            if point == CleanupCheckpoint::BeforeRevalidate && path == hooked {
                let marker = path.join(ARTIFACT_MARKER);
                let _ = fs::remove_file(&marker);
                fs::write(marker, b"replacement").unwrap();
            }
        });
        assert_eq!(report.removed, 0, "{report:?}");
        assert_eq!(report.skipped, 1, "{report:?}");
        assert!(
            report.errors.iter().any(|e| e.contains("changed")),
            "{report:?}"
        );
        assert!(path.exists());

        // Missing lock is not proof of inactivity.
        let no_lock = roots.temp.runtime.join("no-lock");
        fs::create_dir_all(&no_lock).unwrap();
        fs::write(
            no_lock.join(ARTIFACT_MARKER),
            artifact_marker_contents(app_data::TMP_RUNTIME),
        )
        .unwrap();
        let preview = preview_cleanup(&roots);
        assert_eq!(preview.candidates, 0, "{preview:?}");
        assert!(!preview.errors.is_empty(), "{preview:?}");
        let report = clean_inactive_artifacts(&roots);
        assert_eq!(report.removed, 0, "{report:?}");
        assert!(no_lock.exists());
    }

    #[test]
    fn a_symlinked_cleanup_root_is_rejected() {
        let base = TestDir::new("storage-real-root-link");
        let mut roots = roots(&base);
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let linked_root = base.join("linked-root");
        #[cfg(unix)]
        let link_ok = std::os::unix::fs::symlink(&outside, &linked_root).is_ok();
        #[cfg(windows)]
        let link_ok = std::os::windows::fs::symlink_dir(&outside, &linked_root).is_ok();
        if link_ok {
            roots.temp.tests = linked_root;
            let report = preview_cleanup(&roots);
            assert_eq!(report.candidates, 0);
            assert!(report.errors.iter().any(|e| e.contains("plain directory")));
        }
    }

    #[test]
    fn a_non_directory_cleanup_root_is_rejected() {
        let base = TestDir::new("storage-root-link");
        let mut roots = roots(&base);
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(base.join("root-link"), b"placeholder").unwrap();
        roots.temp.tests = base.join("root-link");
        let report = preview_cleanup(&roots);
        assert_eq!(report.candidates, 0);
        assert!(report.errors.iter().any(|e| e.contains("plain directory")));
    }
}
