//! Optional vt100 fallback backend behind the emulator boundary.

use super::{indexed_color, Cell, InputModes, MouseEncoding, MouseTracking, ScreenSnapshot};
use ratatui::style::{Color as R, Modifier};
use std::io::Write as _;
use vt100::{MouseProtocolEncoding as Encoding, MouseProtocolMode as Tracking, Parser, Screen};

#[derive(Default)]
struct TerminalReplies {
    alternate_scroll: bool,
    bytes: Vec<u8>,
}

impl vt100::Callbacks for TerminalReplies {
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
        // ConPTY sends CSI 6 n and waits for a cursor report before it accepts keyboard input.
        if prefix.is_none() && intermediate.is_none() && params == [&[6][..]] && command == 'n' {
            let (row, col) = screen.cursor_position();
            let (_, cols) = screen.size();
            let col = col.min(cols.get() - 1);
            let _ = write!(self.bytes, "\x1b[{};{}R", row + 1, col + 1);
        }
    }
}

pub(super) struct Engine {
    parser: Parser<TerminalReplies>,
}

impl Engine {
    pub fn with_history(rows: u16, cols: u16, history: usize) -> Self {
        Self {
            parser: Parser::new_with_callbacks(
                nz(rows),
                nz(cols),
                history,
                TerminalReplies::default(),
            ),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.parser.callbacks_mut().bytes)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.parser.set_size(nz(rows), nz(cols));
    }

    pub fn scroll_to(&mut self, offset: u16) {
        self.parser.screen_mut().set_scrollback(usize::from(offset));
    }

    pub fn scroll(&mut self, rows: isize) {
        let screen = self.parser.screen_mut();
        screen.set_scrollback(screen.scrollback().saturating_add_signed(rows));
    }

    pub fn begin_selection(&mut self, _row: u16, _col: u16) {}

    pub fn extend_selection(&mut self, _row: u16, _col: u16) {}

    pub fn finish_selection(&mut self) -> bool {
        false
    }

    pub fn clear_selection(&mut self) {}

    pub fn has_selection_state(&self) -> bool {
        false
    }

    pub fn selection_text(&self) -> Option<String> {
        None
    }

    pub fn modes(&self) -> InputModes {
        let screen = self.parser.screen();
        InputModes {
            tracking: match screen.mouse_protocol_mode() {
                Tracking::None => MouseTracking::None,
                Tracking::Press => MouseTracking::Press,
                Tracking::PressRelease => MouseTracking::PressRelease,
                Tracking::ButtonMotion => MouseTracking::ButtonMotion,
                Tracking::AnyMotion => MouseTracking::AnyMotion,
            },
            encoding: match screen.mouse_protocol_encoding() {
                Encoding::Default => MouseEncoding::Default,
                Encoding::Utf8 => MouseEncoding::Utf8,
                Encoding::Sgr => MouseEncoding::Sgr,
            },
            alternate: screen.alternate_screen(),
            alternate_scroll: self.parser.callbacks().alternate_scroll,
            cursor: screen.application_cursor(),
            keypad: screen.application_keypad(),
            paste: screen.bracketed_paste(),
        }
    }

    pub fn snapshot(&self) -> ScreenSnapshot {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        let mut out = Vec::with_capacity(rows as usize);
        for r in 0..rows {
            let mut line = Vec::with_capacity(cols as usize);
            for c in 0..cols {
                match screen.cell(r, c) {
                    Some(cell) => {
                        let mut text = cell.contents().to_string();
                        if text.is_empty() {
                            text.push(' ');
                        }
                        let mut modifiers = Modifier::empty();
                        if cell.bold() {
                            modifiers |= Modifier::BOLD;
                        }
                        if cell.italic() {
                            modifiers |= Modifier::ITALIC;
                        }
                        if cell.underline() {
                            modifiers |= Modifier::UNDERLINED;
                        }
                        if cell.inverse() {
                            modifiers |= Modifier::REVERSED;
                        }
                        line.push(Cell {
                            text,
                            fg: conv(cell.fgcolor()),
                            bg: Some(conv(cell.bgcolor())),
                            modifiers,
                            wide: cell.is_wide(),
                            wide_cont: cell.is_wide_continuation(),
                            selected: false,
                        });
                    }
                    None => line.push(Cell::blank()),
                }
            }
            out.push(line);
        }
        let cursor = (screen.scrollback() == 0 && !screen.hide_cursor()).then(|| {
            let (row, col) = screen.cursor_position();
            (col.min(cols - 1), row)
        });
        ScreenSnapshot {
            lines: out,
            cursor,
            scrollback: screen.scrollback() as u16,
            history: screen.scrollback_len() as u16,
        }
    }
}

fn conv(c: vt100::Color) -> R {
    match c {
        vt100::Color::Default => R::Reset,
        vt100::Color::Idx(i) => indexed_color(i),
        vt100::Color::Rgb(r, g, b) => R::Rgb(r, g, b),
    }
}

/// vt100 0.18 takes `NonZeroU16` dimensions; rows and cols are already clamped to >= 1.
fn nz(v: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(v.max(1)).expect("clamped to at least 1")
}
