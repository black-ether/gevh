use super::*;

impl App {
    pub fn open_prompt_workspace(&mut self) {
        use crate::bsp::Dir;

        let wall = self.layout.focus();
        if self.snapshot().is_some() {
            if let Some(detail) = self.layout.split(wall, Dir::Horizontal, 0.45) {
                self.set_kind_in(detail, pane::Kind::Detail);
            }
            self.layout.set_focus(wall);
            return;
        }
        if let Some(answer) = self.layout.split(wall, Dir::Horizontal, 0.60) {
            self.set_kind_in(answer, pane::Kind::Answer);
        }
        if let Some(system) = self.layout.split(wall, Dir::Vertical, 0.64) {
            self.set_kind_in(system, pane::Kind::System);
        }
        self.layout.set_focus(wall);
    }

    /// Grows or shrinks the focused pane by 2% along the axis of the split that encloses it.
    pub(super) fn nudge_focused(&mut self, sign: i32) {
        // Work out the axis from the enclosing split, so one key pair serves both directions.
        let dir = self.layout.focused_axis();
        self.layout.nudge(dir, 0.02 * sign as f32);
    }

    /// The pane currently maximized over the workspace, if zoom is in effect.
    ///
    /// Zoom only applies while its pane still exists and still owns focus. Focus moving elsewhere
    /// therefore ends the override, which keeps the maximized pane and the key recipient the same
    /// pane.
    pub(crate) fn zoomed(&self) -> Option<crate::bsp::PaneId> {
        self.zoom
            .filter(|id| *id == self.layout.focus() && self.layout.contains(*id))
    }

    /// The panes to draw and hit-test this frame: the whole tree, or the zoomed pane alone.
    ///
    /// Every hit rectangle is recorded from this list, so mouse routing follows zoom without a
    /// second geometry path.
    pub(crate) fn pane_areas(&self, area: Rect) -> Vec<crate::bsp::Pane> {
        match self.zoomed() {
            Some(id) => vec![crate::bsp::Pane { id, area }],
            None => self.layout.panes(area),
        }
    }

    /// Alt+Z. Shows the focused pane over the whole workspace, or restores the split layout.
    pub fn toggle_zoom(&mut self) {
        if self.zoomed().is_some() {
            self.zoom = None;
        } else if self.layout.pane_count() > 1 {
            // A single pane already fills the workspace, so there is nothing to maximize.
            self.zoom = Some(self.layout.focus());
        }
    }

    /// Drops an override whose pane lost focus or disappeared.
    pub(crate) fn settle_zoom(&mut self) {
        if self.zoom.is_some_and(|id| self.zoomed() != Some(id)) {
            self.zoom = None;
        }
    }

    /// Splits the focused pane and opens a single real shell in the new pane.
    pub fn split_focused(&mut self, dir: crate::bsp::Dir) {
        // Splitting targets the workspace, not the maximized view.
        self.zoom = None;
        if let Some(id) = self.layout.split(self.layout.focus(), dir, 0.62) {
            use pane::Kind;
            self.closed_tabs.extend(
                [Kind::Wall, Kind::Detail, Kind::Answer, Kind::System]
                    .into_iter()
                    .chain(self.shells.keys().copied().map(Kind::Shell))
                    .map(|kind| (id, kind)),
            );
            match self.spawn_shell(&crate::shell::executable()) {
                Ok(shell) => {
                    let shell_id = self.insert_shell(shell, id);
                    self.set_kind_in(id, Kind::Shell(shell_id));
                }
                Err(_) => self.set_kind_in(id, Kind::Detail),
            }
        }
    }

    /// Ctrl-W closes the focused pane or requests confirmation to quit.
    pub(super) fn close_focused_pane(&mut self) {
        let focused = self.layout.focus();
        if !self.layout.close(focused) {
            self.confirm_quit = true;
            return;
        }
        self.session_tabs.remove(&focused);
        self.details.remove(&focused);
        self.answers.remove(&focused);
        self.closed_tabs.retain(|(id, _)| *id != focused);
        let active = self.kinds.remove(&focused);
        let mut shells_to_close: Vec<_> = self
            .shells
            .iter()
            .rev()
            .filter_map(|(&shell_id, shell)| {
                (shell.owner == Some(focused) || active == Some(pane::Kind::Shell(shell_id)))
                    .then_some(shell_id)
            })
            .collect();
        shells_to_close.extend(
            self.missing_shells
                .iter()
                .filter(|(&id, shell)| {
                    shell.owner == Some(focused) || active == Some(pane::Kind::Shell(id))
                })
                .map(|(&id, _)| id),
        );
        for shell_id in shells_to_close {
            self.remove_unused_shell(shell_id);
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
        self.shell_scroll_drag = None;
        self.tab_menu = None;
        self.shell_menu = None;
        self.custom_shell = None;
        // Zoom is presentation over one tree, so a structural change drops it, and so does a tab
        // plan that belonged to the replaced layout.
        self.zoom = None;
        self.pending_shells.clear();
    }
}
