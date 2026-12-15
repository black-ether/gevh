use super::workspace::MissingShell;
use super::*;

impl App {
    /// Reserve a terminal identity for a restored layout before any process is
    /// started. The tab that names it is already in the explicit strip.
    pub(super) fn reserve_shell_id(&mut self) -> ShellId {
        self.ws.allocate_shell_id()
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
        self.ws.remove_terminal(shell_id);
        self.win.pending_shells.remove(&shell_id);
        let mut removed = Vec::new();
        for strip in self.win.tabs.values_mut() {
            removed.extend(strip.retain(|tab| tab.kind() != shell_kind));
        }
        for tab in removed {
            self.forget_tab_state(tab);
        }
        if self
            .shell_scroll_drag
            .is_some_and(|(_, shell, _)| shell == shell_id)
        {
            self.shell_scroll_drag = None;
        }
    }

    pub(super) fn spawn_shell(
        &self,
        shell: &std::path::Path,
    ) -> std::io::Result<crate::pty::PtyTab> {
        let (cols, rows) = self
            .hits
            .panel
            .map(|p| (p.width.saturating_sub(1), p.height))
            .unwrap_or((79, 24));
        if self.playback().is_some() || (self.live().is_none() && self.snapshot().is_some()) {
            return crate::pty::PtyTab::spawn_command(
                cols,
                rows,
                shell,
                portable_pty::CommandBuilder::new(shell),
            );
        }
        crate::pty::PtyTab::spawn(cols, rows, shell)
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
    /// pane strip. That is the explicit-attachment model — deliberately not
    /// reachable from any user action today — so only tests build one.
    #[cfg(test)]
    pub(super) fn insert_detached_shell(&mut self, tab: crate::pty::PtyTab) -> ShellId {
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
        let tab = self.spawn_shell(shell)?;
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
                self.win
                    .pending_shells
                    .get(&id)
                    .map(|path| path.clone().unwrap_or_else(crate::shell::executable))
            })
    }

    /// The label a terminal tab shows in the strip.
    pub(crate) fn terminal_title(&self, id: ShellId) -> Option<String> {
        match self.ws.shells.get(&id) {
            Some(tab) => Some(tab.title().to_owned()),
            None => self
                .ws
                .missing_shells
                .get(&id)
                .map(|shell| format!("{} unavailable", crate::shell::label(&shell.path)))
                .or_else(|| {
                    self.win.pending_shells.get(&id).map(|path| {
                        crate::shell::label(&path.clone().unwrap_or_else(crate::shell::executable))
                            .into_owned()
                    })
                }),
        }
    }

    /// Why a terminal tab has no running shell, if it failed to start.
    pub(crate) fn missing_shell(&self, id: ShellId) -> Option<&MissingShell> {
        self.ws.missing_shell(id)
    }

    /// Whether any PTY-backed terminal is open in the workspace (interactive
    /// loop polling cadence).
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
        for pane in panes {
            if !self.win.layout.contains(pane) {
                continue;
            }
            let Some(strip) = self.win.tab_strip(pane) else {
                continue;
            };
            for tab in strip.tabs() {
                if let TabKind::Shell(shell) = tab.kind() {
                    if let Some(path) = pending.get(&shell) {
                        tasks.push((shell, path.clone()));
                    }
                }
            }
        }
        for (shell_id, path) in tasks {
            let path = path.unwrap_or_else(crate::shell::executable);
            match self.spawn_shell(&path) {
                Ok(tab) => self.ws.insert_shell_process(shell_id, tab),
                // Report the failure in the tab itself: opening some other shell would make
                // the saved layout a lie.
                Err(error) => {
                    self.ws
                        .record_missing_shell(shell_id, path, error.to_string());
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
