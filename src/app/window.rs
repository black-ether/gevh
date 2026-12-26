//! Window-local layout and presentation state.
//!
//! [`WindowState`] is everything one window decides about how it shows the
//! workspace's resources: the BSP tree and focus, explicit tab strips with their
//! [`TabId`] allocator, zoom, one [`Views`] registry and interaction focus,
//! tab-keyed Detail and Answer inspection state, pending terminal restoration,
//! the wall window height and the window's rendering knobs.
//!
//! Ownership boundary:
//!
//! - The window references sessions only by the stable [`SessionId`] its views and
//!   Detail targets carry. It owns no snapshot, reader, playback engine or
//!   projection; those belong to `Workspace`'s `SessionRecord`.
//! - Terminal processes live in `Workspace` (`ws.shells`, `ws.missing_shells`).
//!   A terminal tab names its [`ShellId`] directly and explicit strip
//!   references are the only placement; `pending_shells` remembers the
//!   persistent shell launch configuration each reserved terminal identity must
//!   start once restoration is accepted.
//! - Shared preferences (appearance, shortcuts, layout presets, glyph/animation
//!   toggles) and transient frame/input state (hit rectangles, drags, menus,
//!   prompts, playback gestures, frame deadlines) stay on `App`.
//!
//! In L4.1 there is exactly one `WindowState`. Nothing here synchronises windows
//! or names another window owner.

use std::collections::{BTreeSet, HashMap};

use super::*;

/// Persistent configuration for a restored terminal that has not started yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PendingShell {
    pub(crate) executable: Option<std::path::PathBuf>,
    pub(crate) options: crate::pty::ShellOptions,
}

impl PendingShell {
    pub(crate) fn new(
        executable: Option<std::path::PathBuf>,
        options: crate::pty::ShellOptions,
    ) -> Self {
        Self {
            executable,
            options,
        }
    }
}

/// In-window identity of a selectable layout. Built-in layouts use their
/// stable menu index; named presets use their (unique) name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LayoutKey {
    BuiltIn(usize),
    Preset(String),
}

/// One terminal placement preserved inside an inactive layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ParkedShell {
    pub(crate) shell: ShellId,
    pub(crate) placements: usize,
}

/// Presentation of a layout that is not currently active. Its terminal slots
/// keep referring to the same live `ShellId` resources; nothing here owns a
/// process or duplicates emulator state. The body is the existing layout.conf
/// vocabulary so re-entry uses the normal validated restoration path. Groups
/// whose terminal was explicitly terminated while hidden are skipped rather
/// than resurrected.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParkedLayout {
    pub(crate) body: String,
    pub(crate) shells: HashMap<u32, ParkedShell>,
    pub(crate) excluded_groups: BTreeSet<u32>,
}

/// Everything one window shows and how it is arranged.
pub(crate) struct WindowState {
    /// BSP tree of panel panes, including focus. Pane ids are window-scoped and
    /// reused by replacement layouts.
    pub(crate) layout: crate::bsp::Layout,
    /// Explicit ordered tab strips by pane, each with its active tab identity.
    pub(crate) tabs: HashMap<crate::bsp::PaneId, TabStrip>,
    /// Monotonic window-local allocator: ids are never reused during this
    /// window's lifetime, including across layout replacement. A fresh
    /// `WindowState` starts a new window and a new allocator.
    next_tab_id: u64,
    /// Transient presentation override: this pane fills the window while focused.
    pub(crate) zoom: Option<crate::bsp::PaneId>,
    /// Per-view presentation and inspection state, by stable identity.
    pub(crate) views: Views,
    /// The Session view input last reached; unpinned Detail follows it.
    pub(crate) session_focus: Option<SessionViewId>,
    /// Per-tab Detail inspection state. A Detail tab owns its state until it
    /// closes; reopening the tab allocates a fresh tab and a fresh state.
    pub(crate) details: HashMap<TabId, DetailView>,
    /// Per-tab Answer inspection state.
    pub(crate) answers: HashMap<TabId, TextViewport>,
    /// Per-tab Notepad documents, keyed by the tab that owns each.
    pub(crate) notepads: HashMap<TabId, NotepadDoc>,
    /// Cursor/selection state of an untouched blank empty-pane fallback.
    pub(crate) empty_notepads: HashMap<crate::bsp::PaneId, NotepadDoc>,
    /// Terminal identities reserved by a restored layout that have not been
    /// spawned yet, with the persistent launch configuration each must use
    /// (`executable: None` = configured default). These are restoration slots,
    /// not detached terminal resources; placement lives in the strips, not
    /// here.
    pub(super) pending_shells: HashMap<ShellId, PendingShell>,
    /// Layouts visited in this window and left for another layout. Their
    /// terminal placements remain live references to the same `ShellId`
    /// resources until their layout is restored or the shell is terminated.
    pub(crate) inactive_layouts: HashMap<LayoutKey, ParkedLayout>,
    /// The layout currently loaded from the layout menu, when it came from a
    /// menu-addressable built-in or preset. `None` covers the initial/direct
    /// restored layout.
    pub(crate) active_layout: Option<LayoutKey>,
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
            tabs: HashMap::new(),
            next_tab_id: 0,
            zoom: None,
            views: Views::new(),
            session_focus: None,
            details: HashMap::new(),
            answers: HashMap::new(),
            notepads: HashMap::new(),
            empty_notepads: HashMap::new(),
            pending_shells: HashMap::new(),
            inactive_layouts: HashMap::new(),
            active_layout: None,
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

    /// Allocate the next window-local tab identity.
    pub(crate) fn allocate_tab_id(&mut self) -> TabId {
        let id = TabId(self.next_tab_id);
        self.next_tab_id = self.next_tab_id.checked_add(1).expect("tab ID exhausted");
        id
    }

    pub(crate) fn tab_strip(&self, pane: crate::bsp::PaneId) -> Option<&TabStrip> {
        self.tabs.get(&pane)
    }

    pub(crate) fn tab_strip_mut(&mut self, pane: crate::bsp::PaneId) -> Option<&mut TabStrip> {
        self.tabs.get_mut(&pane)
    }

    /// Number of explicit terminal tab placements for `shell`, across the
    /// active layout and every inactive layout visited in this window.
    pub(crate) fn shell_placement_count(&self, shell: ShellId) -> usize {
        let kind = TabKind::Shell(shell);
        let active: usize = self
            .tabs
            .values()
            .map(|strip| strip.tabs().iter().filter(|tab| tab.kind() == kind).count())
            .sum();
        // Identical parked copies under multiple layout keys (for example a
        // preset saved from a built-in layout) describe one hidden placement,
        // not one per alias.
        let mut seen: Vec<&ParkedLayout> = Vec::new();
        let mut inactive = 0usize;
        for layout in self.inactive_layouts.values() {
            if seen.contains(&layout) {
                continue;
            }
            seen.push(layout);
            inactive = inactive.saturating_add(
                layout
                    .shells
                    .iter()
                    .filter(|(group, placed)| {
                        !layout.excluded_groups.contains(group) && placed.shell == shell
                    })
                    .map(|(_, placed)| placed.placements)
                    .sum::<usize>(),
            );
        }
        active.saturating_add(inactive)
    }
}
