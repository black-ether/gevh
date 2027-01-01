//! One-shot Git checkout metadata for presentation.
//!
//! This deliberately reuses the recorded [`Repository`] shape and its
//! `branch_label`/`short_head` presentation helpers. It reads one checkout
//! once and never polls or watches files.

use crate::session::Repository;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn git(path: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(path)
        .args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Inspect the checkout containing `start`. Branch and commit are read from the
/// same repository root so they always describe the same repository/checkout.
/// Returns `None` for non-Git directories, missing Git, and unavailable HEADs.
pub(crate) fn inspect_checkout(start: &Path) -> Option<Repository> {
    let root_text = git(start, &["rev-parse", "--show-toplevel"])?;
    let root = PathBuf::from(&root_text);
    let branch =
        git(&root, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|branch| !branch.is_empty());
    let head = git(&root, &["rev-parse", "--verify", "HEAD"])
        .filter(|head| head.chars().all(|ch| ch.is_ascii_hexdigit()));
    if branch.is_none() && head.is_none() {
        return None;
    }
    let detached = branch.is_none() && head.is_some();
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    Some(Repository {
        working_dir: Some(start.display().to_string()),
        root: Some(root_text),
        name,
        branch,
        detached,
        head,
        ..Repository::default()
    })
}

/// Current launch checkout, computed at most once for this process.
pub(crate) fn current_checkout() -> Option<Repository> {
    static CURRENT: OnceLock<Option<Repository>> = OnceLock::new();
    CURRENT
        .get_or_init(|| {
            std::env::current_dir()
                .ok()
                .and_then(|path| inspect_checkout(&path))
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git_cmd(dir: &Path, args: &[&str]) {
        let mut command = Command::new("git");
        command.arg("-C").arg(dir).args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let status = command.status().expect("git command");
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn reads_actual_branch_and_matching_short_hash_without_monitoring() {
        let dir = crate::temp::TestDir::new("git-metadata");
        git_cmd(&dir, &["init", "-q"]);
        git_cmd(&dir, &["config", "user.email", "test@example.invalid"]);
        git_cmd(&dir, &["config", "user.name", "Test"]);
        git_cmd(&dir, &["checkout", "-q", "-b", "task-branch"]);
        std::fs::write(dir.join("file.txt"), "one\n").unwrap();
        git_cmd(&dir, &["add", "file.txt"]);
        git_cmd(&dir, &["commit", "-q", "-m", "first"]);
        let full = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        let repo = inspect_checkout(&dir).expect("git checkout");
        assert_eq!(repo.branch.as_deref(), Some("task-branch"));
        assert_eq!(repo.head.as_deref(), Some(full.as_str()));
        assert_eq!(repo.short_head().as_deref(), Some(&full[..7]));
        assert!(!repo.detached);

        git_cmd(&dir, &["checkout", "-q", "--detach", "HEAD"]);
        let detached = inspect_checkout(&dir).expect("detached checkout");
        assert_eq!(detached.branch, None);
        assert!(detached.detached);
        assert_eq!(detached.branch_label(), "detached");
        assert_eq!(detached.head.as_deref(), Some(full.as_str()));

        let plain = crate::temp::TestDir::new("git-metadata-plain");
        assert!(inspect_checkout(&plain).is_none());
    }
}
