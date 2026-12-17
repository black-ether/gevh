//! Narrow terminal emulation boundary for `PtyTab`.
//!
//! The PTY reader owns an `Emulator` under a mutex. This boundary accepts raw
//! terminal bytes, returns emulator-generated PTY replies, resizes and scrolls,
//! and exposes normalized screen cells, cursor state and input modes. Backend
//! types and implementation details stay in the private backend modules.

use ratatui::style::Color;

#[cfg(feature = "alacritty")]
mod alacritty;
#[cfg(feature = "vt100")]
#[cfg_attr(feature = "alacritty", allow(dead_code))]
mod vt100;

#[cfg(feature = "alacritty")]
use alacritty::Engine as Backend;
#[cfg(all(not(feature = "alacritty"), feature = "vt100"))]
use vt100::Engine as Backend;
#[cfg(not(any(feature = "alacritty", feature = "vt100")))]
compile_error!("enable either the default `alacritty` feature or the `vt100` fallback feature");

#[cfg(test)]
mod tests;

pub(crate) const SCROLLBACK: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MouseTracking {
    #[default]
    None,
    Press,
    PressRelease,
    ButtonMotion,
    AnyMotion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MouseEncoding {
    #[default]
    Default,
    Utf8,
    Sgr,
}

/// Input-relevant emulator modes read under the emulator lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputModes {
    pub tracking: MouseTracking,
    pub encoding: MouseEncoding,
    pub alternate: bool,
    pub alternate_scroll: bool,
    pub cursor: bool,
    pub keypad: bool,
    pub paste: bool,
}

pub(crate) struct Emulator {
    backend: Backend,
}

impl Emulator {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            backend: Backend::with_history(rows, cols, SCROLLBACK),
        }
    }

    #[cfg(test)]
    pub fn with_history(rows: u16, cols: u16, history: usize) -> Self {
        Self {
            backend: Backend::with_history(rows, cols, history),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.backend.feed(bytes);
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        self.backend.take_replies()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.backend.resize(cols, rows);
    }

    pub fn scroll_to(&mut self, offset: u16) {
        self.backend.scroll_to(offset);
    }

    pub fn scroll(&mut self, rows: isize) {
        self.backend.scroll(rows);
    }

    pub fn modes(&self) -> InputModes {
        self.backend.modes()
    }

    /// Whether this backend tracks terminal selections in grid/scrollback
    /// coordinates instead of rendered screen cells.
    pub const fn supports_scrollback_selection() -> bool {
        cfg!(feature = "alacritty")
    }

    pub fn begin_selection(&mut self, row: u16, col: u16) {
        self.backend.begin_selection(row, col);
    }

    pub fn extend_selection(&mut self, row: u16, col: u16) {
        self.backend.extend_selection(row, col);
    }

    pub fn finish_selection(&mut self) -> bool {
        self.backend.finish_selection()
    }

    pub fn clear_selection(&mut self) {
        self.backend.clear_selection();
    }

    pub fn has_selection_state(&self) -> bool {
        self.backend.has_selection_state()
    }

    pub fn selection_text(&self) -> Option<String> {
        self.backend.selection_text()
    }

    pub fn snapshot(&self) -> ScreenSnapshot {
        self.backend.snapshot()
    }
}

#[derive(Default)]
pub struct ScreenSnapshot {
    pub lines: Vec<Vec<Cell>>,
    pub cursor: Option<(u16, u16)>,
    pub scrollback: u16,
    pub history: u16,
}

/// One screen cell, already resolved to a ratatui colour.
#[derive(Clone, Debug)]
pub struct Cell {
    pub text: String,
    pub fg: Color,
    pub bg: Option<Color>,
    pub modifiers: ratatui::style::Modifier,
    pub wide: bool,
    pub wide_cont: bool,
    pub selected: bool,
}

impl Cell {
    #[allow(dead_code)]
    pub(super) fn blank() -> Self {
        Self {
            text: " ".to_string(),
            fg: Color::Reset,
            bg: None,
            modifiers: ratatui::style::Modifier::empty(),
            wide: false,
            wide_cont: false,
            selected: false,
        }
    }
}

pub(super) fn indexed_color(index: u8) -> Color {
    use Color as R;
    match index {
        0 => R::Black,
        1 => R::Red,
        2 => R::Green,
        3 => R::Yellow,
        4 => R::Blue,
        5 => R::Magenta,
        6 => R::Cyan,
        7 => R::Gray,
        8 => R::DarkGray,
        9 => R::LightRed,
        10 => R::LightGreen,
        11 => R::LightYellow,
        12 => R::LightBlue,
        13 => R::LightMagenta,
        14 => R::LightCyan,
        15 => R::White,
        n => R::Indexed(n),
    }
}
