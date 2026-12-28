//! Terminal coordination over workspace resources and explicit strip placement.
//!
//! Processes, failed-start placeholders and the `ShellId` allocator live in
//! `Workspace`; a pane-owned shell is reachable only through its explicit
//! `TabKind::Shell(ShellId)` strip tab, and every terminal this module creates
//! takes its placing pane as an argument and receives exactly one tab there.
//! Detaching removes only the tab, attaching reuses the original identity and
//! process, and terminating drops both and every strip reference. Restored
//! layouts reserve identities and launch configurations in `pending_shells`
//! until `open_restored_terminals` starts them.

use super::workspace::MissingShell;
use super::*;

impl App {
    /// Reserve a terminal identity for a restored layout before any process is
    /// started. The tab that names it is already in the explicit strip.
    pub(super) fn reserve_shell_id(&mut self) -> ShellId {
        self.ws.allocate_shell_id()
    }

    /// Whether a terminal is placed in any active or inactive layout strip.
    pub(super) fn shell_placed(&self, shell_id: ShellId) -> bool {
        self.win.shell_placement_count(shell_id) > 0
    }

    /// Whether a terminal is placed in a different pane's strip.
    pub(super) fn shell_placed_elsewhere(
        &self,
        pane: crate::bsp::PaneId,
        shell_id: ShellId,
    ) -> bool {
        self.win.tabs.iter().any(|(&other, strip)| {
            other != pane
                && strip
                    .tabs()
                    .iter()
                    .any(|tab| tab.kind() == TabKind::Shell(shell_id))
        })
    }

    fn add_shell_tab(&mut self, pane: crate::bsp::PaneId, shell_id: ShellId) {
        debug_assert!(
            self.ws.is_shared(shell_id) || !self.shell_placed_elsewhere(pane, shell_id),
            "a terminal tab belongs to one pane's strip unless explicitly shared"
        );
        self.ensure_strip(pane);
        if self.win.tab_strip(pane).is_some_and(|strip| {
            strip
                .tabs()
                .iter()
                .any(|tab| tab.kind() == TabKind::Shell(shell_id))
        }) {
            return;
        }
        let id = self.win.allocate_tab_id();
        let tab = Tab::new(id, TabKind::Shell(shell_id));
        if let Some(strip) = self.win.tab_strip_mut(pane) {
            super::tabs::insert_tab_canonical(strip, tab);
        }
    }

    /// Keeps a terminal tab whose shell would not start, so the pane can explain itself.
    #[cfg(test)]
    pub(super) fn insert_missing_shell(
        &mut self,
        pane: crate::bsp::PaneId,
        path: std::path::PathBuf,
        error: String,
    ) -> ShellId {
        let id = self.ws.allocate_shell_id();
        let base = Self::fallback_terminal_name(&crate::shell::label(&path));
        let name = self.unique_terminal_name(&base, Some(id));
        let options = crate::pty::ShellOptions {
            title: Some(name),
            ..Default::default()
        };
        self.ws
            .record_missing_shell_with_options(id, path, options, error);
        self.add_shell_tab(pane, id);
        id
    }

    /// Terminate a terminal and remove it from the workspace and every strip.
    ///
    /// Dropping the process ends its child; session records keep their
    /// installed history and live bindings observe the missing shell as exit.
    pub(super) fn terminate_terminal(&mut self, shell_id: ShellId) {
        self.collect_terminal_events();
        let live_running = self
            .ws
            .shells
            .get_mut(&shell_id)
            .is_some_and(|tab| !tab.exited());
        let reason = if live_running {
            TerminalRemovedReason::Killed
        } else {
            TerminalRemovedReason::Dismissed
        };
        let exit_sink = std::sync::Arc::new(std::sync::Mutex::new(None));
        if let Some(tab) = self.ws.shells.get_mut(&shell_id) {
            tab.observe_exit_into(std::sync::Arc::clone(&exit_sink));
        }
        let shell_kind = TabKind::Shell(shell_id);
        let mut removed = Vec::new();
        for strip in self.win.tabs.values_mut() {
            removed.extend(strip.retain(|tab| tab.kind() != shell_kind));
        }
        for tab in removed {
            self.forget_tab_state(tab);
        }
        // Remove every hidden placement too. The group is recorded as excluded
        // so restoring that inactive layout cannot recreate a closed terminal.
        for layout in self.win.inactive_layouts.values_mut() {
            let groups: Vec<u32> = layout
                .shells
                .iter()
                .filter(|(_, placed)| placed.shell == shell_id)
                .map(|(group, _)| *group)
                .collect();
            for group in groups {
                layout.shells.remove(&group);
                layout.excluded_groups.insert(group);
            }
        }
        let mut input_feedback = None;
        if let Some(tab) = self.ws.shells.get_mut(&shell_id) {
            let _ = tab.close_input();
            while let Some(message) = tab.take_input_feedback() {
                input_feedback = Some(message);
            }
        }
        self.ws.remove_terminal(shell_id);
        if let Some(exit) = exit_sink.lock().ok().and_then(|sink| sink.clone()) {
            self.record_terminal_exit(shell_id, exit);
        }
        self.mark_terminal_removal(shell_id, reason);
        if let Some(message) = input_feedback {
            self.feedback = Some(message);
        }
        self.win.pending_shells.remove(&shell_id);
        if self
            .shell_scroll_drag
            .is_some_and(|(_, shell, _)| shell == shell_id)
        {
            self.shell_scroll_drag = None;
        }
        if self
            .child_drag
            .is_some_and(|(_, shell, _)| shell == shell_id)
        {
            self.child_drag = None;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| selection.area.kind == pane::Kind::Shell(shell_id))
            || self
                .terminal_selection
                .as_ref()
                .is_some_and(|selection| selection.shell == shell_id)
        {
            self.clear_text_selection();
        }
        self.hits = HitRects::default();
        self.collect_terminal_events();
    }

    /// Terminate a shell only when no tab placement selects it any more. Used
    /// when closing one terminal tab or an explicitly shared pane attachment.
    pub(super) fn remove_unused_shell(&mut self, shell_id: ShellId) {
        // Every placement counts, active or not: closing one attachment keeps
        // the terminal alive while any other pane or inactive tab still names
        // it. Explicit termination bypasses this and removes every placement.
        if self.shell_placed(shell_id) {
            return;
        }
        self.terminate_terminal(shell_id);
    }

    /// Detach a terminal: remove its tab without destroying the process.
    ///
    /// Detached status is derived from the absence of any `TabKind::Shell`
    /// placement; the process and emulator stay in the workspace untouched.
    #[cfg(test)]
    pub(super) fn detach_terminal(&mut self, pane: crate::bsp::PaneId, shell_id: ShellId) -> bool {
        let shell_kind = TabKind::Shell(shell_id);
        let Some(tab_id) = self.win.tab_strip(pane).and_then(|strip| {
            strip
                .tabs()
                .iter()
                .find(|tab| tab.kind() == shell_kind)
                .map(|tab| tab.id())
        }) else {
            return false;
        };
        let Some(removed) = self.remove_tab(pane, tab_id) else {
            return false;
        };
        debug_assert_eq!(removed.kind(), shell_kind);
        if self
            .shell_scroll_drag
            .is_some_and(|(owner, shell, _)| owner == pane && shell == shell_id)
        {
            self.shell_scroll_drag = None;
        }
        if self
            .child_drag
            .is_some_and(|(owner, shell, _)| owner == pane && shell == shell_id)
        {
            self.child_drag = None;
        }
        if self.selection.as_ref().is_some_and(|selection| {
            selection.area.pane == pane && selection.area.kind == pane::Kind::Shell(shell_id)
        }) || self
            .terminal_selection
            .as_ref()
            .is_some_and(|selection| selection.pane == pane && selection.shell == shell_id)
        {
            self.clear_text_selection();
        }
        if self
            .win
            .tab_strip(pane)
            .is_some_and(|strip| strip.tabs().is_empty())
        {
            let tab_id = self.win.allocate_tab_id();
            if let Some(strip) = self.win.tab_strip_mut(pane) {
                super::tabs::insert_tab_canonical(strip, Tab::new(tab_id, TabKind::Detail));
            }
        }
        self.sync_session_views();
        self.hits = HitRects::default();
        true
    }

    /// Detach the terminal the pane currently displays, if any.
    #[cfg(test)]
    pub(super) fn detach_active_terminal(&mut self, pane: crate::bsp::PaneId) -> bool {
        let pane::Kind::Shell(shell_id) = self.kind_in(pane) else {
            return false;
        };
        self.detach_terminal(pane, shell_id)
    }

    /// Attach an existing detached terminal in the focused pane.
    ///
    /// Reuses the original [`ShellId`], process and emulator; only a fresh
    /// explicit strip tab is added.
    pub(super) fn attach_terminal(&mut self, shell_id: ShellId) -> bool {
        if self.shell_placed(shell_id) {
            return false;
        }
        if !self.ws.shells.contains_key(&shell_id)
            && !self.ws.missing_shells.contains_key(&shell_id)
        {
            return false;
        }
        let pane = self.win.layout.focus();
        self.ensure_strip(pane);
        let tab_id = self.win.allocate_tab_id();
        let tab = Tab::new(tab_id, TabKind::Shell(shell_id));
        let Some(strip) = self.win.tab_strip_mut(pane) else {
            return false;
        };
        super::tabs::insert_tab_canonical(strip, tab);
        self.activate_tab(pane, tab_id);
        self.hits = HitRects::default();
        true
    }

    /// Terminal resources with no explicit tab placement, in creation order.
    /// Pending restoration reservations are not resources and never appear.
    pub(crate) fn detached_terminals(&self) -> Vec<ShellId> {
        let mut ids: Vec<ShellId> = self
            .ws
            .shells
            .keys()
            .chain(self.ws.missing_shells.keys())
            .filter(|id| !self.shell_placed(**id))
            .copied()
            .collect();
        ids.sort_unstable();
        ids
    }

    pub(crate) fn detached_count(&self) -> usize {
        self.detached_terminals().len()
    }

    /// Identity, title and status for the recovery menu.
    pub(crate) fn detached_terminal_entries(&mut self) -> Vec<(ShellId, String, &'static str)> {
        let ids = self.detached_terminals();
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(missing) = self.ws.missing_shells.get(&id) {
                entries.push((
                    id,
                    missing
                        .options
                        .title
                        .clone()
                        .unwrap_or_else(|| crate::shell::label(&missing.path).into_owned()),
                    "unavailable",
                ));
            } else if let Some(tab) = self.ws.shells.get_mut(&id) {
                let exited = tab.exited();
                entries.push((
                    id,
                    tab.tab_title().to_owned(),
                    if exited { "exited" } else { "running" },
                ));
            }
        }
        entries
    }

    /// Detached processes that are still running, for quit confirmation.
    pub(crate) fn detached_running_count(&mut self) -> usize {
        let ids = self.detached_terminals();
        ids.into_iter()
            .filter(|&id| self.ws.shells.get_mut(&id).is_some_and(|tab| !tab.exited()))
            .count()
    }

    pub(super) fn open_detached_menu(&mut self) {
        if self.tab_menu.is_some() && !self.detached_terminals().is_empty() {
            self.shell_menu = None;
            self.session_menu = None;
            self.discover_menu = None;
            self.note_menu = None;
            self.detached_menu = Some(DetachedMenu {
                selected: 0,
                anchor: None,
            });
        }
    }

    /// Minimal recovery path for detached terminals after the dropdown rows
    /// were removed: the top-bar detached indicator opens the same picker.
    pub(super) fn open_detached_menu_at(&mut self, anchor: Rect) {
        if self.detached_terminals().is_empty() {
            return;
        }
        self.tab_menu = None;
        self.tab_menu_tab = None;
        self.shell_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        self.note_menu = None;
        self.detached_menu = Some(DetachedMenu {
            selected: 0,
            anchor: Some(anchor),
        });
    }

    /// Attach or terminate/dismiss the selected detached terminal entry.
    pub(super) fn choose_detached(&mut self, index: usize, terminate: bool) {
        let shell_id = self.detached_terminals().get(index).copied();
        let pane = self.tab_menu.map(|(pane, _)| pane);
        self.tab_menu = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        let Some(shell_id) = shell_id else {
            return;
        };
        if let Some(pane) = pane {
            self.win.layout.set_focus(pane);
        }
        if terminate {
            self.terminate_terminal(shell_id);
        } else {
            self.attach_terminal(shell_id);
        }
        self.hits = HitRects::default();
    }

    /// Replace the clicked tab with a freshly spawned shell. The previous
    /// resource follows replacement lifecycle rules (notes flushed, shells
    /// detached or confirmed-terminated, Session views cleaned up); spawn
    /// failure retains the tab. Spawning waits until any running-terminal
    /// replacement confirmation is resolved.
    pub(super) fn replace_clicked_with_shell(
        &mut self,
        path: &std::path::Path,
        options: &crate::pty::ShellOptions,
    ) -> Result<(), String> {
        let Some((pane, _)) = self.tab_menu else {
            return Err("Tab menu is no longer open".into());
        };
        let Some(target) = self.tab_menu_target_tab() else {
            self.close_tab_menu();
            return Err("Tab is no longer available".into());
        };
        self.begin_tab_replacement(
            pane,
            target,
            ReplacementDestination::Shell {
                path: path.to_path_buf(),
                options: options.clone(),
            },
        )
        .map(|_| ())
    }

    pub(super) fn spawn_shell(
        &self,
        shell: &std::path::Path,
    ) -> std::io::Result<crate::pty::PtyTab> {
        self.spawn_shell_with_options(shell, &crate::pty::ShellOptions::default())
    }

    pub(super) fn spawn_shell_with_options(
        &self,
        shell: &std::path::Path,
        options: &crate::pty::ShellOptions,
    ) -> std::io::Result<crate::pty::PtyTab> {
        let (cols, rows) = self
            .hits
            .panel
            .map(|p| (p.width.saturating_sub(1), p.height))
            .unwrap_or((79, 24));
        self.spawn_shell_with_geometry(shell, options, cols, rows)
    }

    pub(super) fn spawn_shell_with_geometry(
        &self,
        shell: &std::path::Path,
        options: &crate::pty::ShellOptions,
        cols: u16,
        rows: u16,
    ) -> std::io::Result<crate::pty::PtyTab> {
        // Every user-spawned shell gets its own private recording root; the
        // per-root `recording_root` on the terminal is the only discovery gate.
        let directory = self
            .recording_directory_override
            .clone()
            .or_else(crate::pty::recording::terminal_recordings_dir);
        crate::pty::PtyTab::spawn_configured_with_options(
            cols,
            rows,
            shell,
            options,
            directory,
            self.terminal_recording_capture(),
        )
    }

    pub(super) fn spawn_direct_with_geometry(
        &self,
        shell: &std::path::Path,
        options: &crate::pty::ShellOptions,
        cols: u16,
        rows: u16,
    ) -> std::io::Result<crate::pty::PtyTab> {
        let directory = self
            .recording_directory_override
            .clone()
            .or_else(crate::pty::recording::terminal_recordings_dir);
        crate::pty::PtyTab::spawn_direct_with_options(
            cols,
            rows,
            shell,
            options,
            directory,
            self.terminal_recording_capture(),
        )
    }

    /// Adds a shell to the workspace and binds it to the pane that asked for it.
    ///
    /// The pane is a placement argument rather than a mirrored owner field: the
    /// shell gets one explicit `TabKind::Shell` tab in that pane's strip and
    /// nowhere else, so sharing cannot happen implicitly.
    pub(super) fn insert_shell(
        &mut self,
        tab: crate::pty::PtyTab,
        pane: crate::bsp::PaneId,
    ) -> ShellId {
        let id = self.allocate_shell(tab);
        self.add_shell_tab(pane, id);
        id
    }

    /// Adds an explicitly shared shell and places its tab in every current
    /// pane strip. That is the test-only sharing model — deliberately not
    /// reachable from any user action today — so only tests build one. This is
    /// distinct from a detached terminal, which has no tab placement.
    #[cfg(test)]
    pub(super) fn insert_shared_shell(&mut self, tab: crate::pty::PtyTab) -> ShellId {
        let id = self.allocate_shell(tab);
        self.ws.mark_shared_shell(id);
        let panes: Vec<crate::bsp::PaneId> = self
            .win
            .layout
            .panes(ratatui::layout::Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        for pane in panes {
            self.add_shell_tab(pane, id);
        }
        id
    }

    pub(super) fn allocate_shell(&mut self, mut tab: crate::pty::PtyTab) -> ShellId {
        let id = self.ws.allocate_shell_id();
        let base = Self::fallback_terminal_name(&tab.title);
        let preferred = tab
            .options()
            .title
            .as_deref()
            .map(str::trim)
            .filter(|name| Self::validate_terminal_name(name).is_ok())
            .map(str::to_owned)
            .unwrap_or(base);
        let name = self.unique_terminal_name(&preferred, Some(id));
        tab.set_tab_title(Some(name));
        self.ws.insert_shell_process(id, tab);
        id
    }

    #[cfg(test)]
    pub(super) fn focused_shell_id(&self) -> ShellId {
        let pane::Kind::Shell(shell_id) = self.kind() else {
            panic!("expected a shell in the focused pane");
        };
        assert!(self.ws.shells.contains_key(&shell_id));
        shell_id
    }

    pub(super) fn open_shell(&mut self) {
        self.open_shell_with(&crate::shell::executable());
    }

    pub(super) fn open_shell_with(&mut self, shell: &std::path::Path) {
        if let Err(error) = self.try_open_shell(shell) {
            self.feedback = Some(format!("Cannot open terminal · {error}"));
        }
    }

    pub(super) fn try_open_shell(&mut self, shell: &std::path::Path) -> std::io::Result<()> {
        self.try_open_shell_with_options(shell, &crate::pty::ShellOptions::default())
    }

    pub(super) fn try_open_shell_with_options(
        &mut self,
        shell: &std::path::Path,
        options: &crate::pty::ShellOptions,
    ) -> std::io::Result<()> {
        let tab = self.spawn_shell_with_options(shell, options)?;
        let shell_id = self.insert_shell(tab, self.win.layout.focus());
        self.set_kind(pane::Kind::Shell(shell_id));
        Ok(())
    }

    /// The pane's own terminals, in strip order.
    ///
    /// Explicitly shared shells are excluded on purpose: they are visible
    /// wherever their tabs were placed but belong nowhere, so they are neither
    /// restored, reused nor counted among the pane's tabs.
    #[cfg(test)]
    pub(super) fn pane_terminals(&self, id: crate::bsp::PaneId) -> Vec<ShellId> {
        self.win
            .tab_strip(id)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter_map(|tab| match tab.kind() {
                TabKind::Shell(shell)
                    if !self.ws.is_shared(shell)
                        && (self.ws.shells.contains_key(&shell)
                            || self.ws.missing_shells.contains_key(&shell)) =>
                {
                    Some(shell)
                }
                _ => None,
            })
            .collect()
    }

    /// The shell a terminal tab runs, live or failed.
    pub(super) fn terminal_shell(&self, id: ShellId) -> Option<std::path::PathBuf> {
        self.ws
            .shells
            .get(&id)
            .map(|tab| tab.shell_path().to_path_buf())
            .or_else(|| {
                self.ws
                    .missing_shells
                    .get(&id)
                    .map(|shell| shell.path.clone())
            })
            .or_else(|| {
                self.win.pending_shells.get(&id).map(|pending| {
                    pending
                        .executable
                        .clone()
                        .unwrap_or_else(crate::shell::executable)
                })
            })
    }

    /// The persistent launch options for a terminal tab, live, failed or
    /// waiting to spawn. The executable is persisted separately.
    pub(super) fn terminal_options(&self, id: ShellId) -> crate::pty::ShellOptions {
        if let Some(tab) = self.ws.shells.get(&id) {
            return tab.options().clone();
        }
        if let Some(missing) = self.ws.missing_shells.get(&id) {
            return missing.options.clone();
        }
        self.win
            .pending_shells
            .get(&id)
            .map(|pending| pending.options.clone())
            .unwrap_or_default()
    }

    /// Whether a terminal identity still names a live, failed or pending
    /// workspace resource.
    pub(crate) fn shell_resource_exists(&self, id: ShellId) -> bool {
        self.ws.shells.contains_key(&id)
            || self.ws.missing_shells.contains_key(&id)
            || self.win.pending_shells.contains_key(&id)
    }

    /// The executable-derived default name for a terminal resource.
    pub(crate) fn shell_default_title(&self, id: ShellId) -> Option<String> {
        if let Some(tab) = self.ws.shells.get(&id) {
            Some(tab.title.clone())
        } else if let Some(shell) = self.ws.missing_shells.get(&id) {
            Some(crate::shell::label(&shell.path).into_owned())
        } else {
            self.win.pending_shells.get(&id).map(|pending| {
                let path = pending
                    .executable
                    .clone()
                    .unwrap_or_else(crate::shell::executable);
                crate::shell::label(&path).into_owned()
            })
        }
    }

    /// The configured custom name, if one is currently set.
    pub(crate) fn shell_custom_title(&self, id: ShellId) -> Option<&str> {
        self.ws
            .shells
            .get(&id)
            .and_then(|tab| tab.options().title.as_deref())
            .or_else(|| {
                self.ws
                    .missing_shells
                    .get(&id)
                    .and_then(|shell| shell.options.title.as_deref())
            })
            .or_else(|| {
                self.win
                    .pending_shells
                    .get(&id)
                    .and_then(|pending| pending.options.title.as_deref())
            })
    }

    /// Reserved terminal-name grammar shared by manual renames, automatic
    /// naming, persisted-layout normalization and CLI selector parsing. Every
    /// accepted name is addressable by a bare or instance-qualified name
    /// selector without colliding with canonical/abbreviated terminal ids.
    pub(crate) fn validate_terminal_name(name: &str) -> Result<(), &'static str> {
        if name.is_empty() {
            return Err("terminal name cannot be empty");
        }
        if name.chars().any(char::is_control) {
            return Err("terminal name cannot contain control characters");
        }
        if name.contains(':') {
            return Err(
                "terminal name cannot contain `:` because it is reserved for qualified selectors",
            );
        }
        if name.starts_with('-') {
            return Err(
                "terminal name cannot start with `-` because it conflicts with command options",
            );
        }
        if name.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("numeric-only terminal names are reserved for terminal identifiers");
        }
        Ok(())
    }

    fn fallback_terminal_name(raw: &str) -> String {
        let cleaned: String = raw
            .chars()
            .filter(|character| !character.is_control() && *character != ':')
            .collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return "terminal".to_owned();
        }
        let mut name = trimmed.to_owned();
        if name.starts_with('-') {
            name = format!("terminal{name}");
        }
        if name.bytes().all(|byte| byte.is_ascii_digit()) {
            name = format!("terminal-{name}");
        }
        name
    }

    fn restored_terminal_name(raw: &str, fallback: &str) -> String {
        let fallback = Self::fallback_terminal_name(fallback);
        let mut cleaned = String::with_capacity(raw.len());
        for character in raw.chars() {
            if character.is_control() {
                continue;
            }
            if character == ':' {
                cleaned.push('-');
            } else {
                cleaned.push(character);
            }
        }
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return fallback;
        }
        let mut name = trimmed.to_owned();
        if name.starts_with('-') {
            name = format!("{fallback}{name}");
        }
        if name.bytes().all(|byte| byte.is_ascii_digit()) {
            name = format!("{fallback}-{name}");
        }
        if Self::validate_terminal_name(&name).is_ok() {
            name
        } else {
            fallback
        }
    }

    /// Every terminal resource name currently reserved in this instance,
    /// excluding one identity when checking a rename of that same resource.
    /// Resources include live, hidden, detached, retained exited and failed
    /// placeholders plus pending restoration slots. Shared placements name one
    /// resource and therefore reserve one name.
    pub(super) fn terminal_resource_names(
        &self,
        exclude: Option<ShellId>,
    ) -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        for (&id, tab) in &self.ws.shells {
            if Some(id) != exclude {
                names.insert(tab.tab_title().to_owned());
            }
        }
        for (&id, missing) in &self.ws.missing_shells {
            if Some(id) != exclude {
                let name = missing
                    .options
                    .title
                    .clone()
                    .unwrap_or_else(|| crate::shell::label(&missing.path).into_owned());
                names.insert(name);
            }
        }
        for (&id, pending) in &self.win.pending_shells {
            if Some(id) != exclude {
                let path = pending
                    .executable
                    .clone()
                    .unwrap_or_else(crate::shell::executable);
                let name = pending
                    .options
                    .title
                    .clone()
                    .unwrap_or_else(|| crate::shell::label(&path).into_owned());
                names.insert(name);
            }
        }
        names
    }

    /// Pick the first free name: `preferred`, then `preferred-2`, `preferred-3`
    /// and so on. This is used for automatic naming and for deterministic
    /// resolution of duplicate names loaded from persisted layouts.
    pub(super) fn unique_terminal_name(&self, preferred: &str, exclude: Option<ShellId>) -> String {
        let used = self.terminal_resource_names(exclude);
        if !used.contains(preferred) {
            return preferred.to_owned();
        }
        let mut suffix = 2u64;
        loop {
            let candidate = format!("{preferred}-{suffix}");
            if !used.contains(&candidate) {
                return candidate;
            }
            suffix = suffix.saturating_add(1);
        }
    }

    /// Reserve a deterministic unique name on a pending restored terminal.
    pub(super) fn assign_pending_shell_name(
        &self,
        options: &mut crate::pty::ShellOptions,
        executable: Option<&std::path::Path>,
    ) {
        let fallback_label = executable
            .map(crate::shell::label)
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_else(|| crate::shell::label(&crate::shell::executable()).into_owned());
        let fallback = Self::fallback_terminal_name(&fallback_label);
        let preferred = options
            .title
            .as_deref()
            .map(|raw| Self::restored_terminal_name(raw, &fallback))
            .unwrap_or(fallback);
        options.title = Some(self.unique_terminal_name(&preferred, None));
    }

    /// Open the shell display-name prompt, prefilled with the current display
    /// name. Clearing it restores a unique executable-derived default.
    pub(crate) fn begin_shell_rename(&mut self, shell: ShellId) {
        if !self.shell_resource_exists(shell) {
            return;
        }
        let title = self
            .shell_custom_title(shell)
            .map(str::to_owned)
            .or_else(|| self.shell_default_title(shell))
            .unwrap_or_default();
        self.shell_rename = Some(ShellRename {
            shell,
            input: PromptInput {
                text: title.chars().collect(),
                cursor: title.chars().count(),
            },
            error: None,
        });
        self.tab_menu = None;
        self.tab_menu_tab = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        self.note_menu = None;
    }

    /// Update or clear one shell's resource name. Manual renames to a name
    /// already used by another resource in this instance are rejected without
    /// mutating anything. Clearing assigns the next unique shell-derived
    /// default. The ShellId, process, emulator, working directory and other
    /// launch options stay untouched.
    pub(crate) fn rename_shell(
        &mut self,
        shell: ShellId,
        title: Option<String>,
    ) -> Result<(), String> {
        if !self.shell_resource_exists(shell) {
            return Err("terminal is no longer available".into());
        }
        let name = match title {
            Some(title) => {
                let title = title.trim().to_owned();
                Self::validate_terminal_name(&title).map_err(str::to_owned)?;
                if self.terminal_resource_names(Some(shell)).contains(&title) {
                    return Err(format!("terminal name `{title}` is already in use"));
                }
                title
            }
            None => {
                let base = Self::fallback_terminal_name(
                    &self
                        .shell_default_title(shell)
                        .unwrap_or_else(|| "terminal".to_owned()),
                );
                self.unique_terminal_name(&base, Some(shell))
            }
        };
        let mut found = false;
        if let Some(tab) = self.ws.shells.get_mut(&shell) {
            tab.set_tab_title(Some(name.clone()));
            found = true;
        }
        if let Some(missing) = self.ws.missing_shells.get_mut(&shell) {
            missing.options.title = Some(name.clone());
            found = true;
        }
        if let Some(pending) = self.win.pending_shells.get_mut(&shell) {
            pending.options.title = Some(name);
            found = true;
        }
        if found {
            Ok(())
        } else {
            Err("terminal is no longer available".into())
        }
    }

    pub(crate) fn submit_shell_rename(&mut self) {
        let Some(mut prompt) = self.shell_rename.take() else {
            return;
        };
        let title = prompt
            .input
            .text
            .iter()
            .collect::<String>()
            .trim()
            .to_owned();
        let name = (!title.is_empty()).then_some(title);
        if let Err(error) = self.rename_shell(prompt.shell, name) {
            prompt.error = Some(error);
            self.shell_rename = Some(prompt);
        }
    }

    pub(crate) fn cancel_shell_rename(&mut self) {
        self.shell_rename = None;
    }

    pub(crate) fn terminal_title(&self, id: ShellId) -> Option<String> {
        match self.ws.shells.get(&id) {
            Some(tab) => Some(tab.tab_title().to_owned()),
            None => self
                .ws
                .missing_shells
                .get(&id)
                .map(|shell| {
                    let name = shell
                        .options
                        .title
                        .clone()
                        .unwrap_or_else(|| crate::shell::label(&shell.path).into_owned());
                    format!("{name} unavailable")
                })
                .or_else(|| {
                    self.win.pending_shells.get(&id).map(|pending| {
                        pending.options.title.clone().unwrap_or_else(|| {
                            let path = pending
                                .executable
                                .clone()
                                .unwrap_or_else(crate::shell::executable);
                            crate::shell::label(&path).into_owned()
                        })
                    })
                }),
        }
    }

    /// Why a terminal tab has no running shell, if it failed to start.
    pub(crate) fn missing_shell(&self, id: ShellId) -> Option<&MissingShell> {
        self.ws.missing_shell(id)
    }

    /// Whether any PTY-backed terminal exists in the workspace (interactive
    /// loop polling cadence), attached or detached.
    pub fn has_terminals(&self) -> bool {
        !self.ws.shells.is_empty()
    }

    /// Drop pending terminal tabs whose reserved shells were never started
    /// (structural changes cancel a restore plan).
    pub(super) fn drop_pending_shell_tabs(&mut self) {
        if self.win.pending_shells.is_empty() {
            return;
        }
        let pending: Vec<ShellId> = self.win.pending_shells.keys().copied().collect();
        let mut removed = Vec::new();
        for strip in self.win.tabs.values_mut() {
            removed.extend(strip.retain(
                |tab| !matches!(tab.kind(), TabKind::Shell(shell) if pending.contains(&shell)),
            ));
        }
        for tab in removed {
            self.forget_tab_state(tab);
        }
    }

    /// Spawns the terminal tabs a restored layout asked for, in strip order.
    ///
    /// Restoring a layout must not start processes on its own: the same parser also validates
    /// preset bodies in a throwaway `App`. This runs once a layout has been accepted. Each saved
    /// terminal already has a reserved `ShellId` and an explicit tab in its pane strip, so the
    /// spawn binds the process to that identity without moving or reordering any tab.
    pub fn open_restored_terminals(&mut self) {
        if self.win.pending_shells.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.win.pending_shells);
        let mut panes: Vec<crate::bsp::PaneId> = self.win.tabs.keys().copied().collect();
        panes.sort_unstable();
        let mut tasks = Vec::new();
        let mut scheduled = std::collections::HashSet::new();
        for pane in panes {
            if !self.win.layout.contains(pane) {
                continue;
            }
            let Some(strip) = self.win.tab_strip(pane) else {
                continue;
            };
            for tab in strip.tabs() {
                if let TabKind::Shell(shell) = tab.kind() {
                    if let Some(config) = pending.get(&shell) {
                        if scheduled.insert(shell) {
                            tasks.push((shell, config.clone()));
                        }
                    }
                }
            }
        }
        for (shell_id, config) in tasks {
            let path = config.executable.unwrap_or_else(crate::shell::executable);
            match self.spawn_shell_with_options(&path, &config.options) {
                Ok(tab) => self.ws.insert_shell_process(shell_id, tab),
                // Report the failure in the tab itself: opening some other shell would make
                // the saved layout a lie. The intended configuration stays on the
                // missing entry so a resave can preserve it.
                Err(error) => {
                    self.ws.record_missing_shell_with_options(
                        shell_id,
                        path,
                        config.options,
                        error.to_string(),
                    );
                }
            }
        }
    }

    pub(super) fn send_terminal_key(&mut self, key: KeyEvent) {
        if let pane::Kind::Shell(shell_id) = self.kind() {
            if let Some(tab) = self.ws.shells.get_mut(&shell_id) {
                tab.key(key);
            }
        }
    }
}
