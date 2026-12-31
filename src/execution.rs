//! Presentation of semantic activities. Raw records stay in expanded metadata.
use crate::appearance::{DetailPalette, Palette, Tone};
use crate::data::{Answer, Kind as Brick, Status};
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use crate::session::{
    document,
    flow::{self, FlowPlace},
    semantic::{self, Content, Generic, Role, SemanticActivity},
    Activity, Evidence, Link, Occurrence, Session,
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

mod reveal;
use reveal::{Reveal, RevealSchedule, Unit};
#[cfg(test)]
pub(crate) const MAX_REVEAL_RECORD_LAG: usize = reveal::MAX_RECORD_LAG;

pub(crate) fn clean(line: &str) -> String {
    line.replace('\t', "    ")
        .chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect()
}

#[allow(dead_code)]
pub(crate) fn title(view: &SemanticActivity<'_>) -> String {
    clean(view.presentation_label())
}

pub(crate) fn title_for(session: &Session, view: &SemanticActivity<'_>) -> String {
    clean(&document::presentation_label(session, view))
}

/// Model rounds have a dot of their own. All other slots retain their activity glyph.
pub(crate) fn brick(content: &Content<'_>) -> Option<(Brick, Tone)> {
    Some(match content {
        Content::Message(m) => message_brick(m.role),
        Content::Model(m) => {
            return m
                .outputs
                .iter()
                .any(|output| output.role == Role::FinalAnswer)
                .then_some((Brick::Answer, Tone::Output));
        }
        Content::Tool(_) => (Brick::Exec, Tone::Medium),
        Content::Shell(_) => (Brick::Shell, Tone::Medium),
        Content::Files(_) => (Brick::WriteFile, Tone::Medium),
        Content::Generic(Generic::Retrieval { .. }) => (Brick::ReadFile, Tone::Medium),
        Content::Generic(Generic::Compaction { .. }) => (Brick::Context, Tone::Medium),
        Content::Generic(Generic::Child { .. }) => (Brick::Spawn, Tone::Medium),
    })
}

fn message_brick(role: Role) -> (Brick, Tone) {
    match role {
        Role::BaseInstructions | Role::System | Role::Developer => (Brick::Context, Tone::Input),
        Role::User => (Brick::Question, Tone::Input),
        Role::FinalAnswer => (Brick::Answer, Tone::Output),
        Role::Assistant | Role::Commentary => (Brick::Think, Tone::Output),
        Role::Other => (Brick::Think, Tone::Medium),
    }
}

pub(crate) fn input_brick(item: &Occurrence) -> (Brick, Tone) {
    match item.role.as_str() {
        "function_call" | "custom_tool_call" | "tool_call" => (Brick::Exec, Tone::Medium),
        "custom_tool_call_output"
        | "function_call_output"
        | "tool_output"
        | "tool"
        | "result"
        | "retrieval" => (Brick::ReadFile, Tone::Medium),
        "reasoning" => (Brick::Think, Tone::Output),
        _ => message_brick(Session::role(item)),
    }
}

impl From<semantic::Status> for Status {
    fn from(value: semantic::Status) -> Self {
        match value {
            semantic::Status::Unknown => Self::Unknown,
            semantic::Status::Running => Self::Running,
            semantic::Status::Incomplete => Self::Incomplete,
            semantic::Status::Completed => Self::Completed,
            semantic::Status::Failed => Self::Failed,
            semantic::Status::Cancelled => Self::Cancelled,
        }
    }
}

fn parent(link: &Link) -> Option<(&str, Evidence)> {
    match link {
        Link::Parent { parent, evidence } => Some((parent, *evidence)),
        Link::RequestedBy(id) => Some((id, Evidence::Recorded)),
        _ => None,
    }
}

fn text(lines: &mut Vec<String>, value: &str) {
    lines.extend(
        value
            .split('\n')
            .map(|line| line.trim_end_matches('\r').to_owned()),
    );
}

pub(crate) struct DetailSection {
    pub key: String,
    pub line: usize,
    pub collapsed: bool,
}

pub(crate) struct GroupedDetail {
    pub lines: Vec<Line<'static>>,
    pub maps: Vec<LineMap>,
    pub pending: bool,
    pub sections: Vec<DetailSection>,
}

/// Minimal positional mapping for one rendered line: which source document
/// block it came from, and which character of that block each displayed
/// character maps to. Synthetic characters (section markers, labels) map to
/// `None`. This is transient presentation state and is never serialized.
#[derive(Clone, Debug, Default)]
pub(crate) struct LineMap {
    pub(crate) block: usize,
    pub(crate) source: Vec<Option<usize>>,
}

impl LineMap {
    pub(crate) fn synthetic() -> Self {
        Self {
            block: usize::MAX,
            source: Vec::new(),
        }
    }

    fn mapped(block: usize, source: Vec<Option<usize>>) -> Self {
        Self { block, source }
    }

    fn sync_len(&mut self, chars: usize) {
        if self.source.len() > chars {
            self.source.truncate(chars);
        } else if self.source.len() < chars {
            self.source.resize(chars, None);
        }
    }
}

/// A search match interval in a source block, in character offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HighlightInterval {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) current: bool,
}

/// Highlight intervals for one rendered document, grouped by source block.
#[derive(Clone, Debug, Default)]
pub(crate) struct DocHighlights {
    pub(crate) blocks: BTreeMap<usize, Vec<HighlightInterval>>,
}

impl DocHighlights {
    pub(crate) fn insert(&mut self, block: usize, interval: HighlightInterval) {
        self.blocks.entry(block).or_default().push(interval);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub(crate) fn spans(&self, block: usize) -> Option<&[HighlightInterval]> {
        self.blocks.get(&block).map(Vec::as_slice)
    }
}

/// Exact search match target passed from navigation to the next draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MatchTarget {
    pub(crate) block_index: usize,
    pub(crate) match_offset: usize,
    pub(crate) match_len: usize,
    pub(crate) place: Option<FlowPlace>,
}

/// Locate the rendered line and displayed character index for a source block
/// match. Returns `None` when the block or offset is not rendered in this view.
pub(crate) fn locate_match(maps: &[LineMap], target: &MatchTarget) -> Option<(usize, usize)> {
    let end = target.match_offset.saturating_add(target.match_len.max(1));
    for (line_index, map) in maps.iter().enumerate() {
        if map.block != target.block_index {
            continue;
        }
        for (char_index, source) in map.source.iter().enumerate() {
            if source.is_some_and(|offset| offset >= target.match_offset && offset < end) {
                return Some((line_index, char_index));
            }
        }
    }
    None
}

/// Apply transient highlight styles to rendered lines using the positional
/// map. Layout text is unchanged; only matched character spans are restyled.
pub(crate) fn apply_line_highlights(
    lines: &mut [Line<'static>],
    maps: &[LineMap],
    highlights: &DocHighlights,
    current: Style,
    secondary: Style,
) {
    if highlights.is_empty() {
        return;
    }
    for (line, map) in lines.iter_mut().zip(maps.iter()) {
        let Some(spans) = highlights.spans(map.block) else {
            continue;
        };
        if spans.is_empty() {
            continue;
        }
        let mut char_index = 0usize;
        let mut new_spans: Vec<Span<'static>> = Vec::new();
        let mut changed = false;
        for span in &line.spans {
            let mut buf = String::new();
            let mut buf_style: Option<Style> = None;
            for ch in span.content.chars() {
                let source = map.source.get(char_index).copied().flatten();
                let mut style = span.style;
                if let Some(source) = source {
                    let mut current_hit = false;
                    let mut any_hit = false;
                    for interval in spans {
                        if source >= interval.start && source < interval.end {
                            any_hit = true;
                            if interval.current {
                                current_hit = true;
                                break;
                            }
                        }
                    }
                    if any_hit {
                        style = style.patch(if current_hit { current } else { secondary });
                    }
                }
                if buf_style != Some(style) {
                    if !buf.is_empty() {
                        new_spans.push(Span::styled(std::mem::take(&mut buf), buf_style.unwrap()));
                    }
                    buf_style = Some(style);
                    changed |= style != span.style;
                }
                buf.push(ch);
                char_index += 1;
            }
            if !buf.is_empty() {
                new_spans.push(Span::styled(buf, buf_style.unwrap_or(span.style)));
            }
        }
        if changed {
            *line = Line::from(new_spans).style(line.style);
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WrappedCell {
    pub x: u16,
    pub width: u16,
    pub char_start: usize,
    pub char_end: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WrappedRow {
    pub cells: Vec<WrappedCell>,
}

/// Lay out one logical line into visual wrapped rows, matching ratatui's
/// Paragraph WordWrapper behavior with `trim: false`. Used by search and
/// document-anchored Detail selection.
pub(crate) fn wrapped_rows(line: &Line<'static>, width: u16) -> Vec<WrappedRow> {
    if width == 0 {
        return vec![WrappedRow::default()];
    }
    #[derive(Clone)]
    struct G {
        start: usize,
        end: usize,
        width: u16,
        whitespace: bool,
    }
    let mut graphemes: Vec<G> = Vec::new();
    let mut char_index = 0usize;
    for span in &line.spans {
        for symbol in
            unicode_segmentation::UnicodeSegmentation::graphemes(span.content.as_ref(), true)
        {
            let chars = symbol.chars().count();
            let width = symbol_width(symbol);
            let whitespace = symbol == "\u{200b}"
                || (symbol.chars().all(char::is_whitespace) && symbol != "\u{00a0}");
            graphemes.push(G {
                start: char_index,
                end: char_index + chars,
                width,
                whitespace,
            });
            char_index += chars;
        }
    }
    let max = width;
    let mut rows: Vec<Vec<G>> = Vec::new();
    let mut pending_line: Vec<G> = Vec::new();
    let mut pending_word: Vec<G> = Vec::new();
    let mut pending_whitespace: std::collections::VecDeque<G> = std::collections::VecDeque::new();
    let mut line_width = 0u16;
    let mut word_width = 0u16;
    let mut whitespace_width = 0u16;
    let mut non_whitespace_previous = false;
    for g in graphemes {
        let symbol_width = g.width;
        if symbol_width > max {
            continue;
        }
        let is_whitespace = g.whitespace;
        let word_found = non_whitespace_previous && is_whitespace;
        let untrimmed_overflow =
            pending_line.is_empty() && word_width + whitespace_width + symbol_width > max;
        if word_found || untrimmed_overflow {
            // `trim: false` always retains whitespace, even at the start of a
            // line; this mirrors ratatui's WordWrapper packing exactly.
            pending_line.extend(pending_whitespace.drain(..));
            line_width += whitespace_width;
            pending_line.append(&mut pending_word);
            line_width += word_width;
            whitespace_width = 0;
            word_width = 0;
        }
        let line_full = line_width >= max;
        let pending_word_overflow =
            symbol_width > 0 && line_width + whitespace_width + word_width >= max;
        if line_full || pending_word_overflow {
            let mut remaining_width = max.saturating_sub(line_width);
            rows.push(std::mem::take(&mut pending_line));
            line_width = 0;
            while let Some(front) = pending_whitespace.front() {
                if front.width > remaining_width {
                    break;
                }
                whitespace_width -= front.width;
                remaining_width -= front.width;
                pending_whitespace.pop_front();
            }
            if is_whitespace && pending_whitespace.is_empty() {
                continue;
            }
        }
        if is_whitespace {
            whitespace_width += symbol_width;
            pending_whitespace.push_back(g);
        } else {
            word_width += symbol_width;
            pending_word.push(g);
        }
        non_whitespace_previous = !is_whitespace;
    }
    pending_line.extend(pending_whitespace.drain(..));
    pending_line.append(&mut pending_word);
    if !pending_line.is_empty() {
        rows.push(pending_line);
    } else if rows.is_empty() {
        rows.push(Vec::new());
    }
    rows.into_iter()
        .map(|row| {
            let mut x = 0u16;
            let cells = row
                .into_iter()
                .map(|g| {
                    let cell = WrappedCell {
                        x,
                        width: g.width,
                        char_start: g.start,
                        char_end: g.end,
                    };
                    x = x.saturating_add(g.width);
                    cell
                })
                .collect();
            WrappedRow { cells }
        })
        .collect()
}

/// Stable identity of one prepared non-Flow Detail document. The selection
/// key already carries session/resource identity, snapshot revision, target,
/// settings, metadata expansion, disclosure/reveal state and layout width;
/// the remaining fields cover presentation and playback/live content inputs
/// that do not affect the selection document identity.
#[derive(Clone, PartialEq)]
pub(crate) struct DetailDocumentKey {
    pub(crate) selection: crate::selection::DetailDocKey,
    pub(crate) context: bool,
    pub(crate) palette: Palette,
    pub(crate) focused: Option<String>,
    pub(crate) reveal: Option<DetailRevealKey>,
    pub(crate) live_seconds: Option<u64>,
    pub(crate) event_index: usize,
}

/// One non-Flow Detail document and its selection text. Built once until its
/// key changes; search highlighting and viewport scrolling stay transient.
pub(crate) struct DetailDocument {
    pub(crate) key: DetailDocumentKey,
    pub(crate) lines: Vec<Line<'static>>,
    pub(crate) maps: Vec<LineMap>,
    pub(crate) sections: Vec<DetailSection>,
    pub(crate) pending: bool,
    pub(crate) logical_lines: Arc<Vec<String>>,
    pub(crate) header_lines: Vec<document::SummaryHeaderLine>,
}

impl DetailDocument {
    pub(crate) fn new(
        key: DetailDocumentKey,
        lines: Vec<Line<'static>>,
        maps: Vec<LineMap>,
        sections: Vec<DetailSection>,
        pending: bool,
        header_lines: Vec<document::SummaryHeaderLine>,
    ) -> Self {
        let logical_lines = Arc::new(
            lines
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect()
                })
                .collect(),
        );
        Self {
            key,
            lines,
            maps,
            sections,
            pending,
            logical_lines,
            header_lines,
        }
    }

    #[cfg(test)]
    pub(crate) fn retained_bytes(&self) -> usize {
        let text: usize = self
            .lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.len())
            .sum();
        let maps: usize = self
            .maps
            .iter()
            .map(|map| map.source.len() * std::mem::size_of::<Option<usize>>())
            .sum();
        let logical: usize = self
            .logical_lines
            .iter()
            .map(|line| line.len())
            .sum::<usize>()
            + self.logical_lines.len() * std::mem::size_of::<String>();
        let sections: usize = self
            .sections
            .iter()
            .map(|section| section.key.len() + std::mem::size_of::<DetailSection>())
            .sum();
        let header: usize = self
            .header_lines
            .iter()
            .map(|line| {
                line.parts
                    .iter()
                    .map(|part| part.text.len())
                    .sum::<usize>()
                    + line.parts.len().saturating_sub(1) * " · ".len()
                    + std::mem::size_of::<document::SummaryHeaderLine>()
            })
            .sum();
        text + maps
            + logical
            + sections
            + header
            + self.lines.len() * std::mem::size_of::<Line<'static>>()
            + self.maps.len() * std::mem::size_of::<LineMap>()
    }
}

/// Wrapped geometry for one document at one width. The per-line wrapped rows
/// are reused for painting, search row lookup and selection hit mapping.
pub(crate) struct DetailLayout {
    pub(crate) width: u16,
    pub(crate) heights: Vec<usize>,
    pub(crate) starts: Vec<usize>,
    pub(crate) rows: Vec<Vec<WrappedRow>>,
    pub(crate) content_rows: usize,
}

impl DetailLayout {
    fn build(doc: &DetailDocument, width: u16) -> Self {
        let rows = if width == 0 {
            vec![Vec::new(); doc.lines.len()]
        } else {
            doc.lines
                .iter()
                .map(|line| wrapped_rows(line, width))
                .collect()
        };
        let heights: Vec<usize> = rows.iter().map(Vec::len).collect();
        let mut starts = Vec::with_capacity(heights.len());
        let mut total = 0usize;
        for height in &heights {
            starts.push(total);
            total += height;
        }
        Self {
            width,
            heights,
            starts,
            rows,
            content_rows: total,
        }
    }

    pub(crate) fn row_for_char(&self, line: usize, target: usize) -> usize {
        let Some(rows) = self.rows.get(line) else {
            return 0;
        };
        rows.iter()
            .position(|row| {
                row.cells
                    .iter()
                    .any(|cell| target >= cell.char_start && target < cell.char_end)
            })
            .unwrap_or_else(|| rows.len().saturating_sub(1))
    }

    #[cfg(test)]
    pub(crate) fn retained_bytes(&self) -> usize {
        let cells: usize = self
            .rows
            .iter()
            .flat_map(|rows| rows.iter())
            .map(|row| {
                row.cells.len() * std::mem::size_of::<WrappedCell>()
                    + std::mem::size_of::<WrappedRow>()
            })
            .sum();
        cells
            + self.heights.len() * std::mem::size_of::<usize>()
            + self.starts.len() * std::mem::size_of::<usize>()
            + self.rows.len() * std::mem::size_of::<Vec<WrappedRow>>()
    }
}

/// Non-Flow Detail cache owned by one Detail tab. At most one document and two
/// width layouts (outer width and scrollbar-reduced width) are retained. The
/// owning view's removal or session purge drops the whole cache; navigation
/// replaces the single document rather than accumulating revisions.
#[derive(Default)]
pub(crate) struct DetailCache {
    document: Option<Arc<DetailDocument>>,
    layouts: Vec<Arc<DetailLayout>>,
    #[cfg(test)]
    document_builds: usize,
    #[cfg(test)]
    layout_builds: usize,
}

impl DetailCache {
    pub(crate) fn clear(&mut self) {
        self.document = None;
        self.layouts.clear();
    }

    pub(crate) fn has_document(&self) -> bool {
        self.document.is_some()
    }

    pub(crate) fn document(&self, key: &DetailDocumentKey) -> Option<Arc<DetailDocument>> {
        self.document
            .as_ref()
            .filter(|document| &document.key == key)
            .cloned()
    }

    pub(crate) fn install_document(&mut self, document: Arc<DetailDocument>) {
        self.document = Some(document);
        self.layouts.clear();
        #[cfg(test)]
        {
            self.document_builds += 1;
        }
    }

    pub(crate) fn layout(
        &mut self,
        document: &Arc<DetailDocument>,
        width: u16,
    ) -> Arc<DetailLayout> {
        if self
            .document
            .as_ref()
            .is_some_and(|cached| Arc::ptr_eq(cached, document))
        {
            if let Some(layout) = self.layouts.iter().find(|layout| layout.width == width) {
                return layout.clone();
            }
        }
        let layout = Arc::new(DetailLayout::build(document, width));
        if self
            .document
            .as_ref()
            .is_some_and(|cached| Arc::ptr_eq(cached, document))
        {
            self.layouts.push(layout.clone());
            if self.layouts.len() > 2 {
                self.layouts.remove(0);
            }
            #[cfg(test)]
            {
                self.layout_builds += 1;
            }
        }
        layout
    }

    #[cfg(test)]
    pub(crate) fn retained_bytes(&self) -> usize {
        let document = self
            .document
            .as_ref()
            .map_or(0, |document| document.retained_bytes());
        let layouts: usize = self
            .layouts
            .iter()
            .map(|layout| layout.retained_bytes())
            .sum();
        document + layouts
    }

    #[cfg(test)]
    pub(crate) fn document_builds(&self) -> usize {
        self.document_builds
    }

    #[cfg(test)]
    pub(crate) fn layout_builds(&self) -> usize {
        self.layout_builds
    }

    #[cfg(test)]
    pub(crate) fn cached_layout_count(&self) -> usize {
        self.layouts.len()
    }
}

/// Locate the visual row of a character index inside one wrapped line,
/// matching ratatui's Paragraph WordWrapper behavior with `trim: false`.
pub(crate) fn wrapped_row_for_char(line: &Line<'static>, width: u16, target: usize) -> usize {
    if width == 0 {
        return 0;
    }
    let rows = wrapped_rows(line, width);
    rows.iter()
        .position(|row| {
            row.cells
                .iter()
                .any(|g| target >= g.char_start && target < g.char_end)
        })
        .unwrap_or_else(|| rows.len().saturating_sub(1))
}

fn symbol_width(symbol: &str) -> u16 {
    let mut width = unicode_width::UnicodeWidthStr::width(symbol) as u16;
    width = width.saturating_add(
        symbol
            .chars()
            .filter(|c| matches!(*c, '\u{FF9E}' | '\u{FF9F}'))
            .count() as u16,
    );
    width
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DetailRevealKey {
    open: bool,
    playing: bool,
    elapsed_ns: u128,
    rate: u32,
}

pub(crate) fn detail_reveal_key(
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
) -> Option<DetailRevealKey> {
    player.map(|player| DetailRevealKey {
        open: player.open().is_some(),
        playing: player.playing(),
        elapsed_ns: player.elapsed().as_nanos(),
        rate,
    })
}

/// Borrowed inputs shared by all bounded Flow document preparations in one
/// draw. It never owns or clones the session snapshot.
///
/// Live Detail auto-unfold of the current section (Fold/Hide included,
/// nothing stored; live off restores configured presentation exactly).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoReveal {
    Off,
    /// Genuinely live session: current is the last section.
    Current,
    /// Recorded playback: current is the section at this reveal frontier
    /// (1-based record line last delivered).
    Frontier(usize),
}

pub(crate) struct FlowContext<'a> {
    pub(crate) session: &'a Session,
    pub(crate) session_key: &'a str,
    pub(crate) revision: u64,
    pub(crate) settings: &'a DetailSettings,
    pub(crate) expansion: &'a BTreeMap<String, bool>,
    pub(crate) reveals: &'a BTreeSet<String>,
    pub(crate) focused: Option<&'a str>,
    pub(crate) palette: &'a Palette,
    pub(crate) player: Option<&'a crate::session::playback::Playback>,
    pub(crate) rate: u32,
    /// Live Detail: temporarily unfold the current section of this place.
    /// `Off` outside live mode, so configured presentation applies exactly
    /// as stored.
    pub(crate) auto_reveal_place: Option<FlowPlace>,
    pub(crate) auto_reveal: AutoReveal,
}

impl FlowContext<'_> {
    fn reveal_key(&self) -> Option<DetailRevealKey> {
        detail_reveal_key(self.player, self.rate)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct FlowDocKey {
    resource: FlowPlace,
    revision: u64,
    settings: DetailSettings,
    focused: Option<String>,
    expansion: BTreeMap<String, bool>,
    section_reveals: BTreeSet<String>,
    reveal: Option<DetailRevealKey>,
    palette: Palette,
    auto_reveal_current: bool,
}

struct FlowDoc {
    key: FlowDocKey,
    lines: Vec<Line<'static>>,
    maps: Vec<LineMap>,
    sections: Vec<DetailSection>,
    pending: bool,
    layout_width: Option<u16>,
    heights: Vec<usize>,
    starts: Vec<usize>,
    content_rows: usize,
}

struct FlowBuiltDoc {
    lines: Vec<Line<'static>>,
    maps: Vec<LineMap>,
    sections: Vec<DetailSection>,
    pending: bool,
}

pub(crate) struct FlowSectionHit {
    pub(crate) key: String,
    pub(crate) row: usize,
    pub(crate) height: usize,
}

/// Visible draw window assembled from the current and neighboring per-resource
/// documents. It holds only the lines needed to paint the viewport.
pub(crate) struct FlowWindow {
    pub(crate) lines: Vec<Line<'static>>,
    /// (place, local logical line index in that place's document, source map)
    pub(crate) maps: Vec<(FlowPlace, usize, LineMap)>,
    pub(crate) scroll_rows: usize,
    pub(crate) sections: Vec<FlowSectionHit>,
}

pub(crate) struct FlowPrepared {
    pub(crate) serial: u64,
    pub(crate) active_round: Option<String>,
    pub(crate) pending: bool,
    pub(crate) underfilled: bool,
}

#[derive(Default)]
pub(crate) struct FlowCache {
    session_key: Option<String>,
    docs: Vec<FlowDoc>,
    window: Option<FlowWindow>,
    sections: Vec<(String, bool)>,
    next_serial: u64,
    change_serial: u64,
    last_prepare_round_docs: usize,
}

fn flow_metadata_section_key(anchor: &str) -> String {
    format!("{anchor}\x1eMetadata\x1f1")
}

fn flow_metadata_expanded(
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
    key: &str,
) -> bool {
    expansion
        .get(key)
        .copied()
        .unwrap_or(settings.state(SectionKind::Metadata) == SectionState::Open)
}

fn session_metadata_lines(session: &Session) -> Vec<String> {
    let info = session.access().info();
    let mut lines = vec![format!("Source {}", session.source)];
    if let Some(id) = info.session_id {
        lines.push(format!("Session ID {id}"));
    }
    if let Some(id) = info.thread_id {
        lines.push(format!("Thread ID {id}"));
    }
    lines.push(format!(
        "Title · {}",
        match &info.metadata.title {
            crate::session::SessionTitle::Established(title) => title.clone(),
            crate::session::SessionTitle::Cleared => "Cleared".into(),
            crate::session::SessionTitle::Unavailable => "Unavailable".into(),
        }
    ));
    match &info.metadata.repository {
        crate::session::SessionRepository::Unavailable => {
            lines.push("Repository · Unavailable".into())
        }
        crate::session::SessionRepository::Cleared => lines.push("Repository · Cleared".into()),
        crate::session::SessionRepository::Present(repository) => {
            if let Some(root) = &repository.root {
                lines.push(format!("Repository root {root}"));
            }
            if let Some(name) = &repository.name {
                lines.push(format!("Repository {name}"));
            }
            if let Some(working_dir) = &repository.working_dir {
                lines.push(format!("Repository working directory {working_dir}"));
            }
            if let Some(branch) = &repository.branch {
                lines.push(format!("Branch {branch}"));
            }
            if repository.detached {
                lines.push("Detached true".into());
            }
            if let Some(head) = &repository.head {
                lines.push(format!("HEAD {head}"));
            }
            if repository.file_status.state != crate::session::RepositoryFileState::Unavailable {
                lines.push(format!(
                    "File status {}",
                    repository.file_status.state.as_str()
                ));
            }
        }
    }
    if let Some(working_dir) = &info.metadata.working_dir {
        lines.push(format!("Working directory {working_dir}"));
    }
    lines.push(format!("Activities {}", info.activity_count));
    lines.push(format!("Rounds {}", info.round_count));
    lines.push(format!("Turns {}", info.turn_count));
    lines.push(format!("Executions {}", info.execution_count));
    lines.push(format!("Diagnostics {}", info.diagnostic_count));
    for diagnostic in session.access().diagnostics() {
        lines.push(format!(
            "Diagnostic · line {}: {}",
            diagnostic.line, diagnostic.message
        ));
    }
    lines.into_iter().map(|line| clean(&line)).collect()
}

pub(crate) fn session_metadata(session: &Session) -> Vec<Line<'static>> {
    session_metadata_lines(session)
        .into_iter()
        .map(Line::raw)
        .collect()
}

fn layout_flow_doc(doc: &mut FlowDoc, width: u16) -> bool {
    if doc.layout_width == Some(width) {
        return false;
    }
    let heights: Vec<usize> = if width == 0 {
        vec![0; doc.lines.len()]
    } else {
        doc.lines
            .iter()
            .map(|line| {
                Paragraph::new(line.clone())
                    .wrap(ratatui::widgets::Wrap { trim: false })
                    .line_count(width)
            })
            .collect()
    };
    let mut starts = Vec::with_capacity(heights.len());
    let mut total = 0usize;
    for height in &heights {
        starts.push(total);
        total += *height;
    }
    doc.heights = heights;
    doc.starts = starts;
    doc.content_rows = total;
    doc.layout_width = Some(width);
    true
}

impl FlowCache {
    pub(crate) fn clear(&mut self) {
        self.session_key = None;
        self.docs.clear();
        self.window = None;
        self.sections.clear();
        self.last_prepare_round_docs = 0;
    }

    pub(crate) fn begin_prepare(&mut self) {
        self.last_prepare_round_docs = 0;
    }

    #[cfg(test)]
    pub(crate) fn last_prepare_round_docs(&self) -> usize {
        self.last_prepare_round_docs
    }

    #[cfg(test)]
    pub(crate) fn cached_places(&self) -> Vec<FlowPlace> {
        self.docs
            .iter()
            .map(|doc| doc.key.resource.clone())
            .collect()
    }

    pub(crate) fn sections(&self) -> Vec<(String, bool)> {
        self.sections.clone()
    }

    /// Build one place's logical lines on demand for off-screen selection copy.
    /// This never materializes the whole session and is only called when a
    /// document-anchored selection resolves its text.
    pub(crate) fn selection_lines(
        &self,
        input: &FlowContext<'_>,
        place: &FlowPlace,
    ) -> Option<Vec<String>> {
        let built = Self::build_doc(input, place)?;
        Some(
            built
                .lines
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect()
                })
                .collect(),
        )
    }

    pub(crate) fn window(&self) -> Option<&FlowWindow> {
        self.window.as_ref()
    }

    fn advance_serial(&mut self) -> u64 {
        self.next_serial += 1;
        self.change_serial = self.next_serial;
        self.change_serial
    }

    fn build_doc(input: &FlowContext<'_>, place: &FlowPlace) -> Option<FlowBuiltDoc> {
        let anchor = place.anchor(input.session_key);
        let mut document = match place {
            FlowPlace::Session => {
                let mut document = document::session_overview(input.session);
                document.namespace_section_keys(&anchor);
                document
            }
            FlowPlace::Round(id) => {
                let round = input.session.access().round(id)?;
                let mut document = document::round(input.session, &round);
                document.namespace_section_keys(&anchor);
                document
            }
        };
        if input.settings.state(SectionKind::Metadata) != SectionState::Hide {
            let key = flow_metadata_section_key(&anchor);
            let expanded = flow_metadata_expanded(input.settings, input.expansion, &key);
            let lines = if expanded {
                match place {
                    FlowPlace::Session => session_metadata_lines(input.session),
                    FlowPlace::Round(id) => input
                        .session
                        .access()
                        .round(id)
                        .map(|round| {
                            let mut lines: Vec<String> = round_metadata(input.session, round)
                                .into_iter()
                                .map(|line| line.to_string())
                                .collect();
                            if lines.first().is_some_and(|line| line.trim() == "Metadata") {
                                lines.remove(0);
                            }
                            lines
                        })
                        .unwrap_or_default(),
                }
            } else {
                Vec::new()
            };
            document.push_metadata_section("Metadata", key, !expanded, &lines);
        }
        let auto_reveal = if input.auto_reveal != AutoReveal::Off
            && input.auto_reveal_place.as_ref() == Some(place)
        {
            input.auto_reveal
        } else {
            AutoReveal::Off
        };
        let rendered = render_document(
            document,
            input.settings,
            (input.expansion, input.reveals, input.focused, auto_reveal),
            RevealInput {
                player: input.player,
                rate: input.rate,
                activity: None,
                session: Some(input.session),
            },
            false,
        );
        Some(FlowBuiltDoc {
            lines: rendered.detail.lines,
            maps: rendered.detail.maps,
            sections: rendered.detail.sections,
            pending: rendered.detail.pending,
        })
    }

    fn ensure_doc(
        &mut self,
        input: &FlowContext<'_>,
        place: &FlowPlace,
        width: u16,
    ) -> Option<usize> {
        if let FlowPlace::Round(id) = place {
            input.session.access().round(id)?;
        }
        if self.session_key.as_deref() != Some(input.session_key) {
            self.clear();
            self.session_key = Some(input.session_key.to_owned());
        }
        let anchor = place.anchor(input.session_key);
        let prefix = format!("{anchor}\x1e");
        let local_expansion = input
            .expansion
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(key, expanded)| (key.clone(), *expanded))
            .collect::<BTreeMap<_, _>>();
        let focused = input
            .focused
            .filter(|key| key.starts_with(&prefix))
            .map(str::to_owned);
        let local_reveals = input
            .reveals
            .iter()
            .filter(|key| key.starts_with(&prefix))
            .cloned()
            .collect::<BTreeSet<_>>();
        let key = FlowDocKey {
            resource: place.clone(),
            revision: input.revision,
            settings: input.settings.clone(),
            focused,
            expansion: local_expansion,
            section_reveals: local_reveals,
            reveal: input.reveal_key(),
            palette: *input.palette,
            auto_reveal_current: input.auto_reveal_place.as_ref() == Some(place),
        };
        let existing = self
            .docs
            .iter()
            .position(|document| document.key.resource == *place);
        if let Some(index) = existing {
            if self.docs[index].key == key {
                if layout_flow_doc(&mut self.docs[index], width) {
                    self.advance_serial();
                }
                return Some(index);
            }
            let built = Self::build_doc(input, place)?;
            if matches!(place, FlowPlace::Round(_)) {
                self.last_prepare_round_docs += 1;
            }
            let mut document = FlowDoc {
                key,
                lines: built.lines,
                maps: built.maps,
                sections: built.sections,
                pending: built.pending,
                layout_width: None,
                heights: Vec::new(),
                starts: Vec::new(),
                content_rows: 0,
            };
            layout_flow_doc(&mut document, width);
            self.docs[index] = document;
            self.advance_serial();
            return Some(index);
        }
        let built = Self::build_doc(input, place)?;
        if matches!(place, FlowPlace::Round(_)) {
            self.last_prepare_round_docs += 1;
        }
        let mut document = FlowDoc {
            key,
            lines: built.lines,
            maps: built.maps,
            sections: built.sections,
            pending: built.pending,
            layout_width: None,
            heights: Vec::new(),
            starts: Vec::new(),
            content_rows: 0,
        };
        layout_flow_doc(&mut document, width);
        self.docs.push(document);
        self.advance_serial();
        Some(self.docs.len() - 1)
    }

    pub(crate) fn place_content_rows(
        &mut self,
        input: &FlowContext<'_>,
        place: &FlowPlace,
        width: u16,
    ) -> Option<usize> {
        let index = self.ensure_doc(input, place, width)?;
        Some(self.docs[index].content_rows)
    }

    /// Top row whose viewport ends at the last document's final row. Walks
    /// backwards only as far as needed to fill the visible height.
    pub(crate) fn bottom_position(
        &mut self,
        input: &FlowContext<'_>,
        width: u16,
        height: u16,
    ) -> (FlowPlace, usize) {
        let mut place = flow::last_place(input.session);
        let mut remaining = usize::from(height).max(1);
        loop {
            let rows = self.place_content_rows(input, &place, width).unwrap_or(0);
            if rows >= remaining {
                return (place, rows - remaining);
            }
            remaining = remaining.saturating_sub(rows);
            match flow::previous_place(input.session, &place) {
                Some(previous) => place = previous,
                None => return (FlowPlace::Session, 0),
            }
        }
    }

    pub(crate) fn section_target(
        &mut self,
        input: &FlowContext<'_>,
        key: &str,
        width: u16,
        height: u16,
        current_place: &FlowPlace,
        current_offset: usize,
    ) -> Option<(FlowPlace, usize)> {
        let index = self
            .docs
            .iter()
            .position(|document| document.sections.iter().any(|section| section.key == key))?;
        let resource = self.docs[index].key.resource.clone();
        let index = if self.docs[index].layout_width == Some(width) {
            index
        } else {
            self.ensure_doc(input, &resource, width)?
        };
        let document = self.docs.get(index)?;
        let section = document
            .sections
            .iter()
            .find(|section| section.key == key)?;
        let start = *document.starts.get(section.line)?;
        let height_rows = *document.heights.get(section.line)?;
        if height_rows == 0 {
            return None;
        }
        let follow_lines = if section.collapsed { 1 } else { 2 };
        let follow: usize = document
            .heights
            .iter()
            .skip(section.line + 1)
            .take(follow_lines)
            .sum();
        let span = height_rows + follow;
        let place = document.key.resource.clone();
        let offset = if &place == current_place {
            let current = current_offset;
            let viewport = usize::from(height);
            if start < current {
                start
            } else if start.saturating_add(span) > current.saturating_add(viewport) {
                start.saturating_add(span).saturating_sub(viewport)
            } else {
                current
            }
        } else {
            start
        };
        Some((place, offset))
    }

    /// Absolute visual row of an exact search match in one cached Flow place.
    pub(crate) fn match_row(
        &mut self,
        input: &FlowContext<'_>,
        place: &FlowPlace,
        target: &MatchTarget,
        width: u16,
    ) -> Option<usize> {
        let index = self
            .docs
            .iter()
            .position(|document| document.key.resource == *place)
            .or_else(|| self.ensure_doc(input, place, width))?;
        if self.docs[index].layout_width != Some(width) {
            self.ensure_doc(input, place, width)?;
        }
        let document = self.docs.get(index)?;
        let (line_index, char_index) = locate_match(&document.maps, target)?;
        let line = document.lines.get(line_index)?;
        let start = *document.starts.get(line_index)?;
        Some(start + wrapped_row_for_char(line, width, char_index))
    }

    #[allow(clippy::while_let_loop)]
    pub(crate) fn prepare_window(
        &mut self,
        input: &FlowContext<'_>,
        width: u16,
        height: u16,
        start_place: &FlowPlace,
        start_offset: usize,
    ) -> FlowPrepared {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut maps: Vec<(FlowPlace, usize, LineMap)> = Vec::new();
        let mut section_hits: Vec<FlowSectionHit> = Vec::new();
        let mut all_sections: Vec<(String, bool)> = Vec::new();
        let mut included: Vec<FlowPlace> = Vec::new();
        let mut pending = false;
        let mut place = start_place.clone();
        let mut offset = start_offset;
        let mut first = true;
        let mut rows_from_top = 0usize;
        let mut scroll_rows = 0usize;
        let mut effective_place = start_place.clone();
        let mut effective_offset = start_offset;
        let mut active_round = None;
        let viewport = usize::from(height);

        loop {
            let Some(index) = self.ensure_doc(input, &place, width) else {
                break;
            };
            let doc_rows = self.docs[index].content_rows;
            if first {
                if doc_rows == 0 || offset >= doc_rows {
                    if let Some(next) = flow::next_place(input.session, &place) {
                        place = next;
                        offset = 0;
                        continue;
                    }
                    if doc_rows == 0 {
                        effective_place = place.clone();
                        effective_offset = 0;
                        active_round = place.round_id().map(str::to_owned);
                        included.push(place.clone());
                        break;
                    }
                    offset = doc_rows.saturating_sub(1);
                }
                effective_place = place.clone();
                effective_offset = offset;
                active_round = place.round_id().map(str::to_owned);
                let limit = offset.saturating_add(viewport);
                let base = -(offset as isize);
                {
                    let document = &self.docs[index];
                    included.push(place.clone());
                    for section in &document.sections {
                        all_sections.push((section.key.clone(), section.collapsed));
                        let Some(&start) = document.starts.get(section.line) else {
                            continue;
                        };
                        let Some(&line_height) = document.heights.get(section.line) else {
                            continue;
                        };
                        if line_height == 0 {
                            continue;
                        }
                        let screen = base + start as isize;
                        let top = screen.max(0) as usize;
                        let bottom = (screen + line_height as isize).min(height as isize);
                        if bottom > top as isize {
                            section_hits.push(FlowSectionHit {
                                key: section.key.clone(),
                                row: top,
                                height: (bottom - top as isize) as usize,
                            });
                        }
                    }
                    let mut line_index = document.starts.partition_point(|&start| start <= offset);
                    line_index = line_index.saturating_sub(1);
                    line_index = line_index.min(document.lines.len().saturating_sub(1));
                    if !document.lines.is_empty() {
                        let first_start = document.starts[line_index];
                        scroll_rows = offset.saturating_sub(first_start);
                        let mut line = line_index;
                        while line < document.lines.len() && document.starts[line] < limit {
                            lines.push(document.lines[line].clone());
                            maps.push((
                                place.clone(),
                                line,
                                document
                                    .maps
                                    .get(line)
                                    .cloned()
                                    .unwrap_or_else(LineMap::synthetic),
                            ));
                            line += 1;
                        }
                    } else {
                        scroll_rows = 0;
                    }
                    pending |= document.pending;
                }
                rows_from_top = doc_rows.saturating_sub(offset);
            } else {
                if doc_rows == 0 {
                    if let Some(next) = flow::next_place(input.session, &place) {
                        place = next;
                        offset = 0;
                        continue;
                    }
                    break;
                }
                {
                    let document = &self.docs[index];
                    included.push(place.clone());
                    let base = rows_from_top as isize;
                    for section in &document.sections {
                        all_sections.push((section.key.clone(), section.collapsed));
                        let Some(&start) = document.starts.get(section.line) else {
                            continue;
                        };
                        let Some(&line_height) = document.heights.get(section.line) else {
                            continue;
                        };
                        if line_height == 0 {
                            continue;
                        }
                        let screen = base + start as isize;
                        let top = screen.max(0) as usize;
                        let bottom = (screen + line_height as isize).min(height as isize);
                        if bottom > top as isize {
                            section_hits.push(FlowSectionHit {
                                key: section.key.clone(),
                                row: top,
                                height: (bottom - top as isize) as usize,
                            });
                        }
                    }
                    if rows_from_top < viewport {
                        let mut line = 0usize;
                        while line < document.lines.len()
                            && rows_from_top + document.starts[line] < viewport
                        {
                            lines.push(document.lines[line].clone());
                            maps.push((
                                place.clone(),
                                line,
                                document
                                    .maps
                                    .get(line)
                                    .cloned()
                                    .unwrap_or_else(LineMap::synthetic),
                            ));
                            line += 1;
                        }
                    }
                    pending |= document.pending;
                }
                rows_from_top = rows_from_top.saturating_add(doc_rows);
            }

            if rows_from_top >= viewport {
                break;
            }
            first = false;
            match flow::next_place(input.session, &place) {
                Some(next) => {
                    place = next;
                    offset = 0;
                }
                None => break,
            }
        }

        let has_above = effective_place != FlowPlace::Session || effective_offset > 0;
        let underfilled = rows_from_top < viewport && has_above;
        self.docs
            .retain(|document| included.contains(&document.key.resource));
        self.sections = all_sections;
        self.window = Some(FlowWindow {
            lines,
            maps,
            scroll_rows,
            sections: section_hits,
        });
        FlowPrepared {
            serial: self.change_serial,
            active_round,
            pending,
            underfilled,
        }
    }
}

/// Sequential reveal state for one document scan (search visibility), using
/// the same ordering, pacing and catch-up rules as Detail rendering.
pub(crate) struct RevealRun<'a> {
    reveal: Reveal<'a>,
}

impl<'a> RevealRun<'a> {
    pub(crate) fn new(
        session: &'a Session,
        player: &'a crate::session::playback::Playback,
        rate: u32,
        document: &document::Document,
    ) -> Self {
        let mut reveal = Reveal::new(player, rate, None, Some(session));
        reveal.set_schedule(Some(RevealSchedule::for_document(
            document, session, player, false,
        )));
        Self { reveal }
    }

    pub(crate) fn plan(
        &mut self,
        record: usize,
        unit: document::RevealUnit,
        units: usize,
    ) -> bool {
        self.reveal
            .plan_group(record, map_unit(unit), units)
            .complete
    }

    pub(crate) fn complete_raw(
        &self,
        record: usize,
        unit: document::RevealUnit,
        units: usize,
    ) -> bool {
        self.reveal.complete_raw(record, map_unit(unit), units)
    }
}

fn source_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut char_start = 0usize;
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            let end = if index > start && text.as_bytes().get(index - 1) == Some(&b'\r') {
                index - 1
            } else {
                index
            };
            out.push((char_start, &text[start..end]));
            char_start += text[start..index].chars().count() + 1;
            start = index + 1;
        }
    }
    if start < text.len() {
        out.push((char_start, &text[start..]));
    }
    out
}

fn clean_mapped(text: &str, base: usize) -> (String, Vec<Option<usize>>) {
    let mut out = String::new();
    let mut map = Vec::new();
    for (index, ch) in text.chars().enumerate() {
        let source = base + index;
        if ch == '\t' {
            for _ in 0..4 {
                out.push(' ');
                map.push(Some(source));
            }
        } else if ch.is_control() {
            continue;
        } else {
            out.push(ch);
            map.push(Some(source));
        }
    }
    (out, map)
}

fn line_char_count(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .map(|span| span.content.chars().count())
        .sum()
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&ch| ch == marker).count();
    (count >= 3).then_some((marker, count))
}

fn closes_fence(line: &str, (marker, length): (char, usize)) -> bool {
    let trimmed = line.trim_start();
    let count = trimmed.chars().take_while(|&ch| ch == marker).count();
    count >= length && trimmed.chars().skip(count).all(char::is_whitespace)
}

fn is_list_line(line: &str) -> bool {
    let mut chars = line.chars();
    match chars.next() {
        Some('-' | '*' | '+') => chars.next().is_none_or(char::is_whitespace),
        Some(first) if first.is_ascii_digit() => {
            let mut digits = 1usize;
            for ch in chars.by_ref() {
                if ch.is_ascii_digit() && digits < 9 {
                    digits += 1;
                } else if matches!(ch, '.' | ')') {
                    return chars.next().is_none_or(char::is_whitespace);
                } else {
                    return false;
                }
            }
            false
        }
        _ => false,
    }
}

fn is_atx_heading(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&ch| ch == '#').count();
    (1..=6).contains(&hashes) && trimmed.chars().nth(hashes).is_none_or(char::is_whitespace)
}

fn is_horizontal_rule(line: &str) -> bool {
    let mut marker = None;
    let mut count = 0usize;
    for ch in line.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if !matches!(ch, '-' | '*' | '_' | '=') {
            return false;
        }
        if marker.is_some_and(|known| known != ch) {
            return false;
        }
        marker = Some(ch);
        count += 1;
    }
    count >= 3
}

fn is_structural_prose_line(line: &str) -> bool {
    if line.trim().is_empty() {
        return true;
    }
    if line.starts_with("  ") || line.starts_with('\t') {
        return true;
    }
    let trimmed = line.trim_start();
    is_atx_heading(line)
        || is_list_line(trimmed)
        || trimmed.starts_with('>')
        || trimmed.starts_with('|')
        || is_horizontal_rule(trimmed)
}

struct ProseLine {
    text: String,
    map: Vec<Option<usize>>,
    break_after: usize,
    leading_whitespace: bool,
}

fn is_tight_punctuation(ch: char) -> bool {
    matches!(
        ch,
        ',' | '.'
            | ';'
            | ':'
            | '!'
            | '?'
            | ')'
            | ']'
            | '}'
            | '，'
            | '。'
            | '；'
            | '：'
            | '！'
            | '？'
            | '、'
    )
}

fn prose_paragraph_in_inline_code(paragraph: &[ProseLine]) -> bool {
    paragraph
        .iter()
        .map(|line| line.text.chars().filter(|&ch| ch == '`').count())
        .sum::<usize>()
        % 2
        == 1
}

fn prose_blank_is_soft(paragraph: &[ProseLine], next: Option<&str>) -> bool {
    let Some(next) = next else {
        return false;
    };
    if paragraph.is_empty() || is_structural_prose_line(next) || fence_marker(next).is_some() {
        return false;
    }
    if next.starts_with(char::is_whitespace) {
        return true;
    }
    let next_trimmed = next.trim_start();
    if next_trimmed.starts_with(is_tight_punctuation) {
        return true;
    }
    if paragraph
        .last()
        .is_some_and(|line| line.text.ends_with(char::is_whitespace))
    {
        return true;
    }
    prose_paragraph_in_inline_code(paragraph)
}

fn prose_needs_separator(
    previous: char,
    next: char,
    inside_inline_code: bool,
    next_line_leading_whitespace: bool,
) -> bool {
    if is_tight_punctuation(next) || matches!(previous, '(' | '[' | '{') {
        return false;
    }
    if inside_inline_code {
        if previous == '`' || next == '`' {
            return false;
        }
        let wordish = |ch: char| ch.is_alphanumeric() || ch == '_';
        if wordish(previous) && wordish(next) && !next_line_leading_whitespace {
            return false;
        }
    }
    true
}

fn trim_mapped_line(
    text: String,
    map: Vec<Option<usize>>,
    trim_start: bool,
    trim_end: bool,
) -> (String, Vec<Option<usize>>) {
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0usize;
    let mut end = chars.len();
    if trim_start {
        while start < end && chars[start].is_whitespace() {
            start += 1;
        }
    }
    if trim_end {
        while end > start && chars[end - 1].is_whitespace() {
            end -= 1;
        }
    }
    if start == 0 && end == chars.len() {
        return (text, map);
    }
    let trimmed: String = chars[start..end].iter().collect();
    let trimmed_map = map.get(start..end).unwrap_or_default().to_vec();
    (trimmed, trimmed_map)
}

fn flush_prose_paragraph(
    out: &mut Vec<(String, Vec<Option<usize>>)>,
    paragraph: &mut Vec<ProseLine>,
) {
    if paragraph.is_empty() {
        return;
    }
    if paragraph.len() == 1 {
        let line = paragraph.pop().expect("nonempty paragraph");
        out.push((line.text, line.map));
        return;
    }
    let lines = std::mem::take(paragraph);
    let count = lines.len();
    let mut joined = String::new();
    let mut map = Vec::new();
    let mut previous_break = 0usize;
    let mut backticks = 0usize;
    for (index, line) in lines.into_iter().enumerate() {
        let break_after = line.break_after;
        let leading_whitespace = line.leading_whitespace;
        let (text, line_map) = trim_mapped_line(line.text, line.map, index > 0, index + 1 < count);
        if index > 0 && !joined.is_empty() && !text.is_empty() {
            let previous = joined.chars().last().expect("nonempty joined prose");
            let next = text.chars().next().expect("nonempty trimmed prose line");
            if prose_needs_separator(previous, next, backticks % 2 == 1, leading_whitespace) {
                joined.push(' ');
                map.push(Some(previous_break));
            }
        }
        backticks += text.chars().filter(|&ch| ch == '`').count();
        joined.push_str(&text);
        map.extend(line_map);
        previous_break = break_after;
    }
    out.push((joined, map));
}

fn reflow_prose_lines(text: &str, base: usize) -> Vec<(String, Vec<Option<usize>>)> {
    let lines = source_lines(text);
    let mut out = Vec::new();
    let mut paragraph: Vec<ProseLine> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut index = 0usize;
    while index < lines.len() {
        let (offset, raw_line) = lines[index];
        let (cleaned, map) = clean_mapped(raw_line, base + offset);
        let break_after = base + offset + raw_line.chars().count();
        if let Some(marker) = fence {
            if closes_fence(raw_line, marker) {
                fence = None;
            }
            out.push((cleaned, map));
            index += 1;
            continue;
        }
        if let Some(marker) = fence_marker(raw_line) {
            flush_prose_paragraph(&mut out, &mut paragraph);
            fence = Some(marker);
            out.push((cleaned, map));
            index += 1;
            continue;
        }
        if raw_line.trim().is_empty() {
            let start = index;
            while index < lines.len() && lines[index].1.trim().is_empty() {
                index += 1;
            }
            let next = lines.get(index).map(|(_, line)| *line);
            if !prose_blank_is_soft(&paragraph, next) {
                flush_prose_paragraph(&mut out, &mut paragraph);
                for (offset, line) in &lines[start..index] {
                    out.push(clean_mapped(line, base + offset));
                }
            }
            continue;
        }
        if is_structural_prose_line(raw_line) {
            flush_prose_paragraph(&mut out, &mut paragraph);
            out.push((cleaned, map));
            index += 1;
            continue;
        }
        paragraph.push(ProseLine {
            leading_whitespace: raw_line.starts_with(char::is_whitespace),
            text: cleaned,
            map,
            break_after,
        });
        index += 1;
    }
    flush_prose_paragraph(&mut out, &mut paragraph);
    out
}

fn map_rendered_lines_to_source(
    lines: &[Line<'static>],
    source: &str,
    block: usize,
) -> Vec<LineMap> {
    let source_chars: Vec<char> = source.chars().collect();
    let mut source_pos = 0usize;
    let mut maps = Vec::with_capacity(lines.len());
    for line in lines {
        let mut map = Vec::with_capacity(line_char_count(line));
        for span in &line.spans {
            for ch in span.content.chars() {
                let found = if ch.is_whitespace() {
                    (source_pos..source_chars.len())
                        .find(|&index| source_chars[index].is_whitespace())
                } else {
                    (source_pos..source_chars.len()).find(|&index| source_chars[index] == ch)
                };
                if let Some(index) = found {
                    map.push(Some(index));
                    source_pos = index + 1;
                } else {
                    map.push(None);
                }
            }
        }
        maps.push(LineMap::mapped(block, map));
    }
    maps
}

fn with_focus(style: Style, focused: bool) -> Style {
    if focused {
        style.add_modifier(Modifier::REVERSED)
    } else {
        style
    }
}

fn is_pink_section(kind: SectionKind) -> bool {
    matches!(
        kind,
        SectionKind::Tool
            | SectionKind::Execution
            | SectionKind::Action
            | SectionKind::Command
            | SectionKind::RecoveredCommand
            | SectionKind::PollWriteStdin
            | SectionKind::PollWait
    )
}

fn thinking_title_segments(text: &str) -> Vec<(String, Style)> {
    const SEP: &str = " · ";
    if let Some(pos) = text.find(SEP) {
        let mut out = Vec::new();
        if pos > 0 {
            out.push((text[..pos].to_owned(), DetailPalette::body()));
        }
        out.push((SEP.to_owned(), DetailPalette::dim()));
        let rest = &text[pos + SEP.len()..];
        if !rest.is_empty() {
            out.push((rest.to_owned(), DetailPalette::call_reference()));
        }
        out
    } else if text.is_empty() {
        Vec::new()
    } else {
        vec![(text.to_owned(), DetailPalette::body())]
    }
}

fn split_label_style(
    text: &str,
    label_style: Style,
    rest_style: Style,
) -> Vec<(String, Style)> {
    if let Some((label, rest)) = text.split_once(' ') {
        let mut out = vec![(label.to_owned(), label_style), (" ".to_owned(), rest_style)];
        if !rest.is_empty() {
            out.push((rest.to_owned(), rest_style));
        }
        out
    } else if text.is_empty() {
        Vec::new()
    } else {
        vec![(text.to_owned(), label_style)]
    }
}

fn split_prefix_style(
    text: &str,
    prefix: &str,
    prefix_style: Style,
    rest_style: Style,
) -> Option<Vec<(String, Style)>> {
    let rest = text.strip_prefix(prefix)?;
    let mut out = vec![(prefix.to_owned(), prefix_style)];
    if !rest.is_empty() {
        out.push((rest.to_owned(), rest_style));
    }
    Some(out)
}

fn dot_style_segments(text: &str, value_style: Style) -> Vec<(String, Style)> {
    const SEP: &str = " · ";
    let mut out = Vec::new();
    let mut start = 0usize;
    while let Some(pos) = text[start..].find(SEP) {
        let end = start + pos;
        if end > start {
            out.push((text[start..end].to_owned(), value_style));
        }
        out.push((SEP.to_owned(), DetailPalette::dim()));
        start = end + SEP.len();
    }
    if start < text.len() {
        out.push((text[start..].to_owned(), value_style));
    } else if text.is_empty() {
        return Vec::new();
    }
    out
}

fn metric_number_boundary(chars: &[(usize, char)], index: usize, forward: bool) -> bool {
    if index >= chars.len() {
        return true;
    }
    let ch = chars[index].1;
    if ch.is_alphanumeric() || ch == '_' || ch == '.' {
        return false;
    }
    if ch == '-' {
        let neighbor = if forward {
            index.checked_add(1).and_then(|i| chars.get(i).map(|(_, c)| *c))
        } else {
            index.checked_sub(1).and_then(|i| chars.get(i).map(|(_, c)| *c))
        };
        if neighbor.is_some_and(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    if ch == ':' {
        let neighbor = if forward {
            index.checked_add(1).and_then(|i| chars.get(i).map(|(_, c)| *c))
        } else {
            index.checked_sub(1).and_then(|i| chars.get(i).map(|(_, c)| *c))
        };
        if neighbor.is_some_and(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    true
}

fn push_metric_number_spans(out: &mut Vec<(String, Style)>, text: &str) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut last_byte = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        if !chars[i].1.is_ascii_digit() {
            i += 1;
            continue;
        }
        if i > 0 && !metric_number_boundary(&chars, i - 1, false) {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < chars.len() && chars[end].1.is_ascii_digit() {
            end += 1;
        }
        if end + 1 < chars.len()
            && chars[end].1 == '.'
            && chars[end + 1].1.is_ascii_digit()
        {
            end += 1;
            while end < chars.len() && chars[end].1.is_ascii_digit() {
                end += 1;
            }
        }
        if end < chars.len() && matches!(chars[end].1, 'k' | 'K' | 'm' | 'M' | '%') {
            let suffix_end_ok = end + 1 >= chars.len()
                || !(chars[end + 1].1.is_alphanumeric() || chars[end + 1].1 == '_');
            if suffix_end_ok {
                end += 1;
            }
        }
        if end < chars.len() && !metric_number_boundary(&chars, end, true) {
            i = end;
            continue;
        }
        let start_byte = chars[i].0;
        let end_byte = if end < chars.len() {
            chars[end].0
        } else {
            text.len()
        };
        if start_byte > last_byte {
            out.push((text[last_byte..start_byte].to_owned(), DetailPalette::body()));
        }
        out.push((text[start_byte..end_byte].to_owned(), DetailPalette::yellow()));
        last_byte = end_byte;
        i = end;
    }
    if last_byte < text.len() {
        out.push((text[last_byte..].to_owned(), DetailPalette::body()));
    } else if out.is_empty() && !text.is_empty() {
        out.push((text.to_owned(), DetailPalette::body()));
    }
}

fn parse_unit_value(token: &str) -> Option<f64> {
    let (number, factor) = [
        ("min", 60.0),
        ("ms", 0.001),
        ("s", 1.0),
        ("m", 60.0),
        ("h", 3600.0),
    ]
    .into_iter()
    .find_map(|(suffix, factor)| {
        token
            .strip_suffix(suffix)
            .map(|value| (value, factor))
    })?;
    let value = number.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value * factor)
}

fn parse_duration_text(text: &str) -> Option<f64> {
    let mut text = text.trim();
    if let Some(rest) = text.strip_prefix('≈') {
        text = rest.trim();
    }
    if let Some(rest) = text.strip_prefix('<') {
        text = rest.trim();
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let mut total = 0.0;
    let mut index = 0usize;
    while index < tokens.len() {
        if let Some(value) = parse_unit_value(tokens[index]) {
            total += value;
            index += 1;
            continue;
        }
        if index + 1 < tokens.len() {
            let joined = format!("{}{}", tokens[index], tokens[index + 1]);
            if let Some(value) = parse_unit_value(&joined) {
                total += value;
                index += 2;
                continue;
            }
        }
        return None;
    }
    Some(total)
}

fn duration_style(text: &str) -> Style {
    match parse_duration_text(text) {
        Some(seconds) if seconds < 3.0 => DetailPalette::green(),
        Some(seconds) if seconds > 15.0 => DetailPalette::red(),
        _ => DetailPalette::yellow(),
    }
}

fn status_value_style(text: &str) -> Style {
    let lower = text.to_ascii_lowercase();
    if lower.contains("failed")
        || lower.contains("cancelled")
        || lower.contains("error")
        || lower.contains("unresolved")
    {
        DetailPalette::red()
    } else if lower.contains("completed")
        || lower.contains("recorded")
        || lower.contains("succeeded")
    {
        DetailPalette::green()
    } else if lower.contains("running")
        || lower.contains("incomplete")
        || lower.contains("unavailable")
        || lower.contains("unknown")
        || lower.contains("parsed only")
    {
        DetailPalette::yellow()
    } else {
        DetailPalette::body()
    }
}

fn metric_chunk_segments(text: &str) -> Vec<(String, Style)> {
    if text.is_empty() {
        return Vec::new();
    }
    for label in [
        "Invocation ",
        "Execution ID ",
        "Response ID ",
        "Call ID ",
        "Call reference ",
        "Reference ",
    ] {
        if let Some(segments) = split_prefix_style(
            text,
            label,
            DetailPalette::summary_header(),
            DetailPalette::call_reference(),
        ) {
            return segments;
        }
    }
    if let Some(segments) = split_prefix_style(
        text,
        "Tool ",
        DetailPalette::summary_header(),
        DetailPalette::pink(),
    ) {
        return segments;
    }
    for prefix in ["Exit ", "exit "] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let style = if rest.trim() == "0" {
                DetailPalette::green()
            } else {
                DetailPalette::yellow()
            };
            return vec![(text.to_owned(), style)];
        }
    }
    if parse_duration_text(text).is_some() {
        return vec![(text.to_owned(), duration_style(text))];
    }
    let mut out = Vec::new();
    push_metric_number_spans(&mut out, text);
    out
}

fn metric_segments(text: &str) -> Vec<(String, Style)> {
    const SEP: &str = " · ";
    let mut out = Vec::new();
    let mut start = 0usize;
    while let Some(pos) = text[start..].find(SEP) {
        let end = start + pos;
        out.extend(metric_chunk_segments(&text[start..end]));
        out.push((SEP.to_owned(), DetailPalette::dim()));
        start = end + SEP.len();
    }
    out.extend(metric_chunk_segments(&text[start..]));
    out
}

pub(crate) fn styled_metric_line(text: &str) -> Line<'static> {
    let spans = metric_segments(&clean(text))
        .into_iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, style)| Span::styled(text, style))
        .collect::<Vec<_>>();
    Line::from(spans)
}

fn summary_is_banner(parts: &[document::SummaryPart]) -> bool {
    parts.iter().any(|part| {
        part.field == document::SummaryField::Identity
            && (part.text.starts_with('#')
                || part.text.starts_with("Turn ")
                || part.text.starts_with("Round "))
    })
}

fn summary_part_segments(
    part: &document::SummaryPart,
    text: &str,
    banner: bool,
) -> Vec<(String, Style)> {
    use document::SummaryField::*;
    if text.is_empty() {
        return Vec::new();
    }
    match part.field {
        SessionTitle => vec![(text.to_owned(), DetailPalette::summary_header())],
        SessionRule => vec![(text.to_owned(), DetailPalette::dim())],
        SessionBadge => vec![(text.to_owned(), DetailPalette::session_badge())],
        SessionStarted => split_label_style(
            text,
            DetailPalette::summary_header(),
            DetailPalette::body(),
        ),
        SessionDuration | Duration => {
            if let Some(segments) = split_prefix_style(
                text,
                "Duration ",
                DetailPalette::summary_header(),
                DetailPalette::round_duration(),
            ) {
                segments
            } else {
                vec![(text.to_owned(), DetailPalette::round_duration())]
            }
        }
        SessionModel => dot_style_segments(text, DetailPalette::pink()),
        TokenUsage | SessionTokens => metric_segments(text),
        Identity => {
            if banner {
                vec![(text.to_owned(), DetailPalette::round_banner_text())]
            } else if let Some(rest) = text.strip_prefix("Execution · ") {
                vec![
                    ("Execution".to_owned(), DetailPalette::summary_header()),
                    (" · ".to_owned(), DetailPalette::dim()),
                    (rest.to_owned(), DetailPalette::pink()),
                ]
            } else {
                vec![(text.to_owned(), DetailPalette::summary_header())]
            }
        }
        ResponseStatus | ResponseStatusExceptional => {
            let style = if banner {
                DetailPalette::round_banner_text()
            } else {
                status_value_style(text)
            };
            vec![(text.to_owned(), style)]
        }
    }
}

pub(crate) fn styled_summary_header_line(line: &document::SummaryHeaderLine) -> Line<'static> {
    let banner = summary_is_banner(&line.parts);
    let mut spans = Vec::new();
    for (index, part) in line.parts.iter().enumerate() {
        let separator_style = if banner {
            DetailPalette::round_banner_text().bg(DetailPalette::ROUND_BG)
        } else {
            DetailPalette::dim()
        };
        if index > 0 {
            spans.push(Span::styled(" · ", separator_style));
        }
        let cleaned = clean(&part.text);
        for (text, style) in summary_part_segments(part, &cleaned, banner) {
            let style = if banner {
                style.bg(DetailPalette::ROUND_BG)
            } else {
                style
            };
            spans.push(Span::styled(text, style));
        }
    }
    let style = if banner {
        Style::new().bg(DetailPalette::ROUND_BG)
    } else {
        Style::default()
    };
    Line::from(spans).style(style)
}

fn execution_field_segments(
    field: document::ExecutionField,
    text: &str,
) -> Vec<(String, Style)> {
    use document::ExecutionField::*;
    if text.is_empty() {
        return Vec::new();
    }
    match field {
        ExitCode => {
            let style = if text.split_whitespace().last() == Some("0") {
                DetailPalette::green()
            } else {
                DetailPalette::yellow()
            };
            vec![(text.to_owned(), style)]
        }
        Duration => vec![(text.to_owned(), duration_style(text))],
        Status | ResultStatus => vec![(text.to_owned(), status_value_style(text))],
        YieldedSession | NativeProcess => metric_segments(text),
    }
}

struct Body<'a> {
    lines: Vec<Line<'static>>,
    maps: Vec<LineMap>,
    reveal: Option<Reveal<'a>>,
    focused_section: Option<String>,
    sections: Vec<DetailSection>,
    current_block: usize,
    current_section_kind: Option<SectionKind>,
}

impl Body<'_> {
    fn animate(&mut self, start: usize, record: usize, unit: Unit) -> bool {
        let Some(reveal) = &mut self.reveal else {
            return true;
        };
        let units = match unit {
            Unit::Text => self.lines[start..]
                .iter()
                .map(|line| {
                    let text = line.to_string();
                    unicode_segmentation::UnicodeSegmentation::graphemes(text.as_str(), true)
                        .count()
                })
                .sum(),
            Unit::Lines => self.lines.len().saturating_sub(start),
            Unit::Output => 0,
        };
        let plan = reveal.plan_group(record, unit, units);
        let complete = if plan.complete {
            true
        } else {
            self.reveal
                .as_ref()
                .expect("reveal checked above")
                .apply_plan(&mut self.lines, start, &plan, unit)
        };
        self.maps.truncate(self.lines.len());
        for (line, map) in self.lines.iter().zip(self.maps.iter_mut()).skip(start) {
            map.sync_len(line_char_count(line));
        }
        complete
    }

    fn push_line(&mut self, line: Line<'static>, source: Vec<Option<usize>>) {
        self.maps.push(LineMap::mapped(self.current_block, source));
        self.lines.push(line);
    }

    fn push_synthetic(&mut self, line: Line<'static>) {
        self.maps.push(LineMap::synthetic());
        self.lines.push(line);
    }

    fn push_styled_line(&mut self, segments: Vec<(String, Style)>, map: Vec<Option<usize>>, line_style: Style) {
        let spans = segments
            .into_iter()
            .filter(|(text, _)| !text.is_empty())
            .map(|(text, style)| Span::styled(text, style))
            .collect::<Vec<_>>();
        self.push_line(Line::from(spans).style(line_style), map);
    }

    fn section(
        &mut self,
        title: &str,
        kind: Option<SectionKind>,
        focused: bool,
        foldable: bool,
        collapsed: bool,
    ) {
        if !self.lines.is_empty() {
            self.push_synthetic(Line::default());
        }
        let (cleaned, title_map) = clean_mapped(title, 0);
        let mut spans = Vec::new();
        let mut map = Vec::new();
        if foldable {
            spans.push(Span::styled(
                if collapsed { "▸ " } else { "▾ " },
                with_focus(DetailPalette::dim(), focused),
            ));
            map.push(None);
            map.push(None);
        }
        match kind {
            Some(SectionKind::UserInput | SectionKind::Steering) => {
                let style = DetailPalette::user_label();
                spans.push(Span::styled(
                    "\u{f007} ",
                    with_focus(style, focused),
                ));
                map.push(None);
                map.push(None);
                spans.push(Span::styled(cleaned, with_focus(style, focused)));
                map.extend(title_map);
            }
            Some(SectionKind::Thinking) => {
                spans.push(Span::styled(
                    "\u{f475} ",
                    with_focus(DetailPalette::header(), focused),
                ));
                map.push(None);
                map.push(None);
                for (text, style) in thinking_title_segments(&cleaned) {
                    spans.push(Span::styled(text, with_focus(style, focused)));
                }
                map.extend(title_map);
            }
            Some(kind) if is_pink_section(kind) => {
                spans.push(Span::styled(
                    cleaned,
                    with_focus(DetailPalette::pink(), focused),
                ));
                map.extend(title_map);
            }
            _ => {
                spans.push(Span::styled(
                    cleaned,
                    with_focus(DetailPalette::summary_header(), focused),
                ));
                map.extend(title_map);
            }
        }
        self.push_line(Line::from(spans), map);
    }

    fn plain_with_base_styled(&mut self, text: &str, base: usize, style: Style) {
        for (offset, line) in source_lines(text) {
            let (cleaned, map) = clean_mapped(line, base + offset);
            self.push_line(
                Line::from(Span::styled(cleaned, style)),
                map,
            );
        }
    }

    fn prose_with_base_styled(&mut self, text: &str, base: usize, style: Style) {
        for (line, map) in reflow_prose_lines(text, base) {
            self.push_line(Line::from(Span::styled(line, style)), map);
        }
    }

    fn plain_with_base(&mut self, text: &str, base: usize) {
        self.plain_with_base_styled(text, base, DetailPalette::body());
    }

    fn plain(&mut self, text: &str) {
        self.plain_with_base(text, 0);
    }

    fn field(&mut self, key: &str, value: &str) {
        let key_len = key.chars().count();
        let (clean_key, key_map) = clean_mapped(key, 0);
        let label = Span::styled(format!("{clean_key}  "), DetailPalette::dim());
        let value_style = if matches!(
            key,
            "Reference" | "Invocation" | "Execution ID" | "Response ID" | "Call ID"
        ) {
            DetailPalette::call_reference()
        } else {
            DetailPalette::body()
        };
        if value.contains('\n') {
            let mut map = key_map;
            map.push(None);
            map.push(None);
            self.push_line(Line::from(label), map);
            self.plain_with_base_styled(value, key_len + 1, value_style);
        } else {
            let (clean_value, value_map) = clean_mapped(value, key_len + 2);
            let mut map = key_map;
            map.push(Some(key_len));
            map.push(Some(key_len + 1));
            map.extend(value_map);
            self.push_line(
                Line::from(vec![label, Span::styled(clean_value, value_style)]),
                map,
            );
        }
    }

    fn metrics_mapped(&mut self, source: &str, prefix: &str) {
        let (cleaned, source_map) = clean_mapped(source, 0);
        let mut map = Vec::new();
        let mut segments = Vec::new();
        if !prefix.is_empty() {
            map.extend(std::iter::repeat_n(None, prefix.chars().count()));
            segments.push((prefix.to_owned(), DetailPalette::dim()));
        }
        map.extend(source_map);
        segments.extend(metric_segments(&cleaned));
        self.push_styled_line(segments, map, Style::default());
    }

    fn metrics(&mut self, text: String) {
        self.metrics_mapped(&text, "");
    }

    fn summary(&mut self, parts: &[document::SummaryPart]) {
        if parts.is_empty() {
            return;
        }
        let banner = summary_is_banner(parts);
        let mut spans = Vec::new();
        let mut map = Vec::new();
        let mut source_offset = 0usize;
        for (index, part) in parts.iter().enumerate() {
            let separator_style = if banner {
                DetailPalette::round_banner_text().bg(DetailPalette::ROUND_BG)
            } else {
                DetailPalette::dim()
            };
            if index > 0 {
                spans.push(Span::styled(" · ", separator_style));
                map.extend([None, None, None]);
                source_offset += 3;
            }
            let (cleaned, part_map) = clean_mapped(&part.text, source_offset);
            if !cleaned.is_empty() {
                for (text, style) in summary_part_segments(part, &cleaned, banner) {
                    let style = if banner {
                        style.bg(DetailPalette::ROUND_BG)
                    } else {
                        style
                    };
                    spans.push(Span::styled(text, style));
                }
                map.extend(part_map);
            }
            source_offset += part.text.chars().count();
        }
        let style = if banner {
            Style::new().bg(DetailPalette::ROUND_BG)
        } else {
            Style::default()
        };
        self.push_line(Line::from(spans).style(style), map);
    }

    fn execution_outcome(&mut self, parts: &[document::ExecutionPart]) {
        let mut segments = vec![
            ("Outcome".to_owned(), DetailPalette::summary_header()),
            (" · ".to_owned(), DetailPalette::dim()),
        ];
        let mut map = vec![None; "Outcome · ".chars().count()];
        let mut source_offset = 0usize;
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                segments.push((" · ".to_owned(), DetailPalette::dim()));
                map.extend([None, None, None]);
                source_offset += 3;
            }
            let (cleaned, part_map) = clean_mapped(&part.text, source_offset);
            if !cleaned.is_empty() {
                segments.extend(execution_field_segments(part.field, &cleaned));
                map.extend(part_map);
            }
            source_offset += part.text.chars().count();
        }
        self.push_styled_line(segments, map, Style::default());
    }

    fn prepend_narration_glyph(&mut self, start: usize) {
        let Some(index) = (start..self.lines.len()).find(|&index| {
            self.lines[index]
                .spans
                .iter()
                .any(|span| !span.content.is_empty())
        }) else {
            return;
        };
        let old = std::mem::take(&mut self.lines[index]);
        let mut spans = Vec::with_capacity(old.spans.len() + 1);
        spans.push(Span::styled("\u{f4be} ", DetailPalette::header()));
        spans.extend(old.spans);
        self.lines[index] = Line::from(spans).style(old.style);
        if let Some(map) = self.maps.get_mut(index) {
            map.source.splice(0..0, [None, None]);
        }
    }

    fn message(&mut self, role: Role, parts: &[String], source: &str) {
        let narration = matches!(
            role,
            Role::FinalAnswer | Role::Assistant | Role::Commentary
        );
        let user = matches!(
            self.current_section_kind,
            Some(SectionKind::UserInput | SectionKind::Steering)
        );
        if matches!(role, Role::FinalAnswer | Role::Assistant) {
            let md = parts
                .join("\n")
                .lines()
                .map(clean)
                .collect::<Vec<_>>()
                .join("\n");
            let rendered = crate::answer::render(&Answer::Markdown(md));
            let maps = map_rendered_lines_to_source(&rendered, source, self.current_block);
            let start = self.lines.len();
            for (line, map) in rendered.into_iter().zip(maps) {
                self.maps.push(map);
                self.lines.push(line);
            }
            if narration && self.reveal.is_none() {
                self.prepend_narration_glyph(start);
            }
        } else {
            let start = self.lines.len();
            let mut base = 0usize;
            for part in parts {
                if narration {
                    let style = if user {
                        DetailPalette::user_body()
                    } else {
                        DetailPalette::body()
                    };
                    self.prose_with_base_styled(part, base, style);
                } else if user {
                    self.plain_with_base_styled(part, base, DetailPalette::user_body());
                } else {
                    self.plain_with_base(part, base);
                }
                base += part.chars().count() + 1;
            }
            if narration && self.reveal.is_none() {
                self.prepend_narration_glyph(start);
            }
        }
    }

    fn command(&mut self, cmd: &str) {
        for (index, (line_start, line)) in source_lines(cmd).into_iter().enumerate() {
            let prefix = if index == 0 { "$ " } else { "  " };
            let (cleaned, mut line_map) = clean_mapped(line, line_start);
            let mut combined = vec![None, None];
            combined.append(&mut line_map);
            self.push_line(
                Line::from(vec![
                    Span::styled(
                        prefix,
                        DetailPalette::reference().bg(DetailPalette::COMMAND_BG),
                    ),
                    Span::styled(
                        cleaned,
                        DetailPalette::blue().bg(DetailPalette::COMMAND_BG),
                    ),
                ])
                .style(DetailPalette::command_block()),
                combined,
            );
        }
    }

    fn block(&mut self, kind: &document::BlockKind, origin: usize) {
        self.current_block = origin;
        let source = document::block_text(kind);
        match kind {
            document::BlockKind::Section(title) => {
                self.section(title, None, false, false, false)
            }
            document::BlockKind::Summary(parts) => self.summary(parts),
            document::BlockKind::ExecutionOutcome(parts) => {
                if source.is_some() {
                    self.execution_outcome(parts);
                }
            }
            document::BlockKind::Metrics(text) => self.metrics(text.clone()),
            document::BlockKind::Field { key, value, .. } => self.field(key, value),
            document::BlockKind::Text(text) => {
                if self.current_section_kind == Some(SectionKind::Thinking) {
                    self.prose_with_base_styled(text, 0, DetailPalette::body());
                } else {
                    self.plain(text);
                }
            }
            document::BlockKind::Message { role, parts } => {
                let source = source.unwrap_or_default();
                self.message(*role, parts, &source);
            }
            document::BlockKind::Command { script, .. } => self.command(script),
            document::BlockKind::Code { text, .. } => self.plain(text),
            document::BlockKind::Diff(diff) => {
                for (offset, line) in source_lines(diff) {
                    let style = match line.chars().next() {
                        Some('+') => DetailPalette::green(),
                        Some('-') => DetailPalette::red(),
                        Some('@') => DetailPalette::yellow(),
                        _ => DetailPalette::body(),
                    };
                    let (cleaned, map) = clean_mapped(line, offset);
                    self.push_line(Line::styled(cleaned, style), map);
                }
            }
        }
    }

    fn document(&mut self, document: &document::Document) -> Option<String> {
        let mut index = 0usize;
        let mut collapsed = false;
        let mut groups: Vec<(usize, Unit, bool)> = Vec::new();
        let mut gates: Vec<DeferredGate> = Vec::new();
        let mut current_section_key = String::new();
        let mut animating_section: Option<String> = None;
        while index < document.blocks.len() {
            if let document::BlockKind::Section(title) = &document.blocks[index].kind {
                let title = title.clone();
                let key = document.blocks[index].section_key.clone();
                let kind = document.blocks[index].section_kind;
                collapsed = document.blocks[index].collapsed;
                self.current_block = document.blocks[index].origin;
                self.current_section_kind = kind;
                current_section_key = key.clone();
                let focused =
                    !key.is_empty() && self.focused_section.as_deref() == Some(key.as_str());
                let foldable = !key.is_empty();
                self.section(&title, kind, focused, foldable, collapsed);
                if foldable {
                    self.sections.push(DetailSection {
                        key,
                        line: self.lines.len() - 1,
                        collapsed,
                    });
                }
                index += 1;
                continue;
            }
            if collapsed {
                index += 1;
                continue;
            }
            if let Some(gate) = document.blocks[index].gate {
                if self.reveal.is_some() {
                    let unit = map_unit(gate.unit);
                    let start = self.lines.len();
                    let origin = document.blocks[index].origin;
                    self.block(&document.blocks[index].kind, origin);
                    gates.push(DeferredGate {
                        start,
                        end: self.lines.len(),
                        record: gate.record,
                        unit,
                        units: gate.units,
                    });
                } else {
                    let origin = document.blocks[index].origin;
                    self.block(&document.blocks[index].kind, origin);
                }
                index += 1;
                continue;
            }
            let Some(spec) = document.blocks[index].reveal else {
                let origin = document.blocks[index].origin;
                self.block(&document.blocks[index].kind, origin);
                index += 1;
                continue;
            };
            let start = self.lines.len();
            while index < document.blocks.len()
                && !matches!(document.blocks[index].kind, document::BlockKind::Section(_))
                && document.blocks[index].reveal == Some(spec)
            {
                let origin = document.blocks[index].origin;
                self.block(&document.blocks[index].kind, origin);
                index += 1;
            }
            let unit = map_unit(spec.unit);
            let complete = self.animate(start, spec.record, unit);
            groups.push((spec.record, unit, complete));
            if !complete && animating_section.is_none() {
                animating_section = Some(current_section_key.clone());
            }
        }

        let mut removed: Vec<(usize, usize)> = Vec::new();
        for gate in gates {
            let complete = match self.reveal.as_ref() {
                None => true,
                Some(reveal) => {
                    let matching: Vec<bool> = groups
                        .iter()
                        .filter(|(record, unit, _)| {
                            *record == gate.record && *unit == gate.unit
                        })
                        .map(|(_, _, complete)| *complete)
                        .collect();
                    if matching.is_empty() {
                        reveal.complete_raw(gate.record, gate.unit, gate.units)
                    } else {
                        matching.into_iter().all(|complete| complete)
                    }
                }
            };
            if !complete && gate.start < gate.end {
                removed.push((gate.start, gate.end));
            }
        }
        if !removed.is_empty() {
            remove_line_ranges(&mut self.lines, &mut self.maps, &mut self.sections, &mut removed);
        }
        if let Some(reveal) = &mut self.reveal {
            reveal.pending = groups.iter().any(|(_, _, complete)| !complete);
        }
        animating_section
    }
}

fn map_unit(unit: document::RevealUnit) -> Unit {
    match unit {
        document::RevealUnit::Text => Unit::Text,
        document::RevealUnit::Output => Unit::Output,
        document::RevealUnit::Lines => Unit::Lines,
    }
}

struct DeferredGate {
    start: usize,
    end: usize,
    record: usize,
    unit: Unit,
    units: usize,
}

fn remove_line_ranges(
    lines: &mut Vec<Line<'static>>,
    maps: &mut Vec<LineMap>,
    sections: &mut [DetailSection],
    ranges: &mut [(usize, usize)],
) {
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for &(start, end) in ranges.iter() {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let removed_before = |index: usize| {
        merged
            .iter()
            .take_while(|(start, _)| *start < index)
            .map(|(start, end)| (*end).min(index).saturating_sub(*start))
            .sum::<usize>()
    };
    let mut range_index = 0usize;
    let mut kept_lines = Vec::with_capacity(lines.len());
    let mut kept_maps = Vec::with_capacity(maps.len());
    for (index, line) in lines.iter().enumerate() {
        while range_index < merged.len() && index >= merged[range_index].1 {
            range_index += 1;
        }
        if range_index < merged.len()
            && index >= merged[range_index].0 && index < merged[range_index].1
        {
            continue;
        }
        kept_lines.push(line.clone());
        if let Some(map) = maps.get(index) {
            kept_maps.push(map.clone());
        }
    }
    for section in sections.iter_mut() {
        section.line = section.line.saturating_sub(removed_before(section.line));
    }
    *lines = kept_lines;
    *maps = kept_maps;
}

pub(crate) fn file(s: &Session, a: &Activity) -> Option<std::path::PathBuf> {
    target(&s.semantic_activity(&a.id)?.content)
}

pub(crate) fn target(content: &Content<'_>) -> Option<std::path::PathBuf> {
    match content {
        Content::Shell(shell) => shell
            .paths
            .iter()
            .find_map(|p| workspace_file(p, shell.cwd)),
        Content::Tool(tool) => tool
            .calls
            .iter()
            .find_map(|c| workspace_file(c.path()?, c.cwd())),
        Content::Files(files) => files
            .changes
            .as_ref()?
            .iter()
            .find_map(|c| workspace_file(c.path, None)),
        _ => None,
    }
}

fn workspace_file(path: &str, cwd: Option<&str>) -> Option<std::path::PathBuf> {
    use std::path::{Component, Path};
    let root = std::env::current_dir().ok()?;
    let path = Path::new(path);
    let candidate = if path.is_absolute() {
        path.to_owned()
    } else {
        if path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))) {
            return None;
        }
        root.join(cwd.unwrap_or("")).join(path)
    };
    // Reject foreign roots and traversal before touching a source-supplied location.
    let relative = candidate.strip_prefix(&root).ok()?;
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    if candidate.to_str()?.chars().any(char::is_control) || relative.to_str()?.contains(':') {
        return None;
    }
    #[cfg(unix)]
    if candidate.to_str()?.contains('\\') {
        return None;
    }
    // Do not follow a symlink or junction into a different workspace or a share.
    let mut local = root.clone();
    for component in relative.components() {
        local.push(component);
        let meta = local.symlink_metadata().ok()?;
        if meta.is_symlink() {
            return None;
        }
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
            return None;
        }
    }
    if !local.is_file() || local.canonicalize().ok()? != root.canonicalize().ok()?.join(relative) {
        return None;
    }
    Some(candidate)
}

fn clock(raw: &str) -> Option<time::OffsetDateTime> {
    use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};
    if let Ok(ms) = raw.parse::<i64>() {
        return OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok();
    }
    OffsetDateTime::parse(raw, &Rfc3339)
        .ok()?
        .checked_to_offset(UtcOffset::UTC)
}

fn observed(t: time::OffsetDateTime, date: bool) -> String {
    let prefix = if date {
        format!("{:04}-{:02}-{:02} ", t.year(), u8::from(t.month()), t.day())
    } else {
        String::new()
    };
    format!(
        "{prefix}{:02}:{:02}:{:02}.{:03}",
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

fn observation_line(t: &semantic::Timing<'_>) -> Option<String> {
    let first = t.first_observed.and_then(clock);
    let last = t.last_observed.and_then(clock);
    Some(match (first, last) {
        (Some(a), Some(b)) if a != b => {
            let date = a.date() != b.date();
            format!(
                "Observed · {} – {} UTC",
                observed(a, date),
                observed(b, date)
            )
        }
        (Some(a), _) => format!("Observed · {} UTC", observed(a, false)),
        (_, Some(b)) => format!("Last observed · {} UTC", observed(b, false)),
        _ => return None,
    })
}

fn timing_gap(gap: semantic::TimingGap) -> &'static str {
    use semantic::TimingGap::*;
    match gap {
        NoSample => "no sampled history",
        NoFreshInput => "no fresh sampled input",
        UncertainHistory => "uncertain input history",
        AmbiguousOwnership => "ambiguous attribution",
        MissingEndpoint => "no accounting observation",
        InvalidClock => "missing or incompatible timestamps",
        Reversed => "observations out of order",
    }
}

pub(crate) fn heat_duration(view: &SemanticActivity<'_>) -> Option<Duration> {
    if let Some((d, _)) = view.duration() {
        return Some(d);
    }
    if let Content::Tool(tool) = &view.content {
        return tool.call_to_result;
    }
    let Content::Model(model) = &view.content else {
        return None;
    };
    let response = model.response_timing.as_ref()?;
    response
        .heatmap_eligible()
        .then_some(response.accounting.elapsed.ok())
        .flatten()
}

fn response_clock(o: semantic::ObservationRef<'_>) -> Option<time::OffsetDateTime> {
    let value = o.timestamp?;
    match value {
        serde_json::Value::String(raw) => clock(raw),
        _ => clock(&value.as_i64()?.to_string()),
    }
}

pub(crate) fn execution_timing(view: &SemanticActivity<'_>) -> Vec<String> {
    use semantic::TimingWarning::*;
    if let Some((duration, source)) = view.duration() {
        let value = elapsed(duration);
        return vec![match source {
            semantic::DurationSource::InferredWrapper => {
                format!("Duration · ≈{value} · Inferred wrapper")
            }
            _ => format!("Duration · {value}"),
        }];
    }
    if let Content::Tool(tool) = &view.content {
        if let Some(d) = tool.call_to_result {
            return vec![format!("Call to result · ≈{}", elapsed(d))];
        }
    }
    let mut lines = vec!["Duration · Unavailable".into()];
    let Content::Model(model) = &view.content else {
        return lines;
    };
    let Some(t) = &model.response_timing else {
        return lines;
    };
    if let Ok(d) = t.accounting.elapsed {
        lines[0] = format!("Response · ≈{}", elapsed(d));
        if let Ok(first) = t.first_output.elapsed {
            lines.push(format!("First output observed · ≈{}", elapsed(first)));
        }
        if let (Some(a), Some(b)) = (
            t.input.and_then(response_clock),
            t.accounting.observation.and_then(response_clock),
        ) {
            let date = a.date() != b.date();
            lines.push(format!(
                "{} – {} UTC · Inferred",
                observed(a, date),
                observed(b, date)
            ));
        }
    }
    if let Some(warning) = t.warning {
        lines.push(match warning {
            AccountingDelay(gap) => format!("Uncertain · {} gap after last output", elapsed(gap)),
            AccountingBeforeOutput => "Uncertain · Response end preceded output".into(),
            UncertainOutputClock => "Uncertain · Output timestamp unavailable".into(),
            CompetingWork => "Uncertain · Other model activity overlaps".into(),
        });
    }
    lines
}

fn response_metadata(lines: &mut Vec<String>, t: &semantic::ResponseTiming<'_>) {
    lines.push(match t.accounting.elapsed {
        Ok(d) => format!("Sampled input to accounting · ≈{} · Inferred", elapsed(d)),
        Err(gap) => format!("Response interval · Unavailable · {}", timing_gap(gap)),
    });
    if let Some(warning) = t.warning {
        lines.push(format!("Excluded from response coloring · {warning:?}"));
    }
    match t.first_output.elapsed {
        Ok(duration) => lines.push(format!("First output · ≈{} · Inferred", elapsed(duration))),
        Err(gap) => lines.push(format!("First output · Unavailable · {}", timing_gap(gap))),
    }
    if let Some(cutoff) = t.sampled_through {
        lines.push(format!("Sampled through history sequence {cutoff}"));
    }
    if let Some(input) = t.input {
        let raw = match input.timestamp {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => "timestamp unavailable".into(),
        };
        lines.push(format!("Sampled input · line {} · {raw}", input.line));
    }
    for (label, interval) in [
        ("Accounting", &t.accounting),
        ("First projected output", &t.first_output),
    ] {
        if let Some(o) = interval.observation {
            let evidence = match interval.elapsed {
                Ok(_) => "inferred from observations",
                Err(gap) => timing_gap(gap),
            };
            lines.push(format!("{label} · line {} · {evidence}", o.line));
        }
    }
    if let Some(last) = t
        .last_output
        .filter(|o| Some(*o) != t.first_output.observation)
    {
        lines.push(format!("Last projected output · line {}", last.line));
    }
}

fn timestamp(raw: &str) -> String {
    if raw.parse::<i64>().is_ok() {
        if let Some(t) = clock(raw) {
            return format!("{} UTC", observed(t, true));
        }
    }
    raw.to_owned()
}

fn elapsed(d: Duration) -> String {
    let ms = d.as_millis();
    if ms == 0 && !d.is_zero() {
        return "<1 ms".into();
    }
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59999 => format!("{}.{:03} s", ms / 1000, ms % 1000),
        _ => format!("{} min {}.{:03} s", ms / 60000, ms / 1000 % 60, ms % 1000),
    }
}

fn occurrence_metadata(lines: &mut Vec<String>, o: &Occurrence) {
    lines.push(format!("{} · {:?} · line {}", o.role, o.evidence, o.line));
    for (label, field) in [
        ("Content ID", &o.content_id),
        ("Phase", &o.phase),
        ("Status", &o.status),
        ("Reference", &o.reference),
    ] {
        if let Some(entry) = field {
            lines.push(format!("  {label} {entry}"));
        }
    }
}

pub(crate) fn duration_line(view: &SemanticActivity<'_>) -> String {
    use semantic::DurationSource::*;
    let Some((duration, source)) = view.duration() else {
        return "Duration · Unavailable".into();
    };
    let label = match source {
        Recorded => "Recorded",
        Timestamps => "From timestamps",
        InferredWrapper => "Inferred wrapper",
    };
    format!("Duration · {} · {label}", elapsed(duration))
}

pub(crate) fn timing(view: &SemanticActivity<'_>, context: bool) -> String {
    let mut parts = vec![];
    if let Content::Shell(shell) = &view.content {
        if let Some(code) = shell.exit_code {
            parts.push(format!("exit {code}"));
        }
    }
    if context {
        if let Some(d) = view.timing.duration {
            parts.push(elapsed(d));
        }
    }
    if let Some(d) = view.timing.first_token {
        parts.push(format!("first token {}", elapsed(d)));
    }
    parts.join("  ")
}

pub(crate) fn detail(
    s: &Session,
    view: &SemanticActivity<'_>,
    palette: &Palette,
) -> Vec<Line<'static>> {
    playback_detail(s, view, palette, None, 0).0
}

/// Section disclosure inputs for a Detail document build: manual expansion
/// overrides, temporary reveals, focused section, and whether live mode
/// auto-unfolds the current section (Fold/Hide included, nothing stored).
pub(crate) type SectionDisclosure<'a> = (
    &'a BTreeMap<String, bool>,
    &'a BTreeSet<String>,
    Option<&'a str>,
    AutoReveal,
);

fn apply_section_disclosure(
    document: &mut document::Document,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) {
    if sections.3 != AutoReveal::Off {
        let frontier = match sections.3 {
            AutoReveal::Frontier(line) => Some(line),
            _ => None,
        };
        document.apply_detail_settings_with_auto_reveal(
            settings,
            sections.0,
            sections.1,
            frontier,
        );
    } else {
        document.apply_detail_settings_with_reveals(settings, sections.0, sections.1);
    }
}

#[derive(Clone, Copy)]
struct RevealInput<'a> {
    player: Option<&'a crate::session::playback::Playback>,
    rate: u32,
    activity: Option<&'a Activity>,
    session: Option<&'a Session>,
}

impl<'a> RevealInput<'a> {
    fn reveal(self) -> Option<Reveal<'a>> {
        self.player
            .map(|player| Reveal::new(player, self.rate, self.activity, self.session))
    }
}

struct RenderedBody {
    header: Vec<document::SummaryHeaderLine>,
    detail: GroupedDetail,
    animating_section: Option<String>,
}

fn build_rendered_body<'a>(
    document: &document::Document,
    focused: Option<&str>,
    reveal: RevealInput<'a>,
    with_header: bool,
) -> RenderedBody {
    let header = if with_header {
        document.summary_header_lines()
    } else {
        Vec::new()
    };
    let mut reveal_state = reveal.reveal();
    if let (Some(state), Some(player), Some(session)) =
        (&mut reveal_state, reveal.player, reveal.session)
    {
        state.set_schedule(Some(RevealSchedule::for_document(
            document, session, player, true,
        )));
    }
    let mut body = Body {
        lines: vec![],
        maps: Vec::new(),
        reveal: reveal_state,
        focused_section: focused.map(str::to_owned),
        sections: Vec::new(),
        current_block: usize::MAX,
        current_section_kind: None,
    };
    let animating_section = body.document(document);
    if with_header {
        let drop = header.len().min(body.lines.len());
        if drop > 0 {
            body.lines.drain(0..drop);
            body.maps.drain(0..drop.min(body.maps.len()));
            for section in &mut body.sections {
                section.line = section.line.saturating_sub(drop);
            }
        }
    }
    let pending = body.reveal.as_ref().is_some_and(|r| r.pending);
    RenderedBody {
        header,
        detail: GroupedDetail {
            lines: body.lines,
            maps: body.maps,
            pending,
            sections: body.sections,
        },
        animating_section,
    }
}

fn render_document(
    mut document: document::Document,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
    reveal: RevealInput<'_>,
    with_header: bool,
) -> RenderedBody {
    if matches!(sections.3, AutoReveal::Frontier(_)) && reveal.player.is_some() {
        let mut baseline = document.clone();
        baseline.apply_detail_settings_with_reveals(settings, sections.0, sections.1);
        let built = build_rendered_body(&baseline, sections.2, reveal, with_header);
        if built.animating_section.is_some() {
            return built;
        }
        let frontier = match sections.3 {
            AutoReveal::Frontier(line) => Some(line),
            _ => None,
        };
        document.apply_detail_settings_with_auto_reveal(
            settings,
            sections.0,
            sections.1,
            frontier,
        );
        return build_rendered_body(&document, sections.2, reveal, with_header);
    }
    apply_section_disclosure(&mut document, settings, sections);
    build_rendered_body(&document, sections.2, reveal, with_header)
}

pub(crate) fn playback_detail(
    s: &Session,
    view: &SemanticActivity<'_>,
    palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
) -> (Vec<Line<'static>>, bool) {
    let expansion = BTreeMap::new();
    let reveals = BTreeSet::new();
    let detail = content_playback_detail_interactive(
        s,
        view,
        palette,
        player,
        rate,
        (&expansion, &reveals, None, AutoReveal::Off),
    );
    (detail.lines, detail.pending)
}

pub(crate) fn content_playback_detail_interactive(
    s: &Session,
    view: &SemanticActivity<'_>,
    palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    content_playback_detail_with_settings(
        s,
        view,
        palette,
        player,
        rate,
        &DetailSettings::default(),
        sections,
    )
}

pub(crate) fn content_playback_detail_with_settings(
    s: &Session,
    view: &SemanticActivity<'_>,
    _palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    let document = document::content(s, view);
    render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: Some(s.resolved(view.id).expect("activity from current snapshot")),
            session: Some(s),
        },
        false,
    )
    .detail
}

#[allow(dead_code)]
pub(crate) fn grouped_playback_detail_interactive(
    s: &Session,
    view: &SemanticActivity<'_>,
    group: &crate::session::InferenceGroup,
    _palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    grouped_playback_detail_with_settings(
        s,
        view,
        group,
        player,
        rate,
        &DetailSettings::default(),
        sections,
    )
}

pub(crate) fn grouped_playback_detail_with_settings(
    s: &Session,
    view: &SemanticActivity<'_>,
    group: &crate::session::InferenceGroup,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    let document = document::inference(s, group);
    render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: Some(s.resolved(view.id).expect("activity from current snapshot")),
            session: Some(s),
        },
        false,
    )
    .detail
}

pub(crate) fn action_playback_detail_with_settings(
    s: &Session,
    view: &SemanticActivity<'_>,
    group: &crate::session::ActionGroup,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    let document = document::action(s, group);
    render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: Some(s.resolved(view.id).expect("activity from current snapshot")),
            session: Some(s),
        },
        false,
    )
    .detail
}

/// Build one Round Detail document once, returning its compact fixed header
/// lines and the interactive body with that header already removed.
pub(crate) fn round_detail_with_header(
    s: &Session,
    round: crate::session::RoundResource<'_>,
    _palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> (Vec<document::SummaryHeaderLine>, GroupedDetail) {
    let model = round.model();
    let document = document::round(s, &round);
    let rendered = render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: Some(model.activity()),
            session: Some(s),
        },
        true,
    );
    (rendered.header, rendered.detail)
}

fn full_usage_text(usage: &semantic::Tokens) -> String {
    let parts: Vec<_> = [
        ("input", usage.input),
        ("output", usage.output),
        ("cached input", usage.cached_input),
        ("cache write", usage.cache_write),
        ("reasoning", usage.reasoning),
        ("total", usage.total),
    ]
    .into_iter()
    .filter_map(|(label, value)| value.map(|value| format!("{value} {label}")))
    .collect();
    if parts.is_empty() {
        "Unavailable".into()
    } else {
        parts.join(" · ")
    }
}

pub(crate) fn round_metadata(
    s: &Session,
    round: crate::session::RoundResource<'_>,
) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("Metadata")];
    if let Some(turn) = round.parent_turn() {
        lines.push(Line::raw(clean(&format!(
            "Turn {:02} · {} · {}",
            turn.number(),
            turn.id(),
            turn.state().as_str()
        ))));
    } else if let Some(turn) = round.turn_id() {
        lines.push(Line::raw(clean(&format!("Turn {turn} · unavailable"))));
    } else {
        lines.push(Line::raw("Turn · unassociated"));
    }
    lines.push(Line::raw(clean(&format!(
        "Round {:02} · {}",
        round.number(),
        round.id()
    ))));
    if let Some(response) = round.response_id() {
        lines.push(Line::raw(clean(&format!("Response ID {response}"))));
    }
    if let Some(window) = round.window() {
        lines.push(Line::raw(clean(&format!("Window {window}"))));
    }
    if let Some(sampled) = round.sampled_through() {
        lines.push(Line::raw(format!(
            "Sampled through history sequence {sampled}"
        )));
    }
    if let Some(model) = round.model().model_name() {
        lines.push(Line::raw(clean(&format!("Model {model}"))));
    }
    lines.push(Line::raw(clean(&match round.usage() {
        Some(usage) => format!("Tokens · {}", full_usage_text(&usage)),
        None => "Tokens · Unavailable".into(),
    })));
    let summary = round.usage_summary();
    if summary.partial {
        let detail = if summary.rounds_missing_usage > 0 {
            format!(
                "{} of {} rounds recorded",
                summary.rounds_with_usage, summary.rounds_total
            )
        } else {
            "some fields missing".into()
        };
        lines.push(Line::raw(clean(&format!("Usage · partial · {detail}"))));
    }
    let model_view = round.model().semantic();
    if let Content::Model(model) = &model_view.content {
        if model.missing_outputs {
            lines.push(Line::raw("Coverage · response items unavailable"));
        }
    }
    for gap in round.gaps() {
        lines.push(Line::raw(clean(&format!("Coverage · {gap}"))));
    }
    for gap in round.model().gaps() {
        lines.push(Line::raw(clean(&format!("Coverage · {gap}"))));
    }
    if !round.has_outputs() {
        lines.push(Line::raw("Response content · unavailable"));
    }
    for (index, occurrence) in round.inputs().enumerate() {
        lines.push(Line::raw(clean(&format!("Round input {}:", index + 1))));
        let mut fields = Vec::new();
        occurrence_metadata(&mut fields, occurrence.occurrence());
        for field in fields {
            lines.push(Line::raw(clean(&format!("  {field}"))));
        }
    }
    let mut model_lines = metadata(s, round.model().activity());
    if !model_lines.is_empty() {
        model_lines.remove(0);
    }
    lines.extend(model_lines);
    for child in round.children() {
        match child {
            crate::session::RoundChild::Execution(execution) => {
                lines.push(Line::default());
                lines.push(Line::raw(format!("Execution · {}", execution.id())));
                lines.extend(metadata(s, execution.activity().activity()));
                for command in execution.commands() {
                    lines.push(Line::default());
                    lines.push(Line::raw(format!("Command · {}", command.id())));
                    lines.extend(metadata(s, command.activity()));
                }
            }
            crate::session::RoundChild::Activity(activity) => {
                lines.push(Line::default());
                lines.push(Line::raw(format!("Standalone · {}", activity.id())));
                lines.extend(metadata(s, activity.activity()));
            }
            _ => (),
        }
    }
    lines
}

pub(crate) fn round_file(
    session: &Session,
    round: crate::session::RoundResource<'_>,
) -> Option<std::path::PathBuf> {
    for child in round.children() {
        match child {
            crate::session::RoundChild::Execution(execution) => {
                if let Some(path) = file(session, execution.activity().activity()) {
                    return Some(path);
                }
                for command in execution.commands() {
                    if let Some(path) = file(session, command.activity()) {
                        return Some(path);
                    }
                }
            }
            crate::session::RoundChild::Activity(activity) => {
                if let Some(path) = file(session, activity.activity()) {
                    return Some(path);
                }
            }
            _ => (),
        }
    }
    None
}

pub(crate) fn supplementary_playback_detail_with_settings(
    s: &Session,
    _palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    let document = document::supplementary(s);
    render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: None,
            session: Some(s),
        },
        false,
    )
    .detail
}

pub(crate) fn turn_playback_detail_with_settings(
    s: &Session,
    turn: crate::session::TurnResource<'_>,
    _palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    let document = document::turn(s, &turn);
    render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: None,
            session: Some(s),
        },
        false,
    )
    .detail
}

fn turn_duration_metadata(turn: &crate::session::TurnResource<'_>) -> String {
    use semantic::DurationSource::*;
    let Some((duration, source)) = turn.duration() else {
        return "Duration · Unavailable".into();
    };
    let label = match source {
        Recorded => "Recorded",
        Timestamps => "From timestamps",
        InferredWrapper => "Inferred wrapper",
    };
    format!("Duration · {} · {label}", elapsed(duration))
}

/// Bounded evidence summary for one Turn. It describes the turn itself and its
/// direct messages/final answers without materializing child Round documents.
pub(crate) fn turn_metadata(
    s: &Session,
    turn: crate::session::TurnResource<'_>,
) -> Vec<Line<'static>> {
    let mut lines = vec!["Metadata".to_owned()];
    lines.push(format!(
        "Turn {:02} · {} · {}",
        turn.number(),
        turn.id(),
        turn.state().as_str()
    ));
    if let Some(started) = turn.started_at_ms() {
        lines.push(format!("Started {}", timestamp(&started.to_string())));
    } else {
        lines.push("Started Unavailable".into());
    }
    if let Some(completed) = turn.completed_at_ms() {
        lines.push(format!("Completed {}", timestamp(&completed.to_string())));
    }
    lines.push(turn_duration_metadata(&turn));
    let summary = turn.usage_summary();
    if summary.is_available() {
        lines.push(format!("Tokens · {}", full_usage_text(&summary.tokens())));
    } else {
        lines.push("Tokens · Unavailable".into());
    }
    if summary.partial {
        let detail = if summary.rounds_missing_usage > 0 {
            format!(
                "{} of {} rounds recorded",
                summary.rounds_with_usage, summary.rounds_total
            )
        } else {
            "some fields missing".into()
        };
        lines.push(format!("Usage · partial · {detail}"));
    }
    let counts = turn.counts();
    lines.push(format!(
        "Rounds {} · Executions {} · Commands {}",
        counts.rounds, counts.executions, counts.commands
    ));
    lines.push(format!("Source {}", s.source));
    for observation in turn.observations() {
        lines.push(format!(
            "Observed · line {} · {}",
            observation.line, observation.event
        ));
        if let Some(observed_at) = &observation.observed_at {
            lines.push(format!("  observed_at = {observed_at}"));
        }
        if let Some(duration_ms) = observation.duration_ms {
            lines.push(format!("  duration_ms = {duration_ms}"));
        }
        for (key, value) in &observation.native {
            if !value.is_null() {
                lines.push(format!("  {key} = {value}"));
            }
        }
    }
    for (index, message) in turn.requests().enumerate() {
        lines.push(format!(
            "Request {} · line {} · {}",
            index + 1,
            message.line(),
            message.role()
        ));
        let mut fields = Vec::new();
        occurrence_metadata(&mut fields, message.occurrence());
        for field in fields {
            lines.push(format!("  {field}"));
        }
        if let Some(round) = message.round_id() {
            lines.push(format!("  Round {round} · {:?}", message.round_evidence()));
        }
    }
    for (index, answer) in turn.final_answers().enumerate() {
        lines.push(format!(
            "Final answer {} · line {} · Round {}",
            index + 1,
            answer.line(),
            answer.round().number()
        ));
        let mut fields = Vec::new();
        occurrence_metadata(&mut fields, answer.occurrence());
        for field in fields {
            lines.push(format!("  {field}"));
        }
    }
    lines
        .into_iter()
        .map(|line| Line::raw(clean(&line)))
        .collect()
}

pub(crate) fn execution_playback_detail_with_settings(
    s: &Session,
    execution: crate::session::ExecutionResource<'_>,
    _palette: &Palette,
    player: Option<&crate::session::playback::Playback>,
    rate: u32,
    settings: &DetailSettings,
    sections: SectionDisclosure<'_>,
) -> GroupedDetail {
    let document = document::execution(s, &execution);
    render_document(
        document,
        settings,
        sections,
        RevealInput {
            player,
            rate,
            activity: None,
            session: Some(s),
        },
        false,
    )
    .detail
}

/// Bounded evidence summary for one semantic Execution and its associated
/// commands. Nested command raw records and unresolved result payloads remain
/// available here without duplicating them in the ordinary Detail body.
pub(crate) fn execution_metadata(
    s: &Session,
    execution: crate::session::ExecutionResource<'_>,
) -> Vec<Line<'static>> {
    let mut lines = vec!["Metadata".to_owned()];
    lines.push(format!("Execution ID {}", execution.id()));
    lines.push(format!(
        "Kind {:?} · Status {:?}",
        execution.kind(),
        execution.status()
    ));
    if let Some(invocation) = execution.invocation_id() {
        lines.push(format!("Invocation ID {invocation}"));
    } else {
        lines.push("Invocation ID Unavailable".into());
    }
    if let Some(round) = execution.round() {
        if let Some(turn) = round.parent_turn() {
            lines.push(format!("Turn {:02} · {}", turn.number(), turn.id()));
        } else if let Some(turn) = round.turn_id() {
            lines.push(format!("Turn {turn}"));
        } else {
            lines.push("Turn · unavailable".into());
        }
        lines.push(format!("Round {:02} · {}", round.number(), round.id()));
    } else {
        if let Some(turn) = execution.turn() {
            lines.push(format!("Turn {turn}"));
        } else {
            lines.push("Turn · unavailable".into());
        }
        lines.push("Round · unavailable".into());
    }
    lines.push(format!(
        "Association evidence {:?} · Invocation evidence {:?} · Result evidence {}",
        execution.association_evidence(),
        execution.invocation_evidence(),
        execution
            .result_evidence()
            .map(|evidence| format!("{evidence:?}"))
            .unwrap_or_else(|| "Unavailable".into())
    ));
    let base = metadata(s, execution.activity().activity());
    for line in base.into_iter().skip(1) {
        lines.push(line.to_string());
    }
    for command in execution.commands() {
        lines.push(String::new());
        lines.push(format!("Command · {}", command.id()));
        let command_metadata = metadata(s, command.activity());
        for line in command_metadata.into_iter().skip(1) {
            lines.push(line.to_string());
        }
    }
    lines.into_iter().map(Line::raw).collect()
}

pub(crate) fn supplementary_metadata(s: &Session) -> Vec<Line<'static>> {
    let mut lines = session_metadata(s);
    lines.push(Line::default());
    for (category, activity) in document::supplementary_activities(s) {
        lines.push(Line::raw(format!("{} · {}", category, activity.id())));
        lines.extend(metadata(s, activity.activity()));
        lines.push(Line::default());
    }
    lines
}

pub(crate) fn action_metadata(
    s: &Session,
    tool: &Activity,
    group: &crate::session::ActionGroup,
) -> Vec<Line<'static>> {
    let mut lines = metadata(s, tool);
    if let Some(command) = s.resolved(&group.command) {
        lines.push(Line::default());
        lines.push(Line::raw(format!(
            "Member Command · {} · {:?}",
            command.id, group.evidence
        )));
        lines.extend(metadata(s, command));
    }
    lines
}

pub(crate) fn grouped_metadata(
    s: &Session,
    a: &Activity,
    group: &crate::session::InferenceGroup,
) -> Vec<Line<'static>> {
    let mut lines = metadata(s, a);
    for related in &group.related {
        lines.push(Line::raw(format!(
            "Related {:?} · {} · #{}",
            related.kind,
            related.id,
            related.slot + 1
        )));
    }
    for member in &group.members {
        let Some(activity) = s.resolved(&member.id) else {
            continue;
        };
        lines.push(Line::default());
        lines.push(Line::raw(format!(
            "Member {:?} · {} · line {}",
            activity.kind, activity.id, member.line
        )));
        lines.extend(metadata(s, activity));
    }
    lines
}

fn playback_clock(time: Option<(Duration, bool)>) -> String {
    let Some((time, adjusted)) = time else {
        return "—".into();
    };
    let prefix = if adjusted { "≈" } else { "" };
    let secs = time.as_secs();
    if secs == 0 && !time.is_zero() {
        return format!("{prefix}{}", elapsed(time));
    }
    format!(
        "{prefix}{:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

pub(crate) fn session_progress(
    player: Option<&crate::session::playback::Playback>,
    activity: &Activity,
    position: usize,
    count: usize,
    width: u16,
) -> Vec<String> {
    let label = if player.is_some_and(|p| p.open().is_some()) {
        "Observed"
    } else {
        "Session"
    };
    let percent = (100 * position + count / 2) / count;
    let counts = format!("{label} · {position}/{count} ({percent}%)");
    let at = playback_clock(player.and_then(|p| p.position(activity.first_observation()?)));
    let total = playback_clock(player.and_then(|p| p.total()));
    let times = format!("{at} / {total}");
    if counts.chars().count() + times.chars().count() + 3 <= usize::from(width) {
        vec![format!("{counts} · {times}")]
    } else {
        vec![counts, times]
    }
}

pub(crate) fn input_detail(
    s: &Session,
    input: crate::context::Input<'_>,
    view: &SemanticActivity<'_>,
    palette: &Palette,
    expanded: bool,
    player: Option<&crate::session::playback::Playback>,
) -> Vec<Line<'static>> {
    let o = input.item;
    let round = input.model.round.as_ref().unwrap();
    let mut body = Body {
        lines: vec![],
        maps: Vec::new(),
        reveal: None,
        focused_section: None,
        sections: Vec::new(),
        current_block: usize::MAX,
        current_section_kind: None,
    };
    body.metrics(format!(
        "Round {:02} · input {} · {} · line {}",
        input.number,
        input.index + 1,
        o.role,
        o.line
    ));
    let origin = input
        .origin
        .map_or_else(|| "unknown".into(), |n| format!("interval {:02}", n + 1));
    let source = if input.origin.is_some() && player.is_some() {
        format!(
            " · first seen {}",
            playback_clock(player.and_then(|p| p.position(o.line)))
        )
    } else {
        String::new()
    };
    body.metrics(format!("Origin {origin} · {:?}{source}", o.evidence));
    if let Some(first) = input.prior.filter(|_| o.evidence == Evidence::Unavailable) {
        body.metrics(format!("Unavailable position also in round {first:02}"));
    } else if let Some(first) = input.prior {
        body.metrics(format!(
            "Retained · {:?} · also in round {first:02}",
            o.evidence
        ));
    } else {
        body.metrics("Prior retention unknown".into());
    }
    if let Some(reference) = &o.reference {
        body.field("Reference", reference);
    }
    if let Some(bound) = round.sampled_through {
        body.metrics(format!("Sampled through {bound}"));
    }
    for gap in &round.gaps {
        body.metrics(format!("Coverage · {gap}"));
    }
    if expanded {
        let mut lines = vec![
            format!("Source {}", s.source),
            format!("Model ID {}", input.model.id),
        ];
        occurrence_metadata(&mut lines, o);
        if let Some(window) = &round.window {
            lines.push(format!("Window {window}"));
        }
        if let Some(response) = &round.response_id {
            lines.push(format!("Response {response}"));
        }
        for l in lines {
            body.plain(&l);
        }
    } else if o.content_id.is_none() {
        body.plain("Content unavailable · no body in the source projection");
    } else {
        body.lines.extend(detail(s, view, palette));
    }
    body.lines
}

pub(crate) fn metadata(s: &Session, a: &Activity) -> Vec<Line<'static>> {
    let mut lines = vec!["Metadata".into()];
    let view = s.semantic_activity(&a.id).unwrap();
    lines.push(duration_line(&view));
    lines.extend(observation_line(&view.timing));
    if let Content::Model(model) = &view.content {
        if model.response_recorded {
            lines.push("Response recorded".into());
        }
        lines.push(format!("Request status · {:?}", view.status));
        if let Some(timing) = &model.response_timing {
            response_metadata(&mut lines, timing);
        }
    }
    if let Content::Shell(shell) = &view.content {
        if let Some(name) = shell.shell {
            lines.push(format!("Shell {name}"));
        }
        if let Some(cwd) = shell.cwd {
            lines.push(format!("Working directory {cwd}"));
        }
        for path in &shell.paths {
            lines.push(format!("Path {path}"));
        }
        if let Some(code) = shell.exit_code {
            lines.push(format!("Exit code {code}"));
        }
    }
    let t = view.timing;
    if let Some(time) = t.first_observed {
        lines.push(format!("Observed {}", timestamp(time)));
    }
    if let Some(time) = t
        .last_observed
        .filter(|&last| Some(last) != t.first_observed)
    {
        lines.push(format!("Last observed {}", timestamp(time)));
    }
    if let Some(d) = t.first_token {
        lines.push(format!("First token after {}", elapsed(d)));
    }
    for (label, ms) in [
        ("Started", t.started_at_ms),
        ("Completed", t.completed_at_ms),
    ] {
        if let Some(ms) = ms {
            lines.push(format!("{label} {}", timestamp(&ms.to_string())));
        }
    }
    for gap in a.gaps.iter().chain(a.round.iter().flat_map(|r| &r.gaps)) {
        lines.push(format!("Gap: {gap}"));
    }
    lines.push(format!("Source {}", s.source));
    lines.push(format!("Activity ID {}", a.id));
    if let Some(index) = s.semantic_projection().activity_index(&a.id) {
        if let Some(execution) = s.semantic_projection().execution(index) {
            for reason in execution.unsupported_reasons() {
                lines.push(format!("Codex expression · {reason}"));
            }
        }
    }
    let projection = s.semantic_projection();
    if let Some(provenance) = projection.recovered_provenance.get(&a.id) {
        lines.extend(provenance.iter().cloned());
    }
    if let Some(turn) = &a.turn {
        lines.push(format!("Turn {turn}"))
    }
    if s.source.starts_with("codex:") && a.round.is_some() {
        lines.push("Round membership can be inferred from rollout ordering. The outbound request is unavailable.".into());
    }
    for o in a
        .details
        .iter()
        .chain(a.round.iter().flat_map(|r| &r.outputs))
    {
        occurrence_metadata(&mut lines, o);
    }
    let mut related = Some(a);
    let projection = s.semantic_projection();
    let reference = |id: &str| {
        projection
            .execution_order
            .iter()
            .position(|&index| s.activities[index].id == id)
            .map_or_else(|| id.to_owned(), |i| format!("#{} · {id}", i + 1))
    };
    // Commands can be nested under a tool under a model. Never infer from adjacency.
    for _ in 0..3 {
        let Some(item) = related else { break };
        if let Some(round) = &item.round {
            let number = s
                .execution()
                .take_while(|x| x.id != item.id)
                .filter(|x| x.round.is_some())
                .count()
                + 1;
            if item.id == a.id {
                lines.push(format!("Model round {number}"));
            } else {
                lines.push(format!("Model round {number} · {}", reference(&item.id)));
            }
            if let Some(response) = &round.response_id {
                lines.push(format!("Response {response}"))
            }
            break;
        }
        related = item
            .links
            .iter()
            .find_map(parent)
            .and_then(|(id, _)| s.resolved(id));
    }
    for r in &a.records {
        lines.push(format!("Recorded · line {} · {}", r.line, r.event));
        if let Some(raw) = &r.observed_at {
            lines.push(format!("  observed_at = {raw}"))
        }
        if let Some(ms) = r.duration_ms {
            lines.push(format!("  duration_ms = {ms}"))
        }
        for (key, value) in &r.native {
            if !value.is_null() {
                lines.push(format!("  {key} = {value}"))
            }
        }
    }
    for link in &a.links {
        if let Some((id, evidence)) = parent(link) {
            lines.push(format!("Parent · {evidence:?} · {}", reference(id)));
        } else {
            lines.push(serde_json::to_string(link).unwrap())
        }
    }
    for child in s.execution() {
        for (id, evidence) in child.links.iter().filter_map(parent) {
            if id == a.id {
                lines.push(format!(
                    "Child {:?} · {evidence:?} · {}",
                    child.kind,
                    reference(&child.id)
                ))
            }
        }
    }
    for (line, msg) in &s.diagnostics {
        lines.push(format!("Session diagnostic · line {line}: {msg}"))
    }
    for r in &a.records {
        if let Some(raw) = s.raw_records.get(&r.line) {
            lines.push(format!("Raw record · line {}", r.line));
            text(&mut lines, &serde_json::to_string_pretty(raw).unwrap());
        }
    }
    lines
        .into_iter()
        .map(|line| Line::raw(clean(&line)))
        .collect()
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;
    fn view<'a>(s: &'a Session, a: &Activity) -> SemanticActivity<'a> {
        s.semantic_activity(&a.id).unwrap()
    }

    fn detail(s: &Session, a: &Activity) -> Vec<String> {
        super::detail(
            s,
            &view(s, a),
            &crate::appearance::Theme::default().palette(),
        )
        .into_iter()
        .chain(super::metadata(s, a))
        .map(|line| line.to_string())
        .collect()
    }
    #[test]
    fn detail_section_headers_use_triangles_only_for_foldable_sections() {
        let mut body = Body {
            lines: vec![],
            maps: Vec::new(),
                reveal: None,
            focused_section: None,
            sections: Vec::new(),
            current_block: usize::MAX,
            current_section_kind: None,
        };
        body.section("Folded", None, false, true, true);
        body.section("Unfolded", None, false, true, false);
        body.section("Heading", None, false, false, false);
        let texts: Vec<String> = body.lines.iter().map(ToString::to_string).collect();
        assert_eq!(texts, ["▸ Folded", "", "▾ Unfolded", "", "Heading"]);
        for line in &body.lines {
            assert!(!line.to_string().contains('─'), "{}", line);
        }
        assert_eq!(unicode_width::UnicodeWidthStr::width("▸"), 1);
        assert_eq!(unicode_width::UnicodeWidthStr::width("▾"), 1);
        let title_span = body.lines[0].spans.last().unwrap();
        assert_eq!(title_span.style.fg, Some(DetailPalette::BODY));
        assert!(title_span.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn imported_targets_must_be_local_regular_files() {
        let root = std::env::current_dir().unwrap();
        let expected = root.join("src").join("ui.rs");
        assert_eq!(workspace_file("ui.rs", Some("src")), Some(expected.clone()));
        assert_eq!(
            workspace_file(expected.to_str().unwrap(), None),
            Some(expected)
        );
        for path in [
            "src",
            "missing-file",
            "../gevh/src/ui.rs",
            "src/../Cargo.toml",
            "https://example.com",
            "src/ui.rs:stream",
            "src/ui.rs\x1b",
        ] {
            assert!(workspace_file(path, None).is_none(), "{path}");
        }
        assert!(workspace_file("Cargo.toml", Some("..")).is_none());
    }
    #[test]
    fn observation_clock_shows_dates_across_midnight_and_keeps_epoch_zero() {
        let mut t = semantic::Timing {
            first_observed: Some("0"),
            last_observed: Some("0"),
            ..Default::default()
        };
        assert_eq!(observation_line(&t).unwrap(), "Observed · 00:00:00.000 UTC");
        t.last_observed = Some("1970-01-02T03:00:00.0019+03:00");
        assert_eq!(
            observation_line(&t).unwrap(),
            "Observed · 1970-01-01 00:00:00.000 – 1970-01-02 00:00:00.001 UTC"
        );
        t.last_observed = Some("missing");
        t.first_observed = None;
        assert!(observation_line(&t).is_none());
    }

    #[test]
    fn content_and_readable_times_precede_raw_metadata() {
        let mut s = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let tool = s
            .activities
            .iter_mut()
            .map(std::sync::Arc::make_mut)
            .find(|a| a.kind == Kind::Tool)
            .unwrap();
        tool.records[0].observed_at = Some("1797076103295".into());
        tool.records[0].duration_ms = Some(62340);
        let a = s.execution().find(|a| a.kind == Kind::Tool).unwrap();
        let text = detail(&s, a).join("\n");
        assert!(text.find("sample output 24").unwrap() < text.find(&a.id).unwrap());
        assert!(
            text.contains("1 min 2.340 s")
                && text.contains("2026-12-12 11:48:23.295 UTC")
                && text.contains("1797076103295"),
            "{text}"
        );
        let command = s.execution().find(|a| a.kind == Kind::Command).unwrap();
        let text = detail(&s, command).join("\n");
        assert!(text.contains("2.052 s") && text.contains("1797076103295"));
    }

    use super::*;
    use crate::session::{import, Ingestor, Kind};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn tool_interval_uses_only_one_complete_scoped_pair() {
        let call = json!({"type":"response_item","timestamp":100,"payload":{"type":"function_call","turn_id":"a","call_id":"x"}});
        let result = json!({"type":"response_item","timestamp":1384,"payload":{"type":"function_call_output","turn_id":"a","call_id":"x","output":"ok"}});
        let check = |rows: &[&serde_json::Value]| {
            let mut r = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
            for row in rows {
                r.push(format!("{row}\n").as_bytes());
            }
            let v = r
                .snapshot()
                .semantic()
                .find(|v| matches!(v.content, Content::Tool(_)))
                .unwrap();
            (heat_duration(&v), execution_timing(&v)[0].clone())
        };
        let delayed = json!({"type":"event_msg","timestamp":200,"payload":{"type":"task_started","turn_id":"b"}});
        let usage = json!({"type":"token_usage_record","timestamp":110,"payload":{"usage":{}}});
        assert_eq!(
            check(&[&call, &usage, &delayed, &result]),
            (
                Some(Duration::from_millis(1284)),
                "Call to result · ≈1.284 s".into()
            )
        );
        for rows in [
            vec![&call, &usage],
            vec![&result, &call],
            vec![&call, &call, &result],
            vec![&call, &result, &result],
        ] {
            assert_eq!(check(&rows).0, None);
        }
        for (key, value) in [
            ("turn_id", json!("b")),
            ("partial", json!(true)),
            ("output", json!(null)),
            ("status", json!("in_progress")),
            ("type", json!("custom_tool_call_output")),
        ] {
            let mut bad = result.clone();
            bad["payload"][key] = value;
            assert_eq!(check(&[&call, &bad]).0, None);
        }
        for stamp in [
            json!(99),
            json!("invalid"),
            json!(null),
            json!("2026-01-01T00:00:00Z"),
        ] {
            let mut bad = result.clone();
            bad["timestamp"] = stamp;
            assert_eq!(check(&[&call, &bad]).0, None);
        }
        let mut late = result.clone();
        late["payload"]["turn_id"] = json!(null);
        assert_eq!(check(&[&call, &delayed, &late]).0, None);
        late["metadata"] = json!({"session_id":"foreign"});
        let meta = json!({"type":"session_meta","payload":{"session_id":"local"}});
        assert_eq!(check(&[&meta, &call, &late]).0, None);
        let mut exact = result.clone();
        exact["payload"]["duration_ms"] = json!(0);
        assert_eq!(check(&[&call, &exact]).0, Some(Duration::ZERO));
        let wrapper = json!({"type":"response_item","timestamp":0,"payload":{"type":"custom_tool_call","name":"exec","call_id":"w"}});
        let wrapped = json!({"type":"response_item","timestamp":2000,"payload":{"type":"custom_tool_call_output","call_id":"w","output":[{"type":"input_text","text":"Script completed\nWall time: 1.5 seconds\nOutput:\n"}]}});
        assert_eq!(
            check(&[&wrapper, &wrapped]).0,
            Some(Duration::from_millis(1500))
        );
    }

    fn timing_coverage(s: &Session) -> (usize, usize, usize) {
        let mut total = 0;
        let mut colored = 0;
        let mut extra = 0;
        for v in s.semantic() {
            total += 1;
            if heat_duration(&v).is_some() {
                colored += 1;
                if matches!(v.content, Content::Tool(_)) && v.duration().is_none() {
                    extra += 1;
                }
            }
        }
        (total, colored, extra)
    }

    #[test]
    fn tool_interval_fixture_coverage() {
        for (adapter, file, expected) in [
            ("codex", "codex", (169, 152, 41)),
            ("codex", "window", (8, 0, 0)),
            ("codex", "context-window", (13, 0, 0)),
            ("gev", "gev/direct/events", (1, 1, 0)),
            ("gev", "gev/need/events", (3, 3, 0)),
            ("gev", "broken", (3, 0, 0)),
        ] {
            let s = import(adapter, Path::new(&format!("tests/fixtures/{file}.jsonl"))).unwrap();
            assert_eq!(timing_coverage(&s), expected, "{file}");
        }
    }

    #[test]
    #[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
    fn tool_interval_reference_coverage() {
        let s = import(
            "codex",
            Path::new(&std::env::var_os("GEVH_REFERENCE").unwrap()),
        )
        .unwrap();
        assert_eq!(timing_coverage(&s), (171, 139, 2));
        let v = s
            .semantic()
            .find(|v| v.label == "request_user_input_async")
            .unwrap();
        assert_eq!(execution_timing(&v), ["Call to result · ≈29 ms"]);
    }

    #[test]
    fn conversation_is_recorded_once_and_round_detail_stays_bounded() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"session_meta","payload":{"base_instructions":{"text":"Initial instructions"}}}),
            json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"Initial instructions"}]}}),
            json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"A user question"}]}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Visible summary"}]}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"reasoning","summary":[],"encrypted_content":"opaque"}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"commentary","content":"A progress update"}}),
            json!({"type":"response_item","metadata":{"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"**An answer**"}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let s = reader.finish();
        let base = &s.activities[0];
        assert_eq!(base.kind, Kind::Instruction);
        assert_eq!(base.records.len(), 2);
        let prompt = s.execution().find(|a| a.kind == Kind::User).unwrap();
        assert_eq!(
            brick(&view(&s, prompt).content),
            Some((Brick::Question, Tone::Input))
        );
        assert_eq!(prompt.details[0].evidence, Evidence::Recorded);
        let model = s.execution().find(|a| a.kind == Kind::Model).unwrap();
        assert_eq!(
            model.round.as_ref().unwrap().inputs[1].evidence,
            Evidence::Inferred
        );
        let model_text = detail(&s, model).join("\n");
        let primary = model_text.split("\nMetadata\n").next().unwrap();
        assert!(
            primary.contains("Visible summary")
                && primary.contains("Agent Feedback · progress · #")
        );
        assert!(model_text.contains("Phase commentary"));
        let progress = s.semantic().find(|a| a.label == "Commentary").unwrap();
        assert_eq!(title(&progress), "Agent Feedback");
        assert_eq!(brick(&progress.content), Some((Brick::Think, Tone::Output)));
        assert!(primary.contains("Thinking · unavailable"));
        for hidden in [
            "A user question",
            "Initial instructions",
            "A progress update",
            "An answer",
            "opaque",
        ] {
            assert!(!primary.contains(hidden));
        }
        let answer = s
            .execution()
            .find(|a| {
                a.kind == Kind::Assistant
                    && brick(&view(&s, a).content) == Some((Brick::Answer, Tone::Output))
            })
            .unwrap();
        assert_eq!(answer.details[0].evidence, Evidence::Recorded);
        assert!(matches!(
            &answer.links[0],
            Link::Parent {
                evidence: Evidence::Inferred,
                ..
            }
        ));
        assert!(detail(&s, answer)
            .iter()
            .any(|line| line == "\u{f4be} An answer"));
    }

    #[test]
    fn structured_tool_and_file_change_content_precedes_source_records() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"response_item","payload":{"type":"function_call","call_id":"x","name":"shell","arguments":"{\"cmd\":\"echo one\\necho two\"}"}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"x","output":[{"type":"text","text":"one\ntwo"}]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"file","type":"FileChange","changes":{"src/example.rs":{"type":"update","unified_diff":"+line"}}}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let s = reader.finish();
        let tool = &s.activities[0];
        assert_eq!(view(&s, tool).label, "shell");
        let full = detail(&s, tool).join("\n");
        let (primary, metadata) = full.split_once("\nMetadata\n").unwrap();
        assert!(primary.contains("Action") && primary.contains("echo one\necho two"));
        assert!(primary.contains("Tool Result") && primary.contains("one\ntwo"));
        assert!(!primary.contains("call_id"));
        assert!(metadata.contains("Raw record · line 1"));
        let file = s.execution().find(|a| a.kind == Kind::FileChange).unwrap();
        let full = detail(&s, file).join("\n");
        let primary = full.split_once("\nMetadata\n").unwrap().0;
        assert!(primary.contains("src/example.rs") && primary.contains("+line"));
        let lines = super::detail(
            &s,
            &view(&s, file),
            &crate::appearance::Theme::default().palette(),
        );
        assert_eq!(
            lines
                .iter()
                .find(|l| l.to_string() == "+line")
                .unwrap()
                .style
                .fg,
            Some(DetailPalette::HEADER)
        );
    }
    #[test]
    fn fixture_outcomes_and_evidence() {
        let s = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        assert_eq!(s.execution().count(), 169);
        let failed: Vec<_> = s
            .execution()
            .filter(|a| Status::from(view(&s, a).status) == Status::Failed)
            .collect();
        assert_eq!(failed.len(), 2);
        for command in failed {
            assert_eq!(
                brick(&view(&s, command).content),
                Some((Brick::Shell, Tone::Medium))
            );
            let text = detail(&s, command).join("\n");
            assert!(
                text.contains("exit_code = 1")
                    && text.contains("Parent · Inferred")
                    && text.contains("Model round")
            );
            let tool = s
                .resolve(command.links.iter().find_map(parent).unwrap().0)
                .unwrap();
            assert_eq!(Status::from(view(&s, tool).status), Status::Unknown);
            let text = detail(&s, tool).join("\n");
            assert!(
                text.contains("Child Command")
                    && text.contains("▾ Action · example_tool")
                    && text.contains("Tool Result")
            );
        }
    }
    #[test]
    fn open_tool_and_inert_content() {
        let mut s = import("codex", Path::new("tests/fixtures/window.jsonl")).unwrap();
        let tool = s
            .execution()
            .find(|a| a.gaps.iter().any(|gap| gap == "missing result"))
            .unwrap();
        assert_eq!(Status::from(view(&s, tool).status), Status::Incomplete);
        let id = tool.details[0].content_id.as_deref().unwrap().to_owned();
        let key = tool.id.clone();
        std::sync::Arc::make_mut(s.content.get_mut(&id).unwrap())["arguments"] =
            "\x1b]52;c;AAAA\x07https://invalid.example/".into();
        let text = detail(&s, s.resolve(&key).unwrap()).join(" ");
        assert!(!text.chars().any(char::is_control));
        assert!(text.contains("https://invalid.example/"));
    }

    fn primary(s: &Session, i: usize) -> String {
        let v = view(s, &s.activities[i]);
        super::detail(s, &v, &crate::appearance::Theme::default().palette())
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn recorded_tool_duration_leaves_wrapper_and_chunk_independent() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for payload in [
            json!({"type":"custom_tool_call","name":"exec","call_id":"x","input":"run()"}),
            json!({"type":"custom_tool_call_output","call_id":"x","duration_ms":42817,"output":[
                {"type":"input_text","text":"Script completed\nWall time 1.5 seconds\nOutput:\n"},
                {"type":"input_text","text":json!({"chunk_id":"abc","exit_code":0,"output":"ok","original_token_count":1,"wall_time_seconds":0.132}).to_string()}
            ]}),
        ] {
            reader.push(
                format!("{}\n", json!({"type":"response_item","payload":payload})).as_bytes(),
            );
        }
        let s = reader.finish();
        assert_eq!(
            duration_line(&view(&s, &s.activities[0])),
            "Duration · 42.817 s · Recorded"
        );
        let body = primary(&s, 0);
        assert!(body.contains("Script completed · 1.500 s"));
        assert!(body.contains("Execution 1 · exit 0 · 132 ms"));
    }

    #[test]
    fn nested_results_preserve_execution_boundaries_and_literal_data() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let literal = r#"{"output":"literal","exit_code":9}"#;
        let script = "const r = await tools.exec_command({cmd:'check'})\ntext(r)";
        for payload in [
            json!({"type":"custom_tool_call","name":"exec","call_id":"x","input":script,"status":"completed"}),
            json!({"type":"custom_tool_call_output","call_id":"x","output":[
                {"type":"input_text","text":"Starting"},
                {"type":"input_text","text":json!({"chunk_id":"running","session_id":73,"original_token_count":1,"output":"pending","wall_time_seconds":0}).to_string()},
                {"type":"input_text","text":json!({"chunk_id":"abc","exit_code":2,"output":format!("one\r\ntwo\n{literal}"),"original_token_count":0,"wall_time_seconds":1.25}).to_string()},
                {"text":"payload","extra":[true,null],"output":"data"}
            ]}),
        ] {
            reader.push(
                format!("{}\n", json!({"type":"response_item","payload":payload})).as_bytes(),
            );
        }
        let s = reader.finish();
        let tool = view(&s, &s.activities[0]);
        assert_eq!(Status::from(tool.status), Status::Unknown);
        assert_eq!(timing(&tool, false), "");
        assert_eq!(duration_line(&tool), "Duration · Unavailable");
        // The lengthy Codex Tool Result is collapsed by default in Detail; the
        // complete semantic content remains available through full Markdown.
        let collapsed = primary(&s, 0);
        assert!(collapsed.contains("▸ Tool Result"), "{collapsed}");
        let text = s.markdown().activity_content(&s.activities[0].id).unwrap();
        assert!(text.contains(script));
        assert!(text.contains("## Action · exec"), "{text}");
        assert!(text.contains("## Tool Result"), "{text}");
        assert!(text.contains("- Execution 1 · 0 ms · 1 original tokens · Inferred"));
        assert!(text.contains("- `Chunk`: running"));
        assert!(text.contains("- `Session`: 73"));
        assert!(text.contains("- Execution 2 · exit 2 · 1.250 s · 0 original tokens · Inferred"));
        assert!(text.contains("- `Chunk`: abc"));
        assert!(!text.contains("## Output"));
        assert!(text
            .replace('\r', "")
            .contains(&format!("one\ntwo\n{literal}")));
        assert!(text.contains("\"extra\": [") && text.contains("\"text\": \"payload\""));
        assert!(!text.contains("wall_time_seconds") && !text.contains("original_token_count"));
    }

    #[test]
    fn typed_shell_and_file_fields_preserve_links_and_literal_stdout() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let literal = r#"{"exit_code":3,"output":"literal\nstdout"}"#;
        for item in [
            json!({"type":"CommandExecution","id":"a","command":["pwsh.exe","-NoProfile","-Command","first\nsecond"],"exit_code":0,"duration":{"secs":0,"nanos":12},"aggregated_output":literal}),
            json!({"type":"CommandExecution","id":"b","command":["git","-c","a b"],"aggregated_output":""}),
            json!({"type":"FileChange","id":"c","changes":{"src/ui.rs":{"type":"rename","move_path":"src/new.rs","content":"one\ntwo"}},"stdout":"","stderr":"warning"}),
        ] {
            reader.push(
                format!(
                    "{}\n",
                    json!({"type":"event_msg","payload":{"type":"item_completed","item":item}})
                )
                .as_bytes(),
            );
        }
        let s = reader.finish();
        let shell = view(&s, &s.activities[0]);
        assert_eq!(Status::from(shell.status), Status::Completed);
        assert_eq!(timing(&shell, false), "exit 0");
        assert_eq!(duration_line(&shell), "Duration · <1 ms · Recorded");
        let text = primary(&s, 0);
        assert!(text.contains("$ first\n  second\nShell  pwsh.exe"));
        assert!(text.ends_with(literal));
        assert!(primary(&s, 1).contains("$ git -c \"a b\""));
        assert!(primary(&s, 1).ends_with("(empty)"));
        let text = primary(&s, 2);
        assert!(
            text.contains("▾ Action · Move\nPath  src/ui.rs\nDestination  src/new.rs\none\ntwo")
        );
        assert!(text
            .contains("▾ Tool Result · output\n(empty)\n\n▾ Tool Result · error output\nwarning"));
        assert_eq!(
            file(&s, &s.activities[2]),
            workspace_file("src/ui.rs", None)
        );
    }

    #[test]
    fn generic_details_and_recorded_requests_use_their_own_content() {
        let s = import("gev", Path::new("tests/fixtures/gev/need/events.jsonl")).unwrap();
        let first = primary(&s, 0);
        assert!(first.contains("Model  fixture") && first.contains("Question: retrieve fixture"));
        let retrieval = primary(&s, 1);
        assert!(retrieval.starts_with("▾ Action\nNEED: lines 2-2\n\n▾ Tool Result"));
        assert!(retrieval.contains("fixture data"));
        let next = primary(&s, 2);
        assert!(!next.contains("Question: retrieve fixture"));
        assert!(next.contains("[gev fetched: lines 2–2]"));
        let s = import("codex", Path::new("tests/fixtures/window.jsonl")).unwrap();
        assert_eq!(primary(&s, 1), "Previous window  original\nWindow  next");
        assert_eq!(primary(&s, 2), "Thread  child");
    }

    #[test]
    fn model_uses_its_own_metrics_and_linked_message_is_rendered_once() {
        let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r","content":"Checking data","status":"failed","duration_ms":55}}),
            json!({"type":"token_usage_record","payload":{"response_id":"r","usage":{"prompt_tokens":12,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":2}}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let s = reader.finish();
        let model = view(&s, &s.activities[1]);
        assert_eq!(Status::from(model.status), Status::Unknown);
        assert_eq!(timing(&model, false), "");
        assert_eq!(duration_line(&model), "Duration · Unavailable");
        assert_eq!(primary(&s, 0), "\u{f4be} Checking data");
        assert!(detail(&s, &s.activities[0])
            .join("\n")
            .contains("Parent · Recorded · #1"));
        assert!(detail(&s, &s.activities[1])
            .join("\n")
            .contains("Child Assistant · Recorded · #2"));
        assert_eq!(
            primary(&s, 1),
            "Tokens · 12 input · 0 cached input · 2 reasoning\nAgent Feedback · progress · #2"
        );
    }

    #[test]
    fn fixed_detail_palette_preserves_summary_fields_and_role_styles() {
        use crate::detail_settings::SectionKind;
        use crate::session::document::{ExecutionField, ExecutionPart, SummaryField};
        use crate::session::semantic::Role;

        let session = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let round = session.access().rounds().next().unwrap();
        let palette = crate::appearance::Theme::default().palette();
        let expansion = BTreeMap::new();
        let reveals = BTreeSet::new();
        let settings = DetailSettings::default();
        let (headers, _) = round_detail_with_header(
            &session,
            round,
            &palette,
            None,
            0,
            &settings,
            (&expansion, &reveals, None, AutoReveal::Off),
        );
        assert_eq!(headers.len(), 2);
        assert!(headers[0].parts.iter().any(|part| {
            part.field == SummaryField::Identity
                && part.text.contains("Turn 01")
                && part.text.contains("Round 01")
        }));
        assert!(headers[0]
            .parts
            .iter()
            .any(|part| part.field == SummaryField::Duration));
        assert!(headers[1]
            .parts
            .iter()
            .any(|part| part.field == SummaryField::TokenUsage));
        let banner = styled_summary_header_line(&headers[0]);
        assert_eq!(banner.style.bg, Some(DetailPalette::ROUND_BG));
        let identity = banner
            .spans
            .iter()
            .find(|span| span.content.contains("Turn 01"))
            .unwrap();
        assert_eq!(identity.style.fg, Some(Color::Rgb(255, 255, 255)));
        assert!(identity.style.add_modifier.contains(Modifier::BOLD));
        let duration = banner
            .spans
            .iter()
            .find(|span| span.style.add_modifier.contains(Modifier::ITALIC))
            .unwrap();
        assert_eq!(duration.style.fg, Some(DetailPalette::REFERENCE));
        assert!(!duration.style.add_modifier.contains(Modifier::BOLD));
        let tokens = styled_summary_header_line(&headers[1]);
        assert!(tokens
            .spans
            .iter()
            .any(|span| span.content == "21065" && span.style.fg == Some(DetailPalette::YELLOW)));
        assert!(tokens
            .spans
            .iter()
            .any(|span| span.content == " · " && span.style.fg == Some(DetailPalette::DIM)));

        let mut body = Body {
            lines: Vec::new(),
            maps: Vec::new(),
            reveal: None,
            focused_section: None,
            sections: Vec::new(),
            current_block: 0,
            current_section_kind: None,
        };
        body.section("User", Some(SectionKind::UserInput), false, true, false);
        let user_header = body.lines.last().unwrap();
        let user_glyph = user_header
            .spans
            .iter()
            .find(|span| span.content == "\u{f007} ")
            .unwrap();
        assert_eq!(user_glyph.style.fg, Some(DetailPalette::YELLOW));
        assert!(user_header
            .spans
            .iter()
            .any(|span| span.content == "User" && span.style.fg == Some(DetailPalette::YELLOW)));
        body.current_section_kind = Some(SectionKind::UserInput);
        body.message(Role::User, &["question".to_owned()], "question");
        let user_line = body.lines.last().unwrap();
        assert_eq!(user_line.spans[0].style.fg, Some(DetailPalette::USER_BODY));
        assert_eq!(user_line.spans[0].style.bg, Some(DetailPalette::USER_BG));

        body.section("Thinking", Some(SectionKind::Thinking), false, true, true);
        let thinking = body.lines.last().unwrap();
        assert!(thinking
            .spans
            .iter()
            .any(|span| span.content == "\u{f475} " && span.style.fg == Some(DetailPalette::HEADER)));
        assert!(thinking
            .spans
            .iter()
            .any(|span| span.content == "Thinking" && span.style.fg == Some(DetailPalette::BODY)));

        body.section("Tool · exec", Some(SectionKind::Tool), false, false, false);
        let tool = body.lines.last().unwrap();
        assert!(tool.spans.iter().any(|span| {
            span.content == "Tool · exec"
                && span.style.fg == Some(DetailPalette::PINK)
                && span.style.add_modifier.contains(Modifier::BOLD)
        }));

        body.command("echo hi");
        let command = body.lines.last().unwrap();
        assert_eq!(command.style.bg, Some(DetailPalette::COMMAND_BG));
        assert!(command
            .spans
            .iter()
            .any(|span| span.content == "echo hi" && span.style.fg == Some(DetailPalette::BLUE)));

        body.execution_outcome(&[
            ExecutionPart {
                field: ExecutionField::ExitCode,
                text: "Exit 0".into(),
            },
            ExecutionPart {
                field: ExecutionField::Duration,
                text: "200 ms".into(),
            },
            ExecutionPart {
                field: ExecutionField::Status,
                text: "Failed".into(),
            },
        ]);
        let outcome = body.lines.last().unwrap();
        assert!(outcome
            .spans
            .iter()
            .any(|span| span.content == "Exit 0" && span.style.fg == Some(DetailPalette::GREEN)));
        assert!(outcome
            .spans
            .iter()
            .any(|span| span.content == "200 ms" && span.style.fg == Some(DetailPalette::GREEN)));
        assert!(outcome
            .spans
            .iter()
            .any(|span| span.content == "Failed" && span.style.fg == Some(DetailPalette::RED)));

        body.field("Reference", "call-1");
        let reference = body.lines.last().unwrap();
        assert!(reference.spans.iter().any(|span| {
            span.content == "call-1"
                && span.style.fg == Some(DetailPalette::DIM)
                && span
                    .style
                    .add_modifier
                    .contains(Modifier::ITALIC | Modifier::UNDERLINED)
        }));

        body.metrics("Round 01 · 21065 input".into());
        let metric = body.lines.last().unwrap();
        assert!(metric
            .spans
            .iter()
            .any(|span| span.content == "01" && span.style.fg == Some(DetailPalette::YELLOW)));
        assert!(metric
            .spans
            .iter()
            .any(|span| span.content == "21065" && span.style.fg == Some(DetailPalette::YELLOW)));
        assert!(metric
            .spans
            .iter()
            .any(|span| span.content == " · " && span.style.fg == Some(DetailPalette::DIM)));

        body.current_section_kind = Some(SectionKind::FinalAnswer);
        body.message(Role::FinalAnswer, &["answer".to_owned()], "answer");
        let answer = body.lines.last().unwrap();
        assert!(answer
            .spans
            .iter()
            .any(|span| span.content == "\u{f4be} " && span.style.fg == Some(DetailPalette::HEADER)));
        assert!(answer.to_string().contains("answer"));

        let overview = document::session_overview(&session);
        let summaries = overview.summary_header_lines();
        assert!(summaries
            .iter()
            .flat_map(|line| &line.parts)
            .any(|part| part.field == SummaryField::SessionBadge
                && part.text == "codex · Session id1"));
        assert!(summaries
            .iter()
            .flat_map(|line| &line.parts)
            .any(|part| part.field == SummaryField::SessionStarted));
        assert!(summaries
            .iter()
            .flat_map(|line| &line.parts)
            .any(|part| part.field == SummaryField::SessionDuration));
        let flat = overview
            .blocks
            .iter()
            .filter_map(|block| document::block_text(&block.kind))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(flat.contains("Tokens · "), "{flat}");
        for forbidden in ["fresh", "context peak", "cache hit", "total round time"] {
            assert!(!flat.to_ascii_lowercase().contains(forbidden), "{flat}");
        }
    }

    #[test]
    fn missing_evidence_and_recorded_zero() {
        let mut s = import("gev", Path::new("tests/fixtures/broken.jsonl")).unwrap();
        assert_eq!(s.activities.len(), 3);
        assert_eq!(
            Status::from(view(&s, &s.activities[0]).status),
            Status::Incomplete
        );
        let text = detail(&s, &s.activities[0]).join("\n");
        assert!(
            text.contains("Duration · Unavailable")
                && text.contains("Tokens unknown")
                && text.contains("missing request_end")
                && text.contains("Session diagnostic")
        );
        assert_eq!(heat_duration(&view(&s, &s.activities[0])), None);
        let a = std::sync::Arc::make_mut(&mut s.activities[0]);
        a.records[0].duration_ms = Some(0);
        a.records[0]
            .native
            .insert("outcome".into(), "cancelled".into());
        a.round.as_mut().unwrap().usage = Some(serde_json::json!({"input_tokens":0}));
        assert_eq!(
            Status::from(view(&s, &s.activities[0]).status),
            Status::Cancelled
        );
        let text = detail(&s, &s.activities[0]).join("\n");
        assert_eq!(
            heat_duration(&view(&s, &s.activities[0])),
            Some(Duration::ZERO)
        );
        assert!(text.contains("Duration · 0 ms · Recorded") && text.contains("Tokens · 0 input"));
    }
    #[test]
    fn prose_reflow_joins_soft_breaks_and_preserves_structure_and_maps() {
        use crate::detail_settings::SectionKind;
        let source = "first line wraps\nonto second line\n\nsecond paragraph\ncontinues here\n\n# Heading\n\n- item one\n  indented continuation\n- item two\n\n```rust\nfn main() {\n    body();\n}\n```\n\nclosing prose\nline stays joined";
        let block = 7usize;
        let mut body = Body {
            lines: Vec::new(),
            maps: Vec::new(),
            reveal: None,
            focused_section: None,
            sections: Vec::new(),
            current_block: usize::MAX,
            current_section_kind: Some(SectionKind::Thinking),
        };
        body.block(&document::BlockKind::Text(source.to_owned()), block);
        let texts: Vec<String> = body.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            texts,
            [
                "first line wraps onto second line",
                "",
                "second paragraph continues here",
                "",
                "# Heading",
                "",
                "- item one",
                "  indented continuation",
                "- item two",
                "",
                "```rust",
                "fn main() {",
                "    body();",
                "}",
                "```",
                "",
                "closing prose line stays joined",
            ]
        );

        let source_offset = |needle: &str| {
            let byte = source.find(needle).unwrap();
            source[..byte].chars().count()
        };
        let line_text = body.lines[0].to_string();
        let onto_char = line_text[..line_text.find("onto").unwrap()].chars().count();
        for (index, ch) in "onto".chars().enumerate() {
            assert_eq!(
                body.maps[0].source[onto_char + index],
                Some(source_offset("onto") + index),
                "joined char {ch:?}"
            );
        }
        let separator = line_text[..line_text.find(" onto").unwrap()]
            .chars()
            .count();
        assert_eq!(
            body.maps[0].source[separator],
            Some(source_offset("\nonto"))
        );
        let continues_line = body.lines[2].to_string();
        let continues_char = continues_line[..continues_line.find("continues").unwrap()]
            .chars()
            .count();
        let continues_offset = source_offset("continues");
        for (index, _) in "continues".chars().enumerate() {
            assert_eq!(
                body.maps[2].source[continues_char + index],
                Some(continues_offset + index)
            );
        }
        assert_eq!(
            locate_match(
                &body.maps,
                &MatchTarget {
                    block_index: block,
                    match_offset: continues_offset,
                    match_len: "continues".chars().count(),
                    place: None,
                },
            ),
            Some((2, continues_char))
        );

        // Command and code blocks keep their source line breaks unchanged.
        body.current_section_kind = Some(SectionKind::Progress);
        body.command("echo one\necho two");
        body.block(
            &document::BlockKind::Code {
                language: "text",
                text: "code one\ncode two".to_owned(),
            },
            8,
        );
        let tail: Vec<String> = body
            .lines
            .iter()
            .rev()
            .take(4)
            .rev()
            .map(ToString::to_string)
            .collect();
        assert_eq!(tail, ["$ echo one", "  echo two", "code one", "code two"]);
    }

    #[test]
    fn prose_reflow_joins_token_fragmented_blank_lines() {
        use crate::detail_settings::SectionKind;
        let source = "Let\n\n me remove\n\n the unused `\nemit_position_estimate\n` function and\n\n clean up\n the `suppress_next\n_raw_blank`\n references\n since they're\n\n no longer\n used meaningfully\n.\n\nLet me do\n\n this carefully:";
        let mut body = Body {
            lines: Vec::new(),
            maps: Vec::new(),
            reveal: None,
            focused_section: None,
            sections: Vec::new(),
            current_block: 12,
            current_section_kind: Some(SectionKind::Thinking),
        };
        body.block(&document::BlockKind::Text(source.to_owned()), 12);
        let texts: Vec<String> = body.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            texts,
            [
                "Let me remove the unused `emit_position_estimate` function and clean up the `suppress_next_raw_blank` references since they're no longer used meaningfully.",
                "",
                "Let me do this carefully:",
            ]
        );

        let source_offset = |needle: &str| {
            let byte = source.find(needle).unwrap();
            source[..byte].chars().count()
        };
        let first_line = body.lines[0].to_string();
        let token = "emit_position_estimate";
        let token_char = first_line[..first_line.find(token).unwrap()]
            .chars()
            .count();
        assert_eq!(body.maps[0].source[token_char], Some(source_offset(token)));
        let period_char = first_line[..first_line.find("meaningfully.").unwrap()]
            .chars()
            .count()
            + "meaningfully".chars().count();
        assert_eq!(
            body.maps[0].source[period_char],
            Some(source_offset(".\n\nLet"))
        );

        let second = "Wait\n\n, that\n\n will\n\n change\n\n ALL\n\n `\nprevious_raw_blank\n =\n False`\n\n to\n `\nTrue`\n,\n\n including\n the one\n\n after the\n blank\n line check\n block.\n\nLet\n\n me check\n what\n\n happened\n.";
        body.lines.clear();
        body.maps.clear();
        body.block(&document::BlockKind::Text(second.to_owned()), 13);
        let second_texts: Vec<String> = body.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            second_texts,
            [
                "Wait, that will change ALL `previous_raw_blank = False` to `True`, including the one after the blank line check block.",
                "",
                "Let me check what happened.",
            ]
        );
    }

    #[test]
    fn narration_prose_reflows_while_other_messages_keep_source_lines() {
        use crate::detail_settings::SectionKind;
        let mut body = Body {
            lines: Vec::new(),
            maps: Vec::new(),
            reveal: None,
            focused_section: None,
            sections: Vec::new(),
            current_block: 0,
            current_section_kind: Some(SectionKind::Progress),
        };
        body.message(
            Role::Commentary,
            &["note one\nnote two\n\nnext paragraph".to_owned()],
            "note one\nnote two\n\nnext paragraph",
        );
        let texts: Vec<String> = body.lines.iter().map(ToString::to_string).collect();
        assert_eq!(texts, ["\u{f4be} note one note two", "", "next paragraph"]);

        let mut user = Body {
            lines: Vec::new(),
            maps: Vec::new(),
            reveal: None,
            focused_section: None,
            sections: Vec::new(),
            current_block: 0,
            current_section_kind: Some(SectionKind::UserInput),
        };
        user.message(
            Role::User,
            &["user one\nuser two".to_owned()],
            "user one\nuser two",
        );
        let texts: Vec<String> = user.lines.iter().map(ToString::to_string).collect();
        assert_eq!(texts, ["user one", "user two"]);
    }
}
