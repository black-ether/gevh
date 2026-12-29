//! Transport-neutral terminal discovery and live-screen capture operations.
//!
//! These operations resolve existing workspace terminal resources by `ShellId`
//! and derive placement from explicit strip tabs. They know nothing about CLI
//! parsing, IPC framing, terminal rendering, or embedded hosts.

use super::workspace::MissingShell;
use super::*;
use crate::pty::TextCaptureError;
pub use crate::pty::{TerminalExit, TerminalSignal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalDimensions {
    pub columns: u16,
    pub rows: u16,
}

pub const DEFAULT_TERMINAL_COLUMNS: u16 = 160;
pub const DEFAULT_TERMINAL_ROWS: u16 = 48;
pub const MAX_TERMINAL_COLUMNS: u16 = 4096;
pub const MAX_TERMINAL_ROWS: u16 = 2048;
pub const MAX_TERMINAL_CELLS: usize = 2 * 1024 * 1024;

/// Validate explicitly requested creation geometry against the same bounds
/// used for screen capture: non-zero columns and rows, at most 4096x2048,
/// and no more than 2M cells.
pub fn validate_terminal_geometry(columns: u16, rows: u16) -> Result<(), String> {
    if columns == 0 {
        return Err("columns must be greater than zero".into());
    }
    if rows == 0 {
        return Err("rows must be greater than zero".into());
    }
    if columns > MAX_TERMINAL_COLUMNS {
        return Err(format!(
            "columns {columns} exceeds the {MAX_TERMINAL_COLUMNS}-column limit"
        ));
    }
    if rows > MAX_TERMINAL_ROWS {
        return Err(format!(
            "rows {rows} exceeds the {MAX_TERMINAL_ROWS}-row limit"
        ));
    }
    let cells = usize::from(columns) * usize::from(rows);
    if cells > MAX_TERMINAL_CELLS {
        return Err(format!(
            "{columns}x{rows} ({cells} cells) exceeds the {MAX_TERMINAL_CELLS}-cell limit"
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCreateOptions {
    pub name: Option<String>,
    pub working_directory: Option<std::path::PathBuf>,
    pub columns: u16,
    pub rows: u16,
    pub argv: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCreation {
    pub id: ShellId,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalResize {
    pub previous: TerminalDimensions,
    pub dimensions: TerminalDimensions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalRecordingState {
    Active,
    Complete,
    Incomplete,
    Failed,
    Disabled,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRecording {
    pub id: ShellId,
    pub recording_id: Option<String>,
    pub path: Option<std::path::PathBuf>,
    pub state: TerminalRecordingState,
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
    pub exit: Option<TerminalExit>,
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
    InvalidName {
        name: String,
        reason: String,
    },
    NameConflict {
        name: String,
    },
    InvalidWorkingDirectory {
        path: std::path::PathBuf,
        reason: String,
    },
    InvalidGeometry {
        columns: u16,
        rows: u16,
        reason: String,
    },
    SpawnFailed {
        path: std::path::PathBuf,
        reason: String,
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
            Self::InvalidName { name, reason } => {
                write!(f, "invalid terminal name `{name}`: {reason}")
            }
            Self::NameConflict { name } => {
                write!(f, "terminal name `{name}` is already in use")
            }
            Self::InvalidWorkingDirectory { path, reason } => write!(
                f,
                "working directory {} must be an existing directory: {reason}",
                path.display()
            ),
            Self::InvalidGeometry {
                columns,
                rows,
                reason,
            } => write!(f, "invalid terminal geometry {columns}x{rows}: {reason}"),
            Self::SpawnFailed { path, reason } => {
                write!(f, "cannot spawn terminal {}: {reason}", path.display())
            }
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
    pub(crate) fn terminal_frame_source(
        &self,
        id: ShellId,
    ) -> Result<crate::pty::TerminalFrameSource, TerminalAccessError> {
        self.ws
            .shells
            .get(&id)
            .map(|tab| tab.frame_source())
            .ok_or_else(|| {
                if self.ws.missing_shells.contains_key(&id) {
                    TerminalAccessError::UnavailableTerminal { id }
                } else {
                    TerminalAccessError::UnknownTerminal { id }
                }
            })
    }

    pub(crate) fn terminal_frame_reader_finished(&self, id: ShellId) -> bool {
        self.ws
            .shells
            .get(&id)
            .is_none_or(|tab| tab.reader_finished())
    }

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
            let exit = tab.exit_info.clone();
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
                exit,
            });
        }
        for (&id, missing) in &self.ws.missing_shells {
            terminals.push(TerminalSummary {
                id,
                title: missing_title(missing),
                status: TerminalStatus::Unavailable,
                dimensions: None,
                placement: placement_for(&self.win, id),
                exit: None,
            });
        }
        terminals.sort_by_key(|terminal| terminal.id);
        terminals
    }

    /// Create one detached terminal resource without touching tab placement
    /// or focus. Explicit names are validated and must not collide; omitted
    /// names use the existing automatic unique naming. Spawn failure leaves no
    /// workspace resource, name reservation or recording artifact behind.
    pub fn create_terminal(
        &mut self,
        options: TerminalCreateOptions,
    ) -> Result<TerminalCreation, TerminalAccessError> {
        validate_terminal_geometry(options.columns, options.rows).map_err(|reason| {
            TerminalAccessError::InvalidGeometry {
                columns: options.columns,
                rows: options.rows,
                reason,
            }
        })?;
        let explicit_name = match options.name {
            Some(raw) => {
                let name = raw.trim().to_owned();
                Self::validate_terminal_name(&name).map_err(|reason| {
                    TerminalAccessError::InvalidName {
                        name: raw,
                        reason: reason.to_owned(),
                    }
                })?;
                if self.terminal_resource_names(None).contains(&name) {
                    return Err(TerminalAccessError::NameConflict { name });
                }
                Some(name)
            }
            None => None,
        };
        if let Some(directory) = options.working_directory.as_ref() {
            match std::fs::metadata(directory) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => {
                    return Err(TerminalAccessError::InvalidWorkingDirectory {
                        path: directory.clone(),
                        reason: "path is not a directory".into(),
                    })
                }
                Err(error) => {
                    return Err(TerminalAccessError::InvalidWorkingDirectory {
                        path: directory.clone(),
                        reason: error.to_string(),
                    })
                }
            }
        }
        let (executable, launch, direct) = if options.argv.is_empty() {
            (
                crate::shell::executable(),
                crate::pty::ShellOptions {
                    args: Vec::new(),
                    title: explicit_name.clone(),
                    working_directory: options.working_directory.clone(),
                },
                false,
            )
        } else {
            (
                std::path::PathBuf::from(&options.argv[0]),
                crate::pty::ShellOptions {
                    args: options.argv[1..].to_vec(),
                    title: explicit_name.clone(),
                    working_directory: options.working_directory.clone(),
                },
                true,
            )
        };
        let spawned = if direct {
            self.spawn_direct_with_geometry(&executable, &launch, options.columns, options.rows)
        } else {
            self.spawn_shell_with_geometry(&executable, &launch, options.columns, options.rows)
        };
        let mut tab = spawned.map_err(|error| TerminalAccessError::SpawnFailed {
            path: executable,
            reason: error.to_string(),
        })?;
        if let Some(name) = explicit_name {
            let id = self.ws.allocate_shell_id();
            tab.set_tab_title(Some(name.clone()));
            self.ws.insert_shell_process(id, tab);
            Ok(TerminalCreation { id, name })
        } else {
            let id = self.allocate_shell(tab);
            let name = self
                .ws
                .shells
                .get(&id)
                .map(|tab| tab.tab_title().to_owned())
                .unwrap_or_default();
            Ok(TerminalCreation { id, name })
        }
    }

    /// Resize one existing terminal through the same `PtyTab::resize` path
    /// used by local viewports and attach. This records the resize event and
    /// updates PTY and emulator together; it owns no geometry authority, so a
    /// later attach or local viewport change still wins as usual.
    pub fn resize_terminal(
        &mut self,
        id: ShellId,
        columns: u16,
        rows: u16,
    ) -> Result<TerminalResize, TerminalAccessError> {
        validate_terminal_geometry(columns, rows).map_err(|reason| {
            TerminalAccessError::InvalidGeometry {
                columns,
                rows,
                reason,
            }
        })?;
        let Some(tab) = self.ws.shells.get_mut(&id) else {
            return if self.ws.missing_shells.contains_key(&id) {
                Err(TerminalAccessError::UnavailableTerminal { id })
            } else {
                Err(TerminalAccessError::UnknownTerminal { id })
            };
        };
        let previous = tab.dimensions();
        tab.resize(columns, rows);
        let dimensions = tab.dimensions();
        Ok(TerminalResize {
            previous: TerminalDimensions {
                columns: previous.0,
                rows: previous.1,
            },
            dimensions: TerminalDimensions {
                columns: dimensions.0,
                rows: dimensions.1,
            },
        })
    }

    /// Return one existing terminal's recording identity, path and state
    /// without reading or streaming recording contents over IPC.
    pub fn recording_terminal(
        &self,
        id: ShellId,
    ) -> Result<TerminalRecording, TerminalAccessError> {
        use crate::pty::recording::RecordingState;
        let Some(tab) = self.ws.shells.get(&id) else {
            return if self.ws.missing_shells.contains_key(&id) {
                Err(TerminalAccessError::UnavailableTerminal { id })
            } else {
                Err(TerminalAccessError::UnknownTerminal { id })
            };
        };
        let recording_id = tab.recording_id().map(str::to_owned);
        let path = tab.recording_path();
        let status = tab.recording_status();
        let capture = tab.recording_capture();
        let state = match (status, capture) {
            (Some(status), Some(capture)) if status.path.is_some() => {
                if status.state == RecordingState::Failed {
                    TerminalRecordingState::Failed
                } else if !capture.input && !capture.output {
                    TerminalRecordingState::Disabled
                } else {
                    match status.state {
                        RecordingState::Active => TerminalRecordingState::Active,
                        RecordingState::Complete => TerminalRecordingState::Complete,
                        RecordingState::Incomplete => TerminalRecordingState::Incomplete,
                        RecordingState::Failed => TerminalRecordingState::Failed,
                    }
                }
            }
            _ => TerminalRecordingState::Missing,
        };
        Ok(TerminalRecording {
            id,
            recording_id,
            path,
            state,
        })
    }

    /// Terminate one existing terminal resource (or dismiss an exited or
    /// unavailable entry) using the existing termination lifecycle.
    pub fn kill_terminal(&mut self, id: ShellId) -> Result<ShellId, TerminalAccessError> {
        if !self.ws.shells.contains_key(&id) && !self.ws.missing_shells.contains_key(&id) {
            return Err(TerminalAccessError::UnknownTerminal { id });
        }
        self.terminate_terminal(id);
        Ok(id)
    }

    /// Terminate every terminal resource owned by this workspace, including
    /// unavailable placeholders and pending restoration reservations. Dropping
    /// each terminal closes its input queue and terminates its child process.
    pub fn terminate_all_terminals(&mut self) {
        let mut ids: Vec<ShellId> = self
            .ws
            .shells
            .keys()
            .chain(self.ws.missing_shells.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            self.terminate_terminal(id);
        }
        self.drop_pending_shell_tabs();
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
        let exit = tab.exit_info.clone();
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
            exit,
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
