//! App-thread rendering and a bounded handoff to one workspace writer.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Condvar, Mutex};

use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Size};
use ratatui::Terminal;
use serde::Deserialize;

use super::attach;
use super::protocol::{WireError, WireErrorCode, MAX_RESPONSE_FRAME_BYTES};
use crate::app::{HitRects, WorkspaceMouseTargets};
use crate::App;

pub(super) mod frames;

const MAX_PENDING_RENDERS: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Geometry {
    pub cols: u16,
    pub rows: u16,
}

impl Geometry {
    pub fn parse(text: Option<&str>) -> Result<Self, WireError> {
        let geometry: Self = serde_json::from_str(text.unwrap_or_default()).map_err(|_| {
            WireError::new(
                WireErrorCode::BadRequest,
                "workspace attach text must contain a JSON object with cols and rows",
            )
        })?;
        attach::validate_geometry(geometry.cols, geometry.rows)?;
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
    Error(WireError),
    Closed,
}

#[derive(Default)]
struct Mailbox {
    initialized: bool,
    resize: Option<Geometry>,
    resync: bool,
    renders: VecDeque<Render>,
    end: Option<Output>,
}

pub(super) struct Viewer {
    initial: Geometry,
    mailbox: Mutex<Mailbox>,
    ready: Condvar,
}

impl Viewer {
    pub fn new(initial: Geometry) -> Self {
        Self {
            initial,
            mailbox: Mutex::new(Mailbox::default()),
            ready: Condvar::new(),
        }
    }

    pub fn resize(&self, geometry: Geometry) {
        self.mailbox.lock().unwrap().resize = Some(geometry);
    }

    pub fn resync(&self) {
        let mut mailbox = self.mailbox.lock().unwrap();
        mailbox.resync = true;
        for render in &mut mailbox.renders {
            render.keyframe = true;
        }
    }

    pub fn fail(&self, error: WireError) {
        let mut mailbox = self.mailbox.lock().unwrap();
        if mailbox.end.is_none() {
            mailbox.end = Some(Output::Error(error));
            self.ready.notify_one();
        }
    }

    pub fn close(&self) {
        let mut mailbox = self.mailbox.lock().unwrap();
        let renders = std::mem::take(&mut mailbox.renders);
        mailbox.end = Some(Output::Closed);
        drop(mailbox);
        self.ready.notify_one();
        drop(renders);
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
        let effects = mailbox
            .renders
            .iter()
            .flat_map(|item| item.effects.iter())
            .chain(&render.effects);
        let effect_bytes = effects.fold(0usize, |bytes, text| bytes.saturating_add(text.len()));
        if effect_bytes > MAX_RESPONSE_FRAME_BYTES
            || (!replace && mailbox.renders.len() >= MAX_PENDING_RENDERS)
        {
            mailbox.end = Some(Output::Error(WireError::new(
                WireErrorCode::TooLarge,
                "workspace clipboard effect queue overflow",
            )));
            self.ready.notify_one();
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
}

impl Renderer {
    pub fn render(&mut self, app: &mut App, viewer: &Viewer, dirty: bool, stopping: bool) {
        if let Err(error) = self.try_render(app, viewer, dirty, stopping) {
            viewer.fail(error);
        }
    }

    fn try_render(
        &mut self,
        app: &mut App,
        viewer: &Viewer,
        dirty: bool,
        stopping: bool,
    ) -> Result<(), WireError> {
        let (initial, resize, resync) = {
            let mut mailbox = viewer.mailbox.lock().unwrap();
            if mailbox.end.is_some() {
                return Ok(());
            }
            if mailbox.initialized {
                (
                    false,
                    mailbox.resize.take(),
                    std::mem::take(&mut mailbox.resync),
                )
            } else {
                (true, Some(viewer.initial), false)
            }
        };
        let keyframe = initial || resize.is_some() || resync;
        if !(dirty || keyframe || stopping) {
            return Ok(());
        }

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
