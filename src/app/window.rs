//! Window-local layout and presentation state.
//!
//! [`WindowState`] is everything one window decides about how it shows the
//! workspace's resources: the BSP tree and focus, pane kinds and tab collections,
//! zoom, one [`Views`] registry with its pane/tab mappings and interaction focus,
//! per-pane Detail and Answer inspection state, pending layout restoration input,
//! the wall window height and the window's rendering knobs.
//!
//! Ownership boundary:
//!
//! - The window references sessions only by the stable [`SessionId`] its views and
//!   Detail targets carry. It owns no snapshot, reader, playback engine or
//!   projection; those belong to `Workspace`'s `SessionRecord`.
//! - Terminal processes stay in `App.shells` until L4.1d; `pending_shells` here is
//!   only the restore plan keyed by pane.
//! - Shared preferences (appearance, shortcuts, layout presets, glyph/animation
//!   toggles) and transient frame/input state (hit rectangles, drags, menus,
//!   prompts, playback gestures, frame deadlines) stay on `App`.
//!
//! In L4.1 there is exactly one `WindowState`. Nothing here synchronises windows
//! or names another window owner.

use std::collections::{HashMap, HashSet};

use super::*;

/// Everything one window shows and how it is arranged.
pub(crate) struct WindowState {
    /// BSP tree of panel panes, including focus. Pane ids are window-scoped and
    /// reused by replacement layouts.
    pub(crate) layout: crate::bsp::Layout,
    /// What each pane is showing, by pane id.
    pub(crate) kinds: HashMap<crate::bsp::PaneId, pane::Kind>,
    /// Additional Session tabs per pane, as per-pane ordinals (L4.1c.2 replaces
    /// these with an explicit tab strip).
    pub(crate) session_tabs: HashMap<crate::bsp::PaneId, Vec<usize>>,
    /// Default tabs hidden by the user, per pane.
    pub(crate) closed_tabs: HashSet<(crate::bsp::PaneId, pane::Kind)>,
    /// Transient presentation override: this pane fills the window while focused.
    pub(crate) zoom: Option<crate::bsp::PaneId>,
    /// Per-view presentation and inspection state, by stable identity.
    pub(crate) views: Views,
    /// Which view displays each Session tab. `None` is the pane's Session tab,
    /// `Some(n)` is its extra Session tab `n`.
    pub(crate) view_ids: HashMap<(crate::bsp::PaneId, Option<usize>), SessionViewId>,
    /// The Session view input last reached; unpinned Detail follows it.
    pub(crate) session_focus: Option<SessionViewId>,
    /// Per-pane Detail inspection state.
    pub(crate) details: HashMap<crate::bsp::PaneId, DetailView>,
    /// Per-pane Answer inspection state.
    pub(crate) answers: HashMap<crate::bsp::PaneId, TextViewport>,
    /// Terminal tabs a restored layout still has to spawn, per pane.
    pub(super) pending_shells: HashMap<crate::bsp::PaneId, PendingTabs>,
    /// The wall is a rolling window: this many block rows are shown at most.
    pub(crate) window_rows: u16,
    /// Detail playback renders ASCII-only transport glyphs.
    pub(crate) ascii_playback: bool,
    /// Characters per second for Detail text reveal.
    pub(crate) reveal_rate: u32,
}

impl WindowState {
    pub(crate) fn new() -> Self {
        Self {
            layout: crate::bsp::Layout::new(0),
            // The wall is pane 0: same tree, same dividers, same drag-to-resize as
            // everything else.
            kinds: HashMap::from([(0, pane::Kind::Wall)]),
            session_tabs: HashMap::new(),
            closed_tabs: HashSet::new(),
            zoom: None,
            views: Views::new(),
            view_ids: HashMap::new(),
            session_focus: None,
            details: HashMap::new(),
            answers: HashMap::new(),
            pending_shells: HashMap::new(),
            window_rows: 5,
            ascii_playback: std::env::var_os("GEVH_ASCII").is_some()
                || std::env::var("TERM").is_ok_and(|term| term == "dumb"),
            reveal_rate: std::env::var("GEVH_REVEAL_CPS")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|n| *n > 0)
                .unwrap_or(60),
        }
    }
}
