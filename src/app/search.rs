//! Session-wide search over the existing structured documents and its inline
//! Detail interaction state.
//!
//! Search iterates the session overview and each Round document (or the
//! existing no-Round fallbacks), builds one document at a time, scans its
//! text-bearing blocks and drops it. No combined session document, index or
//! second semantic projection is created. Results name the session, snapshot
//! revision, Flow resource, authoritative Turn/Round identity, section path,
//! block and matching text position.

use super::*;
use crate::execution::{DocHighlights, HighlightInterval, MatchTarget};
use crate::session::document::{self, BlockKind, Document, RevealUnit};
use crate::session::flow::{self, FlowPlace};
use crate::session::{Session, TurnResource};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SearchResource {
    Overview,
    Round(String),
    /// Existing no-Round fallback document for one remaining wall brick.
    Activity(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchResult {
    pub(crate) session: SessionId,
    pub(crate) revision: u64,
    pub(crate) resource: SearchResource,
    pub(crate) turn_id: Option<String>,
    pub(crate) turn_number: Option<usize>,
    pub(crate) round_id: Option<String>,
    pub(crate) round_number: Option<usize>,
    pub(crate) section_key: String,
    pub(crate) section_label: String,
    /// Local section keys from outermost section through the matching section.
    pub(crate) section_path: Vec<String>,
    pub(crate) block_index: usize,
    /// Matching start position as a character offset in the block text.
    pub(crate) match_offset: usize,
    /// Matching length in characters from the block text.
    pub(crate) match_len: usize,
    pub(crate) snippet: String,
    /// Character offsets of the highlighted match within `snippet`.
    pub(crate) highlight: (usize, usize),
}

impl SearchResult {
    #[allow(dead_code)]
    pub(crate) fn identifier(&self) -> String {
        match &self.resource {
            SearchResource::Overview => "Session".into(),
            SearchResource::Round(_) => {
                let round = self.round_number.map_or_else(
                    || self.round_id.clone().unwrap_or_default(),
                    |number| format!("Round {number:02}"),
                );
                match (self.turn_number, self.turn_id.as_deref()) {
                    (Some(number), _) => format!("Turn {number:02} · {round}"),
                    (None, Some(id)) => format!("Turn {id} · {round}"),
                    (None, None) => round,
                }
            }
            SearchResource::Activity(_) => "Activity".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SessionSearchState {
    pub(crate) session: SessionId,
    pub(crate) revision: u64,
    pub(crate) input: PromptInput,
    pub(crate) submitted: Option<String>,
    pub(crate) results: Vec<SearchResult>,
    pub(crate) by_resource: BTreeMap<SearchResource, Vec<usize>>,
    pub(crate) selected: usize,
    pub(crate) stale: bool,
    /// Input focus. The bar remains visible when this is false.
    pub(crate) focused: bool,
    /// Detail pane hosting the inline bar.
    pub(crate) pane: crate::bsp::PaneId,
}

impl SessionSearchState {
    fn rebuild_resource_index(&mut self) {
        self.by_resource.clear();
        for (index, result) in self.results.iter().enumerate() {
            self.by_resource
                .entry(result.resource.clone())
                .or_default()
                .push(index);
        }
    }

    fn clear_results(&mut self) {
        self.submitted = None;
        self.results.clear();
        self.by_resource.clear();
        self.selected = 0;
    }
}

#[derive(Clone)]
struct ResourceMeta {
    resource: SearchResource,
    turn_id: Option<String>,
    turn_number: Option<usize>,
    round_id: Option<String>,
    round_number: Option<usize>,
}

impl ResourceMeta {
    fn overview() -> Self {
        Self {
            resource: SearchResource::Overview,
            turn_id: None,
            turn_number: None,
            round_id: None,
            round_number: None,
        }
    }

    fn round(round: crate::session::RoundResource<'_>) -> Self {
        let turn = round.parent_turn();
        Self {
            resource: SearchResource::Round(round.id().to_owned()),
            turn_id: turn
                .as_ref()
                .map(|turn| turn.id().to_owned())
                .or_else(|| round.turn().map(str::to_owned)),
            turn_number: turn.map(|turn| turn.number()),
            round_id: Some(round.id().to_owned()),
            round_number: Some(round.number()),
        }
    }

    fn activity(session: &Session, id: &str) -> Self {
        let activity = session.access().activity(id);
        let turn: Option<TurnResource<'_>> = activity.and_then(|activity| activity.owner_turn());
        let round = activity.and_then(|activity| activity.owner_round());
        Self {
            resource: SearchResource::Activity(id.to_owned()),
            turn_id: turn
                .as_ref()
                .map(|turn| turn.id().to_owned())
                .or_else(|| activity.and_then(|activity| activity.turn().map(str::to_owned))),
            turn_number: turn.map(|turn| turn.number()),
            round_id: round.as_ref().map(|round| round.id().to_owned()),
            round_number: round.map(|round| round.number()),
        }
    }
}

fn block_text(kind: &BlockKind) -> Option<String> {
    document::block_text(kind)
}

fn reveal_units(kind: &BlockKind, unit: RevealUnit) -> usize {
    let Some(text) = block_text(kind) else {
        return 1;
    };
    match unit {
        RevealUnit::Text | RevealUnit::Output => text.chars().count().saturating_add(16),
        RevealUnit::Lines => text.lines().count().saturating_add(4),
    }
}

fn lower_chars(text: &str) -> Vec<(char, usize, usize)> {
    let mut out = Vec::new();
    for (start, ch) in text.char_indices() {
        let end = start + ch.len_utf8();
        for lower in ch.to_lowercase() {
            out.push((lower, start, end));
        }
    }
    out
}

pub(crate) fn case_insensitive_matches(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let haystack = lower_chars(haystack);
    let mut matches = Vec::new();
    let mut index = 0usize;
    while index + needle.len() <= haystack.len() {
        if haystack[index..index + needle.len()]
            .iter()
            .map(|(ch, _, _)| *ch)
            .eq(needle.iter().copied())
        {
            let start = haystack[index].1;
            let end = haystack[index + needle.len() - 1].2;
            matches.push((start, end));
            index += needle.len();
        } else {
            index += 1;
        }
    }
    matches
}

/// Step through an ordered match list with wrap-around.
pub(crate) fn step_match_index(current: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if forward {
        (current + 1) % len
    } else {
        (current + len - 1) % len
    }
}

fn snippet_for_match(text: &str, start: usize, end: usize) -> (String, (usize, usize)) {
    let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[end..]
        .find('\n')
        .map_or(text.len(), |index| end + index);
    let line = &text[line_start..line_end];
    let trimmed_start = line.len() - line.trim_start().len();
    let trimmed_end = line.trim_end().len().max(trimmed_start);
    let line = &line[trimmed_start..trimmed_end];
    let rel_start = start
        .saturating_sub(line_start + trimmed_start)
        .min(line.len());
    let rel_end = end
        .saturating_sub(line_start + trimmed_start)
        .min(line.len());
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let match_start_char = line[..rel_start].chars().count();
    let match_end_char = line[..rel_end].chars().count();
    const MAX_CHARS: usize = 120;
    const LEAD_CHARS: usize = 32;
    let snippet_start = match_start_char.saturating_sub(LEAD_CHARS);
    let mut snippet_end = (snippet_start + MAX_CHARS).min(chars.len());
    if snippet_end < match_end_char {
        snippet_end = match_end_char.min(chars.len());
    }
    let start_byte = chars
        .get(snippet_start)
        .map_or(line.len(), |(byte, _)| *byte);
    let end_byte = chars.get(snippet_end).map_or(line.len(), |(byte, _)| *byte);
    let mut snippet = String::new();
    if snippet_start > 0 {
        snippet.push('…');
    }
    let prefix_chars = snippet.chars().count();
    snippet.push_str(&line[start_byte..end_byte]);
    if snippet_end < chars.len() {
        snippet.push('…');
    }
    let highlight = (
        prefix_chars + match_start_char.saturating_sub(snippet_start),
        prefix_chars + match_end_char.saturating_sub(snippet_start),
    );
    (snippet, highlight)
}

fn scan_document(
    results: &mut Vec<SearchResult>,
    session_id: SessionId,
    revision: u64,
    query: &str,
    document: &Document,
    meta: &ResourceMeta,
    reveal: Option<(&crate::session::playback::Playback, u32)>,
    session: &Session,
) {
    let blocks = &document.blocks;
    let mut visible = vec![true; blocks.len()];
    let mut run = reveal.map(|(player, rate)| {
        crate::execution::RevealRun::new(session, player, rate, document)
    });
    let mut groups: Vec<(usize, RevealUnit, bool)> = Vec::new();
    let mut gates: Vec<(usize, usize, RevealUnit, usize)> = Vec::new();
    let mut index = 0usize;
    while index < blocks.len() {
        if matches!(blocks[index].kind, BlockKind::Section(_)) {
            index += 1;
            continue;
        }
        if let Some(gate) = blocks[index].gate {
            if run.is_some() {
                visible[index] = false;
                gates.push((index, gate.record, gate.unit, gate.units));
            }
            index += 1;
            continue;
        }
        let Some(spec) = blocks[index].reveal else {
            index += 1;
            continue;
        };
        let start = index;
        let mut units = 0usize;
        while index < blocks.len()
            && !matches!(blocks[index].kind, BlockKind::Section(_))
            && blocks[index].gate.is_none()
            && blocks[index].reveal == Some(spec)
        {
            units = units.saturating_add(reveal_units(&blocks[index].kind, spec.unit));
            index += 1;
        }
        let complete = match run.as_mut() {
            Some(run) => run.plan(spec.record, spec.unit, units),
            None => true,
        };
        groups.push((spec.record, spec.unit, complete));
        for item in &mut visible[start..index] {
            *item = complete;
        }
    }
    for (index, record, unit, units) in gates {
        let matching: Vec<bool> = groups
            .iter()
            .filter(|(group_record, group_unit, _)| {
                *group_record == record && *group_unit == unit
            })
            .map(|(_, _, complete)| *complete)
            .collect();
        visible[index] = match run.as_ref() {
            None => true,
            Some(run) if matching.is_empty() => run.complete_raw(record, unit, units),
            Some(_) => matching.into_iter().all(|complete| complete),
        };
    }

    let mut stack: Vec<(u8, String, String)> = Vec::new();
    for (block_index, block) in blocks.iter().enumerate() {
        if let BlockKind::Section(title) = &block.kind {
            while stack
                .last()
                .is_some_and(|(depth, _, _)| *depth >= block.section_depth)
            {
                stack.pop();
            }
            let key = block.section_key.clone();
            if !key.is_empty() {
                stack.push((block.section_depth, key, title.clone()));
            }
        }
        if !visible[block_index] {
            continue;
        }
        let Some(text) = block_text(&block.kind) else {
            continue;
        };
        let matches = case_insensitive_matches(&text, query);
        if matches.is_empty() {
            continue;
        }
        let (section_key, section_label, section_path) = match stack.last() {
            Some((_, key, label)) => (
                key.clone(),
                label.clone(),
                stack
                    .iter()
                    .map(|(_, key, _)| key.clone())
                    .collect::<Vec<_>>(),
            ),
            None => (
                String::new(),
                match meta.resource {
                    SearchResource::Overview => "Overview".into(),
                    SearchResource::Round(_) => "Round header".into(),
                    SearchResource::Activity(_) => "Activity".into(),
                },
                Vec::new(),
            ),
        };
        for (start, end) in matches {
            let (snippet, highlight) = snippet_for_match(&text, start, end);
            results.push(SearchResult {
                session: session_id,
                revision,
                resource: meta.resource.clone(),
                turn_id: meta.turn_id.clone(),
                turn_number: meta.turn_number,
                round_id: meta.round_id.clone(),
                round_number: meta.round_number,
                section_key: section_key.clone(),
                section_label: section_label.clone(),
                section_path: section_path.clone(),
                block_index,
                match_offset: text[..start].chars().count(),
                match_len: text[start..end].chars().count(),
                snippet,
                highlight,
            });
        }
    }
}

/// Search one installed snapshot without reimporting or building a second
/// semantic projection. Documents are built, scanned and dropped one at a time.
pub(crate) fn search_session(
    session_id: SessionId,
    revision: u64,
    session: &Session,
    query: &str,
    reveal: Option<(&crate::session::playback::Playback, u32)>,
) -> Vec<SearchResult> {
    let mut results = Vec::new();
    if query.is_empty() {
        return results;
    }
    let overview = document::session_overview(session);
    scan_document(
        &mut results,
        session_id,
        revision,
        query,
        &overview,
        &ResourceMeta::overview(),
        reveal,
        session,
    );
    drop(overview);

    let mut round_count = 0usize;
    for round in session.access().rounds() {
        round_count += 1;
        let meta = ResourceMeta::round(round);
        let document = document::round(session, &round);
        scan_document(
            &mut results,
            session_id,
            revision,
            query,
            &document,
            &meta,
            reveal,
            session,
        );
        drop(document);
    }

    if round_count == 0 {
        let mut covered = BTreeSet::new();
        for (_, activity) in document::supplementary_activities(session) {
            covered.insert(activity.id().to_owned());
            if let Some(execution) = session.access().execution(activity.id()) {
                for command in execution.commands() {
                    covered.insert(command.id().to_owned());
                }
            }
        }
        let wall = crate::session::wall_projection(session);
        for id in &wall.bricks {
            if covered.contains(id) {
                continue;
            }
            let Some(view) = session.semantic_activity(id) else {
                continue;
            };
            let document = if let Some(action) = wall.action(id) {
                document::action(session, action)
            } else if let Some(group) = wall.group(id) {
                document::inference(session, group)
            } else {
                document::content(session, &view)
            };
            let meta = ResourceMeta::activity(session, id);
            scan_document(
                &mut results,
                session_id,
                revision,
                query,
                &document,
                &meta,
                reveal,
                session,
            );
        }
    }
    results
}

fn flow_place(resource: &SearchResource) -> Option<FlowPlace> {
    match resource {
        SearchResource::Overview => Some(FlowPlace::Session),
        SearchResource::Round(id) => Some(FlowPlace::Round(id.clone())),
        SearchResource::Activity(_) => None,
    }
}

fn flow_section_path(
    session_key: &str,
    resource: &SearchResource,
    local: &[String],
) -> Vec<String> {
    let prefix = match resource {
        SearchResource::Overview => flow::session_anchor(session_key),
        SearchResource::Round(id) => flow::round_anchor(session_key, id),
        SearchResource::Activity(_) => return local.to_vec(),
    };
    local
        .iter()
        .map(|key| format!("{prefix}\x1e{key}"))
        .collect()
}

impl App {
    fn search_target_session(&self) -> Option<SessionId> {
        let pane = self.win.layout.focus();
        if matches!(
            self.kind_in(pane),
            pane::Kind::Wall | pane::Kind::SessionTab(_)
        ) {
            if let Some(session) = self
                .session_view(pane)
                .and_then(|view| self.win.views.get(view).session)
            {
                return Some(session);
            }
        }
        self.detail_session(pane).or_else(|| {
            self.default_view_id()
                .and_then(|view| self.win.views.get(view).session)
        })
    }

    pub(crate) fn detail_pane_pinned(&self, pane: crate::bsp::PaneId) -> bool {
        self.detail_tab_id(pane).is_some_and(|tab| {
            self.win
                .details
                .get(&tab)
                .is_some_and(|view| view.pinned.is_some())
        })
    }

    fn search_host_pane(&mut self, session: SessionId) -> Option<crate::bsp::PaneId> {
        let focused = self.win.layout.focus();
        let panes: Vec<crate::bsp::PaneId> = self
            .win
            .layout
            .panes(ratatui::layout::Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        let host =
            if self.kind_in(focused) == pane::Kind::Detail && !self.detail_pane_pinned(focused) {
                focused
            } else if let Some(&pane) = panes.iter().find(|&&pane| {
                self.kind_in(pane) == pane::Kind::Detail
                    && !self.detail_pane_pinned(pane)
                    && self.detail_session(pane) == Some(session)
            }) {
                pane
            } else if let Some(&pane) = panes.iter().find(|&&pane| {
                self.kind_in(pane) == pane::Kind::Detail && !self.detail_pane_pinned(pane)
            }) {
                pane
            } else {
                let pane = if self.detail_pane_pinned(focused) {
                    panes
                        .iter()
                        .copied()
                        .find(|&pane| !self.detail_pane_pinned(pane))
                        .unwrap_or(focused)
                } else {
                    focused
                };
                self.set_kind_in(pane, pane::Kind::Detail);
                pane
            };
        if host != focused {
            self.win.layout.set_focus(host);
        }
        Some(host)
    }

    pub(crate) fn open_session_search(&mut self) -> bool {
        self.invalidate_stale_session_search();
        self.blur_notepad_search_focus();
        let Some(session) = self.search_target_session() else {
            self.feedback = Some("Search unavailable · no session selected".into());
            return false;
        };
        let Some(revision) = self
            .ws
            .get(session)
            .filter(|record| record.snapshot().is_some())
            .map(SessionRecord::snapshot_revision)
        else {
            self.feedback = Some("Search unavailable · no recorded session".into());
            return false;
        };
        let Some(pane) = self.search_host_pane(session) else {
            self.feedback = Some("Search unavailable · no Detail pane".into());
            return false;
        };
        if let Some(existing) = self.session_search.as_mut() {
            if existing.session == session {
                existing.focused = true;
                existing.pane = pane;
                self.feedback = None;
                self.clear_text_selection();
                return true;
            }
        }
        if let Some(old) = self.session_search.take() {
            self.closed_searches.insert(old.session, old);
        }
        if let Some(mut saved) = self.closed_searches.remove(&session) {
            saved.focused = true;
            saved.pane = pane;
            if saved.revision != revision {
                if saved.submitted.is_some() || !saved.results.is_empty() {
                    saved.clear_results();
                    saved.stale = true;
                }
                saved.revision = revision;
            }
            saved.input.cursor = saved.input.cursor.min(saved.input.text.len());
            self.session_search = Some(saved);
        } else {
            self.session_search = Some(SessionSearchState {
                session,
                revision,
                input: PromptInput::default(),
                submitted: None,
                results: Vec::new(),
                by_resource: BTreeMap::new(),
                selected: 0,
                stale: false,
                focused: true,
                pane,
            });
        }
        self.feedback = None;
        self.clear_text_selection();
        true
    }

    pub(crate) fn close_session_search(&mut self) {
        if let Some(mut state) = self.session_search.take() {
            state.focused = false;
            self.closed_searches.insert(state.session, state);
        }
    }

    pub(crate) fn search_bar_pane(&self) -> Option<crate::bsp::PaneId> {
        let search = self.session_search.as_ref()?;
        (self.kind_in(search.pane) == pane::Kind::Detail && !self.detail_pane_pinned(search.pane))
            .then_some(search.pane)
    }

    /// Invalidate result metadata after the session snapshot revision changed.
    /// Query text is kept so explicit resubmission costs one bounded search.
    pub(crate) fn invalidate_stale_session_search(&mut self) {
        let Some(search) = self.session_search.as_ref() else {
            return;
        };
        let stale = self.ws.get(search.session).is_none_or(|record| {
            record.snapshot().is_none() || record.snapshot_revision() != search.revision
        });
        if stale {
            if let Some(search) = self.session_search.as_mut() {
                if search.submitted.is_some() || !search.results.is_empty() {
                    search.clear_results();
                    search.stale = true;
                }
            }
        }
    }

    pub(crate) fn run_session_search(&mut self) {
        let Some((session, query)) = self
            .session_search
            .as_ref()
            .map(|search| (search.session, search.input.text.iter().collect::<String>()))
        else {
            return;
        };
        let Some(record) = self.ws.get(session) else {
            self.invalidate_stale_session_search();
            return;
        };
        let Some(snapshot) = record.snapshot() else {
            self.invalidate_stale_session_search();
            return;
        };
        let revision = record.snapshot_revision();
        let reveal = record
            .playback()
            .map(|player| (player, self.win.reveal_rate));
        let results = search_session(session, revision, snapshot, &query, reveal);
        let first = if let Some(search) = self.session_search.as_mut() {
            search.revision = revision;
            search.submitted = Some(query);
            search.results = results;
            search.rebuild_resource_index();
            search.selected = 0;
            search.stale = false;
            search.results.first().cloned()
        } else {
            None
        };
        if let Some(result) = first {
            self.navigate_to_search_result(result);
        }
    }

    pub(crate) fn search_step(&mut self, forward: bool) -> bool {
        self.invalidate_stale_session_search();
        let result = {
            let Some(search) = self.session_search.as_mut() else {
                return false;
            };
            if search.submitted.is_none() || search.results.is_empty() {
                return false;
            }
            let len = search.results.len();
            search.selected = step_match_index(search.selected, len, forward);
            search.results[search.selected].clone()
        };
        self.navigate_to_search_result(result);
        true
    }

    pub(crate) fn handle_session_search_key(&mut self, key: KeyEvent) -> bool {
        let Some(focused) = self.session_search.as_ref().map(|search| search.focused) else {
            return false;
        };
        if !focused {
            return false;
        }
        self.invalidate_stale_session_search();
        if self.session_search.is_none() {
            return true;
        }
        if key.code == KeyCode::Esc {
            if let Some(search) = self.session_search.as_mut() {
                search.focused = false;
            }
            return true;
        }
        if key.code == KeyCode::Enter {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.search_step(false);
            } else {
                let unsubmitted = self
                    .session_search
                    .as_ref()
                    .is_none_or(|search| search.submitted.is_none() || search.results.is_empty());
                if unsubmitted {
                    self.run_session_search();
                } else {
                    self.search_step(true);
                }
            }
            return true;
        }
        if key.code == KeyCode::Up {
            self.search_step(false);
            return true;
        }
        if key.code == KeyCode::Down {
            self.search_step(true);
            return true;
        }
        let Some(search) = self.session_search.as_mut() else {
            return true;
        };
        let before = search.input.text.clone();
        search.input.edit(key);
        if before != search.input.text {
            search.clear_results();
            search.stale = false;
        }
        true
    }

    /// Handle inline bar controls. Returns true when the event was consumed by
    /// the bar; clicks elsewhere only release input focus and continue normally.
    pub(crate) fn handle_session_search_mouse(&mut self, m: MouseEvent) -> bool {
        if self.session_search.is_none() {
            return false;
        }
        let point: ratatui::layout::Position = (m.column, m.row).into();
        if let Some(bar) = self.hits.search_bar {
            if bar.rect.contains(point) {
                if let Some(search) = self.session_search.as_mut() {
                    search.focused = true;
                    search.pane = bar.pane;
                }
                self.win.layout.set_focus(bar.pane);
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        if bar.close.contains(point) {
                            self.close_session_search();
                        } else if bar.prev.contains(point) {
                            self.search_step(false);
                        } else if bar.next.contains(point) {
                            self.search_step(true);
                        } else if bar.query.contains(point) {
                            // The bar already took input focus above.
                        }
                        return true;
                    }
                    MouseEventKind::ScrollUp => {
                        self.search_step(false);
                        return true;
                    }
                    MouseEventKind::ScrollDown => {
                        self.search_step(true);
                        return true;
                    }
                    _ => return true,
                }
            }
        }
        if matches!(m.kind, MouseEventKind::Down(_)) {
            if let Some(search) = self.session_search.as_mut() {
                search.focused = false;
            }
        }
        false
    }

    #[allow(dead_code)]
    pub(crate) fn activate_session_search_selected(&mut self) -> bool {
        self.invalidate_stale_session_search();
        let result = self.session_search.as_ref().and_then(|search| {
            if search.stale {
                None
            } else {
                search.results.get(search.selected).cloned()
            }
        });
        let Some(result) = result else {
            return false;
        };
        let valid = self.ws.get(result.session).is_some_and(|record| {
            record.snapshot().is_some() && record.snapshot_revision() == result.revision
        });
        if !valid {
            self.invalidate_stale_session_search();
            return false;
        }
        self.navigate_to_search_result(result);
        true
    }

    pub(crate) fn search_highlights_for(&self, resource: &SearchResource) -> DocHighlights {
        let mut highlights = DocHighlights::default();
        let Some(search) = self.session_search.as_ref() else {
            return highlights;
        };
        if search.stale || search.submitted.is_none() {
            return highlights;
        }
        let Some(indices) = search.by_resource.get(resource) else {
            return highlights;
        };
        for &index in indices {
            let Some(result) = search.results.get(index) else {
                continue;
            };
            if result.revision != search.revision {
                continue;
            }
            highlights.insert(
                result.block_index,
                HighlightInterval {
                    start: result.match_offset,
                    end: result.match_offset.saturating_add(result.match_len.max(1)),
                    current: index == search.selected,
                },
            );
        }
        highlights
    }

    pub(crate) fn flow_search_highlights(&self, place: &FlowPlace) -> DocHighlights {
        match place {
            FlowPlace::Session => self.search_highlights_for(&SearchResource::Overview),
            FlowPlace::Round(id) => self.search_highlights_for(&SearchResource::Round(id.clone())),
        }
    }

    pub(crate) fn detail_search_highlights(&self, pane: crate::bsp::PaneId) -> DocHighlights {
        if self.detail_pane_pinned(pane) {
            return DocHighlights::default();
        }
        let Some(target) = self.detail_id(pane) else {
            return DocHighlights::default();
        };
        let Some(record) = self.ws.get(target.session) else {
            return DocHighlights::default();
        };
        let Some(snapshot) = record.snapshot() else {
            return DocHighlights::default();
        };
        let resource = match &target.id {
            DetailId::Supplementary => SearchResource::Overview,
            DetailId::Imported(id) => {
                if !self.detail_mode().is_context() && snapshot.access().round(id).is_some() {
                    SearchResource::Round(id.clone())
                } else {
                    SearchResource::Activity(id.clone())
                }
            }
            DetailId::Demo(_)
            | DetailId::Input { .. }
            | DetailId::Turn(_)
            | DetailId::Execution(_) => return DocHighlights::default(),
        };
        self.search_highlights_for(&resource)
    }

    fn navigate_to_search_result(&mut self, result: SearchResult) {
        let session = result.session;
        let session_key = session.to_string();
        let place = flow_place(&result.resource);
        let Some(view_id) = self
            .session_view(self.win.layout.focus())
            .filter(|&view| self.view_session_binding(view) == Some(session))
            .or_else(|| {
                self.default_view_id()
                    .filter(|&view| self.view_session_binding(view) == Some(session))
            })
            .or_else(|| {
                self.win
                    .views
                    .ids()
                    .find(|&view| self.view_session_binding(view) == Some(session))
            })
        else {
            return;
        };
        if self.win.views.get(view_id).mode != WallMode::Round {
            self.switch_wall_mode_in(view_id, WallMode::Round);
        }
        let slot = match &result.resource {
            SearchResource::Round(id) => self
                .ws
                .get(session)
                .and_then(|record| record.projection().brick_slot(id)),
            SearchResource::Overview | SearchResource::Activity(_) => None,
        };
        self.win
            .views
            .get_mut(view_id)
            .state_mut(WallMode::Round)
            .sel = slot;
        self.note_session_input(view_id);

        let focused_pane = self.win.layout.focus();
        let panes: Vec<crate::bsp::PaneId> = self
            .win
            .layout
            .panes(ratatui::layout::Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        let mut targets: Vec<crate::bsp::PaneId> = panes
            .iter()
            .copied()
            .filter(|&pane| {
                self.kind_in(pane) == pane::Kind::Detail && !self.detail_pane_pinned(pane)
            })
            .collect();
        if matches!(
            self.kind_in(focused_pane),
            pane::Kind::Wall | pane::Kind::SessionTab(_)
        ) && !self.detail_pane_pinned(focused_pane)
        {
            self.set_kind_in(focused_pane, pane::Kind::Detail);
            if !targets.contains(&focused_pane) {
                targets.push(focused_pane);
            }
        }
        let target = MatchTarget {
            block_index: result.block_index,
            match_offset: result.match_offset,
            match_len: result.match_len,
            place: place.clone(),
        };
        for pane in targets {
            let flow_active = self.detail_flow_active(pane);
            let _ = self.prepare_detail(pane);
            let keys = if flow_active {
                flow_section_path(&session_key, &result.resource, &result.section_path)
            } else {
                result.section_path.clone()
            };
            let view = self.detail_view_mut(pane);
            if view.pinned.is_some() {
                continue;
            }
            view.live = false;
            if flow_active {
                if let Some(place) = place.clone() {
                    if !view.flow.initialized || view.flow.place != place {
                        view.flow.pending_jump = Some(super::detail::FlowJump { place });
                    }
                }
            }
            view.viewport.search_match = Some(target.clone());
            view.viewport.focus_section_path(&keys);
        }
    }
}
