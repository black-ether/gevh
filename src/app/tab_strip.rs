//! Explicit, ordered tab strips owned by [`WindowState`](super::WindowState).
//!
//! A [`TabId`] is window-local, allocated monotonically by the window and never
//! reused, so a stale identity cannot resolve to a replacement tab. A [`Tab`]
//! names what it shows directly: a [`SessionViewId`] for a Session tab, a
//! [`ShellId`] for a terminal tab, or one of the fixed panel kinds. Position is
//! carried by the strip's `Vec`, never by the identity.
//!
//! Session tabs also carry a compatibility slot: `0` is the pane's default
//! `session` tab and `n > 0` is the additional `session-n` tab used by labels
//! and the existing `layout.conf` vocabulary. The slot is *not* identity and
//! never names a tab on its own; the [`SessionViewId`] does.

use super::*;

/// Stable identity of one tab for the lifetime of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub(super) u64);

impl TabId {
    #[cfg(test)]
    pub(crate) fn value(self) -> u64 {
        self.0
    }
}

/// What a tab shows. Every Session tab names its own view and every terminal
/// tab names its own shell; there is no Wall/SessionTab ordinal distinction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TabKind {
    Session(SessionViewId),
    Shell(ShellId),
    Detail,
    Answer,
    System,
    Changes,
    Notepad,
}

/// One tab in a strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tab {
    id: TabId,
    kind: TabKind,
    /// Compatibility label/persistence slot for a Session tab: 0 is the
    /// pane's default `session` tab, n > 0 is additional `session-n`.
    session_slot: usize,
}

impl Tab {
    /// A non-Session tab.
    pub(crate) fn new(id: TabId, kind: TabKind) -> Self {
        debug_assert!(!matches!(kind, TabKind::Session(_)));
        Self {
            id,
            kind,
            session_slot: 0,
        }
    }

    /// A Session tab with its own view and compatibility slot.
    pub(crate) fn session(id: TabId, view: SessionViewId, slot: usize) -> Self {
        Self {
            id,
            kind: TabKind::Session(view),
            session_slot: slot,
        }
    }

    pub(crate) fn id(self) -> TabId {
        self.id
    }

    pub(crate) fn kind(self) -> TabKind {
        self.kind
    }

    pub(crate) fn session_slot(self) -> usize {
        self.session_slot
    }

    /// Compatibility view of this tab in the public `PaneKind` vocabulary.
    /// Session tabs map to `Wall` (slot 0) or `SessionTab(n)`; the mapping is
    /// derived from the explicit kind and slot, never stored separately.
    pub(crate) fn legacy_kind(self) -> crate::app::pane::Kind {
        match self.kind {
            TabKind::Session(_) if self.session_slot == 0 => crate::app::pane::Kind::Wall,
            TabKind::Session(_) => crate::app::pane::Kind::SessionTab(self.session_slot),
            TabKind::Shell(shell) => crate::app::pane::Kind::Shell(shell),
            TabKind::Detail => crate::app::pane::Kind::Detail,
            TabKind::Answer => crate::app::pane::Kind::Answer,
            TabKind::System => crate::app::pane::Kind::System,
            TabKind::Changes => crate::app::pane::Kind::Changes,
            TabKind::Notepad => crate::app::pane::Kind::Notepad,
        }
    }
}

/// An ordered tab strip with an active identity. Invariants: tab ids are
/// unique, and `active` is `Some` exactly when the strip is non-empty, always
/// naming a tab still in the strip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TabStrip {
    tabs: Vec<Tab>,
    active: Option<TabId>,
}

impl TabStrip {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    #[cfg(test)]
    pub(crate) fn active(&self) -> Option<TabId> {
        self.active
    }

    pub(crate) fn active_tab(&self) -> Option<Tab> {
        self.active.and_then(|id| self.tab(id))
    }

    pub(crate) fn tab(&self, id: TabId) -> Option<Tab> {
        self.tabs.iter().copied().find(|tab| tab.id == id)
    }

    pub(crate) fn contains(&self, id: TabId) -> bool {
        self.tab(id).is_some()
    }

    pub(crate) fn position(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub(crate) fn len(&self) -> usize {
        self.tabs.len()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Append a tab. A duplicate identity is rejected without mutating the
    /// strip; the first tab becomes active.
    pub(crate) fn push(&mut self, tab: Tab) -> bool {
        self.insert(self.tabs.len(), tab)
    }

    /// Insert a tab at `index` (clamped). A duplicate identity is rejected
    /// without mutating the strip; an empty strip takes the inserted tab.
    pub(crate) fn insert(&mut self, index: usize, tab: Tab) -> bool {
        if self.contains(tab.id) {
            return false;
        }
        let index = index.min(self.tabs.len());
        self.tabs.insert(index, tab);
        if self.active.is_none() {
            self.active = Some(tab.id);
        }
        true
    }

    /// Make an existing tab active. A stale or unknown identity changes
    /// nothing.
    pub(crate) fn activate(&mut self, id: TabId) -> bool {
        if self.contains(id) {
            self.active = Some(id);
            true
        } else {
            false
        }
    }

    /// Remove a tab. If it was active, the neighbor that takes its place (or
    /// the last remaining tab) becomes active; an emptied strip has no active
    /// tab.
    pub(crate) fn remove(&mut self, id: TabId) -> Option<Tab> {
        let index = self.position(id)?;
        let tab = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(|tab| tab.id);
        }
        Some(tab)
    }

    /// Drop every tab that does not satisfy `keep`, returning the removed tabs
    /// in strip order. An active tab that is removed follows the same neighbor
    /// fallback as [`TabStrip::remove`].
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Tab) -> bool) -> Vec<Tab> {
        let old = std::mem::take(&mut self.tabs);
        let active_index = self
            .active
            .and_then(|id| old.iter().position(|tab| tab.id == id));
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(old.len());
        for (index, tab) in old.into_iter().enumerate() {
            if keep(&tab) {
                kept.push((index, tab));
            } else {
                removed.push(tab);
            }
        }
        self.tabs = kept.iter().map(|(_, tab)| *tab).collect();
        if self.active.is_some_and(|id| !self.contains(id)) {
            self.active = active_index
                .and_then(|index| kept.iter().find(|(position, _)| *position > index))
                .or_else(|| kept.last())
                .map(|(_, tab)| tab.id);
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: u64) -> TabId {
        TabId(value)
    }

    fn detail(value: u64) -> Tab {
        Tab::new(id(value), TabKind::Detail)
    }

    #[test]
    fn tab_ids_stay_stable_when_neighbors_close_and_order_changes() {
        let mut strip = TabStrip::new();
        strip.push(detail(1));
        strip.push(Tab::new(id(2), TabKind::Answer));
        strip.push(Tab::new(id(3), TabKind::System));
        assert!(strip.activate(id(2)));
        assert_eq!(strip.active(), Some(id(2)));

        assert_eq!(strip.remove(id(1)).map(Tab::id), Some(id(1)));
        assert_eq!(strip.remove(id(3)).map(Tab::id), Some(id(3)));
        assert_eq!(strip.active(), Some(id(2)));
        assert_eq!(
            strip.tabs().iter().map(|tab| tab.id()).collect::<Vec<_>>(),
            [id(2)]
        );

        // Inserting before the survivor changes its position, not its identity.
        assert!(strip.insert(0, detail(4)));
        assert_eq!(strip.active(), Some(id(2)));
        assert_eq!(
            strip.tabs().iter().map(|tab| tab.id()).collect::<Vec<_>>(),
            [id(4), id(2)]
        );
        assert_eq!(strip.tab(id(2)).map(Tab::kind), Some(TabKind::Answer));
    }

    #[test]
    fn active_follows_removal_and_never_names_a_removed_tab() {
        let mut strip = TabStrip::new();
        assert_eq!(strip.active(), None);

        assert!(strip.push(detail(1)));
        assert_eq!(strip.active(), Some(id(1)));
        assert!(!strip.activate(id(9)), "unknown id changes nothing");
        assert_eq!(strip.active(), Some(id(1)));

        strip.push(detail(2));
        strip.push(detail(3));
        strip.activate(id(2));
        assert_eq!(strip.remove(id(2)).map(Tab::id), Some(id(2)));
        assert_eq!(strip.active(), Some(id(3)), "the next tab takes over");

        strip.activate(id(3));
        strip.remove(id(3));
        assert_eq!(strip.active(), Some(id(1)), "the last remaining tab");
        strip.remove(id(1));
        assert_eq!(strip.active(), None);
        assert!(strip.is_empty());

        // A tab removed from the middle cannot remain or revive as active.
        strip.push(detail(4));
        strip.push(detail(5));
        strip.activate(id(4));
        let removed = strip.retain(|tab| tab.id() != id(4));
        assert_eq!(
            removed.iter().map(|tab| tab.id()).collect::<Vec<_>>(),
            [id(4)]
        );
        assert_eq!(strip.active(), Some(id(5)));
        assert!(!strip.contains(id(4)));
    }

    #[test]
    fn retain_removes_active_with_the_same_neighbor_fallback_as_remove() {
        let mut strip = TabStrip::new();
        for value in 1..=5 {
            strip.push(detail(value));
        }
        assert!(strip.activate(id(2)));

        // Removing the active tab and its right neighbor skips both and lands
        // on the next survivor to the right.
        let removed = strip.retain(|tab| tab.id() != id(2) && tab.id() != id(3));
        assert_eq!(
            removed.iter().map(|tab| tab.id()).collect::<Vec<_>>(),
            [id(2), id(3)]
        );
        assert_eq!(strip.active(), Some(id(4)));

        // At the end of the strip the last remaining tab takes over.
        assert!(strip.activate(id(5)));
        let removed = strip.retain(|tab| tab.id() == id(1));
        assert_eq!(
            removed.iter().map(|tab| tab.id()).collect::<Vec<_>>(),
            [id(4), id(5)]
        );
        assert_eq!(strip.active(), Some(id(1)));
    }

    #[test]
    fn duplicate_tab_identity_is_rejected() {
        let mut strip = TabStrip::new();
        assert!(strip.push(detail(1)));
        assert!(!strip.push(detail(1)));
        assert!(!strip.insert(0, detail(1)));
        assert_eq!(strip.len(), 1);
        assert_eq!(strip.active(), Some(id(1)));

        // A closed identity can be tested later, but the strip itself refuses
        // it until a fresh identity is allocated.
        strip.remove(id(1));
        assert!(!strip.contains(id(1)));
        assert!(strip.push(detail(2)));
        assert_eq!(
            strip.tabs().iter().map(|tab| tab.id()).collect::<Vec<_>>(),
            [id(2)]
        );
    }
}
