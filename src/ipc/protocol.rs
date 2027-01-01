//! Versioned, length-prefixed JSON wire protocol.
//!
//! Wire types are deliberately separate from the transport-neutral domain
//! types. Conversions validate identity and bounds at the boundary.

use std::io::{self, Write};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::identity::{InstanceId, QualifiedIdError, QualifiedTerminalId};
use super::transport::LocalStream;
use crate::{
    ShellId, TerminalAccessError, TerminalCapture, TerminalCreateOptions, TerminalCreation,
    TerminalCursor, TerminalDimensions, TerminalExit, TerminalInputAction, TerminalInputOutcome,
    TerminalInputReceipt, TerminalKey, TerminalPlacement, TerminalRecording,
    TerminalRecordingState, TerminalRemovedReason, TerminalResize, TerminalScreenRow,
    TerminalSignal, TerminalStatus, TerminalSummary,
};

/// Version 1 remains wire-compatible across the additive terminal-control
/// operations (`run`, `send`, `key`, `new`, `kill`, `stop`) and `list`/`capture`:
/// existing requests and responses are unchanged, new clients on an older
/// server receive a structured `unknown_operation` error, and old clients
/// continue to work against a new server. Structured exit status is returned
/// through the additive `list_status`/`capture_status` operations so the
/// original `list`/`capture` response shapes remain byte-shape compatible with
/// strict old decoders. `exit_code` is always the effective code (`128+signal`
/// for signal deaths), while `exit_signal` identifies the signal. `new` keeps
/// its options JSON inside the existing `text` field so an older server's
/// strict request decoder still reaches its unknown-operation response. Any
/// incompatible shape or semantic change must bump this version and descriptor
/// validation will reject mismatched instances.
pub const PROTOCOL_VERSION: u16 = 1;

/// Hard protocol and transport bounds. Each bound is independent.
pub const MAX_REQUEST_FRAME_BYTES: usize = 256 * 1024;
/// Serialized response frame cap (body bytes, excluding the 4-byte prefix).
pub const MAX_RESPONSE_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// List responses have a tighter independent serialized-size bound.
pub const MAX_LIST_RESPONSE_BYTES: usize = 256 * 1024;
pub const MAX_DISCOVERY_ENTRIES: usize = 256;
pub const MAX_DESCRIPTOR_BYTES: usize = 4096;
pub(super) const MAX_PROBE_RESPONSE_BYTES: usize = 4096;
pub const MAX_CONCURRENT_CONNECTIONS: usize = 4;
pub const MAX_TRANSPORT_WORKERS: usize = 4;
pub const MAX_PENDING_REQUESTS: usize = 32;
pub const MAX_PENDING_RESPONSES: usize = 8;
/// Independent long-lived event-subscription cap. Established subscriptions
/// do not occupy request connection slots or transport workers.
pub const MAX_SUBSCRIBERS: usize = 8;
/// Per-subscriber bounded event queue (event count and serialized bytes).
pub const MAX_SUBSCRIBER_QUEUE_EVENTS: usize = 64;
pub const MAX_SUBSCRIBER_QUEUE_BYTES: usize = 256 * 1024;

/// Transport-neutral parsed operation passed to a dispatcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    List,
    ListStatus,
    Capture {
        terminal: QualifiedTerminalId,
    },
    CaptureStatus {
        terminal: QualifiedTerminalId,
    },
    Input {
        terminal: QualifiedTerminalId,
        action: TerminalInputAction,
    },
    New {
        options: TerminalCreateOptions,
    },
    Kill {
        terminal: QualifiedTerminalId,
    },
    Resize {
        terminal: QualifiedTerminalId,
        columns: u16,
        rows: u16,
    },
    Recording {
        terminal: QualifiedTerminalId,
    },
    Stop,
    Subscribe,
    SubscribeFrames {
        terminal: QualifiedTerminalId,
    },
    Attach {
        terminal: QualifiedTerminalId,
    },
    AttachWorkspace {
        cols: u16,
        rows: u16,
    },
}

/// Transport-neutral domain result returned by a dispatcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationResult {
    List(Vec<TerminalSummary>),
    Capture(TerminalCapture),
    Input(TerminalInputReceipt),
    New(TerminalCreation),
    Kill(ShellId),
    Resize(TerminalResize),
    Recording(TerminalRecording),
    Stop,
}

/// Domain-level list result with qualified external identities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminal {
    pub qualified_id: QualifiedTerminalId,
    pub summary: TerminalSummary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalList {
    pub instance_id: InstanceId,
    pub terminals: Vec<RemoteTerminal>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalCapture {
    pub instance_id: InstanceId,
    pub qualified_id: QualifiedTerminalId,
    pub capture: TerminalCapture,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalInput {
    pub instance_id: InstanceId,
    pub qualified_id: QualifiedTerminalId,
    pub outcome: TerminalInputOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalCreated {
    pub instance_id: InstanceId,
    pub qualified_id: QualifiedTerminalId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalKilled {
    pub instance_id: InstanceId,
    pub qualified_id: QualifiedTerminalId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalResized {
    pub instance_id: InstanceId,
    pub qualified_id: QualifiedTerminalId,
    pub previous: TerminalDimensions,
    pub dimensions: TerminalDimensions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTerminalRecording {
    pub instance_id: InstanceId,
    pub qualified_id: QualifiedTerminalId,
    pub recording_id: Option<String>,
    pub path: Option<std::path::PathBuf>,
    pub state: TerminalRecordingState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteServerStopped {
    pub instance_id: InstanceId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireErrorCode {
    BadRequest,
    UnsupportedVersion,
    InstanceMismatch,
    UnknownOperation,
    InvalidTerminalId,
    UnknownTerminal,
    UnavailableTerminal,
    ExitedTerminal,
    InputRejected,
    InvalidName,
    NameConflict,
    InvalidWorkingDirectory,
    InvalidGeometry,
    SpawnFailed,
    EmulatorUnavailable,
    CaptureGeometryLimit,
    CaptureWorkLimit,
    CaptureTextLimit,
    CaptureAllocationFailed,
    TooLarge,
    Busy,
    Internal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireError {
    pub code: WireErrorCode,
    pub message: String,
}

impl WireError {
    pub fn new(code: WireErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn protocol(code: WireErrorCode, message: &'static str) -> Self {
        Self::new(code, message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum WireKey {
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

impl WireKey {
    fn from_domain(key: TerminalKey) -> Self {
        match key {
            TerminalKey::Enter => Self::Enter,
            TerminalKey::Escape => Self::Escape,
            TerminalKey::Tab => Self::Tab,
            TerminalKey::Backspace => Self::Backspace,
            TerminalKey::Delete => Self::Delete,
            TerminalKey::Up => Self::Up,
            TerminalKey::Down => Self::Down,
            TerminalKey::Left => Self::Left,
            TerminalKey::Right => Self::Right,
            TerminalKey::Home => Self::Home,
            TerminalKey::End => Self::End,
            TerminalKey::PageUp => Self::PageUp,
            TerminalKey::PageDown => Self::PageDown,
            TerminalKey::CtrlC => Self::CtrlC,
        }
    }

    fn into_domain(self) -> TerminalKey {
        match self {
            Self::Enter => TerminalKey::Enter,
            Self::Escape => TerminalKey::Escape,
            Self::Tab => TerminalKey::Tab,
            Self::Backspace => TerminalKey::Backspace,
            Self::Delete => TerminalKey::Delete,
            Self::Up => TerminalKey::Up,
            Self::Down => TerminalKey::Down,
            Self::Left => TerminalKey::Left,
            Self::Right => TerminalKey::Right,
            Self::Home => TerminalKey::Home,
            Self::End => TerminalKey::End,
            Self::PageUp => TerminalKey::PageUp,
            Self::PageDown => TerminalKey::PageDown,
            Self::CtrlC => TerminalKey::CtrlC,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WireRequest {
    pub v: u16,
    pub instance_id: InstanceId,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<WireKey>,
}

impl WireRequest {
    pub(super) fn attach_workspace(instance_id: &InstanceId, text: String) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            op: "attach_workspace".into(),
            id: None,
            text: Some(text),
            key: None,
        }
    }

    pub(super) fn list(instance_id: &InstanceId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            op: "list".into(),
            id: None,
            text: None,
            key: None,
        }
    }

    pub(super) fn list_status(instance_id: &InstanceId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            op: "list_status".into(),
            id: None,
            text: None,
            key: None,
        }
    }

    pub(super) fn discovery_probe(instance_id: &InstanceId) -> Self {
        // Version 0 is intentionally unsupported: a compatible server returns
        // a structured unsupported_version error carrying its instance id
        // without dispatching any operation.
        Self {
            v: 0,
            instance_id: instance_id.clone(),
            op: "list".into(),
            id: None,
            text: None,
            key: None,
        }
    }

    pub(super) fn capture(terminal: &QualifiedTerminalId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: terminal.instance_id().clone(),
            op: "capture".into(),
            id: Some(terminal.to_string()),
            text: None,
            key: None,
        }
    }

    pub(super) fn capture_status(terminal: &QualifiedTerminalId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: terminal.instance_id().clone(),
            op: "capture_status".into(),
            id: Some(terminal.to_string()),
            text: None,
            key: None,
        }
    }

    pub(super) fn input_text(terminal: &QualifiedTerminalId, action: TerminalInputAction) -> Self {
        match action {
            TerminalInputAction::Run { text } => Self {
                v: PROTOCOL_VERSION,
                instance_id: terminal.instance_id().clone(),
                op: "run".into(),
                id: Some(terminal.to_string()),
                text: Some(text),
                key: None,
            },
            TerminalInputAction::Send { text } => Self {
                v: PROTOCOL_VERSION,
                instance_id: terminal.instance_id().clone(),
                op: "send".into(),
                id: Some(terminal.to_string()),
                text: Some(text),
                key: None,
            },
            TerminalInputAction::Key { key } => Self::input_key(terminal, key),
        }
    }

    pub(super) fn input_key(terminal: &QualifiedTerminalId, key: TerminalKey) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: terminal.instance_id().clone(),
            op: "key".into(),
            id: Some(terminal.to_string()),
            text: None,
            key: Some(WireKey::from_domain(key)),
        }
    }

    pub(super) fn new_terminal(
        instance_id: &InstanceId,
        options: &TerminalCreateOptions,
    ) -> Result<Self, WireError> {
        let cwd = options
            .working_directory
            .as_ref()
            .map(|path| {
                path.to_str().map(str::to_owned).ok_or_else(|| {
                    WireError::new(
                        WireErrorCode::BadRequest,
                        "terminal working directory must be valid UTF-8",
                    )
                })
            })
            .transpose()?;
        let payload = WireNewTerminal {
            name: options.name.clone(),
            cwd,
            argv: options.argv.clone(),
            columns: options.columns,
            rows: options.rows,
        };
        let text = serde_json::to_string(&payload)
            .map_err(|error| WireError::new(WireErrorCode::Internal, error.to_string()))?;
        Ok(Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            op: "new".into(),
            id: None,
            text: Some(text),
            key: None,
        })
    }

    pub(super) fn kill(terminal: &QualifiedTerminalId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: terminal.instance_id().clone(),
            op: "kill".into(),
            id: Some(terminal.to_string()),
            text: None,
            key: None,
        }
    }

    pub(super) fn resize(
        terminal: &QualifiedTerminalId,
        columns: u16,
        rows: u16,
    ) -> Result<Self, WireError> {
        let payload = WireResizeTerminal { columns, rows };
        let text = serde_json::to_string(&payload)
            .map_err(|error| WireError::new(WireErrorCode::Internal, error.to_string()))?;
        Ok(Self {
            v: PROTOCOL_VERSION,
            instance_id: terminal.instance_id().clone(),
            op: "resize".into(),
            id: Some(terminal.to_string()),
            text: Some(text),
            key: None,
        })
    }

    pub(super) fn recording(terminal: &QualifiedTerminalId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: terminal.instance_id().clone(),
            op: "recording".into(),
            id: Some(terminal.to_string()),
            text: None,
            key: None,
        }
    }

    pub(super) fn stop(instance_id: &InstanceId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            op: "stop".into(),
            id: None,
            text: None,
            key: None,
        }
    }

    pub(super) fn subscribe(instance_id: &InstanceId) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            op: "subscribe".into(),
            id: None,
            text: None,
            key: None,
        }
    }

    pub(super) fn subscribe_frames(terminal: &QualifiedTerminalId) -> Self {
        let mut request = Self::subscribe(terminal.instance_id());
        request.op = "subscribe_frames".into();
        request.id = Some(terminal.to_string());
        request
    }

    pub(super) fn attach(terminal: &QualifiedTerminalId) -> Self {
        let mut request = Self::subscribe_frames(terminal);
        request.op = "attach".into();
        request
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireNewTerminal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    argv: Vec<String>,
    columns: u16,
    rows: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireResizeTerminal {
    columns: u16,
    rows: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireStatus {
    Running,
    Exited,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDimensions {
    columns: u16,
    rows: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum WirePlacement {
    Attached { placements: usize },
    Detached,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSignal {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number: Option<u32>,
}

impl WireSignal {
    fn from_domain(signal: &TerminalSignal) -> Self {
        Self {
            name: signal.name.clone(),
            number: signal.number,
        }
    }

    fn into_domain(self) -> TerminalSignal {
        TerminalSignal {
            name: self.name,
            number: self.number,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireTerminalSummary {
    id: QualifiedTerminalId,
    title: String,
    status: WireStatus,
    dimensions: Option<WireDimensions>,
    placement: WirePlacement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_code: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_signal: Option<WireSignal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exited_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCursor {
    column: u16,
    row: u16,
    visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireScreenRow {
    text: String,
    wrapped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCapture {
    terminal: WireTerminalSummary,
    cursor: WireCursor,
    alternate: bool,
    rows: Vec<WireScreenRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum WireInputOutcome {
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

impl WireInputOutcome {
    fn from_domain(outcome: TerminalInputOutcome) -> Self {
        match outcome {
            TerminalInputOutcome::Confirmed { bytes } => Self::Confirmed { bytes },
            TerminalInputOutcome::Rejected { reason } => Self::Rejected { reason },
            TerminalInputOutcome::Cancelled => Self::Cancelled,
            TerminalInputOutcome::Failed {
                written,
                total,
                reason,
            } => Self::Failed {
                written,
                total,
                reason,
            },
            TerminalInputOutcome::Unknown { reason } => Self::Unknown { reason },
        }
    }

    fn into_domain(self) -> TerminalInputOutcome {
        match self {
            Self::Confirmed { bytes } => TerminalInputOutcome::Confirmed { bytes },
            Self::Rejected { reason } => TerminalInputOutcome::Rejected { reason },
            Self::Cancelled => TerminalInputOutcome::Cancelled,
            Self::Failed {
                written,
                total,
                reason,
            } => TerminalInputOutcome::Failed {
                written,
                total,
                reason,
            },
            Self::Unknown { reason } => TerminalInputOutcome::Unknown { reason },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireRecordingState {
    Active,
    Complete,
    Incomplete,
    Failed,
    Disabled,
    Missing,
}

impl WireRecordingState {
    fn from_domain(state: TerminalRecordingState) -> Self {
        match state {
            TerminalRecordingState::Active => Self::Active,
            TerminalRecordingState::Complete => Self::Complete,
            TerminalRecordingState::Incomplete => Self::Incomplete,
            TerminalRecordingState::Failed => Self::Failed,
            TerminalRecordingState::Disabled => Self::Disabled,
            TerminalRecordingState::Missing => Self::Missing,
        }
    }

    fn into_domain(self) -> TerminalRecordingState {
        match self {
            Self::Active => TerminalRecordingState::Active,
            Self::Complete => TerminalRecordingState::Complete,
            Self::Incomplete => TerminalRecordingState::Incomplete,
            Self::Failed => TerminalRecordingState::Failed,
            Self::Disabled => TerminalRecordingState::Disabled,
            Self::Missing => TerminalRecordingState::Missing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum WireResult {
    List {
        terminals: Vec<WireTerminalSummary>,
    },
    ListStatus {
        terminals: Vec<WireTerminalSummary>,
    },
    Capture {
        capture: WireCapture,
    },
    CaptureStatus {
        capture: WireCapture,
    },
    Input {
        terminal: QualifiedTerminalId,
        outcome: WireInputOutcome,
    },
    New {
        terminal: QualifiedTerminalId,
        name: String,
    },
    Kill {
        terminal: QualifiedTerminalId,
    },
    Resize {
        terminal: QualifiedTerminalId,
        previous: WireDimensions,
        dimensions: WireDimensions,
    },
    Recording {
        terminal: QualifiedTerminalId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recording_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        state: WireRecordingState,
    },
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WireResponse {
    pub v: u16,
    pub instance_id: InstanceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<WireResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<WireError>,
}

impl WireResponse {
    pub(super) fn error(instance_id: &InstanceId, error: WireError) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            result: None,
            error: Some(error),
        }
    }

    pub(super) fn result(
        instance_id: &InstanceId,
        operation: &Operation,
        result: Result<OperationResult, TerminalAccessError>,
    ) -> Self {
        match result {
            Ok(OperationResult::List(terminals)) if matches!(operation, Operation::List) => Self {
                v: PROTOCOL_VERSION,
                instance_id: instance_id.clone(),
                result: Some(WireResult::List {
                    terminals: terminals
                        .into_iter()
                        .map(|summary| {
                            WireTerminalSummary::from_domain(instance_id, summary, false)
                        })
                        .collect(),
                }),
                error: None,
            },
            Ok(OperationResult::List(terminals)) if matches!(operation, Operation::ListStatus) => {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::ListStatus {
                        terminals: terminals
                            .into_iter()
                            .map(|summary| {
                                WireTerminalSummary::from_domain(instance_id, summary, true)
                            })
                            .collect(),
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Capture(capture))
                if matches!(operation, Operation::Capture { .. }) =>
            {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::Capture {
                        capture: WireCapture::from_domain(instance_id, capture, false),
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Capture(capture))
                if matches!(operation, Operation::CaptureStatus { .. }) =>
            {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::CaptureStatus {
                        capture: WireCapture::from_domain(instance_id, capture, true),
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Input(receipt)) if matches!(operation, Operation::Input { terminal, .. } if terminal.shell_id() == receipt.id) => {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::Input {
                        terminal: QualifiedTerminalId::new(instance_id.clone(), receipt.id),
                        outcome: WireInputOutcome::from_domain(receipt.outcome),
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::New(creation)) if matches!(operation, Operation::New { .. }) => {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::New {
                        terminal: QualifiedTerminalId::new(instance_id.clone(), creation.id),
                        name: creation.name,
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Kill(id)) if matches!(operation, Operation::Kill { terminal } if terminal.shell_id() == id) => {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::Kill {
                        terminal: QualifiedTerminalId::new(instance_id.clone(), id),
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Resize(resize))
                if matches!(operation, Operation::Resize { .. }) =>
            {
                let Operation::Resize { terminal, .. } = operation else {
                    unreachable!("matched resize operation")
                };
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::Resize {
                        terminal: terminal.clone(),
                        previous: WireDimensions {
                            columns: resize.previous.columns,
                            rows: resize.previous.rows,
                        },
                        dimensions: WireDimensions {
                            columns: resize.dimensions.columns,
                            rows: resize.dimensions.rows,
                        },
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Recording(recording)) if matches!(operation, Operation::Recording { terminal } if terminal.shell_id() == recording.id) => {
                Self {
                    v: PROTOCOL_VERSION,
                    instance_id: instance_id.clone(),
                    result: Some(WireResult::Recording {
                        terminal: QualifiedTerminalId::new(instance_id.clone(), recording.id),
                        recording_id: recording.recording_id,
                        path: recording
                            .path
                            .map(|path| path.to_string_lossy().into_owned()),
                        state: WireRecordingState::from_domain(recording.state),
                    }),
                    error: None,
                }
            }
            Ok(OperationResult::Stop) if matches!(operation, Operation::Stop) => Self {
                v: PROTOCOL_VERSION,
                instance_id: instance_id.clone(),
                result: Some(WireResult::Stop),
                error: None,
            },
            Ok(_) => Self::error(
                instance_id,
                WireError::new(
                    WireErrorCode::Internal,
                    "dispatcher returned a mismatched result",
                ),
            ),
            Err(error) => Self::error(instance_id, access_error_to_wire(error)),
        }
    }
}

impl WireTerminalSummary {
    fn from_domain(instance_id: &InstanceId, summary: TerminalSummary, include_exit: bool) -> Self {
        let id = QualifiedTerminalId::new(instance_id.clone(), summary.id);
        let exit = include_exit.then_some(summary.exit).flatten();
        let (exit_code, exit_signal, exited_at) = match exit {
            Some(exit) => (
                Some(exit.effective_code()),
                exit.signal.as_ref().map(WireSignal::from_domain),
                Some(exit.exited_at),
            ),
            None => (None, None, None),
        };
        Self {
            id,
            title: summary.title,
            status: match summary.status {
                TerminalStatus::Running => WireStatus::Running,
                TerminalStatus::Exited => WireStatus::Exited,
                TerminalStatus::Unavailable => WireStatus::Unavailable,
            },
            dimensions: summary.dimensions.map(|dimensions| WireDimensions {
                columns: dimensions.columns,
                rows: dimensions.rows,
            }),
            placement: match summary.placement {
                TerminalPlacement::Attached { placements } => {
                    WirePlacement::Attached { placements }
                }
                TerminalPlacement::Detached => WirePlacement::Detached,
            },
            exit_code,
            exit_signal,
            exited_at,
        }
    }

    fn into_domain(
        self,
        expected: &InstanceId,
    ) -> Result<(QualifiedTerminalId, TerminalSummary), String> {
        if self.id.instance_id() != expected {
            return Err("terminal summary belongs to another instance".into());
        }
        let status = match self.status {
            WireStatus::Running => TerminalStatus::Running,
            WireStatus::Exited => TerminalStatus::Exited,
            WireStatus::Unavailable => TerminalStatus::Unavailable,
        };
        let dimensions = self.dimensions.map(|dimensions| TerminalDimensions {
            columns: dimensions.columns,
            rows: dimensions.rows,
        });
        let placement = match self.placement {
            WirePlacement::Attached { placements } => TerminalPlacement::Attached { placements },
            WirePlacement::Detached => TerminalPlacement::Detached,
        };
        let exit = match (self.exit_code, self.exited_at) {
            (Some(code), Some(exited_at)) => Some(TerminalExit {
                code,
                signal: self.exit_signal.map(WireSignal::into_domain),
                exited_at,
            }),
            (None, None) if self.exit_signal.is_none() => None,
            _ => return Err("terminal summary has incomplete exit status".into()),
        };
        let qualified = self.id;
        let shell_id = qualified.shell_id();
        Ok((
            qualified,
            TerminalSummary {
                id: shell_id,
                title: self.title,
                status,
                dimensions,
                placement,
                exit,
            },
        ))
    }
}

impl WireCapture {
    fn from_domain(instance_id: &InstanceId, capture: TerminalCapture, include_exit: bool) -> Self {
        Self {
            terminal: WireTerminalSummary::from_domain(instance_id, capture.terminal, include_exit),
            cursor: WireCursor {
                column: capture.cursor.column,
                row: capture.cursor.row,
                visible: capture.cursor.visible,
            },
            alternate: capture.alternate,
            rows: capture
                .rows
                .into_iter()
                .map(|row| WireScreenRow {
                    text: row.text,
                    wrapped: row.wrapped,
                })
                .collect(),
        }
    }

    fn into_domain(
        self,
        expected: &InstanceId,
    ) -> Result<(QualifiedTerminalId, TerminalCapture), String> {
        let (qualified, terminal) = self.terminal.into_domain(expected)?;
        Ok((
            qualified,
            TerminalCapture {
                terminal,
                cursor: TerminalCursor {
                    column: self.cursor.column,
                    row: self.cursor.row,
                    visible: self.cursor.visible,
                },
                alternate: self.alternate,
                rows: self
                    .rows
                    .into_iter()
                    .map(|row| TerminalScreenRow {
                        text: row.text,
                        wrapped: row.wrapped,
                    })
                    .collect(),
            },
        ))
    }
}

pub(super) fn access_error_to_wire(error: TerminalAccessError) -> WireError {
    match error {
        TerminalAccessError::UnknownTerminal { .. } => {
            WireError::new(WireErrorCode::UnknownTerminal, error.to_string())
        }
        TerminalAccessError::UnavailableTerminal { .. } => {
            WireError::new(WireErrorCode::UnavailableTerminal, error.to_string())
        }
        TerminalAccessError::ExitedTerminal { .. } => {
            WireError::new(WireErrorCode::ExitedTerminal, error.to_string())
        }
        TerminalAccessError::InputRejected { .. } => {
            WireError::new(WireErrorCode::InputRejected, error.to_string())
        }
        TerminalAccessError::EmulatorUnavailable { .. } => {
            WireError::new(WireErrorCode::EmulatorUnavailable, error.to_string())
        }
        TerminalAccessError::CaptureGeometryLimit { .. } => {
            WireError::new(WireErrorCode::CaptureGeometryLimit, error.to_string())
        }
        TerminalAccessError::CaptureWorkLimit { .. } => {
            WireError::new(WireErrorCode::CaptureWorkLimit, error.to_string())
        }
        TerminalAccessError::CaptureTextLimit { .. } => {
            WireError::new(WireErrorCode::CaptureTextLimit, error.to_string())
        }
        TerminalAccessError::CaptureAllocationFailed { .. } => {
            WireError::new(WireErrorCode::CaptureAllocationFailed, error.to_string())
        }
        TerminalAccessError::InvalidName { .. } => {
            WireError::new(WireErrorCode::InvalidName, error.to_string())
        }
        TerminalAccessError::NameConflict { .. } => {
            WireError::new(WireErrorCode::NameConflict, error.to_string())
        }
        TerminalAccessError::InvalidWorkingDirectory { .. } => {
            WireError::new(WireErrorCode::InvalidWorkingDirectory, error.to_string())
        }
        TerminalAccessError::InvalidGeometry { .. } => {
            WireError::new(WireErrorCode::InvalidGeometry, error.to_string())
        }
        TerminalAccessError::SpawnFailed { .. } => {
            WireError::new(WireErrorCode::SpawnFailed, error.to_string())
        }
    }
}

fn parse_request_terminal(
    request: &WireRequest,
    server_instance: &InstanceId,
    operation: &str,
) -> Result<QualifiedTerminalId, WireError> {
    let id = request.id.clone().ok_or_else(|| {
        WireError::new(
            WireErrorCode::BadRequest,
            format!("{operation} request requires a terminal id"),
        )
    })?;
    let terminal = QualifiedTerminalId::parse(&id).map_err(|error| match error {
        QualifiedIdError::Malformed => {
            WireError::new(WireErrorCode::InvalidTerminalId, error.to_string())
        }
        QualifiedIdError::InstanceMismatch => {
            WireError::new(WireErrorCode::InstanceMismatch, error.to_string())
        }
    })?;
    if terminal.instance_id() != server_instance {
        return Err(WireError::new(
            WireErrorCode::InstanceMismatch,
            "terminal identifier belongs to another gevh instance",
        ));
    }
    Ok(terminal)
}

pub(super) fn validate_request(
    request: WireRequest,
    server_instance: &InstanceId,
) -> Result<Operation, WireError> {
    if request.v != PROTOCOL_VERSION {
        return Err(WireError::new(
            WireErrorCode::UnsupportedVersion,
            format!(
                "unsupported protocol version {} (server uses {PROTOCOL_VERSION})",
                request.v
            ),
        ));
    }
    if &request.instance_id != server_instance {
        return Err(WireError::new(
            WireErrorCode::InstanceMismatch,
            "request targets a different gevh instance",
        ));
    }
    match request.op.as_str() {
        "list" => {
            if request.id.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "list request must not include a terminal id",
                ));
            }
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "list request must not include input fields",
                ));
            }
            Ok(Operation::List)
        }
        "list_status" => {
            if request.id.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "list_status request must not include a terminal id",
                ));
            }
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "list_status request must not include input fields",
                ));
            }
            Ok(Operation::ListStatus)
        }
        "capture" => {
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "capture request must not include input fields",
                ));
            }
            let terminal = parse_request_terminal(&request, server_instance, "capture")?;
            Ok(Operation::Capture { terminal })
        }
        "capture_status" => {
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "capture_status request must not include input fields",
                ));
            }
            let terminal = parse_request_terminal(&request, server_instance, "capture_status")?;
            Ok(Operation::CaptureStatus { terminal })
        }
        "run" | "send" => {
            let operation = request.op.as_str();
            if request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    format!("{operation} request must not include a key"),
                ));
            }
            let text = request.text.clone().ok_or_else(|| {
                WireError::new(
                    WireErrorCode::BadRequest,
                    format!("{operation} request requires text"),
                )
            })?;
            let terminal = parse_request_terminal(&request, server_instance, operation)?;
            let action = if operation == "run" {
                TerminalInputAction::Run { text }
            } else {
                TerminalInputAction::Send { text }
            };
            Ok(Operation::Input { terminal, action })
        }
        "key" => {
            if request.text.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "key request must not include text",
                ));
            }
            let key = request.key.ok_or_else(|| {
                WireError::new(WireErrorCode::BadRequest, "key request requires a key")
            })?;
            let terminal = parse_request_terminal(&request, server_instance, "key")?;
            Ok(Operation::Input {
                terminal,
                action: TerminalInputAction::Key {
                    key: key.into_domain(),
                },
            })
        }
        "new" => {
            if request.id.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "new request must not include a terminal id or key",
                ));
            }
            let text = request.text.as_deref().ok_or_else(|| {
                WireError::new(WireErrorCode::BadRequest, "new request requires options")
            })?;
            let wire: WireNewTerminal = serde_json::from_str(text).map_err(|error| {
                WireError::new(
                    WireErrorCode::BadRequest,
                    format!("invalid new request options: {error}"),
                )
            })?;
            Ok(Operation::New {
                options: TerminalCreateOptions {
                    name: wire.name,
                    working_directory: wire.cwd.map(std::path::PathBuf::from),
                    columns: wire.columns,
                    rows: wire.rows,
                    argv: wire.argv,
                },
            })
        }
        "kill" => {
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "kill request must not include input fields",
                ));
            }
            let terminal = parse_request_terminal(&request, server_instance, "kill")?;
            Ok(Operation::Kill { terminal })
        }
        "resize" => {
            if request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "resize request must not include a key",
                ));
            }
            let text = request.text.as_deref().ok_or_else(|| {
                WireError::new(
                    WireErrorCode::BadRequest,
                    "resize request requires geometry",
                )
            })?;
            let wire: WireResizeTerminal = serde_json::from_str(text).map_err(|error| {
                WireError::new(
                    WireErrorCode::BadRequest,
                    format!("invalid resize request geometry: {error}"),
                )
            })?;
            crate::validate_terminal_geometry(wire.columns, wire.rows).map_err(|reason| {
                WireError::new(
                    WireErrorCode::InvalidGeometry,
                    format!(
                        "invalid terminal geometry {}x{}: {reason}",
                        wire.columns, wire.rows
                    ),
                )
            })?;
            let terminal = parse_request_terminal(&request, server_instance, "resize")?;
            Ok(Operation::Resize {
                terminal,
                columns: wire.columns,
                rows: wire.rows,
            })
        }
        "recording" | "transcript" => {
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "recording request must not include input fields",
                ));
            }
            let terminal = parse_request_terminal(&request, server_instance, "recording")?;
            Ok(Operation::Recording { terminal })
        }
        "stop" => {
            if request.id.is_some() || request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "stop request must not include terminal or input fields",
                ));
            }
            Ok(Operation::Stop)
        }
        "subscribe" => {
            if request.id.is_some() || request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "subscribe request must not include terminal or input fields",
                ));
            }
            Ok(Operation::Subscribe)
        }
        "attach_workspace" => {
            if request.id.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    "workspace attach must not include terminal or key fields",
                ));
            }
            let geometry = super::workspace::Geometry::parse(request.text.as_deref())?;
            Ok(Operation::AttachWorkspace {
                cols: geometry.cols,
                rows: geometry.rows,
            })
        }
        "subscribe_frames" | "attach" => {
            if request.text.is_some() || request.key.is_some() {
                return Err(WireError::new(
                    WireErrorCode::BadRequest,
                    format!("{} request must not include input fields", request.op),
                ));
            }
            let terminal = parse_request_terminal(&request, server_instance, &request.op)?;
            if request.op == "attach" {
                Ok(Operation::Attach { terminal })
            } else {
                Ok(Operation::SubscribeFrames { terminal })
            }
        }
        other => Err(WireError::new(
            WireErrorCode::UnknownOperation,
            format!("unknown operation {other:?}"),
        )),
    }
}

pub(super) fn encode_request(request: &WireRequest) -> Result<Vec<u8>, WireError> {
    let bytes = serde_json::to_vec(request)
        .map_err(|error| WireError::new(WireErrorCode::Internal, error.to_string()))?;
    if bytes.len() > MAX_REQUEST_FRAME_BYTES {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            "request exceeds the request frame bound",
        ));
    }
    Ok(bytes)
}

pub(super) fn decode_request(body: &[u8]) -> Result<WireRequest, WireError> {
    if body.len() > MAX_REQUEST_FRAME_BYTES {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            "request exceeds the request frame bound",
        ));
    }
    serde_json::from_slice(body)
        .map_err(|error| WireError::new(WireErrorCode::BadRequest, error.to_string()))
}

pub(super) fn validate_probe_response(
    body: &[u8],
    expected_instance: &InstanceId,
) -> Result<(), WireError> {
    if body.len() > MAX_PROBE_RESPONSE_BYTES {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            "probe response exceeds the probe response bound",
        ));
    }
    let response: WireResponse = serde_json::from_slice(body)
        .map_err(|error| WireError::new(WireErrorCode::BadRequest, error.to_string()))?;
    if response.v != PROTOCOL_VERSION {
        return Err(WireError::new(
            WireErrorCode::UnsupportedVersion,
            "probe response protocol version mismatch",
        ));
    }
    if &response.instance_id != expected_instance {
        return Err(WireError::new(
            WireErrorCode::InstanceMismatch,
            "probe response came from a different gevh instance",
        ));
    }
    match (response.result, response.error) {
        (None, Some(error))
            if matches!(
                error.code,
                WireErrorCode::UnsupportedVersion | WireErrorCode::Busy
            ) =>
        {
            Ok(())
        }
        _ => Err(WireError::new(
            WireErrorCode::BadRequest,
            "probe response did not report unsupported_version or busy",
        )),
    }
}

pub(super) fn serialize_response(
    response: &WireResponse,
    limit: usize,
) -> Result<Vec<u8>, WireError> {
    serialize_bounded(response, limit)
}

pub(super) fn serialize_bounded(
    response: &impl Serialize,
    limit: usize,
) -> Result<Vec<u8>, WireError> {
    let mut writer = LimitedWriter::new(limit);
    match serde_json::to_writer(&mut writer, response) {
        Ok(()) if !writer.exceeded => Ok(writer.buffer),
        Ok(()) => Err(WireError::new(
            WireErrorCode::TooLarge,
            "response exceeds the serialized response bound",
        )),
        Err(_) if writer.exceeded => Err(WireError::new(
            WireErrorCode::TooLarge,
            "response exceeds the serialized response bound",
        )),
        Err(error) => Err(WireError::new(WireErrorCode::Internal, error.to_string())),
    }
}

pub(super) fn response_limit(operation: &Operation) -> usize {
    match operation {
        Operation::List
        | Operation::ListStatus
        | Operation::Input { .. }
        | Operation::New { .. }
        | Operation::Kill { .. }
        | Operation::Resize { .. }
        | Operation::Recording { .. }
        | Operation::Stop
        | Operation::Subscribe
        | Operation::SubscribeFrames { .. }
        | Operation::Attach { .. }
        | Operation::AttachWorkspace { .. } => MAX_LIST_RESPONSE_BYTES,
        Operation::Capture { .. } | Operation::CaptureStatus { .. } => MAX_RESPONSE_FRAME_BYTES,
    }
}

struct LimitedWriter {
    buffer: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl LimitedWriter {
    fn new(limit: usize) -> Self {
        Self {
            buffer: Vec::new(),
            limit,
            exceeded: false,
        }
    }
}

impl Write for LimitedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit.saturating_sub(self.buffer.len()) {
            self.exceeded = true;
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "response limit exceeded",
            ));
        }
        self.buffer.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) enum ResponseOutcome {
    List(RemoteTerminalList),
    Capture(RemoteTerminalCapture),
    Input(RemoteTerminalInput),
    New(RemoteTerminalCreated),
    Kill(RemoteTerminalKilled),
    Resize(RemoteTerminalResized),
    Recording(RemoteTerminalRecording),
    Stop(RemoteServerStopped),
}

pub(super) fn decode_response(
    body: &[u8],
    expected_instance: &InstanceId,
    expected_operation: &Operation,
) -> Result<ResponseOutcome, WireError> {
    let max_body = response_limit(expected_operation);
    if body.len() > max_body {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            "response exceeds the operation response bound",
        ));
    }
    let response: WireResponse = serde_json::from_slice(body)
        .map_err(|error| WireError::new(WireErrorCode::BadRequest, error.to_string()))?;
    if response.v != PROTOCOL_VERSION {
        return Err(WireError::new(
            WireErrorCode::UnsupportedVersion,
            "response protocol version mismatch",
        ));
    }
    if &response.instance_id != expected_instance {
        return Err(WireError::new(
            WireErrorCode::InstanceMismatch,
            "response came from a different gevh instance",
        ));
    }
    match (response.result, response.error) {
        (None, Some(error)) => Err(error),
        (Some(result), None) => match (result, expected_operation) {
            (WireResult::List { terminals }, Operation::List)
            | (WireResult::ListStatus { terminals }, Operation::ListStatus) => {
                let mut mapped = Vec::with_capacity(terminals.len());
                for terminal in terminals {
                    let (qualified_id, summary) = terminal
                        .into_domain(expected_instance)
                        .map_err(|message| WireError::new(WireErrorCode::BadRequest, message))?;
                    mapped.push(RemoteTerminal {
                        qualified_id,
                        summary,
                    });
                }
                Ok(ResponseOutcome::List(RemoteTerminalList {
                    instance_id: expected_instance.clone(),
                    terminals: mapped,
                }))
            }
            (WireResult::Capture { capture }, Operation::Capture { terminal: expected })
            | (
                WireResult::CaptureStatus { capture },
                Operation::CaptureStatus { terminal: expected },
            ) => {
                if capture.terminal.id.instance_id() != expected_instance {
                    return Err(WireError::new(
                        WireErrorCode::InstanceMismatch,
                        "capture response terminal belongs to a different gevh instance",
                    ));
                }
                if &capture.terminal.id != expected {
                    return Err(WireError::new(
                        WireErrorCode::BadRequest,
                        "capture response identifies a different terminal",
                    ));
                }
                let (qualified_id, capture) = capture
                    .into_domain(expected_instance)
                    .map_err(|message| WireError::new(WireErrorCode::BadRequest, message))?;
                if &qualified_id != expected {
                    return Err(WireError::new(
                        WireErrorCode::BadRequest,
                        "capture response identifies a different terminal",
                    ));
                }
                Ok(ResponseOutcome::Capture(RemoteTerminalCapture {
                    instance_id: expected_instance.clone(),
                    qualified_id,
                    capture,
                }))
            }
            (
                WireResult::Input { terminal, outcome },
                Operation::Input {
                    terminal: expected, ..
                },
            ) => {
                if terminal.instance_id() != expected_instance {
                    return Err(WireError::new(
                        WireErrorCode::InstanceMismatch,
                        "input response terminal belongs to a different gevh instance",
                    ));
                }
                if &terminal != expected {
                    return Err(WireError::new(
                        WireErrorCode::BadRequest,
                        "input response identifies a different terminal",
                    ));
                }
                Ok(ResponseOutcome::Input(RemoteTerminalInput {
                    instance_id: expected_instance.clone(),
                    qualified_id: terminal,
                    outcome: outcome.into_domain(),
                }))
            }
            (WireResult::New { terminal, name }, Operation::New { .. }) => {
                if terminal.instance_id() != expected_instance {
                    return Err(WireError::new(
                        WireErrorCode::InstanceMismatch,
                        "new response terminal belongs to a different gevh instance",
                    ));
                }
                Ok(ResponseOutcome::New(RemoteTerminalCreated {
                    instance_id: expected_instance.clone(),
                    qualified_id: terminal,
                    name,
                }))
            }
            (WireResult::Kill { terminal }, Operation::Kill { terminal: expected }) => {
                if terminal.instance_id() != expected_instance {
                    return Err(WireError::new(
                        WireErrorCode::InstanceMismatch,
                        "kill response terminal belongs to a different gevh instance",
                    ));
                }
                if &terminal != expected {
                    return Err(WireError::new(
                        WireErrorCode::BadRequest,
                        "kill response identifies a different terminal",
                    ));
                }
                Ok(ResponseOutcome::Kill(RemoteTerminalKilled {
                    instance_id: expected_instance.clone(),
                    qualified_id: terminal,
                }))
            }
            (
                WireResult::Resize {
                    terminal,
                    previous,
                    dimensions,
                },
                Operation::Resize {
                    terminal: expected, ..
                },
            ) => {
                if terminal.instance_id() != expected_instance {
                    return Err(WireError::new(
                        WireErrorCode::InstanceMismatch,
                        "resize response terminal belongs to a different gevh instance",
                    ));
                }
                if &terminal != expected {
                    return Err(WireError::new(
                        WireErrorCode::BadRequest,
                        "resize response identifies a different terminal",
                    ));
                }
                Ok(ResponseOutcome::Resize(RemoteTerminalResized {
                    instance_id: expected_instance.clone(),
                    qualified_id: terminal,
                    previous: TerminalDimensions {
                        columns: previous.columns,
                        rows: previous.rows,
                    },
                    dimensions: TerminalDimensions {
                        columns: dimensions.columns,
                        rows: dimensions.rows,
                    },
                }))
            }
            (
                WireResult::Recording {
                    terminal,
                    recording_id,
                    path,
                    state,
                },
                Operation::Recording { terminal: expected },
            ) => {
                if terminal.instance_id() != expected_instance {
                    return Err(WireError::new(
                        WireErrorCode::InstanceMismatch,
                        "recording response terminal belongs to a different gevh instance",
                    ));
                }
                if &terminal != expected {
                    return Err(WireError::new(
                        WireErrorCode::BadRequest,
                        "recording response identifies a different terminal",
                    ));
                }
                Ok(ResponseOutcome::Recording(RemoteTerminalRecording {
                    instance_id: expected_instance.clone(),
                    qualified_id: terminal,
                    recording_id,
                    path: path.map(std::path::PathBuf::from),
                    state: state.into_domain(),
                }))
            }
            (WireResult::Stop, Operation::Stop) => Ok(ResponseOutcome::Stop(RemoteServerStopped {
                instance_id: expected_instance.clone(),
            })),
            _ => Err(WireError::new(
                WireErrorCode::BadRequest,
                "response operation does not match request",
            )),
        },
        (Some(_), Some(_)) | (None, None) => Err(WireError::new(
            WireErrorCode::BadRequest,
            "response must contain exactly one result or error",
        )),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TerminalEventPayload {
    Subscribed {
        terminals: Vec<TerminalSummary>,
    },
    Created {
        summary: TerminalSummary,
    },
    Exited {
        id: ShellId,
        exit: TerminalExit,
    },
    Removed {
        id: ShellId,
        reason: TerminalRemovedReason,
    },
    ServerStopping,
    Lagged {
        dropped: usize,
    },
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn event_status(status: TerminalStatus) -> WireStatus {
    match status {
        TerminalStatus::Running => WireStatus::Running,
        TerminalStatus::Exited => WireStatus::Exited,
        TerminalStatus::Unavailable => WireStatus::Unavailable,
    }
}

fn event_placement(placement: TerminalPlacement) -> WirePlacement {
    match placement {
        TerminalPlacement::Attached { placements } => WirePlacement::Attached { placements },
        TerminalPlacement::Detached => WirePlacement::Detached,
    }
}

fn event_exit_fields(exit: Option<&TerminalExit>) -> (Option<u32>, Option<String>, Option<String>) {
    match exit {
        Some(exit) => (
            Some(exit.effective_code()),
            exit.signal.as_ref().map(TerminalSignal::label),
            Some(exit.exited_at.clone()),
        ),
        None => (None, None, None),
    }
}

#[derive(Serialize)]
struct WireEventSummary {
    title: String,
    status: WireStatus,
    dimensions: Option<WireDimensions>,
    placement: WirePlacement,
    #[serde(skip_serializing_if = "is_false")]
    headless: bool,
    exit_code: Option<u32>,
    exit_signal: Option<String>,
    exited_at: Option<String>,
}

impl WireEventSummary {
    fn from_domain(summary: &TerminalSummary, headless: bool) -> Self {
        let (exit_code, exit_signal, exited_at) = event_exit_fields(summary.exit.as_ref());
        Self {
            title: summary.title.clone(),
            status: event_status(summary.status),
            dimensions: summary.dimensions.map(|dimensions| WireDimensions {
                columns: dimensions.columns,
                rows: dimensions.rows,
            }),
            placement: event_placement(summary.placement),
            headless,
            exit_code,
            exit_signal,
            exited_at,
        }
    }
}

#[derive(Serialize)]
pub(super) struct WireEventTerminal {
    id: String,
    instance_id: String,
    #[serde(flatten)]
    summary: WireEventSummary,
}

impl WireEventTerminal {
    pub(super) fn from_domain(
        instance_id: &InstanceId,
        summary: &TerminalSummary,
        headless: bool,
    ) -> Self {
        Self {
            id: QualifiedTerminalId::new(instance_id.clone(), summary.id).to_string(),
            instance_id: instance_id.to_string(),
            summary: WireEventSummary::from_domain(summary, headless),
        }
    }
}

#[derive(Serialize)]
struct WireEventSubscribed {
    terminals: Vec<WireEventTerminal>,
}

#[derive(Serialize)]
struct WireEventExited {
    exit_code: u32,
    exit_signal: Option<String>,
    exited_at: String,
}

#[derive(Serialize)]
struct WireEventRemoved {
    reason: &'static str,
}

#[derive(Serialize)]
struct WireEventLagged {
    dropped: usize,
}

#[derive(Serialize)]
struct WireEventEmpty {}

#[derive(Serialize)]
struct WireEventEnvelope<T: Serialize> {
    seq: u64,
    ts: String,
    instance_id: InstanceId,
    #[serde(rename = "type")]
    event_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_id: Option<String>,
    #[serde(flatten)]
    payload: T,
}

fn serialize_event_envelope<T: Serialize>(
    seq: u64,
    ts: String,
    instance_id: &InstanceId,
    event_type: &'static str,
    terminal_id: Option<String>,
    payload: T,
) -> Result<Vec<u8>, WireError> {
    let envelope = WireEventEnvelope {
        seq,
        ts,
        instance_id: instance_id.clone(),
        event_type,
        terminal_id,
        payload,
    };
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| WireError::new(WireErrorCode::Internal, error.to_string()))?;
    if bytes.is_empty() || bytes.len() > MAX_RESPONSE_FRAME_BYTES {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            "event frame exceeds the response bound",
        ));
    }
    Ok(bytes)
}

pub(super) fn serialize_event(
    instance_id: &InstanceId,
    seq: u64,
    ts: String,
    payload: &TerminalEventPayload,
    headless: bool,
) -> Result<Vec<u8>, WireError> {
    let qualified = |id: ShellId| QualifiedTerminalId::new(instance_id.clone(), id).to_string();
    match payload {
        TerminalEventPayload::Subscribed { terminals } => serialize_event_envelope(
            seq,
            ts,
            instance_id,
            "subscribed",
            None,
            WireEventSubscribed {
                terminals: terminals
                    .iter()
                    .map(|summary| WireEventTerminal::from_domain(instance_id, summary, headless))
                    .collect(),
            },
        ),
        TerminalEventPayload::Created { summary } => serialize_event_envelope(
            seq,
            ts,
            instance_id,
            "terminal_created",
            Some(qualified(summary.id)),
            WireEventSummary::from_domain(summary, headless),
        ),
        TerminalEventPayload::Exited { id, exit } => serialize_event_envelope(
            seq,
            ts,
            instance_id,
            "terminal_exited",
            Some(qualified(*id)),
            WireEventExited {
                exit_code: exit.effective_code(),
                exit_signal: exit.signal.as_ref().map(TerminalSignal::label),
                exited_at: exit.exited_at.clone(),
            },
        ),
        TerminalEventPayload::Removed { id, reason } => serialize_event_envelope(
            seq,
            ts,
            instance_id,
            "terminal_removed",
            Some(qualified(*id)),
            WireEventRemoved {
                reason: reason.as_str(),
            },
        ),
        TerminalEventPayload::ServerStopping => serialize_event_envelope(
            seq,
            ts,
            instance_id,
            "server_stopping",
            None,
            WireEventEmpty {},
        ),
        TerminalEventPayload::Lagged { dropped } => serialize_event_envelope(
            seq,
            ts,
            instance_id,
            "lagged",
            None,
            WireEventLagged { dropped: *dropped },
        ),
    }
}

pub(super) enum EventFrame {
    Event { event_type: String, body: Vec<u8> },
    Error(WireError),
}

/// Decode only the envelope. Serde skips the cell array and the caller can
/// forward the original bytes directly to stdout.
pub(super) fn decode_screen_frame(
    body: Vec<u8>,
    expected_instance: &InstanceId,
) -> Result<EventFrame, WireError> {
    #[derive(Deserialize)]
    struct Header<'a> {
        v: Option<u16>,
        seq: Option<u64>,
        #[serde(rename = "type")]
        kind: Option<&'a str>,
    }

    let bad_json =
        |error: serde_json::Error| WireError::new(WireErrorCode::BadRequest, error.to_string());
    let header: Header<'_> = serde_json::from_slice(&body).map_err(bad_json)?;
    if let Some(version) = header.v {
        let response: WireResponse = serde_json::from_slice(&body).map_err(bad_json)?;
        if version != PROTOCOL_VERSION {
            return Err(WireError::new(
                WireErrorCode::UnsupportedVersion,
                "response protocol version mismatch",
            ));
        }
        if &response.instance_id != expected_instance {
            return Err(WireError::new(
                WireErrorCode::InstanceMismatch,
                "response came from a different gevh instance",
            ));
        }
        if let (None, Some(error)) = (response.result, response.error) {
            return Ok(EventFrame::Error(error));
        }
    }
    match (header.seq, header.kind) {
        (Some(_), Some(kind)) => Ok(EventFrame::Event {
            event_type: kind.to_owned(),
            body,
        }),
        _ => Err(WireError::new(
            WireErrorCode::BadRequest,
            "screen frame is missing seq or type",
        )),
    }
}

pub(super) fn decode_event_frame(
    body: &[u8],
    expected_instance: &InstanceId,
) -> Result<EventFrame, WireError> {
    if body.len() > MAX_RESPONSE_FRAME_BYTES {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            "event frame exceeds the response bound",
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|error| WireError::new(WireErrorCode::BadRequest, error.to_string()))?;
    if value.get("v").is_some() || value.get("error").is_some() {
        let response: WireResponse = serde_json::from_value(value)
            .map_err(|error| WireError::new(WireErrorCode::BadRequest, error.to_string()))?;
        if response.v != PROTOCOL_VERSION {
            return Err(WireError::new(
                WireErrorCode::UnsupportedVersion,
                "response protocol version mismatch",
            ));
        }
        if &response.instance_id != expected_instance {
            return Err(WireError::new(
                WireErrorCode::InstanceMismatch,
                "response came from a different gevh instance",
            ));
        }
        return match (response.result, response.error) {
            (None, Some(error)) => Ok(EventFrame::Error(error)),
            _ => Err(WireError::new(
                WireErrorCode::BadRequest,
                "subscribe did not receive a structured error or event",
            )),
        };
    }
    if value
        .get("seq")
        .and_then(serde_json::Value::as_u64)
        .is_none()
    {
        return Err(WireError::new(
            WireErrorCode::BadRequest,
            "event is missing seq",
        ));
    }
    let instance_text = value
        .get("instance_id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| WireError::new(WireErrorCode::BadRequest, "event is missing instance_id"))?;
    let instance = InstanceId::parse(instance_text).ok_or_else(|| {
        WireError::new(
            WireErrorCode::BadRequest,
            "event has an invalid instance_id",
        )
    })?;
    if &instance != expected_instance {
        return Err(WireError::new(
            WireErrorCode::InstanceMismatch,
            "event came from a different gevh instance",
        ));
    }
    let event_type = value
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| WireError::new(WireErrorCode::BadRequest, "event is missing type"))?
        .to_owned();
    Ok(EventFrame::Event {
        event_type,
        body: body.to_vec(),
    })
}

#[derive(Debug)]
pub(super) enum FrameError {
    Deadline,
    Closed,
    Incomplete,
    TooLarge { declared: usize },
    Empty,
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Deadline => f.write_str("frame deadline exceeded"),
            Self::Closed => f.write_str("connection closed"),
            Self::Incomplete => f.write_str("incomplete frame"),
            Self::TooLarge { declared } => write!(f, "frame body of {declared} bytes is too large"),
            Self::Empty => f.write_str("empty frame is invalid"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for FrameError {}

fn is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

fn read_exact_deadline(
    stream: &dyn LocalStream,
    buffer: &mut [u8],
    deadline: Instant,
    frame_started: bool,
) -> Result<(), FrameError> {
    read_exact_progress(stream, buffer, deadline, frame_started, None)
}

/// Like `read_exact_deadline`, but when `stall` is set each successful
/// read pushes the deadline out by that much: the bound is on silence,
/// not on total transfer time, so a large frame that keeps arriving
/// is never cut off mid-transfer.
fn read_exact_progress(
    stream: &dyn LocalStream,
    mut buffer: &mut [u8],
    mut deadline: Instant,
    frame_started: bool,
    stall: Option<std::time::Duration>,
) -> Result<(), FrameError> {
    let mut read_any = false;
    while !buffer.is_empty() {
        if Instant::now() >= deadline {
            return Err(FrameError::Deadline);
        }
        match stream.read(buffer, deadline) {
            Ok(0) => {
                return Err(if frame_started || read_any {
                    FrameError::Incomplete
                } else {
                    FrameError::Closed
                })
            }
            Ok(read) => {
                if read > buffer.len() {
                    return Err(FrameError::Io(io::Error::other(
                        "transport returned an oversized read",
                    )));
                }
                read_any = true;
                buffer = &mut buffer[read..];
                if let Some(stall) = stall {
                    deadline = Instant::now() + stall;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if is_timeout(&error) => {
                if Instant::now() >= deadline {
                    return Err(FrameError::Deadline);
                }
            }
            Err(error) => {
                return Err(FrameError::Io(error));
            }
        }
    }
    Ok(())
}

pub(super) fn write_all_deadline(
    stream: &dyn LocalStream,
    mut buffer: &[u8],
    deadline: Instant,
) -> Result<(), FrameError> {
    while !buffer.is_empty() {
        if Instant::now() >= deadline {
            return Err(FrameError::Deadline);
        }
        match stream.write(buffer, deadline) {
            Ok(0) => return Err(FrameError::Closed),
            Ok(written) => {
                if written > buffer.len() {
                    return Err(FrameError::Io(io::Error::other(
                        "transport returned an oversized write",
                    )));
                }
                buffer = &buffer[written..];
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if is_timeout(&error) => {
                if Instant::now() >= deadline {
                    return Err(FrameError::Deadline);
                }
            }
            Err(error) => {
                return Err(FrameError::Io(error));
            }
        }
    }
    Ok(())
}

/// Read one framed body. The declared length is validated before allocating.
pub(super) fn read_frame(
    stream: &dyn LocalStream,
    max_body: usize,
    deadline: Instant,
) -> Result<Vec<u8>, FrameError> {
    let mut header = [0u8; 4];
    read_exact_deadline(stream, &mut header, deadline, false)?;
    read_frame_body(stream, max_body, deadline, header, None)
}

/// An idle workspace may wait for a new message. Once a message starts,
/// it must keep arriving: `stall_timeout` bounds silence between reads,
/// not total transfer time, so a max-size paste from a slow sender
/// completes as long as it keeps progressing.
pub(super) fn read_workspace_input(
    stream: &dyn LocalStream,
    max_body: usize,
    idle_deadline: Instant,
    stall_timeout: std::time::Duration,
) -> Result<Vec<u8>, FrameError> {
    let mut header = [0u8; 4];
    read_exact_deadline(stream, &mut header[..1], idle_deadline, false)?;
    let deadline = Instant::now() + stall_timeout;
    read_exact_progress(
        stream,
        &mut header[1..],
        deadline,
        true,
        Some(stall_timeout),
    )?;
    read_frame_body(stream, max_body, deadline, header, Some(stall_timeout))
}

fn read_frame_body(
    stream: &dyn LocalStream,
    max_body: usize,
    deadline: Instant,
    header: [u8; 4],
    stall: Option<std::time::Duration>,
) -> Result<Vec<u8>, FrameError> {
    let declared = u32::from_be_bytes(header) as usize;
    if declared == 0 {
        return Err(FrameError::Empty);
    }
    if declared > max_body {
        return Err(FrameError::TooLarge { declared });
    }
    let mut body = Vec::new();
    body.try_reserve_exact(declared)
        .map_err(|_| FrameError::Io(io::Error::other("cannot reserve frame body")))?;
    body.resize(declared, 0);
    read_exact_progress(stream, &mut body, deadline, true, stall)?;
    Ok(body)
}

/// Write one framed body with a 4-byte big-endian length prefix.
pub(super) fn write_frame(
    stream: &dyn LocalStream,
    body: &[u8],
    max_body: usize,
    deadline: Instant,
) -> Result<(), FrameError> {
    if body.is_empty() || body.len() > max_body {
        return Err(FrameError::TooLarge {
            declared: body.len(),
        });
    }
    let length = u32::try_from(body.len()).map_err(|_| FrameError::TooLarge {
        declared: body.len(),
    })?;
    let header = length.to_be_bytes();
    write_all_deadline(stream, &header, deadline)?;
    write_all_deadline(stream, body, deadline)
}
