//! Minimal vt100 scrollback-selection experiment. vt100 exposes no selection
//! API and no absolute scrollback row API, so this model keeps selection in
//! absolute timeline coordinates and reconstructs text by walking the
//! viewport offset across every history row.

use crate::vt100_engine::Vt100Engine;

pub struct Vt100SelectionDemo {
    pub engine: Vt100Engine,
    pub selection: Option<((usize, u16), (usize, u16))>,
}

impl Vt100SelectionDemo {
    pub fn new(rows: u16, cols: u16, history: usize) -> Self {
        Self {
            engine: Vt100Engine::new(rows, cols, history),
            selection: None,
        }
    }

    pub fn locate(&mut self, needle: &str) -> Option<(usize, u16)> {
        let timeline = self.engine.timeline();
        for (row, line) in timeline.iter().enumerate() {
            let text = line.text();
            if let Some(byte) = text.find(needle) {
                let col = text[..byte].chars().count() as u16;
                return Some((row, col));
            }
        }
        None
    }

    pub fn select(&mut self, start: (usize, u16), end: (usize, u16)) {
        self.selection = Some((start, end));
    }

    fn shift_front(&mut self, evicted: usize) {
        if evicted == 0 {
            return;
        }
        let Some(((a_row, a_col), (b_row, b_col))) = self.selection else {
            return;
        };
        let ((first_row, first_col), (last_row, last_col)) = if (a_row, a_col) <= (b_row, b_col) {
            ((a_row, a_col), (b_row, b_col))
        } else {
            ((b_row, b_col), (a_row, a_col))
        };
        let first = first_row as isize - evicted as isize;
        let last = last_row as isize - evicted as isize;
        if last < 0 {
            self.selection = None;
            return;
        }
        let next_first = if first < 0 {
            (0usize, 0u16)
        } else {
            (first as usize, first_col)
        };
        self.selection = Some((next_first, (last as usize, last_col)));
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        let _ = self.engine.take_evictions();
        let _ = self.engine.take_alternate_evictions();
        self.engine.feed(bytes);
        let evicted = self.engine.take_evictions();
        let _ = self.engine.take_alternate_evictions();
        self.shift_front(evicted);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let _ = self.engine.take_evictions();
        self.engine.resize(cols, rows);
        let evicted = self.engine.take_evictions();
        self.shift_front(evicted);
        let cols = cols.max(1);
        let timeline_len = self.engine.timeline().len();
        if let Some(((a_row, a_col), (b_row, b_col))) = self.selection {
            let last_row = timeline_len.saturating_sub(1);
            let (a_row, mut a_col) = (a_row.min(last_row), a_col);
            let (b_row, mut b_col) = (b_row.min(last_row), b_col);
            if a_row == last_row && timeline_len == 0 {
                a_col = 0;
            }
            a_col = a_col.min(cols - 1);
            b_col = b_col.min(cols - 1);
            self.selection = Some(((a_row, a_col), (b_row, b_col)));
        }
    }

    /// `None` can mean either no selection or an active alternate screen where
    /// vt100's public API does not expose the primary grid.
    pub fn selection_text(&mut self) -> Option<String> {
        let alternate = self.engine_snapshot_is_alt();
        if alternate {
            return None;
        }
        let (start, end) = self.selection?;
        self.engine.selection_text(start, end)
    }

    fn engine_snapshot_is_alt(&mut self) -> bool {
        self.engine.snapshot().modes.alternate_screen
    }
}

pub fn numbered_lines(prefix: &str, first: usize, last: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for n in first..=last {
        out.extend_from_slice(format!("{prefix}{n:03}\r\n").as_bytes());
    }
    out
}
