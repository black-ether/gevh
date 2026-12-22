//! Input is negotiated on the reader thread. Never use a rendered frame for modes.
use super::emulator::{InputModes, MouseEncoding as Encoding, MouseTracking as Tracking};
use super::recording::InputOrigin;
use super::PtyTab;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventState, KeyModifiers, MouseButton, MouseEventKind as Mouse,
};

impl InputModes {
    /// Encode one logical paste operation for the child. When the child has
    /// negotiated bracketed paste, the whole payload is framed once; otherwise
    /// it is delivered as raw text. Newlines are never converted to key events.
    fn paste(self, text: &str) -> Vec<u8> {
        if self.paste {
            format!("\x1b[200~{text}\x1b[201~").into_bytes()
        } else {
            text.as_bytes().to_vec()
        }
    }

    // Coordinates supplied by the workspace are zero-based content cells.
    fn mouse(self, event: Mouse, mods: KeyModifiers, x: u16, y: u16) -> Option<Vec<u8>> {
        let button = |b| match b {
            MouseButton::Left => 0u8,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
        };
        if self.tracking == Tracking::None {
            if self.alternate && self.alternate_scroll {
                let code = match event {
                    Mouse::ScrollUp => KeyCode::Up,
                    Mouse::ScrollDown => KeyCode::Down,
                    _ => return None,
                };
                return Some(encode_key(KeyEvent::new(code, KeyModifiers::NONE), self));
            }
            return None;
        }
        let sgr = self.encoding == Encoding::Sgr;
        let release = matches!(event, Mouse::Up(_));
        let mut code = match event {
            Mouse::Down(b) => button(b),
            Mouse::Up(b) if self.tracking != Tracking::Press => {
                if sgr {
                    button(b)
                } else {
                    3
                }
            }
            Mouse::Drag(b)
                if matches!(self.tracking, Tracking::ButtonMotion | Tracking::AnyMotion) =>
            {
                32 + button(b)
            }
            Mouse::Moved if self.tracking == Tracking::AnyMotion => 35,
            Mouse::ScrollUp => 64,
            Mouse::ScrollDown => 65,
            Mouse::ScrollLeft => 66,
            Mouse::ScrollRight => 67,
            _ => return None,
        };
        if self.tracking != Tracking::Press {
            code += 4 * u8::from(mods.contains(KeyModifiers::SHIFT))
                + 8 * u8::from(mods.contains(KeyModifiers::ALT))
                + 16 * u8::from(mods.contains(KeyModifiers::CONTROL));
        }
        let (x, y) = (u32::from(x) + 1, u32::from(y) + 1);
        if sgr {
            let end = if release { 'm' } else { 'M' };
            return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
        }
        let mut out = vec![27, b'[', b'M', 32 + code];
        for cell in [x, y] {
            match self.encoding {
                Encoding::Default if cell <= 223 => out.push((32 + cell) as u8),
                Encoding::Utf8 if cell <= 2015 => out.extend_from_slice(
                    char::from_u32(32 + cell)?
                        .encode_utf8(&mut [0; 4])
                        .as_bytes(),
                ),
                _ => return None,
            }
        }
        Some(out)
    }
}

impl PtyTab {
    fn modes(&self) -> InputModes {
        self.emulator
            .lock()
            .map(|emulator| emulator.modes())
            .unwrap_or_default()
    }
    pub(crate) fn key(&mut self, key: KeyEvent) {
        self.write(InputOrigin::Key, &encode_key(key, self.modes()));
    }
    /// Deliver one complete text payload to this terminal in a single write
    /// and flush. Reusable for future programmatic text delivery.
    pub(crate) fn paste(&mut self, text: &str) {
        self.write(InputOrigin::Paste, &self.modes().paste(text));
    }
    /// Whether the child has negotiated bracketed paste (mode 2004).
    pub(crate) fn bracketed_paste(&self) -> bool {
        self.modes().paste
    }
    pub(crate) fn history_wheel(&mut self, event: Mouse) {
        match event {
            Mouse::ScrollUp => self.scroll_history(3),
            Mouse::ScrollDown => self.scroll_history(-3),
            _ => {}
        }
    }

    /// True if this event belongs to the terminal, including host scrollback.
    pub(crate) fn mouse(&mut self, event: Mouse, mods: KeyModifiers, x: u16, y: u16) -> bool {
        let modes = if self.exit.is_some() {
            InputModes::default()
        } else {
            self.modes()
        };
        if let Some(bytes) =
            modes.mouse(event, mods, x.min(self.size.0 - 1), y.min(self.size.1 - 1))
        {
            // Passive motion can cross a viewport scrolled with the host gutter.
            // Report it without returning the reader to the live prompt.
            if event == Mouse::Moved {
                self.write_bytes(InputOrigin::Mouse, &bytes);
            } else {
                self.write(InputOrigin::Mouse, &bytes);
            }
            return true;
        }
        // Never turn an unrepresentable mouse coordinate into a host wheel action.
        if matches!(event, Mouse::ScrollUp | Mouse::ScrollDown) {
            if modes.tracking == Tracking::None {
                self.history_wheel(event);
            }
            return true;
        }
        false
    }
}
/// Turns a crossterm key into the bytes a terminal would send. This is the part that makes a real
/// shell usable: arrows are `ESC [ A`, Ctrl-A is `0x01`, Alt-x is `ESC x`.
fn encode_key(key: KeyEvent, modes: InputModes) -> Vec<u8> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    if modes.keypad && key.state.contains(KeyEventState::KEYPAD) && modifier == 1 {
        let suffix = match key.code {
            KeyCode::Char(c @ '0'..='9') => Some(b'p' + (c as u8 - b'0')),
            KeyCode::Enter => Some(b'M'),
            KeyCode::Char(c @ ('*' | '+' | ',' | '-' | '.' | '/')) => Some(b'j' + (c as u8 - b'*')),
            _ => None,
        };
        if let Some(suffix) = suffix {
            return vec![27, b'O', suffix];
        }
    }
    let cursor = match key.code {
        KeyCode::Up => 'A',
        KeyCode::Down => 'B',
        KeyCode::Right => 'C',
        KeyCode::Left => 'D',
        KeyCode::Home => 'H',
        KeyCode::End => 'F',
        _ => ' ',
    };
    if cursor != ' ' {
        if modifier > 1 {
            return format!("\x1b[1;{modifier}{cursor}").into_bytes();
        }
        return vec![27, if modes.cursor { b'O' } else { b'[' }, cursor as u8];
    }
    let mut out: Vec<u8> = Vec::new();
    if alt {
        out.push(0x1b);
    }
    match key.code {
        KeyCode::Char(c) => {
            if ctrl {
                // Ctrl-A..Ctrl-Z and a few friends map to control bytes.
                let lower = c.to_ascii_lowercase();
                if lower.is_ascii_alphabetic() {
                    out.push((lower as u8) - b'a' + 1);
                } else if matches!(c, '[' | '@' | '\\' | ']' | '^' | '_') {
                    out.push((c as u8) & 0x1f);
                } else if c == ' ' {
                    out.push(0);
                } else {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            } else {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        KeyCode::Enter => out.push(b'\r'),
        KeyCode::Tab => out.push(b'\t'),
        KeyCode::BackTab => out.extend_from_slice(b"\x1b[Z"),
        KeyCode::Backspace if ctrl && !alt => out.push(0x17), // Ctrl-W, backward word erase
        KeyCode::Backspace => out.push(0x7f),
        KeyCode::Esc => out.push(0x1b),
        KeyCode::PageUp => out.extend_from_slice(b"\x1b[5~"),
        KeyCode::PageDown => out.extend_from_slice(b"\x1b[6~"),
        KeyCode::Insert => out.extend_from_slice(b"\x1b[2~"),
        KeyCode::Delete => out.extend_from_slice(b"\x1b[3~"),
        KeyCode::F(n) => {
            let seq: &[u8] = match n {
                1 => b"\x1bOP",
                2 => b"\x1bOQ",
                3 => b"\x1bOR",
                4 => b"\x1bOS",
                5 => b"\x1b[15~",
                6 => b"\x1b[17~",
                7 => b"\x1b[18~",
                8 => b"\x1b[19~",
                9 => b"\x1b[20~",
                10 => b"\x1b[21~",
                11 => b"\x1b[23~",
                12 => b"\x1b[24~",
                _ => b"",
            };
            out.extend_from_slice(seq);
        }
        _ => {}
    }
    if modifier > 1
        && matches!(
            key.code,
            KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Insert
                | KeyCode::Delete
                | KeyCode::F(1..=12)
        )
    {
        let suffix = out.pop().unwrap();
        if suffix != b'~' {
            out = b"\x1b[1".to_vec();
        } else if alt {
            out.remove(0);
        }
        out.extend_from_slice(format!(";{modifier}").as_bytes());
        out.push(suffix);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Mouse::*;
    use MouseButton::*;
    const N: KeyModifiers = KeyModifiers::NONE;
    #[test]
    fn tracking_and_coordinate_limits() {
        let mut m = InputModes {
            tracking: Tracking::Press,
            ..Default::default()
        };
        assert_eq!(m.mouse(Down(Left), N, 0, 0).unwrap(), b"\x1b[M !!");
        assert_eq!(m.mouse(Up(Left), N, 0, 0), None);
        assert_eq!(m.mouse(Drag(Left), N, 0, 0), None);
        m.tracking = Tracking::PressRelease;
        assert_eq!(m.mouse(Up(Right), N, 0, 0).unwrap(), b"\x1b[M#!!");
        assert_eq!(m.mouse(Drag(Left), N, 0, 0), None);
        assert_eq!(m.mouse(Down(Left), N, 223, 0), None);
        m.encoding = Encoding::Utf8;
        assert_eq!(
            m.mouse(Down(Middle), N, 223, 0).unwrap(),
            "\x1b[M!Ā!".as_bytes()
        );
        assert_eq!(m.mouse(Down(Left), N, 2015, 0), None);
        m.encoding = Encoding::Sgr;
        m.tracking = Tracking::ButtonMotion;
        assert_eq!(
            m.mouse(Drag(Right), KeyModifiers::CONTROL | KeyModifiers::ALT, 5, 7)
                .unwrap(),
            b"\x1b[<58;6;8M"
        );
        assert_eq!(m.mouse(Up(Right), N, 5, 7).unwrap(), b"\x1b[<2;6;8m");
        assert_eq!(m.mouse(Moved, N, 1, 0), None);
        m.tracking = Tracking::AnyMotion;
        assert_eq!(m.mouse(Moved, N, 1, 0).unwrap(), b"\x1b[<35;2;1M");
    }
    #[test]
    fn successive_batches_change_wheel_keys_and_paste() {
        use super::super::emulator::Emulator;
        let mut emulator = Emulator::with_history(10, 40, 10);
        let wheel = |emulator: &Emulator| emulator.modes().mouse(ScrollDown, N, 3, 4);
        let up = KeyEvent::new(KeyCode::Up, N);
        assert_eq!(wheel(&emulator), None);
        assert_eq!(encode_key(up, emulator.modes()), b"\x1b[A");
        emulator.feed(b"\x1b[?1049h\x1b[?100");
        assert_eq!(wheel(&emulator), None);
        emulator.feed(b"7h\x1b[?1h\x1b[?2004h\x1b=");
        let m = emulator.modes();
        assert_eq!(wheel(&emulator).unwrap(), b"\x1bOB");
        assert_eq!(encode_key(up, m), b"\x1bOA");
        assert_eq!(
            encode_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL), m),
            [23]
        );
        assert_eq!(
            encode_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT), m),
            b"\x1b[1;2A"
        );
        let mut pad = KeyEvent::new(KeyCode::Char('9'), N);
        pad.state = KeyEventState::KEYPAD;
        assert_eq!(encode_key(pad, m), b"\x1bOy");
        assert_eq!(m.paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
        emulator.feed(b"\x1b[?1000;1006h");
        assert_eq!(wheel(&emulator).unwrap(), b"\x1b[<65;4;5M");
        emulator.feed(b"\x1b[?1000;1007;1;2004l");
        assert_eq!(wheel(&emulator), None);
        assert_eq!(emulator.modes().paste("a\nb"), b"a\nb");
        emulator.feed(b"\x1b[?47l\x1b[?1007h");
        assert_eq!(wheel(&emulator), None);
    }
}
