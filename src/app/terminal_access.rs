//! Transport-neutral terminal discovery and live-screen capture operations.
//!
//! These operations resolve existing workspace terminal resources by `ShellId`
//! and derive placement from explicit strip tabs. They know nothing about CLI
//! parsing, IPC framing, terminal rendering, or embedded hosts.

use super::workspace::MissingShell;
use super::*;
use crate::pty::TextCaptureError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalDimensions {
    pub columns: u16,
    pub rows: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalCursor {
    pub column: u16,
    pub row: u16,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalScreenRow {
    pub text: String,
    pub wrapped: bool,
}

/// Process/terminal lifecycle only. It never describes the command or program
/// running inside the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalStatus {
    Running,
    Exited,
    Unavailable,
}

/// Where the resource is currently placed. Placement is derived from explicit
/// `TabKind::Shell(ShellId)` strip tabs, never a separate registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalPlacement {
    Attached { placements: usize },
    Detached,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSummary {
    pub id: ShellId,
    pub title: String,
    pub status: TerminalStatus,
    pub dimensions: Option<TerminalDimensions>,
    pub placement: TerminalPlacement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCapture {
    pub terminal: TerminalSummary,
    pub cursor: TerminalCursor,
    pub alternate: bool,
    pub rows: Vec<TerminalScreenRow>,
}

/// Supported external keyboard action. Encoding reuses the application's
/// existing key encoder and current emulator mode snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKey {
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    CtrlC,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalInputAction {
    Run { text: String },
    Send { text: String },
    Key { key: TerminalKey },
}

/// Accurate external input delivery outcome. Queue admission is never reported
/// as confirmed delivery; in-flight loss at close is unknown, not delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalInputOutcome {
    Confirmed {
        bytes: usize,
    },
    Rejected {
        reason: String,
    },
    Cancelled,
    Failed {
        written: usize,
        total: usize,
        reason: String,
    },
    Unknown {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalInputReceipt {
    pub id: ShellId,
    pub outcome: TerminalInputOutcome,
}

/// In-flight external input operation. Polling `outcome` is non-blocking so
/// the owning application thread never waits on a PTY write.
pub struct PendingTerminalInput {
    id: ShellId,
    ticket: crate::pty::InputTicket,
}

impl PendingTerminalInput {
    pub fn id(&self) -> ShellId {
        self.id
    }

    pub fn outcome(&self) -> Option<TerminalInputOutcome> {
        self.ticket.outcome().map(|outcome| match outcome {
            crate::pty::InputOutcome::Confirmed { bytes } => {
                TerminalInputOutcome::Confirmed { bytes }
            }
            crate::pty::InputOutcome::Rejected { reason } => {
                TerminalInputOutcome::Rejected { reason }
            }
            crate::pty::InputOutcome::Cancelled => TerminalInputOutcome::Cancelled,
            crate::pty::InputOutcome::Failed {
                written,
                total,
                reason,
            } => TerminalInputOutcome::Failed {
                written,
                total,
                reason,
            },
            crate::pty::InputOutcome::Unknown { reason } => {
                TerminalInputOutcome::Unknown { reason }
            }
        })
    }

    /// Cancel the operation before delivery when the caller disconnects or
    /// the request expires. A write already in flight cannot be un-written and
    /// completes with its actual/unknown outcome.
    pub fn cancel(&self) {
        self.ticket.cancel();
    }
}

/// Observable terminal-access failure. Stale identifiers do not alias another
/// resource, and unavailable placeholders/emulator state are distinct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalAccessError {
    UnknownTerminal {
        id: ShellId,
    },
    UnavailableTerminal {
        id: ShellId,
    },
    ExitedTerminal {
        id: ShellId,
    },
    InputRejected {
        id: ShellId,
        reason: String,
    },
    EmulatorUnavailable {
        id: ShellId,
    },
    CaptureGeometryLimit {
        id: ShellId,
        columns: usize,
        rows: usize,
        max_columns: usize,
        max_rows: usize,
    },
    CaptureWorkLimit {
        id: ShellId,
        columns: usize,
        rows: usize,
        cells: usize,
        max_cells: usize,
    },
    CaptureTextLimit {
        id: ShellId,
        limit_bytes: usize,
    },
    CaptureAllocationFailed {
        id: ShellId,
        requested_bytes: usize,
    },
}

impl std::fmt::Display for TerminalAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTerminal { id } => write!(f, "terminal {id} does not exist"),
            Self::UnavailableTerminal { id } => {
                write!(f, "terminal {id} is unavailable because its shell did not start")
            }
            Self::ExitedTerminal { id } => {
                write!(f, "terminal {id} has exited and no longer accepts input")
            }
            Self::InputRejected { id, reason } => {
                write!(f, "terminal {id} rejected input: {reason}")
            }
            Self::EmulatorUnavailable { id } => {
                write!(f, "terminal {id} emulator state is unavailable")
            }
            Self::CaptureGeometryLimit {
                id,
                columns,
                rows,
                max_columns,
                max_rows,
            } => write!(
                f,
                "terminal {id} capture {columns}x{rows} exceeds the {max_columns}x{max_rows} geometry limit"
            ),
            Self::CaptureWorkLimit {
                id,
                columns,
                rows,
                cells,
                max_cells,
            } => write!(
                f,
                "terminal {id} capture {columns}x{rows} ({cells} cells) exceeds the {max_cells}-cell work limit"
            ),
            Self::CaptureTextLimit { id, limit_bytes } => write!(
                f,
                "terminal {id} capture exceeds the {limit_bytes}-byte text limit"
            ),
            Self::CaptureAllocationFailed {
                id,
                requested_bytes,
            } => write!(
                f,
                "terminal {id} capture could not allocate {requested_bytes} bytes"
            ),
        }
    }
}

impl std::error::Error for TerminalAccessError {}

impl ShellId {
    /// Checked decimal identity parsing for external transport boundaries.
    /// Accepts only canonical decimal digits (no sign, whitespace, or leading
    /// zeroes except `0`) and does not allocate a workspace resource.
    pub(crate) fn parse_decimal(text: &str) -> Option<Self> {
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        if text.len() > 1 && text.starts_with('0') {
            return None;
        }
        text.parse::<u64>().ok().map(ShellId)
    }
}

impl App {
    /// Enumerate existing terminal resources (live processes and unavailable
    /// placeholders), in creation order. Shared resources appear once because
    /// they are one entry in `Workspace::shells`. Pending restoration
    /// reservations are not terminal resources and never appear.
    pub fn list_terminals(&mut self) -> Vec<TerminalSummary> {
        let mut terminals = Vec::with_capacity(
            self.ws
                .shells
                .len()
                .saturating_add(self.ws.missing_shells.len()),
        );
        for (&id, tab) in &mut self.ws.shells {
            let exited = tab.exited();
            let (columns, rows) = tab.dimensions();
            terminals.push(TerminalSummary {
                id,
                title: tab.tab_title().to_owned(),
                status: if exited {
                    TerminalStatus::Exited
                } else {
                    TerminalStatus::Running
                },
                dimensions: Some(TerminalDimensions { columns, rows }),
                placement: placement_for(&self.win, id),
            });
        }
        for (&id, missing) in &self.ws.missing_shells {
            terminals.push(TerminalSummary {
                id,
                title: missing_title(missing),
                status: TerminalStatus::Unavailable,
                dimensions: None,
                placement: placement_for(&self.win, id),
            });
        }
        terminals.sort_by_key(|terminal| terminal.id);
        terminals
    }

    /// Capture the live visible screen of one existing terminal resource.
    ///
    /// The screen comes from the live active emulator grid under one lock and
    /// is independent of the human viewport's scrollback offset. Capture does
    /// not resize, scroll, alter placement, or clear selection. Pending
    /// restoration reservations resolve as unknown, not as existing resources.
    pub fn capture_terminal(
        &mut self,
        id: ShellId,
    ) -> Result<TerminalCapture, TerminalAccessError> {
        let Some(tab) = self.ws.shells.get_mut(&id) else {
            return if self.ws.missing_shells.contains_key(&id) {
                Err(TerminalAccessError::UnavailableTerminal { id })
            } else {
                Err(TerminalAccessError::UnknownTerminal { id })
            };
        };
        let exited = tab.exited();
        let title = tab.tab_title().to_owned();
        let placement = placement_for(&self.win, id);
        let screen = tab
            .capture_text()
            .map_err(|error| capture_error(id, error))?;
        let dimensions = TerminalDimensions {
            columns: screen.dimensions.columns,
            rows: screen.dimensions.rows,
        };
        let terminal = TerminalSummary {
            id,
            title,
            status: if exited {
                TerminalStatus::Exited
            } else {
                TerminalStatus::Running
            },
            dimensions: Some(dimensions),
            placement,
        };
        Ok(TerminalCapture {
            terminal,
            cursor: TerminalCursor {
                column: screen.cursor.column,
                row: screen.cursor.row,
                visible: screen.cursor.visible,
            },
            alternate: screen.alternate,
            rows: screen
                .rows
                .into_iter()
                .map(|row| TerminalScreenRow {
                    text: row.text,
                    wrapped: row.wrapped,
                })
                .collect(),
        })
    }

    /// Begin one external terminal input operation. The target must be an
    /// existing running terminal; exited processes, unavailable placeholders
    /// and stale identities are rejected before anything is enqueued. The
    /// returned handle reports delivery asynchronously after the existing
    /// per-terminal writer confirms or rejects the queued operation.
    pub fn start_terminal_input(
        &mut self,
        id: ShellId,
        action: TerminalInputAction,
    ) -> Result<PendingTerminalInput, TerminalAccessError> {
        let Some(tab) = self.ws.shells.get_mut(&id) else {
            return if self.ws.missing_shells.contains_key(&id) {
                Err(TerminalAccessError::UnavailableTerminal { id })
            } else {
                Err(TerminalAccessError::UnknownTerminal { id })
            };
        };
        if tab.exited() {
            return Err(TerminalAccessError::ExitedTerminal { id });
        }
        let action = match action {
            TerminalInputAction::Run { text } => crate::pty::ExternalInputAction::Run { text },
            TerminalInputAction::Send { text } => crate::pty::ExternalInputAction::Send { text },
            TerminalInputAction::Key { key } => crate::pty::ExternalInputAction::Key {
                key: match key {
                    TerminalKey::Enter => crate::pty::InputKey::Enter,
                    TerminalKey::Escape => crate::pty::InputKey::Escape,
                    TerminalKey::Tab => crate::pty::InputKey::Tab,
                    TerminalKey::Backspace => crate::pty::InputKey::Backspace,
                    TerminalKey::Delete => crate::pty::InputKey::Delete,
                    TerminalKey::Up => crate::pty::InputKey::Up,
                    TerminalKey::Down => crate::pty::InputKey::Down,
                    TerminalKey::Left => crate::pty::InputKey::Left,
                    TerminalKey::Right => crate::pty::InputKey::Right,
                    TerminalKey::Home => crate::pty::InputKey::Home,
                    TerminalKey::End => crate::pty::InputKey::End,
                    TerminalKey::PageUp => crate::pty::InputKey::PageUp,
                    TerminalKey::PageDown => crate::pty::InputKey::PageDown,
                    TerminalKey::CtrlC => crate::pty::InputKey::CtrlC,
                },
            },
        };
        let ticket =
            tab.external_input(action)
                .map_err(|rejection| TerminalAccessError::InputRejected {
                    id,
                    reason: rejection.reason(),
                })?;
        Ok(PendingTerminalInput { id, ticket })
    }
}

fn placement_for(win: &WindowState, id: ShellId) -> TerminalPlacement {
    let placements = win.shell_placement_count(id);
    if placements == 0 {
        TerminalPlacement::Detached
    } else {
        TerminalPlacement::Attached { placements }
    }
}

fn missing_title(missing: &MissingShell) -> String {
    missing
        .options
        .title
        .clone()
        .unwrap_or_else(|| crate::shell::label(&missing.path).into_owned())
}

pub(super) fn capture_error(id: ShellId, error: TextCaptureError) -> TerminalAccessError {
    match error {
        TextCaptureError::EmulatorUnavailable => TerminalAccessError::EmulatorUnavailable { id },
        TextCaptureError::GeometryLimit {
            columns,
            rows,
            max_columns,
            max_rows,
        } => TerminalAccessError::CaptureGeometryLimit {
            id,
            columns,
            rows,
            max_columns,
            max_rows,
        },
        TextCaptureError::CellLimitExceeded {
            columns,
            rows,
            cells,
            max_cells,
        } => TerminalAccessError::CaptureWorkLimit {
            id,
            columns,
            rows,
            cells,
            max_cells,
        },
        TextCaptureError::TextLimitExceeded { limit_bytes } => {
            TerminalAccessError::CaptureTextLimit { id, limit_bytes }
        }
        TextCaptureError::AllocationFailed { requested_bytes } => {
            TerminalAccessError::CaptureAllocationFailed {
                id,
                requested_bytes,
            }
        }
    }
}
