//! Session-wide search over the existing structured documents.
//!
//! Search iterates the session overview and each Round document (or the
//! existing no-Round fallbacks), builds one document at a time, scans its
//! text-bearing blocks and drops it. No combined session document, index or
//! second semantic projection is created. Results name the session, snapshot
//! revision, Flow resource, authoritative Turn/Round identity, section path,
//! block and matching text position.

use super::*;
use crate::session::document::{self, BlockKind, Document, RevealUnit};
use crate::session::flow::{self, FlowPlace};
use crate::session::{Session, TurnResource};
use std::collections::BTreeSet;

const SEARCH_PAGE: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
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
    pub(crate) snippet: String,
    /// Character offsets of the highlighted match within `snippet`.
    pub(crate) highlight: (usize, usize),
}

impl SearchResult {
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
    pub(crate) selected: usize,
    pub(crate) scroll: usize,
    pub(crate) stale: bool,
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
    let text = match kind {
        BlockKind::Section(title) => title.clone(),
        BlockKind::Summary(parts) => parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        BlockKind::ExecutionOutcome(parts) => parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        BlockKind::Metrics(text) | BlockKind::Text(text) => text.clone(),
        BlockKind::Field { key, value, .. } => {
            if value.contains('\n') {
                format!("{key}\n{value}")
            } else {
                format!("{key}  {value}")
            }
        }
        BlockKind::Message { parts, .. } => parts.join("\n"),
        BlockKind::Command { script, .. } => script.clone(),
        BlockKind::Code { text, .. } => text.clone(),
        BlockKind::Diff(diff) => diff.clone(),
    };
    (!text.is_empty()).then_some(text)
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

fn case_insensitive_matches(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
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
    let mut index = 0usize;
    while index < blocks.len() {
        if matches!(blocks[index].kind, BlockKind::Section(_)) {
            index += 1;
            continue;
        }
        if let Some(gate) = blocks[index].gate {
            visible[index] = reveal.is_none_or(|(player, rate)| {
                crate::execution::reveal_complete(
                    session,
                    player,
                    rate,
                    gate.record,
                    gate.unit,
                    gate.units,
                )
            });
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
        let complete = reveal.is_none_or(|(player, rate)| {
            crate::execution::reveal_complete(session, player, rate, spec.record, spec.unit, units)
        });
        for item in &mut visible[start..index] {
            *item = complete;
        }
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
        self.detail_session(pane)
            .or_else(|| {
                self.default_view_id()
                    .and_then(|view| self.win.views.get(view).session)
            })
            .or_else(|| self.ws.default_session_id())
    }

    pub(crate) fn open_session_search(&mut self) -> bool {
        let Some(session) = self.search_target_session() else {
            self.feedback = Some("Search unavailable · no session selected".into());
            return false;
        };
        let Some(record) = self.ws.get(session) else {
            self.feedback = Some("Search unavailable · no recorded session".into());
            return false;
        };
        if record.snapshot().is_none() {
            self.feedback = Some("Search unavailable · no recorded session".into());
            return false;
        }
        let revision = record.snapshot_revision();
        self.session_search = Some(SessionSearchState {
            session,
            revision,
            input: PromptInput::default(),
            submitted: None,
            results: Vec::new(),
            selected: 0,
            scroll: 0,
            stale: false,
        });
        self.feedback = None;
        self.clear_text_selection();
        true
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
                    search.submitted = None;
                    search.results.clear();
                    search.selected = 0;
                    search.scroll = 0;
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
        if let Some(search) = self.session_search.as_mut() {
            search.revision = revision;
            search.submitted = Some(query);
            search.results = results;
            search.selected = 0;
            search.scroll = 0;
            search.stale = false;
        }
    }

    pub(crate) fn handle_session_search_key(&mut self, key: KeyEvent) -> bool {
        if self.session_search.is_none() {
            return false;
        }
        self.invalidate_stale_session_search();
        let Some(search) = self.session_search.as_mut() else {
            return true;
        };
        let has_results = search.submitted.is_some() && !search.results.is_empty();
        match key.code {
            KeyCode::Esc => {
                self.session_search = None;
                return true;
            }
            KeyCode::Enter => {
                if search.submitted.is_none() {
                    self.run_session_search();
                } else if !search.results.is_empty() {
                    self.activate_session_search_selected();
                }
                return true;
            }
            KeyCode::Up if has_results => {
                search.selected = search.selected.saturating_sub(1);
                search.scroll = search.scroll.min(search.selected);
                return true;
            }
            KeyCode::Down if has_results => {
                search.selected = (search.selected + 1).min(search.results.len() - 1);
                if search.selected >= search.scroll.saturating_add(SEARCH_PAGE) {
                    search.scroll = search.selected + 1 - SEARCH_PAGE;
                }
                return true;
            }
            KeyCode::PageUp if has_results => {
                search.selected = search.selected.saturating_sub(SEARCH_PAGE);
                search.scroll = search.scroll.min(search.selected);
                return true;
            }
            KeyCode::PageDown if has_results => {
                search.selected = (search.selected + SEARCH_PAGE).min(search.results.len() - 1);
                if search.selected >= search.scroll.saturating_add(SEARCH_PAGE) {
                    search.scroll = search.selected + 1 - SEARCH_PAGE;
                }
                return true;
            }
            KeyCode::Tab if has_results => {
                search.selected = (search.selected + 1).min(search.results.len() - 1);
                if search.selected >= search.scroll.saturating_add(SEARCH_PAGE) {
                    search.scroll = search.selected + 1 - SEARCH_PAGE;
                }
                return true;
            }
            KeyCode::BackTab if has_results => {
                search.selected = search.selected.saturating_sub(1);
                search.scroll = search.scroll.min(search.selected);
                return true;
            }
            _ => {}
        }
        let before = search.input.text.clone();
        search.input.edit(key);
        if before != search.input.text {
            search.submitted = None;
            search.results.clear();
            search.selected = 0;
            search.scroll = 0;
            search.stale = false;
        }
        true
    }

    pub(crate) fn handle_session_search_mouse(&mut self, m: MouseEvent) {
        if self.session_search.is_none() {
            return;
        }
        self.invalidate_stale_session_search();
        match m.kind {
            MouseEventKind::ScrollUp => {
                if let Some(search) = self.session_search.as_mut() {
                    search.selected = search.selected.saturating_sub(1);
                    search.scroll = search.scroll.min(search.selected);
                }
            }
            MouseEventKind::ScrollDown => {
                if let Some(search) = self.session_search.as_mut() {
                    if !search.results.is_empty() {
                        search.selected =
                            (search.selected + 1).min(search.results.len().saturating_sub(1));
                        if search.selected >= search.scroll.saturating_add(SEARCH_PAGE) {
                            search.scroll = search.selected + 1 - SEARCH_PAGE;
                        }
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let point = (m.column, m.row).into();
                let row = self
                    .hits
                    .session_search_rows
                    .iter()
                    .find(|(rect, _)| rect.contains(point))
                    .map(|(_, index)| *index);
                if let Some(index) = row {
                    let valid = self
                        .session_search
                        .as_ref()
                        .is_some_and(|search| index < search.results.len());
                    if valid {
                        if let Some(search) = self.session_search.as_mut() {
                            search.selected = index;
                        }
                        self.activate_session_search_selected();
                    }
                } else if self
                    .hits
                    .session_search
                    .is_some_and(|rect| !rect.contains(point))
                {
                    self.session_search = None;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn activate_session_search_selected(&mut self) -> bool {
        self.invalidate_stale_session_search();
        let Some(search) = self.session_search.as_ref() else {
            return false;
        };
        let Some(result) = (if search.stale {
            None
        } else {
            search.results.get(search.selected).cloned()
        }) else {
            return false;
        };
        let valid = self.ws.get(result.session).is_some_and(|record| {
            record.snapshot().is_some() && record.snapshot_revision() == result.revision
        });
        if !valid {
            self.invalidate_stale_session_search();
            return false;
        }
        self.session_search = None;
        self.navigate_to_search_result(result);
        true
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
        let is_pinned = |app: &App, pane: crate::bsp::PaneId| {
            app.detail_tab_id(pane).is_some_and(|tab| {
                app.win
                    .details
                    .get(&tab)
                    .is_some_and(|view| view.pinned.is_some())
            })
        };
        let mut targets: Vec<crate::bsp::PaneId> = panes
            .iter()
            .copied()
            .filter(|&pane| app_kind_is_detail(self.kind_in(pane)) && !is_pinned(self, pane))
            .collect();
        if matches!(
            self.kind_in(focused_pane),
            pane::Kind::Wall | pane::Kind::SessionTab(_)
        ) && !is_pinned(self, focused_pane)
        {
            self.set_kind_in(focused_pane, pane::Kind::Detail);
            if !targets.contains(&focused_pane) {
                targets.push(focused_pane);
            }
        }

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
                    view.flow.pending_jump = Some(super::detail::FlowJump { place });
                }
            }
            view.viewport.focus_section_path(&keys);
        }
    }
}

fn app_kind_is_detail(kind: pane::Kind) -> bool {
    kind == pane::Kind::Detail
}
