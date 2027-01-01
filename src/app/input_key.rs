use super::*;

impl App {
    fn handle_settings_key(&mut self, key: KeyEvent) {
        use crate::appearance::ColorChoice;
        use SettingsPage::*;

        if self.settings_page == Shortcuts && (self.shortcuts.searching || self.shortcuts.capturing)
        {
            self.settings_open = self.shortcuts.edit(key);
            return;
        }
        if let Some(mut edit) = self.border_color_edit.take() {
            match (key.code, key.modifiers) {
                (KeyCode::Esc, KeyModifiers::NONE) => return,
                (KeyCode::Enter, KeyModifiers::NONE) => {
                    let text = edit.input.text.iter().collect::<String>();
                    let Some(color) = crate::appearance::parse_hex_color(&text) else {
                        edit.error = Some("Use #rrggbb".into());
                        self.border_color_edit = Some(edit);
                        return;
                    };
                    match edit.field {
                        BorderColorField::Focused => self.border_focused_color = Some(color),
                        BorderColorField::Unfocused => self.border_unfocused_color = Some(color),
                    }
                    return;
                }
                (KeyCode::Char('u' | 'a'), KeyModifiers::CONTROL) => {
                    edit.input.text.clear();
                    edit.input.cursor = 0;
                    edit.error = None;
                }
                _ => {
                    edit.input.edit(key);
                    edit.error = None;
                }
            }
            self.border_color_edit = Some(edit);
            return;
        }
        // Editor-path text entry swallows keys (Tab included) until saved
        // or cancelled, like the border-color edit above.
        if self.settings_page == Editor {
            if let Some(mut input) = self.editor_path_edit.take() {
                match key.code {
                    KeyCode::Enter => {
                        self.editor_path = input.text.iter().collect::<String>().trim().to_owned();
                        if !self.editor_path.is_empty() {
                            self.editor_mode = EditorMode::Custom;
                        }
                    }
                    KeyCode::Esc => {}
                    _ => {
                        input.edit(key);
                        self.editor_path_edit = Some(input);
                    }
                }
                return;
            }
        }
        match (key.code, key.modifiers) {
            (KeyCode::Tab, KeyModifiers::NONE) => {
                let next = self.settings_page.adjacent(false);
                self.change_settings_page(next);
                return;
            }
            (KeyCode::BackTab | KeyCode::Tab, KeyModifiers::SHIFT)
            | (KeyCode::BackTab, KeyModifiers::NONE) => {
                let next = self.settings_page.adjacent(true);
                self.change_settings_page(next);
                return;
            }
            _ => {}
        }
        if self.settings_page == Shortcuts {
            self.settings_open = self.shortcuts.edit(key);
            return;
        }
        if self.settings_page == DataStorage && self.handle_storage_key(key) {
            return;
        }
        if !key.modifiers.is_empty() {
            return;
        }
        match (self.settings_page, key.code) {
            (_, KeyCode::Esc) => {
                self.settings_open = false;
                self.border_color_edit = None;
            }
            (Display, KeyCode::Char('1')) => self.show_top_bar = !self.show_top_bar,
            (Display, KeyCode::Char('2')) => self.show_bottom_bar = !self.show_bottom_bar,
            (Display, KeyCode::Char('3')) => self.show_shortcut_hints = !self.show_shortcut_hints,
            (Display, KeyCode::Char('4')) => self.show_timeline = !self.show_timeline,
            (Theme, KeyCode::Char('1')) => self.theme = self.theme.next(),
            (Theme, KeyCode::Char('2')) => self.border_style = self.border_style.next(),
            (Theme, KeyCode::Char('3')) => self.begin_border_color_edit(BorderColorField::Focused),
            (Theme, KeyCode::Char('4')) => {
                self.begin_border_color_edit(BorderColorField::Unfocused)
            }
            (Session, KeyCode::Char('1')) => {
                self.session_colors.input = self.session_colors.input.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('3')) => {
                self.session_colors.output = self.session_colors.output.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('4')) => {
                self.session_colors.background = self
                    .session_colors
                    .background
                    .next(ColorChoice::BACKGROUNDS)
            }
            (Session, KeyCode::Char('5')) => {
                self.session_colors.request = self.session_colors.request.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('6')) => {
                self.session_colors.answer = self.session_colors.answer.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('7')) => {
                self.session_colors.selection =
                    self.session_colors.selection.next(ColorChoice::HIGHLIGHTS)
            }
            (Session, KeyCode::Char('8')) => {
                use crate::appearance::ColorProfile::*;
                self.session_colors.profile = match self.session_colors.profile {
                    Rounds => Duration,
                    Duration => Rounds,
                };
            }
            (Session, KeyCode::Char('2')) => self.brick_weight = self.brick_weight.next(),
            (Monitoring, KeyCode::Char('1')) => {
                self.set_gev_monitoring(!self.monitor_gev);
            }
            (Monitoring, KeyCode::Char('2')) => {
                self.set_codex_monitoring(!self.codex_monitoring_enabled());
            }
            (Recording, KeyCode::Char('1')) => {
                self.set_terminal_input_recording(!self.record_terminal_input);
            }
            (Recording, KeyCode::Char('2')) => {
                self.set_terminal_output_recording(!self.record_terminal_output);
            }
            (Editor, KeyCode::Char('1')) => {
                self.editor_mode = match self.editor_mode {
                    EditorMode::Default => EditorMode::Custom,
                    EditorMode::Custom => EditorMode::Default,
                };
            }
            (Editor, KeyCode::Char('2')) => {
                self.editor_path_edit = Some(PromptInput {
                    text: self.editor_path.chars().collect(),
                    cursor: self.editor_path.chars().count(),
                });
            }
            _ => {}
        }
    }

    fn begin_border_color_edit(&mut self, field: BorderColorField) {
        let current = match field {
            BorderColorField::Focused => self.border_focused_color,
            BorderColorField::Unfocused => self.border_unfocused_color,
        };
        let text = current
            .and_then(crate::appearance::format_hex_color)
            .unwrap_or_default();
        self.border_color_edit = Some(BorderColorEdit {
            field,
            input: PromptInput {
                cursor: text.chars().count(),
                text: text.chars().collect(),
            },
            error: None,
        });
    }

    pub fn handle_key(&mut self, key: KeyEvent, viewport_h: u16) {
        self.feedback = None;
        if self
            .selection
            .as_ref()
            .is_some_and(crate::selection::Selection::is_detail)
        {
            if !self.detail_selection_current() {
                self.clear_text_selection();
            } else if self
                .selection
                .as_ref()
                .is_some_and(crate::selection::Selection::detail_needs_text)
            {
                let surfaces = self.hits.detail_surfaces.clone();
                self.resolve_detail_selection_text(&surfaces);
            }
        }
        let notepad_focus = self.notepad_editing_focus();
        let rendered_active = self
            .selection
            .as_ref()
            .is_some_and(crate::selection::Selection::is_active);
        let terminal_active = self.terminal_selection_text().is_some();
        let had_selection = rendered_active || terminal_active;
        let copy_chord = key.modifiers == KeyModifiers::CONTROL
            || (key.modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT)
                && !self.shortcuts.is_bound(key));
        let has_text = if rendered_active {
            self.selection.as_ref().and_then(|s| s.text()).is_some()
        } else {
            terminal_active
        };
        if !notepad_focus
            && had_selection
            && matches!(key.code, KeyCode::Char('c' | 'C'))
            && copy_chord
            && has_text
        {
            self.copy_selection = true;
            return;
        }
        let preserve_detail_scroll = key.modifiers.is_empty()
            && matches!(
                key.code,
                KeyCode::Char('j')
                    | KeyCode::Char('k')
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End
            )
            && {
                let pane = self.win.layout.focus();
                self.kind_in(pane) == pane::Kind::Detail
                    && self.selection.as_ref().is_some_and(|selection| {
                        selection.is_detail() && selection.area.pane == pane
                    })
            };
        if !preserve_detail_scroll && !notepad_focus {
            self.clear_text_selection();
        }
        if !notepad_focus
            && had_selection
            && !self.kind_is_shell()
            && key.code == KeyCode::Esc
            && key.modifiers.is_empty()
        {
            return;
        }

        if self.detail_settings_menu.is_some() && self.handle_detail_settings_key(key) {
            return;
        }

        if self.notepad_settings_menu.is_some() && self.handle_notepad_settings_key(key) {
            return;
        }

        if self.export_menu.is_some() && self.handle_export_menu_key(key) {
            return;
        }

        if self.notepad_paste_menu.is_some() && self.handle_notepad_paste_menu_key(key) {
            return;
        }

        use crate::shortcuts::Scope;

        if !notepad_focus
            && self.session_search.is_some()
            && self
                .shortcuts
                .resolve(key, Scope::Global)
                .is_some_and(|resolved| {
                    resolved.code == KeyCode::Char('f')
                        && resolved.modifiers.contains(KeyModifiers::CONTROL)
                })
        {
            self.open_session_search();
            return;
        }

        if self.session_search.is_some() && self.handle_session_search_key(key) {
            return;
        }

        if let Some(mut prompt) = self.custom_shell.take() {
            match key.code {
                KeyCode::Esc => {
                    self.close_tab_menu();
                }
                KeyCode::Enter => {
                    let text = prompt.input.text.iter().collect::<String>();
                    if let Err(error) = self.submit_custom_shell(&text) {
                        prompt.error = Some(error.to_string());
                        self.custom_shell = Some(prompt);
                    }
                }
                _ => {
                    prompt.input.edit(key);
                    self.custom_shell = Some(prompt);
                }
            }
            return;
        }

        if let Some(mut prompt) = self.export_prompt.take() {
            if prompt.saved.is_some() {
                match key.code {
                    KeyCode::Enter | KeyCode::Esc => return,
                    _ => {
                        self.export_prompt = Some(prompt);
                        return;
                    }
                }
            }
            match key.code {
                KeyCode::Esc => return,
                KeyCode::Enter => {
                    self.submit_export_prompt(prompt);
                    return;
                }
                _ => {
                    prompt.input.edit(key);
                    prompt.error = None;
                    self.feedback = None;
                    self.export_prompt = Some(prompt);
                    return;
                }
            }
        }

        if let Some(mut prompt) = self.note_rename.take() {
            match key.code {
                KeyCode::Esc => {
                    self.cancel_note_rename();
                    return;
                }
                KeyCode::Enter => {
                    self.note_rename = Some(prompt);
                    self.submit_note_rename();
                    return;
                }
                _ => {
                    prompt.input.edit(key);
                    prompt.error = None;
                    self.note_rename = Some(prompt);
                    return;
                }
            }
        }

        if let Some(mut prompt) = self.shell_rename.take() {
            match key.code {
                KeyCode::Esc => {
                    self.cancel_shell_rename();
                    return;
                }
                KeyCode::Enter => {
                    self.shell_rename = Some(prompt);
                    self.submit_shell_rename();
                    return;
                }
                _ => {
                    prompt.input.edit(key);
                    prompt.error = None;
                    self.shell_rename = Some(prompt);
                    return;
                }
            }
        }

        if self.note_conflict.is_some() {
            self.handle_note_conflict_key(key);
            return;
        }
        if self.pending_terminal_replace.is_some() {
            self.handle_terminal_replace_key(key);
            return;
        }
        if self.confirm_quit {
            match (key.code, key.modifiers) {
                (KeyCode::Enter | KeyCode::Char('y'), KeyModifiers::NONE) => {
                    self.accept_quit_confirmation();
                }
                (KeyCode::Char('n') | KeyCode::Esc, KeyModifiers::NONE) => {
                    self.cancel_quit_confirmation();
                }
                _ => {}
            }
            return;
        }
        if self.pending_discard.is_some() {
            match (key.code, key.modifiers) {
                (KeyCode::Enter | KeyCode::Char('y'), KeyModifiers::NONE) => {
                    self.accept_pending_discard();
                }
                (KeyCode::Char('n') | KeyCode::Esc, KeyModifiers::NONE) => {
                    self.cancel_pending_discard();
                }
                _ => {}
            }
            return;
        }
        // The diff window is modal: its keys win over shell Esc/Ctrl+C and
        // the global Esc-return-to-Session below.
        if self.changes.diff.is_some() && self.handle_diff_key(key) {
            return;
        }
        if self.notepad_editing_focus() && self.handle_notepad_key(key, viewport_h) {
            return;
        }
        // Physical interrupt and Escape belong to the focused terminal even
        // before discovery or after a recording ends. Modal controls win.
        if self.kind_is_shell()
            && self.layout_menu.is_none()
            && !self.settings_open
            && self.layout_name.is_none()
            && self.tab_menu.is_none()
            && self.discover_menu.is_none()
            && matches!(
                (key.code, key.modifiers),
                (KeyCode::Char('c' | 'C'), KeyModifiers::CONTROL)
                    | (KeyCode::Esc, KeyModifiers::NONE)
            )
        {
            self.send_terminal_key(key);
            return;
        }
        if self
            .shortcuts
            .resolve(key, Scope::Global)
            .is_some_and(|binding| binding.code == KeyCode::Char('c'))
        {
            self.confirm_quit = true;
            return;
        }

        if let Some(mut prompt) = self.layout_name.take() {
            match key.code {
                KeyCode::Esc => return,
                KeyCode::Enter => {
                    let name: String = prompt.input.text.iter().collect();
                    let name = name.trim();
                    if name.is_empty() || name.contains(['[', ']', '\r', '\n']) {
                        prompt.error = Some("Enter a name without [ or ].".into());
                    } else {
                        let saved = self.current_layout_preferences();
                        // Replacing a preset definition invalidates any live
                        // preserved presentation of its old saved body.
                        self.win
                            .inactive_layouts
                            .remove(&LayoutKey::Preset(name.to_owned()));
                        if let Some((_, body)) = self
                            .layout_presets
                            .iter_mut()
                            .find(|(label, _)| label == name)
                        {
                            *body = saved;
                        } else {
                            self.layout_presets.push((name.to_owned(), saved));
                        }
                        return;
                    }
                }
                _ => prompt.input.edit(key),
            }
            self.layout_name = Some(prompt);
            return;
        }
        if let Some(selected) = self.layout_menu {
            match key.code {
                KeyCode::Esc => self.layout_menu = None,
                KeyCode::Up => self.layout_menu = Some(selected.saturating_sub(1)),
                KeyCode::Down => {
                    self.layout_menu = Some((selected + 1).min(self.layout_labels().len() - 1))
                }
                KeyCode::Enter => self.choose_layout(selected),
                _ => {}
            }
            return;
        }
        if self.settings_open {
            self.handle_settings_key(key);
            return;
        }
        if self.detached_menu.is_some() {
            let count = self.detached_terminals().len();
            let selected = self.detached_menu.as_ref().map_or(0, |menu| menu.selected);
            match key.code {
                KeyCode::Esc | KeyCode::Left => self.detached_menu = None,
                KeyCode::Up => {
                    if let Some(menu) = &mut self.detached_menu {
                        menu.selected = menu.selected.saturating_sub(1);
                    }
                }
                KeyCode::Down => {
                    if let Some(menu) = &mut self.detached_menu {
                        menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                    }
                }
                KeyCode::Enter => self.choose_detached(selected, false),
                KeyCode::Char('x' | 'X') | KeyCode::Delete | KeyCode::Backspace => {
                    self.choose_detached(selected, true);
                }
                _ => {}
            }
            return;
        }
        if self.discover_menu.is_some() {
            let selected = self.discover_menu.as_ref().map_or(0, |menu| menu.selected);
            match (key.code, key.modifiers) {
                (KeyCode::Esc, _) => self.discover_menu = None,
                (KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right, _) => {
                    self.cycle_discover_harness(matches!(
                        key.code,
                        KeyCode::BackTab | KeyCode::Left
                    ));
                }
                (KeyCode::Char('r' | 'R'), KeyModifiers::CONTROL) | (KeyCode::F(5), _) => {
                    self.refresh_discover_menu();
                }
                (KeyCode::Up, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.move_selection(false, true);
                    }
                }
                (KeyCode::Down, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.move_selection(true, true);
                    }
                }
                (KeyCode::Up, _) => {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.move_selection(false, false);
                    }
                }
                (KeyCode::Down, _) => {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.move_selection(true, false);
                    }
                }
                (KeyCode::Enter, _) => {
                    self.choose_discover(selected, sessions::DiscoverAction::Inspect);
                }
                (KeyCode::Char('f' | 'F'), KeyModifiers::CONTROL) => {
                    self.choose_discover(selected, sessions::DiscoverAction::Follow);
                }
                (KeyCode::Char('x' | 'X') | KeyCode::Delete, _) => {
                    let multi = self
                        .discover_menu
                        .as_ref()
                        .is_some_and(|menu| !menu.marked.is_empty());
                    if multi {
                        self.remove_discover_selected();
                    } else {
                        self.choose_discover(selected, sessions::DiscoverAction::Remove);
                    }
                }
                (KeyCode::Char('u' | 'U'), KeyModifiers::CONTROL) => {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.filter.clear();
                        menu.selected = 0;
                        menu.error_clear();
                        menu.refilter();
                    }
                }
                (KeyCode::Backspace, _) => {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.filter.pop();
                        menu.selected = 0;
                        menu.error_clear();
                        menu.refilter();
                    }
                }
                (KeyCode::Char(c), modifiers)
                    if modifiers.is_empty() || modifiers == KeyModifiers::SHIFT =>
                {
                    if let Some(menu) = &mut self.discover_menu {
                        menu.filter.push(c);
                        menu.selected = 0;
                        menu.error_clear();
                        menu.refilter();
                    }
                }
                _ => {}
            }
            return;
        }
        if self.tab_menu.is_some() {
            if self.note_menu.is_some() {
                let count = self.note_menu_len();
                let selected = self.note_menu.as_ref().map_or(0, |menu| menu.selected);
                match key.code {
                    KeyCode::Esc | KeyCode::Left => self.note_menu = None,
                    KeyCode::Up => {
                        if let Some(menu) = &mut self.note_menu {
                            menu.selected = menu.selected.saturating_sub(1);
                        }
                    }
                    KeyCode::Down => {
                        if let Some(menu) = &mut self.note_menu {
                            menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                        }
                    }
                    KeyCode::Enter => self.choose_note_menu(selected),
                    _ => {}
                }
                return;
            }
            if self.session_menu.is_some() {
                let count = self.session_menu_entries().len();
                let selected = self.session_menu.as_ref().map_or(0, |menu| menu.selected);
                match key.code {
                    KeyCode::Esc | KeyCode::Left => self.session_menu = None,
                    KeyCode::Up => {
                        if let Some(menu) = &mut self.session_menu {
                            menu.selected = menu.selected.saturating_sub(1);
                        }
                    }
                    KeyCode::Down => {
                        if let Some(menu) = &mut self.session_menu {
                            menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                        }
                    }
                    KeyCode::Enter => self.choose_session(selected, false),
                    KeyCode::Char('u') if key.modifiers.is_empty() => {
                        self.stop_following_selected(selected)
                    }
                    KeyCode::Char('x' | 'X') | KeyCode::Delete | KeyCode::Backspace => {
                        self.choose_session(selected, true);
                    }
                    _ => {}
                }
                return;
            }
            if let Some(menu) = &mut self.shell_menu {
                match key.code {
                    KeyCode::Esc | KeyCode::Left => self.shell_menu = None,
                    KeyCode::Up => menu.selected = menu.selected.saturating_sub(1),
                    KeyCode::Down => {
                        menu.selected = (menu.selected + 1).min(menu.choices.len());
                    }
                    KeyCode::Enter => {
                        let index = menu.selected;
                        self.choose_shell(index);
                    }
                    _ => {}
                }
                return;
            }
            match key.code {
                KeyCode::Esc => self.close_tab_menu(),
                KeyCode::Right => self.open_shell_menu(),
                KeyCode::Char('t') if key.modifiers.is_empty() => self.open_detached_menu(),
                KeyCode::Char('n') if key.modifiers.is_empty() => self.open_note_menu(),
                KeyCode::Char('r') if key.modifiers.is_empty() => {
                    if let Some(row) = self.tab_menu_rows().into_iter().find(|row| {
                        matches!(
                            row.action,
                            TabMenuAction::RenameNote(_) | TabMenuAction::RenameShell(_)
                        )
                    }) {
                        self.perform_tab_menu_action(row.action);
                    }
                }
                KeyCode::Char('s') if key.modifiers.is_empty() => {
                    if self.tab_menu_on_session_tab() {
                        self.open_session_menu();
                    }
                }
                KeyCode::Char('h') if key.modifiers.is_empty() => {
                    if self.tab_menu_on_session_tab() {
                        self.open_discover_menu();
                    }
                }
                KeyCode::Char(number @ '1'..='7') if key.modifiers.is_empty() => {
                    self.choose_tab_type((number as u8 - b'1') as usize);
                }
                _ => {}
            }
            return;
        }
        if self.shortcuts.resolve(key, Scope::Settings).is_some() {
            self.settings_open = true;
            self.context_drag = None;
            self.drag = None;
            self.detail_scroll_drag = None;
            self.shell_scroll_drag = None;
            if self.settings_page == SettingsPage::DataStorage {
                self.storage_page_opened();
            }
            return;
        }

        let global = self
            .shortcuts
            .resolve(key, Scope::Global)
            .unwrap_or_else(|| KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
        let ctrl = global.modifiers.contains(KeyModifiers::CONTROL);
        let alt = global.modifiers.contains(KeyModifiers::ALT);

        if ctrl && alt {
            use crate::bsp::Direction;
            let direction = match global.code {
                KeyCode::Left => Direction::Left,
                KeyCode::Right => Direction::Right,
                KeyCode::Up => Direction::Up,
                KeyCode::Down => Direction::Down,
                _ => unreachable!("only pane navigation uses Ctrl+Alt"),
            };
            if let Some(id) =
                crate::bsp::neighbor(&self.hits.pane_rects, self.win.layout.focus(), direction)
            {
                self.win.layout.set_focus(id);
            }
            return;
        }

        if global.code == KeyCode::Esc {
            self.context_drag = None;
            self.drag = None;
            self.detail_scroll_drag = None;
            self.shell_scroll_drag = None;
            if !matches!(
                self.kind(),
                pane::Kind::Wall | pane::Kind::SessionTab(_) | pane::Kind::Empty
            ) {
                if let Some(id) = self
                    .win
                    .tabs
                    .iter()
                    .filter_map(|(&id, strip)| {
                        strip
                            .active_tab()
                            .map(Tab::legacy_kind)
                            .map(|kind| (id, kind))
                    })
                    .filter_map(|(id, kind)| {
                        matches!(kind, pane::Kind::Wall | pane::Kind::SessionTab(_)).then_some(id)
                    })
                    .min()
                {
                    self.win.layout.set_focus(id);
                } else {
                    self.set_kind(pane::Kind::Wall);
                }
            }
            return;
        }

        // Close the tab in the pane marked focused, even if the pointer has drifted away.
        if global.code == KeyCode::Char('w') && alt {
            self.close_focused_tab();
            return;
        }

        match global.code {
            KeyCode::Char('r') if ctrl => {
                self.open_shell();
                return;
            }
            KeyCode::Char('w') if ctrl => {
                self.close_focused_pane();
                return;
            }
            // Splits. Ctrl-V and Ctrl-- were a mistake: same direction as Vim's `:vsplit` but the
            // opposite of tmux's ctrl+b %, Ctrl-- needs three keys (ctrl+shift+-) on most layouts,
            // and Windows Terminal maps ctrl+v to paste — a paste needs an explicit confirmation
            // dialog, so Ctrl-V arrives late or not at all. Alt is a single modifier that no shell
            // steals, and j/k/l/h mirror the vim directions that people already know.
            KeyCode::Char('l') if alt => {
                self.split_focused(crate::bsp::Dir::Horizontal);
                return;
            }
            KeyCode::Char('j') if alt => {
                self.split_focused(crate::bsp::Dir::Vertical);
                return;
            }
            KeyCode::Char('z') if alt => {
                self.toggle_zoom();
                return;
            }
            KeyCode::Char('g') if ctrl => {
                self.set_kind(pane::Kind::Wall);
                return;
            }
            KeyCode::Char('d') if ctrl => {
                self.set_kind(pane::Kind::Detail);
                return;
            }
            KeyCode::Char('g') if alt => {
                self.set_kind(pane::Kind::Changes);
                return;
            }
            KeyCode::Char('f') if ctrl => {
                self.open_session_search();
                return;
            }
            KeyCode::Right if ctrl => {
                self.next_tab();
                return;
            }
            KeyCode::Left if ctrl => {
                self.prev_tab();
                return;
            }
            KeyCode::Up if alt => {
                self.nudge_focused(-1);
                return;
            }
            KeyCode::Down if alt => {
                self.nudge_focused(1);
                return;
            }
            _ => {}
        }

        if self.kind() == pane::Kind::Changes {
            self.handle_changes_key(key);
            return;
        }
        if matches!(self.kind(), pane::Kind::Notepad | pane::Kind::Empty) {
            return;
        }
        if self.kind_is_shell() {
            self.send_terminal_key(key);
            return;
        }
        if self.kind() == pane::Kind::System {
            if self.pane_imported(self.win.layout.focus()) {
                return;
            }
            match self.shortcuts.resolve(key, Scope::Prompt) {
                Some(binding) if binding.code == KeyCode::Enter => self.submit_prompt(),
                Some(binding) => self.prompt.edit(binding),
                None if matches!(key.code, KeyCode::Char(_)) => self.prompt.edit(key),
                None => {}
            }
            return;
        }
        if self.kind() == pane::Kind::Detail
            && (matches!(key.code, KeyCode::BackTab | KeyCode::Tab)
                && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
                || key.code == KeyCode::Char(' ') && key.modifiers.is_empty())
        {
            let pane = self.win.layout.focus();
            match key.code {
                KeyCode::Tab | KeyCode::BackTab => {
                    let backward =
                        key.code == KeyCode::BackTab || key.modifiers == KeyModifiers::SHIFT;
                    self.cycle_detail_section(pane, backward);
                }
                KeyCode::Char(' ') => self.toggle_focused_detail_section(pane),
                _ => {}
            }
            return;
        }
        let Some(key) = self.shortcuts.resolve(key, Scope::Local) else {
            return;
        };
        let pane = self.win.layout.focus();
        // Every local Session action is applied to the view of the pane receiving the key.
        // A pane that shows no Session tab has no view to act on; the arms below keep the
        // kinds that do not need one (Detail's pin and scroll, Answer's scroll).
        let view = self.session_view(pane);
        if matches!(self.kind(), pane::Kind::Wall | pane::Kind::SessionTab(_)) {
            if let Some(view) = view {
                self.note_session_input(view);
            }
        }
        if key.modifiers == KeyModifiers::SHIFT
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
        {
            if let Some(view) = view.filter(|&view| {
                self.win.views.get(view).mode.is_context()
                    && matches!(self.kind(), pane::Kind::Wall | pane::Kind::SessionTab(_))
            }) {
                self.session_input_geometry(view, pane, viewport_h);
                self.pan_horizontal(view, key.code == KeyCode::Right);
            }
            return;
        }
        match self.kind() {
            pane::Kind::Detail => {
                let imported = self
                    .detail_session(pane)
                    .and_then(|session| self.ws.get(session))
                    .is_some_and(|record| record.snapshot().is_some());
                if imported && key.code == KeyCode::Enter {
                    self.toggle_metadata(pane);
                    return;
                }
                if imported && key.code == KeyCode::Char('o') {
                    self.open_imported_file(pane);
                    return;
                }
                if key.code == KeyCode::Char('p') {
                    self.toggle_detail_pin(pane);
                    return;
                }
                if self
                    .detail_view(pane)
                    .and_then(|view| view.viewport.focused_section())
                    .is_some()
                {
                    match key.code {
                        KeyCode::Left => {
                            self.set_focused_detail_section(pane, false);
                            return;
                        }
                        KeyCode::Right => {
                            self.set_focused_detail_section(pane, true);
                            return;
                        }
                        _ => {}
                    }
                }
                if self
                    .prepare_detail(pane)
                    .viewport
                    .handle_scroll_key(key.code)
                {
                    return;
                }
            }
            pane::Kind::Answer if self.answer_viewport(pane).handle_scroll_key(key.code) => return,
            _ => {}
        }
        let viewport_h = match view {
            Some(view) => self.session_input_geometry(view, pane, viewport_h),
            None => viewport_h,
        };
        if matches!(
            key.code,
            KeyCode::Home | KeyCode::End | KeyCode::PageDown | KeyCode::PageUp
        ) {
            if let Some(view) = view {
                self.win.views.get_mut(view).reveal_mapped = false;
            }
        }

        match key.code {
            KeyCode::Enter => {
                // Show the detail of whatever is selected in *this* pane.
                if view.is_some_and(|view| self.win.views.get(view).sel.is_some()) {
                    self.set_kind(pane::Kind::Detail);
                }
            }
            KeyCode::Char(digit @ '1'..='4')
                if matches!(self.kind(), pane::Kind::Wall | pane::Kind::SessionTab(_)) =>
            {
                if let (Some(view), Some(mode)) = (view, WallMode::from_digit(digit)) {
                    self.switch_wall_mode_in(view, mode);
                }
            }
            KeyCode::Char('o') => {
                let event = if self.kind() == pane::Kind::Detail {
                    self.detail_event(pane)
                } else {
                    let selected = view.and_then(|view| self.win.views.get(view).sel);
                    selected.and_then(|i| {
                        view.and_then(|view| self.view_record(view))
                            .and_then(|record| record.events().get(i))
                    })
                };
                if let Some(ev) = event {
                    if let Some(f) = ev.file.clone() {
                        self.open_path(&f.display().to_string());
                    }
                }
            }
            KeyCode::Char('a')
                if view
                    .and_then(|view| self.view_record(view))
                    .is_some_and(|record| record.snapshot().is_none()) =>
            {
                self.animate = !self.animate;
                self.last_tick = Instant::now();
            }
            KeyCode::Char('e') => {
                self.glyphs = match self.glyphs {
                    Glyphs::Text => Glyphs::Emoji,
                    Glyphs::Emoji => Glyphs::Text,
                };
            }
            KeyCode::Char('t') => {
                if let Some(view) = view {
                    let next = self.win.views.get(view).size.next();
                    self.win.views.get_mut(view).size = next;
                }
            }
            KeyCode::Char('s') => {
                let next = match self.mode {
                    Mode::Live => Mode::Stress,
                    Mode::Stress => Mode::Live,
                };
                self.restart_session(next);
            }
            KeyCode::Char('r') => {
                let m = self.mode;
                self.restart_session(m);
            }
            KeyCode::Home => {
                if let Some(view) = view {
                    let view = self.win.views.get_mut(view);
                    view.follow = false;
                    view.scroll = 0;
                }
            }
            KeyCode::End => {
                if let Some(id) = view {
                    let max = self.win.views.get(id).max_scroll(viewport_h);
                    let view = self.win.views.get_mut(id);
                    view.follow = true;
                    view.scroll = max;
                }
            }
            KeyCode::PageDown => {
                if let Some(view) = view {
                    let view = self.win.views.get_mut(view);
                    view.follow = false;
                    view.scroll = view.scroll.saturating_add(viewport_h.into());
                    view.clamp_scroll(viewport_h);
                }
            }
            KeyCode::PageUp => {
                if let Some(view) = view {
                    let view = self.win.views.get_mut(view);
                    view.follow = false;
                    view.scroll = view.scroll.saturating_sub(viewport_h.into());
                }
            }
            KeyCode::Char('j') => {
                if let Some(view) = view {
                    self.move_sel(view, 1, viewport_h);
                }
            }
            KeyCode::Char('k') => {
                if let Some(view) = view {
                    self.move_sel(view, -1, viewport_h);
                }
            }
            KeyCode::Right => {
                if let Some(view) = view {
                    self.move_sel_linear(view, 1, viewport_h);
                }
            }
            KeyCode::Left => {
                if let Some(view) = view {
                    self.move_sel_linear(view, -1, viewport_h);
                }
            }
            _ => {
                let _ = ctrl;
            }
        }
    }
}
