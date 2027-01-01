//! Decode and apply the stream in order before presenting it on the host.

use std::collections::VecDeque;
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyEventKind};
use ratatui::{backend::CrosstermBackend, Terminal};
use serde::Deserialize;

use super::frames::{FrameHeader, Grid, OwnedRun, WorkspaceCell};
use super::{validate_geometry, Geometry, Input};
use crate::host_input::{copy_to_clipboard, HostInput};
use crate::ipc::attach::view::{forwarded_key, HostTerminal, CLOSE_WAIT, INPUT_POLL_INTERVAL};
use crate::ipc::attach::{AttachEnd, IDLE_READ, MAX_MESSAGE_BYTES, WRITE_TIMEOUT};
use crate::ipc::cli::events_interrupt;
use crate::ipc::client::{self, ClientError};
use crate::ipc::discovery::DiscoveredInstance;
use crate::ipc::identity::InstanceId;
use crate::ipc::protocol::{
    self, EventFrame, WireErrorCode, WireRequest, MAX_RESPONSE_FRAME_BYTES,
};
use crate::ipc::transport::LocalStream;

const MAX_PENDING_EFFECTS: usize = 256;

pub(in crate::ipc) fn run(
    instance: &DiscoveredInstance,
    timeout: Duration,
    err: &mut impl Write,
) -> Result<Option<AttachEnd>, ClientError> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other("workspace attach requires an interactive terminal").into());
    }
    let (cols, rows) = crossterm::terminal::size()?;
    let geometry = Geometry { cols, rows };
    let connection = Connection::connect(instance, geometry, timeout)?;
    writeln!(
        err,
        "Attached to workspace {} · Ctrl+] to detach",
        instance.instance_id()
    )?;
    err.flush()?;
    events_interrupt::install();
    let outcome = {
        let mut host = HostTerminal::enter()?;
        let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        drive(
            &connection,
            &mut terminal,
            host.input.as_mut().unwrap(),
            geometry,
        )
    }?;
    if outcome.is_none() {
        // Restore the host first. Wait briefly so the server can release its
        // viewer slot before the next attach.
        let deadline = Instant::now() + CLOSE_WAIT;
        if connection.send_before(Input::Detach, deadline).is_ok() {
            connection
                .mailbox
                .wait_for_end(deadline.saturating_duration_since(Instant::now()));
        }
    }
    Ok(outcome)
}

fn drive(
    connection: &Connection,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    input: &mut HostInput,
    mut geometry: Geometry,
) -> Result<Option<AttachEnd>, ClientError> {
    let size = terminal.size()?;
    let mut redraw = true;
    let mut displayed = None;
    let mut write_failure = None;
    let mut sent = if (size.width, size.height) == (geometry.cols, geometry.rows) {
        Ok(())
    } else {
        geometry = Geometry {
            cols: size.width,
            rows: size.height,
        };
        connection.send(Input::Resize {
            cols: geometry.cols,
            rows: geometry.rows,
        })
    };
    loop {
        if events_interrupt::requested() {
            return Ok(None);
        }
        match std::mem::replace(&mut sent, Ok(())) {
            Ok(()) => {}
            Err(ClientError::Io(error)) => {
                // A concurrent server stop can beat a write. Consume the
                // final frame and effects before reporting the end notice.
                write_failure = Some((Instant::now() + CLOSE_WAIT, error));
            }
            Err(error) => return Err(error),
        }
        let update = connection.mailbox.take_update();
        if let Some(grid) = update.grid {
            displayed = Some(grid);
            redraw = true;
        }
        if redraw {
            terminal.draw(|frame| {
                if let Some(grid) = &displayed {
                    grid.draw(frame);
                }
            })?;
            redraw = false;
        }
        for effect in update.effects {
            copy_to_clipboard(terminal.backend_mut(), &effect.text)?;
        }
        if let Some(end) = update.end {
            return Ok(Some(end));
        }
        if let Some((deadline, error)) = write_failure.take() {
            if Instant::now() >= deadline {
                return Err(error.into());
            }
            connection.mailbox.wait_for_output(deadline);
            write_failure = Some((deadline, error));
            continue;
        }
        if let Some(have_frame_id) = update.resync {
            sent = connection.send(Input::Resync { have_frame_id });
            continue;
        }

        let ready = input.poll(INPUT_POLL_INTERVAL)?;
        if let Some(notice) = input.take_notice() {
            return Err(ClientError::protocol(WireErrorCode::InputRejected, notice));
        }
        if ready {
            match host_message(input.read()?, displayed.as_deref()) {
                Some(Input::Detach) => return Ok(None),
                Some(Input::Resize { cols, rows }) => {
                    if geometry != (Geometry { cols, rows }) {
                        geometry = Geometry { cols, rows };
                        redraw = true;
                        sent = connection.send(Input::Resize { cols, rows });
                    }
                }
                Some(message) => sent = connection.send(message),
                None => {}
            }
        }
    }
}

fn host_message(event: Event, displayed: Option<&Grid>) -> Option<Input> {
    match event {
        Event::Key(event) => match forwarded_key(event) {
            Some(event) => Some(Input::Key { event }),
            None if event.kind != KeyEventKind::Release => Some(Input::Detach),
            None => None,
        },
        Event::Mouse(event) => {
            let grid = displayed?;
            Some(Input::Mouse {
                event,
                displayed_frame_id: grid.frame_id(),
                hit_revision: grid.hit_revision(),
            })
        }
        Event::Paste(text) => Some(Input::Paste { text }),
        Event::Resize(cols, rows) => Some(Input::Resize { cols, rows }),
        _ => None,
    }
}

struct Connection {
    stream: Arc<dyn LocalStream>,
    mailbox: Arc<Mailbox>,
    reader: Option<JoinHandle<()>>,
}

impl Connection {
    fn connect(
        instance: &DiscoveredInstance,
        size: Geometry,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        validate_geometry(size.cols, size.rows).map_err(ClientError::Protocol)?;
        let request = WireRequest::attach_workspace(
            instance.instance_id(),
            serde_json::to_string(&size).map_err(bad_json)?,
        );
        let (stream, instance, first) =
            client::subscribe(instance, request, timeout, true)?.into_parts();
        let subscribed: Subscribed = serde_json::from_slice(&first).map_err(bad_json)?;
        if subscribed.instance_id != instance {
            return Err(ClientError::protocol(
                WireErrorCode::InstanceMismatch,
                "workspace instance mismatch",
            ));
        }
        if subscribed.seq != 1 || subscribed.size != size {
            return Err(malformed(
                "invalid workspace subscription sequence or geometry",
            ));
        }
        let mailbox = Arc::new(Mailbox::default());
        let reader_stream = Arc::clone(&stream);
        let reader_mailbox = Arc::clone(&mailbox);
        let reader = thread::Builder::new()
            .name("gevh-workspace-frames".into())
            .spawn(move || {
                let end =
                    match read_stream(reader_stream.as_ref(), &instance, size, &reader_mailbox) {
                        Ok(StreamEnd::Stopping) => AttachEnd::Stopping,
                        Ok(StreamEnd::Detached) => AttachEnd::Detached,
                        Err(error) => AttachEnd::Error(error),
                    };
                reader_mailbox.set_end(end);
            })?;
        Ok(Self {
            stream,
            mailbox,
            reader: Some(reader),
        })
    }

    fn send(&self, input: Input) -> Result<(), ClientError> {
        self.send_before(input, Instant::now() + WRITE_TIMEOUT)
    }

    fn send_before(&self, input: Input, deadline: Instant) -> Result<(), ClientError> {
        input.validate().map_err(ClientError::Protocol)?;
        let body = protocol::serialize_bounded(&input, MAX_MESSAGE_BYTES)
            .map_err(ClientError::Protocol)?;
        protocol::write_frame(self.stream.as_ref(), &body, MAX_MESSAGE_BYTES, deadline)
            .map_err(client::map_frame_error)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stream.cancel();
        let mut queue = self.mailbox.queue.lock().unwrap();
        queue.closed = true;
        self.mailbox.changed.notify_all();
        drop(queue);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[derive(Default)]
struct Update {
    grid: Option<Arc<Grid>>,
    effects: Vec<Effect>,
    end: Option<AttachEnd>,
    resync: Option<u64>,
}

#[derive(Default)]
struct Queue {
    grid: Option<Arc<Grid>>,
    applied_id: u64,
    effects: VecDeque<Effect>,
    effect_bytes: usize,
    end: Option<AttachEnd>,
    closed: bool,
    resync: Option<u64>,
}

#[derive(Default)]
struct Mailbox {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Mailbox {
    fn publish(&self, grid: Arc<Grid>) {
        let mut queue = self.queue.lock().unwrap();
        queue.applied_id = grid.frame_id();
        queue.grid = Some(grid);
        queue.resync = None;
        self.changed.notify_all();
    }

    fn push_effect(&self, effect: Effect) -> Result<(), ClientError> {
        let mut queue = self.queue.lock().unwrap();
        while !queue.closed {
            if queue.effects.len() < MAX_PENDING_EFFECTS
                && queue.effect_bytes + effect.text.len() <= MAX_RESPONSE_FRAME_BYTES
            {
                queue.effect_bytes += effect.text.len();
                queue.effects.push_back(effect);
                self.changed.notify_all();
                return Ok(());
            }
            if queue
                .effects
                .front()
                .is_none_or(|front| front.after_frame_id > queue.applied_id)
            {
                return Err(ClientError::protocol(
                    WireErrorCode::TooLarge,
                    "workspace clipboard effects exceeded the queue limit while waiting for resync",
                ));
            }
            queue = self.changed.wait(queue).unwrap();
        }
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "workspace viewer closed").into())
    }

    fn set_end(&self, end: AttachEnd) {
        self.queue.lock().unwrap().end = Some(end);
        self.changed.notify_all();
    }

    fn wait_for_end(&self, timeout: Duration) {
        let queue = self.queue.lock().unwrap();
        drop(
            self.changed
                .wait_timeout_while(queue, timeout, |queue| queue.end.is_none()),
        );
    }

    fn wait_for_output(&self, deadline: Instant) {
        let queue = self.queue.lock().unwrap();
        drop(self.changed.wait_timeout_while(
            queue,
            deadline.saturating_duration_since(Instant::now()),
            |queue| {
                queue.end.is_none()
                    && queue.grid.is_none()
                    && queue
                        .effects
                        .front()
                        .is_none_or(|effect| effect.after_frame_id > queue.applied_id)
            },
        ));
    }

    fn take_update(&self) -> Update {
        let mut queue = self.queue.lock().unwrap();
        let mut update = Update {
            grid: queue.grid.take(),
            end: queue.end.take(),
            resync: queue.resync.take(),
            ..Update::default()
        };
        while queue
            .effects
            .front()
            .is_some_and(|effect| effect.after_frame_id <= queue.applied_id)
        {
            let effect = queue.effects.pop_front().unwrap();
            queue.effect_bytes -= effect.text.len();
            update.effects.push(effect);
        }
        if !update.effects.is_empty() {
            self.changed.notify_one();
        }
        update
    }
}

#[derive(Deserialize)]
struct Subscribed {
    seq: u64,
    instance_id: InstanceId,
    #[serde(flatten)]
    size: Geometry,
}

#[derive(Deserialize)]
struct Keyframe {
    #[serde(flatten)]
    header: FrameHeader,
    lines: Vec<Vec<WorkspaceCell>>,
}

#[derive(Deserialize)]
struct Delta {
    #[serde(flatten)]
    header: FrameHeader,
    base_frame_id: u64,
    runs: Vec<OwnedRun>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum EffectKind {
    Clipboard,
}

#[derive(Deserialize)]
struct Effect {
    effect_id: u64,
    after_frame_id: u64,
    #[serde(rename = "kind")]
    _kind: EffectKind,
    text: String,
}

struct Apply {
    grid: Option<Arc<Grid>>,
    size: Geometry,
    resync_pending: bool,
    effect_id: u64,
    effect_frame: u64,
}

impl Apply {
    fn new(size: Geometry) -> Self {
        Self {
            grid: None,
            size,
            resync_pending: false,
            effect_id: 0,
            effect_frame: 0,
        }
    }

    fn frame_id(&self) -> u64 {
        self.grid.as_ref().map_or(0, |grid| grid.frame_id())
    }

    fn keyframe(&mut self, body: &[u8]) -> bool {
        let Ok(Keyframe { header, lines }) = serde_json::from_slice(body) else {
            return false;
        };
        if header.frame_id <= self.frame_id()
            || self
                .grid
                .as_ref()
                .is_some_and(|grid| header.hit_revision < grid.hit_revision())
            || (self.grid.is_none()
                && !self.resync_pending
                && (header.cols, header.rows) != (self.size.cols, self.size.rows))
        {
            return false;
        }
        let Some(grid) = Grid::from_keyframe(header, lines) else {
            return false;
        };
        self.grid = Some(Arc::new(grid));
        self.resync_pending = false;
        true
    }

    fn delta(&mut self, body: &[u8]) -> bool {
        if self.resync_pending {
            return false;
        }
        let Ok(Delta {
            header,
            base_frame_id,
            runs,
        }) = serde_json::from_slice(body)
        else {
            return false;
        };
        self.grid.as_mut().is_some_and(|grid| {
            base_frame_id == grid.frame_id()
                && Arc::make_mut(grid).apply(base_frame_id, header, runs)
        })
    }

    fn frame(&mut self, kind: &str, body: &[u8], mailbox: &Mailbox) {
        let applied = if kind == "keyframe" {
            self.keyframe(body)
        } else {
            self.delta(body)
        };
        if applied {
            mailbox.publish(Arc::clone(self.grid.as_ref().unwrap()));
        } else if !std::mem::replace(&mut self.resync_pending, true) {
            // Only the host writes input. Recovery must not park the reader
            // behind a backpressured input write or delay a final keyframe.
            mailbox.queue.lock().unwrap().resync = Some(self.frame_id());
        }
    }

    fn effect(&mut self, body: &[u8], mailbox: &Mailbox) -> Result<(), ClientError> {
        let effect: Effect = serde_json::from_slice(body).map_err(bad_json)?;
        if effect.effect_id > 0 && effect.effect_id <= self.effect_id {
            return Ok(());
        }
        if self.effect_id.checked_add(1) != Some(effect.effect_id)
            || effect.after_frame_id == 0
            || effect.after_frame_id < self.effect_frame
            || (!self.resync_pending && effect.after_frame_id != self.frame_id())
        {
            return Err(malformed("invalid workspace clipboard effect order"));
        }
        self.effect_id = effect.effect_id;
        self.effect_frame = effect.after_frame_id;
        mailbox.push_effect(effect)
    }
}

enum StreamEnd {
    Stopping,
    Detached,
}

fn read_stream(
    stream: &dyn LocalStream,
    instance: &InstanceId,
    size: Geometry,
    mailbox: &Mailbox,
) -> Result<StreamEnd, ClientError> {
    #[derive(Deserialize)]
    struct Sequence {
        seq: u64,
    }
    let mut apply = Apply::new(size);
    let mut seq = 1u64;
    loop {
        let body =
            protocol::read_frame(stream, MAX_RESPONSE_FRAME_BYTES, Instant::now() + IDLE_READ)
                .map_err(|error| match client::map_frame_error(error) {
                    ClientError::Io(error) => {
                        ClientError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, error))
                    }
                    error => error,
                })?;
        let (kind, body) =
            match protocol::decode_screen_frame(body, instance).map_err(ClientError::Protocol)? {
                EventFrame::Error(error) => return Err(ClientError::Protocol(error)),
                EventFrame::Event { event_type, body } => (event_type, body),
            };
        let next = serde_json::from_slice::<Sequence>(&body)
            .map_err(bad_json)?
            .seq;
        if seq.checked_add(1) != Some(next) {
            return Err(malformed("workspace stream sequence gap"));
        }
        seq = next;
        match kind.as_str() {
            "keyframe" | "delta" => apply.frame(&kind, &body, mailbox),
            "effect" => apply.effect(&body, mailbox)?,
            "server_stopping" if apply.frame_id() > 0 && apply.frame_id() >= apply.effect_frame => {
                return Ok(StreamEnd::Stopping);
            }
            "detached" if apply.frame_id() > 0 && apply.frame_id() >= apply.effect_frame => {
                return Ok(StreamEnd::Detached);
            }
            _ => return Err(malformed("invalid workspace stream message")),
        }
    }
}

fn bad_json(error: serde_json::Error) -> ClientError {
    malformed(error.to_string())
}

fn malformed(message: impl Into<String>) -> ClientError {
    ClientError::protocol(WireErrorCode::BadRequest, message)
}

#[cfg(test)]
mod tests;
