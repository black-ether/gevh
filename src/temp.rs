//! Central temporary-artifact allocation for gevh.
//!
//! Paths follow the shared gev convention
//! `<GEV_TMP_DIR or ~/.gev/tmp>/<owner>/<purpose>/<artifact>`, with gevh owning
//! `gevh/tests` for test fixtures and `gevh/runtime` for short-lived runtime
//! artifacts. Resolution lives in [`crate::app_data`] and creates nothing.
//!
//! Allocation creates unique artifact paths and returns RAII guards that remove
//! their own artifact on drop, including during unwinding after a panic.
//! Persistent recordings, preferences and workspace data never resolve here.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app_data;

fn env_get(key: &str) -> Option<OsString> {
    std::env::var_os(key)
}

fn fallback_root() -> PathBuf {
    std::env::temp_dir().join("gev-tmp")
}

fn purpose_root(purpose: &str) -> PathBuf {
    app_data::temporary_paths_with(env_get)
        .map(|paths| match purpose {
            app_data::TMP_TESTS => paths.tests,
            app_data::TMP_RUNTIME => paths.runtime,
            _ => paths.owner_root.join(purpose),
        })
        .unwrap_or_else(|_| {
            fallback_root()
                .join(app_data::TMP_OWNER)
                .join(purpose)
        })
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
    ROOT.get_or_init(|| purpose_root(app_data::TMP_TESTS)).clone()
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

fn create_unique_dir(root: &Path, tag: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    let stem = sanitize_tag(tag);
    loop {
        let path = root.join(format!("{stem}-{}", unique_suffix()));
        let builder = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// A unique test-fixture directory under `gevh/tests`, removed recursively on
/// drop.
pub struct TestDir {
    path: PathBuf,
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
            path: create_unique_dir(&tests_root(), tag)?,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn as_path(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<OsStr> for TestDir {
    fn as_ref(&self) -> &OsStr {
        self.path.as_os_str()
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// A unique runtime-artifact directory under `gevh/runtime`, removed
/// recursively on drop.
pub(crate) struct RuntimeDir {
    path: PathBuf,
}

impl RuntimeDir {
    pub(crate) fn try_new(tag: &str) -> io::Result<Self> {
        Ok(Self {
            path: create_unique_dir(&runtime_root(), tag)?,
        })
    }

    #[cfg(test)]
    pub fn new(tag: &str) -> Self {
        Self::try_new(tag).unwrap_or_else(|error| {
            panic!("create runtime artifact under {}: {error}", runtime_root().display())
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for RuntimeDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Deref for RuntimeDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for RuntimeDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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
        drop(dir);
        assert!(!path.exists(), "test fixture directory is removed on drop");
    }

    #[test]
    fn runtime_dir_lives_under_owner_purpose_and_removes_on_drop() {
        let root = runtime_root();
        let dir = RuntimeDir::new("demo/check");
        let path = dir.path().to_path_buf();
        assert!(path.starts_with(&root), "{path:?} not under {root:?}");
        assert!(root.ends_with(Path::new("gevh").join("runtime")), "{root:?}");
        assert!(path.is_dir());
        drop(dir);
        assert!(!path.exists(), "runtime artifact directory is removed on drop");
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
}
