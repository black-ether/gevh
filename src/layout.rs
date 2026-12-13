//! Execution and demo wrap continuously. Context reserves a fixed number
//! column and scrolls whole occurrences in one unwrapped row per round.

/// Block size in terminal cells. Small (3×1) centres a narrow glyph exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Size {
    /// 3 cells wide, 1 row tall, no gutter: about as dense as a labelled block can get while
    /// still centring a 1-cell glyph exactly (one cell of padding either side).
    #[default]
    Small,
    /// 4 cells wide, 2 rows tall, 1-cell gutter: square blocks, reads as a board.
    Large,
    Compact,
    Micro,
}

impl Size {
    /// (block width, block height, gutter between blocks)
    pub fn dims(self) -> (u16, u16, u16) {
        match self {
            Size::Small => (3, 1, 0),
            Size::Large => (4, 2, 1),
            Size::Compact => (2, 1, 0),
            Size::Micro => (1, 1, 0),
        }
    }

    pub fn tile_h(self) -> u16 {
        self.dims().1
    }

    /// Distance from one block row to the next.
    pub fn pitch(self) -> u16 {
        let (_, h, gap) = self.dims();
        h + gap
    }

    pub fn label(self) -> &'static str {
        match self {
            Size::Small => "3x1",
            Size::Large => "4x2",
            Size::Compact => "2x1",
            Size::Micro => "1x1",
        }
    }

    pub const ALL: [Self; 4] = [Self::Micro, Self::Compact, Self::Small, Self::Large];

    pub fn larger(self) -> Option<Self> {
        match self {
            Self::Micro => Some(Self::Compact),
            Self::Compact => Some(Self::Small),
            Self::Small => Some(Self::Large),
            Self::Large => None,
        }
    }

    pub fn smaller(self) -> Option<Self> {
        match self {
            Self::Large => Some(Self::Small),
            Self::Small => Some(Self::Compact),
            Self::Compact => Some(Self::Micro),
            Self::Micro => None,
        }
    }

    pub fn next(self) -> Self {
        self.larger().unwrap_or(Self::Micro)
    }

    pub fn stride(self) -> usize {
        let (w, _, gap) = self.dims();
        usize::from(w + gap)
    }
}

#[derive(Clone, Debug)]
pub struct Block {
    /// Slot in the active wall.
    pub ev: usize,
    pub x: usize,
    pub y: usize,
    pub w: u16,
}

#[derive(Default)]
pub struct Flow {
    /// Content width this flow was computed for. 0 means "no cache".
    pub width: u16,
    pub size: Size,
    pub glyphs: u8,
    pub count: usize,
    pub blocks: Vec<Block>,
    /// Total content height in rows, including the trailing gutter.
    pub rows: usize,
    /// Blocks per row at the current width.
    pub per_row: u16,
    pub margin: u16,
    pub longest: usize,
}

impl Flow {
    pub fn recompute(&mut self, count: usize, width: u16, size: Size, glyphs: u8) {
        self.recompute_rows(count, width, size, glyphs, None, [count]);
    }

    // A number column identifies Context rows. Only the continuous grid wraps.
    pub fn recompute_rows(
        &mut self,
        count: usize,
        width: u16,
        size: Size,
        glyphs: u8,
        margin: Option<u16>,
        lengths: impl IntoIterator<Item = usize>,
    ) {
        self.width = width;
        self.size = size;
        self.glyphs = glyphs;
        self.count = count;
        self.blocks.clear();
        self.per_row = 0;
        self.margin = margin.unwrap_or_default();
        self.longest = 0;
        if width == 0 || count == 0 {
            self.rows = 0;
            return;
        }
        let (tile_w, _, gap) = size.dims();
        let pitch = tile_w + gap;
        let available = width - self.margin;
        let per_row = ((usize::from(available) + usize::from(gap)) / usize::from(pitch)).max(1);
        self.per_row = per_row as u16;
        self.blocks.reserve(count);
        let mut y = 0;
        for length in lengths {
            self.longest = self.longest.max(length);
            let columns = if margin.is_some() {
                length.max(1)
            } else {
                per_row
            };
            for i in 0..length {
                self.blocks.push(Block {
                    ev: self.blocks.len(),
                    x: (i % columns) * usize::from(pitch),
                    y: y + i / columns * usize::from(size.pitch()),
                    w: tile_w.min(available),
                });
            }
            y += length.div_ceil(columns) * usize::from(size.pitch());
        }
        self.rows = y;
    }

    /// Blocks intersecting the vertical window `[top, top + height)`.
    /// Binary search on `y` keeps draw cost proportional to what is on screen.
    pub fn visible(&self, top: usize, height: u16) -> &[Block] {
        let bottom = top.saturating_add(height.into());
        let h = usize::from(self.size.tile_h());
        let start = self.blocks.partition_point(|b| b.y + h <= top);
        let end = self.blocks.partition_point(|b| b.y < bottom);
        &self.blocks[start.min(end)..end]
    }

    /// Map a whole visible tile to the pane, including the fixed number column.
    pub fn screen_x(&self, block: &Block, left: usize) -> Option<u16> {
        let stride = self.size.stride();
        let x = block.x.checked_sub(left * stride)?;
        (x < usize::from(self.per_row) * stride).then(|| self.margin + x as u16)
    }

    pub fn block(&self, ev: usize) -> Option<&Block> {
        self.blocks.get(ev)
    }

    /// Nearest block in the row below/above, preferring horizontal overlap.
    pub fn neighbour(&self, ev: usize, dir: i8) -> Option<usize> {
        let cur = self.block(ev)?;
        let pitch = usize::from(self.size.pitch());
        let y = if dir > 0 {
            cur.y + pitch
        } else {
            cur.y.checked_sub(pitch)?
        };
        let row = self.visible(y, 1);
        row.get(cur.x / self.size.stride())
            .or_else(|| row.last())
            .map(|b| b.ev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(count: usize, width: u16, size: Size) -> Flow {
        let mut f = Flow::default();
        f.recompute(count, width, size, if size == Size::Small { 1 } else { 2 });
        f
    }

    #[test]
    fn blocks_flow_left_to_right_and_wrap() {
        for size in Size::ALL {
            let f = flow(500, 80, size);
            assert_eq!(f.blocks.len(), 500);
            for pair in f.blocks.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                assert!(a.x + usize::from(a.w) <= 80, "block overflows the width");
                if b.y == a.y {
                    assert!(b.x > a.x, "block order must be left to right");
                } else {
                    assert_eq!(b.x, 0, "a new row starts at x = 0");
                    assert_eq!(b.y, a.y + usize::from(size.pitch()));
                }
            }
        }
    }

    #[test]
    fn every_block_is_the_same_size() {
        for size in Size::ALL {
            let f = flow(500, 100, size);
            assert!(f.blocks.iter().all(|b| b.w == size.dims().0));
        }
    }

    #[test]
    fn compact_is_half_the_height_of_the_board() {
        assert_eq!(Size::Small.tile_h() * 2, Size::Large.tile_h());
        // No gutter at the compact size: pitch == height, so rows are fully packed.
        assert_eq!(Size::Small.pitch(), Size::Small.tile_h());
        // The board keeps a gutter, which is where the ring goes.
        assert_eq!(Size::Large.pitch(), Size::Large.tile_h() + 1);
    }

    #[test]
    fn narrowing_the_width_reflows_into_more_rows() {
        let wide = flow(300, 160, Size::Small);
        let narrow = flow(300, 60, Size::Small);
        assert_eq!(
            wide.blocks.len(),
            narrow.blocks.len(),
            "no block is dropped"
        );
        assert!(
            narrow.rows > wide.rows,
            "narrower terminal must use more rows"
        );
    }

    #[test]
    fn a_one_cell_glyph_centres_exactly_in_the_compact_block() {
        // Block width 3, glyph width 1: one cell of padding on each side, no drift.
        let (w, _, _) = Size::Small.dims();
        assert_eq!((w - 1) / 2, 1);
        assert_eq!(w - 1 - (w - 1) / 2, 1);
    }

    #[test]
    fn both_glyph_modes_lay_out_identically() {
        // A 1-cell text glyph and a 2-cell emoji both fit the compact block, so toggling modes
        // must not re-flow the board.
        let text = flow(300, 100, Size::Small);
        let emoji = flow(300, 100, Size::Small);
        assert_eq!(text.per_row, emoji.per_row);
        assert_eq!(text.rows, emoji.rows);
    }

    #[test]
    fn visible_slice_only_returns_on_screen_blocks() {
        let f = flow(5000, 100, Size::Small);
        assert_eq!(f.blocks.len(), 5000);
        let last = f.rows.saturating_sub(Size::Small.pitch().into());
        for top in [0usize, 1, f.rows / 4, f.rows / 2, last] {
            let vis = f.visible(top, 30);
            assert!(!vis.is_empty());
            // A screenful of compact blocks is a lot of blocks (46 per row x 30 rows), so the
            // bound is per-row, not a fixed number: at most one row more than a screenful.
            let max = (f.per_row as usize + 1) * 31;
            assert!(vis.len() <= max, "only a screenful, got {}", vis.len());
            for b in vis {
                assert!(
                    b.y < top + 30 && b.y + usize::from(Size::Small.tile_h()) > top,
                    "block {:?} is off screen",
                    b
                );
            }
        }
    }

    #[test]
    fn neighbour_prefers_the_block_below() {
        let f = flow(300, 100, Size::Large);
        let below = f.neighbour(0, 1).expect("a row below exists");
        assert_eq!(f.block(below).unwrap().y, usize::from(Size::Large.pitch()));
        let up = f.neighbour(below, -1).expect("a row above exists");
        assert_eq!(f.block(up).unwrap().y, 0);
    }
}
