//! Host terminal input for gevh.
//!
//! Unix delegates to Crossterm. On Windows, Crossterm reads legacy console
//! input records, which turns a bracketed paste into individual key records
//! (including Enter for newlines) and never emits `Event::Paste`. When the
//! Windows console supports virtual-terminal input, read the VT byte stream
//! directly so bracketed paste boundaries and payload bytes survive intact.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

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
}

#[derive(Default)]
struct PasteState {
    data: Vec<u8>,
    scan: usize,
}

/// Incremental parser for the VT input stream received from a host terminal.
#[derive(Default)]
pub(crate) struct InputParser {
    buffer: Vec<u8>,
    paste: Option<PasteState>,
    events: VecDeque<Event>,
}

impl InputParser {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<Event> {
        if self.paste.is_some() {
            self.feed_paste(bytes);
        } else {
            self.buffer.extend_from_slice(bytes);
        }
        self.process();
        self.events.drain(..).collect()
    }

    fn feed_paste(&mut self, bytes: &[u8]) {
        let Some(paste) = self.paste.as_mut() else {
            self.buffer.extend_from_slice(bytes);
            return;
        };
        paste.data.extend_from_slice(bytes);
        let start = paste.scan.min(paste.data.len());
        let terminator = b"\x1b[201~";
        if let Some(relative) = find_subslice(&paste.data[start..], terminator) {
            let pos = start + relative;
            let data = std::mem::take(&mut paste.data);
            let payload = String::from_utf8_lossy(&data[..pos]).into_owned();
            let remainder = data[pos + terminator.len()..].to_vec();
            self.paste = None;
            self.events.push_back(Event::Paste(payload));
            self.buffer.extend_from_slice(&remainder);
        } else {
            paste.scan = paste.data.len().saturating_sub(terminator.len() - 1);
        }
    }

    fn process(&mut self) {
        loop {
            if self.paste.is_some() {
                if self.buffer.is_empty() {
                    break;
                }
                let bytes = std::mem::take(&mut self.buffer);
                self.feed_paste(&bytes);
                continue;
            }
            if self.buffer.is_empty() {
                break;
            }
            match parse_one(&self.buffer) {
                Step::NeedMore => break,
                Step::Drop(count) => {
                    self.buffer.drain(..count.max(1));
                }
                Step::Event(count, event) => {
                    self.buffer.drain(..count);
                    self.events.push_back(event);
                }
                Step::EnterPaste(count) => {
                    self.buffer.drain(..count);
                    self.paste = Some(PasteState::default());
                }
            }
        }
    }
}

enum Step {
    NeedMore,
    Drop(usize),
    Event(usize, Event),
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
            Plain::Invalid(count) => Step::Drop(count),
            Plain::Key(count, event) => Step::Event(count, event),
        },
    }
}

fn parse_escape(buffer: &[u8]) -> Step {
    if buffer.len() == 1 {
        return Step::NeedMore;
    }
    match buffer[1] {
        b'[' => parse_csi(buffer),
        b'O' => {
            if buffer.len() < 3 {
                return Step::NeedMore;
            }
            let code = match buffer[2] {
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
            };
            match code {
                Some(code) => Step::Event(3, key(code, KeyModifiers::NONE)),
                None => Step::Drop(3),
            }
        }
        0x1b => Step::Event(2, key(KeyCode::Esc, KeyModifiers::NONE)),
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

fn parse_csi(buffer: &[u8]) -> Step {
    if buffer.len() < 3 {
        return Step::NeedMore;
    }
    // X10 mouse is ESC [ M followed by three raw bytes; M is also a CSI final.
    if buffer[2] == b'M' {
        if buffer.len() < 6 {
            return Step::NeedMore;
        }
        return match parse_normal_mouse(&buffer[..6]) {
            Some(mouse) => Step::Event(6, Event::Mouse(mouse)),
            None => Step::Drop(6),
        };
    }
    let Some(end) = buffer[2..]
        .iter()
        .position(|byte| (0x40..=0x7e).contains(byte))
        .map(|index| index + 3)
    else {
        return Step::NeedMore;
    };
    let sequence = &buffer[..end];
    if sequence == b"\x1b[200~" {
        return Step::EnterPaste(end);
    }
    let final_byte = sequence[sequence.len() - 1];
    let body = &sequence[2..sequence.len() - 1];
    match final_byte {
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
        b'Z' => Step::Event(end, key(KeyCode::BackTab, KeyModifiers::SHIFT)),
        b'~' => match parse_special_key(body) {
            Some((code, modifiers)) => Step::Event(end, key(code, modifiers)),
            None => Step::Drop(end),
        },
        b'I' => Step::Event(end, Event::FocusGained),
        b'O' => Step::Event(end, Event::FocusLost),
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
        let last_size = crossterm::terminal::size().unwrap_or((80, 24));
        Ok(Some(Self {
            handle,
            original_mode,
            last_size,
            parser: InputParser::new(),
            pending: VecDeque::new(),
        }))
    }

    fn check_resize(&mut self) {
        if let Ok(size) = crossterm::terminal::size() {
            if size != self.last_size {
                self.last_size = size;
                self.pending.push_back(Event::Resize(size.0, size.1));
            }
        }
    }

    fn read_available(&mut self) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::ReadFile;
        let mut buffer = [0u8; 4096];
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                self.handle,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(());
            }
            return Err(error);
        }
        if read > 0 {
            let events = self.parser.push(&buffer[..read as usize]);
            self.pending.extend(events);
        }
        Ok(())
    }

    fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        self.check_resize();
        if !self.pending.is_empty() {
            return Ok(true);
        }
        let start = std::time::Instant::now();
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            let millis = if remaining.is_zero() {
                0
            } else {
                remaining.as_millis().min(u128::from(u32::MAX)) as u32
            };
            let result = unsafe { WaitForSingleObject(self.handle, millis) };
            if result == WAIT_OBJECT_0 {
                self.read_available()?;
                self.check_resize();
                if !self.pending.is_empty() {
                    return Ok(true);
                }
            } else if result == WAIT_TIMEOUT {
                self.check_resize();
                return Ok(!self.pending.is_empty());
            } else {
                return Err(io::Error::last_os_error());
            }
            if !remaining.is_zero() && start.elapsed() >= timeout {
                self.check_resize();
                return Ok(!self.pending.is_empty());
            }
        }
    }

    fn read(&mut self) -> io::Result<Event> {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        loop {
            self.check_resize();
            if let Some(event) = self.pending.pop_front() {
                return Ok(event);
            }
            let result = unsafe { WaitForSingleObject(self.handle, u32::MAX) };
            if result == WAIT_OBJECT_0 {
                self.read_available()?;
            } else {
                return Err(io::Error::last_os_error());
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsInput {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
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
        let mut parser = InputParser::new();
        let mut events = Vec::new();
        for chunk in chunks {
            events.extend(parser.push(chunk));
        }
        events
    }

    fn paste_text(events: &[Event]) -> Option<&str> {
        match events {
            [Event::Paste(text)] => Some(text),
            _ => None,
        }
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
}
