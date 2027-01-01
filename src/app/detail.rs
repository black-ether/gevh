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
use crate::data::Answer;
use crate::session::flow::FlowPlace;
use crate::session::semantic::Content;
use std::collections::{BTreeMap, BTreeSet};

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
    /// Stable semantic Turn identity within its session.
    Turn(String),
    /// Stable semantic Execution identity within its session.
    Execution(String),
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
    section_reveals: BTreeSet<String>,
    focused_section: Option<String>,
    reveal_focused_section: bool,
    pub(crate) search_match: Option<crate::execution::MatchTarget>,
    pub(super) event: Option<DetailTarget>,
    pub(super) scroll: u16,
    /// Stick to the document bottom as it grows (live Detail catch-up).
    /// Armed when live mode starts or the live target changes; scrolling
    /// up disarms it, scrolling back to the bottom re-arms it.
    pub(crate) stick_bottom: bool,
    pub(super) page: u16,
    pub(super) max_scroll: u16,
    flow_delta: i32,
    flow_home: bool,
    flow_end: bool,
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

    /// Keep Flow viewport state (scroll and disclosure) across active-round changes.
    pub(crate) fn set_event_without_reset(&mut self, event: Option<DetailTarget>) {
        self.event = event;
    }

    pub(crate) fn fit(&mut self, page: u16, max_scroll: usize) -> u16 {
        self.page = page;
        self.max_scroll = max_scroll.min(usize::from(u16::MAX)) as u16;
        if self.stick_bottom {
            self.scroll = self.max_scroll;
        } else {
            self.scroll = self.scroll.min(self.max_scroll);
        }
        self.scroll
    }

    pub(super) fn scroll_by(&mut self, rows: i16) {
        self.flow_delta = self.flow_delta.saturating_add(i32::from(rows));
        if rows < 0 {
            self.stick_bottom = false;
        }
        self.scroll = self.scroll.saturating_add_signed(rows).min(self.max_scroll);
        if rows > 0 && self.max_scroll > 0 && self.scroll >= self.max_scroll {
            self.stick_bottom = true;
        }
    }

    pub(super) fn handle_scroll_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('j') => self.flow_delta = self.flow_delta.saturating_add(1),
            KeyCode::Char('k') => self.flow_delta = self.flow_delta.saturating_sub(1),
            KeyCode::PageUp => {
                self.flow_delta = self.flow_delta.saturating_sub(i32::from(self.page))
            }
            KeyCode::PageDown => {
                self.flow_delta = self.flow_delta.saturating_add(i32::from(self.page))
            }
            KeyCode::Home => self.flow_home = true,
            KeyCode::End => self.flow_end = true,
            _ => return false,
        }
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
        match code {
            KeyCode::Char('k') | KeyCode::PageUp | KeyCode::Home => {
                self.stick_bottom = false;
            }
            KeyCode::End => self.stick_bottom = true,
            _ if self.max_scroll > 0 && self.scroll >= self.max_scroll => {
                self.stick_bottom = true;
            }
            _ => {}
        }
        true
    }

    pub(super) fn take_flow_scroll(&mut self) -> (i32, bool, bool) {
        let request = (self.flow_delta, self.flow_home, self.flow_end);
        self.flow_delta = 0;
        self.flow_home = false;
        self.flow_end = false;
        request
    }

    pub(super) fn clear_flow_scroll(&mut self) {
        self.flow_delta = 0;
        self.flow_home = false;
        self.flow_end = false;
    }

    pub(crate) fn section_expansion(&self) -> &BTreeMap<String, bool> {
        &self.section_expansion
    }

    pub(crate) fn section_reveals(&self) -> &BTreeSet<String> {
        &self.section_reveals
    }

    /// Temporarily open and reveal a section path (ancestors through target),
    /// focusing the last section without changing global presentation settings.
    pub(crate) fn focus_section_path(&mut self, path: &[String]) {
        for key in path {
            self.section_expansion.insert(key.clone(), true);
            self.section_reveals.insert(key.clone());
        }
        if let Some(key) = path.last() {
            self.focused_section = Some(key.clone());
            self.reveal_focused_section = true;
        } else {
            self.focused_section = None;
            self.reveal_focused_section = false;
        }
    }

    pub(crate) fn clear_reveal_focused(&mut self) {
        self.reveal_focused_section = false;
    }

    pub(crate) fn scroll_value(&self) -> u16 {
        self.scroll
    }

    pub(crate) fn set_scroll(&mut self, value: u16) {
        self.scroll = value.min(self.max_scroll);
        self.stick_bottom = self.max_scroll > 0 && self.scroll >= self.max_scroll;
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
        if !expanded {
            self.section_reveals.remove(key);
        }
    }
}

#[derive(Default)]
pub(crate) struct FlowPane {
    /// Active Round identity in the continuous document, or `None` at the
    /// session-level beginning. Displayed round numbers are labels only.
    pub(crate) active_round: Option<String>,
    pub(crate) initialized: bool,
    /// Last live round target observed while Live follows the session.
    pub(crate) live_target: Option<String>,
    /// Last external wall selection observed for selection-driven jumps.
    pub(crate) wall_selection_seen: Option<Option<DetailTarget>>,
    /// Pending jump to a stable resource (from external wall selection or a
    /// live target change).
    pub(crate) pending_jump: Option<FlowJump>,
    /// Stable top resource and local wrapped-row position inside it.
    pub(crate) place: FlowPlace,
    pub(crate) offset: usize,
    pub(crate) exposed_scroll: u16,
    pub(crate) live_follow: bool,
    pub(crate) last_render_serial: u64,
    pub(crate) last_layout_width: u16,
    pub(crate) cache: crate::execution::FlowCache,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowJump {
    pub(crate) place: FlowPlace,
}

impl FlowPane {
    pub(crate) fn reset_navigation(&mut self) {
        self.active_round = None;
        self.initialized = false;
        self.live_target = None;
        self.wall_selection_seen = None;
        self.pending_jump = None;
        self.place = FlowPlace::Session;
        self.offset = 0;
        self.exposed_scroll = 0;
        self.last_render_serial = 0;
        self.last_layout_width = 0;
        self.live_follow = true;
        self.cache.clear();
    }
}

fn flow_scroll_position(
    cache: &mut crate::execution::FlowCache,
    input: &crate::execution::FlowContext<'_>,
    session: &crate::session::Session,
    place: &FlowPlace,
    offset: usize,
    delta: i32,
    width: u16,
) -> (FlowPlace, usize) {
    use crate::session::flow;
    let mut place = place.clone();
    let mut offset = offset;
    if offset > u16::MAX as usize {
        offset = u16::MAX as usize;
    }
    if delta > 0 {
        let mut remaining = delta as usize;
        let mut guard = 0usize;
        while remaining > 0 && guard < 10_000 {
            guard += 1;
            let rows = cache.place_content_rows(input, &place, width).unwrap_or(0);
            let next = flow::next_place(session, &place);
            if rows == 0 {
                if let Some(next) = next {
                    place = next;
                    offset = 0;
                    continue;
                }
                break;
            }
            if offset <= rows && remaining <= rows - offset {
                offset += remaining;
                remaining = 0;
                if offset == rows && next.is_none() {
                    offset = rows.saturating_sub(1);
                }
            } else {
                let consume = rows.saturating_sub(offset);
                remaining = remaining.saturating_sub(consume);
                if let Some(next) = next {
                    place = next;
                    offset = 0;
                } else {
                    offset = rows.saturating_sub(1);
                    remaining = 0;
                }
            }
        }
    } else if delta < 0 {
        let mut remaining = (-delta) as usize;
        let mut guard = 0usize;
        while remaining > 0 && guard < 10_000 {
            guard += 1;
            if offset >= remaining {
                offset -= remaining;
                remaining = 0;
            } else {
                remaining -= offset;
                match flow::previous_place(session, &place) {
                    Some(previous) => {
                        let rows = cache
                            .place_content_rows(input, &previous, width)
                            .unwrap_or(0);
                        place = previous;
                        offset = rows;
                    }
                    None => {
                        place = FlowPlace::Session;
                        offset = 0;
                        remaining = 0;
                    }
                }
            }
        }
    }
    (place, offset)
}

#[derive(Default)]
pub(crate) struct DetailView {
    pub(crate) live: bool,
    pub(crate) pinned: Option<DetailTarget>,
    pub(crate) viewport: TextViewport,
    pub(crate) flow: FlowPane,
    pub(crate) cache: crate::execution::DetailCache,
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
            DetailId::Supplementary => record.snapshot().map(|_| 0),
            DetailId::Turn(id) => record
                .snapshot()?
                .semantic_projection()
                .turn_by_id
                .get(id)
                .copied(),
            DetailId::Execution(id) => record
                .snapshot()?
                .semantic_projection()
                .execution_wall_slot_for_id(id),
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
        self.default_view_id()
            .and_then(|id| self.win.views.get(id).session)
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

    /// Stable identity of the document currently drawn by one Detail pane.
    pub(crate) fn detail_document_key(
        &self,
        pane: crate::bsp::PaneId,
        flow: bool,
        width: u16,
        target: Option<DetailTarget>,
    ) -> Option<crate::selection::DetailDocKey> {
        let session = self.detail_session(pane)?;
        let record = self.ws.get(session)?;
        let view = self.detail_view(pane)?;
        Some(crate::selection::DetailDocKey {
            session,
            revision: record.snapshot_revision(),
            flow,
            width,
            target: if flow { None } else { target },
            settings: self.detail_settings.clone(),
            metadata: view.viewport.metadata,
            expansion: view.viewport.section_expansion().clone(),
            reveals: view.viewport.section_reveals().clone(),
            auto_reveal_current: view.live,
        })
    }

    /// Complete cache identity for a non-Flow Detail document and layout.
    pub(crate) fn detail_document_cache_key(
        &self,
        pane: crate::bsp::PaneId,
        width: u16,
        context: bool,
        event_index: usize,
        target: Option<DetailTarget>,
        palette: crate::appearance::Palette,
    ) -> Option<crate::execution::DetailDocumentKey> {
        let selection = self.detail_document_key(pane, false, width, target)?;
        let view = self.detail_view(pane)?;
        let focused = view.viewport.focused_section().map(str::to_owned);
        let record = self.ws.get(selection.session)?;
        let reveal = crate::execution::detail_reveal_key(record.playback(), self.win.reveal_rate);
        let live_seconds = record.live().map(|live| live.seconds);
        Some(crate::execution::DetailDocumentKey {
            selection,
            context,
            palette,
            focused,
            reveal,
            live_seconds,
            event_index,
        })
    }

    /// Verify a Detail selection still belongs to the pane's current document.
    pub(crate) fn detail_selection_current(&self) -> bool {
        let Some((pane, key)) = self.selection.as_ref().and_then(|selection| {
            selection
                .is_detail()
                .then(|| {
                    selection
                        .detail_parts()
                        .map(|(key, _, _)| (selection.area.pane, key.clone()))
                })
                .flatten()
        }) else {
            return true;
        };
        let Some(view) = self.detail_view(pane) else {
            return false;
        };
        let metadata = view.viewport.metadata;
        let flow = self.detail_flow_active(pane) && !metadata;
        let target = if flow { None } else { self.detail_id(pane) };
        self.detail_document_key(pane, flow, key.width, target)
            .is_some_and(|current| current == key)
    }

    fn extract_flow_detail_selection_text(
        &self,
        pane: crate::bsp::PaneId,
        key: &crate::selection::DetailDocKey,
        anchor: &crate::selection::DocPosition,
        end: &crate::selection::DocPosition,
    ) -> Option<String> {
        let session = self.detail_session(pane)?;
        if session != key.session {
            return None;
        }
        let record = self.ws.get(session)?;
        let snapshot = record.snapshot()?;
        if record.snapshot_revision() != key.revision {
            return None;
        }
        let tab = self.detail_tab_id(pane)?;
        let detail = self.win.details.get(&tab)?;
        let expansion = detail.viewport.section_expansion().clone();
        let reveals = detail.viewport.section_reveals().clone();
        let focused = detail.viewport.focused_section().map(str::to_owned);
        let palette = self.theme.palette();
        let session_key = session.to_string();
        let input = crate::execution::FlowContext {
            session: snapshot,
            session_key: &session_key,
            revision: key.revision,
            settings: &self.detail_settings,
            expansion: &expansion,
            reveals: &reveals,
            focused: focused.as_deref(),
            palette: &palette,
            player: record.playback(),
            rate: self.win.reveal_rate,
            auto_reveal_place: detail
                .live
                .then(|| Self::flow_place_for_round(self.live_round_id(session).as_deref())),
            auto_reveal: if detail.live {
                match record.playback() {
                    Some(player) => {
                        crate::execution::AutoReveal::Frontier(player.delivered_records())
                    }
                    None => crate::execution::AutoReveal::Current,
                }
            } else {
                crate::execution::AutoReveal::Off
            },
        };
        let (start, end) = if end.key() < anchor.key() {
            (end, anchor)
        } else {
            (anchor, end)
        };
        let start_place = start.place.clone().unwrap_or(FlowPlace::Session);
        let end_place = end.place.clone().unwrap_or(FlowPlace::Session);
        let start_idx = crate::session::flow::place_index(snapshot, &start_place)?;
        let end_idx = crate::session::flow::place_index(snapshot, &end_place)?;
        let mut pieces = Vec::new();
        for index in start_idx..=end_idx {
            let place = crate::session::flow::place_at(snapshot, index)?;
            let lines = detail.flow.cache.selection_lines(&input, &place)?;
            let (start_line, start_char) = if index == start_idx {
                (start.line, Some(start.char))
            } else {
                (0, None)
            };
            let (end_line, end_char) = if index == end_idx {
                (end.line, Some(end.char))
            } else {
                (lines.len().saturating_sub(1), None)
            };
            pieces.extend(crate::selection::extract_line_range(
                &lines, start_line, start_char, end_line, end_char,
            ));
        }
        Some(pieces.join("\n"))
    }

    pub(crate) fn detail_selection_position(
        &self,
        point: (u16, u16),
    ) -> Option<crate::selection::DocPosition> {
        let selection = self.selection.as_ref()?;
        let (key, _, _) = selection.detail_parts()?;
        let area = selection.area;
        self.hits
            .detail_surfaces
            .iter()
            .rev()
            .find(|surface| {
                surface.pane == area.pane && surface.kind == area.kind && &surface.key == key
            })
            .and_then(|surface| surface.position_at(area, point))
    }

    /// Resolve a dirty document-anchored selection to its full logical text.
    /// Ordinary Detail reads the current surface lines; Flow builds only the
    /// selected places on demand, never the whole session during scrolling.
    pub(crate) fn resolve_detail_selection_text(
        &mut self,
        surfaces: &[crate::selection::DetailSurface],
    ) {
        let Some((pane, key, anchor, end)) = self.selection.as_ref().and_then(|selection| {
            if !selection.is_detail() {
                return None;
            }
            let (key, anchor, end) = selection.detail_parts()?;
            Some((
                selection.area.pane,
                key.clone(),
                anchor.clone(),
                end.cloned(),
            ))
        }) else {
            return;
        };
        let Some(end) = end else {
            return;
        };
        if anchor == end {
            if let Some(selection) = self.selection.as_mut() {
                selection.set_detail_text(&key, String::new());
            }
            return;
        }
        let text = if key.flow {
            self.extract_flow_detail_selection_text(pane, &key, &anchor, &end)
        } else {
            surfaces
                .iter()
                .find(|surface| {
                    surface.pane == pane && surface.kind == pane::Kind::Detail && surface.key == key
                })
                .and_then(|surface| surface.logical_lines.as_ref())
                .map(|lines| lines.selected_text(&anchor, &end))
        };
        if let Some(text) = text {
            if let Some(selection) = self.selection.as_mut() {
                selection.set_detail_text(&key, text);
            }
        }
    }

    /// Whether the continuous Round Detail presentation applies to this pane.
    /// It stays off in Context mode, for pinned panes, and without a snapshot.
    pub(crate) fn detail_flow_active(&self, pane: crate::bsp::PaneId) -> bool {
        if !self.detail_settings.flow || self.detail_mode() != WallMode::Round {
            return false;
        }
        if self
            .detail_view(pane)
            .is_some_and(|view| view.pinned.is_some())
        {
            return false;
        }
        self.detail_session(pane)
            .and_then(|session| self.ws.get(session))
            .is_some_and(|record| record.snapshot().is_some())
    }

    fn wall_selected_round(&self, session: SessionId) -> Option<String> {
        let view_id = self.default_view_id()?;
        let view = self.win.views.get(view_id);
        if view.session != Some(session) || view.mode != WallMode::Round {
            return None;
        }
        let slot = view.sel.filter(|&slot| slot < self.slots(view))?;
        let record = self.ws.get(session)?;
        match record.slot_id(WallMode::Round, slot) {
            DetailId::Imported(id) if record.projection().brick_slot(&id).is_some() => Some(id),
            _ => None,
        }
    }

    fn live_round_id(&self, session: SessionId) -> Option<String> {
        let record = self.ws.get(session)?;
        let snapshot = record.snapshot()?;
        let id = record.projection().live_id.as_ref()?;
        match id {
            DetailId::Imported(id) if record.projection().brick_slot(id).is_some() => {
                Some(id.clone())
            }
            DetailId::Imported(id) => snapshot
                .access()
                .activity(id)
                .and_then(|activity| activity.owner_round_id())
                .map(str::to_owned)
                .filter(|round| record.projection().brick_slot(round).is_some()),
            _ => None,
        }
    }

    fn live_turn_id(&self, session: SessionId) -> Option<String> {
        let record = self.ws.get(session)?;
        let snapshot = record.snapshot()?;
        let id = match record.projection().live_id.as_ref()? {
            DetailId::Imported(id) => id.as_str(),
            _ => return None,
        };
        let activity = snapshot.access().activity(id)?;
        let turn = activity
            .owner_turn_id()
            .or_else(|| activity.turn())
            .or_else(|| {
                snapshot
                    .access()
                    .round(id)
                    .and_then(|round| round.turn_id())
            })?;
        snapshot
            .semantic_projection()
            .turn_by_id
            .contains_key(turn)
            .then(|| turn.to_owned())
    }

    fn live_execution_id(&self, session: SessionId) -> Option<String> {
        let record = self.ws.get(session)?;
        let snapshot = record.snapshot()?;
        let projection = snapshot.semantic_projection();
        let count = projection.execution_wall_count();
        let activity = count
            .checked_sub(1)
            .and_then(|slot| projection.execution_wall_activity(slot))?;
        Some(snapshot.activities[activity].id.clone())
    }

    pub(crate) fn flow_session_anchor(&self, session: SessionId) -> String {
        crate::session::flow::session_anchor(&session.to_string())
    }

    pub(crate) fn flow_round_anchor(&self, session: SessionId, round: &str) -> String {
        crate::session::flow::round_anchor(&session.to_string(), round)
    }

    pub(crate) fn flow_active_round_id(&self, pane: crate::bsp::PaneId) -> Option<String> {
        let session = self.detail_session(pane)?;
        let view = self.detail_view(pane);
        let live = view.is_some_and(|view| view.live);
        if live {
            self.live_round_id(session)
        } else {
            let state = view?.flow.active_round.clone();
            if view.is_some_and(|view| view.flow.initialized) {
                state.filter(|round| {
                    self.ws
                        .get(session)
                        .is_some_and(|record| record.projection().brick_slot(round).is_some())
                })
            } else {
                self.wall_selected_round(session)
            }
        }
    }

    pub(crate) fn detail_id(&self, pane: crate::bsp::PaneId) -> Option<DetailTarget> {
        let detail = self.detail_view(pane);
        if detail.is_some_and(|v| v.live) {
            let session = self.detail_source_session()?;
            let record = self.ws.get(session)?;
            if self.detail_mode() == WallMode::Turn {
                return self
                    .live_turn_id(session)
                    .map(|turn| DetailTarget::new(session, DetailId::Turn(turn)));
            }
            if self.detail_mode() == WallMode::Execution {
                return self
                    .live_execution_id(session)
                    .map(|execution| DetailTarget::new(session, DetailId::Execution(execution)));
            }
            if self.detail_flow_active(pane) {
                let target = if let Some(round) = self.live_round_id(session) {
                    DetailTarget::new(session, DetailId::Imported(round))
                } else if self.live_round_id(session).is_none()
                    && record.projection().live_id.is_some()
                {
                    return record
                        .projection()
                        .live_id
                        .clone()
                        .map(|id| DetailTarget::new(session, id));
                } else {
                    DetailTarget::new(session, DetailId::Supplementary)
                };
                return Some(target);
            }
            return record
                .projection()
                .live_id
                .clone()
                .map(|id| DetailTarget::new(session, id));
        }
        if let Some(target) = detail.and_then(|v| v.pinned.as_ref()) {
            return self.resolve_target(target);
        }
        if self.detail_flow_active(pane) {
            let session = self.detail_session(pane)?;
            let record = self.ws.get(session)?;
            let round = self.flow_active_round_id(pane);
            return Some(match round {
                Some(round) if record.projection().brick_slot(&round).is_some() => {
                    DetailTarget::new(session, DetailId::Imported(round))
                }
                _ => DetailTarget::new(session, DetailId::Supplementary),
            });
        }
        let view = self.win.views.get(self.default_view_id()?);
        let record = self.ws.get(view.session?)?;
        view.sel
            .filter(|&i| i < self.slots(view))
            .map(|i| self.slot_id(view.id(), i))
            .or_else(|| {
                view.session
                    .filter(|_| view.mode == WallMode::Round && record.snapshot().is_some())
                    .map(|session| DetailTarget::new(session, DetailId::Supplementary))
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

    fn wall_selection_target(&self, session: SessionId) -> Option<DetailTarget> {
        let view_id = self.default_view_id()?;
        let view = self.win.views.get(view_id);
        if view.session != Some(session) || view.mode != WallMode::Round {
            return None;
        }
        if let Some(slot) = view.sel.filter(|&slot| slot < self.slots(view)) {
            Some(self.slot_id(view_id, slot))
        } else {
            Some(DetailTarget::new(session, DetailId::Supplementary))
        }
    }

    fn flow_place_for_round(round: Option<&str>) -> FlowPlace {
        round.map_or(FlowPlace::Session, |round| {
            FlowPlace::Round(round.to_owned())
        })
    }

    /// Prepare one visible Flow pane's bounded visible-document window,
    /// selection synchronization and stable resource/local viewport position.
    /// Returns false when Flow is not the active presentation for this pane
    /// (Context, pinned, hidden Metadata or no snapshot).
    pub(crate) fn prepare_flow_draw(
        &mut self,
        pane: crate::bsp::PaneId,
        width: u16,
        height: u16,
        palette: &crate::appearance::Palette,
    ) -> bool {
        if !self.detail_settings.flow || self.detail_mode() != WallMode::Round {
            return false;
        }
        let Some(tab) = self.detail_tab_id(pane) else {
            return false;
        };
        let Some(session) = self.detail_session(pane) else {
            return false;
        };
        let Some(record) = self.ws.get(session) else {
            return false;
        };
        if record.snapshot().is_none() {
            return false;
        }
        let Some(detail) = self.win.details.get(&tab) else {
            return false;
        };
        if detail.pinned.is_some() || detail.viewport.metadata {
            return false;
        }
        let live = detail.live;
        let live_round = if live {
            self.live_round_id(session)
        } else {
            None
        };
        let external_selection = if live {
            None
        } else {
            self.wall_selection_target(session)
        };
        let reveal_rate = self.win.reveal_rate;
        let mut selection_update: Option<Option<usize>> = None;
        let mut clear_detail_selection = false;
        let mut frame_deadline = None;
        {
            let record = self.ws.get(session).expect("checked above");
            let snapshot = record.snapshot().expect("checked above");
            let revision = record.snapshot_revision();
            let session_key = session.to_string();
            let settings = &self.detail_settings;
            let detail = self.win.details.get_mut(&tab).expect("detail state exists");
            let DetailView { viewport, flow, .. } = detail;
            let live_round = if live { live_round.clone() } else { None };
            if !flow.initialized {
                flow.reset_navigation();
                flow.initialized = true;
                flow.live_follow = true;
                if live {
                    flow.live_target = live_round.clone();
                    flow.active_round = live_round.clone();
                    flow.pending_jump = Some(FlowJump {
                        place: Self::flow_place_for_round(live_round.as_deref()),
                    });
                } else {
                    let selected_round =
                        external_selection
                            .as_ref()
                            .and_then(|target| match &target.id {
                                DetailId::Imported(id)
                                    if record.projection().brick_slot(id).is_some() =>
                                {
                                    Some(id.clone())
                                }
                                _ => None,
                            });
                    flow.wall_selection_seen = Some(external_selection.clone());
                    flow.pending_jump = Some(FlowJump {
                        place: Self::flow_place_for_round(selected_round.as_deref()),
                    });
                }
            } else if live {
                if flow.live_target != live_round {
                    flow.live_target = live_round.clone();
                    flow.pending_jump = Some(FlowJump {
                        place: Self::flow_place_for_round(live_round.as_deref()),
                    });
                    flow.live_follow = true;
                }
            } else if flow.wall_selection_seen != Some(external_selection.clone()) {
                clear_detail_selection = true;
                flow.wall_selection_seen = Some(external_selection.clone());
                let selected_round =
                    external_selection
                        .as_ref()
                        .and_then(|target| match &target.id {
                            DetailId::Imported(id)
                                if record.projection().brick_slot(id).is_some() =>
                            {
                                Some(id.clone())
                            }
                            _ => None,
                        });
                flow.pending_jump = Some(FlowJump {
                    place: Self::flow_place_for_round(selected_round.as_deref()),
                });
            }

            let expansion = viewport.section_expansion().clone();
            let reveals = viewport.section_reveals().clone();
            let focused = viewport.focused_section().map(str::to_owned);
            let player = record.playback();
            let previous_serial = flow.last_render_serial;
            let (delta, home, end) = viewport.take_flow_scroll();
            let direct = if delta == 0 && !home && !end && viewport.scroll != flow.exposed_scroll {
                Some(viewport.scroll)
            } else {
                None
            };
            let pending_jump = flow.pending_jump.take();
            let had_pending = pending_jump.is_some();
            if crate::session::flow::place_index(snapshot, &flow.place).is_none() {
                flow.place = FlowPlace::Session;
                flow.offset = 0;
            }
            let input = crate::execution::FlowContext {
                session: snapshot,
                session_key: &session_key,
                revision,
                settings,
                expansion: &expansion,
                reveals: &reveals,
                focused: focused.as_deref(),
                palette,
                player,
                rate: reveal_rate,
                auto_reveal_place: live
                    .then(|| Self::flow_place_for_round(live_round.as_deref())),
                auto_reveal: if live {
                    match record.playback() {
                        Some(player) => {
                            crate::execution::AutoReveal::Frontier(player.delivered_records())
                        }
                        None => crate::execution::AutoReveal::Current,
                    }
                } else {
                    crate::execution::AutoReveal::Off
                },
            };
            flow.cache.begin_prepare();
            let mut align_bottom = end;
            let mut jump_applied = false;
            if let Some(jump) = pending_jump {
                flow.place = if crate::session::flow::place_index(snapshot, &jump.place).is_some() {
                    jump.place
                } else {
                    FlowPlace::Session
                };
                flow.offset = 0;
                flow.active_round = flow.place.round_id().map(str::to_owned);
                jump_applied = true;
                if live && flow.live_follow {
                    // Catch up to the newest text, not the round top: the
                    // current section may be auto-unfolded at the bottom.
                    align_bottom = true;
                }
            } else if home {
                flow.place = FlowPlace::Session;
                flow.offset = 0;
            } else if delta != 0 {
                let place = flow.place.clone();
                let (next_place, next_offset) = flow_scroll_position(
                    &mut flow.cache,
                    &input,
                    snapshot,
                    &place,
                    flow.offset,
                    delta,
                    width,
                );
                flow.place = next_place;
                flow.offset = next_offset;
            } else if let Some(value) = direct {
                if value == u16::MAX {
                    align_bottom = true;
                } else {
                    let delta = i32::from(value) - i32::from(flow.exposed_scroll);
                    if delta != 0 {
                        let place = flow.place.clone();
                        let (next_place, next_offset) = flow_scroll_position(
                            &mut flow.cache,
                            &input,
                            snapshot,
                            &place,
                            flow.offset,
                            delta,
                            width,
                        );
                        flow.place = next_place;
                        flow.offset = next_offset;
                    }
                }
            }
            let mut prepared =
                flow.cache
                    .prepare_window(&input, width, height, &flow.place, flow.offset);
            let invalidation = previous_serial != 0 && previous_serial != prepared.serial;
            let live_bottom = live && flow.live_follow && !jump_applied && invalidation;
            if align_bottom || live_bottom || prepared.underfilled {
                let (place, offset) = flow.cache.bottom_position(&input, width, height);
                flow.place = place;
                flow.offset = offset;
                prepared =
                    flow.cache
                        .prepare_window(&input, width, height, &flow.place, flow.offset);
            }
            let mut search_applied = false;
            if let Some(target) = viewport.search_match.take() {
                if let Some(place) = target.place.clone() {
                    if flow.place != place {
                        flow.place = place.clone();
                        flow.offset = 0;
                        prepared = flow.cache.prepare_window(
                            &input,
                            width,
                            height,
                            &flow.place,
                            flow.offset,
                        );
                    }
                    if let Some(row) = flow.cache.match_row(&input, &place, &target, width) {
                        let viewport_rows = usize::from(height);
                        let current = flow.offset;
                        let offset =
                            if row < current || row >= current.saturating_add(viewport_rows) {
                                let rows = flow
                                    .cache
                                    .place_content_rows(&input, &place, width)
                                    .unwrap_or(0);
                                row.saturating_sub((viewport_rows / 3).max(1))
                                    .min(rows.saturating_sub(1))
                            } else {
                                current
                            };
                        flow.place = place;
                        flow.offset = offset;
                        prepared = flow.cache.prepare_window(
                            &input,
                            width,
                            height,
                            &flow.place,
                            flow.offset,
                        );
                        search_applied = true;
                    }
                }
            }
            if search_applied {
                viewport.reveal_focused_section = false;
            } else if viewport.reveal_focused_section {
                viewport.reveal_focused_section = false;
                if let Some(key) = focused.as_deref() {
                    if let Some((place, offset)) = flow.cache.section_target(
                        &input,
                        key,
                        width,
                        height,
                        &flow.place,
                        flow.offset,
                    ) {
                        flow.place = place;
                        flow.offset = offset;
                        prepared = flow.cache.prepare_window(
                            &input,
                            width,
                            height,
                            &flow.place,
                            flow.offset,
                        );
                    }
                }
            }
            let active_round = prepared.active_round.clone();
            let active_changed = flow.active_round != active_round;
            if active_changed {
                flow.active_round = active_round;
            }
            if !live && active_changed && !had_pending {
                let target = match &flow.active_round {
                    Some(round) => DetailTarget::new(session, DetailId::Imported(round.clone())),
                    None => DetailTarget::new(session, DetailId::Supplementary),
                };
                flow.wall_selection_seen = Some(Some(target));
                selection_update = Some(
                    flow.active_round
                        .as_ref()
                        .and_then(|round| record.projection().brick_slot(round)),
                );
            }
            let target = match &flow.active_round {
                Some(round) => DetailTarget::new(session, DetailId::Imported(round.clone())),
                _ if live => live_round
                    .clone()
                    .map(|round| DetailTarget::new(session, DetailId::Imported(round)))
                    .unwrap_or_else(|| DetailTarget::new(session, DetailId::Supplementary)),
                None => DetailTarget::new(session, DetailId::Supplementary),
            };
            viewport.event = Some(target);
            viewport.page = height;
            viewport.max_scroll = u16::MAX;
            flow.exposed_scroll = flow.offset.min(usize::from(u16::MAX)) as u16;
            viewport.scroll = flow.exposed_scroll;
            flow.last_render_serial = prepared.serial;
            flow.last_layout_width = width;
            if prepared.pending {
                frame_deadline = player.and_then(|player| player.frame_deadline());
            }
        }
        if clear_detail_selection
            && self
                .selection
                .as_ref()
                .is_some_and(|selection| selection.is_detail() && selection.area.pane == pane)
        {
            self.clear_text_selection();
        }
        if let Some(slot) = selection_update {
            if let Some(view_id) = self.default_view_id() {
                let view = self.win.views.get_mut(view_id);
                if view.mode == WallMode::Round {
                    view.state_mut(WallMode::Round).sel = slot;
                }
            }
        }
        if let Some(deadline) = frame_deadline {
            self.playback_frame = Some(
                self.playback_frame
                    .map_or(deadline, |current| current.min(deadline)),
            );
        }
        true
    }

    /// An explicit wall selection click should reveal the corresponding Round
    /// header even when the clicked brick was already selected.
    pub(crate) fn flow_resync_selection(&mut self) {
        for detail in self.win.details.values_mut() {
            if detail.pinned.is_none() && !detail.live {
                detail.flow.wall_selection_seen = None;
            }
        }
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
        let flow_setting = self.detail_settings.flow && self.detail_mode() == WallMode::Round;
        let tab = self.ensure_detail_tab(pane);
        let view = self.win.details.entry(tab).or_default();
        if flow_setting && view.pinned.is_none() {
            if !view.flow.initialized {
                view.viewport.clear_flow_scroll();
            }
            view.viewport.set_event_without_reset(event);
        } else {
            let was_flow = view.flow.initialized;
            let previous_event = view.viewport.event.clone();
            view.flow.reset_navigation();
            view.viewport.clear_flow_scroll();
            if was_flow {
                view.viewport = TextViewport::default();
            }
            view.viewport.show(event.clone());
            if view.live && (was_flow || previous_event != event) {
                view.viewport.stick_bottom = true;
            }
            if was_flow || previous_event != event {
                view.cache.clear();
            }
        }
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
        if self.detail_flow_active(pane) {
            let Some(session) = self.detail_session(pane) else {
                return false;
            };
            let anchor = self.flow_active_round_id(pane).map_or_else(
                || self.flow_session_anchor(session),
                |round| self.flow_round_anchor(session, &round),
            );
            let key = format!("{anchor}\x1eMetadata\x1f1");
            return view
                .viewport
                .section_expansion()
                .get(&key)
                .copied()
                .unwrap_or(default_expanded);
        }
        view.viewport
            .section_expansion()
            .get(Self::METADATA_SECTION_KEY)
            .copied()
            .unwrap_or(default_expanded)
    }

    /// The interactive disclosure sections of the grouped Detail currently shown
    /// in this pane, with their default collapsed state.
    pub(super) fn detail_sections(&self, pane: crate::bsp::PaneId) -> Vec<(String, bool)> {
        if self
            .detail_view(pane)
            .is_none_or(|view| view.viewport.metadata)
        {
            return Vec::new();
        }
        if self.detail_flow_active(pane) {
            if let Some(view) = self.detail_view(pane) {
                let sections = view.flow.cache.sections();
                if !sections.is_empty() {
                    return sections;
                }
            }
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
        let reveals = self
            .detail_view(pane)
            .map(|view| view.viewport.section_reveals().clone())
            .unwrap_or_default();
        if matches!(target.id, DetailId::Supplementary) {
            let mut document = crate::session::document::supplementary(snapshot);
            document.apply_detail_settings_with_reveals(
                &self.detail_settings,
                &BTreeMap::new(),
                &reveals,
            );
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
        } else if let DetailId::Turn(id) = &target.id {
            let Some(turn) = snapshot.access().turn(id) else {
                return Vec::new();
            };
            let mut document = crate::session::document::turn(snapshot, &turn);
            document.apply_detail_settings_with_reveals(
                &self.detail_settings,
                &BTreeMap::new(),
                &reveals,
            );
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
        } else if let DetailId::Execution(id) = &target.id {
            let Some(execution) = snapshot.access().execution(id) else {
                return Vec::new();
            };
            let mut document = crate::session::document::execution(snapshot, &execution);
            document.apply_detail_settings_with_reveals(
                &self.detail_settings,
                &BTreeMap::new(),
                &reveals,
            );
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
            document.apply_detail_settings_with_reveals(
                &self.detail_settings,
                &BTreeMap::new(),
                &reveals,
            );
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
        if matches!(target.id, DetailId::Supplementary | DetailId::Turn(_)) {
            return;
        }
        if let DetailId::Execution(id) = &target.id {
            let Some(execution) = snapshot.access().execution(id) else {
                return;
            };
            let path =
                crate::execution::file(snapshot, execution.activity().activity()).or_else(|| {
                    execution
                        .commands()
                        .find_map(|command| crate::execution::file(snapshot, command.activity()))
                });
            let Some(path) = path else {
                return;
            };
            #[cfg(windows)]
            let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
            #[cfg(not(windows))]
            self.open_path(&crate::ui::file_url(&path.to_string_lossy()));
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
            Turn {
                session: SessionId,
                id: String,
            },
            Execution {
                session: SessionId,
                id: String,
            },
        }

        let base_expansion = self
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
            DetailId::Turn(id) => Resource::Turn {
                session: target.session,
                id: id.clone(),
            },
            DetailId::Execution(id) => Resource::Execution {
                session: target.session,
                id: id.clone(),
            },
        };
        let section_expansion = {
            let prefix = if self.detail_flow_active(pane) {
                match &resource {
                    Resource::Activity { session, id }
                        if !self.detail_mode().is_context()
                            && snapshot.access().round(id).is_some() =>
                    {
                        format!("{}\x1e", self.flow_round_anchor(*session, id))
                    }
                    Resource::Supplementary { session } => {
                        format!("{}\x1e", self.flow_session_anchor(*session))
                    }
                    _ => String::new(),
                }
            } else {
                String::new()
            };
            if prefix.is_empty() {
                base_expansion
            } else {
                base_expansion
                    .iter()
                    .filter_map(|(key, expanded)| {
                        key.strip_prefix(&prefix)
                            .map(|local| (local.to_owned(), *expanded))
                    })
                    .collect()
            }
        };
        let access = self
            .ws
            .session_access(match &resource {
                Resource::Activity { session, .. }
                | Resource::ContextRound { session, .. }
                | Resource::ContextOccurrence { session, .. }
                | Resource::Supplementary { session }
                | Resource::Turn { session, .. }
                | Resource::Execution { session, .. } => *session,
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
                    crate::session::session_content_with_settings(
                        snapshot,
                        &self.detail_settings,
                        &section_expansion,
                    )
                }
            }
            Resource::Turn { id, .. } => {
                let turn = snapshot
                    .access()
                    .turn(id)
                    .ok_or_else(|| "selected turn unavailable".to_owned())?;
                if include_metadata {
                    access
                        .markdown_turn(id)
                        .ok_or_else(|| "selected turn unavailable".to_owned())?
                } else {
                    crate::session::turn_content_with_settings(
                        snapshot,
                        turn,
                        &self.detail_settings,
                        &section_expansion,
                    )
                }
            }
            Resource::Execution { id, .. } => {
                let execution = snapshot
                    .access()
                    .execution(id)
                    .ok_or_else(|| "selected execution unavailable".to_owned())?;
                if include_metadata {
                    access
                        .markdown_execution_detail(id)
                        .ok_or_else(|| "selected execution unavailable".to_owned())?
                } else {
                    crate::session::execution_content_with_settings(
                        snapshot,
                        execution,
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
        if matches!(
            resource,
            Resource::Supplementary { .. } | Resource::Turn { .. } | Resource::Execution { .. }
        ) {
            return Ok(body);
        }
        let summary = match &resource {
            Resource::Supplementary { .. } => Vec::new(),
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
            Resource::Turn { .. } | Resource::Execution { .. } => Vec::new(),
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
            DetailId::Supplementary => true,
            DetailId::Turn(id) => snapshot.access().turn(id).is_some(),
            DetailId::Execution(id) => snapshot.access().execution(id).is_some(),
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
        view.flow.reset_navigation();
        view.viewport.stick_bottom = view.live;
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

    /// The open Answer tab of a pane, if any.
    pub(crate) fn answer_tab_id(&self, pane: crate::bsp::PaneId) -> Option<TabId> {
        self.win
            .tab_strip(pane)?
            .tabs()
            .iter()
            .find(|tab| tab.kind() == TabKind::Answer)
            .map(|tab| tab.id())
    }

    /// The Answer viewport of a pane's Answer tab, for tests and callers that
    /// inspect state without creating it.
    #[cfg(test)]
    pub(crate) fn answer_view(&self, pane: crate::bsp::PaneId) -> Option<&TextViewport> {
        let tab = self.answer_tab_id(pane)?;
        self.win.answers.get(&tab)
    }

    pub(crate) fn answer_viewport(&mut self, pane: crate::bsp::PaneId) -> &mut TextViewport {
        let event = if self.recorded_answer_view(pane).is_some() {
            self.recorded_answer_turn(pane)
                .map(|(session, turn, _)| DetailTarget::new(session, DetailId::Turn(turn.id().into())))
        } else {
            self.answer_session().and_then(|session| {
                let id = self.answer_event()?.id;
                Some(DetailTarget::new(session, DetailId::Demo(id)))
            })
        };
        let tab = self.ensure_answer_tab(pane);
        let viewport = self.win.answers.entry(tab).or_default();
        viewport.show(event);
        viewport
    }

    pub(crate) fn answer_session(&self) -> Option<SessionId> {
        self.default_view_id()
            .and_then(|id| self.win.views.get(id).session)
    }

    pub(crate) fn recorded_answer_view(&self, pane: crate::bsp::PaneId) -> Option<SessionViewId> {
        let view = self
            .pane_session_view(pane)
            .or_else(|| self.default_view_id())?;
        let snapshot = self.view_record(view)?.snapshot()?;
        snapshot.access().turns().next().map(|_| view)
    }

    fn recorded_answer_turn(
        &self,
        pane: crate::bsp::PaneId,
    ) -> Option<(SessionId, crate::session::TurnResource<'_>, bool)> {
        let view = self.recorded_answer_view(pane)?;
        let state = self.win.views.get(view);
        let session = state.session?;
        let snapshot = self.ws.get(session)?.snapshot()?;
        let access = snapshot.access();
        let gev = snapshot.source.starts_with("gev:");
        let turn = state
            .sel
            .filter(|&slot| slot < self.slots(state))
            .and_then(|slot| match self.slot_id(view, slot).id {
                DetailId::Turn(id) => access.turn(&id),
                DetailId::Imported(id) => access
                    .round(&id)
                    .or_else(|| access.round(access.activity(&id)?.owner_round_id()?))?
                    .parent_turn(),
                DetailId::Input { round, .. } => access.round(&round)?.parent_turn(),
                DetailId::Execution(id) => access.execution(&id)?.round()?.parent_turn(),
                _ => None,
            })
            .or_else(|| {
                access
                    .turns()
                    .filter(|turn| {
                        turn.final_answers()
                            .any(|answer| !gev || answer.round().gev_answer_end().is_some())
                    })
                    .last()
            })
            .or_else(|| access.turns().last())?;
        Some((session, turn, gev))
    }

    pub(crate) fn recorded_answer(&self, pane: crate::bsp::PaneId) -> Option<Answer> {
        let (_, turn, gev) = self.recorded_answer_turn(pane)?;
        let answer = turn
            .final_answers()
            .filter(|answer| !gev || answer.round().gev_answer_end().is_some())
            .last()?;
        let Content::Message(message) = answer.semantic().content else {
            return None;
        };
        let text = message.body.parts?.join("\n");
        (!text.is_empty()).then_some(Answer::Markdown(text))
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
