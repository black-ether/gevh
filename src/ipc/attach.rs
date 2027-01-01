//! The duplex attach protocol and client connection. Presentation consumes a
//! replaceable screen slot and an ordered end notice.

use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, MouseEvent};
use serde::{Deserialize, Serialize};

use super::client::{self, ClientError};
use super::discovery::DiscoveredInstance;
use super::frames::MAX_FRAME_CELLS;
use super::identity::{InstanceId, QualifiedTerminalId};
use super::protocol::{
    self, EventFrame, WireError, WireErrorCode, WireRequest, MAX_RESPONSE_FRAME_BYTES,
};
use super::transport::LocalStream;
use crate::host_input::MAX_PASTE_BYTES;
use crate::pty::ScreenCell;
use crate::ShellId;

pub(super) mod view;

pub(super) const IDLE_READ: Duration = Duration::from_secs(24 * 60 * 60);
pub(super) const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
// Valid paste text needs at most two JSON bytes per original UTF-8 byte.
pub(super) const MAX_MESSAGE_BYTES: usize = 2 * MAX_PASTE_BYTES + 128;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum AttachMessage {
    Key { event: KeyEvent },
    Mouse { event: MouseEvent },
    Paste { text: String },
    Resize { cols: u16, rows: u16 },
    Detach,
}

impl AttachMessage {
    fn validate(&self) -> Result<(), WireError> {
        match self {
            Self::Paste { text } => validate_paste(text),
            _ => Ok(()),
        }
    }
}

pub(super) fn validate_paste(text: &str) -> Result<(), WireError> {
    if text.len() > MAX_PASTE_BYTES {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            format!("paste exceeds the {MAX_PASTE_BYTES}-byte input limit"),
        ));
    }
    crate::pty::validate_paste_text(text)
        .map_err(|error| WireError::new(WireErrorCode::InputRejected, error.reason()))
}

pub(super) fn validate_geometry(cols: u16, rows: u16) -> Result<(), WireError> {
    crate::validate_terminal_geometry(cols, rows)
        .map_err(|error| WireError::new(WireErrorCode::InvalidGeometry, error))?;
    if usize::from(cols.max(2)) * usize::from(rows) > MAX_FRAME_CELLS {
        return Err(WireError::new(
            WireErrorCode::TooLarge,
            format!("geometry {cols}x{rows} exceeds the screen frame cell limit"),
        ));
    }
    Ok(())
}

pub(super) struct AttachRequest {
    pub id: ShellId,
    pub message: AttachMessage,
    pub active: Arc<AtomicBool>,
    pub reply: mpsc::SyncSender<Result<(), WireError>>,
}

pub(super) enum ReadInputError {
    Gone,
    Protocol(WireError),
}

pub(super) fn read_message(stream: &dyn LocalStream) -> Result<AttachMessage, ReadInputError> {
    let body = protocol::read_frame(stream, MAX_MESSAGE_BYTES, Instant::now() + IDLE_READ)
        .map_err(|error| match client::map_frame_error(error) {
            ClientError::Protocol(error) => ReadInputError::Protocol(error),
            _ => ReadInputError::Gone,
        })?;
    let message: AttachMessage = serde_json::from_slice(&body).map_err(|error| {
        ReadInputError::Protocol(WireError::new(
            WireErrorCode::BadRequest,
            format!(
                "invalid attach input at line {}, column {}",
                error.line(),
                error.column()
            ),
        ))
    })?;
    message.validate().map_err(ReadInputError::Protocol)?;
    Ok(message)
}

pub(crate) struct AttachScreen {
    pub cols: u16,
    pub rows: u16,
    pub cursor: Option<(u16, u16)>,
    pub lines: Vec<Vec<ScreenCell>>,
}

#[derive(Debug)]
pub(crate) enum AttachEnd {
    Exited { code: u32, signal: Option<String> },
    Stopping,
    Detached,
    Error(ClientError),
}

#[derive(Default)]
pub(crate) struct AttachUpdate {
    pub screen: Option<AttachScreen>,
    pub end: Option<AttachEnd>,
}

#[derive(Default)]
struct Mailbox {
    update: Mutex<AttachUpdate>,
    changed: Condvar,
}

pub(crate) struct AttachConnection {
    title: String,
    stream: Arc<dyn LocalStream>,
    mailbox: Arc<Mailbox>,
    reader: Option<JoinHandle<()>>,
}

impl AttachConnection {
    pub(crate) fn connect(
        instance: &DiscoveredInstance,
        target: &QualifiedTerminalId,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        #[derive(Deserialize)]
        struct Subscribed {
            terminal: Terminal,
        }
        #[derive(Deserialize)]
        struct Terminal {
            id: String,
            title: String,
        }
        let subscription = subscribe(instance, target, timeout)?;
        let (stream, instance_id, first) = subscription.into_parts();
        let first: Subscribed = serde_json::from_slice(&first)
            .map_err(|error| ClientError::Protocol(bad_json(error)))?;
        if first.terminal.id != target.to_string() {
            return Err(ClientError::Protocol(WireError::new(
                WireErrorCode::UnknownTerminal,
                "attach subscription returned a different terminal",
            )));
        }

        let mailbox = Arc::new(Mailbox::default());
        let reader_stream = Arc::clone(&stream);
        let reader_mailbox = Arc::clone(&mailbox);
        let reader = thread::Builder::new()
            .name("gevh-attach-frames".into())
            .spawn(move || read_screens(reader_stream.as_ref(), &instance_id, &reader_mailbox))?;
        Ok(Self {
            title: first.terminal.title,
            stream,
            mailbox,
            reader: Some(reader),
        })
    }

    pub(super) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn send(&mut self, message: AttachMessage) -> Result<(), ClientError> {
        write_message(self.stream.as_ref(), message)
    }

    pub(crate) fn take_update(&self) -> AttachUpdate {
        std::mem::take(&mut *self.mailbox.update.lock().unwrap())
    }

    pub(crate) fn wait_for_end(&self, timeout: Duration) -> AttachUpdate {
        let update = self.mailbox.update.lock().unwrap();
        let (mut update, _) = self
            .mailbox
            .changed
            .wait_timeout_while(update, timeout, |update| update.end.is_none())
            .unwrap();
        std::mem::take(&mut *update)
    }
}

pub(crate) fn write_message(
    stream: &dyn LocalStream,
    message: AttachMessage,
) -> Result<(), ClientError> {
    message.validate().map_err(ClientError::Protocol)?;
    let body =
        protocol::serialize_bounded(&message, MAX_MESSAGE_BYTES).map_err(ClientError::Protocol)?;
    protocol::write_frame(
        stream,
        &body,
        MAX_MESSAGE_BYTES,
        Instant::now() + WRITE_TIMEOUT,
    )
    .map_err(client::map_frame_error)
}

pub(crate) fn subscribe(
    instance: &DiscoveredInstance,
    target: &QualifiedTerminalId,
    timeout: Duration,
) -> Result<client::EventStream, ClientError> {
    client::subscribe(instance, WireRequest::attach(target), timeout, true)
}

impl Drop for AttachConnection {
    fn drop(&mut self) {
        self.stream.cancel();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn read_screens(stream: &dyn LocalStream, instance: &InstanceId, mailbox: &Mailbox) {
    let end = loop {
        match read_screen(stream, instance) {
            Ok(Ok(screen)) => mailbox.update.lock().unwrap().screen = Some(screen),
            Ok(Err(end)) => break end,
            Err(error) => break AttachEnd::Error(error),
        }
    };
    mailbox.update.lock().unwrap().end = Some(end);
    mailbox.changed.notify_all();
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MessageKind {
    Frame,
    TerminalExited,
    ServerStopping,
}

// This derives directly into the cell array. An internally tagged serde
// enum would buffer the array before handing it to the frame variant.
#[derive(Deserialize)]
struct ScreenMessage {
    #[serde(rename = "type")]
    kind: Option<MessageKind>,
    seq: Option<u64>,
    cols: Option<u16>,
    rows: Option<u16>,
    cursor: Option<(u16, u16)>,
    lines: Option<Vec<Vec<ScreenCell>>>,
    exit_code: Option<u32>,
    exit_signal: Option<String>,
}

fn read_screen(
    stream: &dyn LocalStream,
    instance: &InstanceId,
) -> Result<Result<AttachScreen, AttachEnd>, ClientError> {
    let body = protocol::read_frame(stream, MAX_RESPONSE_FRAME_BYTES, Instant::now() + IDLE_READ)
        .map_err(client::map_frame_error)?;
    let message: ScreenMessage =
        serde_json::from_slice(&body).map_err(|error| ClientError::Protocol(bad_json(error)))?;
    let malformed = || {
        ClientError::Protocol(WireError::new(
            WireErrorCode::BadRequest,
            "invalid attach screen message",
        ))
    };
    if message.kind.is_none() {
        return match protocol::decode_screen_frame(body, instance).map_err(ClientError::Protocol)? {
            EventFrame::Error(error) => Err(ClientError::Protocol(error)),
            _ => Err(malformed()),
        };
    }
    match (message.kind, message.seq) {
        (Some(MessageKind::Frame), Some(_)) => {
            let (cols, rows, lines) = match (message.cols, message.rows, message.lines) {
                (Some(cols), Some(rows), Some(lines))
                    if lines.len() == usize::from(rows)
                        && lines.iter().all(|line| line.len() == usize::from(cols)) =>
                {
                    (cols, rows, lines)
                }
                _ => return Err(malformed()),
            };
            Ok(Ok(AttachScreen {
                cols,
                rows,
                cursor: message.cursor,
                lines,
            }))
        }
        (Some(MessageKind::TerminalExited), Some(_)) => Ok(Err(AttachEnd::Exited {
            code: message.exit_code.ok_or_else(malformed)?,
            signal: message.exit_signal,
        })),
        (Some(MessageKind::ServerStopping), Some(_)) => Ok(Err(AttachEnd::Stopping)),
        _ => Err(malformed()),
    }
}

fn bad_json(error: serde_json::Error) -> WireError {
    WireError::new(WireErrorCode::BadRequest, error.to_string())
}
