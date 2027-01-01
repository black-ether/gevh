//! App-thread rendering and a bounded handoff to one workspace writer.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Size};
use ratatui::Terminal;
use serde::{Deserialize, Serialize};

use super::attach;
use super::protocol::{WireError, WireErrorCode, MAX_RESPONSE_FRAME_BYTES};
use crate::app::{HitRects, WorkspaceMouseTargets};
use crate::host_input::MAX_PASTE_BYTES;
use crate::App;

pub(super) mod frames;
pub(super) mod view;

#[cfg(test)]
mod tests;

pub(super) const MAX_PENDING_RENDERS: usize = 4;
const MAX_PENDING_INPUTS: usize = 128;
const MAX_INPUTS_PER_POLL: usize = 32;
const INPUT_PEER_POLL: Duration = Duration::from_millis(25);

pub(super) fn validate_geometry(cols: u16, rows: u16) -> Result<(), WireError> {
    crate::validate_terminal_geometry(cols, rows)
        .map_err(|error| WireError::new(WireErrorCode::InvalidGeometry, error))?;
    if usize::from(cols) * usize::from(rows) > frames::MAX_WORKSPACE_CELLS {
        return Err(WireError::new(
            WireErrorCode::InvalidGeometry,
            format!(
                "geometry {cols}x{rows} exceeds the workspace keyframe cell limit of {}",
                frames::MAX_WORKSPACE_CELLS
            ),
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Geometry {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Input {
    Key {
        event: KeyEvent,
    },
    Mouse {
        event: MouseEvent,
        displayed_frame_id: u64,
        hit_revision: u64,
    },
    Paste {
        text: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Resync {
        have_frame_id: u64,
    },
    Detach,
}

impl Input {
    pub fn validate(&self) -> Result<(), WireError> {
        match self {
            Self::Resize { cols, rows } => validate_geometry(*cols, *rows),
            Self::Paste { text } => attach::validate_paste(text),
            _ => Ok(()),
        }
    }

    fn paste_bytes(&self) -> usize {
        match self {
            Self::Paste { text } => text.len(),
            _ => 0,
        }
    }

    fn supersedes(&self, previous: &Self) -> bool {
        match (self, previous) {
            (Self::Resize { .. }, Self::Resize { .. }) => true,
            (
                Self::Mouse {
                    event,
                    hit_revision,
                    ..
                },
                Self::Mouse {
                    event: last,
                    hit_revision: last_revision,
                    ..
                },
            ) => {
                matches!(event.kind, MouseEventKind::Moved | MouseEventKind::Drag(_))
                    && event.kind == last.kind
                    && event.modifiers == last.modifiers
                    && hit_revision == last_revision
            }
            _ => false,
        }
    }
}

impl Geometry {
    pub fn parse(text: Option<&str>) -> Result<Self, WireError> {
        let geometry: Self = serde_json::from_str(text.unwrap_or_default()).map_err(|_| {
            WireError::new(
                WireErrorCode::BadRequest,
                "workspace attach text must contain a JSON object with cols and rows",
            )
        })?;
        validate_geometry(geometry.cols, geometry.rows)?;
        Ok(geometry)
    }
}

pub(super) struct Render {
    pub frame_id: u64,
    pub hit_revision: u64,
    pub cursor: Option<(u16, u16)>,
    pub buffer: Buffer,
    pub effects: Vec<String>,
    pub keyframe: bool,
    pub stopping: bool,
    initial: bool,
}

pub(super) enum Output {
    Render(Render),
    Stopping,
    Detached,
    Error(WireError),
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RenderActivity {
    pub more_pending: bool,
    pub handled_input: bool,
}

#[derive(Default)]
struct Mailbox {
    initialized: bool,
    inputs: VecDeque<Input>,
    paste_bytes: usize,
    resync: bool,
    renders: VecDeque<Render>,
    end: Option<Output>,
}

pub(super) struct Viewer {
    initial: Geometry,
    mailbox: Mutex<Mailbox>,
    ready: Condvar,
    input_space: Condvar,
}

impl Viewer {
    pub fn new(initial: Geometry) -> Self {
        Self {
            initial,
            mailbox: Mutex::new(Mailbox::default()),
            ready: Condvar::new(),
            input_space: Condvar::new(),
        }
    }

    #[cfg(test)]
    fn enqueue(&self, input: Input) -> bool {
        self.enqueue_until(input, Instant::now() + attach::WRITE_TIMEOUT, || false)
            .unwrap()
    }

    pub fn enqueue_until(
        &self,
        input: Input,
        deadline: Instant,
        peer_closed: impl Fn() -> bool,
    ) -> Result<bool, WireError> {
        let mut mailbox = self.mailbox.lock().unwrap();
        let bytes = input.paste_bytes();
        // A full queue pauses the socket reader. The app thread never waits
        // for input and keys/pastes keep their place in the stream.
        loop {
            if mailbox.end.is_some() {
                return Ok(false);
            }
            if let Some(tail) = mailbox
                .inputs
                .back_mut()
                .filter(|tail| input.supersedes(tail))
            {
                *tail = input;
                crate::activity::notify();
                return Ok(true);
            }
            if mailbox.inputs.len() < MAX_PENDING_INPUTS
                && mailbox.paste_bytes + bytes <= MAX_PASTE_BYTES
            {
                mailbox.paste_bytes += bytes;
                mailbox.inputs.push_back(input);
                crate::activity::notify();
                return Ok(true);
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err(WireError::new(
                    WireErrorCode::Busy,
                    "workspace input queue did not drain",
                ));
            }
            let (next, elapsed) = self
                .input_space
                .wait_timeout(mailbox, wait.min(INPUT_PEER_POLL))
                .unwrap();
            mailbox = next;
            if elapsed.timed_out() {
                drop(mailbox);
                if peer_closed() {
                    return Ok(false);
                }
                mailbox = self.mailbox.lock().unwrap();
            }
        }
    }

    pub fn detach(&self) -> bool {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_some() {
            return false;
        }
        if !mailbox.initialized && mailbox.inputs.is_empty() {
            // Before the first frame, there cannot be an input in dispatch.
            self.close_locked(mailbox);
            false
        } else {
            // A single control notice can follow a full input queue.
            mailbox.inputs.push_back(Input::Detach);
            crate::activity::notify();
            true
        }
    }

    fn pop_input(&self) -> Option<Input> {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_some() {
            return None;
        }
        let input = mailbox.inputs.pop_front()?;
        mailbox.paste_bytes -= input.paste_bytes();
        self.input_space.notify_one();
        Some(input)
    }

    pub fn resync(&self) {
        let mut mailbox = self.mailbox.lock().unwrap();
        mailbox.resync = true;
        for render in &mut mailbox.renders {
            render.keyframe = true;
        }
        crate::activity::notify();
    }

    pub fn fail(&self, error: WireError) {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_none() {
            mailbox.end = Some(Output::Error(error));
            self.ready.notify_one();
            self.input_space.notify_one();
            crate::activity::notify();
        }
    }

    pub fn close(&self) {
        self.close_locked(self.mailbox.lock().unwrap());
    }

    fn finish_detach(&self) {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_none() {
            // Drain output already published by earlier input, then
            // release the connection. No detach frame is sent.
            mailbox.end = Some(Output::Closed);
            self.ready.notify_one();
            crate::activity::notify();
        }
    }

    pub fn detach_from_server(&self) {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_none() {
            mailbox.inputs.clear();
            mailbox.paste_bytes = 0;
            mailbox.end = Some(Output::Detached);
            self.ready.notify_one();
            self.input_space.notify_one();
            crate::activity::notify();
        }
    }

    pub fn reader_closed(&self) {
        let mailbox = self.mailbox.lock().unwrap();
        // Once shutdown or a structured error is queued, the writer owns
        // the end of the stream. A read-side EOF must not truncate it.
        if mailbox.end.is_none() {
            self.close_locked(mailbox);
        }
    }

    fn close_locked(&self, mut mailbox: std::sync::MutexGuard<'_, Mailbox>) {
        let renders = std::mem::take(&mut mailbox.renders);
        let inputs = std::mem::take(&mut mailbox.inputs);
        mailbox.paste_bytes = 0;
        mailbox.end = Some(Output::Closed);
        drop(mailbox);
        self.ready.notify_one();
        self.input_space.notify_one();
        crate::activity::notify();
        drop(renders);
        drop(inputs);
    }

    pub fn next_output(&self) -> Output {
        let mut mailbox = self
            .ready
            .wait_while(self.mailbox.lock().unwrap(), |mailbox| {
                mailbox.renders.is_empty() && mailbox.end.is_none()
            })
            .unwrap();
        if let Some(render) = mailbox.renders.pop_front() {
            Output::Render(render)
        } else {
            mailbox.end.replace(Output::Closed).unwrap()
        }
    }

    fn publish(&self, mut render: Render) {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_some() {
            return;
        }
        let replace = mailbox
            .renders
            .back()
            .is_some_and(|tail| !tail.initial && tail.effects.is_empty());
        // Reserve one final render and its own effect budget on shutdown.
        // Earlier clipboard barriers must still drain in order.
        let effects = mailbox
            .renders
            .iter()
            .filter(|_| !render.stopping)
            .flat_map(|item| item.effects.iter())
            .chain(&render.effects);
        let effect_bytes = effects.fold(0usize, |bytes, text| bytes.saturating_add(text.len()));
        if effect_bytes > MAX_RESPONSE_FRAME_BYTES
            || (!render.stopping && !replace && mailbox.renders.len() >= MAX_PENDING_RENDERS)
        {
            mailbox.end = Some(Output::Error(WireError::new(
                WireErrorCode::TooLarge,
                "workspace clipboard effect queue overflow",
            )));
            self.ready.notify_one();
            self.input_space.notify_one();
            crate::activity::notify();
            return;
        }
        // A frame with effects is a barrier. Only a pending, effect-free tail
        // can be replaced, and its replacement must establish a new base.
        let superseded = if replace {
            render.keyframe = true;
            mailbox.renders.pop_back()
        } else {
            None
        };
        mailbox.initialized = true;
        if render.stopping {
            mailbox.end = Some(Output::Stopping);
            self.input_space.notify_one();
        }
        mailbox.renders.push_back(render);
        drop(mailbox);
        self.ready.notify_one();
        drop(superseded);
    }
}

#[derive(Default)]
pub(super) struct Renderer {
    terminal: Option<Terminal<RenderSurface>>,
    frame_id: u64,
    hit_revision: u64,
    last_targets: Option<WorkspaceMouseTargets>,
    last_hits: HitRects,
    gesture: Option<(MouseButton, MouseEvent)>,
}

impl Renderer {
    pub fn release_mouse(&mut self, app: &mut App) {
        if let Some((button, event)) = self.gesture.take() {
            app.cancel_workspace_mouse(MouseEvent {
                kind: MouseEventKind::Up(button),
                ..event
            });
        }
    }

    pub fn render(
        &mut self,
        app: &mut App,
        viewer: &Viewer,
        dirty: bool,
        stopping: bool,
    ) -> RenderActivity {
        match self.update(app, viewer, dirty, stopping) {
            Ok(activity) => activity,
            Err(error) => {
                viewer.fail(error);
                RenderActivity::default()
            }
        }
    }

    fn update(
        &mut self,
        app: &mut App,
        viewer: &Viewer,
        dirty: bool,
        stopping: bool,
    ) -> Result<RenderActivity, WireError> {
        if app.take_detach_request() {
            viewer.detach_from_server();
            return Ok(RenderActivity {
                handled_input: true,
                ..RenderActivity::default()
            });
        }
        let (initial, resync) = {
            let mut mailbox = viewer.mailbox.lock().unwrap();
            if mailbox.end.is_some() {
                return Ok(RenderActivity::default());
            }
            (!mailbox.initialized, std::mem::take(&mut mailbox.resync))
        };
        if initial {
            self.release_mouse(app);
        }
        if initial || resync || dirty || stopping {
            self.draw(
                app,
                viewer,
                initial.then_some(viewer.initial),
                initial,
                resync,
                stopping,
            )?;
        }
        if initial || stopping {
            return Ok(RenderActivity::default());
        }
        let mut handled_input = false;
        for _ in 0..MAX_INPUTS_PER_POLL {
            let Some(input) = viewer.pop_input() else {
                return Ok(RenderActivity {
                    more_pending: false,
                    handled_input,
                });
            };
            handled_input = true;
            self.dispatch(app, viewer, input)?;
            if app.quit {
                return Ok(RenderActivity {
                    more_pending: false,
                    handled_input: true,
                });
            }
        }
        Ok(RenderActivity {
            more_pending: true,
            handled_input,
        })
    }

    fn dispatch(&mut self, app: &mut App, viewer: &Viewer, input: Input) -> Result<(), WireError> {
        let height = app.hits.wall.height.max(1);
        match input {
            Input::Resize { cols, rows } => {
                // Keep a pinned button through resize. Drag/release coordinates
                // are interpreted using the newly rendered geometry.
                return self.draw(
                    app,
                    viewer,
                    Some(Geometry { cols, rows }),
                    false,
                    false,
                    false,
                );
            }
            Input::Key { event } if event.kind != KeyEventKind::Release => {
                app.handle_key(event, height);
                if app.take_detach_request() {
                    viewer.detach_from_server();
                    return Ok(());
                }
            }
            Input::Mouse {
                event,
                displayed_frame_id,
                hit_revision,
            } if self.accept_mouse(event, displayed_frame_id, hit_revision) => {
                app.handle_mouse(event, height);
                if event.kind == MouseEventKind::Moved {
                    return Ok(());
                }
            }
            Input::Paste { text } => app.handle_paste(&text),
            Input::Detach => {
                viewer.finish_detach();
                return Ok(());
            }
            _ => return Ok(()),
        }
        if app.take_detach_request() {
            viewer.detach_from_server();
            return Ok(());
        }
        if !app.quit {
            self.draw(app, viewer, None, false, false, false)?;
        }
        Ok(())
    }

    fn accept_mouse(&mut self, event: MouseEvent, frame_id: u64, revision: u64) -> bool {
        if frame_id == 0 || frame_id > self.frame_id {
            return false;
        }
        let held = self.gesture.map(|(button, _)| button);
        match event.kind {
            MouseEventKind::Drag(button) if held == Some(button) => {
                self.gesture = Some((button, event));
                true
            }
            MouseEventKind::Up(button) if held == Some(button) => {
                self.gesture = None;
                true
            }
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) => false,
            _ if revision != self.hit_revision => false,
            MouseEventKind::Down(button) => {
                self.gesture = Some((button, event));
                true
            }
            _ => true,
        }
    }

    fn draw(
        &mut self,
        app: &mut App,
        viewer: &Viewer,
        resize: Option<Geometry>,
        initial: bool,
        resync: bool,
        stopping: bool,
    ) -> Result<(), WireError> {
        // The viewer may have sent a resync just as the server stopped
        // dispatching input. A final keyframe can always close that gap.
        let keyframe = initial || resize.is_some() || resync || stopping;
        if let Some(geometry) = resize {
            let size = Size::new(geometry.cols, geometry.rows);
            if self
                .terminal
                .as_ref()
                .is_none_or(|terminal| terminal.backend().size != size)
            {
                app.clear_rendered_selection();
                app.hits = Default::default();
                app.invalidate_wall_geometry();
            }
            if let Some(terminal) = &mut self.terminal {
                terminal.backend_mut().size = size;
            } else {
                self.terminal = Some(Terminal::new(RenderSurface::new(size)).unwrap());
            }
        }
        let terminal = self.terminal.as_mut().expect("first render sets geometry");
        let buffer = terminal
            .draw(|frame| crate::ui::draw(frame, app))
            .unwrap()
            .buffer
            .clone();
        let targets = app.workspace_mouse_targets();
        if self.last_targets.as_ref() != Some(&targets)
            || !self.last_hits.same_mouse_targets(&app.hits)
        {
            advance_id(&mut self.hit_revision)?;
            self.last_targets = Some(targets);
            self.last_hits = app.hits.clone();
            for surface in &mut self.last_hits.detail_surfaces {
                surface.logical_lines = None;
            }
            for link in &mut self.last_hits.file_links {
                link.text.clear();
            }
        }
        let effects = [
            app.take_selection_copy().map(str::to_owned),
            app.take_markdown_copy(),
            app.take_clipboard_copy(),
        ]
        .into_iter()
        .flatten()
        .collect();
        viewer.publish(Render {
            frame_id: advance_id(&mut self.frame_id)?,
            hit_revision: self.hit_revision,
            cursor: terminal.backend().cursor,
            buffer,
            effects,
            initial,
            keyframe,
            stopping,
        });
        Ok(())
    }
}

pub(super) fn advance_id(id: &mut u64) -> Result<u64, WireError> {
    *id = id.checked_add(1).ok_or_else(|| {
        WireError::new(
            WireErrorCode::Internal,
            "workspace stream identifier exhausted",
        )
    })?;
    Ok(*id)
}

// The completed frame supplies the full buffer, including cells skipped by
// Ratatui's backend diff. The backend only needs to record the cursor.
struct RenderSurface {
    size: Size,
    cursor: Option<(u16, u16)>,
}

impl RenderSurface {
    fn new(size: Size) -> Self {
        Self { size, cursor: None }
    }
}

impl Backend for RenderSurface {
    type Error = Infallible;

    fn draw<'a, I>(&mut self, _cells: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        Ok(())
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.cursor = None;
        Ok(())
    }

    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        Ok(self.cursor.unwrap_or_default().into())
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Self::Error> {
        let position = position.into();
        self.cursor = Some((position.x, position.y));
        Ok(())
    }

    fn clear(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn clear_region(&mut self, _region: ClearType) -> Result<(), Self::Error> {
        Ok(())
    }

    fn size(&self) -> Result<Size, Self::Error> {
        Ok(self.size)
    }

    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        Ok(WindowSize {
            columns_rows: self.size,
            pixels: Size::default(),
        })
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}
