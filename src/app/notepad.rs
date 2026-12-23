//! In-memory Notepad documents and their editing model.
//!
//! Logical text is a plain `String`; cursor and selection are grapheme-boundary
//! byte offsets into that text. Wrapping and viewport scroll are derived from the
//! logical text and frame width/height, never reconstructed from rendered cells.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::search::{case_insensitive_matches, step_match_index};
use super::*;

const TAB_WIDTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VisualLine {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
}

/// Persistent document content and metadata, separate from cursor/selection
/// and viewport presentation state.
#[derive(Clone, Debug)]
pub(crate) struct NotepadDocument {
    pub(crate) id: Option<NoteId>,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) saved_digest: Option<[u8; 32]>,
    pub(crate) disk_digest: Option<[u8; 32]>,
    pub(crate) availability: NoteAvailability,
    pub(crate) dirty: bool,
    pub(crate) missing: bool,
    pub(crate) conflict: bool,
    pub(crate) conflict_kind: NoteConflictKind,
    pub(crate) load_error: Option<String>,
    pub(crate) save_error: Option<String>,
    pub(crate) pending_save_at: Option<Instant>,
}

impl Default for NotepadDocument {
    fn default() -> Self {
        Self {
            id: None,
            title: "Notepad".to_owned(),
            text: String::new(),
            saved_digest: None,
            disk_digest: None,
            availability: NoteAvailability::New,
            dirty: false,
            missing: false,
            conflict: false,
            conflict_kind: NoteConflictKind::None,
            load_error: None,
            save_error: None,
            pending_save_at: None,
        }
    }
}

#[derive(Clone, Debug)]
struct NotepadLayout {
    width: usize,
    lines: Vec<VisualLine>,
    logical_line_numbers: Vec<Option<usize>>,
}

/// Per-note search interaction state. It lives with the in-memory note, never
/// with the persisted document file or global editor preferences.
#[derive(Clone, Debug, Default)]
pub(crate) struct NotepadSearchState {
    pub(crate) input: PromptInput,
    pub(crate) open: bool,
    pub(crate) focused: bool,
    pub(crate) submitted: bool,
    pub(crate) matches: Vec<(usize, usize)>,
    pub(crate) selected: usize,
    matches_revision: Option<u64>,
    reveal_pending: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct NotepadDoc {
    document: NotepadDocument,
    cursor: usize,
    anchor: Option<usize>,
    scroll: usize,
    preferred_col: Option<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    text_revision: u64,
    logical_line_count: usize,
    layout: Option<NotepadLayout>,
    search: NotepadSearchState,
}

impl Default for NotepadDoc {
    fn default() -> Self {
        Self {
            document: NotepadDocument::default(),
            cursor: 0,
            anchor: None,
            scroll: 0,
            preferred_col: None,
            undo: Vec::new(),
            redo: Vec::new(),
            text_revision: 0,
            logical_line_count: 1,
            layout: None,
            search: NotepadSearchState::default(),
        }
    }
}

impl NotepadDoc {
    pub(crate) fn new_persistent(id: NoteId, title: String) -> Self {
        Self {
            document: NotepadDocument {
                id: Some(id),
                title,
                availability: NoteAvailability::New,
                ..NotepadDocument::default()
            },
            ..Self::default()
        }
    }

    pub(crate) fn from_loaded(id: NoteId, title: String, loaded: notes::LoadedNote) -> Self {
        let mut doc = Self {
            document: NotepadDocument {
                id: Some(id),
                title,
                text: loaded.text,
                saved_digest: loaded.saved_digest,
                disk_digest: loaded.disk_digest,
                availability: loaded.availability,
                dirty: false,
                missing: loaded.missing,
                conflict: false,
                conflict_kind: NoteConflictKind::None,
                load_error: loaded.load_error,
                save_error: None,
                pending_save_at: None,
            },
            ..Self::default()
        };
        doc.logical_line_count = logical_line_count(&doc.document.text);
        doc.refresh_dirty();
        doc
    }

    pub(crate) fn document(&self) -> &NotepadDocument {
        &self.document
    }

    pub(crate) fn document_mut(&mut self) -> &mut NotepadDocument {
        &mut self.document
    }

    pub(crate) fn note_id(&self) -> Option<&NoteId> {
        self.document.id.as_ref()
    }

    pub(crate) fn is_transient(&self) -> bool {
        self.document.id.is_none()
    }

    pub(crate) fn refresh_dirty(&mut self) {
        self.document.dirty = match self.document.saved_digest {
            Some(saved) => notes::text_digest(&self.document.text) != saved,
            None => !self.document.text.is_empty(),
        };
    }

    pub(crate) fn assign_identity(&mut self, id: NoteId, title: String) {
        self.document.id = Some(id);
        self.document.title = title;
        self.document.availability = NoteAvailability::New;
        self.document.missing = false;
        self.document.conflict = false;
        self.document.conflict_kind = NoteConflictKind::None;
        self.document.load_error = None;
    }

    pub(crate) fn is_unavailable(&self) -> bool {
        matches!(
            self.document.availability,
            NoteAvailability::Unreadable(_) | NoteAvailability::InvalidUtf8
        )
    }

    pub(crate) fn is_editable(&self) -> bool {
        !self.is_unavailable()
    }

    pub(crate) fn availability_feedback(&self, title: &str) -> Option<String> {
        match &self.document.availability {
            NoteAvailability::Loaded | NoteAvailability::New => None,
            NoteAvailability::Missing => Some(format!("Note file missing · {title}")),
            NoteAvailability::Unreadable(error) => {
                Some(format!("Note file unreadable · {title} · {error}"))
            }
            NoteAvailability::InvalidUtf8 => {
                Some(format!("Note file is not valid UTF-8 · {title}"))
            }
        }
    }

    pub(crate) fn apply_disk_reload(&mut self, text: String, digest: [u8; 32]) {
        self.document.text = text;
        self.document.saved_digest = Some(digest);
        self.document.disk_digest = Some(digest);
        self.document.availability = NoteAvailability::Loaded;
        self.document.missing = false;
        self.document.conflict = false;
        self.document.conflict_kind = NoteConflictKind::None;
        self.document.load_error = None;
        self.document.save_error = None;
        self.document.pending_save_at = None;
        self.document.dirty = false;
        self.undo.clear();
        self.redo.clear();
        self.anchor = None;
        self.preferred_col = None;
        self.scroll = 0;
        self.search = NotepadSearchState::default();
        self.text_revision = self.text_revision.wrapping_add(1);
        self.logical_line_count = logical_line_count(&self.document.text);
        self.layout = None;
        let mut cursor = self.cursor.min(self.document.text.len());
        while cursor > 0 && !self.document.text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        self.cursor = cursor;
    }

    pub(crate) fn apply_disk_missing(&mut self) {
        self.document.availability = NoteAvailability::Missing;
        self.document.missing = true;
        self.document.conflict = false;
        self.document.conflict_kind = NoteConflictKind::None;
        self.document.load_error = Some("note file is missing".into());
        self.document.save_error = None;
        self.document.pending_save_at = None;
        self.refresh_dirty();
    }

    pub(crate) fn clamp_cursor(&mut self) {
        let mut cursor = self.cursor.min(self.document.text.len());
        while cursor > 0 && !self.document.text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        self.cursor = cursor;
        self.anchor = None;
    }

    pub(crate) fn set_presentation(&mut self, cursor: usize, scroll: usize) {
        self.cursor = cursor;
        self.scroll = scroll;
        self.clamp_cursor();
    }

    pub(crate) fn text(&self) -> &str {
        &self.document.text
    }

    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    pub(crate) fn scroll(&self) -> usize {
        self.scroll
    }

    pub(crate) fn logical_line_count(&self) -> usize {
        self.logical_line_count
    }

    pub(crate) fn search(&self) -> &NotepadSearchState {
        &self.search
    }

    pub(crate) fn search_open(&self) -> bool {
        self.search.open
    }

    pub(crate) fn search_focused(&self) -> bool {
        self.search.focused
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.document.dirty
    }

    pub(crate) fn has_unsaved_content(&self) -> bool {
        self.is_dirty()
    }

    pub(crate) fn selected_range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| {
            let (start, end) = (anchor.min(self.cursor), anchor.max(self.cursor));
            (
                start.min(self.document.text.len()),
                end.min(self.document.text.len()),
            )
        })
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selected_range()?;
        self.document.text.get(start..end).map(str::to_owned)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.document.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        }
    }

    fn push_undo(&mut self) {
        self.undo.push(self.snapshot());
        self.redo.clear();
    }

    fn after_text_change(&mut self) {
        self.text_revision = self.text_revision.wrapping_add(1);
        self.logical_line_count = logical_line_count(&self.document.text);
        self.layout = None;
        if self.search.submitted {
            self.recompute_search_matches();
        } else if self.search.matches_revision.is_some() {
            self.search.matches_revision = None;
            self.search.selected = 0;
        }
    }

    fn replace_range(&mut self, start: usize, end: usize, inserted: &str) {
        if !self.is_editable() {
            return;
        }
        self.push_undo();
        self.document.text.replace_range(start..end, inserted);
        self.cursor = start + inserted.len();
        self.anchor = None;
        self.preferred_col = None;
        self.after_text_change();
        self.refresh_dirty();
    }

    pub(crate) fn insert_text(&mut self, text: &str) -> bool {
        if !self.is_editable() {
            return false;
        }
        let text = normalize_insert(text);
        if text.is_empty() && self.selected_range().is_none() {
            return false;
        }
        if let Some((start, end)) = self.selected_range() {
            self.replace_range(start, end, &text);
            return true;
        }
        if text.is_empty() {
            return false;
        }
        let cursor = self.cursor.min(self.document.text.len());
        self.replace_range(cursor, cursor, &text);
        true
    }

    pub(crate) fn delete_backward(&mut self) -> bool {
        if !self.is_editable() {
            return false;
        }
        if let Some((start, end)) = self.selected_range() {
            self.replace_range(start, end, "");
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let start = prev_boundary(&self.document.text, self.cursor);
        let end = self.cursor;
        self.replace_range(start, end, "");
        true
    }

    pub(crate) fn delete_forward(&mut self) -> bool {
        if !self.is_editable() {
            return false;
        }
        if let Some((start, end)) = self.selected_range() {
            self.replace_range(start, end, "");
            return true;
        }
        if self.cursor >= self.document.text.len() {
            return false;
        }
        let start = self.cursor;
        let end = next_boundary(&self.document.text, self.cursor);
        self.replace_range(start, end, "");
        true
    }

    pub(crate) fn cut(&mut self) -> Option<String> {
        if !self.is_editable() {
            return None;
        }
        let text = self.selected_text()?;
        if let Some((start, end)) = self.selected_range() {
            self.replace_range(start, end, "");
        }
        Some(text)
    }

    pub(crate) fn select_all(&mut self) {
        self.anchor = (!self.document.text.is_empty()).then_some(0);
        self.cursor = self.document.text.len();
        self.preferred_col = None;
    }

    pub(crate) fn undo(&mut self) -> bool {
        if !self.is_editable() {
            return false;
        }
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.document.text = snapshot.text;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.preferred_col = None;
        self.after_text_change();
        self.refresh_dirty();
        true
    }

    pub(crate) fn redo(&mut self) -> bool {
        if !self.is_editable() {
            return false;
        }
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.document.text = snapshot.text;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.preferred_col = None;
        self.after_text_change();
        self.refresh_dirty();
        true
    }

    fn move_cursor(&mut self, pos: usize, extend: bool) {
        let pos = pos.min(self.document.text.len());
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = pos;
        } else {
            self.anchor = None;
            self.cursor = pos;
        }
        self.preferred_col = None;
    }

    fn move_left(&mut self, extend: bool) {
        let pos = prev_boundary(&self.document.text, self.cursor);
        self.move_cursor(pos, extend);
    }

    fn move_right(&mut self, extend: bool) {
        let pos = next_boundary(&self.document.text, self.cursor);
        self.move_cursor(pos, extend);
    }

    fn move_home(&mut self, extend: bool, document_start: bool) {
        let pos = if document_start {
            0
        } else {
            self.document.text[..self.cursor.min(self.document.text.len())]
                .rfind('\n')
                .map_or(0, |index| index + 1)
        };
        self.move_cursor(pos, extend);
    }

    fn move_end(&mut self, extend: bool, document_end: bool) {
        let pos = if document_end {
            self.document.text.len()
        } else {
            self.document.text[self.cursor.min(self.document.text.len())..]
                .find('\n')
                .map_or(self.document.text.len(), |index| {
                    self.cursor.min(self.document.text.len()) + index
                })
        };
        self.move_cursor(pos, extend);
    }

    pub(crate) fn delete_word_backward(&mut self) -> bool {
        if !self.is_editable() {
            return false;
        }
        if let Some((start, end)) = self.selected_range() {
            self.replace_range(start, end, "");
            return true;
        }
        let cursor = self.cursor.min(self.document.text.len());
        if cursor == 0 {
            return false;
        }
        let text = self.document.text.as_str();
        let before: Vec<(usize, &str)> = UnicodeSegmentation::grapheme_indices(text, true)
            .take_while(|(index, _)| *index < cursor)
            .collect();
        let mut index = before.len();
        while index > 0 && word_class(before[index - 1].1) == WordClass::Whitespace {
            index -= 1;
        }
        let start = if index == 0 {
            0
        } else {
            let class = word_class(before[index - 1].1);
            while index > 0 && word_class(before[index - 1].1) == class {
                index -= 1;
            }
            before.get(index).map_or(cursor, |(start, _)| *start)
        };
        self.replace_range(start, cursor, "");
        true
    }

    fn ensure_layout(&mut self, width: usize) {
        let width = width.max(1);
        if self.layout.as_ref().is_some_and(|layout| layout.width == width) {
            return;
        }
        let lines = wrap_text(&self.document.text, width);
        let logical_line_numbers = logical_line_numbers(&self.document.text, &lines);
        self.layout = Some(NotepadLayout {
            width,
            lines,
            logical_line_numbers,
        });
    }

    pub(crate) fn ensure_layout_for_draw(&mut self, width: usize) {
        self.ensure_layout(width);
    }

    pub(crate) fn layout_lines(&self) -> &[VisualLine] {
        self.layout
            .as_ref()
            .map_or(&[], |layout| layout.lines.as_slice())
    }

    pub(crate) fn layout_logical_line_numbers(&self) -> &[Option<usize>] {
        self.layout
            .as_ref()
            .map_or(&[], |layout| layout.logical_line_numbers.as_slice())
    }

    pub(crate) fn clamp_scroll_for_width(&mut self, width: usize, height: usize) {
        self.ensure_layout(width);
        let len = self.layout_lines().len();
        let max_scroll = len.saturating_sub(height.max(1));
        self.scroll = self.scroll.min(max_scroll);
    }

    pub(crate) fn ensure_cursor_visible_for_width(&mut self, width: usize, height: usize) {
        self.ensure_layout(width);
        let height = height.max(1);
        let (row, len) = {
            let lines = self.layout_lines();
            (cursor_row(lines, self.cursor), lines.len())
        };
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll.saturating_add(height) {
            self.scroll = row + 1 - height;
        }
        let max_scroll = len.saturating_sub(height);
        self.scroll = self.scroll.min(max_scroll);
    }

    fn move_vertical_cached(&mut self, width: usize, delta: isize, extend: bool) {
        self.ensure_layout(width);
        let (pos, col) = {
            let lines = self.layout_lines();
            if lines.is_empty() {
                return;
            }
            let row = cursor_row(lines, self.cursor);
            let col = self
                .preferred_col
                .unwrap_or_else(|| cursor_visual_col(&self.document.text, lines, self.cursor));
            let target = (row as isize + delta).clamp(0, lines.len() as isize - 1) as usize;
            let pos = x_to_cursor(&self.document.text, lines[target], col);
            (pos, col)
        };
        self.move_cursor(pos, extend);
        self.preferred_col = Some(col);
    }

    pub(crate) fn line_at(&mut self, width: usize, row: usize) -> Option<VisualLine> {
        self.ensure_layout(width);
        self.layout_lines().get(row).copied()
    }

    pub(crate) fn layout_len(&mut self, width: usize) -> usize {
        self.ensure_layout(width);
        self.layout_lines().len()
    }

    pub(crate) fn scroll_by(&mut self, width: usize, height: usize, rows: isize) {
        self.ensure_layout(width);
        let max_scroll = self.layout_lines().len().saturating_sub(height.max(1));
        self.scroll = self.scroll.saturating_add_signed(rows).min(max_scroll);
    }

    pub(crate) fn focus_search(&mut self) {
        self.search.open = true;
        self.search.focused = true;
    }

    pub(crate) fn blur_search(&mut self) {
        self.search.focused = false;
    }

    pub(crate) fn close_search(&mut self) {
        self.search.open = false;
        self.search.focused = false;
        self.search.reveal_pending = false;
    }

    fn search_query(&self) -> String {
        self.search.input.text.iter().collect()
    }

    fn clear_search_results(&mut self) {
        self.search.submitted = false;
        self.search.matches.clear();
        self.search.selected = 0;
        self.search.matches_revision = None;
        self.search.reveal_pending = false;
    }

    fn recompute_search_matches(&mut self) {
        let query = self.search_query();
        let matches = case_insensitive_matches(&self.document.text, &query);
        self.search.selected = if matches.is_empty() {
            0
        } else {
            self.search.selected.min(matches.len() - 1)
        };
        self.search.matches = matches;
        self.search.matches_revision = Some(self.text_revision);
    }

    pub(crate) fn ensure_search_matches(&mut self) {
        if !self.search.submitted {
            return;
        }
        if self.search.matches_revision != Some(self.text_revision) {
            self.recompute_search_matches();
        }
    }

    pub(crate) fn edit_search_input(&mut self, key: KeyEvent) -> bool {
        let before = self.search.input.text.clone();
        self.search.input.edit(key);
        if before != self.search.input.text {
            self.clear_search_results();
            true
        } else {
            false
        }
    }

    pub(crate) fn paste_search(&mut self, text: &str) {
        self.search.input.paste(text);
        self.clear_search_results();
    }

    pub(crate) fn run_search(&mut self) -> bool {
        self.search.submitted = true;
        self.search.selected = 0;
        self.search.matches_revision = None;
        self.recompute_search_matches();
        self.search.reveal_pending = !self.search.matches.is_empty();
        !self.search.matches.is_empty()
    }

    pub(crate) fn step_search(&mut self, forward: bool) -> bool {
        self.ensure_search_matches();
        let len = self.search.matches.len();
        if len == 0 {
            return false;
        }
        self.search.selected = step_match_index(self.search.selected, len, forward);
        self.search.reveal_pending = true;
        true
    }

    pub(crate) fn current_search_match(&self) -> Option<(usize, usize)> {
        let len = self.search.matches.len();
        if len == 0 {
            return None;
        }
        self.search.matches.get(self.search.selected.min(len - 1)).copied()
    }

    pub(crate) fn apply_pending_search_reveal(&mut self, width: usize, height: usize) {
        if !self.search.open || !self.search.submitted || !self.search.reveal_pending {
            return;
        }
        self.reveal_search_match(width, height);
        self.search.reveal_pending = false;
    }

    pub(crate) fn reveal_search_match(&mut self, width: usize, height: usize) {
        self.ensure_search_matches();
        let Some((start, _)) = self.current_search_match() else {
            return;
        };
        self.ensure_layout(width);
        let height = height.max(1);
        let (row, len) = {
            let lines = self.layout_lines();
            (cursor_row(lines, start), lines.len())
        };
        let max_scroll = len.saturating_sub(height);
        if row < self.scroll || row >= self.scroll.saturating_add(height) {
            self.scroll = row
                .saturating_sub((height / 3).max(1))
                .min(max_scroll);
        } else {
            self.scroll = self.scroll.min(max_scroll);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordClass {
    Whitespace,
    Word,
    Other,
}

fn word_class(grapheme: &str) -> WordClass {
    if grapheme.chars().all(char::is_whitespace) {
        WordClass::Whitespace
    } else if grapheme
        .chars()
        .next()
        .is_some_and(|character| character.is_alphanumeric() || character == '_')
    {
        WordClass::Word
    } else {
        WordClass::Other
    }
}

pub(crate) fn logical_line_count(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count() + 1
}

fn logical_line_numbers(text: &str, lines: &[VisualLine]) -> Vec<Option<usize>> {
    let bytes = text.as_bytes();
    let mut number = 1usize;
    let mut output = Vec::with_capacity(lines.len());
    for line in lines {
        let logical_start = line.start == 0
            || line
                .start
                .checked_sub(1)
                .and_then(|index| bytes.get(index))
                == Some(&b'\n');
        if logical_start {
            output.push(Some(number));
            number += 1;
        } else {
            output.push(None);
        }
    }
    output
}

fn normalize_insert(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\0' => {}
            c => out.push(c),
        }
    }
    out
}

fn prev_boundary(text: &str, pos: usize) -> usize {
    let pos = pos.min(text.len());
    if pos == 0 {
        return 0;
    }
    UnicodeSegmentation::grapheme_indices(text, true)
        .map(|(index, _)| index)
        .take_while(|&index| index < pos)
        .last()
        .unwrap_or(0)
}

fn next_boundary(text: &str, pos: usize) -> usize {
    let pos = pos.min(text.len());
    UnicodeSegmentation::grapheme_indices(text, true)
        .map(|(index, _)| index)
        .find(|&index| index > pos)
        .unwrap_or(text.len())
}

fn grapheme_width(grapheme: &str, column: usize) -> usize {
    if grapheme == "\t" {
        TAB_WIDTH - column % TAB_WIDTH
    } else {
        UnicodeWidthStr::width(grapheme)
    }
}

pub(crate) fn wrap_text(text: &str, width: usize) -> Vec<VisualLine> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    loop {
        let rest = &text[line_start..];
        let newline = rest.find('\n');
        let line_end = newline.map_or(text.len(), |offset| line_start + offset);
        wrap_logical_line(text, line_start, line_end, width, &mut lines);
        match newline {
            Some(offset) => {
                line_start += offset + 1;
                if line_start > text.len() {
                    break;
                }
            }
            None => break,
        }
    }
    if lines.is_empty() {
        lines.push(VisualLine { start: 0, end: 0 });
    }
    lines
}

fn wrap_logical_line(
    text: &str,
    start: usize,
    end: usize,
    width: usize,
    lines: &mut Vec<VisualLine>,
) {
    let slice = &text[start..end];
    let mut current_start = start;
    let mut column = 0usize;
    for (offset, grapheme) in UnicodeSegmentation::grapheme_indices(slice, true) {
        let absolute = start + offset;
        let mut glyph_width = grapheme_width(grapheme, column);
        if column > 0 && column.saturating_add(glyph_width) > width {
            lines.push(VisualLine {
                start: current_start,
                end: absolute,
            });
            current_start = absolute;
            column = 0;
            glyph_width = grapheme_width(grapheme, 0);
        }
        column += glyph_width;
    }
    lines.push(VisualLine {
        start: current_start,
        end,
    });
}

pub(crate) fn cursor_row(lines: &[VisualLine], cursor: usize) -> usize {
    for (index, line) in lines.iter().enumerate() {
        if cursor < line.end {
            return index;
        }
        if cursor == line.end {
            let continues = lines
                .get(index + 1)
                .is_some_and(|next| next.start == line.end && next.end >= line.end);
            if continues && lines[index + 1].end > line.end {
                continue;
            }
            return index;
        }
    }
    lines.len().saturating_sub(1)
}

fn display_col(text: &str, line: VisualLine, pos: usize) -> usize {
    let pos = pos.clamp(line.start, line.end);
    let slice = &text[line.start..pos];
    let mut column = 0usize;
    for grapheme in UnicodeSegmentation::graphemes(slice, true) {
        column += grapheme_width(grapheme, column);
    }
    column
}

pub(crate) fn cursor_visual_col(text: &str, lines: &[VisualLine], cursor: usize) -> usize {
    let row = cursor_row(lines, cursor);
    let line = lines[row];
    display_col(text, line, cursor)
}

pub(crate) fn x_to_cursor(text: &str, line: VisualLine, column: usize) -> usize {
    let slice = &text[line.start..line.end];
    let mut current = 0usize;
    for (offset, grapheme) in UnicodeSegmentation::grapheme_indices(slice, true) {
        let glyph_width = grapheme_width(grapheme, current);
        if column < current.saturating_add(glyph_width.max(1)) {
            return line.start + offset;
        }
        current += glyph_width;
    }
    line.end
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingDiscard {
    CloseTab {
        pane: crate::bsp::PaneId,
        tab: TabId,
    },
    ClosePane {
        pane: crate::bsp::PaneId,
    },
}

/// One available terminal destination derived from the workspace and its
/// existing strip placement. Ephemeral presentation data, not a registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotepadPasteDestination {
    pub(crate) shell: ShellId,
    pub(crate) label: String,
}

impl App {
    /// Existing available terminal instances in stable ShellId order, using
    /// their display names. Duplicate names are disambiguated with the first
    /// existing pane/tab placement; shared shells appear once by ShellId.
    pub(crate) fn notepad_paste_destinations(&self) -> Vec<NotepadPasteDestination> {
        let mut placements: std::collections::BTreeMap<ShellId, (crate::bsp::PaneId, usize)> =
            std::collections::BTreeMap::new();
        let mut panes: Vec<crate::bsp::PaneId> = self.win.tabs.keys().copied().collect();
        panes.sort_unstable();
        for pane in panes {
            let Some(strip) = self.win.tab_strip(pane) else {
                continue;
            };
            for (index, tab) in strip.tabs().iter().enumerate() {
                if let TabKind::Shell(shell) = tab.kind() {
                    placements.entry(shell).or_insert((pane, index + 1));
                }
            }
        }
        let entries: Vec<(ShellId, String, Option<(crate::bsp::PaneId, usize)>)> = self
            .ws
            .shells
            .iter()
            .filter(|(_, tab)| tab.exit.is_none())
            .map(|(&shell, _)| {
                let name = self
                    .terminal_title(shell)
                    .unwrap_or_else(|| format!("#{shell}"));
                (shell, name, placements.get(&shell).copied())
            })
            .collect();
        let mut name_counts = std::collections::BTreeMap::new();
        for (_, name, _) in &entries {
            *name_counts.entry(name.clone()).or_insert(0usize) += 1;
        }
        entries
            .into_iter()
            .map(|(shell, name, placement)| {
                let label = if name_counts.get(&name).copied().unwrap_or(0) > 1 {
                    match placement {
                        Some((pane, tab)) => {
                            format!("{name} · pane {} tab {tab}", pane.saturating_add(1))
                        }
                        None => format!("{name} · detached"),
                    }
                } else {
                    name
                };
                NotepadPasteDestination { shell, label }
            })
            .collect()
    }

    fn notepad_paste_destination_available(&self, shell: ShellId) -> bool {
        self.ws
            .shells
            .get(&shell)
            .is_some_and(|tab| tab.exit.is_none())
    }

    /// The currently selected terminal identity, defaulting to the first
    /// available terminal only while no explicit destination has been chosen.
    /// A chosen destination that closes stays invalid rather than redirecting.
    pub(crate) fn notepad_selected_paste_target(&self) -> Option<ShellId> {
        match self.notepad_paste_target {
            Some(shell) => self
                .notepad_paste_destination_available(shell)
                .then_some(shell),
            None => self
                .notepad_paste_destinations()
                .into_iter()
                .next()
                .map(|destination| destination.shell),
        }
    }

    pub(crate) fn notepad_paste_target_unavailable(&self) -> bool {
        self.notepad_paste_target.is_some() && self.notepad_selected_paste_target().is_none()
    }

    pub(crate) fn open_notepad_paste_menu(&mut self, pane: crate::bsp::PaneId) -> bool {
        if self
            .notepad_paste_menu
            .is_some_and(|menu| menu.pane == pane)
        {
            self.notepad_paste_menu = None;
            return true;
        }
        let destinations = self.notepad_paste_destinations();
        if destinations.is_empty() {
            self.notepad_paste_menu = None;
            self.feedback = Some("Paste unavailable · no terminal destination".into());
            return false;
        }
        let selected = self
            .notepad_paste_target
            .and_then(|shell| destinations.iter().position(|d| d.shell == shell))
            .unwrap_or(0);
        self.notepad_paste_menu = Some(NotepadPasteMenu { pane, selected });
        self.feedback = None;
        true
    }

    pub(crate) fn choose_notepad_paste_destination(&mut self, shell: ShellId) {
        self.notepad_paste_menu = None;
        if self.notepad_paste_destination_available(shell) {
            self.notepad_paste_target = Some(shell);
            self.feedback = None;
        } else {
            self.feedback = Some("Paste destination unavailable".into());
        }
    }

    pub(crate) fn handle_notepad_paste_menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(menu) = self.notepad_paste_menu else {
            return false;
        };
        let destinations = self.notepad_paste_destinations();
        let count = destinations.len();
        match key.code {
            KeyCode::Esc => self.notepad_paste_menu = None,
            KeyCode::Up => {
                if let Some(menu) = self.notepad_paste_menu.as_mut() {
                    menu.selected = menu.selected.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Tab => {
                if let Some(menu) = self.notepad_paste_menu.as_mut() {
                    menu.selected = (menu.selected + 1).min(count.saturating_sub(1));
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(destination) =
                    destinations.get(menu.selected.min(count.saturating_sub(1)))
                {
                    self.choose_notepad_paste_destination(destination.shell);
                } else {
                    self.notepad_paste_menu = None;
                }
            }
            _ => {}
        }
        true
    }

    /// Route the complete current Notepad text (including unsaved edits) to
    /// the selected terminal through `PtyTab::paste`, without touching the
    /// clipboard, appending a key or modifying the document.
    pub(crate) fn paste_notepad_to_terminal(&mut self, pane: crate::bsp::PaneId) -> bool {
        let Some(text) = self.notepad_text_in(pane) else {
            return false;
        };
        if text.is_empty() {
            self.feedback = Some("Nothing to paste · note is empty".into());
            return false;
        }
        if let Err(rejection) = crate::pty::validate_paste_text(&text) {
            self.feedback = Some(format!("Note paste refused · {}", rejection.reason()));
            return false;
        }
        let target = match self.notepad_paste_target {
            Some(shell) if self.notepad_paste_destination_available(shell) => shell,
            Some(_) => {
                self.feedback = Some("Paste unavailable · destination closed".into());
                return false;
            }
            None => {
                let Some(destination) = self.notepad_paste_destinations().into_iter().next() else {
                    self.feedback = Some("Paste unavailable · no terminal destination".into());
                    return false;
                };
                self.notepad_paste_target = Some(destination.shell);
                destination.shell
            }
        };
        let label = self
            .terminal_title(target)
            .unwrap_or_else(|| "terminal".to_owned());
        let Some(tab) = self.ws.shells.get_mut(&target) else {
            self.feedback = Some("Paste unavailable · destination closed".into());
            return false;
        };
        if tab.exit.is_some() {
            self.feedback = Some("Paste unavailable · destination closed".into());
            return false;
        }
        let result = tab.paste_notepad(&text);
        if let Err(rejection) = result {
            self.feedback = Some(match rejection {
                crate::pty::InputRejection::Paste(
                    crate::pty::PasteRejection::MultilineRequiresBracketedPaste,
                ) => "Multiline paste refused · terminal has not enabled bracketed paste".into(),
                rejection => format!("Note paste refused · {}", rejection.reason()),
            });
            return false;
        }
        self.feedback = Some(format!("Pasted note to {label}"));
        true
    }

    pub(crate) fn add_notepad_tab(&mut self, pane: crate::bsp::PaneId) -> TabId {
        self.ensure_strip(pane);
        let tab_id = self.win.allocate_tab_id();
        let tab = Tab::new(tab_id, TabKind::Notepad);
        if let Some(strip) = self.win.tab_strip_mut(pane) {
            super::tabs::insert_tab_canonical(strip, tab);
            strip.activate(tab_id);
        }
        self.win.notepads.insert(
            tab_id,
            NotepadDoc::new_persistent(NoteId::generate(), "Notepad".to_owned()),
        );
        self.win.empty_notepads.remove(&pane);
        self.win.layout.set_focus(pane);
        tab_id
    }

    pub(crate) fn notepad_editing_focus(&self) -> bool {
        matches!(
            self.kind_in(self.win.layout.focus()),
            pane::Kind::Notepad | pane::Kind::Empty
        ) && !self.settings_open
            && !self.confirm_quit
            && self.pending_discard.is_none()
            && self.pending_terminal_replace.is_none()
            && self.note_conflict.is_none()
            && self.tab_menu.is_none()
            && self.layout_menu.is_none()
            && self.layout_name.is_none()
            && self.note_rename.is_none()
            && self.shell_rename.is_none()
            && self.custom_shell.is_none()
            && self.export_prompt.is_none()
            && self.export_menu.is_none()
            && self.detail_settings_menu.is_none()
            && self.notepad_settings_menu.is_none()
            && !self
                .session_search
                .as_ref()
                .is_some_and(|search| search.focused)
            && self.bottom_menu.is_none()
            && self.notepad_paste_menu.is_none()
    }

    fn apply_notepad<T>(
        &mut self,
        pane: crate::bsp::PaneId,
        edit: impl FnOnce(&mut NotepadDoc) -> (bool, T),
    ) -> Option<T> {
        match self.kind_in(pane) {
            pane::Kind::Notepad => {
                let tab_id = self.effective_tab_id(pane)?;
                if self.win.tab_strip(pane)?.tab(tab_id)?.kind() != TabKind::Notepad {
                    return None;
                }
                let mut doc = self.win.notepads.remove(&tab_id).unwrap_or_default();
                let (changed, output) = edit(&mut doc);
                if changed && doc.is_transient() {
                    doc.assign_identity(NoteId::generate(), "Notepad".to_owned());
                }
                self.win.notepads.insert(tab_id, doc);
                if changed {
                    self.schedule_after_change(tab_id);
                }
                Some(output)
            }
            pane::Kind::Empty => {
                let mut doc = self.win.empty_notepads.remove(&pane).unwrap_or_default();
                let (changed, output) = edit(&mut doc);
                if changed {
                    if doc.is_transient() {
                        doc.assign_identity(NoteId::generate(), "Notepad".to_owned());
                    }
                    if !self.win.tabs.contains_key(&pane) {
                        self.win.tabs.insert(pane, TabStrip::new());
                    }
                    let tab_id = self.win.allocate_tab_id();
                    let tab = Tab::new(tab_id, TabKind::Notepad);
                    if let Some(strip) = self.win.tab_strip_mut(pane) {
                        super::tabs::insert_tab_canonical(strip, tab);
                        strip.activate(tab_id);
                    }
                    self.win.notepads.insert(tab_id, doc);
                    self.win.empty_notepads.remove(&pane);
                    self.schedule_after_change(tab_id);
                } else {
                    self.win.empty_notepads.insert(pane, doc);
                }
                Some(output)
            }
            _ => None,
        }
    }

    fn notepad_geometry(
        &self,
        pane: crate::bsp::PaneId,
        fallback_height: u16,
    ) -> (usize, usize) {
        self.hits
            .notepad_areas
            .iter()
            .find(|(id, _)| *id == pane)
            .map_or((80, usize::from(fallback_height.max(1))), |(_, area)| {
                (
                    usize::from(area.width.max(1)),
                    usize::from(area.height.max(1)),
                )
            })
    }

    fn ensure_notepad_cursor_visible(&mut self, pane: crate::bsp::PaneId, fallback_height: u16) {
        let (width, height) = self.notepad_geometry(pane, fallback_height);
        self.apply_notepad(pane, |doc| {
            doc.ensure_cursor_visible_for_width(width, height);
            (false, ())
        });
    }

    fn active_notepad_ref(&self, pane: crate::bsp::PaneId) -> Option<&NotepadDoc> {
        match self.kind_in(pane) {
            pane::Kind::Notepad => self
                .effective_tab_id(pane)
                .and_then(|tab| self.win.notepads.get(&tab)),
            pane::Kind::Empty => self.win.empty_notepads.get(&pane),
            _ => None,
        }
    }

    pub(crate) fn notepad_search_focused(&self) -> bool {
        self.active_notepad_ref(self.win.layout.focus())
            .is_some_and(NotepadDoc::search_focused)
    }

    fn blur_notepad_searches_except(&mut self, _keep_pane: Option<crate::bsp::PaneId>) {
        for doc in self.win.notepads.values_mut() {
            doc.blur_search();
        }
        for doc in self.win.empty_notepads.values_mut() {
            doc.blur_search();
        }
    }

    pub(crate) fn blur_notepad_search_focus(&mut self) {
        self.blur_notepad_searches_except(None);
    }

    pub(crate) fn open_notepad_search(&mut self, pane: crate::bsp::PaneId) {
        self.blur_notepad_searches_except(Some(pane));
        if let Some(search) = self.session_search.as_mut() {
            search.focused = false;
        }
        self.clear_text_selection();
        self.apply_notepad(pane, |doc| {
            doc.focus_search();
            doc.ensure_search_matches();
            (false, ())
        });
    }

    fn reveal_notepad_search_match(
        &mut self,
        pane: crate::bsp::PaneId,
        fallback_height: u16,
    ) {
        let (width, height) = self.notepad_geometry(pane, fallback_height);
        self.apply_notepad(pane, |doc| {
            doc.reveal_search_match(width, height);
            (false, ())
        });
    }

    fn step_notepad_search(
        &mut self,
        pane: crate::bsp::PaneId,
        forward: bool,
        fallback_height: u16,
    ) {
        let moved = self
            .apply_notepad(pane, |doc| {
                doc.ensure_search_matches();
                let moved = doc.step_search(forward);
                (false, moved)
            })
            .unwrap_or(false);
        if moved {
            self.reveal_notepad_search_match(pane, fallback_height);
        }
    }

    fn handle_notepad_search_key(&mut self, key: KeyEvent, viewport_h: u16) -> bool {
        let pane = self.win.layout.focus();
        let reveal = self
            .apply_notepad(pane, |doc| {
                if !doc.search_focused() {
                    return (false, false);
                }
                let mut reveal = false;
                match key.code {
                    KeyCode::Esc => doc.blur_search(),
                    KeyCode::Enter => {
                        if key.modifiers.contains(KeyModifiers::SHIFT) {
                            reveal = doc.step_search(false);
                        } else {
                            doc.ensure_search_matches();
                            let unsubmitted =
                                !doc.search().submitted || doc.search().matches.is_empty();
                            reveal = if unsubmitted {
                                doc.run_search()
                            } else {
                                doc.step_search(true)
                            };
                        }
                    }
                    KeyCode::Up => reveal = doc.step_search(false),
                    KeyCode::Down => reveal = doc.step_search(true),
                    _ => {
                        doc.edit_search_input(key);
                    }
                }
                (false, reveal)
            })
            .unwrap_or(false);
        if reveal {
            self.reveal_notepad_search_match(pane, viewport_h);
        }
        true
    }

    pub(crate) fn handle_notepad_search_mouse(&mut self, m: MouseEvent) -> bool {
        let point: ratatui::layout::Position = (m.column, m.row).into();
        if let Some(bar) = self
            .hits
            .notepad_search_bars
            .iter()
            .copied()
            .find(|bar| bar.rect.contains(point))
        {
            if !matches!(
                self.kind_in(bar.pane),
                pane::Kind::Notepad | pane::Kind::Empty
            ) {
                return false;
            }
            self.win.layout.set_focus(bar.pane);
            let activates = matches!(
                m.kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
            );
            if activates {
                self.blur_notepad_searches_except(Some(bar.pane));
                if let Some(search) = self.session_search.as_mut() {
                    search.focused = false;
                }
            }
            match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    self.apply_notepad(bar.pane, |doc| {
                        doc.focus_search();
                        (false, ())
                    });
                    if bar.close.contains(point) {
                        self.apply_notepad(bar.pane, |doc| {
                            doc.close_search();
                            (false, ())
                        });
                    } else if bar.prev.contains(point) {
                        self.step_notepad_search(bar.pane, false, 10);
                    } else if bar.next.contains(point) {
                        self.step_notepad_search(bar.pane, true, 10);
                    }
                    return true;
                }
                MouseEventKind::ScrollUp => {
                    self.apply_notepad(bar.pane, |doc| {
                        doc.focus_search();
                        (false, ())
                    });
                    self.step_notepad_search(bar.pane, false, 10);
                    return true;
                }
                MouseEventKind::ScrollDown => {
                    self.apply_notepad(bar.pane, |doc| {
                        doc.focus_search();
                        (false, ())
                    });
                    self.step_notepad_search(bar.pane, true, 10);
                    return true;
                }
                _ => return true,
            }
        }
        if matches!(m.kind, MouseEventKind::Down(_)) {
            self.blur_notepad_search_focus();
        }
        false
    }

    pub(crate) fn handle_notepad_search_paste(&mut self, text: &str) -> bool {
        let pane = self.win.layout.focus();
        self.apply_notepad(pane, |doc| {
            if doc.search_focused() {
                doc.paste_search(text);
                (false, true)
            } else {
                (false, false)
            }
        })
        .unwrap_or(false)
    }

    pub(crate) fn toggle_notepad_settings(&mut self, pane: crate::bsp::PaneId) {
        self.win.layout.set_focus(pane);
        if self
            .notepad_settings_menu
            .as_ref()
            .is_some_and(|menu| menu.pane == pane)
        {
            self.notepad_settings_menu = None;
        } else {
            self.notepad_settings_menu = Some(NotepadSettingsMenu { pane, selected: 0 });
        }
    }

    pub(crate) fn activate_notepad_setting(
        &mut self,
        action: crate::notepad_settings::NotepadSettingAction,
    ) {
        self.notepad_settings.activate(action);
    }

    pub(crate) fn handle_notepad_settings_key(&mut self, key: KeyEvent) -> bool {
        let Some(menu) = self.notepad_settings_menu else {
            return false;
        };
        let count = crate::notepad_settings::NotepadSettingAction::ALL.len();
        let selected = menu.selected.min(count.saturating_sub(1));
        match key.code {
            KeyCode::Esc => self.notepad_settings_menu = None,
            KeyCode::Up => {
                if let Some(menu) = self.notepad_settings_menu.as_mut() {
                    menu.selected = selected.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Tab => {
                if let Some(menu) = self.notepad_settings_menu.as_mut() {
                    menu.selected = (selected + 1).min(count - 1);
                }
            }
            KeyCode::BackTab => {
                if let Some(menu) = self.notepad_settings_menu.as_mut() {
                    menu.selected = selected.saturating_sub(1);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right => {
                let action = crate::notepad_settings::NotepadSettingAction::ALL[selected];
                self.activate_notepad_setting(action);
            }
            _ => {}
        }
        true
    }

    pub(crate) fn handle_notepad_key(&mut self, key: KeyEvent, viewport_h: u16) -> bool {
        let pane = self.win.layout.focus();
        let (width, height) = self.notepad_geometry(pane, viewport_h);
        let unavailable = self
            .active_notepad_ref(pane)
            .is_some_and(NotepadDoc::is_unavailable);
        let modifiers = key.modifiers;
        let shift = modifiers.contains(KeyModifiers::SHIFT);
        let ctrl_f = self
            .shortcuts
            .resolve(key, crate::shortcuts::Scope::Global)
            .is_some_and(|resolved| {
                resolved.code == KeyCode::Char('f')
                    && resolved.modifiers.contains(KeyModifiers::CONTROL)
            });
        if ctrl_f {
            self.open_notepad_search(pane);
            return true;
        }
        if self.notepad_search_focused() {
            return self.handle_notepad_search_key(key, viewport_h);
        }
        if key.code == KeyCode::F(2) && modifiers.is_empty() {
            if let Some(tab) = self
                .effective_tab_id(pane)
                .filter(|_| self.kind_in(pane) == pane::Kind::Notepad)
            {
                self.begin_note_rename(tab);
            }
            return true;
        }
        if matches!(key.code, KeyCode::Home | KeyCode::End) {
            let lookup_modifiers = modifiers - KeyModifiers::SHIFT;
            let resolved = self.shortcuts.resolve(
                KeyEvent::new(key.code, lookup_modifiers),
                crate::shortcuts::Scope::Prompt,
            );
            let document_start = key.code == KeyCode::Home
                && resolved.as_ref().is_some_and(|resolved| {
                    resolved.code == KeyCode::Home
                        && resolved.modifiers.contains(KeyModifiers::CONTROL)
                });
            let document_end = key.code == KeyCode::End
                && resolved.as_ref().is_some_and(|resolved| {
                    resolved.code == KeyCode::End
                        && resolved.modifiers.contains(KeyModifiers::CONTROL)
                });
            if document_start || document_end || lookup_modifiers.is_empty() {
                self.apply_notepad(pane, |doc| {
                    if key.code == KeyCode::Home {
                        doc.move_home(shift, document_start);
                    } else {
                        doc.move_end(shift, document_end);
                    }
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                return true;
            }
            return false;
        }
        if modifiers.contains(KeyModifiers::CONTROL) && !modifiers.contains(KeyModifiers::ALT) {
            if key.code == KeyCode::Backspace {
                if unavailable {
                    self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    return true;
                }
                self.apply_notepad(pane, |doc| (doc.delete_word_backward(), ()));
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                return true;
            }
            let lower = match key.code {
                KeyCode::Char(c) => Some(c.to_ascii_lowercase()),
                _ => None,
            };
            match lower {
                Some('s') => {
                    if let Some(tab) = self
                        .effective_tab_id(pane)
                        .filter(|_| self.kind_in(pane) == pane::Kind::Notepad)
                    {
                        self.explicit_save_note_tab(tab);
                    }
                    return true;
                }
                Some('a') => {
                    self.apply_notepad(pane, |doc| {
                        doc.select_all();
                        (false, ())
                    });
                    self.ensure_notepad_cursor_visible(pane, viewport_h);
                    return true;
                }
                Some('c') => {
                    if let Some(selected) = self.active_notepad_selected_text(pane) {
                        self.clipboard_copy = Some(selected);
                    }
                    return true;
                }
                Some('x') => {
                    if unavailable {
                        self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                        return true;
                    }
                    let mut copied = None;
                    self.apply_notepad(pane, |doc| {
                        copied = doc.cut();
                        (copied.is_some(), ())
                    });
                    if let Some(copied) = copied {
                        self.clipboard_copy = Some(copied);
                    }
                    self.ensure_notepad_cursor_visible(pane, viewport_h);
                    return true;
                }
                Some('v') => {
                    if unavailable {
                        self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    }
                    return true;
                }
                Some('z') if shift => {
                    if unavailable {
                        self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                        return true;
                    }
                    self.apply_notepad(pane, |doc| (doc.redo(), ()));
                    self.ensure_notepad_cursor_visible(pane, viewport_h);
                    return true;
                }
                Some('z') => {
                    if unavailable {
                        self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                        return true;
                    }
                    self.apply_notepad(pane, |doc| (doc.undo(), ()));
                    self.ensure_notepad_cursor_visible(pane, viewport_h);
                    return true;
                }
                Some('y') => {
                    if unavailable {
                        self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                        return true;
                    }
                    self.apply_notepad(pane, |doc| (doc.redo(), ()));
                    self.ensure_notepad_cursor_visible(pane, viewport_h);
                    return true;
                }
                _ => {}
            }
        }
        if modifiers.contains(KeyModifiers::ALT) {
            return false;
        }
        match key.code {
            KeyCode::Char(character) if !modifiers.contains(KeyModifiers::CONTROL) => {
                if unavailable {
                    self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    return true;
                }
                let text = character.to_string();
                self.apply_notepad(pane, |doc| (doc.insert_text(&text), ()));
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Enter if !modifiers.contains(KeyModifiers::CONTROL) => {
                if unavailable {
                    self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    return true;
                }
                self.apply_notepad(pane, |doc| (doc.insert_text("\n"), ()));
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Tab if !modifiers.contains(KeyModifiers::CONTROL) => {
                if unavailable {
                    self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    return true;
                }
                self.apply_notepad(pane, |doc| (doc.insert_text("\t"), ()));
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Backspace => {
                if unavailable {
                    self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    return true;
                }
                self.apply_notepad(pane, |doc| (doc.delete_backward(), ()));
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Delete => {
                if unavailable {
                    self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
                    return true;
                }
                self.apply_notepad(pane, |doc| (doc.delete_forward(), ()));
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Left if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.apply_notepad(pane, |doc| {
                    doc.move_left(shift);
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Right if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.apply_notepad(pane, |doc| {
                    doc.move_right(shift);
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Up if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.apply_notepad(pane, |doc| {
                    doc.move_vertical_cached(width, -1, shift);
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::Down if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.apply_notepad(pane, |doc| {
                    doc.move_vertical_cached(width, 1, shift);
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::PageUp if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.apply_notepad(pane, |doc| {
                    doc.move_vertical_cached(width, -(height as isize), shift);
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            KeyCode::PageDown if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.apply_notepad(pane, |doc| {
                    doc.move_vertical_cached(width, height as isize, shift);
                    (false, ())
                });
                self.ensure_notepad_cursor_visible(pane, viewport_h);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn handle_notepad_paste(&mut self, text: &str) {
        let pane = self.win.layout.focus();
        if self
            .active_notepad_ref(pane)
            .is_some_and(NotepadDoc::is_unavailable)
        {
            self.feedback = Some(notes::NOTE_UNAVAILABLE_FEEDBACK.into());
            return;
        }
        let edited = self.apply_notepad(pane, |doc| (doc.insert_text(text), ()));
        if let Some(()) = edited {
            self.ensure_notepad_cursor_visible(pane, 10);
        }
    }

    pub(crate) fn notepad_mouse_down(
        &mut self,
        pane: crate::bsp::PaneId,
        area: Rect,
        column: u16,
        row: u16,
        shift: bool,
    ) {
        let width = usize::from(area.width.max(1));
        let x = usize::from(column.saturating_sub(area.x));
        let relative_row = usize::from(row.saturating_sub(area.y));
        self.apply_notepad(pane, |doc| {
            let len = doc.layout_len(width);
            let visual_row = doc.scroll + relative_row;
            let pos = if visual_row >= len {
                doc.text().len()
            } else {
                let line = doc
                    .line_at(width, visual_row)
                    .unwrap_or(VisualLine { start: 0, end: 0 });
                x_to_cursor(doc.text(), line, x)
            };
            if shift {
                if doc.anchor.is_none() {
                    doc.anchor = Some(doc.cursor);
                }
                doc.cursor = pos;
            } else {
                doc.cursor = pos;
                doc.anchor = Some(pos);
            }
            doc.preferred_col = None;
            (false, ())
        });
    }

    pub(crate) fn notepad_mouse_drag(
        &mut self,
        pane: crate::bsp::PaneId,
        area: Rect,
        column: u16,
        row: u16,
    ) {
        let width = usize::from(area.width.max(1));
        let height = usize::from(area.height.max(1));
        let x = usize::from(column.saturating_sub(area.x));
        let relative_row = usize::from(row.saturating_sub(area.y)).min(height.saturating_sub(1));
        self.apply_notepad(pane, |doc| {
            let len = doc.layout_len(width);
            let visual_row = (doc.scroll + relative_row).min(len.saturating_sub(1));
            let line = doc
                .line_at(width, visual_row)
                .unwrap_or(VisualLine { start: 0, end: 0 });
            let pos = x_to_cursor(doc.text(), line, x);
            if doc.anchor.is_none() {
                doc.anchor = Some(doc.cursor);
            }
            doc.cursor = pos;
            doc.preferred_col = None;
            (false, ())
        });
    }

    pub(crate) fn set_notepad_scroll(&mut self, pane: crate::bsp::PaneId, scroll: usize) {
        let (width, height) = self.notepad_geometry(pane, 10);
        self.apply_notepad(pane, |doc| {
            doc.scroll = scroll;
            doc.clamp_scroll_for_width(width, height);
            (false, ())
        });
    }

    pub(crate) fn scroll_notepad(
        &mut self,
        pane: crate::bsp::PaneId,
        rows: isize,
        fallback_height: u16,
    ) {
        let (width, height) = self.notepad_geometry(pane, fallback_height);
        self.apply_notepad(pane, |doc| {
            doc.scroll_by(width, height, rows);
            (false, ())
        });
    }

    fn active_notepad_selected_text(&self, pane: crate::bsp::PaneId) -> Option<String> {
        match self.kind_in(pane) {
            pane::Kind::Notepad => self
                .effective_tab_id(pane)
                .and_then(|tab| self.win.notepads.get(&tab))
                .and_then(NotepadDoc::selected_text),
            pane::Kind::Empty => self
                .win
                .empty_notepads
                .get(&pane)
                .and_then(NotepadDoc::selected_text),
            _ => None,
        }
    }

    pub(crate) fn active_notepad_for_draw(
        &mut self,
        pane: crate::bsp::PaneId,
    ) -> Option<&mut NotepadDoc> {
        match self.kind_in(pane) {
            pane::Kind::Notepad => {
                let tab_id = self.effective_tab_id(pane)?;
                if self.win.tab_strip(pane)?.tab(tab_id)?.kind() != TabKind::Notepad {
                    return None;
                }
                self.win.notepads.entry(tab_id).or_default();
                self.win.notepads.get_mut(&tab_id)
            }
            pane::Kind::Empty => {
                self.win.empty_notepads.entry(pane).or_default();
                self.win.empty_notepads.get_mut(&pane)
            }
            _ => None,
        }
    }

    fn notepad_text_in(&self, pane: crate::bsp::PaneId) -> Option<String> {
        match self.kind_in(pane) {
            pane::Kind::Notepad => self
                .effective_tab_id(pane)
                .and_then(|tab| self.win.notepads.get(&tab))
                .map(|doc| doc.text().to_owned()),
            pane::Kind::Empty => Some(
                self.win
                    .empty_notepads
                    .get(&pane)
                    .map_or_else(String::new, |doc| doc.text().to_owned()),
            ),
            _ => None,
        }
    }

    pub fn focused_notepad_text(&self) -> Option<String> {
        self.notepad_text_in(self.win.layout.focus())
    }

    pub fn focused_notepad_selected_text(&self) -> Option<String> {
        self.active_notepad_selected_text(self.win.layout.focus())
    }

    pub(crate) fn notepad_tab_dirty(&self, tab: TabId) -> bool {
        self.win
            .notepads
            .get(&tab)
            .is_some_and(NotepadDoc::has_unsaved_content)
    }

    pub(crate) fn pane_has_unsaved_notepad(&self, pane: crate::bsp::PaneId) -> bool {
        self.win.tab_strip(pane).is_some_and(|strip| {
            strip.tabs().iter().any(|tab| {
                tab.kind() == TabKind::Notepad && self.notepad_tab_dirty(tab.id())
            })
        })
    }

    pub(crate) fn unsaved_notepad_count(&self) -> usize {
        self.win
            .notepads
            .values()
            .filter(|doc| doc.has_unsaved_content())
            .count()
    }

    pub(crate) fn cancel_pending_discard(&mut self) {
        self.pending_discard = None;
    }

    pub(crate) fn accept_pending_discard(&mut self) {
        let Some(action) = self.pending_discard.take() else {
            return;
        };
        match action {
            PendingDiscard::CloseTab { pane, tab } => {
                if let Some(tab) = self.win.tab_strip(pane).and_then(|strip| strip.tab(tab)) {
                    self.close_tab_confirmed(pane, tab);
                }
            }
            PendingDiscard::ClosePane { pane } => {
                self.close_pane_confirmed(pane);
            }
        }
    }
}
