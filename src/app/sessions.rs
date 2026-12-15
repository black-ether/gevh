//! Minimal session picker in the existing tab menu.
//!
//! Registered sessions are enumerated by identity, harness and lifecycle
//! status. Choosing one binds a Session tab (its view) to that session without
//! changing the default inspection target or active monitoring; `x` explicitly
//! removes a retained record without touching terminals or resolving references
//! to another session.

use super::workspace::SessionEntry;
use super::*;

impl App {
    pub(crate) fn session_entries(&self) -> Vec<SessionEntry> {
        self.ws.session_entries()
    }

    pub(super) fn open_session_menu(&mut self) {
        if self.tab_menu.is_some() {
            self.shell_menu = None;
            self.detached_menu = None;
            self.session_menu = Some(SessionMenu::default());
        }
    }

    /// Bind the selected session to the tab menu's Session view, or remove the
    /// selected record when `remove` is true.
    pub(super) fn choose_session(&mut self, index: usize, remove: bool) {
        let session = self.session_entries().get(index).map(|entry| entry.id);
        let pane = self.tab_menu.map(|(pane, _)| pane);
        let tab = self.tab_menu_tab.take();
        self.tab_menu = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        let Some(session) = session else {
            return;
        };
        if let Some(pane) = pane {
            self.win.layout.set_focus(pane);
        }
        if remove {
            self.remove_session_record(session);
        } else {
            if let Some(pane) = pane {
                self.bind_pane_session(pane, session, tab);
            } else if let Some(view) = self.default_view_id() {
                self.bind_session_view(view, session);
            }
            // Selecting a recorded session through the picker makes it the
            // active playback target; other selections leave playback alone.
            self.select_playback_target(session);
        }
        self.hits = HitRects::default();
    }

    /// Make a recorded session the active playback transport. Selecting a
    /// non-recorded session does nothing; switching pauses the previous
    /// transport without resetting its position.
    pub(crate) fn select_playback_target(&mut self, session: SessionId) -> bool {
        if !self.ws.switch_playback(session) {
            return false;
        }
        self.timeline_drag = None;
        self.playback_frame = None;
        true
    }

    /// Change one view's session binding. Only that view's inspection state is
    /// reset, using the established replacement reset; its mode and brick sizes
    /// stay, and no other view is touched. A deliberate rebind makes the view
    /// manual so it survives the newly bound session's completion.
    pub(crate) fn bind_session_view(&mut self, view_id: SessionViewId, session: SessionId) -> bool {
        if self.ws.get(session).is_none() {
            return false;
        }
        if self.win.views.get(view_id).session == session {
            return true;
        }
        let follow = self.win.views.get(view_id).follow;
        let view = self.win.views.get_mut(view_id);
        view.session = session;
        view.automatic = false;
        view.reset_for_replacement(follow);
        self.sync_session(session);
        self.hits.blocks.clear();
        true
    }

    fn bind_pane_session(
        &mut self,
        pane: crate::bsp::PaneId,
        session: SessionId,
        tab: Option<TabId>,
    ) -> bool {
        let target = tab
            .and_then(|tab| self.win.tab_strip(pane)?.tab(tab))
            .and_then(|tab| match tab.kind() {
                TabKind::Session(view) => Some(view),
                _ => None,
            })
            .or_else(|| self.pane_session_view(pane));
        if let Some(view) = target {
            return self.bind_session_view(view, session);
        }
        self.ensure_strip(pane);
        let view = self.allocate_session_view(session);
        let tab_id = self.win.allocate_tab_id();
        let Some(strip) = self.win.tab_strip_mut(pane) else {
            return false;
        };
        super::tabs::insert_tab_canonical(strip, Tab::session(tab_id, view, 0));
        self.activate_tab(pane, tab_id);
        true
    }

    /// Explicitly remove one session record. Associated terminals stay alive;
    /// views and Detail targets naming the removed identity become unresolved.
    pub(crate) fn remove_session_record(&mut self, session: SessionId) -> bool {
        let was_playback = self.ws.playback_id() == Some(session);
        let removed = self.ws.remove_session(session, self.mode);
        if removed {
            if was_playback {
                self.timeline_drag = None;
                self.playback_frame = None;
            }
            self.hits = HitRects::default();
        }
        removed
    }
}
