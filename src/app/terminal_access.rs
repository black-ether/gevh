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
}

fn placement_for(win: &WindowState, id: ShellId) -> TerminalPlacement {
    let placements: usize = win
        .tabs
        .values()
        .map(|strip| {
            strip
                .tabs()
                .iter()
                .filter(|tab| tab.kind() == TabKind::Shell(id))
                .count()
        })
        .sum();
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
