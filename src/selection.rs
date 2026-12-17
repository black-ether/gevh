//! Visible text-selection ranges over rendered cells. Ranges are validated
//! against the current frame's glyphs, wide glyphs select as a unit, and text
//! is extracted without pane chrome or scrollbar gutters.

use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};
use unicode_width::UnicodeWidthStr;

use crate::{app::pane::Kind, app::ShellId, bsp::PaneId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextArea {
    pub pane: PaneId,
    pub kind: Kind,
    pub rect: Rect,
    pub gutter: Option<Rect>,
}

impl TextArea {
    fn right(self, row: u16) -> u16 {
        self.gutter
            .filter(|gutter| (gutter.y..gutter.bottom()).contains(&row))
            .map_or(self.rect.right(), |gutter| gutter.x)
    }

    fn clamp(self, (x, y): (u16, u16)) -> (u16, u16) {
        let row = y.clamp(self.rect.y, self.rect.bottom() - 1);
        let right = self.right(row) - 1;
        let col = match y {
            y if y < self.rect.y => self.rect.x,
            y if y >= self.rect.bottom() => right,
            _ => x.clamp(self.rect.x, right),
        };
        (row, col)
    }
}

/// A terminal gesture target. The actual anchor, endpoint and wrapped-line
/// extraction stay in the terminal emulator, referenced by grid/scrollback
/// coordinates rather than rendered cells.
#[derive(Debug)]
pub(crate) struct TerminalSelection {
    pub pane: PaneId,
    pub shell: ShellId,
    pub area: Rect,
    pub dragging: bool,
    pub text: String,
}

impl TerminalSelection {
    pub fn new(pane: PaneId, shell: ShellId, area: Rect) -> Self {
        Self {
            pane,
            shell,
            area,
            dragging: true,
            text: String::new(),
        }
    }
}

pub(crate) struct Selection {
    pub area: TextArea,
    pub dragging: bool,
    anchor: (u16, u16),
    end: Option<(u16, u16)>,
    cells: Option<Vec<String>>,
    text: String,
}

impl Selection {
    pub fn new(area: TextArea, point: (u16, u16)) -> Self {
        Self {
            area,
            dragging: true,
            anchor: area.clamp(point),
            end: None,
            cells: None,
            text: String::new(),
        }
    }

    pub fn extend(&mut self, point: (u16, u16)) {
        self.end = Some(self.area.clamp(point));
    }

    pub fn finish(&mut self, point: (u16, u16)) -> bool {
        self.dragging = false;
        if self.end.is_some() {
            self.extend(point);
        }
        self.is_active()
    }

    pub fn is_active(&self) -> bool {
        self.end.is_some_and(|end| end != self.anchor)
    }

    pub fn text(&self) -> Option<&str> {
        (!self.text.is_empty()).then_some(&self.text)
    }

    /// Compare unhighlighted glyphs before reusing a range. Cursor and palette changes
    /// can repaint the same text without invalidating it.
    pub fn render(&mut self, buf: &mut Buffer) -> bool {
        let rect = self.area.rect;
        let symbols =
            (rect.y..rect.bottom()).flat_map(|y| (rect.x..self.area.right(y)).map(move |x| (x, y)));
        let symbols = symbols.map(|point| buf[point].symbol());
        if let Some(cells) = &self.cells {
            if !symbols.eq(cells.iter().map(String::as_str)) {
                return false;
            }
        } else {
            self.cells = Some(symbols.map(str::to_owned).collect());
        }

        self.text.clear();
        let Some(end) = self.end.filter(|&end| end != self.anchor) else {
            return true;
        };
        let (first, last) = (self.anchor.min(end), self.anchor.max(end));
        for y in first.0..=last.0 {
            if y != first.0 {
                self.text.push('\n');
            }
            let start = self.text.len();
            let right = self.area.right(y);
            let mut x = rect.x;
            while x < right {
                let symbol = buf[(x, y)].symbol();
                let width = symbol.width().max(1).min(usize::from(right - x)) as u16;
                // A hit on either half of a wide glyph selects the whole glyph.
                if (y, x + width - 1) >= first && (y, x) <= last {
                    self.text.push_str(symbol);
                    buf[(x, y)].modifier.insert(Modifier::REVERSED);
                }
                x += width;
            }
            self.text
                .truncate(start + self.text[start..].trim_end_matches(' ').len());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;

    #[test]
    fn extraction_includes_wide_and_combining_glyphs_once_in_either_direction() {
        let area = TextArea {
            pane: App::new().win.layout.focus(),
            kind: Kind::Detail,
            rect: Rect::new(2, 1, 6, 2),
            gutter: Some(Rect::new(7, 2, 1, 1)),
        };
        let mut source = Buffer::empty(Rect::new(0, 0, 14, 5));
        use ratatui::style::Style;
        source.set_string(2, 1, "A界e\u{301}", Style::default());
        source.set_string(0, 2, "XXnext!│other", Style::default());
        let start = (4, 1); // continuation column of 界
        let end = (10, 2); // past the scrollbar and pane edge
        for (anchor, target) in [(start, end), (end, start)] {
            let mut selection = Selection::new(area, anchor);
            selection.extend(target);
            let mut buffer = source.clone();
            assert!(selection.render(&mut buffer));
            assert_eq!(selection.text(), Some("界e\u{301}\nnext!"));
            assert!(buffer[(3, 1)].modifier.contains(Modifier::REVERSED));
            assert!(!buffer[(7, 2)].modifier.contains(Modifier::REVERSED));
            assert!(!buffer[(8, 2)].modifier.contains(Modifier::REVERSED));

            // A style-only repaint preserves selection, while changed content invalidates it.
            assert!(selection.render(&mut buffer));
            buffer[(3, 1)].set_symbol("字");
            assert!(!selection.render(&mut buffer));
        }
    }
}
