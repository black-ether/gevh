//! Tab-menu session pickers.
//!
//! `s Sessions` lists active live sessions. `h Discover` opens the
//! harness-aware catalog of retained workspace sessions and on-disk
//! recordings. Choosing an entry binds the Session tab, `x` removes a
//! retained record, and the Discover popup offers explicit Inspect and
//! Follow actions without importing unrelated history.

use super::catalog::{self, CatalogEntry, Harness};
use super::workspace::SessionEntry;
use super::*;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiscoverAction {
    Inspect,
    Follow,
    Remove,
}

impl App {
    /// Active sessions for the tab menu's `Sessions` list.
    pub(crate) fn active_session_entries(&self) -> Vec<SessionEntry> {
        self.ws.active_session_entries()
    }

    /// Retained inactive sessions (workspace history).
    #[cfg(test)]
    pub(crate) fn history_session_entries(&self) -> Vec<SessionEntry> {
        self.ws.history_session_entries()
    }

    /// Entries of the active-session menu currently open.
    pub(crate) fn session_menu_entries(&self) -> Vec<SessionEntry> {
        self.active_session_entries()
    }

    /// Whether the open tab menu belongs to a Session tab. Sessions and
    /// Discover are shown only for a Session tab's dropdown.
    pub(crate) fn tab_menu_on_session_tab(&self) -> bool {
        let Some((pane, _)) = self.tab_menu else {
            return false;
        };
        let tab = match self.tab_menu_tab {
            Some(tab_id) => self.win.tab_strip(pane).and_then(|strip| strip.tab(tab_id)),
            None => self.win.tab_strip(pane).and_then(TabStrip::active_tab),
        };
        tab.is_some_and(|tab| matches!(tab.kind(), TabKind::Session(_)))
    }

    pub(super) fn open_session_menu(&mut self) {
        if self.tab_menu.is_some() && self.tab_menu_on_session_tab() {
            self.shell_menu = None;
            self.detached_menu = None;
            self.discover_menu = None;
            self.session_menu = Some(SessionMenu::default());
        }
    }

    /// Load one harness catalog, refreshing the bounded Codex title index
    /// alongside a Codex load so the summary and presentation titles stay
    /// current with the index.
    fn load_catalog(&mut self, harness: Harness) -> (Vec<CatalogEntry>, Option<String>) {
        if harness == Harness::Codex {
            self.ws.refresh_codex_index();
        }
        let (mut entries, error) = catalog::load(&self.ws, harness);
        if harness == Harness::Codex {
            self.prepare_codex_round_counts(&mut entries);
        }
        (entries, error)
    }

    /// Populate Codex round totals from completed background counts, or queue
    /// the existing full-import counter off the UI thread for unavailable ones.
    fn prepare_codex_round_counts(&mut self, entries: &mut [CatalogEntry]) {
        for entry in entries {
            if entry.harness != Harness::Codex || entry.rounds.is_some() {
                continue;
            }
            let Some(path) = entry.path.clone() else {
                continue;
            };
            let key = super::workspace::canonical_recording_path(&path);
            let Some(fingerprint) = catalog::recording_fingerprint(&path) else {
                continue;
            };
            match self.catalog_counts.lookup(&key, fingerprint) {
                catalog::CachedRounds::Ready(Some(rounds)) => entry.rounds = Some(rounds),
                catalog::CachedRounds::Ready(None) | catalog::CachedRounds::Pending => {}
                catalog::CachedRounds::Missing => {
                    let request = self.loader.reserve_request();
                    self.loader.submit_catalog_count(request, path, fingerprint);
                    self.catalog_counts.mark_pending(key, fingerprint);
                }
            }
        }
    }

    /// Apply one completed background round count. Results for recordings
    /// that changed since the count started are discarded; completed counts
    /// are cached across popup lifetimes and update any open Discover row.
    pub(super) fn apply_catalog_count(
        &mut self,
        path: &Path,
        fingerprint: catalog::RecordingFingerprint,
        rounds: Option<usize>,
    ) -> bool {
        let key = super::workspace::canonical_recording_path(path);
        if catalog::recording_fingerprint(path) != Some(fingerprint) {
            return self.catalog_counts.discard_pending(&key, fingerprint);
        }
        if !self.catalog_counts.complete(&key, fingerprint, rounds) {
            return false;
        }
        let Some(rounds) = rounds else {
            return false;
        };
        let mut changed = false;
        if let Some(menu) = &mut self.discover_menu {
            for entries in menu.cache.iter_mut().flatten() {
                for entry in entries {
                    if entry.harness == Harness::Codex
                        && entry.rounds.is_none()
                        && entry.path.as_deref().is_some_and(|entry_path| {
                            super::workspace::canonical_recording_path(entry_path) == key
                        })
                    {
                        entry.rounds = Some(rounds);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Open the harness-aware Discover popup from a Session tab's menu. The
    /// selected harness catalog is loaded here and nowhere earlier.
    pub(super) fn open_discover_menu(&mut self) -> bool {
        if self.tab_menu.is_none() || !self.tab_menu_on_session_tab() {
            return false;
        }
        let target_pane = self.tab_menu.map(|(pane, _)| pane);
        let target_tab = self.tab_menu_tab;
        self.tab_menu = None;
        self.tab_menu_tab = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.note_menu = None;
        let mut menu = DiscoverMenu::default();
        menu.target_pane = target_pane;
        menu.target_tab = target_tab;
        let harness = menu.harness;
        let (entries, error) = self.load_catalog(harness);
        menu.set_cache(harness, entries, error);
        menu.refilter();
        self.discover_menu = Some(menu);
        self.hits = HitRects::default();
        true
    }

    /// Cycle the Discover harness tabs in the given direction.
    pub(super) fn cycle_discover_harness(&mut self, reverse: bool) -> bool {
        let Some(harness) = self.discover_menu.as_ref().map(|menu| menu.harness) else {
            return false;
        };
        let all = Harness::ALL;
        let index = all.iter().position(|item| *item == harness).unwrap_or(0);
        let next = if reverse {
            all[(index + all.len() - 1) % all.len()]
        } else {
            all[(index + 1) % all.len()]
        };
        self.select_discover_harness(next)
    }

    /// Select a harness tab, loading its catalog only if it is not cached yet.
    pub(super) fn select_discover_harness(&mut self, harness: Harness) -> bool {
        let Some(menu) = &mut self.discover_menu else {
            return false;
        };
        if menu.harness == harness {
            return true;
        }
        menu.harness = harness;
        menu.selected = 0;
        if menu.cache[harness.index()].is_none() {
            let (entries, error) = self.load_catalog(harness);
            if let Some(menu) = &mut self.discover_menu {
                menu.set_cache(harness, entries, error);
            }
        }
        if let Some(menu) = &mut self.discover_menu {
            menu.refilter();
        }
        true
    }

    /// Explicit refresh: reload the selected harness catalog from disk and
    /// retained records, replacing its cache.
    pub(super) fn refresh_discover_menu(&mut self) -> bool {
        let Some(harness) = self.discover_menu.as_ref().map(|menu| menu.harness) else {
            return false;
        };
        let (entries, error) = self.load_catalog(harness);
        if let Some(menu) = &mut self.discover_menu {
            menu.set_cache(harness, entries, error);
            menu.refilter();
        }
        true
    }

    /// Perform an action on the filtered Discover entry at `index`.
    pub(super) fn choose_discover(&mut self, index: usize, action: DiscoverAction) -> bool {
        let Some(entry) = self
            .discover_menu
            .as_ref()
            .and_then(|menu| menu.visible_entries().nth(index))
            .cloned()
        else {
            return false;
        };
        match action {
            DiscoverAction::Inspect => self.inspect_catalog_entry(&entry),
            DiscoverAction::Follow => self.follow_catalog_entry(&entry),
            DiscoverAction::Remove => self.remove_discover_visible(&[index]),
        }
    }

    /// Remove one or more visible Discover rows, including their session data.
    pub(super) fn remove_discover_visible(&mut self, positions: &[usize]) -> bool {
        let Some(menu) = &self.discover_menu else {
            return false;
        };
        let selected: Vec<CatalogEntry> = menu
            .visible_entries()
            .enumerate()
            .filter(|(index, _)| positions.contains(index))
            .map(|(_, entry)| entry.clone())
            .collect();
        if selected.is_empty() {
            return false;
        }
        let mut changed = false;
        for entry in &selected {
            changed |= self.remove_catalog_entry(entry);
        }
        if changed {
            if let Some(menu) = &mut self.discover_menu {
                menu.marked.clear();
                menu.range_anchor = None;
                menu.selected = menu.selected.min(menu.matches.len().saturating_sub(1));
            }
        }
        changed
    }

    /// Remove all rows selected by Shift+Up/Down, or the cursor row when no
    /// multi-selection is active.
    pub(super) fn remove_discover_selected(&mut self) -> bool {
        let Some(menu) = &self.discover_menu else {
            return false;
        };
        let positions: Vec<usize> = if menu.marked.is_empty() {
            vec![menu.selected]
        } else {
            menu.marked.iter().copied().collect()
        };
        self.remove_discover_visible(&positions)
    }

    fn remove_catalog_entry(&mut self, entry: &CatalogEntry) -> bool {
        let mut removed = false;
        if let Some(session) = entry.session {
            removed |= self.remove_session_record(session);
        }
        if let Some(path) = &entry.path {
            match remove_catalog_recording(entry.harness, path) {
                Ok(()) => {
                    self.catalog_counts
                        .forget(&super::workspace::canonical_recording_path(path));
                    removed = true;
                }
                Err(error) => {
                    self.set_discover_error(format!("Delete failed: {error}"));
                    return removed;
                }
            }
        }
        if !removed {
            return false;
        }
        let harness = self
            .discover_menu
            .as_ref()
            .map_or(entry.harness, |menu| menu.harness);
        if let Some(menu) = &mut self.discover_menu {
            if let Some(slot) = menu.cache[harness.index()].as_mut() {
                slot.retain(|cached| cached != entry);
            }
            menu.error_clear();
            menu.refilter();
        }
        true
    }

    fn inspect_catalog_entry(&mut self, entry: &CatalogEntry) -> bool {
        let session = if let Some(session) = entry.session {
            let loading = self
                .ws
                .get(session)
                .is_some_and(|record| record.loading().is_some());
            if loading {
                let path = entry.path.clone().or_else(|| {
                    self.ws
                        .get(session)
                        .and_then(|record| record.recording_path())
                        .map(Path::to_path_buf)
                });
                let Some(path) = path else {
                    self.set_discover_error("No recording available to inspect");
                    return false;
                };
                match self.inspect_recording_snapshot(entry.harness.adapter(), &path) {
                    Ok(session) => session,
                    Err(error) => {
                        self.set_discover_error(error);
                        return false;
                    }
                }
            } else {
                session
            }
        } else {
            let Some(path) = entry.path.as_deref() else {
                self.set_discover_error("No recording available to inspect");
                return false;
            };
            match self.inspect_recording_snapshot(entry.harness.adapter(), path) {
                Ok(session) => session,
                Err(error) => {
                    self.set_discover_error(error);
                    return false;
                }
            }
        };
        self.finish_discover_selection(session);
        true
    }

    fn follow_catalog_entry(&mut self, entry: &CatalogEntry) -> bool {
        if entry.session.is_some_and(|session| {
            self.ws
                .get(session)
                .and_then(SessionRecord::loading)
                .is_some_and(|loading| loading.is_active())
        }) {
            self.set_discover_error("Session is still loading");
            return false;
        }
        let Some(path) = entry.path.clone() else {
            self.set_discover_error("No recording path available to follow");
            return false;
        };
        let adapter = entry.harness.adapter();
        let session = if let Some(session) = entry.session {
            let already_live = self
                .ws
                .get(session)
                .is_some_and(|record| record.live().is_some());
            if already_live {
                self.sync_session(session);
                session
            } else {
                match self.ws.follow_existing_live(session, path, adapter) {
                    Ok(changed) => {
                        if changed {
                            self.sync_session(session);
                        }
                        session
                    }
                    Err(error) => {
                        self.set_discover_error(error);
                        return false;
                    }
                }
            }
        } else {
            match self.follow_recording(adapter, &path) {
                Ok(session) => session,
                Err(error) => {
                    self.set_discover_error(error);
                    return false;
                }
            }
        };
        self.finish_discover_selection(session);
        true
    }

    fn set_discover_error(&mut self, error: impl Into<String>) {
        let error = error.into();
        if let Some(menu) = &mut self.discover_menu {
            menu.errors[menu.harness.index()] = Some(error);
        }
    }

    fn finish_discover_selection(&mut self, session: SessionId) {
        let menu = self.discover_menu.take();
        let pane = menu.as_ref().and_then(|menu| menu.target_pane);
        let tab = menu.as_ref().and_then(|menu| menu.target_tab);
        self.tab_menu = None;
        self.tab_menu_tab = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        if let Some(pane) = pane {
            self.win.layout.set_focus(pane);
            self.bind_pane_session(pane, session, tab);
            if let Some(tab) = tab {
                self.activate_tab(pane, tab);
            }
            let target = tab
                .and_then(|tab| self.win.tab_strip(pane)?.tab(tab))
                .and_then(|tab| match tab.kind() {
                    TabKind::Session(view) => Some(view),
                    _ => None,
                })
                .or_else(|| self.pane_session_view(pane));
            if let Some(view) = target {
                if self.win.views.get(view).session == Some(session) {
                    self.win.views.get_mut(view).automatic = false;
                }
            }
        } else if let Some(view) = self.default_view_id() {
            self.bind_session_view(view, session);
        }
        self.select_playback_target(session);
        self.hits = HitRects::default();
    }

    /// Start or reuse background preparation of one selected recording. The
    /// stable loading record exists immediately; parsing and projection happen
    /// on a worker and installation is atomic when the result poll arrives.
    pub(in crate::app) fn inspect_recording_snapshot(
        &mut self,
        adapter: &'static str,
        path: &Path,
    ) -> Result<SessionId, String> {
        let key = super::workspace::canonical_recording_path(path);
        if let Some(id) = self.ws.session_for_recording_key(&key) {
            let Some(loading) = self.ws.get(id).and_then(SessionRecord::loading) else {
                self.sync_session(id);
                return Ok(id);
            };
            if loading.is_active() {
                return Ok(id);
            }
            let request = self.loader.reserve_request();
            if !self
                .ws
                .restart_loading(id, adapter, path.to_path_buf(), key, request)
            {
                return Err("session record is unavailable".into());
            }
            self.loader
                .submit(request, id, adapter.to_owned(), path.to_path_buf());
            self.sync_session(id);
            return Ok(id);
        }
        let request = self.loader.reserve_request();
        let (id, placeholders) = self
            .ws
            .insert_loading(adapter, path.to_path_buf(), key, request);
        self.adopt_placeholders(&placeholders, id);
        self.adopt_empty_session_views(id);
        self.sync_session(id);
        self.loader
            .submit(request, id, adapter.to_owned(), path.to_path_buf());
        Ok(id)
    }

    /// Explicitly follow one selected recording live without a terminal or new
    /// question. An existing snapshot record for the same canonical path is
    /// upgraded in place; a live record is reused.
    fn follow_recording(
        &mut self,
        adapter: &'static str,
        path: &Path,
    ) -> Result<SessionId, String> {
        if let Some(id) = self.ws.session_for_recording(path) {
            if self
                .ws
                .follow_existing_live(id, path.to_path_buf(), adapter)?
            {
                self.sync_session(id);
            }
            return Ok(id);
        }
        match self.ws.register_live(None, adapter, path.to_path_buf()) {
            super::workspace::RegisterOutcome::Registered { id, placeholders } => {
                self.adopt_placeholders(&placeholders, id);
                self.adopt_empty_session_views(id);
                self.sync_session(id);
                Ok(id)
            }
            super::workspace::RegisterOutcome::Duplicate => {
                let id = self
                    .ws
                    .session_for_recording(path)
                    .ok_or_else(|| "recording is already registered".to_owned())?;
                if self
                    .ws
                    .follow_existing_live(id, path.to_path_buf(), adapter)?
                {
                    self.sync_session(id);
                }
                Ok(id)
            }
            super::workspace::RegisterOutcome::Failed { message } => Err(message),
        }
    }

    /// Bind the selected active session to the tab menu's Session view, or
    /// remove the selected record when `remove` is true.
    pub(super) fn choose_session(&mut self, index: usize, remove: bool) {
        let entries = self.active_session_entries();
        let session = entries.get(index).map(|entry| entry.id);
        let pane = self.tab_menu.map(|(pane, _)| pane);
        let tab = self.tab_menu_tab.take();
        self.tab_menu = None;
        self.shell_menu = None;
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        let Some(session) = session else {
            return;
        };
        if let Some(pane) = pane {
            self.win.layout.set_focus(pane);
        }
        if remove {
            self.remove_session_record(session);
        } else {
            if let Some(pane) = pane {
                self.bind_pane_session(pane, session, tab);
                if let Some(tab) = tab {
                    self.activate_tab(pane, tab);
                }
            } else if let Some(view) = self.default_view_id() {
                self.bind_session_view(view, session);
            }
            // Selecting a recorded session through the picker makes it the
            // active playback target; other selections leave playback alone.
            self.select_playback_target(session);
        }
        self.hits = HitRects::default();
    }

    /// Make a recorded session the active playback transport. Selecting a
    /// non-recorded session does nothing; switching pauses the previous
    /// transport without resetting its position.
    pub(crate) fn select_playback_target(&mut self, session: SessionId) -> bool {
        if !self.ws.switch_playback(session) {
            return false;
        }
        self.timeline_drag = None;
        self.playback_frame = None;
        true
    }

    /// Change one view's session binding. Only that view's inspection state is
    /// reset, using the established replacement reset; its mode and brick sizes
    /// stay, and no other view is touched. A deliberate rebind makes the view
    /// manual so it survives the newly bound session's completion.
    pub(crate) fn bind_session_view(&mut self, view_id: SessionViewId, session: SessionId) -> bool {
        if self.ws.get(session).is_none() {
            return false;
        }
        if self.win.views.get(view_id).session == Some(session) {
            return true;
        }
        let follow = self.win.views.get(view_id).follow;
        let view = self.win.views.get_mut(view_id);
        view.session = Some(session);
        view.automatic = false;
        view.reset_for_replacement(follow);
        self.sync_session(session);
        self.reconcile_loading_consumers();
        self.hits.blocks.clear();
        true
    }

    fn bind_pane_session(
        &mut self,
        pane: crate::bsp::PaneId,
        session: SessionId,
        tab: Option<TabId>,
    ) -> bool {
        let target = tab
            .and_then(|tab| self.win.tab_strip(pane)?.tab(tab))
            .and_then(|tab| match tab.kind() {
                TabKind::Session(view) => Some(view),
                _ => None,
            })
            .or_else(|| self.pane_session_view(pane));
        if let Some(view) = target {
            return self.bind_session_view(view, session);
        }
        self.ensure_strip(pane);
        let view = self.allocate_session_view(session);
        let tab_id = self.win.allocate_tab_id();
        let Some(strip) = self.win.tab_strip_mut(pane) else {
            return false;
        };
        super::tabs::insert_tab_canonical(strip, Tab::session(tab_id, view, 0));
        self.activate_tab(pane, tab_id);
        true
    }

    /// Stop following a live recording while retaining its snapshot and
    /// History entry. The record becomes disconnected without claiming the
    /// recording's session ended; automatic tabs retire through the existing
    /// terminal-lifecycle pruning.
    pub(crate) fn stop_following_session(&mut self, session: SessionId) -> bool {
        let stopped = self.ws.stop_following(session);
        if stopped {
            self.prune_terminal_automatic_tabs();
            self.hits = HitRects::default();
        }
        stopped
    }

    /// Stop following the selected active-session entry. Retained history
    /// entries and already disconnected records are left alone.
    pub(super) fn stop_following_selected(&mut self, index: usize) {
        if self.discover_menu.is_some() {
            return;
        }
        let entries = self.active_session_entries();
        let Some(session) = entries.get(index).map(|entry| entry.id) else {
            return;
        };
        self.stop_following_session(session);
    }

    /// Explicitly remove one session record. Associated terminals stay alive;
    /// views naming the removed identity stay unresolved, while Detail/Answer
    /// state, search results and selections associated with the released
    /// resource are discarded so stale content is never reachable through them.
    pub(crate) fn remove_session_record(&mut self, session: SessionId) -> bool {
        let loading = self.ws.get(session).and_then(SessionRecord::loading);
        if let Some(loading) = loading {
            self.loader.cancel(loading.request);
        }
        let existed = self.ws.get(session).is_some();
        if existed {
            self.purge_session_dependents(session);
        }
        let was_playback = self.ws.playback_id() == Some(session);
        let removed = self.ws.remove_session(session, self.mode);
        if removed {
            if was_playback {
                self.timeline_drag = None;
                self.playback_frame = None;
            }
            self.hits = HitRects::default();
        }
        removed
    }

    /// Discard every cached Detail/Answer document, Flow viewport, search
    /// result and text selection associated with a released session.
    pub(crate) fn purge_session_dependents(&mut self, session: SessionId) {
        let panes: Vec<crate::bsp::PaneId> = self
            .win
            .layout
            .panes(Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        let mut affected_panes = Vec::new();
        let mut affected_details = Vec::new();
        for pane in panes {
            let Some(tab) = self.detail_tab_id(pane) else {
                continue;
            };
            let detail = self.win.details.get(&tab);
            let names_session = detail.is_some_and(|detail| {
                detail
                    .pinned
                    .as_ref()
                    .is_some_and(|target| target.session == session)
                    || detail
                        .viewport
                        .event
                        .as_ref()
                        .is_some_and(|target| target.session == session)
                    || detail
                        .flow
                        .wall_selection_seen
                        .as_ref()
                        .and_then(|seen| seen.as_ref())
                        .is_some_and(|target| target.session == session)
            });
            if names_session || self.detail_session(pane) == Some(session) {
                affected_panes.push(pane);
                affected_details.push(tab);
            }
            if let Some(answer_tab) = self.answer_tab_id(pane) {
                let answer_names = self
                    .win
                    .answers
                    .get(&answer_tab)
                    .and_then(|viewport| viewport.event.as_ref())
                    .is_some_and(|target| target.session == session)
                    || self.answer_session() == Some(session);
                if answer_names {
                    self.win.answers.remove(&answer_tab);
                }
            }
        }
        for tab in affected_details {
            if let Some(detail) = self.win.details.get_mut(&tab) {
                *detail = DetailView::default();
            }
        }
        if self
            .detail_scroll_drag
            .is_some_and(|(pane, _)| affected_panes.contains(&pane))
        {
            self.detail_scroll_drag = None;
        }
        if self.selection.as_ref().is_some_and(|selection| {
            selection
                .detail_parts()
                .is_some_and(|(key, _, _)| key.session == session)
                || (selection.area.kind == pane::Kind::Detail
                    && affected_panes.contains(&selection.area.pane))
        }) {
            self.clear_text_selection();
        }
        if self
            .session_search
            .as_ref()
            .is_some_and(|search| search.session == session)
        {
            self.session_search = None;
        }
        self.closed_searches.remove(&session);
    }
}

/// Remove the recording data backing one Discover row. GEV session directories
/// are removed with their sidecars; Codex rollouts are individual files. Links
/// and unexpected shapes are rejected instead of followed.
fn remove_catalog_recording(harness: Harness, path: &Path) -> std::io::Result<()> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(std::io::Error::other("recording is not a regular file"));
    }
    match harness {
        Harness::Codex => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
        Harness::Gev => {
            if path.file_name() != Some(std::ffi::OsStr::new("events.jsonl")) {
                return std::fs::remove_file(path);
            }
            let Some(parent) = path.parent() else {
                return Err(std::io::Error::other("recording has no session directory"));
            };
            let parent_metadata = parent.symlink_metadata()?;
            if parent_metadata.file_type().is_symlink() || !parent_metadata.is_dir() {
                return Err(std::io::Error::other("session directory is unavailable"));
            }
            std::fs::remove_dir_all(parent)
        }
    }
}
