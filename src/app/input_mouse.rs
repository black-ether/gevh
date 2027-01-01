use super::*;

pub(super) struct ContextDrag {
    pane: crate::bsp::PaneId,
    x: u16,
    y: u16,
}

// Retain partial tile movement between events. Discard overshoot at either
// edge so reversing direction immediately moves the content back.
fn drag_axis(anchor: &mut u16, cursor: u16, stride: usize, start: usize, max: usize) -> usize {
    let delta = *anchor as isize - cursor as isize;
    let stride = stride as isize;
    let next = start.saturating_add_signed(delta / stride).min(max);
    *anchor = if (next == 0 && delta < 0) || (next == max && delta > 0) {
        cursor
    } else {
        (cursor as isize + delta % stride) as u16
    };
    next
}

/// Does a press at `(col, row)` grab this divider? The line is one cell wide, which is a very small
/// mouse target, so a press within one cell of it counts — the same forgiveness a window border
/// has. Ties go to the nearer side, and the divider is checked before panes, so it wins.
fn grabs(d: &crate::bsp::Divider, col: u16, row: u16) -> bool {
    let l = d.line;
    let within_cols = col + 1 >= l.x && col <= l.x + l.width;
    let within_rows = row + 1 >= l.y && row <= l.y + l.height;
    within_cols && within_rows
}

/// An in-progress drag of a divider line.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    split: u32,
    dir: crate::bsp::Dir,
    /// Mouse position when the drag started, so ratio changes are relative, not absolute.
    start: (u16, u16),
    start_ratio: f32,
    parent: ratatui::layout::Rect,
}

impl App {
    pub(crate) fn cancel_workspace_mouse(&mut self, release: MouseEvent) {
        // Release a button already reported to a child without completing a
        // workspace click, seek or clipboard selection on a dead viewer's behalf.
        self.child_gesture(release);
        self.child_drag = None;
        self.drag = None;
        self.context_drag = None;
        self.timeline_drag = None;
        self.shell_scroll_drag = None;
        self.detail_scroll_drag = None;
        self.notepad_drag = None;
        self.notepad_scroll_drag = None;
        if self
            .terminal_selection
            .as_ref()
            .is_some_and(|selection| selection.dragging)
        {
            self.clear_terminal_selection();
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging)
        {
            self.clear_rendered_selection();
        }
    }

    /// `Flow` is a reusable cache. Input must query it at the receiving pane's width
    /// before the default wall height is derived from it.
    pub(super) fn session_input_geometry(
        &mut self,
        view_id: SessionViewId,
        pane: crate::bsp::PaneId,
        fallback_height: u16,
    ) -> u16 {
        let body = self
            .hits
            .wall_bodies
            .iter()
            .find(|(owner, _)| *owner == pane)
            .map_or(self.hits.wall, |(_, body)| *body);
        if body.width == 0 {
            return fallback_height;
        }
        self.refresh_layout(view_id, body.width);
        self.win
            .views
            .get(view_id)
            .wall_window_h(self.win.window_rows, body.height)
    }

    fn scroll_session_wheel(
        &mut self,
        view_id: SessionViewId,
        pane: crate::bsp::PaneId,
        height: u16,
        rows: i16,
    ) {
        let height = self.session_input_geometry(view_id, pane, height);
        let view = self.win.views.get_mut(view_id);
        let start = view.scroll_rows(height);
        view.follow = false;
        view.scroll = start.saturating_add_signed(rows.into());
        view.clamp_scroll(height);
    }

    pub(super) fn pan_horizontal(&mut self, view_id: SessionViewId, right: bool) {
        self.win.views.get_mut(view_id).pan_horizontal(right);
    }

    fn drag_context(&mut self, column: u16, row: u16, viewport_h: u16) {
        let Some(mut drag) = self.context_drag.take() else {
            return;
        };
        if !self.hits.wall_bodies.iter().any(|(id, _)| *id == drag.pane)
            || !matches!(
                self.kind_in(drag.pane),
                pane::Kind::Wall | pane::Kind::SessionTab(_)
            )
        {
            return;
        }
        let view_id = match self.session_view(drag.pane) {
            Some(view) => view,
            None => return,
        };
        // A pan is input: this view becomes the unpinned Detail source.
        self.note_session_input(view_id);
        let height = self.session_input_geometry(view_id, drag.pane, viewport_h);
        let view = self.win.views.get_mut(view_id);
        let left = view.left_column();
        let top = view.scroll_rows(height);
        let pitch = usize::from(view.size.pitch());
        view.left = drag_axis(
            &mut drag.x,
            column,
            view.size.stride(),
            left,
            view.max_left(),
        );
        let next = drag_axis(
            &mut drag.y,
            row,
            pitch,
            top / pitch,
            view.max_scroll(height) / pitch,
        ) * pitch;
        if next != top {
            view.follow = false;
            view.scroll = next;
        }
        view.context_panned |= view.left != left || next != top;
        self.context_drag = Some(drag);
    }

    // A held button stays with the original tab, even across focus changes.
    fn child_gesture(&mut self, m: MouseEvent) -> bool {
        match m.kind {
            MouseEventKind::Down(_) => {
                self.child_drag = None;
                false
            }
            MouseEventKind::Drag(b) | MouseEventKind::Up(b) => {
                let Some((pane, shell, button)) = self.child_drag else {
                    return false;
                };
                if button != b {
                    return true;
                }
                if matches!(m.kind, MouseEventKind::Up(_)) {
                    self.child_drag = None;
                }
                if self.kind_in(pane) == pane::Kind::Shell(shell) && self.current_geometry() {
                    if let Some(area) = self
                        .hits
                        .text_areas
                        .iter()
                        .find(|a| a.pane == pane && a.kind == pane::Kind::Shell(shell))
                    {
                        self.send_mouse(shell, area.rect, m);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn send_mouse(&mut self, shell: ShellId, rect: Rect, m: MouseEvent) -> bool {
        let x = m.column.saturating_sub(rect.x).min(rect.width - 1);
        let y = m.row.saturating_sub(rect.y).min(rect.height - 1);
        self.ws
            .shells
            .get_mut(&shell)
            .is_some_and(|tab| tab.mouse(m.kind, m.modifiers, x, y))
    }

    fn begin_terminal_selection(
        &mut self,
        pane: crate::bsp::PaneId,
        shell: ShellId,
        area: Rect,
        m: MouseEvent,
    ) {
        let col = m
            .column
            .saturating_sub(area.x)
            .min(area.width.saturating_sub(1));
        let row = m
            .row
            .saturating_sub(area.y)
            .min(area.height.saturating_sub(1));
        self.clear_text_selection();
        if let Some(tab) = self.ws.shells.get_mut(&shell) {
            tab.begin_selection(row, col);
            self.terminal_selection =
                Some(crate::selection::TerminalSelection::new(pane, shell, area));
        }
    }

    fn update_terminal_drag(&mut self, m: MouseEvent, auto_scroll: bool) {
        let Some(selection) = self.terminal_selection.as_ref() else {
            return;
        };
        if !selection.dragging {
            return;
        }
        let (pane, shell, area) = (selection.pane, selection.shell, selection.area);
        if self.kind_in(pane) != pane::Kind::Shell(shell)
            || !self
                .ws
                .shells
                .get(&shell)
                .is_some_and(crate::pty::PtyTab::has_selection_state)
        {
            self.clear_terminal_selection();
            return;
        }
        let width = area.width.max(1);
        let height = area.height.max(1);
        let col = if m.column < area.x {
            0
        } else if m.column >= area.x + width {
            width - 1
        } else {
            m.column - area.x
        };
        let (row, scroll) = if m.row < area.y {
            (0, Some((area.y - m.row) as isize))
        } else if m.row >= area.y + height {
            (
                height - 1,
                Some(-((m.row - (area.y + height - 1)) as isize)),
            )
        } else {
            (m.row - area.y, None)
        };
        if let Some(tab) = self.ws.shells.get_mut(&shell) {
            if auto_scroll {
                if let Some(rows) = scroll {
                    tab.scroll_history(rows);
                }
            }
            tab.extend_selection(row, col);
        }
    }

    fn finish_terminal_drag(&mut self) {
        let Some(selection) = self.terminal_selection.as_ref() else {
            return;
        };
        let shell = selection.shell;
        let active = self
            .ws
            .shells
            .get_mut(&shell)
            .is_some_and(crate::pty::PtyTab::finish_selection);
        if active {
            if let Some(selection) = self.terminal_selection.as_mut() {
                selection.dragging = false;
            }
            self.copy_selection = true;
        } else {
            self.clear_terminal_selection();
        }
    }

    fn wheel_terminal_drag(&mut self, m: MouseEvent) {
        let Some(selection) = self.terminal_selection.as_ref() else {
            return;
        };
        if !selection.dragging {
            return;
        }
        let shell = selection.shell;
        let rows = match m.kind {
            MouseEventKind::ScrollUp => 3,
            MouseEventKind::ScrollDown => -3,
            _ => return,
        };
        if let Some(tab) = self.ws.shells.get_mut(&shell) {
            tab.scroll_history(rows);
        }
        self.update_terminal_drag(m, false);
    }

    fn handle_terminal_gesture(&mut self, m: MouseEvent) -> bool {
        let Some(selection) = self.terminal_selection.as_ref() else {
            return false;
        };
        if !selection.dragging {
            return false;
        }
        match m.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                self.update_terminal_drag(m, true);
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.update_terminal_drag(m, true);
                self.finish_terminal_drag();
                true
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.wheel_terminal_drag(m);
                true
            }
            _ => false,
        }
    }

    fn handle_notepad_gesture(&mut self, m: MouseEvent) -> bool {
        let Some(pane) = self.notepad_drag else {
            return false;
        };
        let area = self
            .hits
            .notepad_areas
            .iter()
            .find(|(id, _)| *id == pane)
            .map(|(_, area)| *area);
        match m.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(area) = area {
                    self.notepad_mouse_drag(pane, area, m.column, m.row);
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(area) = area {
                    self.notepad_mouse_drag(pane, area, m.column, m.row);
                }
                self.notepad_drag = None;
                true
            }
            _ => false,
        }
    }

    pub fn handle_mouse(&mut self, m: MouseEvent, viewport_h: u16) {
        if matches!(m.kind, MouseEventKind::Down(_)) {
            self.drag = None;
            self.shell_scroll_drag = None;
            self.detail_scroll_drag = None;
            self.notepad_drag = None;
            self.notepad_scroll_drag = None;
            self.feedback = None;
        }
        if self.handle_note_conflict_mouse(m) {
            return;
        }
        if self.handle_terminal_replace_mouse(m) {
            return;
        }
        if self
            .export_prompt
            .as_ref()
            .is_some_and(|p| p.saved.is_some())
            && m.kind == MouseEventKind::Down(MouseButton::Left)
        {
            self.export_prompt = None;
            return;
        }
        if self.session_search.is_some() && self.handle_session_search_mouse(m) {
            return;
        }
        if self.handle_notepad_search_mouse(m) {
            return;
        }
        if let Some(menu) = self.export_menu {
            if m.kind == MouseEventKind::Down(MouseButton::Left) {
                let point = (m.column, m.row).into();
                if let Some(&(_, kind)) = self
                    .hits
                    .export_menu_rows
                    .iter()
                    .find(|(rect, _)| rect.contains(point))
                {
                    let pane = menu.pane;
                    self.open_export_prompt_kind(pane, kind);
                } else if self
                    .hits
                    .export_menu
                    .is_some_and(|rect| !rect.contains(point))
                {
                    self.export_menu = None;
                }
            }
            return;
        }
        if let Some(menu) = self.notepad_paste_menu {
            let point = (m.column, m.row).into();
            match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(&(_, shell)) = self
                        .hits
                        .notepad_paste_menu_rows
                        .iter()
                        .find(|(rect, _)| rect.contains(point))
                    {
                        self.choose_notepad_paste_destination(shell);
                    } else if self
                        .hits
                        .notepad_paste_selectors
                        .iter()
                        .any(|(pane, rect)| *pane == menu.pane && rect.contains(point))
                    {
                        self.notepad_paste_menu = None;
                    } else if self
                        .hits
                        .notepad_paste_menu
                        .is_none_or(|(rect, _)| !rect.contains(point))
                    {
                        self.notepad_paste_menu = None;
                    }
                }
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                    if self
                        .hits
                        .notepad_paste_menu
                        .is_some_and(|(rect, _)| rect.contains(point))
                    {
                        let count = self.notepad_paste_destinations().len();
                        if let Some(menu) = self.notepad_paste_menu.as_mut() {
                            menu.selected = if m.kind == MouseEventKind::ScrollUp {
                                menu.selected.saturating_sub(1)
                            } else {
                                (menu.selected + 1).min(count.saturating_sub(1))
                            };
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.changes.diff.is_some() {
            // The diff window is modal: wheel scrolls it, a click outside
            // closes it, everything else is swallowed.
            let point = (m.column, m.row).into();
            match m.kind {
                MouseEventKind::ScrollDown => {
                    if let Some(popup) = &mut self.changes.diff {
                        popup.scroll += 3;
                    }
                }
                MouseEventKind::ScrollUp => {
                    if let Some(popup) = &mut self.changes.diff {
                        popup.scroll = popup.scroll.saturating_sub(3);
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if self
                        .hits
                        .diff_edit_button
                        .is_some_and(|r| r.contains(point))
                    {
                        self.open_diff_in_editor();
                    } else if let Some(&(single, _)) = self
                        .hits
                        .diff_view_buttons
                        .iter()
                        .find(|(_, rect)| rect.contains(point))
                    {
                        self.changes.diff_single = single;
                    } else if !self
                        .hits
                        .diff_popup
                        .is_some_and(|rect| rect.contains(point))
                    {
                        self.changes.diff = None;
                    }
                }
                _ => {}
            }
            return;
        }
        if self.child_gesture(m) {
            return;
        }
        if let Some(mut drag) = self.timeline_drag.take() {
            match m.kind {
                // A new press can also end a drag if the release was lost.
                MouseEventKind::Down(_) => self.seek(drag.target),
                MouseEventKind::Up(MouseButton::Left) => {
                    drag.update(m.column);
                    self.seek(drag.target);
                }
                _ => {
                    if m.kind == MouseEventKind::Drag(MouseButton::Left) {
                        drag.update(m.column);
                    }
                    self.timeline_drag = Some(drag);
                }
            }
            return;
        }
        if matches!(
            m.kind,
            MouseEventKind::Down(_) | MouseEventKind::Up(MouseButton::Middle)
        ) {
            self.context_drag = None;
        }
        if matches!(m.kind, MouseEventKind::Down(_)) {
            self.clear_text_selection();
        } else if matches!(
            m.kind,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) && !self
            .selection
            .as_ref()
            .is_some_and(crate::selection::Selection::is_detail)
        {
            self.clear_rendered_selection();
        }
        if self.settings_open
            || self.confirm_quit
            || self.pending_discard.is_some()
            || self.pending_terminal_replace.is_some()
            || self.note_conflict.is_some()
            || self.custom_shell.is_some()
            || self.layout_name.is_some()
            || self.note_rename.is_some()
            || self.shell_rename.is_some()
            || self.export_prompt.is_some()
        {
            if self.settings_open && self.settings_page == SettingsPage::DataStorage {
                self.handle_storage_mouse(m);
            }
            return;
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some(rect) = self
                .hits
                .detached_indicator
                .filter(|rect| rect.contains((m.column, m.row).into()))
            {
                self.layout_menu = None;
                self.open_detached_menu_at(rect);
                return;
            }
            if let Some(&(pane, _)) =
                self.hits
                    .detail_settings_buttons
                    .iter()
                    .find(|(pane, rect)| {
                        rect.contains((m.column, m.row).into())
                            && self.kind_in(*pane) == pane::Kind::Detail
                    })
            {
                self.toggle_detail_settings(pane);
                return;
            }
        }
        if let Some(menu) = self.detail_settings_menu.clone() {
            let point = (m.column, m.row).into();
            let popup = self.hits.detail_settings_popup;
            match m.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(menu) = self.detail_settings_menu.as_mut() {
                        menu.selected = menu.selected.saturating_sub(1);
                    }
                }
                MouseEventKind::ScrollDown => {
                    if let Some(menu) = self.detail_settings_menu.as_mut() {
                        menu.selected = (menu.selected + 1)
                            .min(crate::detail_settings::DetailSettingAction::ALL.len() - 1);
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(&(_, action)) = self
                        .hits
                        .detail_settings_rows
                        .iter()
                        .find(|(rect, _)| rect.contains(point))
                    {
                        self.activate_detail_setting(menu.pane, action);
                    } else if popup.is_some_and(|rect| !rect.contains(point)) {
                        self.detail_settings_menu = None;
                    }
                }
                _ => {}
            }
            return;
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let point = (m.column, m.row).into();
            if let Some(&(pane, _)) =
                self.hits
                    .notepad_settings_buttons
                    .iter()
                    .find(|(pane, rect)| {
                        rect.contains(point)
                            && matches!(
                                self.kind_in(*pane),
                                pane::Kind::Notepad | pane::Kind::Empty
                            )
                    })
            {
                self.toggle_notepad_settings(pane);
                return;
            }
        }
        if self.notepad_settings_menu.is_some() {
            let point = (m.column, m.row).into();
            let popup = self.hits.notepad_settings_popup;
            if let MouseEventKind::Down(MouseButton::Left) = m.kind {
                if let Some(&(_, action)) = self
                    .hits
                    .notepad_settings_rows
                    .iter()
                    .find(|(rect, _)| rect.contains(point))
                {
                    self.activate_notepad_setting(action);
                } else if popup.is_some_and(|rect| !rect.contains(point)) {
                    self.notepad_settings_menu = None;
                }
            }
            return;
        }
        if self.discover_menu.is_some() {
            let point = (m.column, m.row).into();
            let hit = self
                .hits
                .discover
                .clone()
                .filter(|hits| hits.popup.contains(point));
            if let Some(hits) = hit {
                let count = self
                    .discover_menu
                    .as_ref()
                    .map_or(0, |menu| menu.matches.len());
                let selected = self.discover_menu.as_ref().map_or(0, |menu| menu.selected);
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        if let Some(menu) = &mut self.discover_menu {
                            menu.move_selection(false, false);
                        }
                    }
                    MouseEventKind::ScrollDown => {
                        if let Some(menu) = &mut self.discover_menu {
                            menu.move_selection(true, false);
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left) => {
                        if let Some((harness, _)) = hits
                            .harness_tabs
                            .iter()
                            .find(|(_, rect)| rect.contains(point))
                        {
                            self.select_discover_harness(*harness);
                        } else if hits.refresh.is_some_and(|rect| rect.contains(point)) {
                            self.refresh_discover_menu();
                        } else if hits.inspect.is_some_and(|rect| rect.contains(point)) {
                            self.choose_discover(selected, sessions::DiscoverAction::Inspect);
                        } else if hits.follow.is_some_and(|rect| rect.contains(point)) {
                            self.choose_discover(selected, sessions::DiscoverAction::Follow);
                        } else if let Some(index) = hits
                            .delete_buttons
                            .iter()
                            .find(|(_, rect)| rect.contains(point))
                            .map(|(index, _)| *index)
                        {
                            self.remove_discover_visible(&[index]);
                        } else if m.column > hits.popup.x
                            && m.row >= hits.rows_y
                            && m.row < hits.rows_y.saturating_add(hits.rows_height)
                        {
                            let index = hits.first + usize::from(m.row - hits.rows_y);
                            if index < count {
                                if let Some(menu) = &mut self.discover_menu {
                                    menu.selected = index;
                                }
                                self.choose_discover(index, sessions::DiscoverAction::Inspect);
                            }
                        }
                    }
                    _ => {}
                }
            } else if m.kind == MouseEventKind::Down(MouseButton::Left) {
                self.discover_menu = None;
            }
            return;
        }
        if self.handle_terminal_gesture(m) {
            return;
        }
        if self.handle_notepad_gesture(m) {
            return;
        }
        if !matches!(m.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
            && !self.current_geometry()
        {
            return;
        }
        let point = (m.column, m.row).into();
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some(&(pane, _)) =
                self.hits
                    .notepad_paste_selectors
                    .iter()
                    .find(|(pane, rect)| {
                        rect.contains(point)
                            && matches!(
                                self.kind_in(*pane),
                                pane::Kind::Notepad | pane::Kind::Empty
                            )
                    })
            {
                self.win.layout.set_focus(pane);
                self.open_notepad_paste_menu(pane);
                return;
            }
            if let Some(&(pane, _)) = self.hits.notepad_paste_buttons.iter().find(|(pane, rect)| {
                rect.contains(point)
                    && matches!(self.kind_in(*pane), pane::Kind::Notepad | pane::Kind::Empty)
            }) {
                self.win.layout.set_focus(pane);
                self.paste_notepad_to_terminal(pane);
                return;
            }
            if self.hits.timeline_toggle.is_some_and(|r| r.contains(point)) {
                self.show_timeline = !self.show_timeline;
                return;
            }
            if let Some(&(action, _)) = self
                .hits
                .playback_buttons
                .iter()
                .find(|(_, r)| r.contains(point))
            {
                self.layout_menu = None;
                self.tab_menu = None;
                self.shell_menu = None;
                self.detached_menu = None;
                self.session_menu = None;
                self.discover_menu = None;
                self.playback_control(action);
                return;
            }
            if let Some(&(session, _)) = self
                .hits
                .session_path_buttons
                .iter()
                .find(|(_, rect)| rect.contains(point))
            {
                self.copy_session_recording_path(session);
                return;
            }
        }

        if m.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .hits
                .layout_button
                .is_some_and(|rect| rect.contains(point))
        {
            self.layout_menu = if self.layout_menu.is_some() {
                None
            } else {
                Some(0)
            };
            self.tab_menu = None;
            self.shell_menu = None;
            self.detached_menu = None;
            self.session_menu = None;
            self.discover_menu = None;
            return;
        }
        if self.layout_menu.is_some() {
            if let Some((rect, first)) = self.hits.layout_menu {
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        self.layout_menu = Some(self.layout_menu.unwrap().saturating_sub(1))
                    }
                    MouseEventKind::ScrollDown => {
                        self.layout_menu = Some(
                            (self.layout_menu.unwrap() + 1).min(self.layout_labels().len() - 1),
                        )
                    }
                    MouseEventKind::Down(MouseButton::Left) => {
                        if rect.contains(point)
                            && m.row > rect.y
                            && m.row < rect.bottom() - 1
                            && m.column > rect.x
                            && m.column < rect.right() - 1
                        {
                            self.choose_layout(first + usize::from(m.row - rect.y - 1));
                        } else {
                            self.layout_menu = None;
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        let point = (m.column, m.row).into();
        if self.detached_menu.is_some() {
            if let Some((popup, first)) = self
                .hits
                .detached_menu
                .filter(|(area, _)| area.contains(point))
            {
                let count = self.detached_terminals().len();
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        if let Some(menu) = &mut self.detached_menu {
                            menu.selected = menu.selected.saturating_sub(1);
                        }
                    }
                    MouseEventKind::ScrollDown => {
                        if let Some(menu) = &mut self.detached_menu {
                            menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left)
                        if m.row > popup.y
                            && m.row < popup.bottom() - 1
                            && m.column > popup.x
                            && m.column < popup.right() - 1 =>
                    {
                        let index = first + usize::from(m.row - popup.y - 1);
                        let terminate = m.column == popup.right().saturating_sub(2);
                        self.choose_detached(index, terminate);
                    }
                    _ => {}
                }
                return;
            }
            if !matches!(m.kind, MouseEventKind::Down(_)) {
                return;
            }
            self.detached_menu = None;
            return;
        }
        if self.tab_menu.is_some() {
            if let Some((popup, first)) =
                self.hits.note_menu.filter(|(area, _)| area.contains(point))
            {
                let count = self.note_menu_len();
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        if let Some(menu) = &mut self.note_menu {
                            menu.selected = menu.selected.saturating_sub(1);
                        }
                    }
                    MouseEventKind::ScrollDown => {
                        if let Some(menu) = &mut self.note_menu {
                            menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left)
                        if m.row > popup.y
                            && m.row < popup.bottom() - 1
                            && m.column > popup.x
                            && m.column < popup.right() - 1 =>
                    {
                        let index = first + usize::from(m.row - popup.y - 1);
                        if index < count {
                            self.choose_note_menu(index);
                        }
                    }
                    _ => {}
                }
                return;
            }
            if let Some((popup, first)) = self
                .hits
                .session_menu
                .filter(|(area, _)| area.contains(point))
            {
                let count = self.session_menu_entries().len();
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        if let Some(menu) = &mut self.session_menu {
                            menu.selected = menu.selected.saturating_sub(1);
                        }
                    }
                    MouseEventKind::ScrollDown => {
                        if let Some(menu) = &mut self.session_menu {
                            menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left)
                        if m.row > popup.y
                            && m.row < popup.bottom() - 1
                            && m.column > popup.x
                            && m.column < popup.right() - 1 =>
                    {
                        let index = first + usize::from(m.row - popup.y - 1);
                        let remove = m.column == popup.right().saturating_sub(2);
                        self.choose_session(index, remove);
                    }
                    _ => {}
                }
                return;
            }
            if self.session_menu.is_some() && !matches!(m.kind, MouseEventKind::Down(_)) {
                return;
            }
            self.session_menu = None;
            self.note_menu = None;
            if let Some((popup, first)) = self
                .hits
                .shell_menu
                .filter(|(area, _)| area.contains(point))
            {
                if let Some(menu) = &mut self.shell_menu {
                    match m.kind {
                        MouseEventKind::ScrollUp => menu.selected = menu.selected.saturating_sub(1),
                        MouseEventKind::ScrollDown => {
                            menu.selected = (menu.selected + 1).min(menu.choices.len());
                        }
                        MouseEventKind::Down(MouseButton::Left)
                            if m.row > popup.y
                                && m.row < popup.bottom() - 1
                                && m.column > popup.x
                                && m.column < popup.right() - 1 =>
                        {
                            self.choose_shell(first + usize::from(m.row - popup.y - 1));
                        }
                        _ => {}
                    }
                    return;
                }
            }
            if !matches!(m.kind, MouseEventKind::Down(_)) {
                return;
            }
            if m.kind == MouseEventKind::Down(MouseButton::Left)
                && self
                    .hits
                    .shell_menu_trigger
                    .is_some_and(|area| area.contains(point))
            {
                if self.shell_menu.is_some() {
                    self.shell_menu = None;
                } else {
                    self.open_shell_menu();
                }
                return;
            }
            self.shell_menu = None;
            if let Some(area) = self
                .hits
                .tab_menu
                .filter(|area| area.contains((m.column, m.row).into()))
            {
                if m.kind == MouseEventKind::Down(MouseButton::Left) {
                    let row = usize::from(m.row - area.y);
                    let action = if row > 0 {
                        self.tab_menu_rows().get(row - 1).map(|row| row.action)
                    } else {
                        None
                    };
                    if let Some(action) = action {
                        self.perform_tab_menu_action(action);
                    }
                }
                return;
            }
            self.close_tab_menu();
            if m.kind == MouseEventKind::Down(MouseButton::Left) {
                return;
            }
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some(track) = self.hits.timeline_track.filter(|r| r.contains(point)) {
                let mut drag = TimelineDrag {
                    track,
                    total: self.playback().unwrap().total().unwrap().0,
                    target: Duration::ZERO,
                };
                drag.update(m.column);
                self.timeline_drag = Some(drag);
                return;
            }
        }
        let target = self
            .hits
            .bodies
            .iter()
            .copied()
            .find(|&(pane, kind, rect)| rect.contains(point) && self.kind_in(pane) == kind);
        if let Some((pane, pane::Kind::Shell(shell), _)) = target {
            if let Some(area) = self
                .hits
                .text_areas
                .iter()
                .copied()
                .find(|a| a.pane == pane && a.rect.contains(point))
            {
                let select = matches!(m.kind, MouseEventKind::Down(MouseButton::Left))
                    && m.modifiers.contains(KeyModifiers::SHIFT);
                if matches!(m.kind, MouseEventKind::Down(_)) {
                    self.win.layout.set_focus(pane);
                }
                if !select
                    && !matches!(m.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
                    && self.send_mouse(shell, area.rect, m)
                {
                    if let MouseEventKind::Down(button) = m.kind {
                        self.child_drag = Some((pane, shell, button));
                    }
                    return;
                }
                if m.kind == MouseEventKind::Down(MouseButton::Left)
                    && self.ws.shells.contains_key(&shell)
                {
                    self.begin_terminal_selection(pane, shell, area.rect, m);
                    return;
                }
            }
        }
        if m.kind == MouseEventKind::Down(MouseButton::Right) {
            if let Some(&(tab_id, id, anchor)) = self
                .hits
                .tabs
                .iter()
                .find(|(_, _, rect)| rect.contains((m.column, m.row).into()))
            {
                if self
                    .win
                    .tab_strip(id)
                    .is_some_and(|strip| strip.contains(tab_id))
                {
                    self.win.layout.set_focus(id);
                    self.tab_menu = Some((id, anchor));
                    self.tab_menu_tab = Some(tab_id);
                    self.shell_menu = None;
                    self.detached_menu = None;
                    self.session_menu = None;
                    self.discover_menu = None;
                    self.note_menu = None;
                }
            }
            return;
        }
        let wall = target.and_then(|(id, kind, _)| {
            matches!(kind, pane::Kind::Wall | pane::Kind::SessionTab(_)).then_some(id)
        });
        // The responsive view is the one under the pointer, or the one that started a pan.
        let pan_view = wall.and_then(|pane| self.session_view(pane)).or_else(|| {
            let drag = self.context_drag.as_ref()?;
            self.session_view(drag.pane)
        });
        if pan_view.is_some_and(|view| self.win.views.get(view).mode.is_context()) {
            if m.kind == MouseEventKind::Drag(MouseButton::Middle) {
                self.drag_context(m.column, m.row, viewport_h);
                return;
            }
            let shift = m.modifiers.contains(KeyModifiers::SHIFT);
            if let (Some(pane), Some(view)) = (wall, pan_view) {
                let right = match m.kind {
                    MouseEventKind::Down(MouseButton::Middle) => {
                        self.context_drag = Some(ContextDrag {
                            pane,
                            x: m.column,
                            y: m.row,
                        });
                        return;
                    }
                    MouseEventKind::ScrollLeft => Some(false),
                    MouseEventKind::ScrollRight => Some(true),
                    MouseEventKind::ScrollUp if shift => Some(false),
                    MouseEventKind::ScrollDown if shift => Some(true),
                    _ => None,
                };
                if let Some(right) = right {
                    self.note_session_input(view);
                    self.session_input_geometry(view, pane, viewport_h);
                    self.pan_horizontal(view, right);
                    return;
                }
            }
        }
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let point = (m.column, m.row).into();
                if let Some(&(owner, _)) = self.hits.export_buttons.iter().find(|(owner, rect)| {
                    rect.contains(point)
                        && matches!(
                            self.kind_in(*owner),
                            crate::app::pane::Kind::Wall | crate::app::pane::Kind::SessionTab(_)
                        )
                }) {
                    self.win.layout.set_focus(owner);
                    self.open_export_menu(owner);
                    return;
                }
                if let Some(&(pane, _, size)) = self
                    .hits
                    .size_buttons
                    .iter()
                    .find(|(_, r, _)| r.contains(point))
                {
                    self.win.layout.set_focus(pane);
                    if let Some(view) = self.session_view(pane) {
                        self.note_session_input(view);
                        self.win.views.get_mut(view).size = size;
                    }
                    return;
                }
                if let Some(&(pane, _, mode)) =
                    self.hits.mode_buttons.iter().find(|(owner, r, _)| {
                        r.contains(point)
                            && matches!(
                                self.kind_in(*owner),
                                crate::app::pane::Kind::Wall
                                    | crate::app::pane::Kind::SessionTab(_)
                            )
                    })
                {
                    self.win.layout.set_focus(pane);
                    if let Some(view) = self.session_view(pane) {
                        self.note_session_input(view);
                        self.switch_wall_mode_in(view, mode);
                    }
                    return;
                }
                if let Some(&(shell_id, bar)) = self
                    .hits
                    .shell_scrollbars
                    .iter()
                    .find(|(_, bar)| bar.track.contains(point))
                {
                    self.drag = None;
                    let grab_offset = if bar.thumb.contains(point) {
                        m.row - bar.thumb.y
                    } else {
                        let offset = bar.thumb.height / 2;
                        if let Some(tab) = self.ws.shells.get_mut(&shell_id) {
                            tab.scroll_to(bar.max_scroll - bar.scroll_at(m.row, offset));
                        }
                        offset
                    };
                    self.shell_scroll_drag = Some((bar.pane, shell_id, grab_offset));
                    return;
                }
                if let Some(&(pane, _)) = self.hits.live_buttons.iter().find(|(pane, rect)| {
                    rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                }) {
                    self.win.layout.set_focus(pane);
                    self.toggle_live(pane);
                    return;
                }
                if let Some(&(pane, _)) =
                    self.hits.detail_pin_buttons.iter().find(|(pane, rect)| {
                        rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                    })
                {
                    self.win.layout.set_focus(pane);
                    self.toggle_detail_pin(pane);
                    return;
                }
                if let Some(&(pane, _)) =
                    self.hits
                        .detail_settings_buttons
                        .iter()
                        .find(|(pane, rect)| {
                            rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                        })
                {
                    self.toggle_detail_settings(pane);
                    return;
                }
                if let Some(&(pane, _)) =
                    self.hits.detail_copy_buttons.iter().find(|(pane, rect)| {
                        rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                    })
                {
                    self.win.layout.set_focus(pane);
                    self.copy_detail_markdown(pane);
                    return;
                }
                let section_click = self
                    .hits
                    .detail_section_buttons
                    .iter()
                    .find(|(pane, rect, _)| {
                        rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                    })
                    .map(|(pane, _, key)| (*pane, key.clone()));
                if let Some((pane, key)) = section_click {
                    self.win.layout.set_focus(pane);
                    self.toggle_detail_section(pane, &key);
                    return;
                }
                if let Some(&(pane, _)) = self
                    .hits
                    .metadata_buttons
                    .iter()
                    .find(|(_, r)| r.contains(point))
                {
                    self.win.layout.set_focus(pane);
                    self.toggle_metadata(pane);
                    return;
                }
                if let Some(bar) = self.hits.detail_scrollbars.iter().copied().find(|bar| {
                    bar.track.contains(point) && self.kind_in(bar.pane) == pane::Kind::Detail
                }) {
                    self.win.layout.set_focus(bar.pane);
                    self.drag = None;
                    let grab_offset = if bar.thumb.contains(point) {
                        m.row - bar.thumb.y
                    } else {
                        let offset = bar.thumb.height / 2;
                        let viewport = &mut self.prepare_detail(bar.pane).viewport;
                        viewport.scroll = bar.scroll_at(m.row, offset).min(viewport.max_scroll);
                        offset
                    };
                    self.detail_scroll_drag = Some((bar.pane, grab_offset));
                    return;
                }

                let position = (m.column, m.row).into();
                // The Changes header switch flips grid <-> tree view.
                if let Some(&(pane, _)) =
                    self.hits.changes_view_buttons.iter().find(|(pane, rect)| {
                        rect.contains(position) && self.kind_in(*pane) == pane::Kind::Changes
                    })
                {
                    self.win.layout.set_focus(pane);
                    self.toggle_changes_tree();
                    return;
                }
                // The Changes header +/− buttons step the tile grid size.
                if let Some(&(pane, step, _)) =
                    self.hits
                        .changes_grid_buttons
                        .iter()
                        .find(|(pane, _, rect)| {
                            rect.contains(position) && self.kind_in(*pane) == pane::Kind::Changes
                        })
                {
                    self.win.layout.set_focus(pane);
                    self.adjust_changes_grid(step);
                    return;
                }
                // A modified Changes file pops its diff on click; an
                // unmodified tree neighbour has no diff, so it opens.
                if let Some(&(pane, index, _)) =
                    self.hits.changes_tiles.iter().find(|(pane, _, rect)| {
                        rect.contains(position) && self.kind_in(*pane) == pane::Kind::Changes
                    })
                {
                    self.win.layout.set_focus(pane);
                    self.open_changes_diff_at(index);
                    return;
                }
                if let Some((pane, path, _)) = self
                    .hits
                    .changes_tree_files
                    .iter()
                    .find(|(pane, _, rect)| {
                        rect.contains(position) && self.kind_in(*pane) == pane::Kind::Changes
                    })
                    .cloned()
                {
                    self.win.layout.set_focus(pane);
                    self.open_file_in_editor(&path);
                    return;
                }
                // The file link in the detail pane is a real link: try to open it.
                if let Some(link) = self
                    .hits
                    .file_links
                    .iter()
                    .find(|link| link.rect.contains(position))
                {
                    if let Some(pane) = link.imported_pane {
                        self.open_imported_file(pane);
                        return;
                    }
                    let url = link.url.clone();
                    self.open_path(&url);
                    return;
                }
                if let Some(&(id, _)) = self
                    .hits
                    .add_session_tabs
                    .iter()
                    .find(|(_, rect)| rect.contains(position))
                {
                    if m.modifiers.contains(KeyModifiers::SHIFT) {
                        self.reopen_closed_tabs(id);
                    } else {
                        self.add_session_tab(id);
                    }
                    return;
                }
                // A divider line: start dragging it. This is hit first, so a drag on the border
                // between two panes resizes them instead of selecting text in either.
                if let Some(d) = self
                    .hits
                    .dividers
                    .iter()
                    .find(|d| grabs(d, m.column, m.row))
                {
                    // Read the ratio from the tree, not from the drawn divider: the drawn one is
                    // from the last frame, so chaining drags would start from a stale value.
                    let start_ratio = self.win.layout.ratio_of(d.split).unwrap_or(d.ratio);
                    self.drag = Some(Drag {
                        split: d.split,
                        dir: d.dir,
                        start: (m.column, m.row),
                        start_ratio,
                        parent: d.parent,
                    });
                    return;
                }
                if let Some((id, _, _)) = target {
                    self.win.layout.set_focus(id);
                }
                if let Some(pane) = wall {
                    if let Some(view) = self.session_view(pane) {
                        self.note_session_input(view);
                        let selected = self
                            .hits
                            .blocks
                            .iter()
                            .find(|(_, rect)| rect.contains(position))
                            .map(|(event, _)| *event);
                        let view = self.win.views.get_mut(view);
                        if view.mode.is_context() {
                            view.context_panned = false;
                        }
                        view.sel = selected;
                        self.flow_resync_selection();
                    }
                    return;
                }

                if let Some(&(tab, owner, _)) = self
                    .hits
                    .tabs
                    .iter()
                    .find(|(_, _, rect)| rect.contains(position))
                {
                    // A frame can outlive the tab it recorded; recheck identity
                    // so a stale hit target cannot activate a replacement tab.
                    if self
                        .win
                        .tab_strip(owner)
                        .is_some_and(|strip| strip.contains(tab))
                    {
                        self.win.layout.set_focus(owner);
                        self.activate_tab(owner, tab);
                    }
                    return;
                }
                if let Some(bar) = self.hits.notepad_scrollbars.iter().copied().find(|bar| {
                    bar.track.contains(point)
                        && matches!(
                            self.kind_in(bar.pane),
                            pane::Kind::Notepad | pane::Kind::Empty
                        )
                }) {
                    self.win.layout.set_focus(bar.pane);
                    self.notepad_drag = None;
                    let grab_offset = if bar.thumb.contains(point) {
                        m.row.saturating_sub(bar.thumb.y)
                    } else {
                        let offset = bar.thumb.height / 2;
                        let scroll = bar.scroll_at(m.row, offset);
                        self.set_notepad_scroll(bar.pane, usize::from(scroll));
                        offset
                    };
                    self.notepad_scroll_drag = Some((bar.pane, grab_offset));
                    return;
                }
                if let Some(&(pane, area)) = self.hits.notepad_areas.iter().find(|(pane, area)| {
                    area.contains((m.column, m.row).into())
                        && matches!(self.kind_in(*pane), pane::Kind::Notepad | pane::Kind::Empty)
                }) {
                    self.win.layout.set_focus(pane);
                    let shift = m.modifiers.contains(KeyModifiers::SHIFT);
                    self.notepad_mouse_down(pane, area, m.column, m.row, shift);
                    self.notepad_drag = Some(pane);
                    return;
                }
                if !m.modifiers.contains(KeyModifiers::SHIFT)
                    || matches!(target, Some((_, pane::Kind::Shell(_), _)))
                {
                    if let Some(area) = self.hits.text_areas.iter().copied().find(|area| {
                        area.rect.contains(position) && self.kind_in(area.pane) == area.kind
                    }) {
                        let point = (m.column, m.row);
                        let detail = (area.kind == pane::Kind::Detail)
                            .then(|| {
                                self.hits.detail_surfaces.iter().rev().find_map(|surface| {
                                    (surface.pane == area.pane && surface.kind == area.kind)
                                        .then(|| {
                                            surface
                                                .position_at(area, point)
                                                .map(|position| (surface.key.clone(), position))
                                        })
                                        .flatten()
                                })
                            })
                            .flatten();
                        self.selection = Some(match detail {
                            Some((key, position)) => {
                                crate::selection::Selection::new_detail(area, key, position)
                            }
                            None => crate::selection::Selection::new(area, point),
                        });
                    }
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let Some((id, kind, _)) = target else { return };
                let rows = if m.kind == MouseEventKind::ScrollUp {
                    -3
                } else {
                    3
                };
                match kind {
                    pane::Kind::Detail => {
                        // The action row is chrome. The text rectangle includes the
                        // scrollbar, which scrolls this same viewport.
                        if self
                            .hits
                            .text_areas
                            .iter()
                            .any(|a| a.pane == id && a.rect.contains(point))
                        {
                            self.prepare_detail(id).viewport.scroll_by(rows);
                        }
                    }
                    pane::Kind::Answer => self.answer_viewport(id).scroll_by(rows),
                    // Content wheels are resolved inside PtyTab. Only the
                    // scrollbar gutter can reach this branch.
                    pane::Kind::Shell(shell) => {
                        if let Some(tab) = self.ws.shells.get_mut(&shell) {
                            tab.history_wheel(m.kind);
                        }
                    }
                    pane::Kind::System => {}
                    pane::Kind::Changes => {
                        if self.changes.tree_mode {
                            self.changes.tree_scroll = self
                                .changes
                                .tree_scroll
                                .saturating_add_signed(rows as isize);
                        } else {
                            let cols = self.changes.cols.max(1) as isize;
                            self.move_changes_selection(if rows > 0 { cols } else { -cols });
                        }
                    }
                    pane::Kind::Notepad | pane::Kind::Empty => {
                        self.scroll_notepad(id, rows as isize, viewport_h);
                    }
                    pane::Kind::Wall | pane::Kind::SessionTab(_) => {
                        if let Some(view) = self.session_view(id) {
                            self.note_session_input(view);
                            self.scroll_session_wheel(view, id, viewport_h, rows)
                        }
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if self
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.dragging && selection.is_detail())
                {
                    let point = self.detail_selection_position((m.column, m.row));
                    if let (Some(point), Some(selection)) = (point, self.selection.as_mut()) {
                        selection.extend_detail(point);
                    }
                    return;
                }
                if let Some(selection) = &mut self.selection {
                    if selection.dragging {
                        selection.extend((m.column, m.row));
                    }
                    return;
                }
                if let Some((pane, shell_id, grab_offset)) = self.shell_scroll_drag {
                    if let Some((_, bar)) = self
                        .hits
                        .shell_scrollbars
                        .iter()
                        .find(|(shell, bar)| *shell == shell_id && bar.pane == pane)
                    {
                        if let Some(tab) = self.ws.shells.get_mut(&shell_id) {
                            let scroll =
                                bar.scroll_at(m.row, grab_offset.min(bar.thumb.height - 1));
                            tab.scroll_to(bar.max_scroll - scroll);
                        }
                    }
                    return;
                }
                if let Some((pane, grab_offset)) = self.detail_scroll_drag {
                    if let Some(bar) =
                        self.hits.detail_scrollbars.iter().copied().find(|bar| {
                            bar.pane == pane && self.kind_in(pane) == pane::Kind::Detail
                        })
                    {
                        let viewport = &mut self.prepare_detail(pane).viewport;
                        viewport.scroll = bar
                            .scroll_at(m.row, grab_offset.min(bar.thumb.height - 1))
                            .min(viewport.max_scroll);
                    }
                    return;
                }
                if let Some((pane, grab_offset)) = self.notepad_scroll_drag {
                    if let Some(bar) = self.hits.notepad_scrollbars.iter().copied().find(|bar| {
                        bar.pane == pane
                            && matches!(self.kind_in(pane), pane::Kind::Notepad | pane::Kind::Empty)
                    }) {
                        let scroll = bar
                            .scroll_at(m.row, grab_offset.min(bar.thumb.height.saturating_sub(1)));
                        self.set_notepad_scroll(pane, usize::from(scroll));
                    }
                    return;
                }

                // Resize relative to where the drag started, so the grabbed line does not jump to
                // the pointer. Ratio is clamped by the layout, which also keeps both panes usable.
                if let Some(d) = self.drag {
                    let (ratio, span, start_coord, now) = match d.dir {
                        crate::bsp::Dir::Horizontal => (
                            d.parent.width.saturating_sub(1),
                            d.parent.width.saturating_sub(1),
                            d.start.0,
                            m.column,
                        ),
                        crate::bsp::Dir::Vertical => (
                            d.parent.height.saturating_sub(1),
                            d.parent.height.saturating_sub(1),
                            d.start.1,
                            m.row,
                        ),
                    };
                    let _ = ratio;
                    if span > 0 {
                        let delta = (now as i32 - start_coord as i32) as f32 / span as f32;
                        self.win.layout.set_ratio(d.split, d.start_ratio + delta);
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let detail_point = self
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.dragging && selection.is_detail())
                    .then(|| self.detail_selection_position((m.column, m.row)))
                    .flatten();
                let had_dragging = self
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.dragging);
                let finished = if let Some(selection) = self
                    .selection
                    .as_mut()
                    .filter(|selection| selection.dragging)
                {
                    if selection.is_detail() {
                        selection.finish_detail(detail_point)
                    } else {
                        selection.finish((m.column, m.row))
                    }
                } else {
                    false
                };
                if had_dragging {
                    if finished {
                        self.copy_selection = true;
                    } else {
                        self.clear_text_selection();
                    }
                }
                self.drag = None;
                self.detail_scroll_drag = None;
                self.notepad_scroll_drag = None;
                self.shell_scroll_drag = None;
            }
            _ => {}
        }
    }
}
