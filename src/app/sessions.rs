//! Session picker in the existing tab menu.
//!
//! Active live sessions and retained historical sessions are separate lists
//! (`s Sessions`, `h History`). Choosing one binds a Session tab (its view) to
//! that session without changing the default inspection target or active
//! monitoring; `x` explicitly removes a retained record without touching
//! terminals or resolving references to another session.

use super::workspace::SessionEntry;
use super::*;
use std::path::Path;

impl App {
    /// Active sessions for the tab menu's `Sessions` list.
    pub(crate) fn active_session_entries(&self) -> Vec<SessionEntry> {
        self.ws.active_session_entries()
    }

    /// Retained inactive sessions for the tab menu's `History` list.
    pub(crate) fn history_session_entries(&self) -> Vec<SessionEntry> {
        self.ws.history_session_entries()
    }

    /// Entries of the session menu currently open (active or historical).
    pub(crate) fn session_menu_entries(&self) -> Vec<SessionEntry> {
        if self.session_menu.as_ref().is_some_and(|menu| menu.history) {
            self.history_session_entries()
        } else {
            self.active_session_entries()
        }
    }

    pub(super) fn open_session_menu(&mut self) {
        if self.tab_menu.is_some() {
            self.shell_menu = None;
            self.detached_menu = None;
            self.recording_menu = None;
            self.session_menu = Some(SessionMenu::default());
        }
    }

    pub(super) fn open_history_menu(&mut self) {
        if self.tab_menu.is_some() {
            self.shell_menu = None;
            self.detached_menu = None;
            self.recording_menu = None;
            self.session_menu = Some(SessionMenu {
                selected: 0,
                history: true,
            });
        }
    }

    /// Open the on-demand Codex recording browser from the History picker.
    /// Metadata-only catalog is scanned once; no recording contents are read
    /// and the automatic watcher baseline is untouched.
    pub(super) fn open_recording_menu(&mut self) -> bool {
        if self.tab_menu.is_none() || !self.session_menu.as_ref().is_some_and(|menu| menu.history) {
            return false;
        }
        let (entries, error) = match self.ws.codex_recordings() {
            Some(Ok(entries)) => (entries, None),
            Some(Err(error)) => (Vec::new(), Some(error.to_string())),
            None => (
                Vec::new(),
                Some("No Codex recordings directory configured".into()),
            ),
        };
        let mut menu = RecordingMenu {
            entries,
            matches: Vec::new(),
            filter: String::new(),
            selected: 0,
            error,
        };
        menu.refilter();
        self.recording_menu = Some(menu);
        self.hits = HitRects::default();
        true
    }

    /// Inspect the recording at `index` in the browser's filtered list as a
    /// recorded snapshot, or explicitly follow it live when `follow` is true.
    pub(super) fn choose_recording(&mut self, index: usize, follow: bool) -> bool {
        let Some(entry) = self
            .recording_menu
            .as_ref()
            .and_then(|menu| menu.visible_entries().nth(index))
            .cloned()
        else {
            return false;
        };
        let result = if follow {
            self.follow_recording(&entry.path)
        } else {
            self.inspect_recording_snapshot(&entry.path)
        };
        let session = match result {
            Ok(session) => session,
            Err(error) => {
                if let Some(menu) = &mut self.recording_menu {
                    menu.error = Some(error);
                }
                return false;
            }
        };
        let pane = self.tab_menu.map(|(pane, _)| pane);
        let tab = self.tab_menu_tab.take();
        self.tab_menu = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.recording_menu = None;
        if let Some(pane) = pane {
            self.win.layout.set_focus(pane);
            self.bind_pane_session(pane, session, tab);
            // Deliberate selection makes the inspected view manual even when
            // placeholder adoption already bound it to the new session.
            let target = tab
                .and_then(|tab| self.win.tab_strip(pane)?.tab(tab))
                .and_then(|tab| match tab.kind() {
                    TabKind::Session(view) => Some(view),
                    _ => None,
                })
                .or_else(|| self.pane_session_view(pane));
            if let Some(view) = target {
                if self.win.views.get(view).session == Some(session) {
                    self.win.views.get_mut(view).automatic = false;
                }
            }
        } else if let Some(view) = self.default_view_id() {
            self.bind_session_view(view, session);
        }
        self.select_playback_target(session);
        self.hits = HitRects::default();
        true
    }

    /// Full import of one selected recording as a snapshot. An already
    /// registered canonical path reuses its record without re-import.
    fn inspect_recording_snapshot(&mut self, path: &Path) -> Result<SessionId, String> {
        if let Some(id) = self.ws.session_for_recording(path) {
            self.sync_session(id);
            return Ok(id);
        }
        let (id, placeholders) = self
            .ws
            .register_recorded_snapshot("codex", path.to_path_buf())?;
        self.adopt_placeholders(&placeholders, id);
        self.adopt_empty_session_views(id);
        self.sync_session(id);
        Ok(id)
    }

    /// Explicitly follow one selected recording live without a terminal or new
    /// question. An existing snapshot record for the same canonical path is
    /// upgraded in place; a live record is reused.
    fn follow_recording(&mut self, path: &Path) -> Result<SessionId, String> {
        if let Some(id) = self.ws.session_for_recording(path) {
            if self.ws.follow_existing_live(id, path.to_path_buf())? {
                self.sync_session(id);
            }
            return Ok(id);
        }
        match self.ws.register_live(None, "codex", path.to_path_buf()) {
            super::workspace::RegisterOutcome::Registered { id, placeholders } => {
                self.adopt_placeholders(&placeholders, id);
                self.adopt_empty_session_views(id);
                self.sync_session(id);
                Ok(id)
            }
            super::workspace::RegisterOutcome::Duplicate => {
                let id = self
                    .ws
                    .session_for_recording(path)
                    .ok_or_else(|| "recording is already registered".to_owned())?;
                if self.ws.follow_existing_live(id, path.to_path_buf())? {
                    self.sync_session(id);
                }
                Ok(id)
            }
            super::workspace::RegisterOutcome::Failed { message } => Err(message),
        }
    }

    /// Bind the selected session to the tab menu's Session view, or remove the
    /// selected record when `remove` is true. The index addresses whichever
    /// list (active sessions or retained history) is open.
    pub(super) fn choose_session(&mut self, index: usize, remove: bool) {
        let history = self.session_menu.as_ref().is_some_and(|menu| menu.history);
        let entries = if history {
            self.history_session_entries()
        } else {
            self.active_session_entries()
        };
        let session = entries.get(index).map(|entry| entry.id);
        let pane = self.tab_menu.map(|(pane, _)| pane);
        let tab = self.tab_menu_tab.take();
        self.tab_menu = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.recording_menu = None;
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
        if self.win.views.get(view_id).session == Some(session) {
            return true;
        }
        let follow = self.win.views.get(view_id).follow;
        let view = self.win.views.get_mut(view_id);
        view.session = Some(session);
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

    /// Stop following a live recording while retaining its snapshot and
    /// History entry. The record becomes disconnected without claiming the
    /// recording's session ended; automatic tabs retire through the existing
    /// terminal-lifecycle pruning.
    pub(crate) fn stop_following_session(&mut self, session: SessionId) -> bool {
        let stopped = self.ws.stop_following(session);
        if stopped {
            self.prune_terminal_automatic_tabs();
            self.hits = HitRects::default();
        }
        stopped
    }

    /// Stop following the selected active-session entry. Retained history
    /// entries and already disconnected records are left alone.
    pub(super) fn stop_following_selected(&mut self, index: usize) {
        if self.session_menu.as_ref().is_some_and(|menu| menu.history) {
            return;
        }
        if self.recording_menu.is_some() {
            return;
        }
        let entries = self.active_session_entries();
        let Some(session) = entries.get(index).map(|entry| entry.id) else {
            return;
        };
        self.stop_following_session(session);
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
