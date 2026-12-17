//! Shared normalized snapshots for the isolated Q1 terminal-engine experiment.

pub mod alacritty_engine;
pub mod demo;
pub mod input;
pub mod mem;
pub mod vt100_engine;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellSnap {
    pub symbol: String,
    pub fg: String,
    pub bg: String,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub wide: bool,
    pub wide_cont: bool,
}

impl CellSnap {
    pub fn blank() -> Self {
        Self {
            symbol: " ".to_owned(),
            fg: "default".to_owned(),
            bg: "default".to_owned(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowSnap {
    pub cells: Vec<CellSnap>,
    pub wrapped: bool,
}

impl RowSnap {
    /// Plain text in the same shape as `vt100::Row::write_contents`: preserve
    /// internal gaps, drop trailing blank cells, skip wide continuations.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut pending_spaces = 0usize;
        let mut started = false;
        for cell in &self.cells {
            if cell.wide_cont {
                continue;
            }
            if cell.symbol == " " && !cell.has_visible_text() {
                if started {
                    pending_spaces += 1;
                }
                continue;
            }
            if started {
                for _ in 0..pending_spaces {
                    out.push(' ');
                }
            }
            pending_spaces = 0;
            out.push_str(&cell.symbol);
            started = true;
        }
        out
    }

    pub fn trimmed_text(&self) -> String {
        self.text().trim_end().to_owned()
    }
}

impl CellSnap {
    fn has_visible_text(&self) -> bool {
        // A literal space written by the application is indistinguishable from
        // a blank cell in the normalized snapshot; trailing spaces are trimmed
        // by text() either way. Non-space symbols are always text.
        self.symbol != " "
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModesSnap {
    pub alternate_screen: bool,
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub bracketed_paste: bool,
    pub alternate_scroll: bool,
    pub focus_reporting: bool,
    pub hide_cursor: bool,
    pub mouse_tracking: String,
    pub mouse_encoding: String,
    pub kitty_keyboard: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenSnap {
    /// Oldest retained history row first.
    pub history: Vec<RowSnap>,
    /// Current viewport (respecting the engine's display/scroll offset).
    pub rows: Vec<RowSnap>,
    pub cursor: Option<(u16, u16)>,
    pub scroll_offset: usize,
    pub modes: ModesSnap,
}

impl ScreenSnap {
    pub fn history_text(&self) -> Vec<String> {
        self.history.iter().map(RowSnap::trimmed_text).collect()
    }

    pub fn viewport_text(&self) -> Vec<String> {
        self.rows.iter().map(RowSnap::trimmed_text).collect()
    }

    pub fn timeline_text(&self) -> Vec<String> {
        self.history
            .iter()
            .chain(self.rows.iter())
            .map(RowSnap::trimmed_text)
            .collect()
    }

    pub fn non_blank_viewport_index(&self, needle: &str) -> Option<(usize, usize)> {
        self.rows.iter().enumerate().find_map(|(row, line)| {
            let text = line.text();
            text.find(needle)
                .map(|byte| (row, text[..byte].chars().count()))
        })
    }
}

/// Build a plain-text extraction from an absolute timeline snapshot. Rows are
/// joined without a newline when the preceding row carries the WRAPLINE flag.
pub fn extract_timeline(
    timeline: &[RowSnap],
    start: (usize, u16),
    end: (usize, u16),
) -> Option<String> {
    let (first, last) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    if first.0 >= timeline.len() {
        return None;
    }
    let last_row = last.0.min(timeline.len() - 1);
    let mut out = String::new();
    for row_idx in first.0..=last_row {
        let row = &timeline[row_idx];
        let cols = row.cells.len();
        let from = if row_idx == first.0 {
            usize::from(first.1).min(cols.saturating_sub(1))
        } else {
            0
        };
        let to = if row_idx == last.0 {
            usize::from(last.1).min(cols.saturating_sub(1))
        } else {
            cols.saturating_sub(1)
        };
        let mut segment = String::new();
        let mut col = from;
        while col <= to && col < cols {
            let cell = &row.cells[col];
            let width = if cell.wide { 2 } else { 1 };
            if !cell.wide_cont {
                segment.push_str(&cell.symbol);
            }
            col += width;
        }
        // Keep padding on wrapped continuation rows; trailing blanks on
        // ordinary rows are not part of copied text.
        if row.wrapped && row_idx < last_row {
            out.push_str(&segment);
        } else {
            out.push_str(segment.trim_end_matches(' '));
            if row_idx < last_row {
                out.push('\n');
            }
        }
    }
    Some(out)
}
