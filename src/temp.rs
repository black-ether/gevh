//! Central temporary-artifact allocation for gevh.
//!
//! Paths follow the shared gev convention
//! `<GEV_TMP_DIR or ~/.gev/tmp>/<owner>/<purpose>/<artifact>`, with gevh owning
//! `gevh/tests` for test fixtures and `gevh/runtime` for short-lived runtime
//! artifacts. Resolution lives in [`crate::app_data`] and creates nothing.
//!
//! Allocation creates unique artifact directories containing an ownership
//! marker, a retention sentinel when deliberately kept, and a companion
//! lifecycle lock held exclusively for the artifact's lifetime. The RAII guards
//! remove their own unlocked artifact on drop, including during unwinding after
//! a panic. Persistent recordings, preferences and workspace data never
//! resolve here.

use std::ffi::{OsStr, OsString};
#[cfg(not(windows))]
use std::fs::OpenOptions;
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app_data;

/// Marker file identifying a verified disposable gevh artifact.
pub(crate) const ARTIFACT_MARKER: &str = ".gevh-artifact";
/// Companion file held exclusively while an artifact is alive.
pub(crate) const ARTIFACT_LOCK: &str = ".gevh-active.lock";
/// Sentinel marking a deliberately retained fixture or experiment.
pub(crate) const ARTIFACT_RETAIN: &str = ".gevh-retain";
/// Versioned owner format written to [`ARTIFACT_MARKER`].
pub(crate) const ARTIFACT_FORMAT: &str = "gevh-disposable-artifact-v1";

/// Exact marker contents expected for a gevh artifact purpose.
pub(crate) fn artifact_marker_contents(purpose: &str) -> String {
    format!("format={ARTIFACT_FORMAT}\nowner=gevh\npurpose={purpose}\n")
}

fn env_get(key: &str) -> Option<OsString> {
    std::env::var_os(key)
}

/// Resolved shared temporary roots for storage inspection and cleanup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TemporaryRoots {
    pub root: PathBuf,
    pub gev_owner: PathBuf,
    pub gevh_owner: PathBuf,
    pub tests: PathBuf,
    pub runtime: PathBuf,
    pub used_fallback: bool,
}

/// Resolve shared temporary roots using the established environment/home
/// convention, falling back to `<os temp>/gev-tmp` when neither `GEV_TMP_DIR`
/// nor a home directory resolves. Resolution creates nothing.
pub(crate) fn temporary_roots_with(
    get: impl Fn(&str) -> Option<OsString>,
    fallback_temp: &Path,
) -> TemporaryRoots {
    match app_data::temporary_paths_with(get) {
        Ok(paths) => TemporaryRoots {
            gev_owner: paths.root.join("gev"),
            root: paths.root,
            gevh_owner: paths.owner_root,
            tests: paths.tests,
            runtime: paths.runtime,
            used_fallback: false,
        },
        Err(_) => {
            let root = fallback_temp.join("gev-tmp");
            let gevh_owner = root.join(app_data::TMP_OWNER);
            TemporaryRoots {
                gev_owner: root.join("gev"),
                tests: gevh_owner.join(app_data::TMP_TESTS),
                runtime: gevh_owner.join(app_data::TMP_RUNTIME),
                gevh_owner,
                root,
                used_fallback: true,
            }
        }
    }
}

fn purpose_root(purpose: &str) -> PathBuf {
    let roots = temporary_roots_with(env_get, &std::env::temp_dir());
    match purpose {
        app_data::TMP_TESTS => roots.tests,
        app_data::TMP_RUNTIME => roots.runtime,
        _ => roots.gevh_owner.join(purpose),
    }
}

/// Resolved test-fixture root. `GEV_TMP_DIR` is honored dynamically; the
/// home-based default is captured once per process so concurrent tests cannot
/// redirect or delete another test's fixtures through environment changes.
pub(crate) fn tests_root() -> PathBuf {
    if let Some(dir) = env_get(app_data::TMP_DIR_ENV).filter(|value| !value.is_empty()) {
        return PathBuf::from(dir)
            .join(app_data::TMP_OWNER)
            .join(app_data::TMP_TESTS);
    }
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| purpose_root(app_data::TMP_TESTS))
        .clone()
}

/// Resolved runtime-artifact root, read from the current environment at
/// allocation time so child processes resolve their own scratch/home chain.
pub(crate) fn runtime_root() -> PathBuf {
    purpose_root(app_data::TMP_RUNTIME)
}

/// Compute a fresh runtime artifact name without creating it.
pub(crate) fn runtime_path(tag: &str) -> PathBuf {
    runtime_root().join(format!("{}-{}", sanitize_tag(tag), unique_suffix()))
}

fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos:x}-{n:x}", std::process::id())
}

fn sanitize_tag(tag: &str) -> String {
    let mut out = String::with_capacity(tag.len());
    for ch in tag.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("fixture");
    }
    out
}

fn initialize_artifact(path: &Path, purpose: &str) -> io::Result<File> {
    let marker_path = path.join(ARTIFACT_MARKER);
    #[cfg(windows)]
    let mut marker = crate::ipc::create_owned_file_new(&marker_path, false, true)?;
    #[cfg(not(windows))]
    let mut marker = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker_path)?;
    marker.write_all(artifact_marker_contents(purpose).as_bytes())?;
    marker.flush()?;
    let lock_path = path.join(ARTIFACT_LOCK);
    #[cfg(windows)]
    let lock = crate::ipc::create_owned_file_new(&lock_path, true, true)?;
    #[cfg(not(windows))]
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "new artifact lock is unexpectedly held",
        )),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

struct Artifact {
    path: PathBuf,
    lock: Option<File>,
    keep: bool,
}

impl Artifact {
    fn create(root: &Path, tag: &str, purpose: &'static str) -> io::Result<Self> {
        #[cfg(windows)]
        crate::ipc::create_owned_directory_all(root)?;
        #[cfg(not(windows))]
        fs::create_dir_all(root)?;
        let stem = sanitize_tag(tag);
        loop {
            let path = root.join(format!("{stem}-{}", unique_suffix()));
            #[cfg(windows)]
            let created = crate::ipc::create_owned_directory(&path);
            #[cfg(not(windows))]
            let created = {
                let builder = &mut fs::DirBuilder::new();
                #[cfg(unix)]
                std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
                builder.create(&path)
            };
            match created {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
            match initialize_artifact(&path, purpose) {
                Ok(lock) => {
                    return Ok(Self {
                        path,
                        lock: Some(lock),
                        keep: false,
                    })
                }
                Err(error) => {
                    let _ = fs::remove_dir_all(&path);
                    return Err(error);
                }
            }
        }
    }
}

impl Drop for Artifact {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        // Release the lifecycle lock before deleting so Windows does not
        // refuse removal of the open lock file.
        self.lock.take();
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// A unique test-fixture directory under `gevh/tests`, removed recursively on
/// drop unless deliberately retained.
pub struct TestDir {
    artifact: Artifact,
}

impl TestDir {
    pub fn new(tag: &str) -> Self {
        Self::try_new(tag).unwrap_or_else(|error| {
            panic!(
                "create test fixture under {}: {error}",
                tests_root().display()
            )
        })
    }

    pub(crate) fn try_new(tag: &str) -> io::Result<Self> {
        Ok(Self {
            artifact: Artifact::create(&tests_root(), tag, app_data::TMP_TESTS)?,
        })
    }

    #[cfg(test)]
    pub(crate) fn test_in(root: &Path, tag: &str) -> Self {
        Self::try_in(root, tag)
            .unwrap_or_else(|error| panic!("create test fixture under {}: {error}", root.display()))
    }

    #[cfg(test)]
    pub(crate) fn try_in(root: &Path, tag: &str) -> io::Result<Self> {
        Ok(Self {
            artifact: Artifact::create(root, tag, app_data::TMP_TESTS)?,
        })
    }

    /// Keep this fixture for later inspection and mark it as deliberately
    /// retained so Clean Data preserves it.
    pub fn retain(mut self) -> io::Result<PathBuf> {
        let path = self.artifact.path.clone();
        fs::write(path.join(ARTIFACT_RETAIN), b"retained\n")?;
        self.artifact.keep = true;
        self.artifact.lock.take();
        Ok(path)
    }

    #[cfg(test)]
    pub(crate) fn abandon(mut self) -> PathBuf {
        self.artifact.keep = true;
        self.artifact.lock.take();
        self.artifact.path.clone()
    }

    pub fn path(&self) -> &Path {
        &self.artifact.path
    }

    pub fn as_path(&self) -> &Path {
        &self.artifact.path
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.artifact.path
    }
}

impl AsRef<OsStr> for TestDir {
    fn as_ref(&self) -> &OsStr {
        self.artifact.path.as_os_str()
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.artifact.path
    }
}

/// A unique runtime-artifact directory under `gevh/runtime`, removed
/// recursively on drop unless deliberately retained.
pub(crate) struct RuntimeDir {
    artifact: Artifact,
}

impl RuntimeDir {
    pub(crate) fn try_new(tag: &str) -> io::Result<Self> {
        Self::try_new_in(&runtime_root(), tag)
    }

    pub(crate) fn try_new_in(root: &Path, tag: &str) -> io::Result<Self> {
        Ok(Self {
            artifact: Artifact::create(root, tag, app_data::TMP_RUNTIME)?,
        })
    }

    #[cfg(test)]
    pub(crate) fn test_in(root: &Path, tag: &str) -> Self {
        Self::try_new_in(root, tag).unwrap_or_else(|error| {
            panic!("create runtime artifact under {}: {error}", root.display())
        })
    }

    #[cfg(test)]
    pub fn new(tag: &str) -> Self {
        Self::try_new(tag).unwrap_or_else(|error| {
            panic!(
                "create runtime artifact under {}: {error}",
                runtime_root().display()
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn abandon(mut self) -> PathBuf {
        self.artifact.keep = true;
        self.artifact.lock.take();
        self.artifact.path.clone()
    }

    pub(crate) fn path(&self) -> &Path {
        &self.artifact.path
    }
}

impl AsRef<Path> for RuntimeDir {
    fn as_ref(&self) -> &Path {
        &self.artifact.path
    }
}

impl Deref for RuntimeDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.artifact.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dir_lives_under_owner_purpose_and_removes_on_drop() {
        let root = tests_root();
        let dir = TestDir::new("drop/check");
        let path = dir.path().to_path_buf();
        assert!(path.starts_with(&root), "{path:?} not under {root:?}");
        assert!(root.ends_with(Path::new("gevh").join("tests")), "{root:?}");
        assert!(path.is_dir());
        assert_eq!(
            fs::read_to_string(path.join(ARTIFACT_MARKER)).unwrap(),
            artifact_marker_contents(app_data::TMP_TESTS)
        );
        drop(dir);
        assert!(!path.exists(), "test fixture directory is removed on drop");
    }

    #[test]
    fn runtime_dir_lives_under_owner_purpose_and_removes_on_drop() {
        let root = runtime_root();
        let dir = RuntimeDir::new("demo/check");
        let path = dir.path().to_path_buf();
        assert!(path.starts_with(&root), "{path:?} not under {root:?}");
        assert!(
            root.ends_with(Path::new("gevh").join("runtime")),
            "{root:?}"
        );
        assert!(path.is_dir());
        drop(dir);
        assert!(
            !path.exists(),
            "runtime artifact directory is removed on drop"
        );
    }

    #[test]
    fn concurrent_test_dirs_are_unique_and_isolated() {
        let dirs: Vec<TestDir> = (0..12).map(|_| TestDir::new("parallel")).collect();
        let mut paths: Vec<PathBuf> = dirs.iter().map(|dir| dir.path().to_path_buf()).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), 12, "every fixture gets its own directory");
        for dir in &dirs {
            fs::write(dir.join("marker"), b"x").unwrap();
        }
        for dir in &dirs {
            assert_eq!(fs::read(dir.join("marker")).unwrap(), b"x");
        }
    }

    #[test]
    fn concurrent_instances_allocate_unique_runtime_dirs_and_clean_up() {
        let dirs: Vec<RuntimeDir> = (0..8).map(|_| RuntimeDir::new("instance")).collect();
        let mut paths: Vec<PathBuf> = dirs.iter().map(|dir| dir.path().to_path_buf()).collect();
        let retained = paths.clone();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), 8);
        drop(dirs);
        for path in retained {
            assert!(!path.exists(), "runtime artifact removed on drop: {path:?}");
        }
    }

    #[test]
    fn temporary_roots_honor_gev_tmp_dir_and_keep_owner_layout() {
        let base = TestDir::new("roots");
        let scratch = base.join("scratch");
        let roots = temporary_roots_with(
            |key| match key {
                "GEV_TMP_DIR" => Some(scratch.clone().into_os_string()),
                _ => None,
            },
            &base.join("fallback"),
        );
        assert_eq!(roots.root, scratch);
        assert_eq!(roots.gev_owner, scratch.join("gev"));
        assert_eq!(roots.gevh_owner, scratch.join("gevh"));
        assert_eq!(roots.tests, scratch.join("gevh").join("tests"));
        assert_eq!(roots.runtime, scratch.join("gevh").join("runtime"));
        assert!(!roots.used_fallback);
    }

    #[test]
    fn temporary_roots_use_existing_temp_fallback_when_home_is_missing() {
        let base = TestDir::new("fallback-roots");
        let fallback = base.join("os-temp");
        let roots = temporary_roots_with(|_| None, &fallback);
        assert!(roots.used_fallback);
        assert_eq!(roots.root, fallback.join("gev-tmp"));
        assert_eq!(roots.gev_owner, fallback.join("gev-tmp").join("gev"));
        assert_eq!(
            roots.tests,
            fallback.join("gev-tmp").join("gevh").join("tests")
        );
    }
}
