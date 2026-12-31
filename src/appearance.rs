use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Default)]
pub enum Theme {
    #[default]
    Slate,
    Ocean,
    Forest,
    Plum,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Color,
    pub surface: Color,
    pub raised: Color,
    pub border: Color,
    pub muted: Color,
    pub accent: Color,
    pub link: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Input,
    Medium,
    Output,
}

/// Fixed prototype transcript palette used only by Detail content, independent
/// of the application theme.
pub(crate) struct DetailPalette;

impl DetailPalette {
    pub(crate) const HEADER: Color = Color::Rgb(88, 224, 138);
    pub(crate) const BODY: Color = Color::Rgb(245, 247, 250);
    pub(crate) const USER_BODY: Color = Color::Rgb(31, 41, 55);
    pub(crate) const PINK: Color = Color::Rgb(244, 114, 182);
    pub(crate) const BLUE: Color = Color::Rgb(125, 211, 252);
    pub(crate) const YELLOW: Color = Color::Rgb(250, 204, 21);
    pub(crate) const DIM: Color = Color::Rgb(124, 132, 147);
    pub(crate) const REFERENCE: Color = Color::Rgb(168, 176, 191);
    pub(crate) const RED: Color = Color::Rgb(255, 85, 85);
    pub(crate) const GREEN: Color = Color::Rgb(88, 224, 138);
    pub(crate) const SESSION_BG: Color = Color::Rgb(185, 28, 28);
    pub(crate) const ROUND_BG: Color = Color::Rgb(22, 121, 74);
    pub(crate) const COMMAND_BG: Color = Color::Rgb(31, 41, 55);
    pub(crate) const USER_BG: Color = Color::Rgb(250, 204, 21);

    pub(crate) fn body() -> Style {
        Style::new().fg(Self::BODY)
    }

    pub(crate) fn header() -> Style {
        Style::new().fg(Self::HEADER).add_modifier(Modifier::BOLD)
    }

    pub(crate) fn summary_header() -> Style {
        Style::new().fg(Self::BODY).add_modifier(Modifier::BOLD)
    }

    pub(crate) fn round_banner() -> Style {
        Style::new()
            .fg(Color::Rgb(255, 255, 255))
            .bg(Self::ROUND_BG)
            .add_modifier(Modifier::BOLD)
    }

    pub(crate) fn round_banner_text() -> Style {
        Style::new()
            .fg(Color::Rgb(255, 255, 255))
            .add_modifier(Modifier::BOLD)
    }

    pub(crate) fn round_duration() -> Style {
        Style::new()
            .fg(Self::REFERENCE)
            .add_modifier(Modifier::ITALIC)
    }

    pub(crate) fn dim() -> Style {
        Style::new().fg(Self::DIM)
    }

    pub(crate) fn reference() -> Style {
        Style::new().fg(Self::REFERENCE)
    }

    pub(crate) fn call_reference() -> Style {
        Style::new()
            .fg(Self::DIM)
            .add_modifier(Modifier::ITALIC | Modifier::UNDERLINED)
    }

    pub(crate) fn pink() -> Style {
        Style::new().fg(Self::PINK).add_modifier(Modifier::BOLD)
    }

    pub(crate) fn blue() -> Style {
        Style::new().fg(Self::BLUE)
    }

    pub(crate) fn yellow() -> Style {
        Style::new().fg(Self::YELLOW)
    }

    pub(crate) fn green() -> Style {
        Style::new().fg(Self::GREEN)
    }

    pub(crate) fn red() -> Style {
        Style::new().fg(Self::RED)
    }

    pub(crate) fn user_label() -> Style {
        Style::new().fg(Self::YELLOW)
    }

    pub(crate) fn user_body() -> Style {
        Style::new().fg(Self::USER_BODY).bg(Self::USER_BG)
    }

    pub(crate) fn session_badge() -> Style {
        Style::new()
            .fg(Color::Rgb(255, 255, 255))
            .bg(Self::SESSION_BG)
            .add_modifier(Modifier::BOLD)
    }

    pub(crate) fn command_block() -> Style {
        Style::new().bg(Self::COMMAND_BG)
    }
}

impl Palette {
    pub(crate) fn duration_selection(&self) -> Color {
        tint(Color::Rgb(255, 255, 255), self.surface, 0.03)
    }

    pub(crate) fn interval(&self, group: usize, tone: Tone) -> Color {
        use Color::Rgb;
        const HUES: [Color; 5] = [
            Rgb(137, 181, 219),
            Rgb(176, 190, 129),
            Rgb(224, 175, 115),
            Rgb(183, 159, 218),
            Rgb(218, 150, 160),
        ];
        self.shade(HUES[group % HUES.len()], tone)
    }

    pub(crate) fn neutral(&self, tone: Tone) -> Color {
        self.shade(Color::Rgb(181, 181, 181), tone)
    }

    fn shade(&self, hue: Color, tone: Tone) -> Color {
        use Color::Rgb;
        let mid = tint(hue, self.surface, 0.08);
        match tone {
            Tone::Input => tint(mid, self.surface, 0.15),
            Tone::Medium => mid,
            Tone::Output => tint(mid, Rgb(255, 255, 255), 0.22),
        }
    }
}

pub(crate) fn tint(c: Color, toward: Color, t: f32) -> Color {
    match (c, toward) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        (c, _) => c,
    }
}

impl Theme {
    pub fn next(self) -> Self {
        match self {
            Self::Slate => Self::Ocean,
            Self::Ocean => Self::Forest,
            Self::Forest => Self::Plum,
            Self::Plum => Self::Slate,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Slate => "Slate",
            Self::Ocean => "Ocean",
            Self::Forest => "Forest",
            Self::Plum => "Plum",
        }
    }

    pub fn palette(self) -> Palette {
        use Color::Rgb;
        let (background, surface, raised, border, muted, accent, link) = match self {
            Self::Slate => (
                Rgb(8, 9, 13),
                Rgb(30, 32, 44),
                Rgb(50, 54, 68),
                Rgb(150, 158, 182),
                Rgb(122, 129, 148),
                Rgb(255, 214, 102),
                Rgb(120, 200, 255),
            ),
            Self::Ocean => (
                Rgb(8, 20, 31),
                Rgb(17, 37, 54),
                Rgb(26, 60, 82),
                Rgb(129, 182, 212),
                Rgb(128, 165, 185),
                Rgb(100, 222, 232),
                Rgb(117, 211, 255),
            ),
            Self::Forest => (
                Rgb(10, 23, 16),
                Rgb(23, 42, 32),
                Rgb(37, 66, 48),
                Rgb(145, 185, 154),
                Rgb(136, 170, 147),
                Rgb(182, 230, 121),
                Rgb(127, 221, 175),
            ),
            Self::Plum => (
                Rgb(25, 15, 31),
                Rgb(43, 26, 52),
                Rgb(70, 43, 81),
                Rgb(190, 156, 201),
                Rgb(172, 143, 183),
                Rgb(246, 163, 219),
                Rgb(208, 174, 255),
            ),
        };
        Palette {
            background,
            surface,
            raised,
            border,
            muted,
            accent,
            link,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorChoice {
    #[default]
    Default,
    Blue,
    Green,
    Amber,
    Purple,
    Teal,
    Sky,
    Rose,
    Coral,
    Lavender,
    Mint,
    Gold,
    NeonCyan,
    ElectricBlue,
    Lime,
    BrightYellow,
    HotPink,
    VividOrange,
    NeonViolet,
    Scarlet,
    Black,
    DarkGray,
    White,
}

impl ColorChoice {
    const GREEN: Color = Color::Rgb(149, 224, 171);
    pub const BRICKS: &[Self] = &[
        Self::Default,
        Self::Blue,
        Self::Green,
        Self::Amber,
        Self::Purple,
        Self::Teal,
        Self::Sky,
        Self::Rose,
        Self::Coral,
        Self::Lavender,
        Self::Mint,
        Self::Gold,
    ];
    pub const HIGHLIGHTS: &[Self] = &[
        Self::Default,
        Self::Blue,
        Self::Green,
        Self::Amber,
        Self::Purple,
        Self::NeonCyan,
        Self::ElectricBlue,
        Self::Lime,
        Self::BrightYellow,
        Self::HotPink,
        Self::VividOrange,
        Self::NeonViolet,
        Self::Scarlet,
    ];
    pub const BACKGROUNDS: &[Self] = &[
        Self::Default,
        Self::Blue,
        Self::Green,
        Self::Amber,
        Self::Purple,
        Self::Black,
        Self::DarkGray,
        Self::White,
    ];

    pub fn next(self, choices: &[Self]) -> Self {
        let index = choices
            .iter()
            .position(|&choice| choice == self)
            .unwrap_or_default();
        choices[(index + 1) % choices.len()]
    }

    fn preset(self) -> (&'static str, Option<Color>) {
        use Color::Rgb;
        match self {
            Self::Default => ("Default", None),
            Self::Blue => ("Blue", Some(Rgb(140, 205, 255))),
            Self::Green => ("Green", Some(Self::GREEN)),
            Self::Amber => ("Amber", Some(Rgb(255, 205, 125))),
            Self::Purple => ("Purple", Some(Rgb(213, 177, 255))),
            Self::Teal => ("Teal", Some(Rgb(86, 201, 196))),
            Self::Sky => ("Sky", Some(Rgb(132, 227, 255))),
            Self::Rose => ("Rose", Some(Rgb(239, 154, 193))),
            Self::Coral => ("Coral", Some(Rgb(251, 157, 137))),
            Self::Lavender => ("Lavender", Some(Rgb(189, 191, 255))),
            Self::Mint => ("Mint", Some(Rgb(167, 246, 206))),
            Self::Gold => ("Gold", Some(Rgb(244, 224, 112))),
            Self::NeonCyan => ("Neon cyan", Some(Rgb(0, 255, 255))),
            Self::ElectricBlue => ("Electric blue", Some(Rgb(30, 123, 255))),
            Self::Lime => ("Lime", Some(Rgb(136, 255, 0))),
            Self::BrightYellow => ("Bright yellow", Some(Rgb(255, 245, 0))),
            Self::HotPink => ("Hot pink", Some(Rgb(255, 22, 170))),
            Self::VividOrange => ("Vivid orange", Some(Rgb(255, 115, 0))),
            Self::NeonViolet => ("Neon violet", Some(Rgb(166, 65, 255))),
            Self::Scarlet => ("Scarlet", Some(Rgb(255, 52, 43))),
            Self::Black => ("Black", Some(Rgb(0, 0, 0))),
            Self::DarkGray => ("Dark gray", Some(Rgb(40, 40, 40))),
            Self::White => ("White", Some(Rgb(255, 255, 255))),
        }
    }

    pub fn label(self) -> &'static str {
        self.preset().0
    }

    pub fn color(self) -> Option<Color> {
        self.preset().1
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorProfile {
    #[default]
    Rounds,
    Duration,
}

pub(crate) const HEAT: [Color; 7] = [
    Color::Rgb(79, 212, 127),
    Color::Rgb(166, 220, 68),
    Color::Rgb(255, 226, 67),
    Color::Rgb(255, 188, 54),
    Color::Rgb(255, 148, 57),
    Color::Rgb(255, 110, 65),
    Color::Rgb(255, 79, 91),
];
pub(crate) const UNTIMED: Color = Color::Rgb(170, 170, 170);

pub struct Thresholds(pub(crate) [u64; 6]);

impl Default for Thresholds {
    fn default() -> Self {
        Self([500, 2000, 5000, 10000, 15000, 30000])
    }
}

impl Thresholds {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let bounds: [u64; 6] = serde_json::from_str(value).ok()?;
        (bounds[0] > 0 && bounds.windows(2).all(|pair| pair[0] < pair[1])).then_some(Self(bounds))
    }

    pub(crate) fn color(&self, duration: Option<std::time::Duration>) -> Color {
        duration.map_or(UNTIMED, |d| {
            HEAT[self
                .0
                .partition_point(|&ms| std::time::Duration::from_millis(ms) < d)]
        })
    }
}

#[derive(Default)]
pub struct SessionColors {
    pub profile: ColorProfile,
    pub thresholds: Thresholds,
    pub background: ColorChoice,
    pub input: ColorChoice,
    pub output: ColorChoice,
    pub request: ColorChoice,
    pub answer: ColorChoice,
    pub selection: ColorChoice,
}

impl SessionColors {
    pub(crate) fn execution_selection(&self) -> Color {
        self.selection.color().unwrap_or(ColorChoice::GREEN)
    }

    pub fn brick(&self, kind: crate::data::Kind, io: crate::data::Io) -> Option<Color> {
        use crate::data::{Io, Kind};

        match kind {
            Kind::Question => self.request,
            Kind::Answer => self.answer,
            _ if io == Io::Read => self.input,
            _ => self.output,
        }
        .color()
    }

    pub fn background(&self) -> Option<Color> {
        if matches!(
            self.background,
            ColorChoice::Black | ColorChoice::DarkGray | ColorChoice::White
        ) {
            return self.background.color();
        }
        let Color::Rgb(r, g, b) = self.background.color()? else {
            return None;
        };
        Some(Color::Rgb(r / 5, g / 5, b / 5))
    }
}

#[derive(Clone, Copy, Default)]
pub enum BrickWeight {
    #[default]
    Auto,
    Regular,
    Bold,
}

impl BrickWeight {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Regular,
            Self::Regular => Self::Bold,
            Self::Bold => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Regular => "Regular",
            Self::Bold => "Bold",
        }
    }

    pub fn is_bold(self, auto: bool) -> bool {
        match self {
            Self::Auto => auto,
            Self::Regular => false,
            Self::Bold => true,
        }
    }
}

/// Default focused border color used when `border_focused_color` is unset in `appearance.conf`.
pub const DEFAULT_BORDER_FOCUSED_COLOR: Color = Color::Rgb(0x6c, 0xb4, 0xee);
/// Default unfocused border color used when `border_unfocused_color` is unset in `appearance.conf`.
pub const DEFAULT_BORDER_UNFOCUSED_COLOR: Color = Color::Rgb(0x00, 0x47, 0xab);

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum BorderStyle {
    #[default]
    Modern,
    Vintage,
}

impl BorderStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vintage => "vintage",
            Self::Modern => "modern",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "vintage" => Some(Self::Vintage),
            "modern" => Some(Self::Modern),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Vintage => Self::Modern,
            Self::Modern => Self::Vintage,
        }
    }
}

/// Parses a `#rrggbb` color value. Malformed values return `None`.
pub(crate) fn parse_hex_color(value: &str) -> Option<Color> {
    let digits = value.trim().strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
    let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
    let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
    Some(Color::Rgb(r, g, b))
}

pub(crate) fn format_hex_color(color: Color) -> Option<String> {
    let Color::Rgb(r, g, b) = color else {
        return None;
    };
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

pub fn preferences_path() -> Option<std::path::PathBuf> {
    crate::app_data::application_data_paths()
        .ok()
        .map(|paths| paths.appearance)
}

pub fn save_preferences(path: &std::path::Path, settings: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().expect("preferences path has a parent"))?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, settings)?;
    std::fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_style_parse_and_fallback() {
        assert_eq!(BorderStyle::default(), BorderStyle::Modern);
        assert_eq!(BorderStyle::parse("vintage"), Some(BorderStyle::Vintage));
        assert_eq!(BorderStyle::parse(" modern "), Some(BorderStyle::Modern));
        assert_eq!(BorderStyle::Vintage.next(), BorderStyle::Modern);
        assert_eq!(BorderStyle::Modern.next(), BorderStyle::Vintage);
        for invalid in ["", "Modern", "fancy", "plain", "0"] {
            assert_eq!(BorderStyle::parse(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn border_hex_color_parse_and_fallback() {
        assert_eq!(
            parse_hex_color("#1a2B3c"),
            Some(Color::Rgb(0x1a, 0x2b, 0x3c))
        );
        assert_eq!(parse_hex_color(" #FF8000 "), Some(Color::Rgb(255, 128, 0)));
        assert_eq!(
            format_hex_color(Color::Rgb(1, 171, 255)).as_deref(),
            Some("#01abff")
        );
        for invalid in [
            "", "#fff", "#1234567", "123456", "#gg0000", "#+10000", "red",
        ] {
            assert_eq!(parse_hex_color(invalid), None, "{invalid}");
        }
        assert_eq!(format_hex_color(Color::Red), None);
    }
}
