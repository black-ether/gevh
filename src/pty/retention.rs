//! Automatic retention for completed or abandoned terminal recordings.
//!
//! Cleanup is deliberately narrow: it only scans direct children of the
//! dedicated recordings directory, only removes files whose first JSONL record
//! is a matching versioned gevh terminal start, and never follows links.
//! Activity is detected with non-blocking OS file locks: live recorders hold a
//! companion `<id>.jsonl.lock` lock, and cleanup also respects an exclusive
//! lock on the recording itself. An old unlocked file is therefore safe to
//! treat as abandoned, including after a recorder process crashes.

use super::recording::{
    file_identity, file_stamp, plain_path_stamp, recording_lock_path, FORMAT_NAME, FORMAT_VERSION,
};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub(crate) const RETENTION_AGE: Duration = Duration::from_secs(10 * 24 * 60 * 60);
const MAX_START_RECORD_BYTES: u64 = 64 * 1024;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RetentionReport {
    pub(crate) deleted: usize,
    pub(crate) preserved_active: usize,
    pub(crate) preserved_recent: usize,
    pub(crate) preserved_unrecognized: usize,
    pub(crate) ignored: usize,
    pub(crate) preserved_unknown_activity: usize,
    pub(crate) failed_deletes: usize,
    pub(crate) limitations: Vec<String>,
    pub(crate) errors: Vec<String>,
}

impl RetentionReport {
    fn limitation(&mut self, message: impl Into<String>) {
        self.preserved_unknown_activity += 1;
        self.limitations.push(message.into());
    }

    pub(crate) fn feedback(&self) -> Option<String> {
        let mut messages = Vec::new();
        if let Some(error) = self.errors.first() {
            if self.failed_deletes > 0 {
                messages.push(format!(
                    "Retention cleanup could not delete {} recording{}: {error}",
                    self.failed_deletes,
                    if self.failed_deletes == 1 { "" } else { "s" }
                ));
            } else {
                messages.push(format!("Retention cleanup failed: {error}"));
            }
        }
        if let Some(limitation) = self.limitations.first() {
            messages.push(format!(
                "Retention cleanup preserved {} recording{} because inactivity could not be established: {limitation}",
                self.preserved_unknown_activity,
                if self.preserved_unknown_activity == 1 {
                    ""
                } else {
                    "s"
                }
            ));
        }
        (!messages.is_empty()).then(|| messages.join("; "))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeleteCheckpoint {
    BeforeRevalidate,
    BeforeDelete,
}

/// Delete recognized gevh terminal recordings older than ten days.
///
/// `now` is explicit so retention boundaries are deterministic in tests.
pub(crate) fn cleanup_old_recordings(
    directory: &Path,
    now: SystemTime,
    active_paths: &BTreeSet<PathBuf>,
) -> RetentionReport {
    cleanup_old_recordings_with(directory, now, active_paths, |_, _| {})
}

fn cleanup_old_recordings_with<F: Fn(&Path, DeleteCheckpoint)>(
    directory: &Path,
    now: SystemTime,
    active_paths: &BTreeSet<PathBuf>,
    checkpoint: F,
) -> RetentionReport {
    let mut report = RetentionReport::default();
    let metadata = match fs::symlink_metadata(directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return report,
        Err(error) => {
            report
                .errors
                .push(format!("cannot inspect recordings directory: {error}"));
            return report;
        }
    };
    if !metadata.is_dir() || is_link_metadata(&metadata) {
        report
            .errors
            .push("recordings directory is not a plain directory".into());
        return report;
    }
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            report
                .errors
                .push(format!("cannot read recordings directory: {error}"));
            return report;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                report
                    .errors
                    .push(format!("cannot read recordings entry: {error}"));
                continue;
            }
        };
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            report.ignored += 1;
            continue;
        };
        let Some(recording_id) = recording_id_from_name(&name) else {
            report.ignored += 1;
            continue;
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                report.limitation(format!("{name}: cannot inspect entry: {error}"));
                continue;
            }
        };
        if !file_type.is_file() || file_type.is_symlink() {
            report.ignored += 1;
            continue;
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.limitation(format!("{name}: cannot inspect file: {error}"));
                continue;
            }
        };
        if !metadata.is_file() || is_link_metadata(&metadata) {
            report.ignored += 1;
            continue;
        }
        if active_paths.contains(&path) {
            report.preserved_active += 1;
            continue;
        }
        let modified = match metadata.modified() {
            Ok(modified) => modified,
            Err(error) => {
                report.limitation(format!("{name}: cannot read modification time: {error}"));
                continue;
            }
        };
        if !older_than_retention(now, modified) {
            report.preserved_recent += 1;
            continue;
        }

        // The companion lock held by a live recorder is the primary
        // cross-instance activity signal.
        let lock_path = recording_lock_path(&path);
        let lock_file = match inspect_lock_file(&lock_path, &name) {
            LockFileState::Held(file) => Some(file),
            LockFileState::Absent => None,
            LockFileState::Active => {
                report.preserved_active += 1;
                continue;
            }
            LockFileState::Unavailable(message) => {
                report.limitation(message);
                continue;
            }
        };

        let recording_file = match open_recording_for_deletion(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.limitation(format!("{name}: cannot open recording: {error}"));
                continue;
            }
        };
        // Also respect an exclusive lock held directly on the recording file.
        match recording_file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                report.preserved_active += 1;
                continue;
            }
            Err(TryLockError::Error(error)) => {
                report.limitation(format!("{name}: cannot establish inactivity: {error}"));
                continue;
            }
        }
        let checked_stamp = match file_stamp(&recording_file) {
            Ok(stamp) => stamp,
            Err(error) => {
                report.limitation(format!("{name}: cannot inspect file: {error}"));
                continue;
            }
        };
        if !older_than_retention(now, checked_stamp.modified) {
            report.preserved_recent += 1;
            continue;
        }
        match is_recognized_recording(&recording_file, &recording_id) {
            Ok(true) => {}
            Ok(false) => {
                report.preserved_unrecognized += 1;
                continue;
            }
            Err(error) => {
                report.limitation(format!("{name}: cannot read recording: {error}"));
                continue;
            }
        }

        checkpoint(&path, DeleteCheckpoint::BeforeRevalidate);
        let handle_stamp = match file_stamp(&recording_file) {
            Ok(stamp) => stamp,
            Err(error) => {
                report.limitation(format!("{name}: cannot revalidate recording: {error}"));
                continue;
            }
        };
        if handle_stamp.identity != checked_stamp.identity
            || !older_than_retention(now, handle_stamp.modified)
        {
            report.limitation(format!("{name}: recording changed during retention check"));
            continue;
        }
        let path_stamp = match plain_path_stamp(&path) {
            Ok(stamp) => stamp,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.limitation(format!("{name}: cannot revalidate recording path: {error}"));
                continue;
            }
        };
        if path_stamp.identity != checked_stamp.identity {
            report.limitation(format!(
                "{name}: recording path was replaced during retention check"
            ));
            continue;
        }
        if !older_than_retention(now, path_stamp.modified) {
            report.preserved_recent += 1;
            continue;
        }
        if handle_stamp.modified != checked_stamp.modified
            || path_stamp.modified != checked_stamp.modified
        {
            report.limitation(format!(
                "{name}: recording was modified during retention check"
            ));
            continue;
        }

        checkpoint(&path, DeleteCheckpoint::BeforeDelete);
        // Keep the direct file lock and companion lock held throughout the
        // deletion operation. On Windows deletion is requested on this exact
        // handle; Windows sharing rules can still reject it, in which case the
        // file is preserved and reported. On Unix unlink remains path-based
        // after revalidation, so a non-cooperative same-directory replacement
        // race is narrowed rather than made impossible.
        match delete_recording_file(&path, recording_file) {
            Ok(()) => {
                report.deleted += 1;
                if let Some(lock_file) = lock_file.as_ref() {
                    let _ = remove_lock_file_if_same(&lock_path, lock_file);
                }
                drop(lock_file);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(lock_file) = lock_file.as_ref() {
                    let _ = remove_lock_file_if_same(&lock_path, lock_file);
                }
                drop(lock_file);
            }
            Err(error) => {
                drop(lock_file);
                report.failed_deletes += 1;
                report.errors.push(delete_failure_message(&name, &error));
            }
        }
    }
    report
}

#[cfg(windows)]
fn open_recording_for_deletion(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::GENERIC_READ;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    OpenOptions::new()
        .read(true)
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
}

#[cfg(not(windows))]
fn open_recording_for_deletion(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn delete_recording_file(path: &Path, recording_file: File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let information = FILE_DISPOSITION_INFO { DeleteFile: true };
    let success = unsafe {
        SetFileInformationByHandle(
            recording_file.as_raw_handle() as _,
            FileDispositionInfo,
            (&information as *const FILE_DISPOSITION_INFO).cast(),
            u32::try_from(std::mem::size_of::<FILE_DISPOSITION_INFO>()).unwrap_or(0),
        )
    };
    if success == 0 {
        let error = io::Error::last_os_error();
        // The path may have been replaced/removed after validation. If it no
        // longer names this handle's object, the validated path entry is already
        // gone; preserve whatever now holds the path and release our handle.
        let still_same = file_identity(&recording_file).ok().is_some_and(|expected| {
            plain_path_stamp(path)
                .map(|stamp| stamp.identity == expected)
                .unwrap_or(false)
        });
        if !still_same {
            drop(recording_file);
            return Ok(());
        }
        return Err(error);
    }
    drop(recording_file);
    Ok(())
}

#[cfg(not(windows))]
fn delete_recording_file(path: &Path, recording_file: File) -> io::Result<()> {
    let result = fs::remove_file(path);
    drop(recording_file);
    result
}

fn delete_failure_message(name: &str, error: &io::Error) -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
        if matches!(
            error.raw_os_error(),
            Some(code)
                if code == ERROR_SHARING_VIOLATION as i32 || code == ERROR_ACCESS_DENIED as i32
        ) {
            return format!(
                "{name}: cannot delete recording under Windows file-sharing/access rules; preserved: {error}"
            );
        }
    }
    format!("{name}: cannot delete recording: {error}")
}

fn remove_lock_file_if_same(lock_path: &Path, lock_file: &File) -> io::Result<()> {
    let expected = file_identity(lock_file)?;
    let same = match plain_path_stamp(lock_path) {
        Ok(stamp) => stamp.identity == expected,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !same {
        // A newer process replaced the lock path; preserve its lock file.
        return Ok(());
    }
    match fs::remove_file(lock_path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

enum LockFileState {
    Held(File),
    Absent,
    Active,
    Unavailable(String),
}

fn inspect_lock_file(lock_path: &Path, recording_name: &str) -> LockFileState {
    match fs::symlink_metadata(lock_path) {
        Ok(metadata) => {
            if !metadata.is_file() || is_link_metadata(&metadata) {
                return LockFileState::Unavailable(format!(
                    "{recording_name}: lock path is not a plain file"
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return LockFileState::Absent,
        Err(error) => {
            return LockFileState::Unavailable(format!(
                "{recording_name}: cannot inspect lock file: {error}"
            ));
        }
    }
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(false)
        .open(lock_path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return LockFileState::Absent,
        Err(error) => {
            return LockFileState::Unavailable(format!(
                "{recording_name}: cannot open lock file: {error}"
            ));
        }
    };
    match file.try_lock() {
        Ok(()) => LockFileState::Held(file),
        Err(TryLockError::WouldBlock) => LockFileState::Active,
        Err(TryLockError::Error(error)) => LockFileState::Unavailable(format!(
            "{recording_name}: cannot establish inactivity: {error}"
        )),
    }
}

fn older_than_retention(now: SystemTime, modified: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age > RETENTION_AGE)
}

fn recording_id_from_name(name: &str) -> Option<String> {
    let id = name.strip_suffix(".jsonl")?;
    (id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| id.to_owned())
}

fn is_recognized_recording(file: &File, expected_id: &str) -> io::Result<bool> {
    let mut reader = io::BufReader::new(file).take(MAX_START_RECORD_BYTES);
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    if line.len() as u64 >= MAX_START_RECORD_BYTES && !line.ends_with(b"\n") {
        return Ok(false);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&line) else {
        return Ok(false);
    };
    let Some(object) = value.as_object() else {
        return Ok(false);
    };
    Ok(
        object.get("format").and_then(serde_json::Value::as_str) == Some(FORMAT_NAME)
            && object.get("version").and_then(serde_json::Value::as_u64)
                == Some(u64::from(FORMAT_VERSION))
            && object.get("kind").and_then(serde_json::Value::as_str) == Some("terminal_start")
            && object
                .get("recording_id")
                .and_then(serde_json::Value::as_str)
                == Some(expected_id),
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn temp_dir(label: &str) -> crate::temp::TestDir {
        crate::temp::TestDir::new(label)
    }

    fn id(index: u64) -> String {
        format!("{index:032x}")
    }

    fn write_recording(dir: &Path, recording_id: &str, lines: &[serde_json::Value]) -> PathBuf {
        let path = dir.join(format!("{recording_id}.jsonl"));
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        path
    }

    fn start_record(recording_id: &str, timestamp_unix_ms: u64) -> serde_json::Value {
        json!({
            "format": FORMAT_NAME,
            "version": FORMAT_VERSION,
            "seq": 1,
            "timestamp_unix_ms": timestamp_unix_ms,
            "kind": "terminal_start",
            "recording_id": recording_id,
            "encoding": "base64",
            "shell": {"path": "/bin/sh", "title": "sh", "argv": ["/bin/sh"]},
            "initial_columns": 80,
            "initial_rows": 24,
            "working_directory": null,
            "capture_input": true,
            "capture_output": true
        })
    }

    fn complete_recording(recording_id: &str, timestamp_unix_ms: u64) -> Vec<serde_json::Value> {
        vec![
            start_record(recording_id, timestamp_unix_ms),
            json!({
                "format": FORMAT_NAME,
                "version": FORMAT_VERSION,
                "seq": 2,
                "timestamp_unix_ms": timestamp_unix_ms,
                "kind": "recording_end",
                "complete": true,
                "event_count": 1,
                "terminal_end_confirmed": true
            }),
        ]
    }

    fn set_age(path: &Path, modified: SystemTime) {
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(modified).unwrap();
    }

    fn now() -> SystemTime {
        SystemTime::now()
    }

    fn old_time(now: SystemTime) -> SystemTime {
        now - RETENTION_AGE - Duration::from_secs(60)
    }

    fn link_file(from: &Path, to: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(from, to)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(from, to)
        }
    }

    #[test]
    fn ten_day_boundary_is_strictly_older_than_ten_days() {
        let dir = temp_dir("boundary");
        let now = now();
        let boundary_id = id(1);
        let old_id = id(2);
        let boundary = write_recording(&dir, &boundary_id, &complete_recording(&boundary_id, 1));
        let old = write_recording(&dir, &old_id, &complete_recording(&old_id, 1));
        set_age(&boundary, now - RETENTION_AGE);
        set_age(&old, now - RETENTION_AGE - Duration::from_secs(1));
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 1, "{report:?}");
        assert_eq!(report.preserved_recent, 1, "{report:?}");
        assert!(
            boundary.exists(),
            "exactly ten days is not older than ten days"
        );
        assert!(!old.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn uses_last_modification_time_not_record_timestamp() {
        let dir = temp_dir("mtime");
        let now = now();
        let recent_id = id(3);
        let old_id = id(4);
        // The start record looks ancient, but the file was modified recently.
        let recent = write_recording(&dir, &recent_id, &complete_recording(&recent_id, 1));
        let old = write_recording(&dir, &old_id, &complete_recording(&old_id, 1));
        set_age(&recent, now - Duration::from_secs(3600));
        set_age(&old, old_time(now));
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 1, "{report:?}");
        assert_eq!(report.preserved_recent, 1, "{report:?}");
        assert!(recent.exists(), "mtime is recent, so preserve");
        assert!(!old.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn active_recorder_is_protected_even_when_file_is_old() {
        let dir = temp_dir("active");
        let now = now();
        let recorder = super::super::recording::TerminalRecorder::start(
            Some(dir.to_path_buf()),
            super::super::recording::StartInfo {
                shell_path: "/bin/sh".into(),
                shell_title: "sh".into(),
                shell_argv: vec!["sh".into()],
                initial_columns: 80,
                initial_rows: 24,
                working_directory: None,
            },
            super::super::recording::RecorderOptions::default(),
        );
        let path = recorder.path().unwrap().to_path_buf();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !path.exists() || !recording_lock_path(&path).exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "recorder did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        set_age(&path, old_time(now));
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.preserved_active, 1, "{report:?}");
        assert_eq!(report.deleted, 0, "{report:?}");
        assert!(path.exists());
        let status = recorder.finalize(None);
        assert_eq!(
            status.state,
            super::super::recording::RecordingState::Complete,
            "{status:?}"
        );
        // Finalization wrote a recent end record; age it again to show the
        // abandoned lock is released once the recorder exits.
        set_age(&path, old_time(now));
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 1, "{report:?}");
        assert!(!path.exists());
        assert!(!recording_lock_path(&path).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn active_recording_is_protected_across_instances_and_direct_locks() {
        let dir = temp_dir("instances");
        let now = now();
        let first_id = id(5);
        let second_id = id(6);
        let first = write_recording(&dir, &first_id, &complete_recording(&first_id, 1));
        let second = write_recording(&dir, &second_id, &complete_recording(&second_id, 1));
        set_age(&first, old_time(now));
        set_age(&second, old_time(now));
        // A second instance's companion lock.
        let lock_path = recording_lock_path(&first);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();
        lock.try_lock().unwrap();
        // Or an exclusive lock directly on the recording file.
        let direct = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&second)
            .unwrap();
        direct.try_lock().unwrap();
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.preserved_active, 2, "{report:?}");
        assert_eq!(report.deleted, 0, "{report:?}");
        assert!(first.exists() && second.exists());
        drop(lock);
        drop(direct);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn abandoned_and_incomplete_recordings_are_recognized_and_removed() {
        let dir = temp_dir("abandoned");
        let now = now();
        let complete_id = id(7);
        let abandoned_id = id(8);
        let truncated_id = id(9);
        let complete = write_recording(&dir, &complete_id, &complete_recording(&complete_id, 1));
        // Starts but has no terminal_end/recording_end: a crashed recorder.
        let abandoned = write_recording(&dir, &abandoned_id, &[start_record(&abandoned_id, 1)]);
        let stale_lock = recording_lock_path(&abandoned);
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&stale_lock)
            .unwrap();
        // Valid start followed by truncated JSON remains identifiable as ours.
        let truncated = write_recording(
            &dir,
            &truncated_id,
            &[start_record(&truncated_id, 1), json!({"kind": "out"})],
        );
        for path in [&complete, &abandoned, &truncated] {
            set_age(path, old_time(now));
        }
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 3, "{report:?}");
        assert!(!complete.exists() && !abandoned.exists() && !truncated.exists());
        assert!(!stale_lock.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn marked_incomplete_input_recording_is_recognized_for_retention() {
        let dir = temp_dir("input-evidence-marker");
        let now = now();
        let recording_id = id(25);
        let path = write_recording(
            &dir,
            &recording_id,
            &[
                start_record(&recording_id, 1),
                json!({
                    "format": FORMAT_NAME,
                    "version": FORMAT_VERSION,
                    "seq": 2,
                    "timestamp_unix_ms": 1,
                    "kind": "recording_end",
                    "complete": false,
                    "event_count": 1,
                    "terminal_end_confirmed": true,
                    "input_evidence": "unknown_in_flight",
                    "reason": "input delivery outcome unknown at shutdown; input evidence may be incomplete"
                }),
            ],
        );
        set_age(&path, old_time(now));
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 1, "{report:?}");
        assert!(!path.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unrelated_files_symlinks_and_unreadable_lock_paths_are_preserved() {
        let dir = temp_dir("scope");
        let outside = temp_dir("scope-outside");
        let now = now();
        let unrelated = dir.join("notes.txt");
        fs::write(&unrelated, "keep").unwrap();
        let wrong_content_id = id(10);
        let wrong_content = dir.join(format!("{wrong_content_id}.jsonl"));
        fs::write(&wrong_content, "not json\n").unwrap();
        let mismatched_id = id(11);
        let mismatched = write_recording(&dir, &mismatched_id, &complete_recording(&id(12), 1));
        let outside_target = outside.join(format!("{}.jsonl", id(13)));
        fs::write(&outside_target, format!("{}\n", start_record(&id(13), 1))).unwrap();
        let linked = dir.join(format!("{}.jsonl", id(13)));
        let link_ok = link_file(&outside_target, &linked).is_ok();
        let unknown_lock_id = id(14);
        let unknown_lock = write_recording(
            &dir,
            &unknown_lock_id,
            &complete_recording(&unknown_lock_id, 1),
        );
        // A directory where the companion lock file should be makes inactivity
        // impossible to establish safely.
        fs::create_dir(recording_lock_path(&unknown_lock)).unwrap();
        for path in [
            &unrelated,
            &wrong_content,
            &mismatched,
            &outside_target,
            &unknown_lock,
        ] {
            set_age(path, old_time(now));
        }
        if link_ok {
            set_age(&linked, old_time(now));
        }
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 0, "{report:?}");
        assert!(unrelated.exists() && wrong_content.exists() && mismatched.exists());
        assert!(unknown_lock.exists());
        assert_eq!(report.preserved_unknown_activity, 1, "{report:?}");
        assert!(report.feedback().unwrap().contains("inactivity"));
        if link_ok {
            assert!(linked.exists() && outside_target.exists());
        }
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn replacement_before_delete_revalidation_is_preserved() {
        let dir = temp_dir("replacement-revalidate");
        let now = now();
        let recording_id = id(20);
        let path = write_recording(&dir, &recording_id, &complete_recording(&recording_id, 1));
        set_age(&path, old_time(now));
        let replacement_path = path.clone();
        let report = cleanup_old_recordings_with(&dir, now, &BTreeSet::new(), |path, point| {
            if point == DeleteCheckpoint::BeforeRevalidate && path == replacement_path {
                fs::remove_file(path).unwrap();
                fs::write(path, "replacement-recording\n").unwrap();
                set_age(path, old_time(now));
            }
        });
        assert_eq!(report.deleted, 0, "{report:?}");
        assert_eq!(report.preserved_unknown_activity, 1, "{report:?}");
        assert!(report.feedback().unwrap().contains("replaced"));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "replacement-recording\n"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn modification_after_lock_validation_is_preserved() {
        let dir = temp_dir("modified-after-lock");
        let now = now();
        let recording_id = id(21);
        let path = write_recording(&dir, &recording_id, &complete_recording(&recording_id, 1));
        set_age(&path, old_time(now));
        let checked_path = path.clone();
        let report = cleanup_old_recordings_with(&dir, now, &BTreeSet::new(), |path, point| {
            if point == DeleteCheckpoint::BeforeRevalidate && path == checked_path {
                set_age(path, now - Duration::from_secs(60));
            }
        });
        assert_eq!(report.deleted, 0, "{report:?}");
        assert_eq!(report.preserved_unknown_activity, 1, "{report:?}");
        assert!(path.exists(), "newly modified recording must be preserved");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn companion_lock_replacement_is_preserved() {
        let dir = temp_dir("lock-replacement");
        let now = now();
        let recording_id = id(22);
        let path = write_recording(&dir, &recording_id, &complete_recording(&recording_id, 1));
        set_age(&path, old_time(now));
        let lock_path = recording_lock_path(&path);
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();
        let hooked_lock = lock_path.clone();
        let report = cleanup_old_recordings_with(&dir, now, &BTreeSet::new(), |_path, point| {
            if point == DeleteCheckpoint::BeforeDelete {
                fs::remove_file(&hooked_lock).unwrap();
                fs::write(&hooked_lock, "replacement-lock").unwrap();
            }
        });
        assert_eq!(report.deleted, 1, "{report:?}");
        assert_eq!(
            fs::read_to_string(&lock_path).unwrap(),
            "replacement-lock",
            "cleanup must not unlink a replacement companion lock"
        );
        assert!(!path.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_open_without_share_delete_is_preserved_and_reported() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

        let dir = temp_dir("windows-sharing");
        let now = now();
        let recording_id = id(24);
        let path = write_recording(&dir, &recording_id, &complete_recording(&recording_id, 1));
        set_age(&path, old_time(now));
        let holder = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)
            .unwrap();
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 0, "{report:?}");
        assert_eq!(report.preserved_unknown_activity, 1, "{report:?}");
        assert!(
            path.exists(),
            "sharing-restricted recording must be preserved"
        );
        assert!(report.feedback().is_some());
        drop(holder);
        let report = cleanup_old_recordings(&dir, now, &BTreeSet::new());
        assert_eq!(report.deleted, 1, "{report:?}");
        assert!(!path.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_replacement_after_validation_is_preserved_by_handle_delete() {
        let dir = temp_dir("windows-handle-delete");
        let now = now();
        let recording_id = id(23);
        let path = write_recording(&dir, &recording_id, &complete_recording(&recording_id, 1));
        set_age(&path, old_time(now));
        let hooked_path = path.clone();
        let report = cleanup_old_recordings_with(&dir, now, &BTreeSet::new(), |path, point| {
            if point == DeleteCheckpoint::BeforeDelete && path == hooked_path {
                fs::remove_file(path).unwrap();
                fs::write(path, "replacement-after-validation\n").unwrap();
                set_age(path, old_time(now));
            }
        });
        assert_eq!(report.deleted, 1, "{report:?}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "replacement-after-validation\n",
            "handle-based deletion must remove only the validated object"
        );
        let _ = fs::remove_dir_all(dir);
    }
}
