//! Session presentation and inspection state.
//!
//! A [`SessionView`] owns everything that decides how one Session wall is shown and
//! inspected: display mode, brick size, selection, viewport, horizontal pan, reflow
//! bookkeeping and the geometry cache. The session itself, its shared projection and
//! the recording clock stay in `App`, so another view never duplicates session data.
//!
//! Views have stable identities (`SessionViewId`), independent of the pane or tab
//! that displays them. This stage creates exactly one view: every Session tab and
//! every Session pane resolves to it, which preserves the existing shared-inspection
//! behaviour. Rendering and input still name the view they act on, so L4.0b can give
//! each (pane, tab) its own view without changing those call sites.
//!
//! Boundaries (see `app.rs` for the other side):
//!
//! - Shared session data and the shared projection live on `App` (`session`,
//!   `imported`, `wall_ids`, `wall_groups`, `context`, `live_id`). They are derived
//!   from the snapshot and do not depend on how any view is configured.
//! - Shared recording and playback state lives on `App` (`playback`, the clock,
//!   `arrived` for the live demo wall, reveal policy).
//! - Everything in this module is per view: inspection state, the derived slot count
//!   for the current mode, and the geometry cache built for that view's mode and size.

use std::collections::BTreeMap;

use crate::app::DetailId;
use crate::layout::{Flow, Size};

/// Distance one horizontal pan step moves the Context wall, in occurrences.
const PAN_STEP: isize = 3;

/// Stable identity of a Session view, allocated once and never derived from a pane
/// or tab position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SessionViewId(u64);

/// The inspection position saved for the mode a wall is not showing.
#[derive(Default)]
pub(crate) struct SavedWall {
    pub(crate) selected: Option<DetailId>,
    pub(crate) anchor: Option<(DetailId, usize)>,
    pub(crate) scroll: usize,
    pub(crate) follow: bool,
}

/// Inspection state and geometry local to one Session view.
pub(crate) struct SessionView {
    id: SessionViewId,
    /// Execution (false) or Context (true) wall.
    pub(crate) in_context: bool,
    /// Brick size of the mode being shown; `other_size` belongs to the other mode.
    pub(crate) size: Size,
    pub(crate) other_size: Size,
    /// Selected slot in the current mode's projection.
    pub(crate) sel: Option<usize>,
    pub(crate) scroll: usize,
    /// Keep the newest rows in view until the user scrolls up.
    pub(crate) follow: bool,
    /// Context horizontal pan, in occurrences.
    pub(crate) left: usize,
    /// The user panned away from the selected occurrence.
    pub(crate) context_panned: bool,
    /// Inspection position of the other mode, restored by the next toggle.
    pub(crate) other_wall: Option<SavedWall>,
    /// Top slot and scroll kept across reflow while Follow is off.
    pub(crate) wall_anchor: Option<(DetailId, usize)>,
    /// The mode toggle wants the mapped selection revealed after layout.
    pub(crate) reveal_mapped: bool,
    /// Geometry cache for this view's size, mode and projection length.
    pub(crate) flow: Flow,
    /// Slots in the current mode: activities on the Execution wall, round inputs on
    /// the Context wall. Derived from the shared projection when a snapshot is
    /// installed. The live demo wall uses `App::arrived` instead, because its length
    /// is a clock reading rather than a projection.
    pub(crate) slots: usize,
}

impl SessionView {
    fn new(id: SessionViewId) -> Self {
        Self {
            id,
            in_context: false,
            size: Size::default(),
            other_size: Size::default(),
            sel: None,
            scroll: 0,
            follow: true,
            left: 0,
            context_panned: false,
            other_wall: None,
            wall_anchor: None,
            reveal_mapped: false,
            flow: Flow::default(),
            slots: 0,
        }
    }

    pub(crate) fn id(&self) -> SessionViewId {
        self.id
    }

    /// Context uses the full pane. The rolling activity wall keeps its row cap.
    pub(crate) fn wall_window_h(&self, window_rows: u16, area_h: u16) -> u16 {
        if self.in_context {
            return area_h;
        }
        let want = window_rows.saturating_mul(self.size.pitch());
        want.min(area_h)
    }

    pub(crate) fn max_scroll(&self, viewport_h: u16) -> usize {
        // Snap to whole rows so blocks are never clipped in half at the top edge.
        let pitch = usize::from(self.size.pitch());
        if viewport_h > 0 {
            // Show the last tile even when the viewport ends partway through a pitch.
            let visible = (usize::from(viewport_h) + usize::from(self.size.dims().2)) / pitch;
            return self.flow.rows.saturating_sub(visible.max(1) * pitch);
        }
        self.flow.rows
    }

    pub(crate) fn clamp_scroll(&mut self, viewport_h: u16) {
        let max = self.max_scroll(viewport_h);
        self.scroll = self.scroll.min(max);
    }

    /// Rows above the viewport in the wall, used by the draw pass.
    pub(crate) fn scroll_rows(&self, viewport_h: u16) -> usize {
        let max = self.max_scroll(viewport_h);
        let s = if self.follow {
            max
        } else {
            self.scroll.min(max)
        };
        s - s % usize::from(self.size.pitch())
    }

    pub(crate) fn max_left(&self) -> usize {
        self.flow.longest.saturating_sub(self.flow.per_row.into())
    }

    pub(crate) fn left_column(&self) -> usize {
        if self.in_context {
            self.left.min(self.max_left())
        } else {
            0
        }
    }

    pub(crate) fn ensure_visible(&mut self, viewport_h: u16) {
        let Some(ev) = self.sel else { return };
        let Some(b) = self.flow.block(ev) else {
            return;
        };
        if self.in_context {
            self.context_panned = false;
            let column = b.x / self.size.stride();
            let last_offset = usize::from(self.flow.per_row.saturating_sub(1));
            let left = self.left_column();
            if column < left || column > left + last_offset {
                self.left = left.clamp(column.saturating_sub(last_offset), column);
            }
        }
        let top = self.scroll_rows(viewport_h);
        if b.y < top {
            self.scroll = b.y;
            self.follow = false;
        } else if b.y + usize::from(self.size.tile_h()) > top + usize::from(viewport_h) {
            self.scroll = (b.y + usize::from(self.size.tile_h())).saturating_sub(viewport_h.into());
            self.scroll = self.scroll.next_multiple_of(self.size.pitch().into());
            self.follow = self.follow && self.scroll >= self.max_scroll(viewport_h);
        }
        self.clamp_scroll(viewport_h);
    }

    pub(crate) fn pan_horizontal(&mut self, right: bool) {
        let step = if right { PAN_STEP } else { -PAN_STEP };
        let left = self.left_column();
        self.left = left.saturating_add_signed(step).min(self.max_left());
        self.context_panned |= self.left != left;
    }

    /// Move the selection to a neighbouring slot. `slots` is the projection length;
    /// an imported wall with no slots has nowhere to move.
    pub(crate) fn move_sel(&mut self, dir: i8, viewport_h: u16, slots: usize, imported: bool) {
        if slots == 0 && imported {
            return;
        }
        let Some(cur) = self.sel else {
            self.sel = if dir > 0 {
                Some(0)
            } else {
                slots.checked_sub(1)
            };
            self.ensure_visible(viewport_h);
            return;
        };
        if let Some(next) = self.flow.neighbour(cur, dir) {
            self.sel = Some(next);
            self.ensure_visible(viewport_h);
        }
    }

    pub(crate) fn move_sel_linear(
        &mut self,
        dir: i8,
        viewport_h: u16,
        slots: usize,
        imported: bool,
    ) {
        if slots == 0 && imported {
            return;
        }
        let Some(cur) = self.sel else {
            self.sel = Some(0);
            if self.in_context {
                self.ensure_visible(viewport_h);
            }
            return;
        };
        let next = if dir > 0 {
            (cur + 1).min(slots.saturating_sub(1))
        } else {
            cur.saturating_sub(1)
        };
        if self.in_context && self.context_panned && cur == next {
            return;
        }
        self.sel = Some(next);
        self.ensure_visible(viewport_h);
    }

    /// Drop the inspection position for a new session clock. Geometry stays: the next
    /// draw refreshes it at the receiving pane's width.
    pub(crate) fn reset_inspection(&mut self) {
        self.sel = None;
        self.scroll = 0;
        self.follow = true;
        self.flow.width = 0;
    }
}

/// Registry of Session views by stable identity.
///
/// This stage creates exactly one view and reports it as the primary. Callers still
/// select a view explicitly (`get`/`get_mut` take an id), so L4.0b only has to add
/// per-(pane, tab) allocation and resolution here.
#[derive(Default)]
pub(crate) struct Views {
    primary: Option<SessionViewId>,
    views: BTreeMap<SessionViewId, SessionView>,
}

impl Views {
    pub(crate) fn new() -> Self {
        let id = SessionViewId(0);
        Self {
            primary: Some(id),
            views: BTreeMap::from([(id, SessionView::new(id))]),
        }
    }

    pub(crate) fn primary_id(&self) -> SessionViewId {
        self.primary.expect("a workspace always has a Session view")
    }

    pub(crate) fn primary(&self) -> &SessionView {
        self.get(self.primary_id())
    }

    pub(crate) fn primary_mut(&mut self) -> &mut SessionView {
        self.get_mut(self.primary_id())
    }

    pub(crate) fn get(&self, id: SessionViewId) -> &SessionView {
        self.views.get(&id).expect("session view id is live")
    }

    pub(crate) fn get_mut(&mut self, id: SessionViewId) -> &mut SessionView {
        self.views.get_mut(&id).expect("session view id is live")
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.views.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_starts_with_exactly_one_session_view() {
        let views = Views::new();
        assert_eq!(views.len(), 1);
        let id = views.primary_id();
        assert_eq!(views.get(id).id(), id);
        assert!(!views.get(id).in_context);
        assert_eq!(views.get(id).slots, 0);
    }
}
