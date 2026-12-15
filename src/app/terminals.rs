use super::*;

/// A terminal tab whose saved shell could not be started.
///
/// The strip tab naming the reserved `ShellId` is the authoritative placement;
/// `owner` mirrors that placement for persistence and cleanup until L4.1d, in
/// the same way as [`crate::pty::PtyTab::owner`].
pub(crate) struct MissingShell {
    pub(crate) owner: Option<crate::bsp::PaneId>,
    pub(crate) path: std::path::PathBuf,
    pub(crate) error: String,
}

impl App {
    fn allocate_shell_id(&mut self) -> ShellId {
        let id = ShellId(self.next_shell_id);
        self.next_shell_id = self
            .next_shell_id
            .checked_add(1)
            .expect("shell ID exhausted");
        id
    }

    /// Reserve a terminal identity for a restored layout before any process is
    /// started. The tab that names it is already in the explicit strip.
    pub(super) fn reserve_shell_id(&mut self) -> ShellId {
        self.allocate_shell_id()
    }

    fn record_missing_shell(
        &mut self,
        id: ShellId,
        pane: crate::bsp::PaneId,
        path: std::path::PathBuf,
        error: String,
    ) {
        self.missing_shells.insert(
            id,
            MissingShell {
                owner: Some(pane),
                path,
                error,
            },
        );
    }

    fn add_shell_tab(&mut self, pane: crate::bsp::PaneId, shell_id: ShellId) {
        let owner = self
            .shells
            .get(&shell_id)
            .and_then(|shell| shell.owner)
            .or_else(|| {
                self.missing_shells
                    .get(&shell_id)
                    .and_then(|shell| shell.owner)
            });
        debug_assert!(
            owner.is_none_or(|owner| owner == pane),
            "an owned terminal tab may only be placed in its owner's strip"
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
        let id = self.allocate_shell_id();
        self.record_missing_shell(id, pane, path, error);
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
        self.shells.remove(&shell_id);
        self.missing_shells.remove(&shell_id);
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
    /// Ownership is an argument rather than something each caller remembers to set: a shell with
    /// no owner is visible in every pane, which is exactly the implicit sharing this signature
    /// rules out.
    pub(super) fn insert_shell(
        &mut self,
        mut tab: crate::pty::PtyTab,
        owner: crate::bsp::PaneId,
    ) -> ShellId {
        tab.owner = Some(owner);
        let id = self.allocate_shell(tab);
        self.add_shell_tab(owner, id);
        id
    }

    /// Adds a shell with no pane owner. That is the explicit-attachment model — deliberately not
    /// reachable from any user action today — so only tests build one.
    #[cfg(test)]
    pub(super) fn insert_detached_shell(&mut self, mut tab: crate::pty::PtyTab) -> ShellId {
        tab.owner = None;
        let id = self.allocate_shell(tab);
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
        let id = self.allocate_shell_id();
        self.shells.insert(id, tab);
        id
    }

    #[cfg(test)]
    pub(super) fn focused_shell_id(&self) -> ShellId {
        let pane::Kind::Shell(shell_id) = self.kind() else {
            panic!("expected a shell in the focused pane");
        };
        assert!(self.shells.contains_key(&shell_id));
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

    /// The terminals this pane owns, in strip order.
    ///
    /// Detached shells are excluded on purpose: they are visible everywhere but belong nowhere, so
    /// they are neither restored, reused nor counted among the pane's tabs.
    #[cfg(test)]
    pub(super) fn pane_terminals(&self, id: crate::bsp::PaneId) -> Vec<ShellId> {
        self.win
            .tab_strip(id)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter_map(|tab| match tab.kind() {
                TabKind::Shell(shell) if self.terminal_owner(shell) == Some(Some(id)) => {
                    Some(shell)
                }
                _ => None,
            })
            .collect()
    }

    /// The pane a terminal tab belongs to, or `None` when the tab does not exist. The inner
    /// `Option` is the detached case, where the tab belongs to no pane.
    #[cfg(test)]
    pub(super) fn terminal_owner(&self, id: ShellId) -> Option<Option<crate::bsp::PaneId>> {
        self.shells
            .get(&id)
            .map(|tab| tab.owner)
            .or_else(|| self.missing_shells.get(&id).map(|shell| shell.owner))
    }

    /// The shell a terminal tab runs, live or failed.
    pub(super) fn terminal_shell(&self, id: ShellId) -> Option<std::path::PathBuf> {
        self.shells
            .get(&id)
            .map(|tab| tab.shell_path().to_path_buf())
            .or_else(|| self.missing_shells.get(&id).map(|shell| shell.path.clone()))
            .or_else(|| {
                self.win
                    .pending_shells
                    .get(&id)
                    .map(|path| path.clone().unwrap_or_else(crate::shell::executable))
            })
    }

    /// The label a terminal tab shows in the strip.
    pub(crate) fn terminal_title(&self, id: ShellId) -> Option<String> {
        match self.shells.get(&id) {
            Some(tab) => Some(tab.title().to_owned()),
            None => self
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
        self.missing_shells.get(&id)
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
                        tasks.push((pane, shell, path.clone()));
                    }
                }
            }
        }
        for (pane, shell_id, path) in tasks {
            let path = path.unwrap_or_else(crate::shell::executable);
            match self.spawn_shell(&path) {
                Ok(mut tab) => {
                    tab.owner = Some(pane);
                    self.shells.insert(shell_id, tab);
                }
                // Report the failure in the tab itself: opening some other shell would make
                // the saved layout a lie.
                Err(error) => {
                    self.record_missing_shell(shell_id, pane, path, error.to_string());
                }
            }
        }
    }

    pub(super) fn send_terminal_key(&mut self, key: KeyEvent) {
        if let pane::Kind::Shell(shell_id) = self.kind() {
            if let Some(tab) = self.shells.get_mut(&shell_id) {
                tab.key(key);
            }
        }
    }
}
