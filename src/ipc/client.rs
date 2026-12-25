//! Local IPC client and request/response exchange.

use std::io;
use std::time::{Duration, Instant};

use super::discovery::{self, DiscoveredInstance};
use super::identity::QualifiedTerminalId;
use super::protocol::{
    self, FrameError, Operation, RemoteTerminalCapture, RemoteTerminalList, ResponseOutcome,
    WireError, WireErrorCode, WireRequest, MAX_REQUEST_FRAME_BYTES, MAX_RESPONSE_FRAME_BYTES,
};
use super::transport;

pub const DEFAULT_CLIENT_TIMEOUT: Duration = Duration::from_secs(2);
pub const DISCOVERY_PROBE_TIMEOUT: Duration = Duration::from_millis(300);

#[derive(Debug)]
pub enum ClientError {
    Io(io::Error),
    Protocol(WireError),
    Operation(WireError),
}

impl ClientError {
    pub fn wire_error(&self) -> Option<&WireError> {
        match self {
            Self::Protocol(error) | Self::Operation(error) => Some(error),
            Self::Io(_) => None,
        }
    }

    fn protocol(code: WireErrorCode, message: impl Into<String>) -> Self {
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

fn map_frame_error(error: FrameError) -> ClientError {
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
        ResponseOutcome::Capture(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "list request received a capture response",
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
        ResponseOutcome::List(_) => Err(ClientError::protocol(
            WireErrorCode::BadRequest,
            "capture request received a list response",
        )),
    }
}
