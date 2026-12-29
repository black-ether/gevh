//! Typed workspace wire cells and changed-cell runs.

use ratatui::buffer::{Buffer, CellDiffOption, CellWidth};
use ratatui::style::{Color, Modifier};
#[cfg(test)]
use serde::Deserialize;
use serde::Serialize;

use super::{Geometry, Render};
use crate::ipc::identity::InstanceId;
use crate::ipc::protocol::{serialize_bounded, WireError, WireErrorCode, MAX_RESPONSE_FRAME_BYTES};

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(Clone, Deserialize))]
pub(super) struct WorkspaceCell {
    #[serde(rename = "t")]
    text: String,
    #[serde(serialize_with = "crate::pty::serialize_frame_color")]
    #[cfg_attr(test, serde(deserialize_with = "crate::pty::deserialize_frame_color"))]
    fg: Color,
    #[serde(serialize_with = "crate::pty::serialize_frame_color")]
    #[cfg_attr(test, serde(deserialize_with = "crate::pty::deserialize_frame_color"))]
    bg: Color,
    #[serde(serialize_with = "crate::pty::serialize_frame_color")]
    #[cfg_attr(test, serde(deserialize_with = "crate::pty::deserialize_frame_color"))]
    underline: Color,
    #[serde(rename = "m", serialize_with = "crate::pty::serialize_frame_modifiers")]
    #[cfg_attr(
        test,
        serde(deserialize_with = "crate::pty::deserialize_frame_modifiers")
    )]
    modifiers: Modifier,
    #[serde(rename = "w")]
    wide: bool,
    #[serde(rename = "wc")]
    wide_cont: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
struct FrameHeader {
    frame_id: u64,
    hit_revision: u64,
    cols: u16,
    rows: u16,
    cursor: Option<(u16, u16)>,
}

pub(in crate::ipc) struct Grid {
    header: FrameHeader,
    lines: Vec<Vec<WorkspaceCell>>,
}

impl Grid {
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
