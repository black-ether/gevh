//! Experimental vt100 integration: normalized snapshots and an external
//! scrollback-selection model built only from vt100's public API.

use std::num::NonZeroU16;

use vt100::{MouseProtocolEncoding, MouseProtocolMode, Parser, Screen};

use crate::{CellSnap, ModesSnap, RowSnap, ScreenSnap};

const SCROLLBACK: usize = 2000;

#[derive(Default)]
pub struct VtCallbacks {
    pub replies: Vec<u8>,
    pub alternate_scroll: bool,
    pub primary_evictions: usize,
    pub alternate_evictions: usize,
}

impl vt100::Callbacks for VtCallbacks {
    fn unhandled_csi(
        &mut self,
        screen: &mut Screen,
        prefix: Option<u8>,
        intermediate: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if prefix == Some(b'?')
            && intermediate.is_none()
            && matches!(command, 'h' | 'l')
            && params.contains(&&[1007][..])
        {
            self.alternate_scroll = command == 'h';
        }
        if prefix.is_none() && intermediate.is_none() && params == [&[6][..]] && command == 'n' {
            let (row, col) = screen.cursor_position();
            let (_, cols) = screen.size();
            let col = col.min(cols.get() - 1);
            self.replies
                .extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
        }
    }

    fn on_scroll(&mut self, _contents: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        if alternate_screen {
            self.alternate_evictions += 1;
        } else {
            self.primary_evictions += 1;
        }
    }
}

pub struct Vt100Engine {
    parser: Parser<VtCallbacks>,
    pub cols: u16,
    pub rows: u16,
}

impl Vt100Engine {
    pub fn new(rows: u16, cols: u16, scrollback: usize) -> Self {
        let rows = rows.max(1);
        let cols = cols.max(1);
        Self {
            parser: Parser::new_with_callbacks(
                NonZeroU16::new(rows).unwrap(),
                NonZeroU16::new(cols).unwrap(),
                scrollback,
                VtCallbacks::default(),
            ),
            cols,
            rows,
        }
    }

    pub fn production_like(rows: u16, cols: u16) -> Self {
        Self::new(rows, cols, SCROLLBACK)
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        self.parser.set_size(
            NonZeroU16::new(rows).unwrap(),
            NonZeroU16::new(cols).unwrap(),
        );
        self.cols = cols;
        self.rows = rows;
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.parser.callbacks_mut().replies)
    }

    pub fn take_evictions(&mut self) -> usize {
        std::mem::take(&mut self.parser.callbacks_mut().primary_evictions)
    }

    pub fn take_alternate_evictions(&mut self) -> usize {
        std::mem::take(&mut self.parser.callbacks_mut().alternate_evictions)
    }

    pub fn scroll_to(&mut self, offset: usize) {
        self.parser.screen_mut().set_scrollback(offset);
    }

    pub fn scroll_delta(&mut self, delta: isize) {
        let screen = self.parser.screen_mut();
        let next = screen.scrollback().saturating_add_signed(delta);
        screen.set_scrollback(next);
    }

    pub fn scroll_offset(&self) -> usize {
        self.parser.screen().scrollback()
    }

    pub fn history_len(&self) -> usize {
        self.parser.screen().scrollback_len()
    }

    /// Capture the complete retained timeline by walking every scrollback
    /// offset. This mutates `Screen::scrollback` temporarily and restores it.
    /// There is no public API in vt100 0.18.1 that returns a scrollback row by
    /// absolute index without doing this.
    pub fn snapshot(&mut self) -> ScreenSnap {
        let saved = self.parser.screen().scrollback();
        let history_len = self.parser.screen().scrollback_len();
        let alternate_scroll = self.parser.callbacks().alternate_scroll;
        let rows = self.rows as usize;
        let cols = self.cols as usize;
        let screen = self.parser.screen_mut();
        let mut history = Vec::with_capacity(history_len);
        for i in 0..history_len {
            screen.set_scrollback(history_len - i);
            history.push(capture_row(screen, 0, cols));
        }
        screen.set_scrollback(saved);
        let mut visible = Vec::with_capacity(rows);
        for r in 0..rows {
            visible.push(capture_row(screen, r as u16, cols));
        }
        let hide_cursor = screen.hide_cursor();
        let cursor = (saved == 0 && !hide_cursor).then(|| {
            let (row, col) = screen.cursor_position();
            (col.min(self.cols - 1), row)
        });
        let modes = modes_from(screen, alternate_scroll);
        ScreenSnap {
            history,
            rows: visible,
            cursor,
            scroll_offset: saved,
            modes,
        }
    }

    /// The complete retained timeline irrespective of the user's display
    /// scrollback offset, with the offset restored afterwards.
    pub fn timeline(&mut self) -> Vec<RowSnap> {
        let saved = self.parser.screen().scrollback();
        let history_len = self.parser.screen().scrollback_len();
        let rows = self.rows as usize;
        let cols = self.cols as usize;
        let screen = self.parser.screen_mut();
        let mut timeline = Vec::with_capacity(history_len + rows);
        for i in 0..history_len {
            screen.set_scrollback(history_len - i);
            timeline.push(capture_row(screen, 0, cols));
        }
        screen.set_scrollback(0);
        for r in 0..rows {
            timeline.push(capture_row(screen, r as u16, cols));
        }
        screen.set_scrollback(saved);
        timeline
    }

    pub fn selection_text(&mut self, start: (usize, u16), end: (usize, u16)) -> Option<String> {
        let timeline = self.timeline();
        crate::extract_timeline(&timeline, start, end)
    }
}

fn capture_row(screen: &Screen, row: u16, cols: usize) -> RowSnap {
    let mut cells = Vec::with_capacity(cols);
    for col in 0..cols {
        let cell = screen.cell(row, col as u16);
        cells.push(match cell {
            Some(cell) => {
                let text = cell.contents();
                CellSnap {
                    symbol: if text.is_empty() {
                        " ".to_owned()
                    } else {
                        text.to_owned()
                    },
                    fg: color(cell.fgcolor()),
                    bg: color(cell.bgcolor()),
                    bold: cell.bold(),
                    dim: cell.dim(),
                    italic: cell.italic(),
                    underline: cell.underline(),
                    inverse: cell.inverse(),
                    wide: cell.is_wide(),
                    wide_cont: cell.is_wide_continuation(),
                }
            }
            None => CellSnap::blank(),
        });
    }
    RowSnap {
        cells,
        wrapped: screen.row_wrapped(row),
    }
}

fn color(c: vt100::Color) -> String {
    match c {
        vt100::Color::Default => "default".to_owned(),
        vt100::Color::Idx(i) => format!("idx:{i}"),
        vt100::Color::Rgb(r, g, b) => format!("rgb:{r},{g},{b}"),
    }
}

fn modes_from(screen: &Screen, alternate_scroll: bool) -> ModesSnap {
    ModesSnap {
        alternate_screen: screen.alternate_screen(),
        app_cursor: screen.application_cursor(),
        app_keypad: screen.application_keypad(),
        bracketed_paste: screen.bracketed_paste(),
        alternate_scroll,
        // vt100 has no focus reporting mode accessor; production omits it.
        focus_reporting: false,
        hide_cursor: screen.hide_cursor(),
        mouse_tracking: match screen.mouse_protocol_mode() {
            MouseProtocolMode::None => "none",
            MouseProtocolMode::Press => "press",
            MouseProtocolMode::PressRelease => "press_release",
            MouseProtocolMode::ButtonMotion => "button_motion",
            MouseProtocolMode::AnyMotion => "any_motion",
        }
        .to_owned(),
        mouse_encoding: match screen.mouse_protocol_encoding() {
            MouseProtocolEncoding::Default => "default",
            MouseProtocolEncoding::Utf8 => "utf8",
            MouseProtocolEncoding::Sgr => "sgr",
        }
        .to_owned(),
        kitty_keyboard: false,
    }
}
