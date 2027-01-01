//! Typed workspace wire cells and changed-cell runs.

use ratatui::buffer::{Buffer, CellDiffOption, CellWidth};
use ratatui::style::{Color, Modifier};
use ratatui::Frame;
use serde::{Deserialize, Serialize};

use super::{Geometry, Render};
use crate::ipc::identity::InstanceId;
use crate::ipc::protocol::{serialize_bounded, WireError, WireErrorCode, MAX_RESPONSE_FRAME_BYTES};

// A compact-encoded WorkspaceCell peaks at 90 bytes: 47 bytes of field
// framing, 6 for a 4-byte UTF-8 glyph and its quotes, 24 for three maximum
// RGB values, 3 for the 511 maximum modifier bits, and 10 for both booleans.
// Reserve one separator byte per cell plus a 1 KiB header allowance and two
// row brackets per maximum-height row. Every admitted geometry can therefore
// serialize a full worst-case keyframe under the response cap.
const MAX_WORKSPACE_CELL_BYTES: usize = 90;
const CELL_SEPARATOR_BYTES: usize = 1;
const KEYFRAME_OVERHEAD_BYTES: usize = 1024 + 2 * crate::MAX_TERMINAL_ROWS as usize;
pub(super) const MAX_WORKSPACE_CELLS: usize = (MAX_RESPONSE_FRAME_BYTES - KEYFRAME_OVERHEAD_BYTES)
    / (MAX_WORKSPACE_CELL_BYTES + CELL_SEPARATOR_BYTES);

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct WorkspaceCell {
    #[serde(rename = "t")]
    text: String,
    #[serde(serialize_with = "crate::pty::serialize_frame_color")]
    #[serde(deserialize_with = "crate::pty::deserialize_frame_color")]
    fg: Color,
    #[serde(serialize_with = "crate::pty::serialize_frame_color")]
    #[serde(deserialize_with = "crate::pty::deserialize_frame_color")]
    bg: Color,
    #[serde(serialize_with = "crate::pty::serialize_frame_color")]
    #[serde(deserialize_with = "crate::pty::deserialize_frame_color")]
    underline: Color,
    #[serde(rename = "m", serialize_with = "crate::pty::serialize_frame_modifiers")]
    #[serde(deserialize_with = "crate::pty::deserialize_frame_modifiers")]
    modifiers: Modifier,
    #[serde(rename = "w")]
    wide: bool,
    #[serde(rename = "wc")]
    wide_cont: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub(super) struct FrameHeader {
    pub frame_id: u64,
    pub hit_revision: u64,
    pub cols: u16,
    pub rows: u16,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    cursor: Option<(u16, u16)>,
}

impl FrameHeader {
    fn valid(self) -> bool {
        self.frame_id > 0
            && super::validate_geometry(self.cols, self.rows).is_ok()
            && self
                .cursor
                .is_none_or(|(x, y)| x < self.cols && y < self.rows)
    }
}

#[derive(Clone)]
pub(in crate::ipc) struct Grid {
    header: FrameHeader,
    lines: Vec<Vec<WorkspaceCell>>,
}

impl Grid {
    pub(super) fn from_keyframe(
        header: FrameHeader,
        lines: Vec<Vec<WorkspaceCell>>,
    ) -> Option<Self> {
        (header.valid()
            && lines.len() == usize::from(header.rows)
            && lines
                .iter()
                .all(|line| line.len() == usize::from(header.cols) && valid_cells(line, true)))
        .then_some(Self { header, lines })
    }

    pub(super) fn apply(&mut self, base: u64, header: FrameHeader, runs: Vec<OwnedRun>) -> bool {
        if base != self.frame_id()
            || !header.valid()
            || header.frame_id <= base
            || header.hit_revision < self.hit_revision()
            || (header.cols, header.rows) != (self.header.cols, self.header.rows)
            || (runs.is_empty() && self.header.cursor == header.cursor)
        {
            return false;
        }
        let mut end = (0, 0);
        // Validate the entire delta before changing the base. A run cannot
        // start or end inside a glyph in either the old or the new grid.
        for run in &runs {
            let (x, y) = (usize::from(run.x), usize::from(run.y));
            let right = x + run.cells.len();
            let Some(line) = self.lines.get(y) else {
                return false;
            };
            if (y, x) < end
                || run.cells.is_empty()
                || right > line.len()
                || line[x].wide_cont
                || line.get(right).is_some_and(|cell| cell.wide_cont)
                || !valid_cells(&run.cells, right == line.len())
            {
                return false;
            }
            end = (y, right);
        }
        for run in runs {
            let x = usize::from(run.x);
            self.lines[usize::from(run.y)][x..x + run.cells.len()].clone_from_slice(&run.cells);
        }
        self.header = header;
        true
    }

    pub fn draw(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let cols = area.width.min(self.header.cols);
        let rows = area.height.min(self.header.rows);
        let buffer = frame.buffer_mut();
        for (y, line) in (0..rows).zip(&self.lines) {
            for (x, source) in (0..cols).zip(line) {
                let cell = &mut buffer[(area.x + x, area.y + y)];
                let fits = !source.wide || source.text.cell_width() <= cols - x;
                if !source.text.is_empty() && !source.wide_cont && fits {
                    cell.set_symbol(&source.text);
                }
                cell.fg = source.fg;
                cell.bg = source.bg;
                cell.underline_color = source.underline;
                cell.modifier = source.modifiers;
            }
        }
        if let Some((x, y)) = self.header.cursor.filter(|&(x, y)| x < cols && y < rows) {
            frame.set_cursor_position((area.x + x, area.y + y));
        }
    }

    pub fn capture(render: &Render) -> Result<Self, WireError> {
        let Buffer { area, ref content } = render.buffer;
        let lines = content
            .chunks_exact(usize::from(area.width))
            .map(|line| {
                let mut trailing = 0;
                line.iter()
                    .map(|cell| {
                        #[allow(deprecated)]
                        if cell.skip || cell.diff_option != CellDiffOption::None {
                            return Err(WireError::new(
                                WireErrorCode::Internal,
                                "workspace cell has an unsupported Ratatui diff option",
                            ));
                        }
                        let width = cell.cell_width();
                        let wide_cont = trailing != 0;
                        if !wide_cont {
                            trailing = width;
                        }
                        trailing = trailing.saturating_sub(1);
                        Ok(WorkspaceCell {
                            text: cell.symbol().to_owned(),
                            fg: cell.fg,
                            bg: cell.bg,
                            underline: cell.underline_color,
                            modifiers: cell.modifier,
                            wide: !wide_cont && width > 1,
                            wide_cont,
                        })
                    })
                    .collect()
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            header: FrameHeader {
                frame_id: render.frame_id,
                hit_revision: render.hit_revision,
                cols: area.width,
                rows: area.height,
                cursor: render.cursor,
            },
            lines,
        })
    }

    pub fn frame_id(&self) -> u64 {
        self.header.frame_id
    }

    pub fn hit_revision(&self) -> u64 {
        self.header.hit_revision
    }

    #[cfg(test)]
    pub(super) fn geometry(&self) -> Geometry {
        Geometry {
            cols: self.header.cols,
            rows: self.header.rows,
        }
    }

    fn keyframe(&self, seq: u64) -> Result<Vec<u8>, WireError> {
        Message::Keyframe {
            seq,
            header: self.header,
            lines: &self.lines,
        }
        .encode()
    }

    pub fn encode(
        &self,
        seq: u64,
        base: Option<&Self>,
        render: &Render,
    ) -> Result<Option<Vec<u8>>, WireError> {
        if let Some(base) = base.filter(|base| {
            !render.keyframe
                && (base.header.cols, base.header.rows) == (self.header.cols, self.header.rows)
        }) {
            let (runs, changed) = self.runs(base);
            let cursor_changed = self.header.cursor != base.header.cursor;
            if runs.is_empty() && !cursor_changed {
                if self.header.hit_revision == base.header.hit_revision && !render.stopping {
                    return Ok(None);
                }
                // A hit-only revision or an unchanged final render still needs
                // a frame. Empty deltas are reserved for cursor moves.
            } else if changed * 2 < usize::from(self.header.cols) * usize::from(self.header.rows) {
                let delta = Message::Delta {
                    seq,
                    base_frame_id: base.frame_id(),
                    header: self.header,
                    runs,
                }
                .encode();
                match delta {
                    Err(error) if error.code == WireErrorCode::TooLarge => {}
                    other => return other.map(Some),
                }
            }
        }
        self.keyframe(seq).map(Some)
    }

    fn runs<'a>(&'a self, base: &Self) -> (Vec<Run<'a>>, usize) {
        let mut runs: Vec<Run<'_>> = Vec::new();
        let mut changed = 0;
        for (y, (old, new)) in base.lines.iter().zip(&self.lines).enumerate() {
            let mut x = 0;
            while x < new.len() {
                // A glyph can shift by a column, so group every cell linked
                // by a continuation in either grid before checking damage.
                let start = x;
                x += 1;
                while x < new.len() && (old[x].wide_cont || new[x].wide_cont) {
                    x += 1;
                }
                if old[start..x] == new[start..x] {
                    continue;
                }
                changed += x - start;
                let y = y as u16;
                if let Some(run) = runs
                    .last_mut()
                    .filter(|run| run.y == y && usize::from(run.x) + run.cells.len() == start)
                {
                    run.cells = &new[usize::from(run.x)..x];
                } else {
                    runs.push(Run {
                        x: start as u16,
                        y,
                        cells: &new[start..x],
                    });
                }
            }
        }
        (runs, changed)
    }
}

fn valid_cells(cells: &[WorkspaceCell], at_right_edge: bool) -> bool {
    let mut trailing = 0u16;
    for cell in cells {
        if cell.text.chars().any(char::is_control) || cell.wide_cont != (trailing > 0) {
            return false;
        }
        if trailing == 0 {
            let width = cell.text.cell_width();
            if cell.wide != (width > 1) {
                return false;
            }
            trailing = width;
        } else if cell.wide {
            return false;
        }
        trailing = trailing.saturating_sub(1);
    }
    // 6c1a captures the Ratatui buffer at the right edge as-is. A clipped
    // lead there may extend past that buffer, never into the following row.
    trailing == 0 || at_right_edge
}

#[derive(Deserialize)]
pub(super) struct OwnedRun {
    x: u16,
    y: u16,
    cells: Vec<WorkspaceCell>,
}

#[derive(Serialize)]
struct Run<'a> {
    x: u16,
    y: u16,
    cells: &'a [WorkspaceCell],
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message<'a> {
    Subscribed {
        seq: u64,
        instance_id: &'a InstanceId,
        cols: u16,
        rows: u16,
    },
    Keyframe {
        seq: u64,
        #[serde(flatten)]
        header: FrameHeader,
        lines: &'a [Vec<WorkspaceCell>],
    },
    Delta {
        seq: u64,
        base_frame_id: u64,
        #[serde(flatten)]
        header: FrameHeader,
        runs: Vec<Run<'a>>,
    },
    Effect {
        seq: u64,
        effect_id: u64,
        after_frame_id: u64,
        kind: EffectKind,
        text: &'a str,
    },
    ServerStopping {
        seq: u64,
    },
    Detached {
        seq: u64,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum EffectKind {
    Clipboard,
}

impl Message<'_> {
    fn encode(&self) -> Result<Vec<u8>, WireError> {
        serialize_bounded(self, MAX_RESPONSE_FRAME_BYTES)
    }
}

pub(in crate::ipc) fn subscribed(
    seq: u64,
    instance_id: &InstanceId,
    size: Geometry,
) -> Result<Vec<u8>, WireError> {
    Message::Subscribed {
        seq,
        instance_id,
        cols: size.cols,
        rows: size.rows,
    }
    .encode()
}

pub(in crate::ipc) fn clipboard(
    seq: u64,
    effect_id: u64,
    after_frame_id: u64,
    text: &str,
) -> Result<Vec<u8>, WireError> {
    Message::Effect {
        seq,
        effect_id,
        after_frame_id,
        kind: EffectKind::Clipboard,
        text,
    }
    .encode()
}

pub(in crate::ipc) fn stopping(seq: u64) -> Result<Vec<u8>, WireError> {
    Message::ServerStopping { seq }.encode()
}

pub(in crate::ipc) fn detached(seq: u64) -> Result<Vec<u8>, WireError> {
    Message::Detached { seq }.encode()
}
