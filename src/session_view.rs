//! Session presentation and inspection state.
//!
//! A [`SessionView`] owns everything that decides how one Session wall is shown and
//! inspected: display mode, brick size, selection, viewport, horizontal pan, reflow
//! bookkeeping and the geometry cache. The session itself, its shared projection and
//! the recording clock stay in the workspace's `SessionRecord`, so another view never
//! duplicates session data.
//!
//! Views have stable identities (`SessionViewId`), independent of the pane or tab
//! that displays them. `App` allocates one per open Session tab — the pane's Session
//! tab and each extra Session tab — and keeps the mapping, so two panels or two tabs
//! in one panel each render and inspect their own view. Rendering and input name the
//! view they act on; nothing is installed or swapped for the duration of a frame.
//!
//! Boundaries (see `app/workspace.rs` for the other side):
//!
//! - Shared session data, its installed snapshot and its shared projection live on
//!   the session's `SessionRecord` in the workspace, once per session. They are
//!   derived from the snapshot and do not depend on how any view is configured.
//! - The recording/playback engine, the live reader and the demo clock live on that
//!   same record. The window's layout, views and focus live in `WindowState`; `App`
//!   keeps only transient input state: the timeline drag gesture and the frame deadline.
//! - Everything in this module is per view: inspection state, the derived slot count
//!   for the current mode, and the geometry cache built for that view's mode and size.

use std::collections::BTreeMap;

use crate::app::{DetailTarget, SessionId};
use crate::layout::{Flow, Size};

/// Distance one horizontal pan step moves the Context wall, in occurrences.
const PAN_STEP: isize = 3;

/// Stable identity of a Session view, allocated once and never derived from a pane
/// or tab position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SessionViewId(u64);

/// The inspection position saved for the mode a wall is not showing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SavedWall {
    pub(crate) selected: Option<DetailTarget>,
    pub(crate) anchor: Option<(DetailTarget, usize)>,
    pub(crate) scroll: usize,
    pub(crate) follow: bool,
}

/// Inspection state and geometry local to one Session view.
pub(crate) struct SessionView {
    id: SessionViewId,
    /// The session whose authoritative record and projection this view inspects,
    /// or `None` for the empty Session presentation shown when the final
    /// automatic Session tab has no fallback tab and its session ended. The
    /// empty presentation binds no record and never names a synthetic one.
    pub(crate) session: Option<SessionId>,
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
    pub(crate) wall_anchor: Option<(DetailTarget, usize)>,
    /// The mode toggle wants the mapped selection revealed after layout.
    pub(crate) reveal_mapped: bool,
    /// Geometry cache for this view's size, mode and projection length.
    pub(crate) flow: Flow,
    /// Slots in the current mode: activities on the Execution wall, round inputs on
    /// the Context wall. Derived from the record's shared projection when a snapshot
    /// is installed. The live demo wall uses the demo record's arrival count
    /// instead, because its length is a clock reading rather than a projection.
    pub(crate) slots: usize,
    /// Window-local provenance: an automatic Session tab (created by automatic
    /// tab creation, a default pane strip or layout restore of the default
    /// Session slot) is removed when its session reaches a terminal lifecycle
    /// state; a manually created or deliberately rebound view is kept. Never
    /// stored on `SessionRecord` and never persisted.
    pub(crate) automatic: bool,
}

impl SessionView {
    fn new(id: SessionViewId, session: SessionId) -> Self {
        Self {
            id,
            session: Some(session),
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
            automatic: false,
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

    /// Drop every position that names a session the view is no longer showing: the
    /// selection, the saved other-mode position, the reflow anchor, a pending mapped
    /// reveal, the Context pan and the geometry cache.
    ///
    /// Called when the stream is restarted or another recording is attached. The view's
    /// identity, display mode and brick sizes are presentation preferences and stay, and
    /// pins live on `App` because they are per Detail, not per view. `follow` is the
    /// caller's decision: a live stream should keep following, a recording restarts parked.
    pub(crate) fn reset_for_replacement(&mut self, follow: bool) {
        self.sel = None;
        self.slots = 0;
        self.scroll = 0;
        self.follow = follow;
        self.wall_anchor = None;
        self.other_wall = None;
        self.reveal_mapped = false;
        self.left = 0;
        self.context_panned = false;
        self.flow = Flow::default();
    }
}

/// Registry of Session views by stable identity.
///
/// `App` decides which (pane, tab) owns which id; this registry only allocates,
/// looks up and drops views. Identities are never reused, so a stale id can only
/// refer to a view that no longer exists, not to a different one.
#[derive(Default)]
pub(crate) struct Views {
    next: u64,
    views: BTreeMap<SessionViewId, SessionView>,
}

impl Views {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Give a new Session tab its own view bound to the session it inspects.
    /// Numbers increase, so registry order is allocation order.
    pub(crate) fn allocate(&mut self, session: SessionId) -> SessionViewId {
        let id = SessionViewId(self.next);
        self.next = self.next.checked_add(1).expect("session view ID exhausted");
        self.views.insert(id, SessionView::new(id, session));
        id
    }

    /// Drop a view whose tab, pane or layout is gone.
    pub(crate) fn remove(&mut self, id: SessionViewId) {
        self.views.remove(&id);
    }

    pub(crate) fn contains(&self, id: SessionViewId) -> bool {
        self.views.contains_key(&id)
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = SessionViewId> + '_ {
        self.views.keys().copied()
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
    fn allocation_gives_each_view_a_distinct_live_identity() {
        let mut views = Views::new();
        let session = SessionId::from_test(0);
        let first = views.allocate(session);
        let second = views.allocate(session);
        assert_ne!(first, second);
        assert_eq!(views.len(), 2);
        assert_eq!(views.get(first).id(), first);
        assert_eq!(views.get(first).session, Some(session));
        assert!(!views.get(first).in_context);
        assert_eq!(views.get(first).slots, 0);
        views.remove(first);
        assert!(!views.contains(first));
        assert!(views.contains(second));
        // Identity is never reused, even after its view is dropped.
        assert_ne!(views.allocate(session), first);
    }
}
