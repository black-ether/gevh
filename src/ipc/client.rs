//! Local IPC client and request/response exchange.

use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::discovery::{self, DiscoveredInstance};
use super::identity::{InstanceId, QualifiedTerminalId};
use super::protocol::{
    self, EventFrame, FrameError, Operation, RemoteServerStopped, RemoteTerminalCapture,
    RemoteTerminalCreated, RemoteTerminalInput, RemoteTerminalKilled, RemoteTerminalList,
    RemoteTerminalRecording, RemoteTerminalResized, ResponseOutcome, WireError, WireErrorCode,
    WireRequest, WireResponse, MAX_REQUEST_FRAME_BYTES, MAX_RESPONSE_FRAME_BYTES,
};
use super::transport;
use crate::{TerminalCreateOptions, TerminalInputAction};

pub const DEFAULT_CLIENT_TIMEOUT: Duration = Duration::from_secs(2);
pub const DISCOVERY_PROBE_TIMEOUT: Duration = Duration::from_millis(300);

#[derive(Debug)]
pub enum ClientError {
    Io(io::Error),
    Protocol(WireError),
    Operation(WireError),
}

/// Input-request failure preserves whether the request could have been
/// delivered. Once the complete request frame was sent, a lost response can
/// never be treated as non-delivery or retried automatically.
#[derive(Debug)]
pub enum InputRequestError {
    NotDelivered(ClientError),
    Unknown(ClientError),
}

impl InputRequestError {
    pub fn client_error(&self) -> &ClientError {
        match self {
            Self::NotDelivered(error) | Self::Unknown(error) => error,
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(_))
    }
}

impl std::fmt::Display for InputRequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDelivered(error) => write!(f, "{error}"),
            Self::Unknown(error) => write!(f, "delivery outcome unknown: {error}"),
        }
    }
}

impl std::error::Error for InputRequestError {}

impl ClientError {
    pub fn wire_error(&self) -> Option<&WireError> {
        match self {
            Self::Protocol(error) | Self::Operation(error) => Some(error),
            Self::Io(_) => None,
        }
    }

    pub(super) fn protocol(code: WireErrorCode, message: impl Into<String>) -> Self {
        Self::Protocol(WireError::new(code, message))
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Protocol(error) | Self::Operation(error) => {
                write!(f, "{}: {}", error.code_name(), error.message)
            }
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl WireError {
    fn code_name(&self) -> &'static str {
        WireErrorCode::name(self.code)
    }
}

impl WireErrorCode {
    pub fn name(self) -> &'static str {
        match self {
            Self::BadRequest => "bad_request",
            Self::UnsupportedVersion => "unsupported_version",
            Self::InstanceMismatch => "instance_mismatch",
            Self::UnknownOperation => "unknown_operation",
            Self::InvalidTerminalId => "invalid_terminal_id",
            Self::UnknownTerminal => "unknown_terminal",
            Self::UnavailableTerminal => "unavailable_terminal",
            Self::ExitedTerminal => "exited_terminal",
            Self::InputRejected => "input_rejected",
            Self::InvalidName => "invalid_name",
            Self::NameConflict => "name_conflict",
            Self::InvalidWorkingDirectory => "invalid_working_directory",
            Self::InvalidGeometry => "invalid_geometry",
            Self::SpawnFailed => "spawn_failed",
            Self::EmulatorUnavailable => "emulator_unavailable",
            Self::CaptureGeometryLimit => "capture_geometry_limit",
            Self::CaptureWorkLimit => "capture_work_limit",
            Self::CaptureTextLimit => "capture_text_limit",
            Self::CaptureAllocationFailed => "capture_allocation_failed",
            Self::TooLarge => "too_large",
            Self::Busy => "busy",
            Self::Internal => "internal",
        }
    }
}

pub(super) fn map_frame_error(error: FrameError) -> ClientError {
    match error {
        FrameError::Deadline => ClientError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "local IPC deadline exceeded",
        )),
        FrameError::Closed => ClientError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "gevh instance closed the connection",
        )),
        FrameError::Incomplete => ClientError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "incomplete IPC frame",
        )),
        FrameError::TooLarge { declared } => ClientError::Protocol(WireError::new(
            WireErrorCode::TooLarge,
            format!("frame body of {declared} bytes exceeds the bound"),
        )),
        FrameError::Empty => {
            ClientError::Protocol(WireError::new(WireErrorCode::BadRequest, "empty frame"))
        }
        FrameError::Io(error) => ClientError::Io(error),
    }
}

fn exchange(
    instance: &DiscoveredInstance,
    request: WireRequest,
    operation: &Operation,
    timeout: Duration,
) -> Result<ResponseOutcome, ClientError> {
    if timeout.is_zero() {
        return Err(ClientError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "local IPC deadline exceeded",
        )));
    }
    instance.validate()?;
    discovery::validate_descriptor_socket(instance.descriptor())?;
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
        ClientError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "timeout overflow",
        ))
    })?;
    let stream = transport::connect(instance.endpoint(), deadline)?;
    let body = protocol::encode_request(&request).map_err(ClientError::Protocol)?;
    protocol::write_frame(stream.as_ref(), &body, MAX_REQUEST_FRAME_BYTES, deadline)
        .map_err(map_frame_error)?;
    let body = protocol::read_frame(stream.as_ref(), MAX_RESPONSE_FRAME_BYTES, deadline)
        .map_err(map_frame_error)?;
    let outcome = protocol::decode_response(&body, instance.instance_id(), operation)
        .map_err(ClientError::Protocol)?;
    stream.cancel();
    Ok(outcome)
}

pub fn request_list(
    instance: &DiscoveredInstance,
    timeout: Duration,
) -> Result<RemoteTerminalList, ClientError> {
    let operation = Operation::List;
    let request = WireRequest::list(instance.instance_id());
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::List(list) => Ok(list),
        ResponseOutcome::Capture(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::New(_)
        | ResponseOutcome::Kill(_)
        | ResponseOutcome::Resize(_)
        | ResponseOutcome::Recording(_)
        | ResponseOutcome::Stop(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "list request received a mismatched response",
        )),
    }
}

pub fn request_capture(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<RemoteTerminalCapture, ClientError> {
    let operation = Operation::Capture {
        terminal: terminal.clone(),
    };
    let request = WireRequest::capture(terminal);
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::Capture(capture) => Ok(capture),
        ResponseOutcome::List(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::New(_)
        | ResponseOutcome::Kill(_)
        | ResponseOutcome::Resize(_)
        | ResponseOutcome::Recording(_)
        | ResponseOutcome::Stop(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "capture request received a mismatched response",
        )),
    }
}

/// List terminals including structured exit status when the server supports
/// the additive `list_status` operation. Older servers answer
/// `unknown_operation`; fall back to the legacy `list` shape and report no
/// exit status rather than inventing one.
pub fn request_list_status(
    instance: &DiscoveredInstance,
    timeout: Duration,
) -> Result<RemoteTerminalList, ClientError> {
    let started = Instant::now();
    let operation = Operation::ListStatus;
    let request = WireRequest::list_status(instance.instance_id());
    match exchange(instance, request, &operation, timeout) {
        Ok(ResponseOutcome::List(list)) => Ok(list),
        Ok(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "list_status request received a mismatched response",
        )),
        Err(ClientError::Protocol(error)) if error.code == WireErrorCode::UnknownOperation => {
            request_list(instance, timeout.saturating_sub(started.elapsed()))
        }
        Err(error) => Err(error),
    }
}

/// Capture a terminal including structured exit status when the server
/// supports the additive `capture_status` operation, falling back to the
/// legacy `capture` shape on older servers.
pub fn request_capture_status(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<RemoteTerminalCapture, ClientError> {
    let started = Instant::now();
    let operation = Operation::CaptureStatus {
        terminal: terminal.clone(),
    };
    let request = WireRequest::capture_status(terminal);
    match exchange(instance, request, &operation, timeout) {
        Ok(ResponseOutcome::Capture(capture)) => Ok(capture),
        Ok(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "capture_status request received a mismatched response",
        )),
        Err(ClientError::Protocol(error)) if error.code == WireErrorCode::UnknownOperation => {
            request_capture(
                instance,
                terminal,
                timeout.saturating_sub(started.elapsed()),
            )
        }
        Err(error) => Err(error),
    }
}

/// Create a detached terminal in a running instance.
pub fn request_new_terminal(
    instance: &DiscoveredInstance,
    options: &TerminalCreateOptions,
    timeout: Duration,
) -> Result<RemoteTerminalCreated, ClientError> {
    let operation = Operation::New {
        options: options.clone(),
    };
    let request = WireRequest::new_terminal(instance.instance_id(), options)
        .map_err(ClientError::Protocol)?;
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::New(created) => Ok(created),
        ResponseOutcome::List(_)
        | ResponseOutcome::Capture(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::Kill(_)
        | ResponseOutcome::Resize(_)
        | ResponseOutcome::Recording(_)
        | ResponseOutcome::Stop(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "new request received a mismatched response",
        )),
    }
}

/// Terminate one terminal in a running instance.
pub fn request_kill(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<RemoteTerminalKilled, ClientError> {
    let operation = Operation::Kill {
        terminal: terminal.clone(),
    };
    let request = WireRequest::kill(terminal);
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::Kill(killed) => Ok(killed),
        ResponseOutcome::List(_)
        | ResponseOutcome::Capture(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::New(_)
        | ResponseOutcome::Resize(_)
        | ResponseOutcome::Recording(_)
        | ResponseOutcome::Stop(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "kill request received a mismatched response",
        )),
    }
}

/// Resize one terminal in a running instance.
pub fn request_resize(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    columns: u16,
    rows: u16,
    timeout: Duration,
) -> Result<RemoteTerminalResized, ClientError> {
    let operation = Operation::Resize {
        terminal: terminal.clone(),
        columns,
        rows,
    };
    let request = WireRequest::resize(terminal, columns, rows).map_err(ClientError::Protocol)?;
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::Resize(resized) => Ok(resized),
        ResponseOutcome::List(_)
        | ResponseOutcome::Capture(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::New(_)
        | ResponseOutcome::Kill(_)
        | ResponseOutcome::Recording(_)
        | ResponseOutcome::Stop(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "resize request received a mismatched response",
        )),
    }
}

/// Return one terminal's recording identity, path and state without streaming
/// the recording contents over IPC.
pub fn request_recording(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<RemoteTerminalRecording, ClientError> {
    let operation = Operation::Recording {
        terminal: terminal.clone(),
    };
    let request = WireRequest::recording(terminal);
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::Recording(recording) => Ok(recording),
        ResponseOutcome::List(_)
        | ResponseOutcome::Capture(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::New(_)
        | ResponseOutcome::Kill(_)
        | ResponseOutcome::Resize(_)
        | ResponseOutcome::Stop(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "recording request received a mismatched response",
        )),
    }
}

/// Alias matching the `terminal transcript` CLI verb.
pub fn request_transcript(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<RemoteTerminalRecording, ClientError> {
    request_recording(instance, terminal, timeout)
}

/// Stop a running gevh instance and wait for its structured acknowledgement.
pub fn request_stop(
    instance: &DiscoveredInstance,
    timeout: Duration,
) -> Result<RemoteServerStopped, ClientError> {
    let operation = Operation::Stop;
    let request = WireRequest::stop(instance.instance_id());
    match exchange(instance, request, &operation, timeout)? {
        ResponseOutcome::Stop(stopped) => Ok(stopped),
        ResponseOutcome::List(_)
        | ResponseOutcome::Capture(_)
        | ResponseOutcome::Input(_)
        | ResponseOutcome::New(_)
        | ResponseOutcome::Kill(_)
        | ResponseOutcome::Resize(_)
        | ResponseOutcome::Recording(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "stop request received a mismatched response",
        )),
    }
}

/// Established event stream. The first frame is the `subscribed` snapshot
/// event; subsequent frames are live events until the server closes the
/// stream or the client cancels it.
pub(crate) struct EventStream {
    stream: Arc<dyn transport::LocalStream>,
    instance_id: InstanceId,
    first_body: Vec<u8>,
}

impl EventStream {
    pub(crate) fn into_parts(self) -> (Arc<dyn transport::LocalStream>, InstanceId, Vec<u8>) {
        (self.stream, self.instance_id, self.first_body)
    }
}

pub(crate) enum EventStreamRead {
    Event { event_type: String, body: Vec<u8> },
    Closed,
    Error(ClientError),
}

/// Subscribe to one instance's terminal lifecycle event stream. The initial
/// request and first `subscribed` frame use the request deadline; once
/// established the stream has no request deadline.
pub(crate) fn subscribe_events(
    instance: &DiscoveredInstance,
    timeout: Duration,
) -> Result<EventStream, ClientError> {
    subscribe(
        instance,
        WireRequest::subscribe(instance.instance_id()),
        timeout,
        false,
    )
}

pub(crate) fn subscribe_frames(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<EventStream, ClientError> {
    subscribe(
        instance,
        WireRequest::subscribe_frames(terminal),
        timeout,
        true,
    )
}

pub(super) fn subscribe(
    instance: &DiscoveredInstance,
    request: WireRequest,
    timeout: Duration,
    screen: bool,
) -> Result<EventStream, ClientError> {
    if timeout.is_zero() {
        return Err(ClientError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "local IPC deadline exceeded",
        )));
    }
    instance.validate()?;
    discovery::validate_descriptor_socket(instance.descriptor())?;
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
        ClientError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "timeout overflow",
        ))
    })?;
    let stream = transport::connect(instance.endpoint(), deadline)?;
    let body = protocol::encode_request(&request).map_err(ClientError::Protocol)?;
    protocol::write_frame(stream.as_ref(), &body, MAX_REQUEST_FRAME_BYTES, deadline)
        .map_err(map_frame_error)?;
    let body = protocol::read_frame(stream.as_ref(), MAX_RESPONSE_FRAME_BYTES, deadline)
        .map_err(map_frame_error)?;
    match decode_subscription(body, instance.instance_id(), screen) {
        Ok(EventFrame::Error(error)) => {
            stream.cancel();
            Err(ClientError::Protocol(error))
        }
        Ok(EventFrame::Event { event_type, body }) if event_type == "subscribed" => {
            Ok(EventStream {
                stream,
                instance_id: instance.instance_id().clone(),
                first_body: body,
            })
        }
        Ok(EventFrame::Event { .. }) => {
            stream.cancel();
            Err(ClientError::protocol(
                WireErrorCode::BadRequest,
                "subscribe stream did not start with a subscribed event",
            ))
        }
        Err(error) => {
            stream.cancel();
            Err(ClientError::Protocol(error))
        }
    }
}

/// Read the next event frame from an established subscription.
pub(crate) fn read_event_stream(
    stream: &Arc<dyn transport::LocalStream>,
    expected_instance: &InstanceId,
    timeout: Duration,
) -> EventStreamRead {
    read_subscription(stream, expected_instance, timeout, false)
}

pub(crate) fn read_frame_stream(
    stream: &Arc<dyn transport::LocalStream>,
    expected_instance: &InstanceId,
    timeout: Duration,
) -> EventStreamRead {
    read_subscription(stream, expected_instance, timeout, true)
}

fn decode_subscription(
    body: Vec<u8>,
    expected_instance: &InstanceId,
    screen: bool,
) -> Result<EventFrame, WireError> {
    if screen {
        protocol::decode_screen_frame(body, expected_instance)
    } else {
        protocol::decode_event_frame(&body, expected_instance)
    }
}

fn read_subscription(
    stream: &Arc<dyn transport::LocalStream>,
    expected_instance: &InstanceId,
    timeout: Duration,
    screen: bool,
) -> EventStreamRead {
    let deadline = match Instant::now().checked_add(timeout) {
        Some(deadline) => deadline,
        None => {
            return EventStreamRead::Error(ClientError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "timeout overflow",
            )))
        }
    };
    let body = match protocol::read_frame(stream.as_ref(), MAX_RESPONSE_FRAME_BYTES, deadline) {
        Ok(body) => body,
        Err(FrameError::Closed) => return EventStreamRead::Closed,
        Err(error) => return EventStreamRead::Error(map_frame_error(error)),
    };
    match decode_subscription(body, expected_instance, screen) {
        Ok(EventFrame::Event { event_type, body }) => EventStreamRead::Event { event_type, body },
        Ok(EventFrame::Error(error)) => EventStreamRead::Error(ClientError::Protocol(error)),
        Err(error) => EventStreamRead::Error(ClientError::Protocol(error)),
    }
}

/// Submit one terminal input operation and wait for its structured delivery
/// outcome. Transport failure before the request frame is sent is not
/// delivery; any transport or response loss after sending is unknown.
pub fn request_input(
    instance: &DiscoveredInstance,
    terminal: &QualifiedTerminalId,
    action: TerminalInputAction,
    timeout: Duration,
) -> Result<RemoteTerminalInput, InputRequestError> {
    use InputRequestError::{NotDelivered, Unknown};

    if timeout.is_zero() {
        return Err(NotDelivered(ClientError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "local IPC deadline exceeded",
        ))));
    }
    instance
        .validate()
        .map_err(|error| NotDelivered(error.into()))?;
    discovery::validate_descriptor_socket(instance.descriptor())
        .map_err(|error| NotDelivered(error.into()))?;
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
        NotDelivered(ClientError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "timeout overflow",
        )))
    })?;
    let stream = transport::connect(instance.endpoint(), deadline)
        .map_err(|error| NotDelivered(error.into()))?;
    let request = WireRequest::input_text(terminal, action.clone());
    let body = protocol::encode_request(&request)
        .map_err(|error| NotDelivered(ClientError::Protocol(error)))?;
    protocol::write_frame(stream.as_ref(), &body, MAX_REQUEST_FRAME_BYTES, deadline)
        .map_err(|error| Unknown(map_frame_error(error)))?;
    let body = protocol::read_frame(stream.as_ref(), MAX_RESPONSE_FRAME_BYTES, deadline)
        .map_err(|error| Unknown(map_frame_error(error)))?;
    let response: WireResponse = match serde_json::from_slice(&body) {
        Ok(response) => response,
        Err(error) => {
            return Err(Unknown(ClientError::Protocol(WireError::new(
                WireErrorCode::BadRequest,
                error.to_string(),
            ))))
        }
    };
    if response.v != protocol::PROTOCOL_VERSION {
        return Err(NotDelivered(ClientError::Protocol(WireError::new(
            WireErrorCode::UnsupportedVersion,
            "response protocol version mismatch",
        ))));
    }
    if &response.instance_id != instance.instance_id() {
        return Err(NotDelivered(ClientError::Protocol(WireError::new(
            WireErrorCode::InstanceMismatch,
            "response came from a different gevh instance",
        ))));
    }
    if let Some(error) = response.error {
        return Err(NotDelivered(ClientError::Protocol(error)));
    }
    let operation = Operation::Input {
        terminal: terminal.clone(),
        action,
    };
    match protocol::decode_response(&body, instance.instance_id(), &operation) {
        Ok(ResponseOutcome::Input(input)) => {
            stream.cancel();
            Ok(input)
        }
        Ok(_) => Err(Unknown(ClientError::protocol(
            WireErrorCode::BadRequest,
            "input request received a mismatched response",
        ))),
        Err(error) => Err(Unknown(ClientError::Protocol(error))),
    }
}
