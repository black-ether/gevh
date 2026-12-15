use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DetailId {
    Demo(u64),
    Imported(String),
    Input {
        round: String,
        source: crate::context::Source,
    },
}

#[derive(Default)]
pub(crate) struct TextViewport {
    pub(crate) metadata: bool,
    content_scroll: u16,
    pub(super) event: Option<DetailId>,
    pub(super) scroll: u16,
    pub(super) page: u16,
    pub(super) max_scroll: u16,
}

impl TextViewport {
    pub(crate) fn show(&mut self, event: Option<DetailId>) {
        if self.event != event {
            *self = Self {
                event,
                ..Self::default()
            };
        }
    }

    pub(crate) fn fit(&mut self, page: u16, max_scroll: usize) -> u16 {
        self.page = page;
        self.max_scroll = max_scroll.min(usize::from(u16::MAX)) as u16;
        self.scroll = self.scroll.min(self.max_scroll);
        self.scroll
    }

    pub(super) fn scroll_by(&mut self, rows: i16) {
        self.scroll = self.scroll.saturating_add_signed(rows).min(self.max_scroll);
    }

    pub(super) fn handle_scroll_key(&mut self, code: KeyCode) -> bool {
        self.scroll = match code {
            KeyCode::Char('j') => self.scroll.saturating_add(1),
            KeyCode::Char('k') => self.scroll.saturating_sub(1),
            KeyCode::PageUp => self.scroll.saturating_sub(self.page),
            KeyCode::PageDown => self.scroll.saturating_add(self.page),
            KeyCode::Home => 0,
            KeyCode::End => self.max_scroll,
            _ => return false,
        }
        .min(self.max_scroll);
        true
    }
}

#[derive(Default)]
pub(crate) struct DetailView {
    pub(crate) live: bool,
    pub(crate) pinned: Option<DetailId>,
    pub(crate) viewport: TextViewport,
}

impl App {
    // Detail indices refer to demo events or Execution activities, even when
    // following an input. An input's owner is its model, never a similar tile.
    //
    // An unpinned Detail reads the Session view input last reached, so two Details
    // show the wall the user was just working in instead of an ambiguous global
    // selection. Pinned and Live are unchanged.
    pub(crate) fn detail_event_index(&self, pane: crate::bsp::PaneId) -> Option<usize> {
        let view = self.views.get(self.default_view_id()?);
        if self
            .details
            .get(&pane)
            .is_none_or(|v| !v.live && v.pinned.is_none())
            && !view.in_context
        {
            return view.sel.filter(|&i| i < self.slots(view));
        }
        match self.detail_id(pane)? {
            DetailId::Demo(id) => self.events().iter().position(|e| e.id == id),
            DetailId::Imported(id) => self.wall_ids().iter().position(|x| *x == id),
            DetailId::Input { round, source } => {
                self.context().slot(&round, Some(source))?;
                self.wall_ids().iter().position(|x| *x == round)
            }
        }
    }

    pub(super) fn detail_event(&self, pane: crate::bsp::PaneId) -> Option<&Event> {
        self.detail_event_index(pane)
            .and_then(|index| self.events().get(index))
    }

    pub(super) fn detail_id(&self, pane: crate::bsp::PaneId) -> Option<DetailId> {
        if self.details.get(&pane).is_some_and(|v| v.live) {
            return self.live_id();
        }
        if let Some(id) = self.details.get(&pane).and_then(|v| v.pinned.as_ref()) {
            return match id {
                DetailId::Demo(i) if !self.events().iter().any(|e| e.id == *i) => None,
                DetailId::Imported(i) if !self.wall_ids().contains(i) => None,
                _ => Some(id.clone()),
            };
        }
        let view = self.views.get(self.default_view_id()?);
        view.sel
            .filter(|&i| i < self.slots(view))
            .map(|i| self.slot_id(view.id(), i))
    }

    pub(crate) fn detail_input(
        &self,
        pane: crate::bsp::PaneId,
    ) -> Option<crate::context::Input<'_>> {
        let DetailId::Input { round, source } = self.detail_id(pane)? else {
            return None;
        };
        self.context()
            .input(self.snapshot()?, self.context().slot(&round, Some(source))?)
    }

    pub(crate) fn prepare_detail(&mut self, pane: crate::bsp::PaneId) -> &mut DetailView {
        let mut event = self.detail_id(pane);
        if event.is_none() && self.playback().is_none() {
            // A pin whose event disappeared becomes a Follow view.
            if let Some(view) = self.details.get_mut(&pane) {
                view.pinned = None;
            }
            event = self.detail_id(pane);
        }
        let view = self.details.entry(pane).or_default();
        view.viewport.show(event);
        view
    }

    /// Sets the initial output offset for a headless Detail render.
    pub fn set_detail_scroll(&mut self, pane: crate::bsp::PaneId, scroll: u16) {
        self.prepare_detail(pane).viewport.scroll = scroll;
    }

    pub(super) fn toggle_metadata(&mut self, pane: crate::bsp::PaneId) {
        let view = &mut self.prepare_detail(pane).viewport;
        view.metadata = !view.metadata;
        if view.metadata {
            view.content_scroll = view.scroll;
            view.scroll = 0;
        } else {
            view.scroll = view.content_scroll;
        }
        self.detail_scroll_drag = None;
    }

    pub(super) fn open_imported_file(&mut self, pane: crate::bsp::PaneId) {
        let Some(index) = self.detail_event_index(pane) else {
            return;
        };
        let Some(path) = self.snapshot().and_then(|s| {
            if let Some(input) = self.detail_input(pane) {
                crate::execution::target(&s.semantic_input(input.model, input.item).content)
            } else {
                crate::execution::file(s, s.resolve(&self.wall_ids()[index])?)
            }
        }) else {
            return;
        };
        // Keep imported filenames out of the Windows command interpreter.
        #[cfg(windows)]
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
        #[cfg(not(windows))]
        self.open_path(&crate::ui::file_url(&path.to_string_lossy()));
    }

    pub(super) fn toggle_live(&mut self, pane: crate::bsp::PaneId) {
        let view = self.details.entry(pane).or_default();
        view.live = !view.live;
        view.pinned = None;
        self.prepare_detail(pane);
        self.detail_scroll_drag = None;
    }

    pub(super) fn toggle_detail_pin(&mut self, pane: crate::bsp::PaneId) {
        let view = self.prepare_detail(pane);
        if view.viewport.event.is_none() && view.pinned.is_none() {
            return;
        }
        view.live = false;
        view.pinned = if view.pinned.is_some() {
            None
        } else {
            view.viewport.event.clone()
        };
        self.prepare_detail(pane);
        self.detail_scroll_drag = None;
    }

    pub(crate) fn answer_viewport(&mut self, pane: crate::bsp::PaneId) -> &mut TextViewport {
        let event = self.answer_event().map(|event| DetailId::Demo(event.id));
        let viewport = self.answers.entry(pane).or_default();
        viewport.show(event);
        viewport
    }

    pub fn answer_event(&self) -> Option<&Event> {
        let view = self.views.get(self.default_view_id()?);
        view.sel
            .and_then(|index| self.events().get(index))
            .and_then(|event| {
                if event.kind == data::Kind::Answer {
                    let parent = event.parent?;
                    self.events().iter().find(|request| request.id == parent)
                } else {
                    event.question.as_ref().map(|_| event)
                }
            })
            .or_else(|| {
                self.demo()
                    .and_then(|demo| demo.latest_question)
                    .and_then(|index| self.events().get(index))
            })
    }
}
