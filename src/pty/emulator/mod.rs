//! Narrow terminal emulation boundary for `PtyTab`.
//!
//! The PTY reader owns an `Emulator` under a mutex. This boundary accepts raw
//! terminal bytes, returns emulator-generated PTY replies, resizes and scrolls,
//! and exposes normalized screen cells, cursor state and input modes. Backend
//! types and implementation details stay in the private backend module.

use ratatui::style::Color;

mod alacritty;

use alacritty::Engine as Backend;

#[cfg(test)]
mod tests;

pub(crate) const SCROLLBACK: usize = 2000;

/// Hard bounds for a plain-text screen capture. Oversized geometry, work or
/// text is reported as an error, never truncated.
///
/// The geometry dimensions and cell count independently bound the emulator
/// grid scan (including blank screens), while the text-byte bound also bounds
/// combining-character inspection because validation stops at the first
/// character that would exceed the remaining text budget.
pub const MAX_CAPTURE_COLUMNS: usize = 4096;
pub const MAX_CAPTURE_ROWS: usize = 2048;
pub const MAX_CAPTURE_CELLS: usize = 2 * 1024 * 1024;
pub const MAX_CAPTURE_TEXT_BYTES: usize = 4 * 1024 * 1024;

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
    revision: u64,
}

impl Emulator {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            backend: Backend::with_history(rows, cols, SCROLLBACK),
            revision: 0,
        }
    }

    #[cfg(test)]
    pub fn with_history(rows: u16, cols: u16, history: usize) -> Self {
        Self {
            backend: Backend::with_history(rows, cols, history),
            revision: 0,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.backend.feed(bytes);
        if !bytes.is_empty() {
            self.revision += 1;
        }
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        self.backend.take_replies()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.backend.resize(cols, rows);
        self.revision += 1;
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

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn live_snapshot(&self, max_cells: usize, max_text_bytes: usize) -> Option<ScreenSnapshot> {
        self.backend.live_snapshot(max_cells, max_text_bytes)
    }

    pub fn capture_text(&self) -> Result<ScreenText, TextCaptureError> {
        self.backend.capture_text()
    }

    #[cfg(test)]
    pub fn capture_text_with_limits(
        &self,
        max_columns: usize,
        max_rows: usize,
        max_text_bytes: usize,
    ) -> Result<ScreenText, TextCaptureError> {
        self.backend.capture_text_with_limits(
            max_columns,
            max_rows,
            max_columns.saturating_mul(max_rows),
            max_text_bytes,
        )
    }

    #[cfg(test)]
    pub fn capture_text_with_bounds(
        &self,
        max_columns: usize,
        max_rows: usize,
        max_cells: usize,
        max_text_bytes: usize,
    ) -> Result<ScreenText, TextCaptureError> {
        self.backend
            .capture_text_with_limits(max_columns, max_rows, max_cells, max_text_bytes)
    }
}

/// Plain-text capture of the live visible screen, independent of the display
/// scroll offset and without styling or selection state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenText {
    pub rows: Vec<ScreenTextRow>,
    pub dimensions: TextDimensions,
    pub cursor: TextCursor,
    pub alternate: bool,
}

/// One physical screen row. `wrapped` reports that the row soft-wraps into the
/// next row instead of ending at a hard line boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenTextRow {
    pub text: String,
    pub wrapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextDimensions {
    pub columns: u16,
    pub rows: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextCursor {
    pub column: u16,
    pub row: u16,
    pub visible: bool,
}

/// Observable capture failure. Unavailable emulator state is reported rather
/// than returning a blank screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextCaptureError {
    EmulatorUnavailable,
    GeometryLimit {
        columns: usize,
        rows: usize,
        max_columns: usize,
        max_rows: usize,
    },
    CellLimitExceeded {
        columns: usize,
        rows: usize,
        cells: usize,
        max_cells: usize,
    },
    TextLimitExceeded {
        limit_bytes: usize,
    },
    AllocationFailed {
        requested_bytes: usize,
    },
}

impl std::fmt::Display for TextCaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmulatorUnavailable => f.write_str("terminal emulator state is unavailable"),
            Self::GeometryLimit {
                columns,
                rows,
                max_columns,
                max_rows,
            } => write!(
                f,
                "terminal capture {columns}x{rows} exceeds the {max_columns}x{max_rows} geometry limit"
            ),
            Self::CellLimitExceeded {
                columns,
                rows,
                cells,
                max_cells,
            } => write!(
                f,
                "terminal capture {columns}x{rows} ({cells} cells) exceeds the {max_cells}-cell work limit"
            ),
            Self::TextLimitExceeded { limit_bytes } => {
                write!(f, "terminal capture exceeds the {limit_bytes}-byte text limit")
            }
            Self::AllocationFailed { requested_bytes } => {
                write!(f, "terminal capture could not allocate {requested_bytes} bytes")
            }
        }
    }
}

impl std::error::Error for TextCaptureError {}

#[derive(Default)]
pub struct ScreenSnapshot {
    pub lines: Vec<Vec<Cell>>,
    pub cursor: Option<(u16, u16)>,
    pub scrollback: u16,
    pub history: u16,
}

/// One screen cell, already resolved to a ratatui colour.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Cell {
    #[serde(rename = "t")]
    pub text: String,
    #[serde(
        serialize_with = "serialize_frame_color",
        deserialize_with = "deserialize_frame_color"
    )]
    pub fg: Color,
    #[serde(
        serialize_with = "serialize_frame_background",
        deserialize_with = "deserialize_frame_background"
    )]
    pub bg: Option<Color>,
    #[serde(
        rename = "m",
        serialize_with = "serialize_frame_modifiers",
        deserialize_with = "deserialize_frame_modifiers"
    )]
    pub modifiers: ratatui::style::Modifier,
    #[serde(rename = "w")]
    pub wide: bool,
    #[serde(rename = "wc")]
    pub wide_cont: bool,
    #[serde(rename = "s")]
    pub selected: bool,
}

fn frame_color(color: Color) -> u32 {
    match color {
        Color::Black => 0,
        Color::Red => 1,
        Color::Green => 2,
        Color::Yellow => 3,
        Color::Blue => 4,
        Color::Magenta => 5,
        Color::Cyan => 6,
        Color::Gray => 7,
        Color::DarkGray => 8,
        Color::LightRed => 9,
        Color::LightGreen => 10,
        Color::LightYellow => 11,
        Color::LightBlue => 12,
        Color::LightMagenta => 13,
        Color::LightCyan => 14,
        Color::White => 15,
        Color::Reset => 16,
        Color::Indexed(index) => 17 + u32::from(index),
        Color::Rgb(r, g, b) => 273 + u32::from_be_bytes([0, r, g, b]),
    }
}

fn decode_frame_color<E: serde::de::Error>(value: u32) -> Result<Color, E> {
    match value {
        0..=15 => Ok(indexed_color(value as u8)),
        16 => Ok(Color::Reset),
        17..=272 => Ok(Color::Indexed((value - 17) as u8)),
        273..=16_777_488 => Ok(Color::from_u32(value - 273)),
        _ => Err(E::custom("invalid frame color")),
    }
}

pub(crate) fn deserialize_frame_color<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Color, D::Error> {
    decode_frame_color(serde::Deserialize::deserialize(de)?)
}

fn deserialize_frame_background<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<Color>, D::Error> {
    let value: Option<u32> = serde::Deserialize::deserialize(de)?;
    value.map(decode_frame_color).transpose()
}

pub(crate) fn deserialize_frame_modifiers<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<ratatui::style::Modifier, D::Error> {
    let bits = serde::Deserialize::deserialize(de)?;
    ratatui::style::Modifier::from_bits(bits)
        .ok_or_else(|| serde::de::Error::custom("invalid frame modifier bits"))
}

#[cfg(test)]
#[test]
fn screen_frame_color_encodes_named_indexed_and_rgb_without_aliases() {
    for index in 0..16 {
        let color = indexed_color(index);
        assert_eq!(frame_color(color), u32::from(index));
        assert_eq!(
            decode_frame_color::<serde_json::Error>(frame_color(color)).unwrap(),
            color
        );
    }
    assert_eq!(frame_color(Color::Reset), 16);
    assert_eq!(
        decode_frame_color::<serde_json::Error>(16).unwrap(),
        Color::Reset
    );
    for index in 0..=u8::MAX {
        let color = Color::Indexed(index);
        assert_eq!(frame_color(color) - 17, u32::from(index));
        assert_eq!(
            decode_frame_color::<serde_json::Error>(frame_color(color)).unwrap(),
            color
        );
    }
    for rgb in [0, 0xFF_FFFF, 0x01_A2_B3] {
        let color = Color::from_u32(rgb);
        assert_eq!(frame_color(color) - 273, rgb);
        assert_eq!(
            decode_frame_color::<serde_json::Error>(frame_color(color)).unwrap(),
            color
        );
    }
    let cell = Cell {
        fg: Color::Indexed(3),
        bg: Some(Color::Rgb(1, 2, 3)),
        modifiers: ratatui::style::Modifier::REVERSED,
        ..Cell::blank()
    };
    let wire = serde_json::to_value(&cell).unwrap();
    assert_eq!(
        wire,
        serde_json::json!({"t":" ", "fg":20, "bg":66324, "m":64, "w":false, "wc":false, "s":false})
    );
    let decoded: Cell = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded.fg, cell.fg);
    assert_eq!(decoded.bg, cell.bg);
    assert_eq!(decoded.modifiers, cell.modifiers);
}

pub(crate) fn serialize_frame_color<S: serde::Serializer>(
    color: &Color,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(frame_color(*color))
}

fn serialize_frame_background<S: serde::Serializer>(
    color: &Option<Color>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match color {
        Some(color) => serializer.serialize_some(&frame_color(*color)),
        None => serializer.serialize_none(),
    }
}

pub(crate) fn serialize_frame_modifiers<S: serde::Serializer>(
    modifiers: &ratatui::style::Modifier,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_u16(modifiers.bits())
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
