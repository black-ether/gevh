//! Host terminal input for gevh.
//!
//! Unix delegates to Crossterm. On Windows, Crossterm reads legacy console
//! input records, which turns a bracketed paste into individual key records
//! (including Enter for newlines) and never emits `Event::Paste`. When the
//! Windows console supports virtual-terminal input, read the VT byte stream
//! directly so bracketed paste boundaries and payload bytes survive intact.

use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

pub fn copy_to_clipboard(out: &mut impl io::Write, text: &str) -> io::Result<()> {
    crossterm::execute!(
        out,
        crossterm::clipboard::CopyToClipboard::to_clipboard_from(text)
    )
}

pub struct HostInput {
    #[cfg(windows)]
    windows: Option<WindowsInput>,
}

impl HostInput {
    pub fn new() -> io::Result<Self> {
        #[cfg(windows)]
        {
            Ok(Self {
                windows: WindowsInput::try_new()?,
            })
        }
        #[cfg(not(windows))]
        {
            Ok(Self {})
        }
    }

    pub fn enable_mouse_capture(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        if self.windows.is_some() {
            use std::io::Write as _;
            let mut out = io::stdout();
            // Same tracking and SGR encoding Crossterm requests on Unix.
            out.write_all(b"\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h")?;
            out.flush()?;
            return Ok(());
        }
        crossterm::execute!(io::stdout(), crossterm::event::EnableMouseCapture)
    }

    pub fn disable_mouse_capture(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        if self.windows.is_some() {
            use std::io::Write as _;
            let mut out = io::stdout();
            out.write_all(b"\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l")?;
            out.flush()?;
            return Ok(());
        }
        crossterm::execute!(io::stdout(), crossterm::event::DisableMouseCapture)
    }

    pub fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        #[cfg(windows)]
        if let Some(windows) = self.windows.as_mut() {
            return windows.poll(timeout);
        }
        crossterm::event::poll(timeout)
    }

    pub fn read(&mut self) -> io::Result<Event> {
        #[cfg(windows)]
        if let Some(windows) = self.windows.as_mut() {
            return windows.read();
        }
        crossterm::event::read()
    }

    /// Take a host-input notice, such as a rejected oversized paste, for the
    /// application to show as feedback. The legacy path has no notices.
    pub fn take_notice(&mut self) -> Option<String> {
        #[cfg(windows)]
        if let Some(windows) = self.windows.as_mut() {
            return windows.notices.pop_front();
        }
        None
    }
}

#[derive(Default)]
struct PasteState {
    data: Vec<u8>,
    scan: usize,
    rejected: bool,
}

/// How long a lone ESC waits for the rest of a possible escape sequence or
/// Alt-modified printable character before it is delivered as Escape. Local
/// terminal and ConPTY sequences arrive together or within a few milliseconds;
/// 40 ms keeps Escape/dialog close responsive while still accepting those
/// sequences and ordinary Alt+key input. Tests drive this with simulated time.
pub(crate) const ESCAPE_DISAMBIGUATION: Duration = Duration::from_millis(40);

/// Maximum bytes buffered for an incomplete control sequence (CSI/SS3/Alt
/// prefix). Valid keyboard, focus and mouse sequences are far shorter; longer
/// input is malformed and discarded until its terminating final byte or ESC.
pub(crate) const MAX_CONTROL_SEQUENCE_BYTES: usize = 256;

/// Maximum bracketed-paste payload accepted from the host. This preserves very
/// large legitimate multiline paste (including 10,000-line prompts) while
/// bounding a paste whose closing delimiter never arrives.
pub(crate) const MAX_PASTE_BYTES: usize = 16 * 1024 * 1024;

const PASTE_TERMINATOR: &[u8] = b"\x1b[201~";

/// Incremental parser for the VT input stream received from a host terminal.
///
/// A lone ESC is held only for [`ESCAPE_DISAMBIGUATION`] using the monotonic
/// clock supplied by poll/read or simulated by tests. Complete sequences and
/// Alt+printable bytes received inside that interval decode normally; after it
/// the ESC is emitted as Escape. ESC followed by ESC emits the first Escape
/// immediately so an Escape followed by an arrow sequence is not corrupted.
/// The byte stream cannot distinguish standalone Escape followed quickly by a
/// printable character from Alt+character, nor a double Escape from Alt+Escape:
/// those share the same bytes and are documented ambiguities.
pub(crate) struct InputParser {
    buffer: Vec<u8>,
    paste: Option<PasteState>,
    events: VecDeque<Event>,
    notices: VecDeque<String>,
    escape_started: Option<Instant>,
    discarding_control: bool,
    max_control_bytes: usize,
    max_paste_bytes: usize,
    #[cfg(windows)]
    win32_surrogate: Option<u16>,
}

impl Default for InputParser {
    fn default() -> Self {
        Self {
            buffer: Vec::new(),
            paste: None,
            events: VecDeque::new(),
            notices: VecDeque::new(),
            escape_started: None,
            discarding_control: false,
            max_control_bytes: MAX_CONTROL_SEQUENCE_BYTES,
            max_paste_bytes: MAX_PASTE_BYTES,
            #[cfg(windows)]
            win32_surrogate: None,
        }
    }
}

impl InputParser {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push_at(&mut self, bytes: &[u8], now: Instant) -> Vec<Event> {
        // Resolve an ESC whose interval already expired before interpreting
        // newly arrived bytes, so it cannot combine with a later unrelated key.
        self.expire_escape(now);
        if self.paste.is_some() {
            self.feed_paste(bytes);
        } else {
            self.buffer.extend_from_slice(bytes);
        }
        self.process(now);
        self.events.drain(..).collect()
    }

    /// Resolve time-based parser state. Produces an Escape event when a lone
    /// pending ESC has reached its disambiguation deadline.
    pub(crate) fn advance_at(&mut self, now: Instant) -> Vec<Event> {
        self.expire_escape(now);
        self.process(now);
        self.events.drain(..).collect()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.escape_started
            .map(|start| start + ESCAPE_DISAMBIGUATION)
    }

    pub(crate) fn take_notice(&mut self) -> Option<String> {
        self.notices.pop_front()
    }

    fn expire_escape(&mut self, now: Instant) {
        if self.paste.is_some() || self.discarding_control {
            return;
        }
        let Some(start) = self.escape_started else {
            return;
        };
        if now.saturating_duration_since(start) < ESCAPE_DISAMBIGUATION {
            return;
        }
        self.escape_started = None;
        if self.buffer.first() != Some(&0x1b) {
            return;
        }
        if self.buffer.len() >= 2 && matches!(self.buffer[1], b'[' | b'O') {
            return;
        }
        self.buffer.remove(0);
        self.events.push_back(key(KeyCode::Esc, KeyModifiers::NONE));
    }

    fn feed_paste(&mut self, bytes: &[u8]) {
        let Some(mut paste) = self.paste.take() else {
            self.buffer.extend_from_slice(bytes);
            return;
        };
        if paste.rejected {
            paste.data.extend_from_slice(bytes);
            if let Some(pos) = find_subslice(&paste.data, PASTE_TERMINATOR) {
                let remainder = paste.data[pos + PASTE_TERMINATOR.len()..].to_vec();
                self.buffer.extend_from_slice(&remainder);
                return;
            }
            keep_terminator_tail(&mut paste.data);
            self.paste = Some(paste);
            return;
        }
        paste.data.extend_from_slice(bytes);
        let start = paste.scan.min(paste.data.len());
        if let Some(relative) = find_subslice(&paste.data[start..], PASTE_TERMINATOR) {
            let pos = start + relative;
            let data = std::mem::take(&mut paste.data);
            let remainder = data[pos + PASTE_TERMINATOR.len()..].to_vec();
            let payload = &data[..pos];
            if payload.len() > self.max_paste_bytes {
                self.notices.push_back(format!(
                    "Paste rejected · host paste exceeds {} byte limit",
                    self.max_paste_bytes
                ));
            } else {
                self.events
                    .push_back(Event::Paste(String::from_utf8_lossy(payload).into_owned()));
            }
            self.buffer.extend_from_slice(&remainder);
            return;
        }
        if paste.data.len() > self.max_paste_bytes {
            self.notices.push_back(format!(
                "Paste rejected · host paste exceeds {} byte limit",
                self.max_paste_bytes
            ));
            paste.rejected = true;
            keep_terminator_tail(&mut paste.data);
            paste.scan = 0;
        } else {
            paste.scan = paste.data.len().saturating_sub(PASTE_TERMINATOR.len() - 1);
        }
        self.paste = Some(paste);
    }

    fn process(&mut self, now: Instant) {
        loop {
            if self.paste.is_some() {
                if self.buffer.is_empty() {
                    break;
                }
                let bytes = std::mem::take(&mut self.buffer);
                self.feed_paste(&bytes);
                continue;
            }
            if self.discarding_control {
                if self.buffer.is_empty() {
                    break;
                }
                let mut consume = 0usize;
                let mut finished = false;
                while consume < self.buffer.len() {
                    let byte = self.buffer[consume];
                    if byte == 0x1b {
                        finished = true;
                        break;
                    }
                    consume += 1;
                    if byte == 0x18 || byte == 0x1a || (0x40..=0x7e).contains(&byte) {
                        finished = true;
                        break;
                    }
                }
                if consume > 0 {
                    self.buffer.drain(..consume);
                }
                if finished {
                    self.discarding_control = false;
                    continue;
                }
                break;
            }
            if self.buffer.is_empty() {
                self.escape_started = None;
                break;
            }
            match parse_one(&self.buffer) {
                Step::NeedMore => {
                    if self.buffer.starts_with(b"\x1b")
                        && self.buffer.len() >= self.max_control_bytes
                    {
                        self.buffer.clear();
                        self.escape_started = None;
                        self.discarding_control = true;
                        continue;
                    }
                    if self.buffer[0] == 0x1b {
                        let control_prefix =
                            self.buffer.len() >= 2 && matches!(self.buffer[1], b'[' | b'O');
                        if control_prefix {
                            self.escape_started = None;
                        } else {
                            self.escape_started.get_or_insert(now);
                        }
                    } else {
                        self.escape_started = None;
                    }
                    break;
                }
                Step::Drop(count) => {
                    self.buffer.drain(..count.max(1));
                }
                Step::Event(count, event) => {
                    self.buffer.drain(..count);
                    #[cfg(windows)]
                    {
                        self.win32_surrogate = None;
                    }
                    self.events.push_back(event);
                }
                #[cfg(windows)]
                Step::Win32Key(count, record) => {
                    self.buffer.drain(..count);
                    if let Some(event) = record.event(&mut self.win32_surrogate) {
                        self.events.push_back(event);
                    }
                }
                Step::EnterPaste(count) => {
                    self.buffer.drain(..count);
                    #[cfg(windows)]
                    {
                        self.win32_surrogate = None;
                    }
                    self.paste = Some(PasteState::default());
                    self.escape_started = None;
                }
            }
        }
    }
}

fn keep_terminator_tail(data: &mut Vec<u8>) {
    let keep = PASTE_TERMINATOR.len() - 1;
    if data.len() > keep {
        let tail = data.split_off(data.len() - keep);
        *data = tail;
    }
}

enum Step {
    NeedMore,
    Drop(usize),
    Event(usize, Event),
    #[cfg(windows)]
    Win32Key(usize, Win32Key),
    EnterPaste(usize),
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new_with_kind(
        code,
        modifiers,
        KeyEventKind::Press,
    ))
}

fn parse_one(buffer: &[u8]) -> Step {
    match buffer[0] {
        0x1b => parse_escape(buffer),
        _ => match parse_plain_key(buffer) {
            Plain::NeedMore => Step::NeedMore,
            Plain::Invalid(count) => Step::Drop(count.max(1)),
            Plain::Key(count, event) => Step::Event(count, event),
        },
    }
}

fn parse_escape(buffer: &[u8]) -> Step {
    if buffer.len() < 2 {
        return Step::NeedMore;
    }
    match buffer[1] {
        b'[' => parse_csi(buffer),
        b'O' => parse_ss3(buffer),
        // A second ESC starts a new potential sequence. Emit the first as
        // Escape without consuming the second, so ESC followed by an arrow
        // sequence (ESC ESC [ A) preserves both Escape and the arrow.
        0x1b => Step::Event(1, key(KeyCode::Esc, KeyModifiers::NONE)),
        _ => match parse_plain_key(&buffer[1..]) {
            Plain::NeedMore => Step::NeedMore,
            Plain::Invalid(count) => Step::Drop(1 + count),
            Plain::Key(count, mut event) => {
                if let Event::Key(key_event) = &mut event {
                    key_event.modifiers |= KeyModifiers::ALT;
                }
                Step::Event(1 + count, event)
            }
        },
    }
}

fn parse_ss3(buffer: &[u8]) -> Step {
    if buffer.len() < 3 {
        return Step::NeedMore;
    }
    let mut seen_intermediate = false;
    let mut malformed = false;
    let mut index = 2;
    while index < buffer.len() {
        let byte = buffer[index];
        match byte {
            0x1b => return Step::Drop(index),
            0x18 | 0x1a => return Step::Drop(index + 1),
            0x30..=0x3f if !seen_intermediate => index += 1,
            0x30..=0x3f => {
                malformed = true;
                index += 1;
            }
            0x20..=0x2f => {
                seen_intermediate = true;
                index += 1;
            }
            0x40..=0x7e => {
                let end = index + 1;
                if malformed || seen_intermediate {
                    return Step::Drop(end);
                }
                let body = &buffer[2..index];
                let code = ss3_code(byte);
                return match code {
                    Some(code) => {
                        let modifiers = if body.is_empty() {
                            KeyModifiers::NONE
                        } else {
                            modifiers_from_params(body)
                        };
                        Step::Event(end, key(code, modifiers))
                    }
                    None => Step::Drop(end),
                };
            }
            _ => return Step::Drop(index + 1),
        }
    }
    Step::NeedMore
}

fn ss3_code(final_byte: u8) -> Option<KeyCode> {
    match final_byte {
        b'A' => Some(KeyCode::Up),
        b'B' => Some(KeyCode::Down),
        b'C' => Some(KeyCode::Right),
        b'D' => Some(KeyCode::Left),
        b'H' => Some(KeyCode::Home),
        b'F' => Some(KeyCode::End),
        b'P' => Some(KeyCode::F(1)),
        b'Q' => Some(KeyCode::F(2)),
        b'R' => Some(KeyCode::F(3)),
        b'S' => Some(KeyCode::F(4)),
        _ => None,
    }
}

fn parse_csi(buffer: &[u8]) -> Step {
    if buffer.len() < 3 {
        return Step::NeedMore;
    }
    // X10 mouse is ESC [ M followed by three raw bytes; M is also a CSI final.
    if buffer[2] == b'M' {
        let mut index = 3;
        while index < buffer.len().min(6) {
            let byte = buffer[index];
            if byte == 0x1b {
                return Step::Drop(index);
            }
            if byte == 0x18 || byte == 0x1a {
                return Step::Drop(index + 1);
            }
            index += 1;
        }
        if buffer.len() < 6 {
            return Step::NeedMore;
        }
        return match parse_normal_mouse(&buffer[..6]) {
            Some(mouse) => Step::Event(6, Event::Mouse(mouse)),
            None => Step::Drop(6),
        };
    }
    let mut seen_intermediate = false;
    let mut malformed = false;
    let mut index = 2;
    while index < buffer.len() {
        let byte = buffer[index];
        match byte {
            // ESC aborts the current sequence and starts a fresh one; drop only
            // the malformed prefix so a following valid sequence is preserved.
            0x1b => return Step::Drop(index),
            0x18 | 0x1a => return Step::Drop(index + 1),
            0x30..=0x3f if !seen_intermediate => index += 1,
            0x30..=0x3f => {
                malformed = true;
                index += 1;
            }
            0x20..=0x2f => {
                seen_intermediate = true;
                index += 1;
            }
            0x40..=0x7e => {
                let end = index + 1;
                if malformed || seen_intermediate {
                    return Step::Drop(end);
                }
                return parse_csi_complete(end, byte, &buffer[2..index]);
            }
            _ => return Step::Drop(index + 1),
        }
    }
    Step::NeedMore
}

fn parse_csi_complete(end: usize, final_byte: u8, body: &[u8]) -> Step {
    match final_byte {
        #[cfg(windows)]
        b'_' => match Win32Key::parse(body) {
            Some(record) => Step::Win32Key(end, record),
            None => Step::Drop(end),
        },
        b'M' | b'm' if body.starts_with(b"<") => match parse_sgr_mouse(body, final_byte) {
            Some(mouse) => Step::Event(end, Event::Mouse(mouse)),
            None => Step::Drop(end),
        },
        b'M' if body.contains(&b';') => match parse_rxvt_mouse(body) {
            Some(mouse) => Step::Event(end, Event::Mouse(mouse)),
            None => Step::Drop(end),
        },
        b'A' | b'B' | b'C' | b'D' | b'H' | b'F' | b'P' | b'Q' | b'R' | b'S' => {
            let code = match final_byte {
                b'A' => KeyCode::Up,
                b'B' => KeyCode::Down,
                b'C' => KeyCode::Right,
                b'D' => KeyCode::Left,
                b'H' => KeyCode::Home,
                b'F' => KeyCode::End,
                b'P' => KeyCode::F(1),
                b'Q' => KeyCode::F(2),
                b'R' => KeyCode::F(3),
                _ => KeyCode::F(4),
            };
            let modifiers = modifiers_from_params(body);
            Step::Event(end, key(code, modifiers))
        }
        b'Z' => {
            let modifiers = if body.is_empty() {
                KeyModifiers::SHIFT
            } else {
                modifiers_from_params(body)
            };
            Step::Event(end, key(KeyCode::BackTab, modifiers))
        }
        b'~' => {
            if body == b"200" {
                return Step::EnterPaste(end);
            }
            match parse_special_key(body) {
                Some((code, modifiers)) => Step::Event(end, key(code, modifiers)),
                None => Step::Drop(end),
            }
        }
        b'I' if body.is_empty() => Step::Event(end, Event::FocusGained),
        b'O' if body.is_empty() => Step::Event(end, Event::FocusLost),
        _ => Step::Drop(end),
    }
}

fn modifiers_from_params(body: &[u8]) -> KeyModifiers {
    let text = match std::str::from_utf8(body) {
        Ok(text) => text,
        Err(_) => return KeyModifiers::NONE,
    };
    let Some(mask) = text.split(';').nth(1) else {
        return KeyModifiers::NONE;
    };
    let mask = mask.split(':').next().unwrap_or(mask);
    parse_modifiers(mask.parse::<u8>().unwrap_or(1))
}

fn parse_modifiers(mask: u8) -> KeyModifiers {
    let mask = mask.saturating_sub(1);
    let mut modifiers = KeyModifiers::NONE;
    if mask & 1 != 0 {
        modifiers |= KeyModifiers::SHIFT;
    }
    if mask & 2 != 0 {
        modifiers |= KeyModifiers::ALT;
    }
    if mask & 4 != 0 {
        modifiers |= KeyModifiers::CONTROL;
    }
    if mask & 8 != 0 {
        modifiers |= KeyModifiers::SUPER;
    }
    if mask & 16 != 0 {
        modifiers |= KeyModifiers::HYPER;
    }
    if mask & 32 != 0 {
        modifiers |= KeyModifiers::META;
    }
    modifiers
}

fn parse_special_key(body: &[u8]) -> Option<(KeyCode, KeyModifiers)> {
    let text = std::str::from_utf8(body).ok()?;
    let mut parts = text.split(';');
    let first = parts.next()?.parse::<u8>().ok()?;
    let modifiers = parts
        .next()
        .and_then(|part| part.split(':').next())
        .and_then(|part| part.parse::<u8>().ok())
        .map(parse_modifiers)
        .unwrap_or(KeyModifiers::NONE);
    let code = match first {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        value @ 11..=15 => KeyCode::F(value - 10),
        value @ 17..=21 => KeyCode::F(value - 11),
        value @ 23..=26 => KeyCode::F(value - 12),
        value @ 28..=29 => KeyCode::F(value - 15),
        value @ 31..=34 => KeyCode::F(value - 17),
        _ => return None,
    };
    Some((code, modifiers))
}

#[cfg(windows)]
struct Win32Key {
    virtual_key: u16,
    unicode: u16,
    state: u32,
}

#[cfg(windows)]
impl Win32Key {
    fn parse(body: &[u8]) -> Option<Self> {
        // Win32 input mode: CSI Vk;Sc;Uc;Kd;Cs;Rc _. Only key-down records
        // produce input, just as on the ordinary VT path.
        let mut params = std::str::from_utf8(body).ok()?.split(';');
        let mut fields = [0, 0, 0, 0, 0, 1];
        for (value, param) in fields.iter_mut().zip(params.by_ref()) {
            if !param.is_empty() {
                *value = param.parse().ok()?;
            }
        }
        let [virtual_key, _scan, unicode, down, state, repeat] = fields;
        if down != 1 || repeat == 0 || params.next().is_some() {
            return None;
        }
        Some(Self {
            virtual_key: virtual_key.try_into().ok()?,
            unicode: unicode.try_into().ok()?,
            state,
        })
    }

    fn event(self, surrogate: &mut Option<u16>) -> Option<Event> {
        use windows_sys::Win32::System::Console::{
            LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED, RIGHT_ALT_PRESSED, RIGHT_CTRL_PRESSED,
            SHIFT_PRESSED,
        };
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            MapVirtualKeyW, MAPVK_VK_TO_CHAR, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
            VK_ESCAPE, VK_F1, VK_F24, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU,
            VK_LSHIFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU,
            VK_RSHIFT, VK_SHIFT, VK_TAB, VK_UP,
        };

        let mut modifiers = KeyModifiers::NONE;
        if self.state & SHIFT_PRESSED != 0 {
            modifiers |= KeyModifiers::SHIFT;
        }
        if self.state & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0 {
            modifiers |= KeyModifiers::CONTROL;
        }
        if self.state & (LEFT_ALT_PRESSED | RIGHT_ALT_PRESSED) != 0 {
            modifiers |= KeyModifiers::ALT;
        }

        let code = match self.virtual_key {
            VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU
            | VK_LMENU | VK_RMENU => return None,
            VK_BACK => KeyCode::Backspace,
            VK_RETURN => KeyCode::Enter,
            VK_ESCAPE => KeyCode::Esc,
            VK_TAB if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
            VK_TAB => KeyCode::Tab,
            VK_LEFT => KeyCode::Left,
            VK_RIGHT => KeyCode::Right,
            VK_UP => KeyCode::Up,
            VK_DOWN => KeyCode::Down,
            VK_HOME => KeyCode::Home,
            VK_END => KeyCode::End,
            VK_INSERT => KeyCode::Insert,
            VK_DELETE => KeyCode::Delete,
            VK_PRIOR => KeyCode::PageUp,
            VK_NEXT => KeyCode::PageDown,
            vk @ VK_F1..=VK_F24 => KeyCode::F((vk - VK_F1 + 1) as u8),
            _ => {
                let ch = match self.unicode {
                    high @ 0xd800..=0xdbff => {
                        *surrogate = Some(high);
                        return None;
                    }
                    low @ 0xdc00..=0xdfff => {
                        char::decode_utf16([surrogate.take()?, low]).next()?.ok()?
                    }
                    1..=26 if modifiers.contains(KeyModifiers::CONTROL) => {
                        char::from(b'a' + self.unicode as u8 - 1)
                    }
                    0..=31 | 127
                        if modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        // Control chords can carry NUL or a C0 byte instead of the key's text.
                        let mapped = unsafe {
                            MapVirtualKeyW(u32::from(self.virtual_key), MAPVK_VK_TO_CHAR)
                        };
                        char::from_u32(mapped)
                            .filter(|ch| !ch.is_control())?
                            .to_ascii_lowercase()
                    }
                    unit => char::from_u32(u32::from(unit)).filter(|ch| !ch.is_control())?,
                };
                KeyCode::Char(ch)
            }
        };
        *surrogate = None;
        Some(key(code, modifiers))
    }
}

fn parse_normal_mouse(buffer: &[u8]) -> Option<MouseEvent> {
    let cb = buffer[3].checked_sub(32)?;
    let (kind, modifiers) = parse_mouse_cb(cb)?;
    Some(MouseEvent {
        kind,
        column: u16::from(buffer[4].saturating_sub(32)).checked_sub(1)?,
        row: u16::from(buffer[5].saturating_sub(32)).checked_sub(1)?,
        modifiers,
    })
}

fn parse_rxvt_mouse(body: &[u8]) -> Option<MouseEvent> {
    let text = std::str::from_utf8(body).ok()?;
    let mut parts = text.split(';');
    let cb = parts.next()?.parse::<u8>().ok()?.checked_sub(32)?;
    let (kind, modifiers) = parse_mouse_cb(cb)?;
    let column = parts.next()?.parse::<u16>().ok()?.checked_sub(1)?;
    let row = parts.next()?.parse::<u16>().ok()?.checked_sub(1)?;
    Some(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    })
}

fn parse_sgr_mouse(body: &[u8], final_byte: u8) -> Option<MouseEvent> {
    let text = std::str::from_utf8(&body[1..]).ok()?;
    let mut parts = text.split(';');
    let cb = parts.next()?.parse::<u8>().ok()?;
    let (kind, modifiers) = parse_mouse_cb(cb)?;
    let column = parts.next()?.parse::<u16>().ok()?.checked_sub(1)?;
    let row = parts.next()?.parse::<u16>().ok()?.checked_sub(1)?;
    let kind = if final_byte == b'm' {
        match kind {
            MouseEventKind::Down(button) => MouseEventKind::Up(button),
            other => other,
        }
    } else {
        kind
    };
    Some(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    })
}

fn parse_mouse_cb(cb: u8) -> Option<(MouseEventKind, KeyModifiers)> {
    let button = (cb & 0b0000_0011) | ((cb & 0b1100_0000) >> 4);
    let dragging = cb & 0b0010_0000 != 0;
    let kind = match (button, dragging) {
        (0, false) => MouseEventKind::Down(MouseButton::Left),
        (1, false) => MouseEventKind::Down(MouseButton::Middle),
        (2, false) => MouseEventKind::Down(MouseButton::Right),
        (0, true) => MouseEventKind::Drag(MouseButton::Left),
        (1, true) => MouseEventKind::Drag(MouseButton::Middle),
        (2, true) => MouseEventKind::Drag(MouseButton::Right),
        (3, false) => MouseEventKind::Up(MouseButton::Left),
        (3..=5, true) => MouseEventKind::Moved,
        (4, false) => MouseEventKind::ScrollUp,
        (5, false) => MouseEventKind::ScrollDown,
        (6, false) => MouseEventKind::ScrollLeft,
        (7, false) => MouseEventKind::ScrollRight,
        _ => return None,
    };
    let mut modifiers = KeyModifiers::NONE;
    if cb & 0b0000_0100 != 0 {
        modifiers |= KeyModifiers::SHIFT;
    }
    if cb & 0b0000_1000 != 0 {
        modifiers |= KeyModifiers::ALT;
    }
    if cb & 0b0001_0000 != 0 {
        modifiers |= KeyModifiers::CONTROL;
    }
    Some((kind, modifiers))
}

enum Plain {
    NeedMore,
    Invalid(usize),
    Key(usize, Event),
}

fn parse_plain_key(buffer: &[u8]) -> Plain {
    let byte = buffer[0];
    match byte {
        b'\r' => return Plain::Key(1, key(KeyCode::Enter, KeyModifiers::NONE)),
        // Match Crossterm's raw-mode interpretation: LF is Ctrl-J, not Enter.
        b'\n' => {
            return Plain::Key(1, key(KeyCode::Char('j'), KeyModifiers::CONTROL));
        }
        b'\t' => return Plain::Key(1, key(KeyCode::Tab, KeyModifiers::NONE)),
        // Windows Terminal sends 0x08 for both Ctrl+Backspace and Ctrl+H. The
        // legacy console path distinguished them, but the VT byte stream does
        // not; decode it as Ctrl+Backspace so the application and Notepad
        // word-delete shortcut remains reachable rather than unreachable.
        0x08 => {
            return Plain::Key(1, key(KeyCode::Backspace, KeyModifiers::CONTROL));
        }
        0x7f => return Plain::Key(1, key(KeyCode::Backspace, KeyModifiers::NONE)),
        0 => {
            return Plain::Key(1, key(KeyCode::Char(' '), KeyModifiers::CONTROL));
        }
        0x01..=0x1a => {
            return Plain::Key(
                1,
                key(
                    KeyCode::Char((byte - 0x01 + b'a') as char),
                    KeyModifiers::CONTROL,
                ),
            );
        }
        0x1c..=0x1f => {
            return Plain::Key(
                1,
                key(
                    KeyCode::Char((byte - 0x1c + b'4') as char),
                    KeyModifiers::CONTROL,
                ),
            );
        }
        0x20..=0x7e => {
            let ch = byte as char;
            let modifiers = if ch.is_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            return Plain::Key(1, key(KeyCode::Char(ch), modifiers));
        }
        _ => {}
    }
    let width = match byte {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Plain::Invalid(1),
    };
    if buffer.len() < width {
        return Plain::NeedMore;
    }
    match std::str::from_utf8(&buffer[..width]) {
        Ok(text) => match text.chars().next() {
            Some(ch) => {
                let modifiers = if ch.is_uppercase() {
                    KeyModifiers::SHIFT
                } else {
                    KeyModifiers::NONE
                };
                Plain::Key(width, key(KeyCode::Char(ch), modifiers))
            }
            None => Plain::Invalid(1),
        },
        Err(_) => Plain::Invalid(1),
    }
}

#[cfg(windows)]
struct WindowsInput {
    handle: windows_sys::Win32::Foundation::HANDLE,
    original_mode: u32,
    last_size: (u16, u16),
    parser: InputParser,
    pending: VecDeque<Event>,
    notices: VecDeque<String>,
    reader: Option<ConsoleReader>,
}

#[cfg(windows)]
struct ConsoleReader {
    bytes: std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
    stopping: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

#[cfg(windows)]
impl ConsoleReader {
    fn start(handle: windows_sys::Win32::Foundation::HANDLE) -> io::Result<Self> {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        use windows_sys::Win32::Storage::FileSystem::ReadFile;

        // A console can signal for a release or modifier without returning
        // bytes. Keep the blocking character read off the event loop and let
        // the console translate its own records, including VT input.
        let (send, bytes) = mpsc::sync_channel(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stopping);
        let handle = handle as usize;
        let thread = std::thread::Builder::new()
            .name("gevh-console-input".into())
            .spawn(move || {
                let mut buffer = [0u8; 4096];
                while !stopped.load(Ordering::Acquire) {
                    let mut read = 0;
                    // SAFETY: WindowsInput stops and joins this thread before
                    // restoring the mode of the borrowed input handle.
                    let ok = unsafe {
                        ReadFile(
                            handle as _,
                            buffer.as_mut_ptr(),
                            buffer.len() as u32,
                            &mut read,
                            std::ptr::null_mut(),
                        )
                    };
                    if ok == 0 {
                        let error = io::Error::last_os_error();
                        if error.kind() != io::ErrorKind::Interrupted {
                            let _ = send.send(Err(error));
                            break;
                        }
                    } else if read != 0 && send.send(Ok(buffer[..read as usize].to_vec())).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            bytes,
            stopping,
            thread,
        })
    }

    fn stop(self) {
        use std::os::windows::io::AsRawHandle;
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        use windows_sys::Win32::System::IO::CancelSynchronousIo;

        self.stopping.store(true, Ordering::Release);
        drop(self.bytes); // Release a sender waiting for buffer space.
        let handle = self.thread.as_raw_handle();
        // Retry if the worker crossed its stop check but had yet to start
        // ReadFile when we first tried to cancel.
        while !self.thread.is_finished() {
            // SAFETY: JoinHandle owns the thread handle until join.
            unsafe {
                CancelSynchronousIo(handle);
                WaitForSingleObject(handle, 5);
            }
        }
        let _ = self.thread.join();
    }
}

#[cfg(windows)]
impl WindowsInput {
    fn try_new() -> io::Result<Option<Self>> {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_INPUT,
            STD_INPUT_HANDLE,
        };
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if handle.is_null() {
            return Ok(None);
        }
        let mut original_mode = 0u32;
        if unsafe { GetConsoleMode(handle, &mut original_mode) } == 0 {
            return Ok(None);
        }
        // Raw input plus VT passthrough. Window and mouse console events are
        // disabled because the host uses VT sequences for mouse reporting.
        let raw = original_mode & !(0x1 | 0x2 | 0x4 | 0x8 | 0x10);
        let mode = raw | ENABLE_VIRTUAL_TERMINAL_INPUT;
        if unsafe { SetConsoleMode(handle, mode) } == 0 {
            return Ok(None);
        }
        let reader = ConsoleReader::start(handle).inspect_err(|_| {
            // SAFETY: restore the mode if the worker could not be started.
            unsafe { SetConsoleMode(handle, original_mode) };
        })?;
        let last_size = crossterm::terminal::size().unwrap_or((80, 24));
        Ok(Some(Self {
            handle,
            original_mode,
            last_size,
            parser: InputParser::new(),
            pending: VecDeque::new(),
            notices: VecDeque::new(),
            reader: Some(reader),
        }))
    }

    fn collect_notices(&mut self) {
        while let Some(notice) = self.parser.take_notice() {
            self.notices.push_back(notice);
        }
    }

    fn advance_parser(&mut self) {
        let events = self.parser.advance_at(Instant::now());
        self.pending.extend(events);
        self.collect_notices();
    }

    fn check_resize(&mut self) {
        if let Ok(size) = crossterm::terminal::size() {
            if size != self.last_size {
                self.last_size = size;
                self.pending.push_back(Event::Resize(size.0, size.1));
            }
        }
    }

    fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        use std::sync::mpsc::RecvTimeoutError;

        let start = Instant::now();
        loop {
            self.check_resize();
            self.advance_parser();
            if !self.pending.is_empty() {
                return Ok(true);
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(false);
            }
            let now = Instant::now();
            let wait = self.parser.deadline().map_or(remaining, |deadline| {
                deadline.saturating_duration_since(now).min(remaining)
            });
            match self.reader.as_ref().unwrap().bytes.recv_timeout(wait) {
                Ok(bytes) => {
                    let events = self.parser.push_at(&bytes?, Instant::now());
                    self.pending.extend(events);
                    self.collect_notices();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                }
            }
        }
    }

    fn read(&mut self) -> io::Result<Event> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(event);
            }
            self.poll(Duration::from_millis(50))?;
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsInput {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
        if let Some(reader) = self.reader.take() {
            reader.stop();
        }
        unsafe {
            SetConsoleMode(self.handle, self.original_mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventKind;

    fn parse_chunks(chunks: &[&[u8]]) -> Vec<Event> {
        let base = Instant::now();
        let mut parser = InputParser::new();
        let mut events = Vec::new();
        for (index, chunk) in chunks.iter().enumerate() {
            events.extend(parser.push_at(chunk, base + Duration::from_millis(index as u64)));
        }
        events
    }

    fn timed(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn key_pairs(events: &[Event]) -> Vec<(KeyCode, KeyModifiers)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::Key(key) => Some((key.code, key.modifiers)),
                _ => None,
            })
            .collect()
    }

    fn paste_text(events: &[Event]) -> Option<&str> {
        match events {
            [Event::Paste(text)] => Some(text),
            _ => None,
        }
    }

    #[test]
    fn lone_escape_resolves_after_bounded_interval() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        assert!(parser.push_at(b"\x1b", base).is_empty());
        assert!(matches!(
            parser.deadline(),
            Some(deadline) if deadline == base + ESCAPE_DISAMBIGUATION
        ));
        assert!(parser
            .advance_at(base + ESCAPE_DISAMBIGUATION - Duration::from_millis(1))
            .is_empty());
        let events = parser.advance_at(base + ESCAPE_DISAMBIGUATION);
        assert_eq!(key_pairs(&events), vec![(KeyCode::Esc, KeyModifiers::NONE)]);
        assert!(parser.deadline().is_none());
    }

    #[test]
    fn escape_then_printable_before_timeout_is_alt_modified() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        assert!(parser.push_at(b"\x1b", base).is_empty());
        let events = parser.push_at(b"x", timed(base, 10));
        assert_eq!(
            key_pairs(&events),
            vec![(KeyCode::Char('x'), KeyModifiers::ALT)]
        );
    }

    #[test]
    fn escape_then_printable_after_timeout_is_two_unmodified_events() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        assert!(parser.push_at(b"\x1b", base).is_empty());
        let events = parser.push_at(
            b"x",
            base + ESCAPE_DISAMBIGUATION + Duration::from_millis(1),
        );
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Esc, KeyModifiers::NONE),
                (KeyCode::Char('x'), KeyModifiers::NONE),
            ]
        );

        let mut expired = InputParser::new();
        assert!(expired.push_at(b"\x1b", base).is_empty());
        assert_eq!(
            key_pairs(&expired.advance_at(base + ESCAPE_DISAMBIGUATION)),
            vec![(KeyCode::Esc, KeyModifiers::NONE)]
        );
        assert_eq!(
            key_pairs(&expired.push_at(b"y", timed(base, 200))),
            vec![(KeyCode::Char('y'), KeyModifiers::NONE)]
        );

        let mut multibyte = InputParser::new();
        assert!(multibyte.push_at(b"\x1b", base).is_empty());
        assert!(multibyte.push_at(&[0xc3], timed(base, 10)).is_empty());
        let events = multibyte.advance_at(base + ESCAPE_DISAMBIGUATION);
        assert_eq!(key_pairs(&events), vec![(KeyCode::Esc, KeyModifiers::NONE)]);
        assert_eq!(
            key_pairs(&multibyte.push_at(&[0xa9], timed(base, 100))),
            vec![(KeyCode::Char('é'), KeyModifiers::NONE)]
        );
    }

    #[test]
    fn double_escape_is_not_collapsed() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        let first = parser.push_at(b"\x1b\x1b", base);
        assert_eq!(key_pairs(&first), vec![(KeyCode::Esc, KeyModifiers::NONE)]);
        let second = parser.advance_at(base + ESCAPE_DISAMBIGUATION);
        assert_eq!(key_pairs(&second), vec![(KeyCode::Esc, KeyModifiers::NONE)]);
    }

    #[test]
    fn escape_followed_by_complete_arrow_preserves_both_events() {
        let events = parse_chunks(&[b"\x1b\x1b[A"]);
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Esc, KeyModifiers::NONE),
                (KeyCode::Up, KeyModifiers::NONE),
            ]
        );

        let base = Instant::now();
        let mut split = InputParser::new();
        assert!(split.push_at(b"\x1b", base).is_empty());
        let events = split.push_at(b"\x1b[A", timed(base, 5));
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Esc, KeyModifiers::NONE),
                (KeyCode::Up, KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn valid_sequences_fragmented_across_reads_are_preserved() {
        let events = parse_chunks(&[b"\x1b", b"[", b"1;", b"5", b"C", b"\x1b", b"O", b"P"]);
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Right, KeyModifiers::CONTROL),
                (KeyCode::F(1), KeyModifiers::NONE),
            ]
        );

        let base = Instant::now();
        let mut parser = InputParser::new();
        assert!(parser.push_at(b"\x1b", base).is_empty());
        assert!(parser.push_at(b"[", timed(base, 10)).is_empty());
        assert!(parser.advance_at(base + Duration::from_secs(2)).is_empty());
        let events = parser.push_at(b"1;5D", base + Duration::from_secs(2));
        assert_eq!(
            key_pairs(&events),
            vec![(KeyCode::Left, KeyModifiers::CONTROL)]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_terminal_win32_key_records_after_codex_exit() {
        // F12, a, and Alt+Shift+Q captured in the affected foreground tab.
        let events = parse_chunks(&[
            b"\x1b[123;88;0;1;32;1_\x1b[123;88;0;0;32;1_",
            b"\x1b[65;30;97;1;",
            b"32;1_\x1b[65;30;97;0;32;1_",
            b"\x1b[18;56;0;1;34;1_\x1b[16;42;0;1;50;1_",
            b"\x1b[81;16;81;1;50;1_\x1b[81;16;81;0;50;1_",
            b"\x1b[<0;2;3M",
        ]);
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::F(12), KeyModifiers::NONE),
                (KeyCode::Char('a'), KeyModifiers::NONE),
                (KeyCode::Char('Q'), KeyModifiers::ALT | KeyModifiers::SHIFT),
            ]
        );
        assert!(matches!(events.last(), Some(Event::Mouse(_))));
    }

    #[cfg(windows)]
    #[test]
    fn win32_keys_preserve_control_and_unicode_text() {
        let events = parse_chunks(&[
            b"\x1b[67;46;3;1;8;1_\x1b[13;28;13;1;0;1_",
            b"\x1b[231;0;55357;1;0;1_\x1b[231;0;56832;1;0;1_",
        ]);
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Char('c'), KeyModifiers::CONTROL),
                (KeyCode::Enter, KeyModifiers::NONE),
                (KeyCode::Char('😀'), KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn malformed_csi_followed_by_valid_csi_recovers() {
        assert_eq!(
            key_pairs(&parse_chunks(&[b"\x1b[\x1b[A"])),
            vec![(KeyCode::Up, KeyModifiers::NONE)]
        );
        assert_eq!(
            key_pairs(&parse_chunks(&[b"\x1b[12;\x1b[1;5D"])),
            vec![(KeyCode::Left, KeyModifiers::CONTROL)]
        );
        assert_eq!(
            key_pairs(&parse_chunks(&[b"\x1b[", b"\x1b[A"])),
            vec![(KeyCode::Up, KeyModifiers::NONE)]
        );
        assert_eq!(
            key_pairs(&parse_chunks(&[b"\x1b[ 2A\x1b[B"])),
            vec![(KeyCode::Down, KeyModifiers::NONE)]
        );
    }

    #[test]
    fn unsupported_complete_sequences_preserve_following_ordinary_input() {
        let cases: [&[u8]; 4] = [b"\x1b[?25hok", b"\x1b[999~ab", b"\x1bOZcd", b"\x1b[200xhi"];
        for stream in cases {
            let events = parse_chunks(&[stream]);
            let chars: Vec<_> = key_pairs(&events)
                .into_iter()
                .filter_map(|(code, modifiers)| match code {
                    KeyCode::Char(ch) if modifiers.is_empty() => Some(ch),
                    _ => None,
                })
                .collect();
            assert!(
                chars.len() == 2 && chars.iter().all(|ch| ch.is_ascii_lowercase()),
                "{stream:?} produced {events:?}"
            );
        }
    }

    #[test]
    fn incomplete_control_sequence_buffer_is_bounded_and_recovers() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        parser.max_control_bytes = 16;
        let mut chunk = b"\x1b[".to_vec();
        chunk.extend(std::iter::repeat_n(b'1', 64));
        assert!(parser.push_at(&chunk, base).is_empty());
        assert!(parser.buffer.len() <= parser.max_control_bytes);
        assert!(parser.discarding_control);
        let events = parser.push_at(b"\x1b[A", timed(base, 5));
        assert_eq!(key_pairs(&events), vec![(KeyCode::Up, KeyModifiers::NONE)]);
        assert!(!parser.discarding_control);
    }

    #[test]
    fn unterminated_bracketed_paste_is_bounded_and_rejected() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        parser.max_paste_bytes = 1024;
        let mut payload = b"\x1b[200~".to_vec();
        payload.extend(std::iter::repeat_n(b'a', 600));
        assert!(parser.push_at(&payload, base).is_empty());
        assert!(parser.take_notice().is_none());
        let mut more = vec![b'b'; 600];
        more.extend_from_slice(b"\x1b[201~ok");
        let events = parser.push_at(&more, timed(base, 10));
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Char('o'), KeyModifiers::NONE),
                (KeyCode::Char('k'), KeyModifiers::NONE),
            ]
        );
        let notice = parser.take_notice().expect("rejection notice");
        assert!(notice.contains("Paste rejected"), "{notice}");
        assert!(!events.iter().any(|event| matches!(event, Event::Paste(_))));
    }

    #[test]
    fn oversized_paste_rejection_recovers_for_following_input_and_paste() {
        let base = Instant::now();
        let mut parser = InputParser::new();
        parser.max_paste_bytes = 64;
        let mut stream = b"\x1b[200~".to_vec();
        stream.extend(std::iter::repeat_n(b'x', 100));
        stream.extend_from_slice(b"\x1b[201~ok\x1b[200~good\x1b[201~");
        let mut events = Vec::new();
        let mut notices = Vec::new();
        for (index, chunk) in stream.chunks(7).enumerate() {
            let new = parser.push_at(chunk, timed(base, index as u64 * 5));
            events.extend(new);
            while let Some(notice) = parser.take_notice() {
                notices.push(notice);
            }
        }
        assert_eq!(
            key_pairs(&events),
            vec![
                (KeyCode::Char('o'), KeyModifiers::NONE),
                (KeyCode::Char('k'), KeyModifiers::NONE),
            ]
        );
        assert!(events.contains(&Event::Paste("good".into())));
        assert_eq!(events.len(), 3, "{events:?}");
        assert!(!events.iter().any(|event| matches!(
            event,
            Event::Paste(text) if text.contains('x')
        )));
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("Paste rejected"));
    }

    #[test]
    fn large_valid_multiline_paste_preserves_content_without_timeout() {
        let mut payload = String::new();
        for line in 0..10_000 {
            if line % 97 == 0 {
                payload.push('\n');
            }
            payload.push_str(&format!("  line {line:05}\tcafé αβ😀\n"));
        }
        let base = Instant::now();
        let mut parser = InputParser::new();
        let mut stream = b"\x1b[200~".to_vec();
        stream.extend_from_slice(payload.as_bytes());
        stream.extend_from_slice(b"\x1b[201~");
        let mut events = Vec::new();
        for (index, chunk) in stream.chunks(4096).enumerate() {
            events.extend(parser.push_at(chunk, timed(base, index as u64 * 100)));
        }
        assert_eq!(events.len(), 1, "{:?}", events.len());
        match &events[0] {
            Event::Paste(text) => {
                assert_eq!(text, &payload);
                assert!(text.lines().count() >= 10_000);
            }
            other => panic!("expected one paste: {other:?}"),
        }
        assert!(!events.iter().any(|event| matches!(event, Event::Key(_))));
    }

    #[test]
    fn utf8_split_across_read_boundaries_is_preserved() {
        let text = "café αβ😀";
        let bytes = text.as_bytes();
        let chunks: Vec<&[u8]> = bytes.chunks(1).collect();
        let events = parse_chunks(&chunks);
        let chars: Vec<_> = key_pairs(&events)
            .into_iter()
            .map(|(code, modifiers)| match code {
                KeyCode::Char(ch) => {
                    if ch.is_uppercase() {
                        assert_eq!(modifiers, KeyModifiers::SHIFT);
                    }
                    ch
                }
                other => panic!("expected char, got {other:?}"),
            })
            .collect();
        assert_eq!(chars.into_iter().collect::<String>(), text);

        let base = Instant::now();
        let mut parser = InputParser::new();
        assert!(parser.push_at(b"\x1b", base).is_empty());
        assert!(parser.push_at(&[0xc3], timed(base, 5)).is_empty());
        let events = parser.push_at(&[0xa9], timed(base, 10));
        assert_eq!(
            key_pairs(&events),
            vec![(KeyCode::Char('é'), KeyModifiers::ALT)]
        );
    }

    #[test]
    fn bracketed_paste_delimiters_split_across_reads_are_preserved() {
        let events = parse_chunks(&[b"\x1b[2", b"00~abc\x1b[20", b"1~z"]);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(paste_text(&events[..1]), Some("abc"));
        assert_eq!(
            key_pairs(&events[1..]),
            vec![(KeyCode::Char('z'), KeyModifiers::NONE)]
        );
    }

    #[test]
    fn bracketed_paste_is_one_event_across_arbitrary_chunks() {
        let payload = "line one\n\n\tindented café αβ😀\nline two";
        let mut stream = b"\x1b[200~".to_vec();
        stream.extend_from_slice(payload.as_bytes());
        stream.extend_from_slice(b"\x1b[201~");
        for chunk_size in [1, 2, 3, 5, 7, 16, stream.len()] {
            let chunks: Vec<&[u8]> = stream.chunks(chunk_size).collect();
            let events = parse_chunks(&chunks);
            assert_eq!(
                paste_text(&events),
                Some(payload),
                "chunk size {chunk_size}: {events:?}"
            );
        }
        let with_key = parse_chunks(&[b"\x1b[200~abc\x1b[201~x"]);
        assert_eq!(with_key.len(), 2);
        assert_eq!(paste_text(&with_key[..1]), Some("abc"));
    }

    #[test]
    fn long_multiline_paste_is_preserved_and_not_submitted() {
        let block = "  - item café\tαβ😀\n\n\tindented code !@#\n";
        let mut payload = String::new();
        while payload.len() < 50 * 1024 {
            payload.push_str(block);
        }
        let mut stream = b"\x1b[200~".to_vec();
        stream.extend_from_slice(payload.as_bytes());
        stream.extend_from_slice(b"\x1b[201~");
        let chunks: Vec<&[u8]> = stream.chunks(4096).collect();
        let events = parse_chunks(&chunks);
        assert_eq!(events.len(), 1);
        assert_eq!(paste_text(&events), Some(payload.as_str()));
        assert!(!events.iter().any(|event| matches!(event, Event::Key(_))));
    }

    #[test]
    fn ordinary_keys_and_mouse_survive_vt_input() {
        let events = parse_chunks(&[
            b"ab\r\t\x1b[A\x1b[1;5C\x1b[3~\x1bOP",
            b"\x1b[<0;10;5M\x1b[<0;10;5m",
        ]);
        assert_eq!(events.len(), 10, "{events:?}");
        let key = |index: usize| match &events[index] {
            Event::Key(key) => key.clone(),
            other => panic!("expected key at {index}: {other:?}"),
        };
        assert_eq!(key(0).code, KeyCode::Char('a'));
        assert_eq!(key(0).kind, KeyEventKind::Press);
        assert_eq!(key(1).code, KeyCode::Char('b'));
        assert_eq!(key(2).code, KeyCode::Enter);
        assert_eq!(key(3).code, KeyCode::Tab);
        assert_eq!(key(4).code, KeyCode::Up);
        assert_eq!(key(5).code, KeyCode::Right);
        assert_eq!(key(5).modifiers, KeyModifiers::CONTROL);
        assert_eq!(key(6).code, KeyCode::Delete);
        assert_eq!(key(7).code, KeyCode::F(1));
        match &events[8] {
            Event::Mouse(mouse) => {
                assert_eq!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
                assert_eq!((mouse.column, mouse.row), (9, 4));
            }
            other => panic!("expected mouse: {other:?}"),
        }
        match &events[9] {
            Event::Mouse(mouse) => {
                assert_eq!(mouse.kind, MouseEventKind::Up(MouseButton::Left));
                assert_eq!((mouse.column, mouse.row), (9, 4));
            }
            other => panic!("expected mouse: {other:?}"),
        }
    }

    #[test]
    fn focus_and_alternative_mouse_forms_survive_vt_input() {
        let events = parse_chunks(&[b"\x1b[I\x1b[O\x1b[M\x20\x21\x22\x1b[32;2;3M"]);
        assert_eq!(events.len(), 4, "{events:?}");
        assert!(matches!(events[0], Event::FocusGained));
        assert!(matches!(events[1], Event::FocusLost));
        match &events[2] {
            Event::Mouse(mouse) => {
                assert_eq!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
                assert_eq!((mouse.column, mouse.row), (0, 1));
            }
            other => panic!("expected X10 mouse: {other:?}"),
        }
        match &events[3] {
            Event::Mouse(mouse) => {
                assert_eq!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
                assert_eq!((mouse.column, mouse.row), (1, 2));
            }
            other => panic!("expected RXVT mouse: {other:?}"),
        }
    }

    #[test]
    fn supported_modifier_key_sequences_decode() {
        let cases: [(&[u8], KeyCode, KeyModifiers); 17] = [
            (b"\x1b[1;3D", KeyCode::Left, KeyModifiers::ALT),
            (b"\x1b[1;5C", KeyCode::Right, KeyModifiers::CONTROL),
            (
                b"\x1b[1;6D",
                KeyCode::Left,
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            ),
            (b"\x1b[1;2A", KeyCode::Up, KeyModifiers::SHIFT),
            (b"\x1b[1;2B", KeyCode::Down, KeyModifiers::SHIFT),
            (b"\x1b[1;5H", KeyCode::Home, KeyModifiers::CONTROL),
            (b"\x1b[1;5F", KeyCode::End, KeyModifiers::CONTROL),
            (b"\x1b[1;2H", KeyCode::Home, KeyModifiers::SHIFT),
            (b"\x1b[1;2F", KeyCode::End, KeyModifiers::SHIFT),
            (b"\x1b[5;2~", KeyCode::PageUp, KeyModifiers::SHIFT),
            (b"\x1b[Z", KeyCode::BackTab, KeyModifiers::SHIFT),
            (b"\x1bx", KeyCode::Char('x'), KeyModifiers::ALT),
            (b"\x1b\x7f", KeyCode::Backspace, KeyModifiers::ALT),
            (b"\x08", KeyCode::Backspace, KeyModifiers::CONTROL),
            (b"\x0a", KeyCode::Char('j'), KeyModifiers::CONTROL),
            (b"\x0d", KeyCode::Enter, KeyModifiers::NONE),
            (b"\x1b[1;2P", KeyCode::F(1), KeyModifiers::SHIFT),
        ];
        for (bytes, code, modifiers) in cases {
            let events = parse_chunks(&[bytes]);
            assert_eq!(
                key_pairs(&events),
                vec![(code, modifiers)],
                "{bytes:?} produced {events:?}"
            );
        }
    }
}
