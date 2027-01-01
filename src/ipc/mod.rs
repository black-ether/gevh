//! Local-only IPC transport and instance discovery for terminal access.
//!
//! The transport boundary is local stream framing over Unix domain sockets or
//! Windows named pipes. Transport workers only parse/validate/serialize and
//! exchange bounded messages with a non-blocking dispatcher; they never access
//! application, workspace or emulator state.
//!
//! Same-user trust boundary: endpoint authorization restricts access to
//! processes running as the current local user. Terminal content can be
//! sensitive and is not encrypted between processes of the same user.

mod app;
mod attach;
mod cli;
mod client;
mod discovery;
mod frames;
mod identity;
mod protocol;
mod server;
mod transcript;
mod transport;
mod workspace;

#[cfg(test)]
pub(crate) use transport::LocalStream;
#[cfg(windows)]
pub(crate) use transport::{
    create_owned_directory, create_owned_directory_all, create_owned_file_new,
};

pub use app::{
    AppIpc, DispatchReport, WorkspaceRenderReport, APP_IPC_POLL_INTERVAL,
    MAX_DISPATCH_PER_ITERATION,
};
pub use cli::{
    parse_terminal_command, run_attach_cli, run_default_workspace, run_terminal_cli,
    run_terminal_cli_with, terminal_help, CliConfig, CliParseError, TerminalCommand,
    EXIT_DISCOVERY, EXIT_INPUT_CANCELLED, EXIT_INPUT_FAILED, EXIT_INPUT_REJECTED,
    EXIT_INPUT_UNKNOWN, EXIT_NO_INSTANCES, EXIT_NO_TERMINALS, EXIT_OK, EXIT_RECORDING_DISABLED,
    EXIT_RECORDING_FAILED, EXIT_RECORDING_MISSING, EXIT_REQUEST, EXIT_STALE, EXIT_TIMEOUT,
    EXIT_UNAVAILABLE, EXIT_USAGE, INVENTORY_AGGREGATE_TIMEOUT, INVENTORY_INSTANCE_TIMEOUT,
    TRANSCRIPT_DEFAULT_TAIL_LINES,
};

#[cfg(test)]
pub(crate) use attach::{
    subscribe as subscribe_attach, write_message as write_attach_message, AttachConnection,
    AttachEnd, AttachMessage, AttachScreen,
};
#[cfg(test)]
pub(crate) use cli::{report_attach_outcome, run_attach_cli_with};
#[allow(unused_imports)]
pub(crate) use client::{read_event_stream, subscribe_events, EventStream, EventStreamRead};
#[cfg(test)]
pub(crate) use client::{read_frame_stream, subscribe_frames};
pub use client::{
    request_capture, request_capture_status, request_input, request_kill, request_list,
    request_list_status, request_new_terminal, request_recording, request_resize, request_stop,
    request_transcript, ClientError, InputRequestError, DEFAULT_CLIENT_TIMEOUT,
    DISCOVERY_PROBE_TIMEOUT,
};
pub use discovery::{
    discover_instances, discover_instances_in, DiscoveredInstance, DiscoveryError,
    DiscoveryIncomplete, DiscoveryOutcome, InstanceDescriptor,
};
pub use identity::{
    InstanceId, QualifiedIdError, QualifiedTerminalId, TerminalReference, TerminalReferenceError,
    TerminalSelector, TerminalSelectorError, MIN_INSTANCE_PREFIX_LEN,
};
pub use protocol::{
    Operation, OperationResult, RemoteServerStopped, RemoteTerminal, RemoteTerminalCapture,
    RemoteTerminalCreated, RemoteTerminalInput, RemoteTerminalKilled, RemoteTerminalList,
    RemoteTerminalRecording, RemoteTerminalResized, WireError, WireErrorCode,
    MAX_CONCURRENT_CONNECTIONS, MAX_DESCRIPTOR_BYTES, MAX_DISCOVERY_ENTRIES,
    MAX_LIST_RESPONSE_BYTES, MAX_PENDING_REQUESTS, MAX_PENDING_RESPONSES, MAX_REQUEST_FRAME_BYTES,
    MAX_RESPONSE_FRAME_BYTES, MAX_SUBSCRIBERS, MAX_SUBSCRIBER_QUEUE_BYTES,
    MAX_SUBSCRIBER_QUEUE_EVENTS, MAX_TRANSPORT_WORKERS, PROTOCOL_VERSION,
};
pub use server::{
    PendingOperation, PendingSubscription, RespondOutcome, ServerDispatcher, ServerError,
    TerminalServer, DEFAULT_CONNECTION_DEADLINE,
};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::stalled_probe_artifact;
