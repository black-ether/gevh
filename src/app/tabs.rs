use super::*;

use super::workspace::Lifecycle;

fn tab_rank(kind: TabKind) -> u8 {
    match kind {
        TabKind::Session(_) => 0,
        TabKind::Detail => 1,
        TabKind::Answer => 2,
        TabKind::System => 3,
        TabKind::Changes => 4,
        TabKind::Notepad => 5,
        TabKind::Shell(_) => 6,
    }
}

/// Insert a newly opened tab at its canonical position in a pane strip.
///
/// Session tabs stay together (default slot 0 first, extras in order); the
/// fixed default tabs follow in Detail/Answer/System order; terminal tabs keep
/// creation order by `ShellId`. This is the order the derived strip used to
/// present, now stored explicitly.
pub(super) fn insert_tab_canonical(strip: &mut TabStrip, tab: Tab) {
    let position = match tab.kind() {
        TabKind::Session(_) if tab.session_slot() == 0 => 0,
        TabKind::Session(_) => strip
            .tabs()
            .iter()
            .rposition(|existing| matches!(existing.kind(), TabKind::Session(_)))
            .map_or(0, |index| index + 1),
        TabKind::Detail | TabKind::Answer | TabKind::System | TabKind::Changes | TabKind::Notepad => {
            let rank = tab_rank(tab.kind());
            strip
                .tabs()
                .iter()
                .position(|existing| tab_rank(existing.kind()) > rank)
                .unwrap_or(strip.len())
        }
        TabKind::Shell(shell) => {
            if let Some(index) = strip.tabs().iter().position(|existing| {
                matches!(existing.kind(), TabKind::Shell(existing_shell) if existing_shell > shell)
            }) {
                index
            } else {
                strip
                    .tabs()
                    .iter()
                    .rposition(|existing| matches!(existing.kind(), TabKind::Shell(_)))
                    .map_or(strip.len(), |index| index + 1)
            }
        }
    };
    strip.insert(position, tab);
}

impl App {
    pub(crate) fn tab_types_in(
        &self,
        pane: crate::bsp::PaneId,
    ) -> &'static [(&'static str, Option<pane::Kind>)] {
        if self.pane_imported(pane) {
            &[
                TAB_TYPES[0],
                TAB_TYPES[1],
                TAB_TYPES[4],
                TAB_TYPES[5],
                TAB_TYPES[6],
            ]
        } else {
            &TAB_TYPES
        }
    }

    #[cfg(test)]
    pub(crate) fn tab_types(&self) -> &'static [(&'static str, Option<pane::Kind>)] {
        self.tab_types_in(self.win.layout.focus())
    }

    /// The tab named by the open right-click menu: the clicked tab when
    /// available, otherwise the pane's active tab for keyboard/legacy menus.
    pub(crate) fn tab_menu_target_tab(&self) -> Option<Tab> {
        let (pane, _) = self.tab_menu?;
        let strip = self.win.tab_strip(pane)?;
        match self.tab_menu_tab {
            Some(tab) => strip.tab(tab),
            None => strip.active_tab(),
        }
    }

    /// Unified row model shared by dropdown rendering and mouse/keyboard
    /// dispatch, so labels, hit rows and submenu arrows cannot drift apart.
    pub(crate) fn tab_menu_rows(&self) -> Vec<TabMenuRow> {
        let Some((pane, _)) = self.tab_menu else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (index, (label, kind)) in self.tab_types_in(pane).iter().enumerate() {
            rows.push(TabMenuRow {
                label: format!(" {} {label}", index + 1),
                action: TabMenuAction::Type(index),
                submenu: kind.is_none(),
            });
        }
        if let Some(tab) = self.tab_menu_target_tab() {
            match tab.kind() {
                TabKind::Notepad if self.notepad_tab_title(tab.id()).is_some() => {
                    rows.push(TabMenuRow {
                        label: " r Rename note".into(),
                        action: TabMenuAction::RenameNote(tab.id()),
                        submenu: false,
                    });
                }
                TabKind::Shell(shell) if self.shell_resource_exists(shell) => {
                    rows.push(TabMenuRow {
                        label: " r Rename shell".into(),
                        action: TabMenuAction::RenameShell(shell),
                        submenu: false,
                    });
                }
                _ => {}
            }
        }
        if self.tab_menu_on_session_tab() {
            rows.push(TabMenuRow {
                label: format!(" s Sessions ({})", self.active_session_entries().len()),
                action: TabMenuAction::Sessions,
                submenu: true,
            });
            rows.push(TabMenuRow {
                label: " h Discover".into(),
                action: TabMenuAction::Discover,
                submenu: true,
            });
        }
        rows
    }

    pub(super) fn close_tab_menu(&mut self) {
        self.tab_menu = None;
        self.tab_menu_tab = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        self.note_menu = None;
    }

    pub(super) fn perform_tab_menu_action(&mut self, action: TabMenuAction) {
        match action {
            TabMenuAction::Type(index) => self.choose_tab_type(index),
            TabMenuAction::RenameNote(tab) => self.begin_note_rename(tab),
            TabMenuAction::RenameShell(shell) => self.begin_shell_rename(shell),
            TabMenuAction::Sessions => self.open_session_menu(),
            TabMenuAction::Discover => {
                self.open_discover_menu();
            }
        }
    }

    pub(super) fn choose_tab_type(&mut self, index: usize) {
        let Some((pane, _)) = self.tab_menu else {
            return;
        };
        let Some((_, kind)) = self.tab_types_in(pane).get(index).copied() else {
            return;
        };
        match kind {
            None => {
                self.session_menu = None;
                self.discover_menu = None;
                self.note_menu = None;
                self.open_shell_menu();
            }
            Some(pane::Kind::Notepad) => self.open_note_menu(),
            Some(kind) => {
                let Some(target) = self.tab_menu_target_tab() else {
                    self.close_tab_menu();
                    self.feedback = Some("Tab is no longer available".into());
                    return;
                };
                self.replace_clicked_with_kind(pane, target, kind);
            }
        }
    }

    fn replace_clicked_with_kind(
        &mut self,
        pane: crate::bsp::PaneId,
        target: Tab,
        kind: pane::Kind,
    ) {
        let same = matches!(
            (target.kind(), kind),
            (TabKind::Session(_), pane::Kind::Wall)
                | (TabKind::Detail, pane::Kind::Detail)
                | (TabKind::Answer, pane::Kind::Answer)
                | (TabKind::System, pane::Kind::System)
                | (TabKind::Changes, pane::Kind::Changes)
        );
        if same {
            self.win.layout.set_focus(pane);
            self.activate_tab(pane, target.id());
            self.close_tab_menu();
            return;
        }
        let existing = self.win.tab_strip(pane).and_then(|strip| {
            let tabs = strip.tabs();
            tabs.iter()
                .find(|tab| tab.legacy_kind() == kind)
                .or_else(|| {
                    (kind == pane::Kind::Wall)
                        .then(|| {
                            tabs.iter()
                                .find(|tab| matches!(tab.kind(), TabKind::Session(_)))
                        })
                        .flatten()
                })
                .map(|tab| tab.id())
        });
        if let Some(existing) = existing.filter(|&id| id != target.id()) {
            // Fixed tabs have one authoritative instance per pane; selecting
            // an already-open resource activates it instead of duplicating it.
            self.win.layout.set_focus(pane);
            self.activate_tab(pane, existing);
            self.close_tab_menu();
            return;
        }
        if let Err(error) =
            self.begin_tab_replacement(pane, target, ReplacementDestination::Kind(kind))
        {
            self.report_tab_replacement_error(error);
        }
    }

    /// Start a tab replacement, first asking for confirmation when removing
    /// the final visible placement of a running terminal would detach or
    /// terminate it. Returns `Ok(None)` when the confirmation is pending.
    pub(super) fn begin_tab_replacement(
        &mut self,
        pane: crate::bsp::PaneId,
        target: Tab,
        destination: ReplacementDestination,
    ) -> Result<Option<TabId>, String> {
        let Some(current) = self
            .win
            .tab_strip(pane)
            .and_then(|strip| strip.tab(target.id()))
        else {
            return Err("Tab is no longer available".into());
        };
        if current.kind() != target.kind() {
            return Err("Tab is no longer available".into());
        }
        // Selecting the same terminal activates it; it is not a replacement.
        if let (TabKind::Shell(shell), ReplacementDestination::Shell { path, options }) =
            (current.kind(), &destination)
        {
            if self.terminal_shell(shell).as_deref() == Some(path.as_path())
                && self.terminal_options(shell) == *options
            {
                self.win.layout.set_focus(pane);
                self.activate_tab(pane, current.id());
                self.close_tab_menu();
                return Ok(Some(current.id()));
            }
        }
        // An already-open note reuses its authoritative tab; no replacement
        // occurs, so no terminal confirmation is needed.
        if let ReplacementDestination::SavedNote(id) = &destination {
            if let Some((owner, tab)) = self.open_note_tab(id) {
                self.win.layout.set_focus(owner);
                self.activate_tab(owner, tab);
                self.close_tab_menu();
                return Ok(Some(tab));
            }
        }
        if self.replacement_needs_terminal_confirmation(current) {
            let TabKind::Shell(shell) = current.kind() else {
                unreachable!("confirmation only applies to terminal tabs");
            };
            self.close_tab_menu();
            self.pending_terminal_replace = Some(PendingTerminalReplace {
                pane,
                tab: current.id(),
                shell,
                destination,
                focus: TerminalReplaceChoice::Cancel,
            });
            return Ok(None);
        }
        self.apply_tab_replacement(pane, current.id(), current.kind(), destination, false)
    }

    /// Whether replacing `target` would remove the final visible placement of a
    /// terminal process that is still running.
    fn replacement_needs_terminal_confirmation(&mut self, target: Tab) -> bool {
        let TabKind::Shell(shell) = target.kind() else {
            return false;
        };
        if !self
            .ws
            .shells
            .get_mut(&shell)
            .is_some_and(|tab| !tab.exited())
        {
            return false;
        }
        let placements = self
            .win
            .tabs
            .values()
            .flat_map(|strip| strip.tabs().iter())
            .filter(|tab| tab.kind() == TabKind::Shell(shell))
            .count();
        placements == 1
    }

    pub(super) fn respond_terminal_replace(&mut self, choice: TerminalReplaceChoice) {
        let Some(pending) = self.pending_terminal_replace.take() else {
            return;
        };
        if choice == TerminalReplaceChoice::Cancel {
            return;
        }
        let terminate = choice == TerminalReplaceChoice::Terminate;
        if let Err(error) = self.apply_tab_replacement(
            pending.pane,
            pending.tab,
            TabKind::Shell(pending.shell),
            pending.destination,
            terminate,
        ) {
            if self.feedback.is_none() {
                self.feedback = Some(format!("Cannot replace tab · {error}"));
            }
        }
    }

    pub(crate) fn handle_terminal_replace_key(&mut self, key: KeyEvent) -> bool {
        let Some(pending) = self.pending_terminal_replace.as_ref() else {
            return false;
        };
        match (key.code, key.modifiers) {
            (KeyCode::Esc, KeyModifiers::NONE) => {
                self.pending_terminal_replace = None;
            }
            (KeyCode::Enter, KeyModifiers::NONE) => {
                let focus = pending.focus;
                self.respond_terminal_replace(focus);
            }
            (KeyCode::Left | KeyCode::BackTab, _) => {
                if let Some(pending) = self.pending_terminal_replace.as_mut() {
                    pending.focus = pending.focus.previous();
                }
            }
            (KeyCode::Right | KeyCode::Tab, _) => {
                if let Some(pending) = self.pending_terminal_replace.as_mut() {
                    pending.focus = pending.focus.next();
                }
            }
            _ => {}
        }
        true
    }

    pub(crate) fn handle_terminal_replace_mouse(&mut self, m: MouseEvent) -> bool {
        if self.pending_terminal_replace.is_none() {
            return false;
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let point = (m.column, m.row).into();
            if let Some(&(choice, _)) = self
                .hits
                .terminal_replace_buttons
                .iter()
                .find(|(_, rect)| rect.contains(point))
            {
                self.respond_terminal_replace(choice);
            }
        }
        true
    }

    pub(crate) fn report_tab_replacement_error(&mut self, error: String) {
        if self.feedback.is_none() {
            self.feedback = Some(format!("Cannot replace tab · {error}"));
        }
        self.close_tab_menu();
    }

    fn validate_replacement_destination(
        &self,
        pane: crate::bsp::PaneId,
        target: Tab,
        destination: &ReplacementDestination,
    ) -> Result<(), String> {
        match destination {
            ReplacementDestination::Kind(kind) => {
                if !matches!(
                    kind,
                    pane::Kind::Wall
                        | pane::Kind::Detail
                        | pane::Kind::Answer
                        | pane::Kind::System
                        | pane::Kind::Changes
                ) || !self.supports_tab_in(pane, *kind)
                {
                    return Err("Replacement destination is no longer available".into());
                }
                let existing = self.win.tab_strip(pane).and_then(|strip| {
                    let tabs = strip.tabs();
                    tabs.iter()
                        .find(|tab| tab.id() != target.id() && tab.legacy_kind() == *kind)
                        .or_else(|| {
                            (*kind == pane::Kind::Wall)
                                .then(|| {
                                    tabs.iter().find(|tab| {
                                        tab.id() != target.id()
                                            && matches!(tab.kind(), TabKind::Session(_))
                                    })
                                })
                                .flatten()
                        })
                        .map(|tab| tab.id())
                });
                if existing.is_some() {
                    return Err("Replacement destination is already open".into());
                }
            }
            ReplacementDestination::Shell { .. } | ReplacementDestination::NewNote => {}
            ReplacementDestination::SavedNote(id) => {
                if self.saved_notes().iter().all(|note| &note.id != id) {
                    return Err("Replacement note is no longer available".into());
                }
            }
        }
        Ok(())
    }

    fn apply_tab_replacement(
        &mut self,
        pane: crate::bsp::PaneId,
        target_id: TabId,
        expected_kind: TabKind,
        destination: ReplacementDestination,
        terminate_original: bool,
    ) -> Result<Option<TabId>, String> {
        self.apply_tab_replacement_with(
            pane,
            target_id,
            expected_kind,
            destination,
            terminate_original,
            &NoteDiscardSet::new(),
        )
    }

    pub(super) fn apply_tab_replacement_with(
        &mut self,
        pane: crate::bsp::PaneId,
        target_id: TabId,
        expected_kind: TabKind,
        destination: ReplacementDestination,
        terminate_original: bool,
        discarded: &NoteDiscardSet,
    ) -> Result<Option<TabId>, String> {
        if !self.win.layout.contains(pane) {
            return Err("Pane is no longer available".into());
        }
        let Some(target) = self
            .win
            .tab_strip(pane)
            .and_then(|strip| strip.tab(target_id))
        else {
            return Err("Tab is no longer available".into());
        };
        if target.kind() != expected_kind {
            return Err("Tab changed before replacement".into());
        }
        if let TabKind::Shell(shell) = expected_kind {
            if !self.shell_resource_exists(shell) {
                return Err("Terminal is no longer available".into());
            }
        }
        self.validate_replacement_destination(pane, target, &destination)?;
        let index = self
            .win
            .tab_strip(pane)
            .and_then(|strip| strip.position(target.id()))
            .ok_or_else(|| "Tab is no longer available".to_owned())?;
        if target.kind() == TabKind::Notepad && self.notepad_tab_dirty(target.id()) {
            match self.flush_note_tab_checked_exempt(target.id(), discarded) {
                Ok(_) => {}
                Err(NoteSaveError::Conflict { kind, disk, .. }) => {
                    self.close_tab_menu();
                    self.open_note_conflict(
                        target.id(),
                        kind,
                        disk,
                        Some(NoteConflictContinuation::new(
                            NoteConflictAction::ReplaceTab {
                                pane,
                                target: target.id(),
                                destination,
                                terminate_original,
                            },
                            discarded,
                        )),
                    );
                    return Ok(None);
                }
                Err(error) => return Err(error.message().to_owned()),
            }
        }
        match destination {
            ReplacementDestination::Kind(kind) => {
                let new_tab = match kind {
                    pane::Kind::Wall => {
                        let session = self.inspection_session_in(pane);
                        let view = self.allocate_session_view(session);
                        let id = self.win.allocate_tab_id();
                        Tab::session(id, view, 0)
                    }
                    pane::Kind::Detail => {
                        let id = self.win.allocate_tab_id();
                        Tab::new(id, TabKind::Detail)
                    }
                    pane::Kind::Answer => {
                        let id = self.win.allocate_tab_id();
                        Tab::new(id, TabKind::Answer)
                    }
                    pane::Kind::System => {
                        let id = self.win.allocate_tab_id();
                        Tab::new(id, TabKind::System)
                    }
                    pane::Kind::Changes => {
                        let id = self.win.allocate_tab_id();
                        Tab::new(id, TabKind::Changes)
                    }
                    _ => return Err("Replacement destination is no longer available".into()),
                };
                self.win.layout.set_focus(pane);
                self.commit_tab_replacement(pane, target, index, new_tab, terminate_original)
                    .map(Some)
                    .ok_or_else(|| "the tab could not be replaced".into())
            }
            ReplacementDestination::Shell { path, options } => {
                let tab = self
                    .spawn_shell_with_options(&path, &options)
                    .map_err(|error| error.to_string())?;
                let shell_id = self.allocate_shell(tab);
                let tab_id = self.win.allocate_tab_id();
                let new_tab = Tab::new(tab_id, TabKind::Shell(shell_id));
                self.win.layout.set_focus(pane);
                if let Some(inserted) =
                    self.commit_tab_replacement(pane, target, index, new_tab, terminate_original)
                {
                    Ok(Some(inserted))
                } else {
                    self.ws.remove_terminal(shell_id);
                    Err("the tab could not be replaced".into())
                }
            }
            ReplacementDestination::NewNote => {
                let tab_id = self.win.allocate_tab_id();
                let tab = Tab::new(tab_id, TabKind::Notepad);
                self.win.layout.set_focus(pane);
                let Some(inserted) =
                    self.commit_tab_replacement(pane, target, index, tab, terminate_original)
                else {
                    return Err("the tab could not be replaced".into());
                };
                self.win.notepads.insert(
                    inserted,
                    NotepadDoc::new_persistent(NoteId::generate(), "Notepad".to_owned()),
                );
                self.win.empty_notepads.remove(&pane);
                Ok(Some(inserted))
            }
            ReplacementDestination::SavedNote(id) => {
                let loaded = super::notes::load_note(self.notes_directory.as_deref(), &id);
                let title = loaded.title.clone().unwrap_or_else(|| "Notepad".to_owned());
                let mut doc = NotepadDoc::from_loaded(id, title.clone(), loaded);
                let load_feedback = doc.availability_feedback(&title);
                doc.clamp_cursor();
                let tab_id = self.win.allocate_tab_id();
                let tab = Tab::new(tab_id, TabKind::Notepad);
                self.win.layout.set_focus(pane);
                let Some(inserted) =
                    self.commit_tab_replacement(pane, target, index, tab, terminate_original)
                else {
                    return Err("the tab could not be replaced".into());
                };
                self.win.notepads.insert(inserted, doc);
                self.win.empty_notepads.remove(&pane);
                if let Some(message) = load_feedback {
                    self.feedback = Some(message);
                }
                Ok(Some(inserted))
            }
        }
    }

    /// Replace one tab in place with a fresh identity, preserving its pane,
    /// position and surrounding tab order. A confirmed Terminate action passes
    /// `terminate_original` so the existing shutdown path removes every old
    /// placement; otherwise a running final placement stays detached while an
    /// exited or unavailable final placement releases its resource, and any
    /// remaining placement keeps the resource alive. Note content was flushed
    /// before replacement; Session cleanup follows the close rules while
    /// retaining the workspace record.
    pub(super) fn commit_tab_replacement(
        &mut self,
        pane: crate::bsp::PaneId,
        target: Tab,
        index: usize,
        new_tab: Tab,
        terminate_original: bool,
    ) -> Option<TabId> {
        let old_kind = target.kind();
        let closing_session = match old_kind {
            TabKind::Session(view) => self.win.views.get(view).session,
            _ => None,
        };
        self.remove_tab(pane, target.id())?;
        self.clear_tab_dependent_state(pane, old_kind);
        if let TabKind::Shell(shell) = old_kind {
            if terminate_original {
                // Reuse the existing shutdown path, which also clears any
                // remaining placement and dependent state for this shell.
                self.terminate_terminal(shell);
            } else if !self.shell_placed(shell) {
                let running = self
                    .ws
                    .shells
                    .get_mut(&shell)
                    .is_some_and(|tab| !tab.exited());
                if !running {
                    // A final exited, unavailable or never-started placement
                    // releases its resource instead of becoming detached.
                    self.terminate_terminal(shell);
                }
            }
        }
        let new_id = new_tab.id();
        let strip = self.win.tab_strip_mut(pane)?;
        if !strip.insert(index, new_tab) {
            return None;
        }
        strip.activate(new_id);
        if let Some(session) = closing_session {
            self.purge_session_dependents_if_unused(session);
        }
        self.close_tab_menu();
        self.sync_session_views();
        self.hits = HitRects::default();
        Some(new_id)
    }

    pub(super) fn next_tab(&mut self) {
        self.cycle_tab(false);
    }

    pub(super) fn prev_tab(&mut self) {
        self.cycle_tab(true);
    }

    fn cycle_tab(&mut self, reverse: bool) {
        let pane = self.win.layout.focus();
        let Some(strip) = self.win.tab_strip(pane) else {
            return;
        };
        let ids: Vec<TabId> = strip
            .tabs()
            .iter()
            .filter(|tab| self.supports_tab_in(pane, tab.legacy_kind()))
            .map(|tab| tab.id())
            .collect();
        if ids.is_empty() {
            return;
        }
        let current = strip
            .active_tab()
            .and_then(|active| ids.iter().position(|&id| id == active.id()))
            .unwrap_or(0);
        let offset = if reverse { ids.len() - 1 } else { 1 };
        self.activate_tab(pane, ids[(current + offset) % ids.len()]);
    }

    /// The displayed tabs of a pane, in strip order, in the compatibility
    /// vocabulary. Tabs unavailable for the current session are filtered out.
    pub(super) fn open_tabs(
        &self,
        id: crate::bsp::PaneId,
    ) -> impl Iterator<Item = pane::Kind> + '_ {
        self.win
            .tab_strip(id)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter_map(move |tab| {
                let kind = tab.legacy_kind();
                self.supports_tab_in(id, kind).then_some(kind)
            })
    }

    pub fn can_close_focused_tab(&self) -> bool {
        self.effective_tab(self.win.layout.focus()).is_some()
    }

    pub(crate) fn supports_tab_in(&self, pane: crate::bsp::PaneId, kind: pane::Kind) -> bool {
        match kind {
            pane::Kind::System => !self.pane_imported(pane),
            pane::Kind::Answer => {
                !self.pane_imported(pane) || self.recorded_answer_view(pane).is_some()
            }
            _ => true,
        }
    }

    #[cfg(test)]
    pub(crate) fn tab_id_for_kind(
        &self,
        pane: crate::bsp::PaneId,
        kind: pane::Kind,
    ) -> Option<TabId> {
        self.win
            .tab_strip(pane)?
            .tabs()
            .iter()
            .find(|tab| tab.legacy_kind() == kind)
            .map(|tab| tab.id())
    }

    /// Whether the strip holds a tab matching a compatibility kind.
    pub fn tab_is_open(&self, id: crate::bsp::PaneId, kind: pane::Kind) -> bool {
        let Some(strip) = self.win.tab_strip(id) else {
            return false;
        };
        if let pane::Kind::Shell(shell) = kind {
            return strip
                .tabs()
                .iter()
                .any(|tab| tab.kind() == TabKind::Shell(shell));
        }
        if !self.supports_tab_in(id, kind) {
            return false;
        }
        if strip.tabs().iter().any(|tab| tab.legacy_kind() == kind) {
            return true;
        }
        // An imported pane whose configured tab is unsupported displays its
        // Detail fallback even when that fallback was the closed default.
        !self.supports_tab_in(id, self.active_pane_kind(id)) && self.kind_in(id) == kind
    }

    /// The focused pane's displayed kind, defaulting to Detail for a pane with
    /// no strip yet.
    pub fn kind(&self) -> pane::Kind {
        self.kind_in(self.win.layout.focus())
    }

    /// The configured (active strip) kind in the compatibility vocabulary.
    pub(crate) fn active_pane_kind(&self, id: crate::bsp::PaneId) -> pane::Kind {
        match self.win.tab_strip(id) {
            Some(strip) => strip
                .active_tab()
                .map_or(pane::Kind::Empty, Tab::legacy_kind),
            None => pane::Kind::Detail,
        }
    }

    pub fn extra_session_tabs(&self, id: crate::bsp::PaneId) -> Vec<usize> {
        self.win
            .tab_strip(id)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter_map(|tab| match tab.kind() {
                TabKind::Session(_) if tab.session_slot() > 0 => Some(tab.session_slot()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn ensure_layout_strips(&mut self) {
        let panes: Vec<crate::bsp::PaneId> = self
            .win
            .layout
            .panes(ratatui::layout::Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        for pane in panes {
            if !self.win.tabs.contains_key(&pane) {
                self.add_default_strip(pane);
            }
        }
    }

    pub(super) fn ensure_strip(&mut self, pane: crate::bsp::PaneId) {
        if !self.win.tabs.contains_key(&pane) {
            self.add_default_strip(pane);
        }
    }

    /// Build the legacy default strip for a pane that did not get one
    /// explicitly: primary Session tab, Detail, Answer, System, plus explicit
    /// tabs for explicitly shared shells, with Detail active.
    pub(super) fn add_default_strip(&mut self, pane: crate::bsp::PaneId) -> TabId {
        let session = self.inspection_session_in(pane);
        let view = self.allocate_session_view_with(session, true);
        let mut strip = TabStrip::new();
        let session_id = self.win.allocate_tab_id();
        strip.push(Tab::session(session_id, view, 0));
        let detail_id = self.win.allocate_tab_id();
        strip.push(Tab::new(detail_id, TabKind::Detail));
        let answer_id = self.win.allocate_tab_id();
        strip.push(Tab::new(answer_id, TabKind::Answer));
        let system_id = self.win.allocate_tab_id();
        strip.push(Tab::new(system_id, TabKind::System));
        let changes_id = self.win.allocate_tab_id();
        strip.push(Tab::new(changes_id, TabKind::Changes));
        strip.activate(detail_id);
        let shared: Vec<ShellId> = self.ws.shared_shells().collect();
        for shell in shared {
            let id = self.win.allocate_tab_id();
            insert_tab_canonical(&mut strip, Tab::new(id, TabKind::Shell(shell)));
        }
        self.win.tabs.insert(pane, strip);
        session_id
    }

    /// The initial pane shows the Session tab, as the old configured Wall did.
    pub(super) fn install_initial_strip(&mut self) {
        let pane = self.win.layout.focus();
        let session_tab = self.add_default_strip(pane);
        if let Some(strip) = self.win.tab_strip_mut(pane) {
            strip.activate(session_tab);
        }
    }

    /// Allocate a SessionView bound to `session` and seed it from the current
    /// projection when the session already has an installed snapshot.
    pub(super) fn allocate_session_view(&mut self, session: SessionId) -> SessionViewId {
        self.allocate_session_view_with(session, false)
    }

    /// Allocate a Session view with explicit automatic/manual provenance.
    pub(super) fn allocate_session_view_with(
        &mut self,
        session: SessionId,
        automatic: bool,
    ) -> SessionViewId {
        let id = self.win.views.allocate(session);
        self.win.views.get_mut(id).automatic = automatic;
        if let Some(record) = self.ws.get(session) {
            if record.snapshot().is_some() {
                let slots = record.projection().wall_ids.len();
                let view = self.win.views.get_mut(id);
                view.slots = slots;
                view.sel = (slots > 0).then_some(0);
                // Recordings stay parked at the top until the user follows them.
                view.follow = false;
            }
        }
        id
    }

    /// The tab currently displayed by a pane. When the configured active tab
    /// is an unsupported Answer/System tab in an import, the Detail fallback
    /// is the displayed tab; it mirrors `kind_in`.
    fn effective_tab(&self, pane: crate::bsp::PaneId) -> Option<Tab> {
        let strip = self.win.tab_strip(pane)?;
        let active = strip.active_tab()?;
        if self.supports_tab_in(pane, active.legacy_kind()) {
            return Some(active);
        }
        if let Some(detail) = strip
            .tabs()
            .iter()
            .find(|tab| tab.kind() == TabKind::Detail)
        {
            return Some(*detail);
        }
        if let Some(wall) = strip
            .tabs()
            .iter()
            .find(|tab| matches!(tab.kind(), TabKind::Session(_)) && tab.session_slot() == 0)
        {
            return Some(*wall);
        }
        strip
            .tabs()
            .iter()
            .find(|tab| self.supports_tab_in(pane, tab.legacy_kind()))
            .copied()
            .or(Some(active))
    }

    pub(crate) fn effective_tab_id(&self, pane: crate::bsp::PaneId) -> Option<TabId> {
        self.effective_tab(pane).map(Tab::id)
    }

    /// The displayed kind of a pane, falling back from an unsupported active
    /// tab to Detail (or Wall when Detail is not in the strip). An empty strip
    /// is an explicit empty pane rather than a stale Detail fallback.
    pub fn kind_in(&self, id: crate::bsp::PaneId) -> pane::Kind {
        let active = self.active_pane_kind(id);
        if matches!(active, pane::Kind::Empty) || self.supports_tab_in(id, active) {
            active
        } else if self
            .win
            .tab_strip(id)
            .is_some_and(|strip| strip.tabs().iter().any(|tab| tab.kind() == TabKind::Detail))
        {
            pane::Kind::Detail
        } else {
            pane::Kind::Wall
        }
    }

    /// Give a newly registered session one Session tab unless an open Session
    /// view already represents it. Called once from successful registration,
    /// never from rendering, polling or duplicate registration. Appends the
    /// tab without changing focus or any existing active tab.
    pub(super) fn ensure_session_tab_for(&mut self, session: SessionId) {
        if self.ws.get(session).is_none() || self.session_has_open_view(session) {
            return;
        }
        let pane = self.automatic_tab_pane();
        let slot = self.win.tab_strip(pane).map_or(0, |strip| {
            let slots: Vec<usize> = strip
                .tabs()
                .iter()
                .filter_map(|tab| match tab.kind() {
                    TabKind::Session(_) => Some(tab.session_slot()),
                    _ => None,
                })
                .collect();
            if slots.is_empty() {
                0
            } else {
                slots.iter().max().copied().unwrap_or(0) + 1
            }
        });
        let view = self.allocate_session_view_with(session, true);
        let tab_id = self.win.allocate_tab_id();
        let tab = Tab::session(tab_id, view, slot);
        let strip = self.win.tabs.entry(pane).or_default();
        insert_tab_canonical(strip, tab);
        self.win.empty_notepads.remove(&pane);
    }

    /// Remove automatic Session tabs whose session reached a terminal
    /// lifecycle state; manual views and retained records stay. Active tabs
    /// switch through the existing tab fallback and focus never moves.
    /// Returns whether any tab was removed.
    pub(super) fn prune_terminal_automatic_tabs(&mut self) -> bool {
        let mut removed = false;
        let mut blocked: Vec<TabId> = Vec::new();
        loop {
            let target = self.win.tabs.iter().find_map(|(&pane, strip)| {
                strip.tabs().iter().find_map(|tab| {
                    if blocked.contains(&tab.id()) {
                        return None;
                    }
                    let TabKind::Session(view) = tab.kind() else {
                        return None;
                    };
                    self.automatic_terminal_view(view)
                        .then_some((pane, tab.id()))
                })
            });
            let Some((pane, tab_id)) = target else {
                break;
            };
            if self.remove_automatic_session_tab(pane, tab_id) {
                removed = true;
            } else {
                blocked.push(tab_id);
            }
        }
        if removed {
            self.sync_session_views();
            self.hits = HitRects::default();
        }
        removed
    }

    fn automatic_terminal_view(&self, view: SessionViewId) -> bool {
        if !self.win.views.contains(view) || !self.win.views.get(view).automatic {
            return false;
        }
        let session = self.win.views.get(view).session;
        let session = match session {
            Some(session) => session,
            None => return false,
        };
        self.ws
            .get(session)
            .and_then(SessionRecord::live)
            .is_some_and(|live| matches!(live.state, Lifecycle::Ended | Lifecycle::Disconnected))
    }

    fn remove_automatic_session_tab(&mut self, pane: crate::bsp::PaneId, tab_id: TabId) -> bool {
        let Some(tab) = self.win.tab_strip(pane).and_then(|strip| strip.tab(tab_id)) else {
            return false;
        };
        let TabKind::Session(_) = tab.kind() else {
            return false;
        };
        let active = self
            .win
            .tab_strip(pane)
            .and_then(TabStrip::active_tab)
            .is_some_and(|active| active.id() == tab_id);
        if active {
            let kind = tab.legacy_kind();
            let fallback = self.open_tabs(pane).find(|&candidate| candidate != kind);
            if let Some(fallback) = fallback {
                self.set_kind_in(pane, fallback);
            } else {
                // No fallback tab exists: close the tab and leave an explicit
                // empty pane, retaining the completed session record.
                return self.remove_tab(pane, tab_id).is_some();
            }
        }
        self.remove_tab(pane, tab_id).is_some()
    }

    /// Whether any open strip holds a Session tab whose view is bound to
    /// `session`.
    fn session_has_open_view(&self, session: SessionId) -> bool {
        self.win
            .tabs
            .values()
            .flat_map(|strip| strip.tabs().iter())
            .any(|tab| match tab.kind() {
                TabKind::Session(view) => {
                    self.win.views.contains(view)
                        && self.win.views.get(view).session == Some(session)
                }
                _ => false,
            })
    }

    /// Purge dependent Detail/Answer/search state once no open Session view
    /// represents `session`; the workspace record itself is always retained.
    pub(super) fn purge_session_dependents_if_unused(&mut self, session: SessionId) {
        if !self.session_has_open_view(session) {
            self.purge_session_dependents(session);
        }
    }

    fn pane_has_session_tab(&self, pane: crate::bsp::PaneId) -> bool {
        self.win.tab_strip(pane).is_some_and(|strip| {
            strip
                .tabs()
                .iter()
                .any(|tab| matches!(tab.kind(), TabKind::Session(_)))
        })
    }

    /// Pane that receives an automatic Session tab: the focused Session pane,
    /// then the last-interacted Session pane while its view is valid, then any
    /// existing Session-containing pane in layout order, else the focused pane.
    fn automatic_tab_pane(&self) -> crate::bsp::PaneId {
        let focus = self.win.layout.focus();
        if self.pane_has_session_tab(focus) {
            return focus;
        }
        if let Some(view) = self
            .win
            .session_focus
            .filter(|view| self.win.views.contains(*view))
        {
            if let Some(pane) = self.win.tabs.iter().find_map(|(&pane, strip)| {
                (self.win.layout.contains(pane)
                    && strip
                        .tabs()
                        .iter()
                        .any(|tab| tab.kind() == TabKind::Session(view)))
                .then_some(pane)
            }) {
                return pane;
            }
        }
        self.win
            .layout
            .panes(Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .find(|&pane| self.pane_has_session_tab(pane))
            .unwrap_or(focus)
    }

    pub(super) fn add_session_tab(&mut self, id: crate::bsp::PaneId) {
        self.ensure_strip(id);
        let next = self.extra_session_tabs(id).into_iter().max().unwrap_or(0) + 1;
        let session = self.inspection_session_in(id);
        let view = self.allocate_session_view(session);
        let tab_id = self.win.allocate_tab_id();
        let tab = Tab::session(tab_id, view, next);
        if let Some(strip) = self.win.tab_strip_mut(id) {
            insert_tab_canonical(strip, tab);
        }
        self.win.layout.set_focus(id);
        self.activate_tab(id, tab_id);
        self.win.empty_notepads.remove(&id);
    }

    /// Reopen every default tab of a pane that is not currently in its strip.
    fn reopen_default_tabs(&mut self, id: crate::bsp::PaneId) {
        self.ensure_strip(id);
        for kind in [
            pane::Kind::Wall,
            pane::Kind::Detail,
            pane::Kind::Answer,
            pane::Kind::System,
            pane::Kind::Changes,
        ] {
            if !self.tab_is_open(id, kind) {
                let _ = self.open_tab_for_kind(id, kind);
            }
        }
        self.sync_session_views();
    }

    fn open_tab_for_kind(&mut self, pane: crate::bsp::PaneId, kind: pane::Kind) -> Option<TabId> {
        let (tab, id) = match kind {
            pane::Kind::Wall => {
                let session = self.inspection_session_in(pane);
                let view = self.allocate_session_view(session);
                let id = self.win.allocate_tab_id();
                (Tab::session(id, view, 0), id)
            }
            pane::Kind::SessionTab(slot) if slot > 0 => {
                let session = self.inspection_session_in(pane);
                let view = self.allocate_session_view(session);
                let id = self.win.allocate_tab_id();
                (Tab::session(id, view, slot), id)
            }
            pane::Kind::Detail => {
                let id = self.win.allocate_tab_id();
                (Tab::new(id, TabKind::Detail), id)
            }
            pane::Kind::Answer => {
                let id = self.win.allocate_tab_id();
                (Tab::new(id, TabKind::Answer), id)
            }
            pane::Kind::System => {
                let id = self.win.allocate_tab_id();
                (Tab::new(id, TabKind::System), id)
            }
            pane::Kind::Changes => {
                let id = self.win.allocate_tab_id();
                (Tab::new(id, TabKind::Changes), id)
            }
            // Private (and detached) terminals are only placed by their own
            // creation or the explicit recovery attach path; the test-only
            // shared attachment may add a tab in another pane.
            pane::Kind::Shell(shell)
                if self.ws.is_shared(shell) && self.ws.shells.contains_key(&shell) =>
            {
                let id = self.win.allocate_tab_id();
                (Tab::new(id, TabKind::Shell(shell)), id)
            }
            _ => return None,
        };
        let strip = self.win.tab_strip_mut(pane)?;
        let inserted = if strip.tabs().iter().any(|tab| tab.id() == id) {
            false
        } else {
            let already = strip.tabs().iter().any(|tab| tab.legacy_kind() == kind);
            if already {
                false
            } else {
                insert_tab_canonical(strip, tab);
                true
            }
        };
        if inserted {
            Some(id)
        } else {
            // The identity was allocated but not placed; keep it reserved and
            // return the existing tab for this kind instead.
            strip
                .tabs()
                .iter()
                .find(|tab| tab.legacy_kind() == kind)
                .map(|tab| tab.id())
        }
    }

    /// Activate one tab by its stable identity. A stale identity does nothing.
    pub(super) fn activate_tab(&mut self, pane: crate::bsp::PaneId, tab: TabId) -> bool {
        let Some(entry) = self.win.tab_strip(pane).and_then(|strip| strip.tab(tab)) else {
            return false;
        };
        let kind = entry.legacy_kind();
        if !self.supports_tab_in(pane, kind) {
            return false;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| selection.area.pane == pane && selection.area.kind != kind)
            || self.terminal_selection.as_ref().is_some_and(|selection| {
                selection.pane == pane && kind != pane::Kind::Shell(selection.shell)
            })
        {
            self.clear_text_selection();
        }
        if self
            .shell_scroll_drag
            .is_some_and(|(owner, shell, _)| owner == pane && kind != pane::Kind::Shell(shell))
        {
            self.shell_scroll_drag = None;
        }
        if self
            .child_drag
            .is_some_and(|(owner, shell, _)| owner == pane && kind != pane::Kind::Shell(shell))
        {
            self.child_drag = None;
        }
        if let Some(strip) = self.win.tab_strip_mut(pane) {
            strip.activate(tab);
        }
        if kind != pane::Kind::Detail
            && self
                .detail_scroll_drag
                .is_some_and(|(owner, _)| owner == pane)
        {
            self.detail_scroll_drag = None;
        }
        true
    }

    pub fn set_kind_in(&mut self, id: crate::bsp::PaneId, kind: pane::Kind) {
        self.ensure_strip(id);
        if !self.supports_tab_in(id, kind) {
            return;
        }
        if matches!(kind, pane::Kind::Notepad) {
            self.add_notepad_tab(id);
            return;
        }
        let existing = self
            .win
            .tab_strip(id)
            .and_then(|strip| strip.tabs().iter().find(|tab| tab.legacy_kind() == kind))
            .map(|tab| tab.id());
        let tab = existing.or_else(|| self.open_tab_for_kind(id, kind));
        if let Some(tab) = tab {
            self.activate_tab(id, tab);
        }
    }

    /// Sets the kind of the focused pane.
    pub fn set_kind(&mut self, kind: pane::Kind) {
        let id = self.win.layout.focus();
        self.set_kind_in(id, kind);
    }

    pub fn kind_is_shell(&self) -> bool {
        matches!(self.kind(), pane::Kind::Shell(_))
    }

    /// Remove one tab from its strip and drop everything that lived with it.
    pub(super) fn remove_tab(&mut self, pane: crate::bsp::PaneId, tab: TabId) -> Option<Tab> {
        let removed = self.win.tab_strip_mut(pane)?.remove(tab)?;
        if let TabKind::Session(view) = removed.kind() {
            self.win.views.remove(view);
            if self.win.session_focus == Some(view) {
                self.win.session_focus = None;
            }
        }
        self.win.details.remove(&removed.id());
        self.win.answers.remove(&removed.id());
        self.win.notepads.remove(&removed.id());
        if self
            .win
            .tab_strip(pane)
            .is_some_and(|strip| strip.tabs().is_empty())
        {
            self.win.empty_notepads.remove(&pane);
        }
        self.reconcile_loading_consumers();
        Some(removed)
    }

    /// Drop Detail/Answer state for a tab removed by a bulk strip operation.
    pub(super) fn forget_tab_state(&mut self, tab: Tab) {
        if let TabKind::Session(view) = tab.kind() {
            self.win.views.remove(view);
            if self.win.session_focus == Some(view) {
                self.win.session_focus = None;
            }
        }
        self.win.details.remove(&tab.id());
        self.win.answers.remove(&tab.id());
        self.win.notepads.remove(&tab.id());
    }

    pub(super) fn close_focused_tab(&mut self) {
        let pane = self.win.layout.focus();
        let Some(active) = self.effective_tab(pane) else {
            return;
        };
        self.close_tab_requested(pane, active.id());
    }

    pub(crate) fn close_tab_requested(&mut self, pane: crate::bsp::PaneId, tab: TabId) {
        self.close_tab_requested_with(pane, tab, &NoteDiscardSet::new());
    }

    pub(crate) fn close_tab_requested_with(
        &mut self,
        pane: crate::bsp::PaneId,
        tab: TabId,
        discarded: &NoteDiscardSet,
    ) {
        let Some(active) = self.win.tab_strip(pane).and_then(|strip| strip.tab(tab)) else {
            return;
        };
        if active.kind() == TabKind::Notepad && self.notepad_tab_dirty(tab) {
            match self.flush_note_tab_checked_exempt(tab, discarded) {
                Ok(_) => {}
                Err(NoteSaveError::Conflict { kind, disk, .. }) => {
                    self.pending_discard = Some(PendingDiscard::CloseTab { pane, tab });
                    self.open_note_conflict(
                        tab,
                        kind,
                        disk,
                        Some(NoteConflictContinuation::new(
                            NoteConflictAction::CloseTab { pane, tab },
                            discarded,
                        )),
                    );
                    return;
                }
                Err(_) => {
                    self.pending_discard = Some(PendingDiscard::CloseTab { pane, tab });
                    return;
                }
            }
        }
        self.close_tab_confirmed(pane, active);
    }

    /// Close one tab after any unsaved-content confirmation has been resolved.
    pub(crate) fn close_tab_confirmed(&mut self, pane: crate::bsp::PaneId, active: Tab) {
        let active_kind = active.legacy_kind();
        let closing_session = match active.kind() {
            TabKind::Session(view) => self.win.views.get(view).session,
            _ => None,
        };
        let fallback = self
            .win
            .tab_strip(pane)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter(|tab| tab.id() != active.id() && self.supports_tab_in(pane, tab.legacy_kind()))
            .find(|tab| tab.legacy_kind() != active_kind)
            .copied()
            .or_else(|| {
                self.win
                    .tab_strip(pane)
                    .into_iter()
                    .flat_map(|strip| strip.tabs().iter())
                    .filter(|tab| {
                        tab.id() != active.id() && self.supports_tab_in(pane, tab.legacy_kind())
                    })
                    .find(|tab| tab.legacy_kind() == active_kind)
                    .copied()
            })
            .map(Tab::id);
        if let Some(fallback) = fallback {
            self.activate_tab(pane, fallback);
        }
        let Some(removed) = self.remove_tab(pane, active.id()) else {
            return;
        };
        self.clear_tab_dependent_state(pane, removed.kind());
        if let TabKind::Shell(shell_id) = removed.kind() {
            // Closing a Terminal tab terminates its process; an explicitly
            // shared shell stays while another placement still names it.
            self.remove_unused_shell(shell_id);
        }
        if let Some(session) = closing_session {
            // Closing the final Session view drops every dependent Detail
            // target, cached document and selection, but closing a view never
            // deletes the workspace record.
            self.purge_session_dependents_if_unused(session);
        }
        // Every other view keeps its state; the closed tab's view is gone.
        self.sync_session_views();
        self.hits = HitRects::default();
    }

    fn clear_tab_dependent_state(&mut self, pane: crate::bsp::PaneId, kind: TabKind) {
        let legacy = match kind {
            TabKind::Session(_) => None,
            _ => Some(Tab::new(TabId(0), kind).legacy_kind()),
        };
        let selection_hit = self.selection.as_ref().is_some_and(|selection| {
            selection.area.pane == pane
                && legacy.is_some_and(|legacy| selection.area.kind == legacy)
        }) || self.terminal_selection.as_ref().is_some_and(|selection| {
            matches!(kind, TabKind::Shell(shell) if selection.pane == pane && selection.shell == shell)
        });
        if selection_hit {
            self.clear_text_selection();
        }
        if let TabKind::Shell(shell) = kind {
            if self
                .shell_scroll_drag
                .is_some_and(|(owner, owner_shell, _)| owner == pane && owner_shell == shell)
            {
                self.shell_scroll_drag = None;
            }
            if self
                .child_drag
                .is_some_and(|(owner, owner_shell, _)| owner == pane && owner_shell == shell)
            {
                self.child_drag = None;
            }
        }
        if matches!(kind, TabKind::Detail) {
            if self
                .detail_scroll_drag
                .is_some_and(|(owner, _)| owner == pane)
            {
                self.detail_scroll_drag = None;
            }
        }
        if matches!(kind, TabKind::Session(_)) {
            self.context_drag = None;
        }
    }

    /// Reopen every closed default tab in a pane (Shift+click on `+`).
    pub(super) fn reopen_closed_tabs(&mut self, pane: crate::bsp::PaneId) {
        self.reopen_default_tabs(pane);
    }
}
