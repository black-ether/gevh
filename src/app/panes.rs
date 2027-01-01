use super::*;

impl App {
    /// The focused pane's window-scoped identity, for headless layout setup.
    pub fn focused_pane(&self) -> crate::bsp::PaneId {
        self.win.layout.focus()
    }

    /// Split the focused pane by `ratio` and focus the new pane, without
    /// starting a terminal. Used by the headless bench to build a split fixture.
    pub fn split_focused_layout(
        &mut self,
        dir: crate::bsp::Dir,
        ratio: f32,
    ) -> Option<crate::bsp::PaneId> {
        let target = self.win.layout.focus();
        let origin = self
            .pane_session_view(target)
            .and_then(|view| self.win.views.get(view).session)
            .filter(|session| self.ws.get(*session).is_some());
        let pane = self.win.layout.split(target, dir, ratio)?;
        self.ensure_strip(pane);
        if let Some(session) = origin {
            if let Some(view) = self.pane_session_view(pane) {
                self.bind_session_view(view, session);
            }
        }
        Some(pane)
    }

    pub fn open_prompt_workspace(&mut self) {
        use crate::bsp::Dir;

        let wall = self.win.layout.focus();
        if self.pane_imported(wall) {
            if let Some(detail) = self.win.layout.split(wall, Dir::Horizontal, 0.45) {
                self.set_kind_in(detail, pane::Kind::Detail);
            }
            self.win.layout.set_focus(wall);
            return;
        }
        if let Some(answer) = self.win.layout.split(wall, Dir::Horizontal, 0.60) {
            self.set_kind_in(answer, pane::Kind::Answer);
        }
        if let Some(system) = self.win.layout.split(wall, Dir::Vertical, 0.64) {
            self.set_kind_in(system, pane::Kind::System);
        }
        self.win.layout.set_focus(wall);
    }

    /// Grows or shrinks the focused pane by 2% along the axis of the split that encloses it.
    pub(super) fn nudge_focused(&mut self, sign: i32) {
        // Work out the axis from the enclosing split, so one key pair serves both directions.
        let dir = self.win.layout.focused_axis();
        self.win.layout.nudge(dir, 0.02 * sign as f32);
    }

    /// The pane currently maximized over the workspace, if zoom is in effect.
    ///
    /// Zoom only applies while its pane still exists and still owns focus. Focus moving elsewhere
    /// therefore ends the override, which keeps the maximized pane and the key recipient the same
    /// pane.
    pub(crate) fn zoomed(&self) -> Option<crate::bsp::PaneId> {
        self.win
            .zoom
            .filter(|id| *id == self.win.layout.focus() && self.win.layout.contains(*id))
    }

    /// The area available to panes inside the workspace rectangle. Modern keeps one
    /// cell around the workspace for the outer frame.
    pub(crate) fn workspace_area(&self, area: Rect) -> Rect {
        if self.border_style == crate::appearance::BorderStyle::Modern {
            Rect {
                x: area.x.saturating_add(1),
                y: area.y.saturating_add(1),
                width: area.width.saturating_sub(2),
                height: area.height.saturating_sub(2),
            }
        } else {
            area
        }
    }

    /// The panes to draw and hit-test this frame: the whole tree, or the zoomed pane alone.
    ///
    /// Every hit rectangle is recorded from this list, so mouse routing follows zoom without a
    /// second geometry path.
    pub(crate) fn pane_areas(&self, area: Rect) -> Vec<crate::bsp::Pane> {
        let area = self.workspace_area(area);
        match self.zoomed() {
            Some(id) => vec![crate::bsp::Pane { id, area }],
            None => self.win.layout.panes(area),
        }
    }

    /// Alt+Z. Shows the focused pane over the whole workspace, or restores the split layout.
    pub fn toggle_zoom(&mut self) {
        if self.zoomed().is_some() {
            self.win.zoom = None;
        } else if self.win.layout.pane_count() > 1 {
            // A single pane already fills the workspace, so there is nothing to maximize.
            self.win.zoom = Some(self.win.layout.focus());
        }
    }

    /// Drops an override whose pane lost focus or disappeared.
    pub(crate) fn settle_zoom(&mut self) {
        if self.win.zoom.is_some_and(|id| self.zoomed() != Some(id)) {
            self.win.zoom = None;
        }
    }

    /// Splits the focused pane and opens a single real shell in the new pane.
    pub fn split_focused(&mut self, dir: crate::bsp::Dir) {
        // Splitting targets the workspace, not the maximized view.
        self.win.zoom = None;
        if let Some(id) = self.win.layout.split(self.win.layout.focus(), dir, 0.62) {
            // A split pane starts with only its new terminal tab (or Detail when the
            // shell could not start); no other tab is copied into it.
            self.win.tabs.insert(id, TabStrip::new());
            match self.spawn_shell(&crate::shell::executable()) {
                Ok(shell) => {
                    let shell_id = self.insert_shell(shell, id);
                    self.set_kind_in(id, pane::Kind::Shell(shell_id));
                }
                Err(_) => self.set_kind_in(id, pane::Kind::Detail),
            }
        }
    }

    /// Ctrl-W closes the focused pane or requests confirmation to quit.
    pub(super) fn close_focused_pane(&mut self) {
        let focused = self.win.layout.focus();
        self.close_pane_requested(focused);
    }

    pub(crate) fn close_pane_requested(&mut self, pane: crate::bsp::PaneId) {
        self.close_pane_requested_with(pane, &NoteDiscardSet::new());
    }

    pub(crate) fn close_pane_requested_with(
        &mut self,
        pane: crate::bsp::PaneId,
        discarded: &NoteDiscardSet,
    ) {
        if !self.win.layout.contains(pane) {
            return;
        }
        if self.win.layout.pane_count() <= 1 {
            self.request_quit_confirmation();
            return;
        }
        if self.pane_has_unsaved_notepad(pane) {
            match self.flush_pane_notes_checked_with(pane, discarded) {
                Ok(()) => {}
                Err((tab, NoteSaveError::Conflict { kind, disk, .. })) => {
                    self.pending_discard = Some(PendingDiscard::ClosePane { pane });
                    self.open_note_conflict(
                        tab,
                        kind,
                        disk,
                        Some(NoteConflictContinuation::new(
                            NoteConflictAction::ClosePane { pane },
                            discarded,
                        )),
                    );
                    return;
                }
                Err(_) => {
                    self.pending_discard = Some(PendingDiscard::ClosePane { pane });
                    return;
                }
            }
        }
        self.close_pane_confirmed(pane);
    }

    /// Close one pane after any unsaved-content confirmation has been resolved.
    pub(crate) fn close_pane_confirmed(&mut self, focused: crate::bsp::PaneId) {
        let (active_shell, pane_shells, closing_sessions) = {
            let strip = self.win.tab_strip(focused);
            let active = strip
                .and_then(TabStrip::active_tab)
                .and_then(|tab| match tab.kind() {
                    TabKind::Shell(shell) => Some(shell),
                    _ => None,
                });
            let shells = strip
                .into_iter()
                .flat_map(|strip| strip.tabs().iter())
                .filter_map(|tab| match tab.kind() {
                    TabKind::Shell(shell) => Some(shell),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut sessions = strip
                .into_iter()
                .flat_map(|strip| strip.tabs().iter())
                .filter_map(|tab| match tab.kind() {
                    TabKind::Session(view) => self.win.views.get(view).session,
                    _ => None,
                })
                .collect::<Vec<_>>();
            sessions.sort_unstable();
            sessions.dedup();
            (active, shells, sessions)
        };
        if !self.win.layout.close(focused) {
            self.request_quit_confirmation();
            return;
        }
        if let Some(strip) = self.win.tabs.remove(&focused) {
            for tab in strip.tabs().to_vec() {
                self.forget_tab_state(tab);
            }
        }
        self.win.empty_notepads.remove(&focused);
        if self.notepad_drag == Some(focused) {
            self.notepad_drag = None;
        }
        // Closing a panel detaches its pane-owned terminals: their tabs leave
        // with the strip and their workspace resources keep running. Shared
        // shells are released only when no surviving placement names them.
        let mut shared_to_check: Vec<_> = self
            .ws
            .shells
            .keys()
            .chain(self.ws.missing_shells.keys())
            .copied()
            .filter(|&shell_id| {
                self.ws.is_shared(shell_id)
                    && (pane_shells.contains(&shell_id) || active_shell == Some(shell_id))
            })
            .collect();
        shared_to_check.sort_unstable();
        shared_to_check.dedup();
        for shell_id in shared_to_check {
            self.remove_unused_shell(shell_id);
        }
        for session in closing_sessions {
            self.purge_session_dependents_if_unused(session);
        }
        self.sync_session_views();
        self.invalidate_pane_geometry();
    }

    pub(super) fn invalidate_pane_geometry(&mut self) {
        self.clear_text_selection();
        self.child_drag = None;
        // A removed split can move every surviving pane, and a new layout can reuse IDs.
        self.hits = HitRects::default();
        self.drag = None;
        self.detail_scroll_drag = None;
        if self.notepad_drag.is_some() {
            self.notepad_drag = None;
        }
        self.shell_scroll_drag = None;
        self.close_tab_menu();
        self.custom_shell = None;
        self.shell_rename = None;
        // Zoom is presentation over one tree, so a structural change drops it, and so does a tab
        // plan that belonged to the replaced layout.
        self.win.zoom = None;
        self.drop_pending_shell_tabs();
        self.win.pending_shells.clear();
    }
}
