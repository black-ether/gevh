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

    /// Whether a terminal is placed in any pane's strip.
    pub(super) fn shell_placed(&self, shell_id: ShellId) -> bool {
        let shell_kind = TabKind::Shell(shell_id);
        self.win
            .tabs
            .values()
            .any(|strip| strip.tabs().iter().any(|tab| tab.kind() == shell_kind))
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
        self.ws.record_missing_shell(id, path, error);
        self.add_shell_tab(pane, id);
        id
    }

    /// Terminate a terminal and remove it from the workspace and every strip.
    ///
    /// Dropping the process ends its child; session records keep their
    /// installed history and live bindings observe the missing shell as exit.
    pub(super) fn terminate_terminal(&mut self, shell_id: ShellId) {
        let shell_kind = TabKind::Shell(shell_id);
        let mut removed = Vec::new();
        for strip in self.win.tabs.values_mut() {
            removed.extend(strip.retain(|tab| tab.kind() != shell_kind));
        }
        for tab in removed {
            self.forget_tab_state(tab);
        }
        self.ws.remove_terminal(shell_id);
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
    }

    /// Terminate a shell only when no pane tab selects it any more. Used when
    /// closing one terminal tab or an explicitly shared pane attachment.
    pub(super) fn remove_unused_shell(&mut self, shell_id: ShellId) {
        let shell_kind = TabKind::Shell(shell_id);
        // Another pane still selecting this shell keeps it alive, matching the
        // explicit-attachment rule that closing one tab releases it only when
        // no pane selects it.
        if self.win.tabs.values().any(|strip| {
            strip
                .active_tab()
                .is_some_and(|tab| tab.kind() == shell_kind)
        }) {
            return;
        }
        self.terminate_terminal(shell_id);
    }

    /// Detach a terminal: remove its tab without destroying the process.
    ///
    /// Detached status is derived from the absence of any `TabKind::Shell`
    /// placement; the process and emulator stay in the workspace untouched.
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
                    crate::shell::label(&missing.path).into_owned(),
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
            self.detached_menu = Some(DetachedMenu { selected: 0 });
        }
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

    /// Explicit detach from the tab menu: detach the pane's active terminal.
    pub(super) fn detach_from_tab_menu(&mut self) {
        let Some((pane, _)) = self.tab_menu.take() else {
            return;
        };
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        self.win.layout.set_focus(pane);
        self.detach_active_terminal(pane);
        self.hits = HitRects::default();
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

    fn allocate_shell(&mut self, tab: crate::pty::PtyTab) -> ShellId {
        let id = self.ws.allocate_shell_id();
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
        let _ = self.try_open_shell(shell);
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

    /// The label a terminal tab shows in the strip.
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
