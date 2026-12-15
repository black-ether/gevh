use super::*;

/// A terminal tab whose saved shell could not be started.
pub(crate) struct MissingShell {
    pub(crate) owner: Option<crate::bsp::PaneId>,
    pub(crate) path: std::path::PathBuf,
    pub(crate) error: String,
}

impl App {
    /// Keeps a terminal tab whose shell would not start, so the pane can explain itself.
    pub(super) fn insert_missing_shell(
        &mut self,
        pane: crate::bsp::PaneId,
        path: std::path::PathBuf,
        error: String,
    ) -> ShellId {
        let id = ShellId(self.next_shell_id);
        self.next_shell_id = self
            .next_shell_id
            .checked_add(1)
            .expect("shell ID exhausted");
        self.missing_shells.insert(
            id,
            MissingShell {
                owner: Some(pane),
                path,
                error,
            },
        );
        id
    }

    pub(super) fn remove_unused_shell(&mut self, shell_id: ShellId) {
        let shell_kind = pane::Kind::Shell(shell_id);
        if self.win.kinds.values().any(|&kind| kind == shell_kind) {
            return;
        }
        self.shells.remove(&shell_id);
        self.missing_shells.remove(&shell_id);
        self.win.closed_tabs.retain(|&(_, kind)| kind != shell_kind);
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
        self.allocate_shell(tab)
    }

    /// Adds a shell with no pane owner. That is the explicit-attachment model — deliberately not
    /// reachable from any user action today — so only tests build one.
    #[cfg(test)]
    pub(super) fn insert_detached_shell(&mut self, mut tab: crate::pty::PtyTab) -> ShellId {
        tab.owner = None;
        self.allocate_shell(tab)
    }

    fn allocate_shell(&mut self, tab: crate::pty::PtyTab) -> ShellId {
        let id = ShellId(self.next_shell_id);
        self.next_shell_id = self
            .next_shell_id
            .checked_add(1)
            .expect("shell ID exhausted");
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
    pub(super) fn pane_terminals(&self, id: crate::bsp::PaneId) -> Vec<ShellId> {
        self.terminal_ids()
            .into_iter()
            .filter(|&shell| {
                self.terminal_owner(shell) == Some(Some(id))
                    && !self
                        .win
                        .closed_tabs
                        .contains(&(id, pane::Kind::Shell(shell)))
            })
            .collect()
    }

    /// Every terminal tab id, live or failed, in creation order.
    pub(super) fn terminal_ids(&self) -> Vec<ShellId> {
        let mut ids: Vec<ShellId> = self
            .shells
            .keys()
            .chain(self.missing_shells.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The pane a terminal tab belongs to, or `None` when the tab does not exist. The inner
    /// `Option` is the detached case, where the tab belongs to no pane.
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
    }

    /// The label a terminal tab shows in the strip.
    pub(crate) fn terminal_title(&self, id: ShellId) -> Option<String> {
        match self.shells.get(&id) {
            Some(tab) => Some(tab.title().to_owned()),
            None => self
                .missing_shells
                .get(&id)
                .map(|shell| format!("{} unavailable", crate::shell::label(&shell.path))),
        }
    }

    /// Why a terminal tab has no running shell, if it failed to start.
    pub(crate) fn missing_shell(&self, id: ShellId) -> Option<&MissingShell> {
        self.missing_shells.get(&id)
    }

    /// Tab-strip labels for every terminal tab, in creation order.
    pub(crate) fn terminal_tab_labels(&self) -> Vec<(Option<pane::Kind>, String)> {
        self.terminal_ids()
            .into_iter()
            .filter_map(|id| {
                self.terminal_title(id)
                    .map(|title| (Some(pane::Kind::Shell(id)), format!(" {title} ")))
            })
            .collect()
    }

    /// Spawns the terminal tabs a restored layout asked for, in strip order.
    ///
    /// Restoring a layout must not start processes on its own: the same parser also validates
    /// preset bodies in a throwaway `App`. This runs once a layout has been accepted. Shells that
    /// already serve the pane — shared tabs with no owner — are reused rather than duplicated, so
    /// the strip ends up exactly as wide as the saved one.
    pub fn open_restored_terminals(&mut self) {
        let mut pending: Vec<_> = std::mem::take(&mut self.win.pending_shells)
            .into_iter()
            .collect();
        pending.sort_by_key(|(pane, _)| *pane);
        for (pane, plan) in pending {
            if !self.win.layout.contains(pane) {
                continue;
            }
            let mut terminals = self.pane_terminals(pane);
            for (index, shell) in plan.shells.iter().enumerate() {
                if index < terminals.len() {
                    // A tab this pane already has keeps its slot.
                    continue;
                }
                let path = shell.clone().unwrap_or_else(crate::shell::executable);
                match self.spawn_shell(&path) {
                    Ok(tab) => {
                        let id = self.insert_shell(tab, pane);
                        terminals.push(id);
                    }
                    // Report the failure in the tab itself: opening some other shell would make
                    // the saved layout a lie.
                    Err(error) => {
                        let id = self.insert_missing_shell(pane, path, error.to_string());
                        terminals.push(id);
                    }
                }
            }
            if let Some(id) = plan.active.and_then(|index| terminals.get(index).copied()) {
                self.set_kind_in(pane, pane::Kind::Shell(id));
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
