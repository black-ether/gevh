//! Detail and Answer inspection, keyed by stable tab identity.
//!
//! Stored targets are session-qualified and resolve only in their own session;
//! a missing session or target stays unavailable instead of falling back. An
//! unpinned Detail follows the Session view the user last reached (its mode
//! and selection), Live follows the source session's live target, and a pin
//! holds its exact target. Live and Pin are mutually exclusive per pane.
//! Detail/Answer viewport state belongs to its tab and is discarded when that
//! tab closes; layout replacement and demo restart clear pins, recording
//! restart retains them while waiting for evidence, and replacing a
//! placeholder clears only pins qualified to the retired placeholder.

use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DetailId {
    Demo(u64),
    Imported(String),
    Input {
        round: String,
        source: crate::context::Source,
    },
    /// Explicit supplementary collection for evidence without round ownership.
    Supplementary,
}

/// An activity or input reference together with the session it names.
///
/// Stored references — Detail pins, viewports, selections, anchors and saved
/// positions — carry the session identity so resolution checks the session first
/// and never falls back to the workspace's default inspection session.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetailTarget {
    pub(crate) session: SessionId,
    pub(crate) id: DetailId,
}

impl DetailTarget {
    pub(crate) fn new(session: SessionId, id: DetailId) -> Self {
        Self { session, id }
    }
}

#[derive(Default)]
pub(crate) struct TextViewport {
    pub(crate) metadata: bool,
    content_scroll: u16,
    section_expansion: BTreeMap<String, bool>,
    focused_section: Option<String>,
    reveal_focused_section: bool,
    pub(super) event: Option<DetailTarget>,
    pub(super) scroll: u16,
    pub(super) page: u16,
    pub(super) max_scroll: u16,
}

impl TextViewport {
    pub(crate) fn show(&mut self, event: Option<DetailTarget>) {
        if self.event != event {
            *self = Self {
                event,
                ..Self::default()
            };
        }
    }

    pub(crate) fn fit(&mut self, page: u16, max_scroll: usize) -> u16 {
        self.page = page;
        self.max_scroll = max_scroll.min(usize::from(u16::MAX)) as u16;
        self.scroll = self.scroll.min(self.max_scroll);
        self.scroll
    }

    pub(super) fn scroll_by(&mut self, rows: i16) {
        self.scroll = self.scroll.saturating_add_signed(rows).min(self.max_scroll);
    }

    pub(super) fn handle_scroll_key(&mut self, code: KeyCode) -> bool {
        self.scroll = match code {
            KeyCode::Char('j') => self.scroll.saturating_add(1),
            KeyCode::Char('k') => self.scroll.saturating_sub(1),
            KeyCode::PageUp => self.scroll.saturating_sub(self.page),
            KeyCode::PageDown => self.scroll.saturating_add(self.page),
            KeyCode::Home => 0,
            KeyCode::End => self.max_scroll,
            _ => return false,
        }
        .min(self.max_scroll);
        true
    }

    pub(crate) fn section_expansion(&self) -> &BTreeMap<String, bool> {
        &self.section_expansion
    }

    pub(crate) fn focused_section(&self) -> Option<&str> {
        self.focused_section.as_deref()
    }

    pub(crate) fn reveal_section(&mut self, span: Option<(usize, usize)>, viewport: usize) -> u16 {
        if self.reveal_focused_section {
            self.reveal_focused_section = false;
            if let Some((start, height)) = span {
                let max_scroll = usize::from(self.max_scroll);
                let current = usize::from(self.scroll);
                if start < current {
                    self.scroll = start.min(max_scroll) as u16;
                } else if start.saturating_add(height) > current.saturating_add(viewport) {
                    let desired = start.saturating_add(height).saturating_sub(viewport);
                    self.scroll = desired.min(max_scroll) as u16;
                }
            }
        }
        self.scroll
    }

    fn section_expanded(&self, key: &str, default_collapsed: bool) -> bool {
        self.section_expansion
            .get(key)
            .copied()
            .unwrap_or(!default_collapsed)
    }

    fn set_section_expanded(&mut self, key: &str, default_collapsed: bool, expanded: bool) {
        if expanded == !default_collapsed {
            self.section_expansion.remove(key);
        } else {
            self.section_expansion.insert(key.to_owned(), expanded);
        }
    }
}

#[derive(Default)]
pub(crate) struct DetailView {
    pub(crate) live: bool,
    pub(crate) pinned: Option<DetailTarget>,
    pub(crate) viewport: TextViewport,
}

fn detail_copy_status_label(view: &crate::session::semantic::SemanticActivity<'_>) -> &'static str {
    use crate::data::Status;
    use crate::session::semantic::Content;
    let status = Status::from(view.status);
    match (&view.content, status) {
        (Content::Message(_), Status::Unknown) => "recorded",
        (Content::Model(model), Status::Unknown) if model.response_recorded => "Response recorded",
        (Content::Tool(tool), Status::Unknown) if !tool.results.is_empty() => "Result recorded",
        _ => match status {
            Status::Running => "running",
            Status::Completed => "done",
            Status::Unknown => "unknown",
            Status::Incomplete => "incomplete",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
        },
    }
}

fn detail_copy_progress(
    record: &SessionRecord,
    snapshot: &crate::session::Session,
    view: &crate::session::semantic::SemanticActivity<'_>,
    position: usize,
    count: usize,
) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    if let Some(live) = record.live() {
        return vec![format!(
            "Observed · {position}/{count} · {}s elapsed",
            live.seconds
        )];
    }
    let Some(activity) = snapshot.resolve(view.id) else {
        return Vec::new();
    };
    crate::execution::session_progress(record.playback(), activity, position, count, u16::MAX)
}

fn detail_copy_summary(
    record: &SessionRecord,
    snapshot: &crate::session::Session,
    view: &crate::session::semantic::SemanticActivity<'_>,
    number: &str,
    state: &str,
    in_context: bool,
    include_timing_rows: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    let command_view = record
        .projection()
        .wall
        .action(view.id)
        .and_then(|action| snapshot.semantic_activity(&action.command));
    let display = command_view.as_ref().unwrap_or(view);
    let mut header = format!(
        "{number}{}  {state}",
        crate::execution::title_for(snapshot, display)
    );
    let timing = crate::execution::timing(display, in_context);
    if !timing.is_empty() {
        header.push_str("  ");
        header.push_str(&timing);
    }
    lines.push(header);
    if include_timing_rows {
        lines.extend(crate::execution::execution_timing(display));
    }
    let position = record
        .projection()
        .brick_slot(view.id)
        .map_or(0, |index| index + 1);
    let count = record.projection().wall_ids.len();
    lines.extend(detail_copy_progress(
        record, snapshot, view, position, count,
    ));
    lines
}

impl App {
    /// The open Detail tab of a pane, if any. Inspection state is keyed by this
    /// stable tab identity, so closing the tab discards it and reopening creates
    /// a fresh tab and a fresh state.
    pub(crate) fn detail_tab_id(&self, pane: crate::bsp::PaneId) -> Option<TabId> {
        self.win
            .tab_strip(pane)?
            .tabs()
            .iter()
            .find(|tab| tab.kind() == TabKind::Detail)
            .map(|tab| tab.id())
    }

    fn ensure_detail_tab(&mut self, pane: crate::bsp::PaneId) -> TabId {
        self.ensure_content_tab(pane, TabKind::Detail)
    }

    fn ensure_answer_tab(&mut self, pane: crate::bsp::PaneId) -> TabId {
        self.ensure_content_tab(pane, TabKind::Answer)
    }

    fn ensure_content_tab(&mut self, pane: crate::bsp::PaneId, kind: TabKind) -> TabId {
        self.ensure_strip(pane);
        if let Some(id) = self.win.tab_strip(pane).and_then(|strip| {
            strip
                .tabs()
                .iter()
                .find(|tab| tab.kind() == kind)
                .map(|tab| tab.id())
        }) {
            return id;
        }
        let id = self.win.allocate_tab_id();
        let tab = Tab::new(id, kind);
        if let Some(strip) = self.win.tab_strip_mut(pane) {
            super::tabs::insert_tab_canonical(strip, tab);
        }
        id
    }

    /// The Detail inspection state of a pane's open Detail tab.
    pub(crate) fn detail_view(&self, pane: crate::bsp::PaneId) -> Option<&DetailView> {
        let tab = self.detail_tab_id(pane)?;
        self.win.details.get(&tab)
    }

    /// The Detail inspection state of a pane's Detail tab, creating the tab and
    /// state when the caller is about to prepare it.
    pub(crate) fn detail_view_mut(&mut self, pane: crate::bsp::PaneId) -> &mut DetailView {
        let tab = self.ensure_detail_tab(pane);
        self.win.details.entry(tab).or_default()
    }

    // Detail indices refer to demo events or Execution activities, even when
    // following an input. An input's owner is its model, never a similar tile.
    //
    // An unpinned Detail reads the Session view input last reached, so two Details
    // show the wall the user was just working in instead of an ambiguous global
    // selection. Pinned and Live are unchanged.
    pub(crate) fn detail_event_index(&self, pane: crate::bsp::PaneId) -> Option<usize> {
        let view = self.win.views.get(self.default_view_id()?);
        if self
            .detail_view(pane)
            .is_none_or(|v| !v.live && v.pinned.is_none())
            && view.mode == WallMode::Round
        {
            self.ws.get(view.session?)?;
            if let Some(index) = view.sel.filter(|&i| i < self.slots(view)) {
                return Some(index);
            }
        }
        let target = self.detail_id(pane)?;
        self.target_event_index(&target)
    }

    /// Resolve a qualified target to its index in the named session's own
    /// projection. The session is resolved first; a missing session never falls
    /// back to the workspace's default inspection session.
    pub(crate) fn target_event_index(&self, target: &DetailTarget) -> Option<usize> {
        let record = self.ws.get(target.session)?;
        match &target.id {
            DetailId::Demo(id) => record.events().iter().position(|e| e.id == *id),
            DetailId::Imported(id) => {
                if let Some(slot) = record.projection().brick_slot(id) {
                    Some(slot)
                } else if record
                    .snapshot()
                    .is_some_and(|snapshot| snapshot.resolve(id).is_some())
                {
                    Some(0)
                } else {
                    None
                }
            }
            DetailId::Input { round, source } => {
                record.projection().context.slot(round, Some(*source))?;
                record.projection().brick_slot(round)
            }
            DetailId::Supplementary => record.snapshot().and_then(|snapshot| {
                (!crate::session::document::supplementary_activities(snapshot).is_empty())
                    .then_some(0)
            }),
        }
    }

    pub(super) fn detail_event(&self, pane: crate::bsp::PaneId) -> Option<&Event> {
        let target = self.detail_id(pane)?;
        let index = self.target_event_index(&target)?;
        self.ws.get(target.session)?.events().get(index)
    }

    /// The session whose activity an unpinned or live Detail follows: the last
    /// interacted Session view's session, falling back to the workspace's current
    /// session only when no Session view exists at all.
    pub(super) fn detail_source_session(&self) -> Option<SessionId> {
        match self.default_view_id() {
            Some(id) => self.win.views.get(id).session,
            None => self.ws.default_session_id(),
        }
    }

    /// The session a Detail pane's target belongs to, independent of whether the
    /// target is currently available. A pin names its session even when the
    /// session or activity is missing, so resolution cannot fall back.
    pub(crate) fn detail_session(&self, pane: crate::bsp::PaneId) -> Option<SessionId> {
        if let Some(detail) = self.detail_view(pane) {
            if detail.live {
                return self.detail_source_session();
            }
            if let Some(target) = &detail.pinned {
                return Some(target.session);
            }
        }
        self.detail_source_session()
    }

    pub(crate) fn detail_id(&self, pane: crate::bsp::PaneId) -> Option<DetailTarget> {
        let detail = self.detail_view(pane);
        if detail.is_some_and(|v| v.live) {
            let session = self.detail_source_session()?;
            let record = self.ws.get(session)?;
            return record
                .projection()
                .live_id
                .clone()
                .map(|id| DetailTarget::new(session, id));
        }
        if let Some(target) = detail.and_then(|v| v.pinned.as_ref()) {
            return self.resolve_target(target);
        }
        let view = self.win.views.get(self.default_view_id()?);
        let record = self.ws.get(view.session?)?;
        view.sel
            .filter(|&i| i < self.slots(view))
            .map(|i| self.slot_id(view.id(), i))
            .or_else(|| {
                if view.mode == WallMode::Round
                    && record.snapshot().is_some_and(|snapshot| {
                        !crate::session::document::supplementary_activities(snapshot).is_empty()
                    })
                {
                    Some(DetailTarget::new(view.session?, DetailId::Supplementary))
                } else {
                    None
                }
            })
    }

    /// Whether a stored target still names an available activity in its own
    /// session. Uses the same projection lookup as every other target so a
    /// pinned input follows the same availability rule; a recording's
    /// unrevealed playback target stays unresolved and waits. A missing session
    /// is unresolved, never redirected.
    fn resolve_target(&self, target: &DetailTarget) -> Option<DetailTarget> {
        self.target_event_index(target)?;
        Some(target.clone())
    }

    pub(crate) fn detail_input(
        &self,
        pane: crate::bsp::PaneId,
    ) -> Option<crate::context::Input<'_>> {
        let target = self.detail_id(pane)?;
        let DetailId::Input { round, source } = &target.id else {
            return None;
        };
        let record = self.ws.get(target.session)?;
        let context = &record.projection().context;
        context.input(record.snapshot()?, context.slot(round, Some(*source))?)
    }

    pub(crate) fn prepare_detail(&mut self, pane: crate::bsp::PaneId) -> &mut DetailView {
        let mut event = self.detail_id(pane);
        if event.is_none() {
            // A pin whose event disappeared becomes a Follow view, unless its own
            // session is a recording that may still reveal the pinned activity or
            // its session record was explicitly removed (then it stays pinned and
            // shows an unavailable state instead of resolving elsewhere).
            let retain_pin = self
                .detail_view(pane)
                .and_then(|view| view.pinned.as_ref())
                .is_some_and(|target| {
                    self.ws
                        .get(target.session)
                        .is_none_or(|record| record.playback().is_some())
                });
            if !retain_pin {
                if let Some(tab) = self.detail_tab_id(pane) {
                    if let Some(view) = self.win.details.get_mut(&tab) {
                        view.pinned = None;
                    }
                }
                event = self.detail_id(pane);
            }
        }
        let tab = self.ensure_detail_tab(pane);
        let view = self.win.details.entry(tab).or_default();
        view.viewport.show(event);
        view
    }

    /// Sets the initial output offset for a headless Detail render.
    pub fn set_detail_scroll(&mut self, pane: crate::bsp::PaneId, scroll: u16) {
        self.prepare_detail(pane).viewport.scroll = scroll;
    }

    pub(super) fn toggle_metadata(&mut self, pane: crate::bsp::PaneId) {
        let view = &mut self.prepare_detail(pane).viewport;
        view.metadata = !view.metadata;
        if view.metadata {
            view.content_scroll = view.scroll;
            view.scroll = 0;
        } else {
            view.scroll = view.content_scroll;
        }
        self.detail_scroll_drag = None;
    }

    pub(crate) const METADATA_SECTION_KEY: &'static str = "Metadata\u{1f}1";

    pub(crate) fn metadata_section_visible(&self) -> bool {
        self.detail_settings.state(SectionKind::Metadata) != SectionState::Hide
    }

    /// Whether the Metadata section is currently expanded in this pane,
    /// including an explicit original-evidence view or temporary disclosure.
    pub(crate) fn metadata_section_expanded(&self, pane: crate::bsp::PaneId) -> bool {
        let Some(view) = self.detail_view(pane) else {
            return false;
        };
        if view.viewport.metadata {
            return true;
        }
        if !self.metadata_section_visible() {
            return false;
        }
        let state = self.detail_settings.state(SectionKind::Metadata);
        let default_expanded = state == SectionState::Open;
        view.viewport
            .section_expansion()
            .get(Self::METADATA_SECTION_KEY)
            .copied()
            .unwrap_or(default_expanded)
    }

    /// The interactive disclosure sections of the grouped Detail currently shown
    /// in this pane, with their default collapsed state.
    fn detail_sections(&self, pane: crate::bsp::PaneId) -> Vec<(String, bool)> {
        if self
            .detail_view(pane)
            .is_none_or(|view| view.viewport.metadata)
        {
            return Vec::new();
        }
        let Some(target) = self.detail_id(pane) else {
            return Vec::new();
        };
        let Some(record) = self.ws.get(target.session) else {
            return Vec::new();
        };
        let Some(snapshot) = record.snapshot() else {
            return Vec::new();
        };
        let mut sections = Vec::new();
        if matches!(target.id, DetailId::Supplementary) {
            let mut document = crate::session::document::supplementary(snapshot);
            document.apply_detail_settings(&self.detail_settings, &BTreeMap::new());
            sections.extend(
                document
                    .blocks
                    .iter()
                    .filter_map(|block| match &block.kind {
                        crate::session::document::BlockKind::Section(_) => {
                            Some((block.section_key.clone(), block.collapsed))
                        }
                        _ => None,
                    }),
            );
        } else if let DetailId::Imported(id) = &target.id {
            if snapshot.resolve(id).is_none() {
                return Vec::new();
            }
            let in_context = self.detail_mode().is_context();
            let mut document = if !in_context && snapshot.access().round(id).is_some() {
                crate::session::document::round(snapshot, &snapshot.access().round(id).unwrap())
            } else if let Some(action) = record.projection().wall.action(id) {
                crate::session::document::action(snapshot, action)
            } else if let Some(group) = record.projection().group(id) {
                crate::session::document::inference(snapshot, group)
            } else {
                let Some(view) = snapshot.semantic_activity(id) else {
                    return Vec::new();
                };
                crate::session::document::content(snapshot, &view)
            };
            document.apply_detail_settings(&self.detail_settings, &BTreeMap::new());
            sections.extend(
                document
                    .blocks
                    .iter()
                    .filter_map(|block| match &block.kind {
                        crate::session::document::BlockKind::Section(_) => {
                            Some((block.section_key.clone(), block.collapsed))
                        }
                        _ => None,
                    }),
            );
        }
        if self.metadata_section_visible() {
            sections.push((
                Self::METADATA_SECTION_KEY.to_owned(),
                self.detail_settings.state(SectionKind::Metadata) == SectionState::Fold,
            ));
        }
        sections
    }

    pub(super) fn cycle_detail_section(&mut self, pane: crate::bsp::PaneId, backward: bool) {
        let sections = self.detail_sections(pane);
        if sections.is_empty() {
            return;
        }
        let current = self
            .detail_view(pane)
            .and_then(|view| view.viewport.focused_section())
            .and_then(|key| sections.iter().position(|(section, _)| section == key));
        let next = match (current, backward) {
            (Some(index), false) => (index + 1) % sections.len(),
            (Some(index), true) => (index + sections.len() - 1) % sections.len(),
            (None, false) => 0,
            (None, true) => sections.len() - 1,
        };
        let key = sections[next].0.clone();
        let viewport = &mut self.detail_view_mut(pane).viewport;
        viewport.focused_section = Some(key);
        viewport.reveal_focused_section = true;
    }

    pub(super) fn toggle_focused_detail_section(&mut self, pane: crate::bsp::PaneId) {
        let sections = self.detail_sections(pane);
        if sections.is_empty() {
            return;
        }
        let focused = self
            .detail_view(pane)
            .and_then(|view| view.viewport.focused_section())
            .map(str::to_owned)
            .filter(|key| sections.iter().any(|(section, _)| section == key))
            .unwrap_or_else(|| sections[0].0.clone());
        let default_collapsed = sections
            .iter()
            .find(|(key, _)| *key == focused)
            .is_none_or(|(_, collapsed)| *collapsed);
        let viewport = &mut self.detail_view_mut(pane).viewport;
        let expanded = viewport.section_expanded(&focused, default_collapsed);
        viewport.set_section_expanded(&focused, default_collapsed, !expanded);
        viewport.focused_section = Some(focused);
        viewport.reveal_focused_section = true;
    }

    pub(super) fn set_focused_detail_section(&mut self, pane: crate::bsp::PaneId, expanded: bool) {
        let sections = self.detail_sections(pane);
        let Some(focused) = self
            .detail_view(pane)
            .and_then(|view| view.viewport.focused_section())
            .map(str::to_owned)
            .filter(|key| sections.iter().any(|(section, _)| section == key))
        else {
            return;
        };
        let default_collapsed = sections
            .iter()
            .find(|(key, _)| *key == focused)
            .is_none_or(|(_, collapsed)| *collapsed);
        let viewport = &mut self.detail_view_mut(pane).viewport;
        if viewport.section_expanded(&focused, default_collapsed) != expanded {
            viewport.set_section_expanded(&focused, default_collapsed, expanded);
        }
        viewport.reveal_focused_section = true;
    }

    pub(crate) fn toggle_detail_section(&mut self, pane: crate::bsp::PaneId, key: &str) {
        let Some(default_collapsed) = self
            .detail_sections(pane)
            .into_iter()
            .find(|(section, _)| section == key)
            .map(|(_, collapsed)| collapsed)
        else {
            return;
        };
        let viewport = &mut self.prepare_detail(pane).viewport;
        let expanded = viewport.section_expanded(key, default_collapsed);
        viewport.set_section_expanded(key, default_collapsed, !expanded);
        viewport.focused_section = Some(key.to_owned());
    }

    pub(super) fn open_imported_file(&mut self, pane: crate::bsp::PaneId) {
        let Some(target) = self.detail_id(pane) else {
            return;
        };
        let Some(record) = self.ws.get(target.session) else {
            return;
        };
        let Some(snapshot) = record.snapshot() else {
            return;
        };
        if matches!(target.id, DetailId::Supplementary) {
            return;
        }
        let Some(path) = (if let DetailId::Input { round, source } = &target.id {
            let Some(slot) = record.projection().context.slot(round, Some(*source)) else {
                return;
            };
            let Some(input) = record.projection().context.input(snapshot, slot) else {
                return;
            };
            crate::execution::target(&snapshot.semantic_input(input.model, input.item).content)
        } else if let DetailId::Imported(id) = &target.id {
            if !self.detail_mode().is_context() {
                if let Some(round) = snapshot.access().round(id) {
                    crate::execution::round_file(snapshot, round)
                } else {
                    let Some(activity) = snapshot.resolve(id) else {
                        return;
                    };
                    crate::execution::file(snapshot, activity)
                }
            } else {
                let Some(index) = self.target_event_index(&target) else {
                    return;
                };
                let id = if snapshot.resolve(id).is_some() {
                    id.as_str()
                } else {
                    match record.projection().wall_ids.get(index) {
                        Some(id) => id.as_str(),
                        None => return,
                    }
                };
                let Some(activity) = snapshot.resolve(id) else {
                    return;
                };
                crate::execution::file(snapshot, activity)
            }
        } else {
            return;
        }) else {
            return;
        };
        // Keep imported filenames out of the Windows command interpreter.
        #[cfg(windows)]
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
        #[cfg(not(windows))]
        self.open_path(&crate::ui::file_url(&path.to_string_lossy()));
    }

    /// The complete Markdown resource the Detail pane currently targets.
    ///
    /// Resolution is performed on demand from the live Detail state, never from
    /// rendered lines or scrolling. The pane's Metadata expansion state selects
    /// between its semantic body and the comprehensive serialization.
    pub(crate) fn detail_copy_markdown(&self, pane: crate::bsp::PaneId) -> Result<String, String> {
        let include_metadata = self.metadata_section_expanded(pane);
        self.detail_copy_markdown_selected(pane, include_metadata)
    }

    fn detail_copy_markdown_selected(
        &self,
        pane: crate::bsp::PaneId,
        include_metadata: bool,
    ) -> Result<String, String> {
        #[derive(Clone, Debug, PartialEq)]
        enum Resource {
            Activity {
                session: SessionId,
                id: String,
            },
            ContextRound {
                session: SessionId,
                id: String,
            },
            ContextOccurrence {
                session: SessionId,
                round: String,
                direction: crate::session::ContextDirection,
                index: usize,
            },
            Supplementary {
                session: SessionId,
            },
        }

        let section_expansion = self
            .detail_view(pane)
            .map(|view| view.viewport.section_expansion().clone())
            .unwrap_or_default();
        let target = self
            .detail_id(pane)
            .ok_or_else(|| "no selected resource".to_owned())?;
        let record = self
            .ws
            .get(target.session)
            .ok_or_else(|| "session unavailable".to_owned())?;
        let snapshot = record
            .snapshot()
            .ok_or_else(|| "session has no recorded content".to_owned())?;
        let resource = match &target.id {
            DetailId::Input { round, source } => {
                let context = &record.projection().context;
                let slot = context
                    .slot(round, Some(*source))
                    .ok_or_else(|| "selected occurrence unavailable".to_owned())?;
                let input = context
                    .input(snapshot, slot)
                    .ok_or_else(|| "selected occurrence unavailable".to_owned())?;
                Resource::ContextOccurrence {
                    session: target.session,
                    round: input.model.id.clone(),
                    direction: crate::session::ContextDirection::Input,
                    index: input.index,
                }
            }
            DetailId::Imported(id) => {
                let is_round = self.detail_mode().is_context()
                    && snapshot
                        .resolve(id)
                        .is_some_and(|activity| activity.round.is_some());
                if is_round {
                    Resource::ContextRound {
                        session: target.session,
                        id: id.clone(),
                    }
                } else {
                    Resource::Activity {
                        session: target.session,
                        id: id.clone(),
                    }
                }
            }
            DetailId::Demo(_) => return Err("demo events have no session Markdown".into()),
            DetailId::Supplementary => Resource::Supplementary {
                session: target.session,
            },
        };
        let access = self
            .ws
            .session_access(match &resource {
                Resource::Activity { session, .. }
                | Resource::ContextRound { session, .. }
                | Resource::ContextOccurrence { session, .. }
                | Resource::Supplementary { session } => *session,
            })
            .ok_or_else(|| "session unavailable".to_owned())?;
        let in_context = self.detail_mode().is_context();
        let body = match &resource {
            Resource::Activity { id, .. } => {
                if let Some(round) = (!in_context).then(|| snapshot.access().round(id)).flatten() {
                    Some(if include_metadata {
                        crate::session::round_document_activity(snapshot, round)
                    } else {
                        crate::session::round_content_with_settings(
                            snapshot,
                            round,
                            &self.detail_settings,
                            &section_expansion,
                        )
                    })
                } else if let Some(action) = (!in_context)
                    .then(|| record.projection().wall.action(id))
                    .flatten()
                {
                    if include_metadata {
                        crate::session::action_activity(snapshot, action)
                    } else {
                        crate::session::action_content_with_settings(
                            snapshot,
                            action,
                            &self.detail_settings,
                            &section_expansion,
                        )
                    }
                } else if let Some(group) = (!in_context)
                    .then(|| record.projection().group(id))
                    .flatten()
                {
                    if include_metadata {
                        crate::session::grouped_activity(snapshot, group)
                    } else {
                        crate::session::grouped_content_with_settings(
                            snapshot,
                            group,
                            &self.detail_settings,
                            &section_expansion,
                        )
                    }
                } else if include_metadata {
                    access.markdown_activity(id)
                } else {
                    let view = snapshot
                        .semantic_activity(id)
                        .ok_or_else(|| "selected activity unavailable".to_owned())?;
                    Some(crate::session::activity_content_with_settings(
                        snapshot,
                        &view,
                        &self.detail_settings,
                        &section_expansion,
                    ))
                }
                .ok_or_else(|| "selected activity unavailable".to_owned())?
            }
            Resource::ContextRound { id, .. } => if include_metadata {
                access.markdown_context_round(id)
            } else {
                access.markdown_context_round_content(id)
            }
            .ok_or_else(|| "selected round unavailable".to_owned())?,
            Resource::Supplementary { .. } => {
                if include_metadata {
                    crate::session::supplementary_document(snapshot)
                } else {
                    crate::session::supplementary_content_with_settings(
                        snapshot,
                        &self.detail_settings,
                        &section_expansion,
                    )
                }
            }
            Resource::ContextOccurrence {
                round,
                direction,
                index,
                ..
            } => if include_metadata {
                access.markdown_context_occurrence(round, *direction, *index)
            } else {
                access.markdown_context_occurrence_content(round, *direction, *index)
            }
            .ok_or_else(|| "selected occurrence unavailable".to_owned())?,
        };
        if include_metadata {
            return Ok(body);
        }
        // The default Round Detail copy is the compact semantic document itself:
        // its header already carries identity, status, duration and tokens, while
        // session playback position stays in the playback UI.
        if let Resource::Activity { id, .. } = &resource {
            if !in_context && snapshot.access().round(id).is_some() {
                return Ok(body);
            }
        }
        let summary = match &resource {
            Resource::Supplementary { .. } => vec!["Supplementary evidence".into()],
            Resource::Activity { id, .. } | Resource::ContextRound { id, .. } => {
                let view = snapshot
                    .semantic_activity(id)
                    .ok_or_else(|| "selected activity unavailable".to_owned())?;
                let position = record
                    .projection()
                    .brick_slot(id)
                    .map_or(0, |index| index + 1);
                let action_view = if in_context {
                    None
                } else {
                    record
                        .projection()
                        .wall
                        .action(id)
                        .and_then(|action| snapshot.semantic_activity(&action.command))
                };
                detail_copy_summary(
                    record,
                    snapshot,
                    &view,
                    &format!("#{position} "),
                    detail_copy_status_label(action_view.as_ref().unwrap_or(&view)),
                    in_context,
                    !in_context,
                )
            }
            Resource::ContextOccurrence {
                round,
                direction,
                index,
                ..
            } => {
                let Some(occurrence) = access.context_occurrence(round, *direction, *index) else {
                    return Err("selected occurrence unavailable".to_owned());
                };
                let view = occurrence.semantic();
                let number = format!("R{:02}·{} ", occurrence.round_number(), index + 1);
                let state = format!("{:?}", occurrence.evidence());
                detail_copy_summary(record, snapshot, &view, &number, &state, true, false)
            }
        };
        let mut out = summary.join("\n");
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&body);
        Ok(out)
    }

    /// Whether the Detail pane's current target can be copied. This checks
    /// resolution only; it never serializes during rendering.
    pub(crate) fn detail_copy_available(&self, pane: crate::bsp::PaneId) -> bool {
        let Some(target) = self.detail_id(pane) else {
            return false;
        };
        let Some(record) = self.ws.get(target.session) else {
            return false;
        };
        let Some(snapshot) = record.snapshot() else {
            return false;
        };
        match &target.id {
            DetailId::Demo(_) => false,
            DetailId::Input { round, source } => {
                let context = &record.projection().context;
                context
                    .slot(round, Some(*source))
                    .is_some_and(|slot| context.input(snapshot, slot).is_some())
            }
            DetailId::Imported(id) => {
                if self.detail_mode().is_context() {
                    snapshot
                        .resolve(id)
                        .is_some_and(|activity| activity.round.is_some())
                } else {
                    snapshot.resolve(id).is_some()
                }
            }
            DetailId::Supplementary => {
                !crate::session::document::supplementary_activities(snapshot).is_empty()
            }
        }
    }

    /// Serialize the current Detail target and queue it for clipboard delivery.
    /// Rejects unavailable targets without retaining an older queued copy.
    pub(crate) fn copy_detail_markdown(&mut self, pane: crate::bsp::PaneId) -> bool {
        self.markdown_copy = None;
        match self.detail_copy_markdown(pane) {
            Ok(markdown) => {
                self.markdown_copy = Some(markdown);
                self.feedback = Some("Copied Markdown".into());
                true
            }
            Err(reason) => {
                self.feedback = Some(format!("Copy unavailable · {reason}"));
                false
            }
        }
    }

    /// Explicit route to the full Metadata Markdown even when ordinary
    /// Metadata display is configured hidden.
    pub(crate) fn copy_detail_metadata(&mut self, pane: crate::bsp::PaneId) -> bool {
        self.markdown_copy = None;
        match self.detail_copy_markdown_selected(pane, true) {
            Ok(markdown) => {
                self.markdown_copy = Some(markdown);
                self.feedback = Some("Copied metadata".into());
                true
            }
            Err(reason) => {
                self.feedback = Some(format!("Copy unavailable · {reason}"));
                false
            }
        }
    }

    /// Copy the absolute recording source path for the inspected session.
    /// Resolution goes through the common session source interface only.
    pub(crate) fn copy_session_recording_path(&mut self, session: SessionId) -> bool {
        self.clipboard_copy = None;
        let Some(path) = self
            .ws
            .get(session)
            .and_then(|record| record.recording_path())
        else {
            self.feedback = Some("No recording path available".into());
            return false;
        };
        let absolute = std::fs::canonicalize(path)
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.to_path_buf());
        let text = absolute.to_string_lossy().into_owned();
        self.clipboard_copy = Some(text);
        self.feedback = Some("Copied recording path".into());
        true
    }

    pub(crate) fn toggle_detail_settings(&mut self, pane: crate::bsp::PaneId) {
        self.win.layout.set_focus(pane);
        if self
            .detail_settings_menu
            .as_ref()
            .is_some_and(|menu| menu.pane == pane)
        {
            self.detail_settings_menu = None;
        } else {
            self.detail_settings_menu = Some(DetailSettingsMenu {
                pane,
                selected: 0,
                scroll: 0,
            });
        }
    }

    pub(crate) fn activate_detail_setting(
        &mut self,
        pane: crate::bsp::PaneId,
        action: crate::detail_settings::DetailSettingAction,
    ) {
        use crate::detail_settings::DetailSettingAction::*;
        match action {
            ResetDefaults => self.detail_settings.reset(),
            OriginalEvidence => {
                self.toggle_metadata(pane);
                self.detail_settings_menu = None;
            }
            CopyMetadata => {
                self.copy_detail_metadata(pane);
                self.detail_settings_menu = None;
            }
            SetSection(kind, state) => {
                self.detail_settings.set_section(kind, state);
            }
            _ => {
                self.detail_settings.activate(action);
            }
        }
        self.detail_scroll_drag = None;
    }

    pub(crate) fn handle_detail_settings_key(&mut self, key: KeyEvent) -> bool {
        let Some(menu) = self.detail_settings_menu.clone() else {
            return false;
        };
        use crate::detail_settings::DetailSettingAction;
        let count = DetailSettingAction::ALL.len();
        let selected = menu.selected.min(count.saturating_sub(1));
        match key.code {
            KeyCode::Esc => {
                self.detail_settings_menu = None;
            }
            KeyCode::Up => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = selected.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = (selected + 1).min(count - 1);
                }
            }
            KeyCode::Tab => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = (selected + 1).min(count - 1);
                }
            }
            KeyCode::BackTab => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = selected.saturating_sub(1);
                }
            }
            KeyCode::PageUp => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = selected.saturating_sub(5);
                }
            }
            KeyCode::PageDown => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = (selected + 5).min(count - 1);
                }
            }
            KeyCode::Home => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = 0;
                }
            }
            KeyCode::End => {
                if let Some(menu) = self.detail_settings_menu.as_mut() {
                    menu.selected = count - 1;
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let action = DetailSettingAction::ALL[selected];
                self.activate_detail_setting(menu.pane, action);
            }
            KeyCode::Left | KeyCode::Right => {
                let forward = key.code == KeyCode::Right;
                let action = DetailSettingAction::ALL[selected];
                match action {
                    DetailSettingAction::Section(kind) => {
                        self.detail_settings.cycle_section(kind, forward);
                    }
                    _ => {
                        self.detail_settings.activate(action);
                    }
                }
            }
            KeyCode::Char('h' | 'H') => {
                if let DetailSettingAction::Section(kind) = DetailSettingAction::ALL[selected] {
                    self.detail_settings.set_section(kind, SectionState::Hide);
                }
            }
            KeyCode::Char('f' | 'F') => {
                if let DetailSettingAction::Section(kind) = DetailSettingAction::ALL[selected] {
                    self.detail_settings.set_section(kind, SectionState::Fold);
                }
            }
            KeyCode::Char('o' | 'O') => {
                if let DetailSettingAction::Section(kind) = DetailSettingAction::ALL[selected] {
                    self.detail_settings.set_section(kind, SectionState::Open);
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn toggle_live(&mut self, pane: crate::bsp::PaneId) {
        let tab = self.ensure_detail_tab(pane);
        let view = self.win.details.entry(tab).or_default();
        view.live = !view.live;
        view.pinned = None;
        self.prepare_detail(pane);
        self.detail_scroll_drag = None;
    }

    pub(super) fn toggle_detail_pin(&mut self, pane: crate::bsp::PaneId) {
        let view = self.prepare_detail(pane);
        if view.viewport.event.is_none() && view.pinned.is_none() {
            return;
        }
        view.live = false;
        view.pinned = if view.pinned.is_some() {
            None
        } else {
            view.viewport.event.clone()
        };
        self.prepare_detail(pane);
        self.detail_scroll_drag = None;
    }

    /// The Answer viewport of a pane's Answer tab, for tests and callers that
    /// inspect state without creating it.
    #[cfg(test)]
    pub(crate) fn answer_view(&self, pane: crate::bsp::PaneId) -> Option<&TextViewport> {
        let tab = self
            .win
            .tab_strip(pane)?
            .tabs()
            .iter()
            .find(|tab| tab.kind() == TabKind::Answer)
            .map(|tab| tab.id())?;
        self.win.answers.get(&tab)
    }

    pub(crate) fn answer_viewport(&mut self, pane: crate::bsp::PaneId) -> &mut TextViewport {
        let event = self.answer_session().and_then(|session| {
            let id = self.answer_event()?.id;
            Some(DetailTarget::new(session, DetailId::Demo(id)))
        });
        let tab = self.ensure_answer_tab(pane);
        let viewport = self.win.answers.entry(tab).or_default();
        viewport.show(event);
        viewport
    }

    fn answer_session(&self) -> Option<SessionId> {
        match self.default_view_id() {
            Some(id) => self.win.views.get(id).session,
            None => self.ws.default_session_id(),
        }
    }

    /// The demo clock of the session the Answer pane belongs to.
    pub(crate) fn answer_clock(&self) -> u64 {
        self.answer_session()
            .and_then(|session| self.ws.get(session))
            .map_or(0, SessionRecord::demo_clock)
    }

    pub fn answer_event(&self) -> Option<&Event> {
        let record = self.ws.get(self.answer_session()?)?;
        let events = record.events();
        self.default_view_id()
            .and_then(|id| self.win.views.get(id).sel)
            .and_then(|index| events.get(index))
            .and_then(|event| {
                if event.kind == data::Kind::Answer {
                    let parent = event.parent?;
                    events.iter().find(|request| request.id == parent)
                } else {
                    event.question.as_ref().map(|_| event)
                }
            })
            .or_else(|| {
                record
                    .demo()
                    .and_then(|demo| demo.latest_question)
                    .and_then(|index| events.get(index))
            })
    }
}
