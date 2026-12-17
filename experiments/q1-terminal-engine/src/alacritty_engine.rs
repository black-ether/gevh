//! Isolated alacritty_terminal integration used only by the experiment.

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

use crate::{CellSnap, ModesSnap, RowSnap, ScreenSnap};

const SCROLLBACK: usize = 2000;

#[derive(Clone, Default)]
pub struct Listener {
    replies: Arc<Mutex<Vec<u8>>>,
    events: Arc<Mutex<Vec<String>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                if let Ok(mut replies) = self.replies.lock() {
                    replies.extend_from_slice(text.as_bytes());
                }
            }
            other => {
                if let Ok(mut events) = self.events.lock() {
                    events.push(format!("{other:?}"));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Size {
    pub rows: usize,
    pub cols: usize,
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

pub struct AlacrittyEngine {
    term: Term<Listener>,
    parser: Processor,
    replies: Arc<Mutex<Vec<u8>>>,
    events: Arc<Mutex<Vec<String>>>,
    pub cols: usize,
    pub rows: usize,
}

impl AlacrittyEngine {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self::with_history(rows, cols, SCROLLBACK)
    }

    pub fn with_history(rows: u16, cols: u16, history: usize) -> Self {
        let rows = rows.max(1);
        let cols = cols.max(2);
        let size = Size {
            rows: rows as usize,
            cols: cols as usize,
        };
        let listener = Listener::default();
        let replies = Arc::clone(&listener.replies);
        let events = Arc::clone(&listener.events);
        let mut config = Config::default();
        config.scrolling_history = history;
        let term = Term::new(config, &size, listener);
        Self {
            term,
            parser: Processor::new(),
            replies,
            events,
            cols: cols as usize,
            rows: rows as usize,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(2) as usize;
        let rows = rows.max(1) as usize;
        self.term.resize(Size { rows, cols });
        self.cols = cols;
        self.rows = rows;
    }

    pub fn shared_replies(&self) -> Arc<Mutex<Vec<u8>>> {
        Arc::clone(&self.replies)
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        self.replies
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default()
    }

    pub fn take_events(&mut self) -> Vec<String> {
        self.events
            .lock()
            .map(|mut e| std::mem::take(&mut *e))
            .unwrap_or_default()
    }

    pub fn history_size(&self) -> usize {
        self.term.history_size()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn scroll_display(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_to_offset(&mut self, offset: usize) {
        let current = self.display_offset() as i32;
        let delta = offset as i32 - current;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    pub fn modes(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn select_simple(&mut self, start: Point, end: Point) {
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
    }

    pub fn begin_selection(&mut self, start: Point) {
        self.term.selection = Some(Selection::new(SelectionType::Simple, start, Side::Left));
    }

    pub fn update_selection(&mut self, end: Point) {
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(end, Side::Right);
        }
    }

    pub fn viewport_point(&self, row: usize, col: usize) -> Point {
        Point::new(Line(row as i32 - self.display_offset() as i32), Column(col))
    }

    pub fn term(&self) -> &Term<Listener> {
        &self.term
    }

    pub fn select_matches(&mut self, needle: &str) {
        if let Some((line, col)) = self.find_absolute(needle) {
            let start = Point::new(Line(line), Column(col));
            let end = Point::new(
                Line(line),
                Column(col + needle.chars().count().saturating_sub(1)),
            );
            self.select_simple(start, end);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    pub fn has_selection(&self) -> bool {
        self.term.selection.is_some()
    }

    pub fn selection_to_string(&self) -> Option<String> {
        self.term.selection_to_string()
    }

    /// Find text on any retained grid line, returning its absolute grid line
    /// (`0` is the top live viewport line, negative lines are scrollback) and
    /// starting column.
    pub fn find_absolute(&self, needle: &str) -> Option<(i32, usize)> {
        let history = self.term.history_size() as i32;
        let rows = self.term.screen_lines() as i32;
        for line in -history..rows {
            let text = row_text(&self.term.grid()[Line(line)], self.cols);
            if let Some(byte) = text.find(needle) {
                let col = text[..byte].chars().count();
                return Some((line, col));
            }
        }
        None
    }

    pub fn line_text(&self, line: i32) -> String {
        row_text(&self.term.grid()[Line(line)], self.cols)
    }

    /// Complete retained timeline (oldest history first, then the live
    /// viewport), independent of the current display scroll offset.
    pub fn timeline(&self) -> Vec<RowSnap> {
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let mut timeline = Vec::with_capacity(history_size + self.rows);
        for line in -(history_size as i32)..self.rows as i32 {
            timeline.push(capture_row(&grid[Line(line)], self.cols));
        }
        timeline
    }

    pub fn timeline_texts(&self) -> Vec<String> {
        self.timeline().iter().map(RowSnap::trimmed_text).collect()
    }

    pub fn snapshot(&self) -> ScreenSnap {
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let display_offset = grid.display_offset();
        let cols = self.cols;
        let rows = self.rows;
        let mut history = Vec::with_capacity(history_size);
        for line in -(history_size as i32)..0 {
            history.push(capture_row(&grid[Line(line)], cols));
        }
        let mut visible = Vec::with_capacity(rows);
        for r in 0..rows {
            let line = Line(r as i32 - display_offset as i32);
            visible.push(capture_row(&grid[line], cols));
        }
        let mode = *self.term.mode();
        let cursor_visible = display_offset == 0 && mode.contains(TermMode::SHOW_CURSOR);
        let cursor = cursor_visible.then(|| {
            let point = grid.cursor.point;
            (
                point.column.0.min(cols.saturating_sub(1)) as u16,
                point.line.0.clamp(0, rows.saturating_sub(1) as i32) as u16,
            )
        });
        ScreenSnap {
            history,
            rows: visible,
            cursor,
            scroll_offset: display_offset,
            modes: modes(mode),
        }
    }
}

fn row_text(row: &alacritty_terminal::grid::Row<Cell>, cols: usize) -> String {
    let mut out = String::new();
    for col in 0..cols {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        out.push(cell.c);
        if let Some(zw) = cell.zerowidth() {
            for c in zw {
                out.push(*c);
            }
        }
    }
    out.trim_end().to_owned()
}

fn capture_row(row: &alacritty_terminal::grid::Row<Cell>, cols: usize) -> RowSnap {
    let mut cells = Vec::with_capacity(cols);
    let mut wrapped = false;
    for col in 0..cols {
        let cell = &row[Column(col)];
        if cell.flags.contains(Flags::WRAPLINE) {
            wrapped = true;
        }
        let spacer = cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let mut symbol = String::new();
        symbol.push(cell.c);
        if let Some(zw) = cell.zerowidth() {
            for c in zw {
                symbol.push(*c);
            }
        }
        if spacer {
            symbol = " ".to_owned();
        }
        cells.push(CellSnap {
            symbol,
            fg: color(cell.fg),
            bg: color(cell.bg),
            bold: cell.flags.contains(Flags::BOLD),
            dim: cell.flags.contains(Flags::DIM),
            italic: cell.flags.contains(Flags::ITALIC),
            underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
            inverse: cell.flags.contains(Flags::INVERSE),
            wide: cell.flags.contains(Flags::WIDE_CHAR),
            wide_cont: spacer,
        });
    }
    RowSnap { cells, wrapped }
}

fn color(c: Color) -> String {
    match c {
        Color::Named(named) => match named {
            NamedColor::Foreground | NamedColor::Background => "default".to_owned(),
            NamedColor::Black => "idx:0".to_owned(),
            NamedColor::Red => "idx:1".to_owned(),
            NamedColor::Green => "idx:2".to_owned(),
            NamedColor::Yellow => "idx:3".to_owned(),
            NamedColor::Blue => "idx:4".to_owned(),
            NamedColor::Magenta => "idx:5".to_owned(),
            NamedColor::Cyan => "idx:6".to_owned(),
            NamedColor::White => "idx:7".to_owned(),
            NamedColor::BrightBlack => "idx:8".to_owned(),
            NamedColor::BrightRed => "idx:9".to_owned(),
            NamedColor::BrightGreen => "idx:10".to_owned(),
            NamedColor::BrightYellow => "idx:11".to_owned(),
            NamedColor::BrightBlue => "idx:12".to_owned(),
            NamedColor::BrightMagenta => "idx:13".to_owned(),
            NamedColor::BrightCyan => "idx:14".to_owned(),
            NamedColor::BrightWhite => "idx:15".to_owned(),
            other => format!("named:{}", other as usize),
        },
        Color::Indexed(i) => format!("idx:{i}"),
        Color::Spec(rgb) => format!("rgb:{},{},{}", rgb.r, rgb.g, rgb.b),
    }
}

fn modes(mode: TermMode) -> ModesSnap {
    let tracking = if mode.contains(TermMode::MOUSE_MOTION) {
        "any_motion"
    } else if mode.contains(TermMode::MOUSE_DRAG) {
        "button_motion"
    } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
        "press_release"
    } else {
        "none"
    };
    let encoding = if mode.contains(TermMode::SGR_MOUSE) {
        "sgr"
    } else if mode.contains(TermMode::UTF8_MOUSE) {
        "utf8"
    } else {
        "default"
    };
    ModesSnap {
        alternate_screen: mode.contains(TermMode::ALT_SCREEN),
        app_cursor: mode.contains(TermMode::APP_CURSOR),
        app_keypad: mode.contains(TermMode::APP_KEYPAD),
        bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
        alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
        focus_reporting: mode.contains(TermMode::FOCUS_IN_OUT),
        hide_cursor: !mode.contains(TermMode::SHOW_CURSOR),
        mouse_tracking: tracking.to_owned(),
        mouse_encoding: encoding.to_owned(),
        kitty_keyboard: mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL),
    }
}
