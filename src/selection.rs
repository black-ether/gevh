//! Text-selection ranges over rendered cells and Detail documents.
//!
//! Terminal and generic rendered selections stay screen-cell ranges validated
//! against the current frame. Detail selections are anchored to stable document
//! positions (session-qualified place, logical line and character offset) so
//! scrolling never invalidates them; only a changed document key does.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};
use unicode_width::UnicodeWidthStr;

use crate::session::flow::FlowPlace;
use crate::{app::pane::Kind, app::ShellId, bsp::PaneId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextArea {
    pub pane: PaneId,
    pub kind: Kind,
    pub rect: Rect,
    pub gutter: Option<Rect>,
}

impl TextArea {
    fn right(self, row: u16) -> u16 {
        self.gutter
            .filter(|gutter| (gutter.y..gutter.bottom()).contains(&row))
            .map_or(self.rect.right(), |gutter| gutter.x)
    }

    fn clamp(self, (x, y): (u16, u16)) -> (u16, u16) {
        let row = y.clamp(self.rect.y, self.rect.bottom() - 1);
        let right = self.right(row) - 1;
        let col = match y {
            y if y < self.rect.y => self.rect.x,
            y if y >= self.rect.bottom() => right,
            _ => x.clamp(self.rect.x, right),
        };
        (row, col)
    }
}

/// Identity of the Detail document a selection belongs to. Any change to the
/// session, snapshot revision, target/target mode, disclosure state, settings or
/// wrap width replaces the document and invalidates the selection.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetailDocKey {
    pub session: crate::app::SessionId,
    pub revision: u64,
    pub flow: bool,
    pub width: u16,
    pub target: Option<crate::app::DetailTarget>,
    pub settings: crate::detail_settings::DetailSettings,
    pub metadata: bool,
    pub expansion: BTreeMap<String, bool>,
    pub reveals: BTreeSet<String>,
    /// Live Detail auto-unfolds the current section; part of document
    /// identity so toggling live rebuilds with configured presentation.
    pub auto_reveal_current: bool,
}

/// A stable position inside a Detail document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DocPosition {
    pub place: Option<FlowPlace>,
    pub order: usize,
    pub line: usize,
    pub char: usize,
}

impl DocPosition {
    pub(crate) fn key(&self) -> (usize, usize, usize) {
        (self.order, self.line, self.char)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DetailSurfaceCell {
    pub x: u16,
    pub width: u16,
    pub char: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DetailSurfaceRow {
    pub y: u16,
    pub place: Option<FlowPlace>,
    pub order: usize,
    pub line: usize,
    pub cells: Vec<DetailSurfaceCell>,
}

/// Selection text for an ordinary Detail surface: fixed header rows captured
/// from the frame and the cached document's logical body lines. Body text is
/// shared by Arc so a redraw never clones the full document.
#[derive(Clone)]
pub(crate) struct DetailSurfaceText {
    pub fixed: Vec<String>,
    pub body: Arc<Vec<String>>,
}

impl DetailSurfaceText {
    pub(crate) fn selected_text(&self, start: &DocPosition, end: &DocPosition) -> String {
        let (start, end) = if end.key() < start.key() {
            (end, start)
        } else {
            (start, end)
        };
        let fixed_len = self.fixed.len();
        if end.line < fixed_len {
            return selected_text_from_lines(&self.fixed, start, end);
        }
        if start.line >= fixed_len {
            let mut start = start.clone();
            let mut end = end.clone();
            start.line -= fixed_len;
            end.line -= fixed_len;
            return selected_text_from_lines(&self.body, &start, &end);
        }
        let fixed_part = extract_line_range(
            &self.fixed,
            start.line,
            Some(start.char),
            fixed_len.saturating_sub(1),
            None,
        );
        let body_end_line = end.line - fixed_len;
        let body_part = extract_line_range(&self.body, 0, None, body_end_line, Some(end.char));
        let mut lines = fixed_part;
        lines.extend(body_part);
        lines.join("\n")
    }
}

/// Bounded visible-row mapping for one Detail text area in the last frame.
/// Ordinary Detail also carries its cached logical lines for on-demand copy;
/// Flow keeps only the visible rows and resolves off-screen text from the cache.
#[derive(Clone)]
pub(crate) struct DetailSurface {
    pub pane: PaneId,
    pub kind: Kind,
    pub key: DetailDocKey,
    pub rows: Vec<DetailSurfaceRow>,
    pub logical_lines: Option<DetailSurfaceText>,
}

impl DetailSurface {
    pub(crate) fn same_mouse_target(&self, other: &Self) -> bool {
        self.pane == other.pane
            && self.kind == other.kind
            && self.key.session == other.key.session
            && self.key.flow == other.key.flow
            && self.key.target == other.key.target
            && self.rows == other.rows
    }

    pub(crate) fn position_at(&self, area: TextArea, point: (u16, u16)) -> Option<DocPosition> {
        let (row_y, x) = area.clamp(point);
        let row = self
            .rows
            .iter()
            .min_by_key(|row| (row.y.abs_diff(row_y), row.y))?;
        let char = if row.cells.is_empty() {
            0
        } else {
            let mut chosen = row.cells.last().map_or(0, |cell| cell.char);
            for cell in &row.cells {
                let end = cell.x.saturating_add(cell.width.max(1));
                if x < cell.x {
                    chosen = cell.char;
                    break;
                }
                if x >= cell.x && x < end {
                    chosen = cell.char;
                    break;
                }
            }
            chosen
        };
        Some(DocPosition {
            place: row.place.clone(),
            order: row.order,
            line: row.line,
            char,
        })
    }
}

/// A terminal gesture target. The actual anchor, endpoint and wrapped-line
/// extraction stay in the terminal emulator, referenced by grid/scrollback
/// coordinates rather than rendered cells.
#[derive(Debug)]
pub(crate) struct TerminalSelection {
    pub pane: PaneId,
    pub shell: ShellId,
    pub area: Rect,
    pub dragging: bool,
    pub text: String,
}

impl TerminalSelection {
    pub fn new(pane: PaneId, shell: ShellId, area: Rect) -> Self {
        Self {
            pane,
            shell,
            area,
            dragging: true,
            text: String::new(),
        }
    }
}

pub(crate) struct Selection {
    pub area: TextArea,
    pub dragging: bool,
    mode: SelectionMode,
}

enum SelectionMode {
    Rendered {
        anchor: (u16, u16),
        end: Option<(u16, u16)>,
        cells: Option<Vec<String>>,
        text: String,
    },
    Detail(DetailSelection),
}

struct DetailSelection {
    key: DetailDocKey,
    anchor: DocPosition,
    end: Option<DocPosition>,
    text: String,
    text_dirty: bool,
}

impl Selection {
    pub fn new(area: TextArea, point: (u16, u16)) -> Self {
        Self {
            area,
            dragging: true,
            mode: SelectionMode::Rendered {
                anchor: area.clamp(point),
                end: None,
                cells: None,
                text: String::new(),
            },
        }
    }

    pub fn new_detail(area: TextArea, key: DetailDocKey, point: DocPosition) -> Self {
        Self {
            area,
            dragging: true,
            mode: SelectionMode::Detail(DetailSelection {
                key,
                anchor: point,
                end: None,
                text: String::new(),
                text_dirty: true,
            }),
        }
    }

    pub fn extend(&mut self, point: (u16, u16)) {
        if let SelectionMode::Rendered { anchor, end, .. } = &mut self.mode {
            let _ = anchor;
            *end = Some(self.area.clamp(point));
        }
    }

    pub fn extend_detail(&mut self, point: DocPosition) {
        if let SelectionMode::Detail(detail) = &mut self.mode {
            detail.end = Some(point);
            detail.text_dirty = true;
        }
    }

    pub fn finish(&mut self, point: (u16, u16)) -> bool {
        self.dragging = false;
        if let SelectionMode::Rendered { end, .. } = &mut self.mode {
            if end.is_some() {
                *end = Some(self.area.clamp(point));
            }
        }
        self.is_active()
    }

    pub fn finish_detail(&mut self, point: Option<DocPosition>) -> bool {
        self.dragging = false;
        if let (Some(point), SelectionMode::Detail(detail)) = (point, &mut self.mode) {
            detail.end = Some(point);
            detail.text_dirty = true;
        }
        self.is_active()
    }

    pub fn is_active(&self) -> bool {
        match &self.mode {
            SelectionMode::Rendered { anchor, end, .. } => end.is_some_and(|end| end != *anchor),
            SelectionMode::Detail(detail) => {
                detail.end.as_ref().is_some_and(|end| end != &detail.anchor)
            }
        }
    }

    pub fn is_detail(&self) -> bool {
        matches!(self.mode, SelectionMode::Detail(_))
    }

    pub fn detail_parts(&self) -> Option<(&DetailDocKey, &DocPosition, Option<&DocPosition>)> {
        match &self.mode {
            SelectionMode::Detail(detail) => {
                Some((&detail.key, &detail.anchor, detail.end.as_ref()))
            }
            _ => None,
        }
    }

    pub fn detail_needs_text(&self) -> bool {
        match &self.mode {
            SelectionMode::Detail(detail) => detail.text_dirty,
            _ => false,
        }
    }

    pub fn set_detail_text(&mut self, key: &DetailDocKey, text: String) {
        if let SelectionMode::Detail(detail) = &mut self.mode {
            if &detail.key == key {
                detail.text = text;
                detail.text_dirty = false;
            }
        }
    }

    pub fn text(&self) -> Option<&str> {
        let text = match &self.mode {
            SelectionMode::Rendered { text, .. } => text,
            SelectionMode::Detail(detail) => &detail.text,
        };
        (!text.is_empty()).then_some(text)
    }

    /// Compare unhighlighted glyphs before reusing a rendered range.
    /// Cursor and palette changes can repaint the same text without invalidating it.
    pub fn render(&mut self, buf: &mut Buffer) -> bool {
        let SelectionMode::Rendered {
            anchor,
            end,
            cells,
            text,
        } = &mut self.mode
        else {
            return false;
        };
        let rect = self.area.rect;
        let anchor = *anchor;
        let symbols =
            (rect.y..rect.bottom()).flat_map(|y| (rect.x..self.area.right(y)).map(move |x| (x, y)));
        let symbols = symbols.map(|point| buf[point].symbol());
        if let Some(cells) = cells.as_ref() {
            if !symbols.eq(cells.iter().map(String::as_str)) {
                return false;
            }
        } else {
            *cells = Some(symbols.map(str::to_owned).collect());
        }

        text.clear();
        let Some(end) = (*end).filter(|&end| end != anchor) else {
            return true;
        };
        let (first, last) = (anchor.min(end), anchor.max(end));
        for y in first.0..=last.0 {
            if y != first.0 {
                text.push('\n');
            }
            let start = text.len();
            let right = self.area.right(y);
            let mut x = rect.x;
            while x < right {
                let symbol = buf[(x, y)].symbol();
                let width = symbol.width().max(1).min(usize::from(right - x)) as u16;
                // A hit on either half of a wide glyph selects the whole glyph.
                if (y, x + width - 1) >= first && (y, x) <= last {
                    text.push_str(symbol);
                    buf[(x, y)].modifier.insert(Modifier::REVERSED);
                }
                x += width;
            }
            text.truncate(start + text[start..].trim_end_matches(' ').len());
        }
        true
    }

    /// Validate a Detail selection against the current surface and highlight its
    /// visible document range. Off-screen selected content is not touched.
    pub fn render_detail(&mut self, buf: &mut Buffer, surface: &DetailSurface) -> bool {
        let SelectionMode::Detail(detail) = &self.mode else {
            return false;
        };
        if detail.key != surface.key {
            return false;
        }
        let Some(mut end) = detail.end.clone() else {
            return true;
        };
        let mut start = detail.anchor.clone();
        if end.key() < start.key() {
            std::mem::swap(&mut start, &mut end);
        }
        for row in &surface.rows {
            for cell in &row.cells {
                let key = (row.order, row.line, cell.char);
                if key >= start.key() && key <= end.key() {
                    if let Some(cell) = buf.cell_mut((cell.x, row.y)) {
                        cell.modifier.insert(Modifier::REVERSED);
                    }
                }
            }
        }
        true
    }
}

/// Extract one document line range as logical-line pieces. Character positions
/// are inclusive; trailing display spaces are trimmed as before.
pub(crate) fn extract_line_range(
    lines: &[String],
    start_line: usize,
    start_char: Option<usize>,
    end_line: usize,
    end_char: Option<usize>,
) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }
    let last = lines.len() - 1;
    let start_line = start_line.min(last);
    let end_line = end_line.min(last).max(start_line);
    let mut out = Vec::with_capacity(end_line - start_line + 1);
    for index in start_line..=end_line {
        let chars: Vec<char> = lines[index].chars().collect();
        if chars.is_empty() {
            out.push(String::new());
            continue;
        }
        let lo = if index == start_line {
            start_char.unwrap_or(0).min(chars.len() - 1)
        } else {
            0
        };
        let hi = if index == end_line {
            end_char.unwrap_or(chars.len() - 1).min(chars.len() - 1)
        } else {
            chars.len() - 1
        };
        let piece: String = if lo <= hi {
            chars[lo..=hi].iter().collect()
        } else {
            String::new()
        };
        out.push(piece.trim_end_matches(' ').to_owned());
    }
    out
}

pub(crate) fn selected_text_from_lines(
    lines: &[String],
    start: &DocPosition,
    end: &DocPosition,
) -> String {
    let (start, end) = if end.key() < start.key() {
        (end, start)
    } else {
        (start, end)
    };
    extract_line_range(
        lines,
        start.line,
        Some(start.char),
        end.line,
        Some(end.char),
    )
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;

    #[test]
    fn extraction_includes_wide_and_combining_glyphs_once_in_either_direction() {
        let area = TextArea {
            pane: App::new().win.layout.focus(),
            kind: Kind::Detail,
            rect: Rect::new(2, 1, 6, 2),
            gutter: Some(Rect::new(7, 2, 1, 1)),
        };
        let mut source = Buffer::empty(Rect::new(0, 0, 14, 5));
        use ratatui::style::Style;
        source.set_string(2, 1, "A界e\u{301}", Style::default());
        source.set_string(0, 2, "XXnext!│other", Style::default());
        let start = (4, 1); // continuation column of 界
        let end = (10, 2); // past the scrollbar and pane edge
        for (anchor, target) in [(start, end), (end, start)] {
            let mut selection = Selection::new(area, anchor);
            selection.extend(target);
            let mut buffer = source.clone();
            assert!(selection.render(&mut buffer));
            assert_eq!(selection.text(), Some("界e\u{301}\nnext!"));
            assert!(buffer[(3, 1)].modifier.contains(Modifier::REVERSED));
            assert!(!buffer[(7, 2)].modifier.contains(Modifier::REVERSED));
            assert!(!buffer[(8, 2)].modifier.contains(Modifier::REVERSED));

            // A style-only repaint preserves selection, while changed content invalidates it.
            assert!(selection.render(&mut buffer));
            buffer[(3, 1)].set_symbol("字");
            assert!(!selection.render(&mut buffer));
        }
    }

    #[test]
    fn document_range_extraction_orders_endpoints_and_trims_trailing_spaces() {
        let lines = vec![
            "first  line  ".to_owned(),
            "middle".to_owned(),
            "last target".to_owned(),
        ];
        let start = DocPosition {
            place: None,
            order: 0,
            line: 2,
            char: 10,
        };
        let end = DocPosition {
            place: None,
            order: 0,
            line: 0,
            char: 0,
        };
        assert_eq!(
            selected_text_from_lines(&lines, &start, &end),
            "first  line\nmiddle\nlast target"
        );
    }
}
