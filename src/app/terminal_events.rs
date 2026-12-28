//! Transport-neutral terminal lifecycle events observed by the owning `App`.
//!
//! The tracker compares observed workspace resources against its last known
//! state and records at most one created, exited and removed transition per
//! terminal resource. Events are drained by the IPC dispatcher on the same
//! application thread, which assigns server sequence numbers and publishes
//! them to subscribers.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalRemovedReason {
    Killed,
    Dismissed,
}

impl TerminalRemovedReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Killed => "killed",
            Self::Dismissed => "dismissed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEventKind {
    Created(TerminalSummary),
    Exited {
        id: ShellId,
        exit: TerminalExit,
    },
    Removed {
        id: ShellId,
        reason: TerminalRemovedReason,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTerminalEvent {
    pub at: Instant,
    pub kind: TerminalEventKind,
}

#[derive(Default)]
pub(crate) struct TerminalEventTracker {
    known: BTreeSet<ShellId>,
    exited: BTreeSet<ShellId>,
    removal_reasons: BTreeMap<ShellId, TerminalRemovedReason>,
    pending: VecDeque<PendingTerminalEvent>,
    suppress_removed: bool,
}

impl TerminalEventTracker {
    fn push(&mut self, at: Instant, kind: TerminalEventKind) {
        self.pending.push_back(PendingTerminalEvent { at, kind });
    }
}

impl App {
    /// Reconcile workspace terminal resources with lifecycle state, recording
    /// any created, exited or removed transitions in reality order. Exits are
    /// observed here even when no list/capture request has touched the tab.
    pub(crate) fn collect_terminal_events(&mut self) {
        let summaries = self.list_terminals();
        let current_ids: BTreeSet<ShellId> = summaries.iter().map(|summary| summary.id).collect();
        let now = Instant::now();
        for summary in summaries {
            let id = summary.id;
            let is_new = self.terminal_events.known.insert(id);
            if is_new {
                self.terminal_events
                    .push(now, TerminalEventKind::Created(summary.clone()));
            }
            if let Some(exit) = summary.exit {
                if self.terminal_events.exited.insert(id) {
                    self.terminal_events
                        .push(now, TerminalEventKind::Exited { id, exit });
                }
            }
        }
        let absent: Vec<ShellId> = self
            .terminal_events
            .known
            .iter()
            .filter(|id| !current_ids.contains(id))
            .copied()
            .collect();
        for id in absent {
            self.terminal_events.known.remove(&id);
            self.terminal_events.exited.remove(&id);
            let reason = self
                .terminal_events
                .removal_reasons
                .remove(&id)
                .unwrap_or(TerminalRemovedReason::Dismissed);
            if !self.terminal_events.suppress_removed {
                self.terminal_events
                    .push(now, TerminalEventKind::Removed { id, reason });
            }
        }
    }

    /// Record a terminal's first observed structured exit exactly once.
    pub(crate) fn record_terminal_exit(&mut self, id: ShellId, exit: TerminalExit) {
        if self.terminal_events.exited.insert(id) {
            self.terminal_events
                .push(Instant::now(), TerminalEventKind::Exited { id, exit });
        }
    }

    pub(crate) fn mark_terminal_removal(&mut self, id: ShellId, reason: TerminalRemovedReason) {
        self.terminal_events.removal_reasons.insert(id, reason);
    }

    pub(crate) fn take_terminal_events(&mut self) -> Vec<PendingTerminalEvent> {
        self.terminal_events.pending.drain(..).collect()
    }

    /// Shutdown teardown reports actual process deaths before server_stopping,
    /// but does not emit individual terminal_removed events (whose v1 reasons
    /// are explicit kill/dismiss transitions).
    pub(crate) fn set_terminal_removed_events_suppressed(&mut self, suppress: bool) {
        self.terminal_events.suppress_removed = suppress;
    }
}
