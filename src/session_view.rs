//! Session presentation and inspection state.
//!
//! A [`SessionView`] owns everything that decides how one Session wall is shown and
//! inspected: display mode, per-mode brick sizes, selection, viewport, horizontal pan,
//! reflow bookkeeping and the geometry cache. The session itself, its shared projection
//! and the recording clock stay in the workspace's `SessionRecord`, so another view
//! never duplicates session data.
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
//! - Everything in this module is per view: inspection state for every wall mode, the
//!   derived slot count per mode, and the geometry cache built for that view's current
//!   mode and size.

use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};

use crate::app::{DetailTarget, SessionId};
use crate::layout::{Flow, Size};

/// Distance one horizontal pan step moves the Context wall, in occurrences.
const PAN_STEP: isize = 3;

/// A Session wall presentation mode.
///
/// Modes are displayed and cycled through [`WallMode::ALL`], so switching never
/// assumes there are only two of them. New modes keep their inspection state in
/// their own [`WallState`] slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum WallMode {
    #[default]
    Round,
    Context,
    Turn,
    Execution,
}

impl WallMode {
    /// Every mode in display, number-key and switching order.
    pub(crate) const ALL: [Self; 4] = [Self::Turn, Self::Round, Self::Execution, Self::Context];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Round => "Round",
            Self::Context => "Context",
            Self::Turn => "Turn",
            Self::Execution => "Execution",
        }
    }

    pub(crate) fn short_label(self) -> &'static str {
        match self {
            Self::Round => "Rnd",
            Self::Context => "Ctx",
            Self::Turn => "Trn",
            Self::Execution => "Exec",
        }
    }

    pub(crate) fn initial(self) -> &'static str {
        match self {
            Self::Round => "R",
            Self::Context => "C",
            Self::Turn => "T",
            Self::Execution => "E",
        }
    }

    /// The mode named by number key `1`–`4` in [`WallMode::ALL`] order.
    pub(crate) fn from_digit(digit: char) -> Option<Self> {
        let index = usize::try_from(digit.to_digit(10)?.checked_sub(1)?).ok()?;
        Self::ALL.get(index).copied()
    }

    /// The next mode in [`WallMode::ALL`], wrapping after the last one.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&mode| mode == self)
            .expect("every wall mode is listed in WallMode::ALL");
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub(crate) fn is_context(self) -> bool {
        self == Self::Context
    }

    pub(crate) fn is_turn(self) -> bool {
        self == Self::Turn
    }

    pub(crate) fn is_execution(self) -> bool {
        self == Self::Execution
    }
}

/// Stable identity of a Session view, allocated once and never derived from a pane
/// or tab position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SessionViewId(u64);

/// Inspection state and geometry local to one Session view in one wall mode.
#[derive(Default)]
pub(crate) struct WallState {
    /// Brick size for this mode.
    pub(crate) size: Size,
    /// Selected slot in this mode's projection.
    pub(crate) sel: Option<usize>,
    pub(crate) scroll: usize,
    /// Keep the newest rows in view until the user scrolls up.
    pub(crate) follow: bool,
    /// Context horizontal pan, in occurrences.
    pub(crate) left: usize,
    /// The user panned away from the selected occurrence.
    pub(crate) context_panned: bool,
    /// Top slot and scroll kept across reflow while Follow is off.
    pub(crate) wall_anchor: Option<(DetailTarget, usize)>,
    /// The mode switch wants the mapped selection revealed after layout.
    pub(crate) reveal_mapped: bool,
    /// Geometry cache for this view's mode, size and projection length.
    pub(crate) flow: Flow,
    /// Slots in this mode: activity bricks on the Round wall, inputs on the
    /// Context wall, turns on the Turn wall and semantic executions on the
    /// Execution wall. Derived from the record's shared projection when a snapshot
    /// is installed. The live demo wall uses the demo record's arrival count
    /// instead, because its length is a clock reading rather than a projection.
    pub(crate) slots: usize,
    /// Whether this mode has been entered (or is the view's initial mode). An
    /// unvisited mode still has a size preference and derived slot count, but no
    /// inspection position of its own yet.
    pub(crate) initialized: bool,
}

/// Inspection state and geometry local to one Session view.
pub(crate) struct SessionView {
    id: SessionViewId,
    /// The session whose authoritative record and projection this view inspects,
    /// or `None` for the empty Session presentation shown when the final
    /// automatic Session tab has no fallback tab and its session ended. The
    /// empty presentation binds no record and never names a synthetic one.
    pub(crate) session: Option<SessionId>,
    /// The wall mode currently shown by this view.
    pub(crate) mode: WallMode,
    /// Inspection state for every wall mode, so each mode is addressed by its
    /// typed key instead of a current/other pair.
    states: BTreeMap<WallMode, WallState>,
    /// Window-local provenance: an automatic Session tab (created by automatic
    /// tab creation, a default pane strip or layout restore of the default
    /// Session slot) is removed when its session reaches a terminal lifecycle
    /// state; a manually created or deliberately rebound view is kept. Never
    /// stored on `SessionRecord` and never persisted.
    pub(crate) automatic: bool,
}

impl SessionView {
    fn new(id: SessionViewId, session: SessionId) -> Self {
        let mut states: BTreeMap<WallMode, WallState> = WallMode::ALL
            .into_iter()
            .map(|mode| (mode, WallState::default()))
            .collect();
        let initial = states
            .get_mut(&WallMode::default())
            .expect("the default wall mode has state");
        initial.follow = true;
        initial.initialized = true;
        Self {
            id,
            session: Some(session),
            mode: WallMode::default(),
            states,
            automatic: false,
        }
    }

    pub(crate) fn id(&self) -> SessionViewId {
        self.id
    }

    /// Inspection state for `mode`, whether or not it is the mode being shown.
    pub(crate) fn state(&self, mode: WallMode) -> &WallState {
        self.states
            .get(&mode)
            .expect("every wall mode has inspection state")
    }

    /// Mutable inspection state for `mode`.
    pub(crate) fn state_mut(&mut self, mode: WallMode) -> &mut WallState {
        self.states.entry(mode).or_default()
    }

    pub(crate) fn current(&self) -> &WallState {
        self.state(self.mode)
    }

    pub(crate) fn current_mut(&mut self) -> &mut WallState {
        self.state_mut(self.mode)
    }

    /// Set the displayed mode and mark it visited. Selection mapping and geometry
    /// invalidation belong to the caller.
    pub(crate) fn set_mode(&mut self, mode: WallMode) {
        self.mode = mode;
        self.state_mut(mode).initialized = true;
    }

    /// Context uses the full pane. The rolling activity wall keeps its row cap.
    pub(crate) fn wall_window_h(&self, window_rows: u16, area_h: u16) -> u16 {
        if self.mode.is_context() {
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
        if self.mode.is_context() {
            self.left.min(self.max_left())
        } else {
            0
        }
    }

    pub(crate) fn ensure_visible(&mut self, viewport_h: u16) {
        let Some(ev) = self.sel else { return };
        let Some((bx, by)) = self.flow.block(ev).map(|b| (b.x, b.y)) else {
            return;
        };
        if self.mode.is_context() {
            self.context_panned = false;
            let column = bx / self.size.stride();
            let last_offset = usize::from(self.flow.per_row.saturating_sub(1));
            let left = self.left_column();
            if column < left || column > left + last_offset {
                self.left = left.clamp(column.saturating_sub(last_offset), column);
            }
        }
        let top = self.scroll_rows(viewport_h);
        if by < top {
            self.scroll = by;
            self.follow = false;
        } else if by + usize::from(self.size.tile_h()) > top + usize::from(viewport_h) {
            self.scroll = (by + usize::from(self.size.tile_h())).saturating_sub(viewport_h.into());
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
            if self.mode.is_context() {
                self.ensure_visible(viewport_h);
            }
            return;
        };
        let next = if dir > 0 {
            (cur + 1).min(slots.saturating_sub(1))
        } else {
            cur.saturating_sub(1)
        };
        if self.mode.is_context() && self.context_panned && cur == next {
            return;
        }
        self.sel = Some(next);
        self.ensure_visible(viewport_h);
    }

    /// Drop every position that names a session the view is no longer showing in
    /// every mode: selection, scroll, reflow anchors, pending mapped reveal, pan and
    /// geometry caches. Brick sizes and the displayed mode stay presentation
    /// preferences, and pins live on `App` because they are per Detail, not per view.
    /// `follow` is the caller's decision for the displayed mode: a live stream should
    /// keep following, a recording restarts parked.
    pub(crate) fn reset_for_replacement(&mut self, follow: bool) {
        let current = self.mode;
        for (&mode, state) in &mut self.states {
            state.sel = None;
            state.slots = 0;
            state.scroll = 0;
            state.follow = mode == current && follow;
            state.wall_anchor = None;
            state.reveal_mapped = false;
            state.left = 0;
            state.context_panned = false;
            state.flow = Flow::default();
            state.initialized = mode == current;
        }
    }
}

impl Deref for SessionView {
    type Target = WallState;

    fn deref(&self) -> &WallState {
        self.current()
    }
}

impl DerefMut for SessionView {
    fn deref_mut(&mut self) -> &mut WallState {
        self.current_mut()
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
        assert_eq!(views.get(first).mode, WallMode::Round);
        assert_eq!(views.get(first).slots, 0);
        assert_eq!(
            views.get(first).state(WallMode::Context).slots,
            0,
            "each mode has independently addressable state"
        );
        views.remove(first);
        assert!(!views.contains(first));
        assert!(views.contains(second));
        // Identity is never reused, even after its view is dropped.
        assert_ne!(views.allocate(session), first);
    }

    #[test]
    fn wall_modes_cycle_through_every_listed_mode() {
        let mut mode = WallMode::ALL[0];
        let mut seen = Vec::new();
        for _ in 0..WallMode::ALL.len() {
            seen.push(mode);
            mode = mode.next();
        }
        assert_eq!(seen, WallMode::ALL);
        assert_eq!(mode, WallMode::ALL[0]);
    }
}
