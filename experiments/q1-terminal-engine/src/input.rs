//! Mode-aware terminal input encoding for the isolated prototype. This is the
//! same input contract gevh currently implements, driven by alacritty's
//! TermMode bits instead of vt100 Screen accessors.

use alacritty_terminal::term::TermMode;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventState, KeyModifiers, MouseButton, MouseEventKind as Mouse,
};

#[derive(Clone, Copy, Default)]
pub struct InputModes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub bracketed_paste: bool,
    pub alt_screen: bool,
    pub alternate_scroll: bool,
    pub mouse_report_click: bool,
    pub mouse_drag: bool,
    pub mouse_motion: bool,
    pub sgr_mouse: bool,
    pub utf8_mouse: bool,
}

impl InputModes {
    pub fn from_term_mode(mode: TermMode) -> Self {
        Self {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            app_keypad: mode.contains(TermMode::APP_KEYPAD),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
            mouse_report_click: mode.contains(TermMode::MOUSE_REPORT_CLICK),
            mouse_drag: mode.contains(TermMode::MOUSE_DRAG),
            mouse_motion: mode.contains(TermMode::MOUSE_MOTION),
            sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
            utf8_mouse: mode.contains(TermMode::UTF8_MOUSE),
        }
    }

    pub fn any_mouse_tracking(self) -> bool {
        self.mouse_report_click || self.mouse_drag || self.mouse_motion
    }

    pub fn paste(self, text: &str) -> Vec<u8> {
        if self.bracketed_paste {
            format!("\x1b[200~{text}\x1b[201~").into_bytes()
        } else {
            text.as_bytes().to_vec()
        }
    }

    pub fn wheel_key(self, up: bool) -> Option<Vec<u8>> {
        if !self.alt_screen || !self.alternate_scroll {
            return None;
        }
        Some(encode_key(
            KeyEvent::new(
                if up { KeyCode::Up } else { KeyCode::Down },
                KeyModifiers::NONE,
            ),
            self,
        ))
    }

    pub fn mouse(self, event: Mouse, mods: KeyModifiers, x: u16, y: u16) -> Option<Vec<u8>> {
        if !self.any_mouse_tracking() {
            return None;
        }
        let button = |b| match b {
            MouseButton::Left => 0u8,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
        };
        let release = matches!(event, Mouse::Up(_));
        let mut code = match event {
            Mouse::Down(b) => button(b),
            Mouse::Up(b) => {
                if self.sgr_mouse {
                    button(b)
                } else {
                    3
                }
            }
            Mouse::Drag(b) if self.mouse_drag || self.mouse_motion => 32 + button(b),
            Mouse::Moved if self.mouse_motion => 35,
            Mouse::ScrollUp => 64,
            Mouse::ScrollDown => 65,
            Mouse::ScrollLeft => 66,
            Mouse::ScrollRight => 67,
            _ => return None,
        };
        code += 4 * u8::from(mods.contains(KeyModifiers::SHIFT))
            + 8 * u8::from(mods.contains(KeyModifiers::ALT))
            + 16 * u8::from(mods.contains(KeyModifiers::CONTROL));
        let (x, y) = (u32::from(x) + 1, u32::from(y) + 1);
        if self.sgr_mouse {
            let end = if release { 'm' } else { 'M' };
            return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
        }
        let mut out = vec![27, b'[', b'M', 32 + code];
        for cell in [x, y] {
            if self.utf8_mouse {
                if cell > 2015 {
                    return None;
                }
                out.extend_from_slice(
                    char::from_u32(32 + cell)?
                        .encode_utf8(&mut [0; 4])
                        .as_bytes(),
                );
            } else {
                if cell > 223 {
                    return None;
                }
                out.push((32 + cell) as u8);
            }
        }
        Some(out)
    }
}

pub fn encode_key(key: KeyEvent, modes: InputModes) -> Vec<u8> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    if modes.app_keypad && key.state.contains(KeyEventState::KEYPAD) && modifier == 1 {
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
        return vec![27, if modes.app_cursor { b'O' } else { b'[' }, cursor as u8];
    }
    let mut out: Vec<u8> = Vec::new();
    if alt {
        out.push(0x1b);
    }
    match key.code {
        KeyCode::Char(c) => {
            if ctrl {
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
        KeyCode::Backspace if ctrl && !alt => out.push(0x17),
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
    use crossterm::event::MouseButton::*;
    const N: KeyModifiers = KeyModifiers::NONE;

    #[test]
    fn cursor_and_paste_modes() {
        let mut m = InputModes::default();
        let up = KeyEvent::new(KeyCode::Up, N);
        assert_eq!(encode_key(up, m), b"\x1b[A");
        m.app_cursor = true;
        assert_eq!(encode_key(up, m), b"\x1bOA");
        m.bracketed_paste = true;
        assert_eq!(m.paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
        assert_eq!(
            encode_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT), m),
            b"\x1b[1;2A"
        );
    }

    #[test]
    fn mouse_encodings_and_wheel() {
        let mut m = InputModes {
            mouse_report_click: true,
            ..Default::default()
        };
        assert_eq!(m.mouse(Mouse::Down(Left), N, 0, 0).unwrap(), b"\x1b[M !!");
        m.sgr_mouse = true;
        assert_eq!(
            m.mouse(Mouse::Down(Left), N, 0, 0).unwrap(),
            b"\x1b[<0;1;1M"
        );
        assert_eq!(m.mouse(Mouse::Up(Left), N, 0, 0).unwrap(), b"\x1b[<0;1;1m");
        m.sgr_mouse = false;
        m.utf8_mouse = true;
        m.mouse_report_click = false;
        m.mouse_drag = true;
        assert_eq!(
            m.mouse(Mouse::Down(Left), N, 223, 0).unwrap(),
            b"\x1b[M \xc4\x80!"
        );
        m.alt_screen = true;
        m.alternate_scroll = true;
        assert_eq!(m.wheel_key(true).unwrap(), b"\x1b[A");
    }
}
