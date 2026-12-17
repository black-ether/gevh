//! Alacritty backend behind the emulator boundary.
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
use alacritty_terminal::index::{Column, Line};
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

use super::{indexed_color, Cell, InputModes, MouseEncoding, MouseTracking, ScreenSnapshot};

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
        let mut config = Config::default();
        config.scrolling_history = history;
        config.kitty_keyboard = false;
        // gevh never performs clipboard operations from emulator sequences.
        config.osc52 = Osc52::Disabled;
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
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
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
        let grid = self.term.grid();
        let cols = self.cols;
        let rows = self.rows;
        let display_offset = grid.display_offset();
        let mode = *self.term.mode();
        let mut lines = Vec::with_capacity(rows);
        for r in 0..rows {
            let line = Line(r as i32 - display_offset as i32);
            lines.push(capture_row(&grid[line], cols));
        }
        let cursor = (display_offset == 0 && mode.contains(TermMode::SHOW_CURSOR)).then(|| {
            let point = grid.cursor.point;
            (
                point.column.0.min(cols.saturating_sub(1)) as u16,
                point.line.0.clamp(0, rows.saturating_sub(1) as i32) as u16,
            )
        });
        ScreenSnapshot {
            lines,
            cursor,
            scrollback: display_offset as u16,
            history: grid.history_size() as u16,
        }
    }
}

fn capture_row(row: &alacritty_terminal::grid::Row<AlacrittyCell>, cols: usize) -> Vec<Cell> {
    let mut cells = Vec::with_capacity(cols);
    for col in 0..cols {
        let cell = &row[Column(col)];
        let spacer = cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let mut text = String::new();
        if spacer {
            text.push(' ');
        } else {
            text.push(cell.c);
            if let Some(zerowidth) = cell.zerowidth() {
                for c in zerowidth {
                    text.push(*c);
                }
            }
        }
        if text.is_empty() {
            text.push(' ');
        }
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
        });
    }
    cells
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
