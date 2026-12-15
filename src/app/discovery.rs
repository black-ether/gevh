//! Workspace-wide discovery coordination.
//!
//! The three stages are deliberately separate so L4.2 can replace the policy
//! without another ownership refactor:
//!
//! - [`scan`] walks the roots of eligible terminals and gathers unseen
//!   recording paths, marking them seen as today.
//! - [`policy`] is the only place that encodes the L4.1 single-winner and
//!   ambiguity-skip rules; register-all replaces this one function.
//! - [`super::workspace::Workspace::register_live`] registers the selected
//!   recording under the single-reader contract.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use super::ShellId;
use crate::pty::PtyTab;
use crate::session::gev;

/// Candidate paths gathered in one discovery pass.
pub(crate) struct Scan {
    pub(crate) candidates: Vec<(ShellId, PathBuf)>,
    /// The waiting managed shell exited without ever producing a recording.
    pub(crate) waiting_exited: bool,
}

/// What one discovery pass should do.
pub(crate) enum Selection {
    None,
    Register(ShellId, PathBuf),
    Error(String),
}

/// Gather unseen recording candidates from eligible terminal roots.
///
/// Today's semantics are preserved: a waiting managed launch restricts the
/// pass to its own shell, candidates are marked seen before the policy runs,
/// and a terminal that exits drops its recording root.
pub(crate) fn scan(
    shells: &mut BTreeMap<ShellId, PtyTab>,
    waiting: Option<ShellId>,
) -> io::Result<Scan> {
    let mut candidates = Vec::new();
    for (&id, tab) in shells.iter_mut() {
        if waiting.is_some_and(|owner| owner != id) {
            continue;
        }
        let Some(root) = &tab.recording_root else {
            continue;
        };
        let paths = gev::recordings(root, &tab.seen)?;
        candidates.extend(paths.into_iter().map(|path| (id, path)));
        if tab.exited() {
            tab.recording_root = None;
        }
    }
    for (id, path) in &candidates {
        if let Some(tab) = shells.get_mut(id) {
            tab.seen.insert(path.clone());
        }
    }
    let waiting_exited =
        waiting.is_some_and(|id| shells.get(&id).is_none_or(|tab| tab.exit.is_some()));
    Ok(Scan {
        candidates,
        waiting_exited,
    })
}

/// L4.1 candidate selection: no candidates, one winner, or ambiguity-skip.
/// Waiting launches report an exited shell with no recording as an error.
pub(crate) fn policy(mut scan: Scan) -> Selection {
    match scan.candidates.len() {
        0 if scan.waiting_exited => Selection::Error("exited without recording".into()),
        0 => Selection::None,
        1 => {
            let (shell, path) = scan.candidates.pop().unwrap();
            Selection::Register(shell, path)
        }
        _ => Selection::Error("ambiguous recordings skipped".into()),
    }
}
