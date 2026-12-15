//! Workspace-wide discovery coordination.
//!
//! The stages stay separate:
//!
//! - [`scan`] walks every eligible terminal recording root independently,
//!   gathering candidates and per-root errors without marking anything seen.
//!   Trusted-root boundaries remain inside `gev::recordings`.
//! - [`policy`] turns one scan into a register-all pass: every valid, distinct
//!   candidate is offered to registration, and errors stay attached to their
//!   originating root.
//! - [`super::workspace::Workspace::register_live`] registers each candidate
//!   under canonical-path deduplication. The caller marks a candidate seen only
//!   after registration succeeds (or resolves as a duplicate/suppressed record).

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::ShellId;
use crate::pty::PtyTab;
use crate::session::gev;

/// Candidate paths and per-root failures gathered in one discovery pass.
pub(crate) struct Scan {
    pub(crate) candidates: Vec<(ShellId, PathBuf)>,
    /// Roots whose scan completed successfully; prior root errors can clear.
    pub(crate) scanned: Vec<ShellId>,
    /// Root-local scan errors, isolated to the shell that owns the root.
    pub(crate) errors: Vec<(ShellId, String)>,
    /// Waiting managed shells whose process ended without a candidate.
    pub(crate) waiting_exited: Vec<ShellId>,
}

/// What one discovery pass offers the registration stage.
pub(crate) struct Selection {
    pub(crate) candidates: Vec<(ShellId, PathBuf)>,
    /// Successful roots, for clearing their prior errors.
    pub(crate) scanned: Vec<ShellId>,
    /// Root-local errors, including waiting-shell exits.
    pub(crate) errors: Vec<(ShellId, String)>,
}

/// Gather unseen recording candidates from every eligible terminal root.
///
/// Roots are independent: one unreadable or malformed root records its own
/// error and never prevents another root from yielding candidates. Candidates
/// are not marked seen here; registration success decides that.
pub(crate) fn scan(shells: &mut BTreeMap<ShellId, PtyTab>, waiting: &[ShellId]) -> Scan {
    let mut candidates = Vec::new();
    let mut scanned = Vec::new();
    let mut errors = Vec::new();
    for (&id, tab) in shells.iter_mut() {
        let Some(root) = &tab.recording_root else {
            continue;
        };
        match gev::recordings(root, &tab.seen) {
            Ok(paths) => {
                scanned.push(id);
                candidates.extend(paths.into_iter().map(|path| (id, path)));
                if tab.exited() {
                    tab.recording_root = None;
                }
            }
            Err(error) => errors.push((id, error.to_string())),
        }
    }
    candidates.sort();
    let waiting_exited = waiting
        .iter()
        .copied()
        .filter(|id| {
            shells.get(id).is_none_or(|tab| tab.exit.is_some())
                && !candidates.iter().any(|(shell, _)| shell == id)
        })
        .collect();
    Scan {
        candidates,
        scanned,
        errors,
        waiting_exited,
    }
}

/// Register-all policy: every candidate is offered to registration and errors
/// remain qualified by the root that produced them.
pub(crate) fn policy(scan: Scan) -> Selection {
    let mut errors = scan.errors;
    for shell in scan.waiting_exited {
        errors.push((shell, "exited without recording".into()));
    }
    Selection {
        candidates: scan.candidates,
        scanned: scan.scanned,
        errors,
    }
}
