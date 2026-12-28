//! Default Alacritty backend behind the emulator boundary.
//!
//! Compatibility handling lives in a `Handler` wrapper around `Term`, so raw
//! bytes are never rewritten before parsing. The wrapper maps the legacy X10
//! mouse mode 9 and alternate-screen mode 47 that vte 0.15 does not expose,
//! and the engine clears alacritty's default alternate-scroll mode so mode
//! 1007 remains explicitly opt-in.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::{Cell as AlacrittyCell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::cursor_icon::CursorIcon;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, Color, CursorShape, CursorStyle, Handler, Hyperlink,
    KeyboardModes, KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, NamedColor,
    NamedPrivateMode, PrivateMode, Processor, Rgb, ScpCharPath, ScpUpdateMode, StandardCharset,
    TabulationClearMode,
};
use ratatui::style::{Color as R, Modifier};

use super::{
    indexed_color, Cell, InputModes, MouseEncoding, MouseTracking, ScreenSnapshot, ScreenText,
    ScreenTextRow, TextCaptureError, TextCursor, TextDimensions,
};

#[derive(Clone, Default)]
struct Listener {
    replies: Arc<Mutex<Vec<u8>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            if let Ok(mut replies) = self.replies.lock() {
                replies.extend_from_slice(text.as_bytes());
            }
        }
    }
}

struct CompatTerm {
    inner: Term<Listener>,
    /// Mode 9 is press-only X10 tracking. Alacritty's `TermMode` can represent
    /// 1000 press/release but not press-only, so keep that distinction here.
    x10_mouse: bool,
}

impl Deref for CompatTerm {
    type Target = Term<Listener>;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for CompatTerm {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

macro_rules! delegate {
    ($(fn $name:ident($($arg:ident: $ty:ty),*);)*) => {
        $(
            fn $name(&mut self, $($arg: $ty),*) {
                Handler::$name(&mut self.inner, $($arg),*);
            }
        )*
    };
}

impl Handler for CompatTerm {
    delegate! {
        fn set_title(title: Option<String>);
        fn set_cursor_style(style: Option<CursorStyle>);
        fn set_cursor_shape(shape: CursorShape);
        fn input(c: char);
        fn goto(line: i32, col: usize);
        fn goto_line(line: i32);
        fn goto_col(col: usize);
        fn insert_blank(count: usize);
        fn move_up(rows: usize);
        fn move_down(rows: usize);
        fn identify_terminal(intermediate: Option<char>);
        fn device_status(arg: usize);
        fn move_forward(col: usize);
        fn move_backward(col: usize);
        fn move_down_and_cr(row: usize);
        fn move_up_and_cr(row: usize);
        fn put_tab(count: u16);
        fn backspace();
        fn carriage_return();
        fn linefeed();
        fn bell();
        fn substitute();
        fn newline();
        fn set_horizontal_tabstop();
        fn scroll_up(rows: usize);
        fn scroll_down(rows: usize);
        fn insert_blank_lines(count: usize);
        fn delete_lines(count: usize);
        fn erase_chars(count: usize);
        fn delete_chars(count: usize);
        fn move_backward_tabs(count: u16);
        fn move_forward_tabs(count: u16);
        fn save_cursor_position();
        fn restore_cursor_position();
        fn clear_line(mode: LineClearMode);
        fn clear_screen(mode: ClearMode);
        fn clear_tabs(mode: TabulationClearMode);
        fn set_tabs(interval: u16);
        fn reverse_index();
        fn terminal_attribute(attr: Attr);
        fn set_mode(mode: Mode);
        fn unset_mode(mode: Mode);
        fn report_mode(mode: Mode);
        fn report_private_mode(mode: PrivateMode);
        fn set_scrolling_region(top: usize, bottom: Option<usize>);
        fn set_keypad_application_mode();
        fn unset_keypad_application_mode();
        fn set_active_charset(index: CharsetIndex);
        fn configure_charset(index: CharsetIndex, charset: StandardCharset);
        fn set_color(index: usize, color: Rgb);
        fn dynamic_color_sequence(resource: String, index: usize, terminator: &str);
        fn reset_color(index: usize);
        fn clipboard_store(clipboard: u8, base64: &[u8]);
        fn clipboard_load(clipboard: u8, terminator: &str);
        fn decaln();
        fn push_title();
        fn pop_title();
        fn text_area_size_pixels();
        fn text_area_size_chars();
        fn set_hyperlink(hyperlink: Option<Hyperlink>);
        fn set_mouse_cursor_icon(icon: CursorIcon);
        fn report_keyboard_mode();
        fn push_keyboard_mode(mode: KeyboardModes);
        fn pop_keyboard_modes(to_pop: u16);
        fn set_keyboard_mode(mode: KeyboardModes, behavior: KeyboardModesApplyBehavior);
        fn set_modify_other_keys(mode: ModifyOtherKeys);
        fn report_modify_other_keys();
        fn set_scp(char_path: ScpCharPath, update_mode: ScpUpdateMode);
    }

    fn reset_state(&mut self) {
        self.x10_mouse = false;
        self.inner.reset_state();
    }

    fn set_private_mode(&mut self, mode: PrivateMode) {
        match mode {
            PrivateMode::Unknown(9) => {
                self.x10_mouse = true;
                self.inner
                    .set_private_mode(NamedPrivateMode::ReportMouseClicks.into());
            }
            PrivateMode::Unknown(47) => {
                if !self.inner.mode().contains(TermMode::ALT_SCREEN) {
                    self.inner.swap_alt();
                }
            }
            PrivateMode::Named(
                NamedPrivateMode::ReportMouseClicks
                | NamedPrivateMode::ReportCellMouseMotion
                | NamedPrivateMode::ReportAllMouseMotion,
            ) => {
                self.x10_mouse = false;
                self.inner.set_private_mode(mode);
            }
            other => self.inner.set_private_mode(other),
        }
    }

    fn unset_private_mode(&mut self, mode: PrivateMode) {
        match mode {
            PrivateMode::Unknown(9) => {
                if self.x10_mouse {
                    self.x10_mouse = false;
                    self.inner
                        .unset_private_mode(NamedPrivateMode::ReportMouseClicks.into());
                }
            }
            PrivateMode::Unknown(47) => {
                if self.inner.mode().contains(TermMode::ALT_SCREEN) {
                    self.inner.swap_alt();
                }
            }
            PrivateMode::Named(
                NamedPrivateMode::ReportMouseClicks
                | NamedPrivateMode::ReportCellMouseMotion
                | NamedPrivateMode::ReportAllMouseMotion,
            ) => {
                self.x10_mouse = false;
                self.inner.unset_private_mode(mode);
            }
            other => self.inner.unset_private_mode(other),
        }
    }
}

#[derive(Clone, Copy)]
struct Size {
    rows: usize,
    cols: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub(super) struct Engine {
    term: CompatTerm,
    parser: Processor,
    replies: Arc<Mutex<Vec<u8>>>,
    cols: usize,
    rows: usize,
    selection_active: bool,
    selection_anchor_is_start: bool,
}

impl Engine {
    pub fn with_history(rows: u16, cols: u16, history: usize) -> Self {
        let rows = rows.max(1);
        let cols = cols.max(2);
        let size = Size {
            rows: rows as usize,
            cols: cols as usize,
        };
        let listener = Listener::default();
        let replies = Arc::clone(&listener.replies);
        let config = Config {
            scrolling_history: history,
            kitty_keyboard: false,
            // gevh never performs clipboard operations from emulator sequences.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let mut inner = Term::new(config, &size, listener);
        // gevh enables alternate scrolling only through an explicit mode 1007.
        Handler::unset_private_mode(&mut inner, NamedPrivateMode::AlternateScroll.into());
        Self {
            term: CompatTerm {
                inner,
                x10_mouse: false,
            },
            parser: Processor::new(),
            replies,
            cols: cols as usize,
            rows: rows as usize,
            selection_active: false,
            selection_anchor_is_start: true,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.sync_selection_after_change();
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        self.replies
            .lock()
            .map(|mut replies| std::mem::take(&mut *replies))
            .unwrap_or_default()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(2) as usize;
        let rows = rows.max(1) as usize;
        self.term.resize(Size { rows, cols });
        self.cols = cols;
        self.rows = rows;
        self.sync_selection_after_change();
    }

    pub fn scroll_to(&mut self, offset: u16) {
        let current = self.term.grid().display_offset() as i32;
        let delta = i32::from(offset) - current;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    pub fn scroll(&mut self, rows: isize) {
        let delta = i32::try_from(rows).unwrap_or(if rows < 0 { i32::MIN } else { i32::MAX });
        self.term.scroll_display(Scroll::Delta(delta));
    }

    fn viewport_point(&self, row: u16, col: u16) -> Point {
        let row = usize::from(row).min(self.rows.saturating_sub(1));
        let col = usize::from(col).min(self.cols.saturating_sub(1));
        let display_offset = self.term.grid().display_offset() as i32;
        Point::new(Line(row as i32 - display_offset), Column(col))
    }

    fn sync_selection_after_change(&mut self) {
        if self.term.selection.is_none() {
            self.selection_active = false;
            self.selection_anchor_is_start = true;
        } else if self
            .term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&self.term))
            .is_none()
        {
            self.clear_selection();
        }
    }

    pub fn begin_selection(&mut self, row: u16, col: u16) {
        let point = self.viewport_point(row, col);
        let mut selection = Selection::new(SelectionType::Simple, point, Side::Left);
        selection.update(point, Side::Right);
        self.term.selection = Some(selection);
        self.selection_active = false;
        self.selection_anchor_is_start = true;
    }

    pub fn extend_selection(&mut self, row: u16, col: u16) {
        let point = self.viewport_point(row, col);
        let Some(range) = self
            .term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&self.term))
        else {
            self.clear_selection();
            return;
        };
        let anchor = if self.selection_active && !self.selection_anchor_is_start {
            range.end
        } else {
            range.start
        };
        if point == anchor {
            let mut selection = Selection::new(SelectionType::Simple, anchor, Side::Left);
            selection.update(anchor, Side::Right);
            self.term.selection = Some(selection);
            self.selection_active = false;
            self.selection_anchor_is_start = true;
        } else {
            let (start, end, anchor_is_start) = if anchor < point {
                (anchor, point, true)
            } else {
                (point, anchor, false)
            };
            let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
            selection.update(end, Side::Right);
            self.term.selection = Some(selection);
            self.selection_active = true;
            self.selection_anchor_is_start = anchor_is_start;
        }
    }

    pub fn finish_selection(&mut self) -> bool {
        if !self.selection_active || self.term.selection.is_none() {
            self.clear_selection();
            return false;
        }
        let active = self
            .term
            .selection_to_string()
            .is_some_and(|text| !text.is_empty());
        if !active {
            self.clear_selection();
        }
        active
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
        self.selection_active = false;
        self.selection_anchor_is_start = true;
    }

    pub fn has_selection_state(&self) -> bool {
        self.term.selection.is_some()
    }

    pub fn selection_text(&self) -> Option<String> {
        if !self.selection_active || self.term.selection.is_none() {
            return None;
        }
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    pub fn modes(&self) -> InputModes {
        let mode = *self.term.mode();
        let tracking = if self.term.x10_mouse {
            MouseTracking::Press
        } else if mode.contains(TermMode::MOUSE_MOTION) {
            MouseTracking::AnyMotion
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            MouseTracking::ButtonMotion
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            MouseTracking::PressRelease
        } else {
            MouseTracking::None
        };
        let encoding = if mode.contains(TermMode::SGR_MOUSE) {
            MouseEncoding::Sgr
        } else if mode.contains(TermMode::UTF8_MOUSE) {
            MouseEncoding::Utf8
        } else {
            MouseEncoding::Default
        };
        InputModes {
            tracking,
            encoding,
            alternate: mode.contains(TermMode::ALT_SCREEN),
            alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
            cursor: mode.contains(TermMode::APP_CURSOR),
            keypad: mode.contains(TermMode::APP_KEYPAD),
            paste: mode.contains(TermMode::BRACKETED_PASTE),
        }
    }

    pub fn snapshot(&self) -> ScreenSnapshot {
        let selection_range = if self.selection_active {
            self.term
                .selection
                .as_ref()
                .and_then(|selection| selection.to_range(&self.term))
        } else {
            None
        };
        self.snapshot_at(
            self.term.grid().display_offset(),
            selection_range,
            |cell, spacer| {
                let mut text = String::new();
                if spacer {
                    text.push(' ');
                } else {
                    text.push(cell.c);
                    text.extend(cell.zerowidth().unwrap_or_default());
                }
                Some(text)
            },
        )
        .expect("unbounded viewport cell conversion")
    }

    pub fn live_snapshot(&self, max_cells: usize, max_text_bytes: usize) -> Option<ScreenSnapshot> {
        if self.cols.saturating_mul(self.rows) > max_cells {
            return None;
        }
        let mut used_bytes = 0;
        self.snapshot_at(0, None, |cell, spacer| {
            let mut text = String::new();
            let (primary, combining) = if spacer {
                (' ', &[][..])
            } else {
                (cell.c, cell.zerowidth().unwrap_or_default())
            };
            push_capture_cell(
                &mut text,
                &mut used_bytes,
                primary,
                combining,
                max_text_bytes,
            )
            .ok()?;
            Some(text)
        })
    }

    fn snapshot_at(
        &self,
        display_offset: usize,
        selection: Option<SelectionRange>,
        mut text_for: impl FnMut(&AlacrittyCell, bool) -> Option<String>,
    ) -> Option<ScreenSnapshot> {
        let grid = self.term.grid();
        let cols = self.cols;
        let rows = self.rows;
        let mode = *self.term.mode();
        let mut lines = Vec::with_capacity(rows);
        for r in 0..rows {
            let line = Line(r as i32 - display_offset as i32);
            lines.push(capture_row(
                &grid[line],
                cols,
                line,
                selection,
                &mut text_for,
            )?);
        }
        let cursor = (display_offset == 0 && mode.contains(TermMode::SHOW_CURSOR)).then(|| {
            let point = grid.cursor.point;
            (
                point.column.0.min(cols.saturating_sub(1)) as u16,
                point.line.0.clamp(0, rows.saturating_sub(1) as i32) as u16,
            )
        });
        Some(ScreenSnapshot {
            lines,
            cursor,
            scrollback: display_offset as u16,
            history: grid.history_size() as u16,
        })
    }

    pub fn capture_text(&self) -> Result<ScreenText, TextCaptureError> {
        self.capture_text_with_limits(
            super::MAX_CAPTURE_COLUMNS,
            super::MAX_CAPTURE_ROWS,
            super::MAX_CAPTURE_CELLS,
            super::MAX_CAPTURE_TEXT_BYTES,
        )
    }

    pub(super) fn capture_text_with_limits(
        &self,
        max_columns: usize,
        max_rows: usize,
        max_cells: usize,
        max_text_bytes: usize,
    ) -> Result<ScreenText, TextCaptureError> {
        let columns = self.cols;
        let rows = self.rows;
        if columns > max_columns || rows > max_rows {
            return Err(TextCaptureError::GeometryLimit {
                columns,
                rows,
                max_columns,
                max_rows,
            });
        }
        let cells = columns
            .checked_mul(rows)
            .ok_or(TextCaptureError::CellLimitExceeded {
                columns,
                rows,
                cells: usize::MAX,
                max_cells,
            })?;
        if cells > max_cells {
            return Err(TextCaptureError::CellLimitExceeded {
                columns,
                rows,
                cells,
                max_cells,
            });
        }
        let Ok(columns_u16) = u16::try_from(columns) else {
            return Err(TextCaptureError::GeometryLimit {
                columns,
                rows,
                max_columns,
                max_rows,
            });
        };
        let Ok(rows_u16) = u16::try_from(rows) else {
            return Err(TextCaptureError::GeometryLimit {
                columns,
                rows,
                max_columns,
                max_rows,
            });
        };

        let grid = self.term.grid();
        let mode = *self.term.mode();
        let mut captured_rows = Vec::with_capacity(rows);
        let mut used_bytes = 0usize;
        for row_index in 0..rows {
            let row = &grid[Line(row_index as i32)];
            let wrapped = row[Column(columns.saturating_sub(1))]
                .flags
                .contains(Flags::WRAPLINE);
            let mut text = String::new();
            let mut pending_spaces = 0usize;
            for col in 0..columns {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let zerowidth = cell.zerowidth();
                let plain_space =
                    cell.c == ' ' && zerowidth.is_none_or(|characters| characters.is_empty());
                if plain_space {
                    pending_spaces = pending_spaces.saturating_add(1);
                    continue;
                }
                push_capture_spaces(&mut text, &mut used_bytes, pending_spaces, max_text_bytes)?;
                pending_spaces = 0;
                push_capture_cell(
                    &mut text,
                    &mut used_bytes,
                    cell.c,
                    zerowidth.unwrap_or(&[]),
                    max_text_bytes,
                )?;
            }
            // Pending spaces at the row end are trailing blank space and are
            // deliberately not appended; physical rows remain in `captured_rows`.
            captured_rows.push(ScreenTextRow { text, wrapped });
        }

        let cursor_column = grid.cursor.point.column.0.min(columns.saturating_sub(1));
        let cursor_row = grid
            .cursor
            .point
            .line
            .0
            .clamp(0, rows.saturating_sub(1) as i32) as usize;
        let cursor = TextCursor {
            column: u16::try_from(cursor_column).unwrap_or(columns_u16.saturating_sub(1)),
            row: u16::try_from(cursor_row).unwrap_or(rows_u16.saturating_sub(1)),
            visible: mode.contains(TermMode::SHOW_CURSOR),
        };
        Ok(ScreenText {
            rows: captured_rows,
            dimensions: TextDimensions {
                columns: columns_u16,
                rows: rows_u16,
            },
            cursor,
            alternate: mode.contains(TermMode::ALT_SCREEN),
        })
    }
}

fn push_capture_spaces(
    text: &mut String,
    used_bytes: &mut usize,
    count: usize,
    limit: usize,
) -> Result<(), TextCaptureError> {
    if count == 0 {
        return Ok(());
    }
    let next = used_bytes
        .checked_add(count)
        .ok_or(TextCaptureError::TextLimitExceeded { limit_bytes: limit })?;
    if next > limit {
        return Err(TextCaptureError::TextLimitExceeded { limit_bytes: limit });
    }
    text.try_reserve(count)
        .map_err(|_| TextCaptureError::AllocationFailed {
            requested_bytes: count,
        })?;
    for _ in 0..count {
        text.push(' ');
    }
    *used_bytes = next;
    Ok(())
}

fn push_capture_cell(
    text: &mut String,
    used_bytes: &mut usize,
    primary: char,
    zerowidth: &[char],
    limit: usize,
) -> Result<(), TextCaptureError> {
    let mut remaining = limit.saturating_sub(*used_bytes);
    let primary_bytes = primary.len_utf8();
    if primary_bytes > remaining {
        return Err(TextCaptureError::TextLimitExceeded { limit_bytes: limit });
    }
    remaining -= primary_bytes;
    let mut cell_bytes = primary_bytes;
    for character in zerowidth {
        let bytes = character.len_utf8();
        if bytes > remaining {
            return Err(TextCaptureError::TextLimitExceeded { limit_bytes: limit });
        }
        remaining -= bytes;
        cell_bytes += bytes;
    }
    text.try_reserve(cell_bytes)
        .map_err(|_| TextCaptureError::AllocationFailed {
            requested_bytes: cell_bytes,
        })?;
    text.push(primary);
    for character in zerowidth {
        text.push(*character);
    }
    *used_bytes += cell_bytes;
    Ok(())
}

fn capture_row(
    row: &alacritty_terminal::grid::Row<AlacrittyCell>,
    cols: usize,
    line: Line,
    selection: Option<SelectionRange>,
    text_for: &mut impl FnMut(&AlacrittyCell, bool) -> Option<String>,
) -> Option<Vec<Cell>> {
    let mut cells = Vec::with_capacity(cols);
    for col in 0..cols {
        let cell = &row[Column(col)];
        let selected = selection.is_some_and(|range| {
            let point = Point::new(line, Column(col));
            range.contains(point)
                || (cell.flags.contains(Flags::WIDE_CHAR)
                    && col + 1 < cols
                    && range.contains(Point::new(line, Column(col + 1))))
        });
        let spacer = cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let text = text_for(cell, spacer)?;
        let mut modifiers = Modifier::empty();
        if cell.flags.contains(Flags::BOLD) {
            modifiers |= Modifier::BOLD;
        }
        if cell.flags.contains(Flags::ITALIC) {
            modifiers |= Modifier::ITALIC;
        }
        if cell.flags.intersects(Flags::ALL_UNDERLINES) {
            modifiers |= Modifier::UNDERLINED;
        }
        if cell.flags.contains(Flags::INVERSE) {
            modifiers |= Modifier::REVERSED;
        }
        cells.push(Cell {
            text,
            fg: conv(cell.fg),
            bg: Some(conv(cell.bg)),
            modifiers,
            wide: cell.flags.contains(Flags::WIDE_CHAR),
            wide_cont: spacer,
            selected,
        });
    }
    Some(cells)
}

fn conv(color: Color) -> R {
    match color {
        Color::Spec(rgb) => R::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(index) => indexed_color(index),
        Color::Named(named) => match named {
            NamedColor::Black | NamedColor::DimBlack => indexed_color(0),
            NamedColor::Red | NamedColor::DimRed => indexed_color(1),
            NamedColor::Green | NamedColor::DimGreen => indexed_color(2),
            NamedColor::Yellow | NamedColor::DimYellow => indexed_color(3),
            NamedColor::Blue | NamedColor::DimBlue => indexed_color(4),
            NamedColor::Magenta | NamedColor::DimMagenta => indexed_color(5),
            NamedColor::Cyan | NamedColor::DimCyan => indexed_color(6),
            NamedColor::White | NamedColor::DimWhite => indexed_color(7),
            NamedColor::BrightBlack => indexed_color(8),
            NamedColor::BrightRed => indexed_color(9),
            NamedColor::BrightGreen => indexed_color(10),
            NamedColor::BrightYellow => indexed_color(11),
            NamedColor::BrightBlue => indexed_color(12),
            NamedColor::BrightMagenta => indexed_color(13),
            NamedColor::BrightCyan => indexed_color(14),
            NamedColor::BrightWhite => indexed_color(15),
            NamedColor::Foreground
            | NamedColor::Background
            | NamedColor::Cursor
            | NamedColor::BrightForeground
            | NamedColor::DimForeground => R::Reset,
        },
    }
}
