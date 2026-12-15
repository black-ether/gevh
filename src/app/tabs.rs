use super::*;

impl App {
    pub(crate) fn tab_types(&self) -> &'static [(&'static str, Option<pane::Kind>)] {
        if self.snapshot().is_some() {
            &[TAB_TYPES[0], TAB_TYPES[1], TAB_TYPES[4]]
        } else {
            &TAB_TYPES
        }
    }

    pub(super) fn choose_tab_type(&mut self, index: usize) {
        if let (Some((id, _)), Some((_, kind))) =
            (self.tab_menu.take(), self.tab_types().get(index))
        {
            self.win.layout.set_focus(id);
            if let Some(kind) = kind {
                self.set_kind_in(id, *kind);
            } else {
                self.open_shell();
            }
        }
    }

    pub(super) fn next_tab(&mut self) {
        self.cycle_tab(false);
    }

    pub(super) fn prev_tab(&mut self) {
        self.cycle_tab(true);
    }

    fn cycle_tab(&mut self, reverse: bool) {
        let tabs = self.open_tabs(self.win.layout.focus()).collect::<Vec<_>>();
        let current = tabs
            .iter()
            .position(|&tab| tab == self.kind())
            .unwrap_or_default();
        let offset = if reverse { tabs.len() - 1 } else { 1 };
        self.set_kind(tabs[(current + offset) % tabs.len()]);
    }

    pub(super) fn open_tabs(
        &self,
        id: crate::bsp::PaneId,
    ) -> impl Iterator<Item = pane::Kind> + '_ {
        use pane::Kind;
        std::iter::once(Kind::Wall)
            .chain(
                self.extra_session_tabs(id)
                    .iter()
                    .copied()
                    .map(Kind::SessionTab),
            )
            .chain([Kind::Detail, Kind::Answer, Kind::System])
            .chain(self.terminal_ids().into_iter().map(Kind::Shell))
            .filter(move |&tab| self.tab_is_open(id, tab))
    }

    pub fn can_close_focused_tab(&self) -> bool {
        self.open_tabs(self.win.layout.focus())
            .any(|tab| tab != self.kind())
    }

    fn supports_tab(&self, kind: pane::Kind) -> bool {
        self.snapshot().is_none() || !matches!(kind, pane::Kind::Answer | pane::Kind::System)
    }

    pub fn tab_is_open(&self, id: crate::bsp::PaneId, kind: pane::Kind) -> bool {
        if let pane::Kind::Shell(shell_id) = kind {
            return self.terminal_owner(shell_id).is_some_and(|owner| {
                owner.is_none_or(|owner| owner == id) && !self.win.closed_tabs.contains(&(id, kind))
            });
        }
        self.supports_tab(kind)
            && (!self.win.closed_tabs.contains(&(id, kind))
                || (!self.supports_tab(self.configured_kind(id)) && self.kind_in(id) == kind))
    }

    /// The focused pane's kind, defaulting to detail for a pane that has not been told otherwise.
    pub fn kind(&self) -> pane::Kind {
        self.kind_in(self.win.layout.focus())
    }

    pub fn extra_session_tabs(&self, id: crate::bsp::PaneId) -> &[usize] {
        self.win
            .session_tabs
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// The extra Session tab a pane is showing, if any. `view_id` takes it so
    /// L4.0b can give each (pane, tab) its own view; this stage ignores it.
    pub(super) fn session_tab_of(&self, id: crate::bsp::PaneId) -> Option<usize> {
        match self.kind_in(id) {
            pane::Kind::SessionTab(tab) => Some(tab),
            _ => None,
        }
    }

    pub(super) fn add_session_tab(&mut self, id: crate::bsp::PaneId) {
        let tabs = self.win.session_tabs.entry(id).or_default();
        let tab = tabs.last().copied().unwrap_or_default() + 1;
        tabs.push(tab);
        self.win.layout.set_focus(id);
        self.set_kind_in(id, pane::Kind::SessionTab(tab));
    }

    /// The kind shown in a specific pane.
    pub fn kind_in(&self, id: crate::bsp::PaneId) -> pane::Kind {
        let active = self.configured_kind(id);
        if self.supports_tab(active) {
            active
        } else if !self.win.closed_tabs.contains(&(id, pane::Kind::Detail)) {
            pane::Kind::Detail
        } else {
            pane::Kind::Wall
        }
    }

    pub(super) fn configured_kind(&self, id: crate::bsp::PaneId) -> pane::Kind {
        self.win
            .kinds
            .get(&id)
            .copied()
            .unwrap_or(pane::Kind::Detail)
    }

    pub fn set_kind_in(&mut self, id: crate::bsp::PaneId, kind: pane::Kind) {
        if !self.supports_tab(kind) {
            return;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| selection.area.pane == id && selection.area.kind != kind)
        {
            self.clear_text_selection();
        }
        if self
            .shell_scroll_drag
            .is_some_and(|(owner, shell, _)| owner == id && kind != pane::Kind::Shell(shell))
        {
            self.shell_scroll_drag = None;
        }
        if self
            .child_drag
            .is_some_and(|(pane, shell, _)| pane == id && kind != pane::Kind::Shell(shell))
        {
            self.child_drag = None;
        }
        self.win.closed_tabs.remove(&(id, kind));
        self.win.kinds.insert(id, kind);
        if kind != pane::Kind::Detail && self.detail_scroll_drag.is_some_and(|(pane, _)| pane == id)
        {
            self.detail_scroll_drag = None;
        }
        // Showing a Session tab is what opens it, so it gets a view of its own here.
        self.sync_session_views();
    }

    /// Sets the kind of the focused pane.
    pub fn set_kind(&mut self, kind: pane::Kind) {
        let id = self.win.layout.focus();
        self.set_kind_in(id, kind);
    }

    pub fn kind_is_shell(&self) -> bool {
        matches!(self.kind(), pane::Kind::Shell(_))
    }

    pub(super) fn close_focused_tab(&mut self) {
        use pane::Kind;
        let kind = self.kind();
        let id = self.win.layout.focus();
        let Some(fallback) = self.open_tabs(id).find(|&tab| tab != kind) else {
            return;
        };
        self.set_kind(fallback);
        if let Kind::SessionTab(tab) = kind {
            if let Some(tabs) = self.win.session_tabs.get_mut(&id) {
                tabs.retain(|&open| open != tab);
            }
        } else {
            self.win.closed_tabs.insert((id, kind));
        }
        if let Kind::Shell(shell_id) = kind {
            if self
                .shell_scroll_drag
                .is_some_and(|(pane, shell, _)| pane == id && shell == shell_id)
            {
                self.shell_scroll_drag = None;
            }
            self.remove_unused_shell(shell_id);
        }
        match kind {
            Kind::Detail => {
                self.win.details.remove(&id);
            }
            Kind::Answer => {
                self.win.answers.remove(&id);
            }
            _ => {}
        }
        // The closed tab's view goes with it; every other view keeps its state.
        self.sync_session_views();
        self.hits = HitRects::default();
    }
}
