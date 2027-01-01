//! App state, input handling and the redraw schedule.
//!
//! `App` coordinates the workspace (session resources and their lifecycle), the
//! window (`WindowState`: layout, panes, tabs, views and inspection state) and
//! transient input/frame coordination plus shared preferences. Everything runs in
//! one process with one window.
//!
//! The redraw rule lives here: `next_wakeup()` returns how long the event loop may block.
//! `None` means "nothing can change until input arrives" — the loop then blocks with no timer,
//! so an idle wall costs no redraws.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::data::{self, Event, Question, QuestionSource, Status};
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use crate::layout::{Flow, Size};
use crate::notepad_settings::NotepadSettings;
use crate::session::playback::{Playback, PlaybackAction};
use crate::session::Repository;
use crate::session_view::{SessionView, SessionViewId, Views, WallMode};
pub(crate) use detail::{DetailId, DetailTarget, DetailView, TextViewport};
use input_mouse::{ContextDrag, Drag};
#[allow(unused_imports)]
pub(crate) use notepad::{cursor_row, cursor_visual_col, wrap_text, NotepadDoc, PendingDiscard};
pub(crate) use notes::{
    LayoutRestoreContext, NoteAvailability, NoteConflictAction, NoteConflictChoice,
    NoteConflictContinuation, NoteConflictKind, NoteConflictPrompt, NoteConflictStage,
    NoteDiscardSet, NoteDiskContent, NoteId, NoteMenu, NoteRename, NoteSaveError, NoteTabConfig,
};
use playback::TimelineDrag;
#[allow(unused_imports)]
pub(crate) use search::SearchResult;
pub(crate) use storage::{StoragePageState, StorageScanState};
pub use tab_strip::TabId;
pub(crate) use tab_strip::{Tab, TabKind, TabStrip};
pub use terminal_access::{
    validate_terminal_geometry, PendingTerminalInput, TerminalAccessError, TerminalCapture,
    TerminalCreateOptions, TerminalCreation, TerminalCursor, TerminalDimensions, TerminalExit,
    TerminalInputAction, TerminalInputOutcome, TerminalInputReceipt, TerminalKey,
    TerminalPlacement, TerminalRecording, TerminalRecordingState, TerminalResize,
    TerminalScreenRow, TerminalSignal, TerminalStatus, TerminalSummary, DEFAULT_TERMINAL_COLUMNS,
    DEFAULT_TERMINAL_ROWS, MAX_TERMINAL_CELLS, MAX_TERMINAL_COLUMNS, MAX_TERMINAL_ROWS,
};
pub use terminal_events::{TerminalEventKind, TerminalRemovedReason};
pub(crate) use workspace::SessionId;
pub(crate) use workspace::{
    DemoSession, LoadingSession, RecordedSession, SessionRecord, SessionSource, StaticSession,
    Workspace,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Live,
    Stress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyphs {
    Text,
    Emoji,
}

pub const TAB_TYPES: [(&str, Option<pane::Kind>); 7] = [
    ("Session", Some(pane::Kind::Wall)),
    ("Details", Some(pane::Kind::Detail)),
    ("Feedback", Some(pane::Kind::Answer)),
    ("Request", Some(pane::Kind::System)),
    ("Changes", Some(pane::Kind::Changes)),
    ("Shell", None),
    ("Notepad", Some(pane::Kind::Notepad)),
];

pub struct ShellMenu {
    pub choices: Vec<std::path::PathBuf>,
    pub selected: usize,
}

/// Selection state of the detached-terminal submenu of the tab menu.
pub struct DetachedMenu {
    pub selected: usize,
    /// Trigger rectangle when opened from the header recovery indicator.
    pub anchor: Option<Rect>,
}

/// Selection state of the active-session submenu of the tab menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionMenu {
    pub selected: usize,
}

/// Selection, filter and per-harness cache of the on-demand Discover popup.
/// Catalogs load only when Discover opens, a harness tab is first selected or
/// an explicit refresh is requested; filtering and navigation use the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverMenu {
    pub harness: catalog::Harness,
    /// Cached catalog entries per harness (`Harness::index`).
    pub(crate) cache: [Option<Vec<catalog::CatalogEntry>>; 2],
    pub(crate) errors: [Option<String>; 2],
    /// Indices into the selected harness cache matching the filter.
    pub(crate) matches: Vec<usize>,
    pub(crate) filter: String,
    pub(crate) selected: usize,
    /// Visible match positions selected by Shift+Up/Down.
    pub(crate) marked: std::collections::BTreeSet<usize>,
    pub(crate) range_anchor: Option<usize>,
    /// Session tab that opened this standalone popup.
    pub(crate) target_pane: Option<crate::bsp::PaneId>,
    pub(crate) target_tab: Option<TabId>,
}

impl Default for DiscoverMenu {
    fn default() -> Self {
        Self {
            harness: catalog::Harness::Gev,
            cache: [None, None],
            errors: [None, None],
            matches: Vec::new(),
            filter: String::new(),
            selected: 0,
            marked: std::collections::BTreeSet::new(),
            range_anchor: None,
            target_pane: None,
            target_tab: None,
        }
    }
}

impl DiscoverMenu {
    pub(crate) fn entries(&self) -> &[catalog::CatalogEntry] {
        self.cache[self.harness.index()].as_deref().unwrap_or(&[])
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.errors[self.harness.index()].as_deref()
    }

    pub(crate) fn error_clear(&mut self) {
        let slot = self.harness.index();
        self.errors[slot] = None;
    }

    pub(crate) fn set_cache(
        &mut self,
        harness: catalog::Harness,
        entries: Vec<catalog::CatalogEntry>,
        error: Option<String>,
    ) {
        let slot = harness.index();
        self.cache[slot] = Some(entries);
        self.errors[slot] = error;
    }

    pub(crate) fn refilter(&mut self) {
        let needle = self.filter.to_ascii_lowercase();
        let harness = self.harness;
        let entries = self.cache[harness.index()].as_deref().unwrap_or(&[]);
        self.matches = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.matches_filter(&needle))
            .map(|(index, _)| index)
            .collect();
        self.marked.clear();
        self.range_anchor = None;
        if self.selected >= self.matches.len() {
            self.selected = self.matches.len().saturating_sub(1);
        }
    }

    pub(crate) fn move_selection(&mut self, down: bool, extend: bool) {
        let count = self.matches.len();
        if count == 0 {
            return;
        }
        let selected = self.selected.min(count - 1);
        if extend {
            let anchor = match self.range_anchor {
                Some(anchor) => anchor.min(count - 1),
                None => {
                    self.range_anchor = Some(selected);
                    selected
                }
            };
            let next = if down {
                (selected + 1).min(count - 1)
            } else {
                selected.saturating_sub(1)
            };
            self.selected = next;
            self.marked.clear();
            for index in anchor.min(next)..=anchor.max(next) {
                self.marked.insert(index);
            }
        } else {
            self.range_anchor = None;
            self.marked.clear();
            self.selected = if down {
                (selected + 1).min(count - 1)
            } else {
                selected.saturating_sub(1)
            };
        }
    }

    #[cfg(test)]
    pub(crate) fn selected_entry(&self) -> Option<&catalog::CatalogEntry> {
        self.matches
            .get(self.selected)
            .and_then(|index| self.entries().get(*index))
    }

    pub(crate) fn visible_entries(&self) -> impl Iterator<Item = &catalog::CatalogEntry> {
        self.matches
            .iter()
            .filter_map(|index| self.entries().get(*index))
    }
}

#[derive(Default)]
pub struct CustomShell {
    pub input: PromptInput,
    pub error: Option<String>,
}

/// Split a custom shell prompt into an executable and optional arguments.
/// Double quotes group whitespace without consuming backslashes, so Windows
/// paths such as `C:\\Program Files\\...` keep their separators.
fn parse_shell_command(text: &str) -> std::io::Result<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in text.trim().chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return Err(std::io::Error::other("Close the quoted path or argument."));
    }
    if started {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Path prompt and feedback state for exporting one session as Markdown.
pub struct ExportPrompt {
    pub session: SessionId,
    pub kind: crate::export::SessionExportKind,
    pub input: PromptInput,
    pub error: Option<String>,
    /// The actual saved path after a successful write.
    pub saved: Option<String>,
}

/// Open export-kind picker for one Session view pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportMenu {
    pub pane: crate::bsp::PaneId,
    pub selected: usize,
}

/// Open Detail settings popup, anchored to one Detail pane's gear control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailSettingsMenu {
    pub pane: crate::bsp::PaneId,
    pub selected: usize,
    pub scroll: usize,
}

/// Open Notepad settings popup, anchored to one Notepad pane's gear control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotepadSettingsMenu {
    pub(crate) pane: crate::bsp::PaneId,
    pub(crate) selected: usize,
}

/// Open Notepad terminal destination picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotepadPasteMenu {
    pub(crate) pane: crate::bsp::PaneId,
    pub(crate) selected: usize,
}

/// Identifies a shell for the lifetime of this workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShellId(u64);

impl std::fmt::Display for ShellId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Rects captured during the last draw. Clicks are resolved against these, same pattern as
/// ai.outer_rect: the draw pass is the only source of truth for where things are.
#[derive(Default, Clone)]
pub struct HitRects {
    pub(crate) tree: Option<(Rect, [bool; 4])>,
    pub(crate) bodies: Vec<(crate::bsp::PaneId, pane::Kind, Rect)>,
    pub(crate) text_areas: Vec<crate::selection::TextArea>,
    /// Editable Notepad/Empty-fallback text areas in the last frame.
    pub(crate) notepad_areas: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) notepad_scrollbars: Vec<Scrollbar>,
    pub(crate) notepad_settings_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) notepad_settings_rows: Vec<(Rect, crate::notepad_settings::NotepadSettingAction)>,
    pub(crate) notepad_settings_popup: Option<Rect>,
    pub(crate) notepad_search_bars: Vec<SearchBarHits>,
    pub(crate) notepad_paste_selectors: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) notepad_paste_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) notepad_paste_menu: Option<(Rect, usize)>,
    pub(crate) notepad_paste_menu_rows: Vec<(Rect, ShellId)>,
    pub(crate) detail_surfaces: Vec<crate::selection::DetailSurface>,
    pub(crate) timeline_toggle: Option<Rect>,
    pub(crate) timeline_track: Option<Rect>,
    pub(crate) playback_buttons: Vec<(PlaybackAction, Rect)>,
    pub(crate) live_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub layout_button: Option<Rect>,
    pub layout_menu: Option<(Rect, usize)>,
    pub wall: Rect,
    pub(crate) size_buttons: Vec<(crate::bsp::PaneId, Rect, Size)>,
    pub(crate) mode_buttons: Vec<(crate::bsp::PaneId, Rect, WallMode)>,
    pub wall_scroll: usize,
    pub wall_max_scroll: usize,
    /// (event id, rect) for every tile drawn last frame.
    pub blocks: Vec<(usize, Rect)>,
    /// Clickable file links in visible detail panes.
    pub file_links: Vec<FileLink>,
    pub detail_scrollbars: Vec<Scrollbar>,
    pub(crate) detail_section_buttons: Vec<(crate::bsp::PaneId, Rect, String)>,
    pub metadata_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub detail_pin_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) detail_settings_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) detail_settings_rows: Vec<(Rect, crate::detail_settings::DetailSettingAction)>,
    pub(crate) detail_settings_popup: Option<Rect>,
    pub(crate) session_path_buttons: Vec<(SessionId, Rect)>,
    pub(crate) detail_copy_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) export_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) export_menu: Option<Rect>,
    pub(crate) export_menu_rows: Vec<(Rect, crate::export::SessionExportKind)>,
    pub(crate) search_bar: Option<SearchBarHits>,
    pub shell_scrollbars: Vec<(ShellId, Scrollbar)>,
    /// (stable tab id, owning pane, rect) for each tab drawn last frame.
    pub tabs: Vec<(TabId, crate::bsp::PaneId, Rect)>,
    pub tab_menu: Option<Rect>,
    pub shell_menu_trigger: Option<Rect>,
    pub shell_menu: Option<(Rect, usize)>,
    /// (popup, first visible row) for the detached-terminal submenu.
    pub detached_menu: Option<(Rect, usize)>,
    /// Clickable detached-terminal recovery indicator in the top bar.
    pub detached_indicator: Option<Rect>,
    /// (popup, first visible row) for the session-picker submenu.
    pub session_menu: Option<(Rect, usize)>,
    /// (popup, first visible row) for the saved-note picker submenu.
    pub note_menu: Option<(Rect, usize)>,
    /// Popup hit rectangles for the Discover catalog.
    pub discover: Option<DiscoverHits>,
    pub(crate) storage_buttons: Vec<(StorageButton, Rect)>,
    pub add_session_tabs: Vec<(crate::bsp::PaneId, Rect)>,
    /// Divider lines between panes, for dragging.
    pub dividers: Vec<crate::bsp::Divider>,
    /// Which pane is at a given cell, so clicks and the wheel land in the pane under the pointer.
    pub pane_rects: Vec<(crate::bsp::PaneId, Rect)>,
    /// The focused pane's body, used as the initial size for new shells.
    pub panel: Option<Rect>,
    /// Visible wall pane bodies, used to recognize clicks on empty cells.
    pub wall_bodies: Vec<(crate::bsp::PaneId, Rect)>,
    /// In-pane loading indicator rectangle drawn last frame.
    pub loading: Option<Rect>,
    /// Buttons of the quit choice popup.
    pub(crate) quit_buttons: Vec<(QuitChoice, Rect)>,
    /// Buttons of the running-terminal replacement confirmation popup.
    pub(crate) terminal_replace_buttons: Vec<(TerminalReplaceChoice, Rect)>,
    /// Buttons of the Notepad conflict/unavailable resolution popup.
    pub(crate) note_conflict_buttons: Vec<(NoteConflictChoice, Rect)>,
    /// (owning pane, file index, rect) for each Changes tile/tree entry drawn.
    pub(crate) changes_tiles: Vec<(crate::bsp::PaneId, usize, Rect)>,
    /// (owning pane, repo-relative path, rect) for unmodified tree entries.
    pub(crate) changes_tree_files: Vec<(crate::bsp::PaneId, String, Rect)>,
    /// (owning pane, step, rect) for the Changes grid +/− header buttons.
    pub(crate) changes_grid_buttons: Vec<(crate::bsp::PaneId, i8, Rect)>,
    /// (owning pane, rect) for the Changes grid/tree switch button.
    pub(crate) changes_view_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    /// The open diff popup's rect, for click-outside-to-close and wheel.
    pub(crate) diff_popup: Option<Rect>,
    /// (single-view?, rect) for the diff window's view-mode buttons.
    pub(crate) diff_view_buttons: Vec<(bool, Rect)>,
    /// The diff window's edit button rect.
    pub(crate) diff_edit_button: Option<Rect>,
}

impl HitRects {
    /// Compare the geometry and identities that can affect mouse dispatch.
    pub(crate) fn same_mouse_targets(&self, other: &Self) -> bool {
        self.tree == other.tree
            && self.bodies == other.bodies
            && self.text_areas == other.text_areas
            && self.notepad_areas == other.notepad_areas
            && self.notepad_scrollbars == other.notepad_scrollbars
            && self.notepad_settings_buttons == other.notepad_settings_buttons
            && self.notepad_settings_rows == other.notepad_settings_rows
            && self.notepad_settings_popup == other.notepad_settings_popup
            && self.notepad_search_bars == other.notepad_search_bars
            && self.notepad_paste_selectors == other.notepad_paste_selectors
            && self.notepad_paste_buttons == other.notepad_paste_buttons
            && self.notepad_paste_menu == other.notepad_paste_menu
            && self.notepad_paste_menu_rows == other.notepad_paste_menu_rows
            && self.timeline_toggle == other.timeline_toggle
            && self.timeline_track == other.timeline_track
            && self.playback_buttons == other.playback_buttons
            && self.live_buttons == other.live_buttons
            && self.layout_button == other.layout_button
            && self.layout_menu == other.layout_menu
            && self.wall == other.wall
            && self.size_buttons == other.size_buttons
            && self.mode_buttons == other.mode_buttons
            && self.blocks == other.blocks
            && self.detail_scrollbars == other.detail_scrollbars
            && self.detail_section_buttons == other.detail_section_buttons
            && self.metadata_buttons == other.metadata_buttons
            && self.detail_pin_buttons == other.detail_pin_buttons
            && self.detail_settings_buttons == other.detail_settings_buttons
            && self.detail_settings_rows == other.detail_settings_rows
            && self.detail_settings_popup == other.detail_settings_popup
            && self.session_path_buttons == other.session_path_buttons
            && self.detail_copy_buttons == other.detail_copy_buttons
            && self.export_buttons == other.export_buttons
            && self.export_menu == other.export_menu
            && self.export_menu_rows == other.export_menu_rows
            && self.search_bar == other.search_bar
            && self.shell_scrollbars == other.shell_scrollbars
            && self.tabs == other.tabs
            && self.tab_menu == other.tab_menu
            && self.shell_menu_trigger == other.shell_menu_trigger
            && self.shell_menu == other.shell_menu
            && self.detached_menu == other.detached_menu
            && self.detached_indicator == other.detached_indicator
            && self.session_menu == other.session_menu
            && self.note_menu == other.note_menu
            && self.discover == other.discover
            && self.storage_buttons == other.storage_buttons
            && self.add_session_tabs == other.add_session_tabs
            && self.dividers == other.dividers
            && self.pane_rects == other.pane_rects
            && self.panel == other.panel
            && self.wall_bodies == other.wall_bodies
            && self.quit_buttons == other.quit_buttons
            && self.terminal_replace_buttons == other.terminal_replace_buttons
            && self.note_conflict_buttons == other.note_conflict_buttons
            && self.changes_tiles == other.changes_tiles
            && self.changes_tree_files == other.changes_tree_files
            && self.changes_grid_buttons == other.changes_grid_buttons
            && self.changes_view_buttons == other.changes_view_buttons
            && self.diff_popup == other.diff_popup
            && self.diff_view_buttons == other.diff_view_buttons
            && self.diff_edit_button == other.diff_edit_button
            && self
                .file_links
                .iter()
                .map(FileLink::mouse_target)
                .eq(other.file_links.iter().map(FileLink::mouse_target))
            && self.detail_surfaces.len() == other.detail_surfaces.len()
            && self
                .detail_surfaces
                .iter()
                .zip(&other.detail_surfaces)
                .all(|(left, right)| left.same_mouse_target(right))
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct DiscoverHits {
    pub popup: Rect,
    /// Vertical bounds of the clickable entry rows.
    pub rows_y: u16,
    pub rows_height: u16,
    pub first: usize,
    pub harness_tabs: Vec<(catalog::Harness, Rect)>,
    /// Per-row delete buttons, keyed by visible match position.
    pub delete_buttons: Vec<(usize, Rect)>,
    pub inspect: Option<Rect>,
    pub follow: Option<Rect>,
    pub refresh: Option<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SearchBarHits {
    pub(crate) pane: crate::bsp::PaneId,
    pub(crate) rect: Rect,
    pub(crate) query: Rect,
    pub(crate) prev: Rect,
    pub(crate) next: Rect,
    pub(crate) close: Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scrollbar {
    pub pane: crate::bsp::PaneId,
    pub track: Rect,
    pub thumb: Rect,
    pub max_scroll: u16,
}

impl Scrollbar {
    fn scroll_at(self, row: u16, grab_offset: u16) -> u16 {
        let travel = u32::from((self.track.height - self.thumb.height).max(1));
        let offset =
            u32::from(row.saturating_sub(self.track.y).saturating_sub(grab_offset)).min(travel);
        ((offset * u32::from(self.max_scroll) + travel / 2) / travel) as u16
    }
}

/// Where the detail pane's file link was drawn, plus what to emit for it.
#[derive(Clone, Debug)]
pub struct FileLink {
    pub(crate) imported_pane: Option<crate::bsp::PaneId>,
    pub rect: Rect,
    pub url: String,
    /// The visible text, for the OSC 8 injection after the frame.
    pub text: String,
}

impl FileLink {
    fn mouse_target(&self) -> (Option<crate::bsp::PaneId>, Rect, &str) {
        (self.imported_pane, self.rect, &self.url)
    }
}

#[derive(PartialEq)]
enum WorkspaceMenuTarget {
    Tab(TabId),
    TabAction(TabMenuAction),
    Layout(String),
    Shell(std::path::PathBuf),
    Detached(ShellId),
    Session(SessionId),
    Note(Option<NoteId>),
    DiscoverRow(Harness, String, Option<std::path::PathBuf>),
    DiscoverSelection(usize),
}

#[derive(PartialEq)]
pub(crate) struct WorkspaceMouseTargets {
    modals: [bool; 12],
    panes: Vec<(crate::bsp::PaneId, Option<TabId>, Option<SessionId>)>,
    menus: Vec<WorkspaceMenuTarget>,
}

fn visible_menu_rows<T>(
    items: impl IntoIterator<Item = T>,
    popup: (Rect, usize),
) -> impl Iterator<Item = T> {
    let (rect, first) = popup;
    items
        .into_iter()
        .skip(first)
        .take(usize::from(rect.height.saturating_sub(2)))
}

/// Open shell-tab rename prompt.
pub struct ShellRename {
    pub(crate) shell: ShellId,
    pub(crate) input: PromptInput,
    pub(crate) error: Option<String>,
}

/// One rendered/actionable row of the right-click tab dropdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabMenuAction {
    Type(usize),
    RenameNote(TabId),
    RenameShell(ShellId),
    Sessions,
    Discover,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabMenuRow {
    pub(crate) label: String,
    pub(crate) action: TabMenuAction,
    pub(crate) submenu: bool,
}

/// Focused choice in the quit popup. Detach is the default focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuitChoice {
    Detach,
    Close,
    Cancel,
}

impl QuitChoice {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Detach => Self::Close,
            Self::Close => Self::Cancel,
            Self::Cancel => Self::Detach,
        }
    }

    pub(crate) fn previous(self) -> Self {
        match self {
            Self::Detach => Self::Cancel,
            Self::Cancel => Self::Close,
            Self::Close => Self::Detach,
        }
    }
}

/// Focused button in the running-terminal replacement confirmation popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalReplaceChoice {
    Terminate,
    KeepRunning,
    Cancel,
}

impl TerminalReplaceChoice {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Terminate => Self::KeepRunning,
            Self::KeepRunning => Self::Cancel,
            Self::Cancel => Self::Terminate,
        }
    }

    pub(crate) fn previous(self) -> Self {
        match self {
            Self::Terminate => Self::Cancel,
            Self::Cancel => Self::KeepRunning,
            Self::KeepRunning => Self::Terminate,
        }
    }
}

/// Replacement destination retained while a terminal-replacement confirmation
/// is open, so no replacement resource is created before confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReplacementDestination {
    Kind(pane::Kind),
    Shell {
        path: std::path::PathBuf,
        options: crate::pty::ShellOptions,
    },
    NewNote,
    SavedNote(NoteId),
}

/// Pending confirmation for replacing the final visible placement of a running
/// terminal. The original tab, shell and intended destination are revalidated
/// when the user chooses an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingTerminalReplace {
    pub(crate) pane: crate::bsp::PaneId,
    pub(crate) tab: TabId,
    pub(crate) shell: ShellId,
    pub(crate) destination: ReplacementDestination,
    pub(crate) focus: TerminalReplaceChoice,
}

#[derive(Clone, Debug, Default)]
pub struct PromptInput {
    pub text: Vec<char>,
    pub cursor: usize,
}

impl PromptInput {
    pub(crate) fn edit(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.text.insert(self.cursor, c);
                self.cursor += 1;
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.text.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::Backspace if key.modifiers == KeyModifiers::CONTROL => {
                let mut before = self.text[..self.cursor]
                    .iter()
                    .rev()
                    .skip_while(|c| c.is_whitespace());
                let start = before
                    .find(|c| c.is_whitespace())
                    .map_or(0, |_| before.count() + 1);
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.text.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.text.len() => {
                self.text.remove(self.cursor);
            }
            _ => {}
        }
    }

    pub(crate) fn paste(&mut self, text: &str) {
        let chars = text.chars().filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        });
        let len = self.text.len();
        self.text.splice(self.cursor..self.cursor, chars);
        self.cursor += self.text.len() - len;
    }
}

/// Which program the diff window's edit button opens a file with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorMode {
    /// Whatever app the system has configured for the file type.
    #[default]
    Default,
    /// The editor program at the user-configured path.
    Custom,
}

impl EditorMode {
    pub fn label(self) -> &'static str {
        match self {
            EditorMode::Default => "Default (system app)",
            EditorMode::Custom => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    Shortcuts,
    Display,
    Theme,
    Session,
    DataStorage,
    Monitoring,
    Recording,
    Editor,
}

impl SettingsPage {
    fn adjacent(self, reverse: bool) -> Self {
        const PAGES: [SettingsPage; 8] = [
            SettingsPage::Shortcuts,
            SettingsPage::Display,
            SettingsPage::Theme,
            SettingsPage::Session,
            SettingsPage::DataStorage,
            SettingsPage::Monitoring,
            SettingsPage::Recording,
            SettingsPage::Editor,
        ];
        PAGES[(self as usize + if reverse { PAGES.len() - 1 } else { 1 }) % PAGES.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StorageButton {
    Refresh,
    Clean,
    Confirm,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BorderColorField {
    Focused,
    Unfocused,
}

#[derive(Clone, Debug)]
pub(crate) struct BorderColorEdit {
    pub field: BorderColorField,
    pub input: PromptInput,
    pub error: Option<String>,
}

pub use catalog::Harness;
pub use codex_watch::codex_sessions_dir;
pub(crate) use window::{LayoutKey, ParkedLayout, ParkedShell, PendingShell, WindowState};

pub struct App {
    /// Sessions, the one current session and workspace terminal resources.
    /// Session data and terminal processes outlive every view and window.
    pub(crate) ws: Workspace,
    /// The window's layout, panes, tabs, views and inspection state.
    pub(crate) win: WindowState,

    // ---- shared preferences and process configuration ----
    // These are shared across windows, not window-local presentation state.
    pub mode: Mode,
    pub glyphs: Glyphs,
    pub animate: bool,
    pub layout_presets: Vec<(String, String)>,
    pub theme: crate::appearance::Theme,
    pub session_colors: crate::appearance::SessionColors,
    pub brick_weight: crate::appearance::BrickWeight,
    pub border_style: crate::appearance::BorderStyle,
    pub border_focused_color: Option<ratatui::style::Color>,
    pub border_unfocused_color: Option<ratatui::style::Color>,
    pub show_top_bar: bool,
    pub show_timeline: bool,
    pub show_bottom_bar: bool,
    pub show_shortcut_hints: bool,
    /// One-shot checkout metadata for the top bar; never polled or refreshed.
    pub(crate) git_repository: Option<Repository>,
    /// Persistent automatic-discovery preferences per harness.
    pub monitor_gev: bool,
    pub monitor_codex: bool,
    pub(crate) record_terminal_input: bool,
    pub(crate) record_terminal_output: bool,
    /// `--watch-codex` forces Codex monitoring for this run without changing
    /// the saved preference or writing it back.
    codex_startup_override: bool,
    pub shortcuts: crate::shortcuts::Shortcuts,
    pub system_metrics: crate::metrics::Metrics,
    /// Emit OSC 8 hyperlinks after each frame so terminals that support them (Windows Terminal,
    /// kitty, iTerm2, WezTerm) make the link ctrl/cmd-clickable. Off with `--no-osc8`.
    pub osc8: bool,
    /// Persistent Detail presentation settings shared across Detail views.
    pub(crate) detail_settings: DetailSettings,
    /// Open Detail settings popup, when any.
    pub detail_settings_menu: Option<DetailSettingsMenu>,
    /// Pending confirmation before replacing the last placement of a running terminal.
    pub(crate) pending_terminal_replace: Option<PendingTerminalReplace>,
    /// Open Notepad conflict, unavailable-file or confirmation dialog.
    pub(crate) note_conflict: Option<NoteConflictPrompt>,
    /// Persistent Notepad presentation settings shared across notes.
    pub(crate) notepad_settings: NotepadSettings,
    /// Open Notepad settings popup, when any.
    pub(crate) notepad_settings_menu: Option<NotepadSettingsMenu>,
    notepad_scroll_drag: Option<(crate::bsp::PaneId, u16)>,

    // ---- transient input, gesture, menu and frame coordination ----
    timeline_drag: Option<TimelineDrag>,
    pub(crate) playback_frame: Option<Instant>,
    /// The pane a mouse drag is currently resizing, plus where the drag started.
    drag: Option<Drag>,
    /// Middle-button Context pan in progress: which pane started it and where.
    context_drag: Option<ContextDrag>,
    detail_scroll_drag: Option<(crate::bsp::PaneId, u16)>,
    notepad_drag: Option<crate::bsp::PaneId>,
    child_drag: Option<(crate::bsp::PaneId, ShellId, MouseButton)>,
    shell_scroll_drag: Option<(crate::bsp::PaneId, ShellId, u16)>,
    pub hits: HitRects,
    pub(crate) selection: Option<crate::selection::Selection>,
    pub(crate) terminal_selection: Option<crate::selection::TerminalSelection>,
    copy_selection: bool,
    markdown_copy: Option<String>,
    clipboard_copy: Option<String>,
    pub(crate) feedback: Option<String>,
    pub quit: bool,
    pub confirm_quit: bool,
    pub(crate) quit_focus: QuitChoice,
    pub(crate) detach_requested: bool,
    pub(crate) pending_discard: Option<PendingDiscard>,
    pub layout_menu: Option<usize>,
    pub layout_name: Option<CustomShell>,
    pub settings_open: bool,
    pub tab_menu: Option<(crate::bsp::PaneId, Rect)>,
    /// The Session/tab identity whose tab menu is open, when opened by a click.
    pub tab_menu_tab: Option<TabId>,
    pub shell_menu: Option<ShellMenu>,
    /// Open detached-terminal picker beneath the tab menu.
    pub detached_menu: Option<DetachedMenu>,
    /// Open session picker beneath the tab menu.
    pub session_menu: Option<SessionMenu>,
    /// Open harness-aware Discover popup beneath a Session tab's menu.
    pub discover_menu: Option<DiscoverMenu>,
    pub custom_shell: Option<CustomShell>,
    pub(crate) export_prompt: Option<ExportPrompt>,
    pub export_menu: Option<ExportMenu>,
    pub(crate) session_search: Option<search::SessionSearchState>,
    pub(crate) closed_searches: std::collections::BTreeMap<SessionId, search::SessionSearchState>,
    pub settings_page: SettingsPage,
    /// Editor the diff window's edit button opens files with.
    pub editor_mode: EditorMode,
    /// Custom editor program path (mode `Custom`); may contain spaces.
    pub editor_path: String,
    /// In-progress editor-path text entry on the Editor settings page.
    pub(crate) editor_path_edit: Option<PromptInput>,
    pub(crate) storage_page: storage::StoragePageState,
    pub(crate) border_color_edit: Option<BorderColorEdit>,
    pub(crate) storage_roots_override: Option<crate::storage::StorageRoots>,
    pub(crate) recording_directory_override: Option<std::path::PathBuf>,
    /// Persistent Notepad files live here; `None` means tests/unconfigured
    /// sessions have no writable note storage.
    pub(crate) notes_directory: Option<std::path::PathBuf>,
    pub(crate) notepad_paste_target: Option<ShellId>,
    pub(crate) notepad_paste_menu: Option<NotepadPasteMenu>,
    pub(crate) note_menu: Option<NoteMenu>,
    pub(crate) note_rename: Option<NoteRename>,
    pub(crate) shell_rename: Option<ShellRename>,
    pub(crate) quit_after_save_failure: bool,
    retention_rx: Option<std::sync::mpsc::Receiver<crate::pty::retention::RetentionReport>>,
    quit_retention_triggered: bool,
    loader: loading::SessionLoader,
    catalog_counts: catalog::CountCache,
    pub(crate) last_retention_report: Option<crate::pty::retention::RetentionReport>,
    pub(crate) terminal_events: terminal_events::TerminalEventTracker,
    pub(crate) prompt: PromptInput,
    /// Changes tab: git snapshot, tile selection and diff popup state.
    pub(crate) changes: changes::ChangesState,
    last_tick: Instant,
    /// Which 90 ms bucket the spinner was in, so phase changes are detectable.
    spinner_phase: u64,
}

struct ModeBefore {
    mode: WallMode,
    initialized: bool,
    was_empty: bool,
    selected: Option<DetailTarget>,
}

struct ViewBefore {
    view_id: SessionViewId,
    modes: Vec<ModeBefore>,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self::workspace(None)
    }

    pub fn from_session(session: crate::session::Session) -> Self {
        Self::workspace(Some(session))
    }

    pub fn load_recording(adapter: &str, path: &std::path::Path) -> std::io::Result<Self> {
        let (playback, session) = Playback::load(adapter, path)?;
        if session.activities.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "no {adapter} activities found ({} diagnostics), check the file and adapter",
                    session.diagnostics.len()
                ),
            ));
        }
        Ok(Self::with_source(SessionSource::Recorded(
            RecordedSession {
                playback,
                installed: Some(session),
            },
        )))
    }

    /// Open a recorded session without blocking the UI. Preparation runs on a
    /// bounded background worker; the initial Session pane shows progress and
    /// installs the prepared snapshot atomically when ready.
    pub fn open_recording(adapter: &str, path: &std::path::Path) -> Self {
        let mut app = Self::new();
        let key = workspace::canonical_recording_path(path);
        let request = app.loader.reserve_request();
        let (id, placeholders) = app
            .ws
            .insert_loading(adapter, path.to_path_buf(), key, request);
        app.adopt_placeholders(&placeholders, id);
        app.adopt_empty_session_views(id);
        app.sync_session(id);
        app.loader
            .submit(request, id, adapter.to_owned(), path.to_path_buf());
        app
    }

    /// The installed snapshot, borrowed from the record that owns it.
    ///
    /// A temporary current-session accessor: it delegates to the workspace's
    /// current record rather than holding a snapshot of its own.
    pub fn snapshot(&self) -> Option<&crate::session::Session> {
        self.ws.default_session().snapshot()
    }

    // ---- the shared projection, owned by the current session's record ----
    // Test-facing views of the workspace's current session; production rendering
    // and interpretation resolve through the receiving view's own record.

    /// Activity ids in display order; the Execution wall's slots.
    #[cfg(test)]
    pub(crate) fn wall_ids(&self) -> &[String] {
        &self.ws.default_session().projection().wall_ids
    }

    /// The round group of each Execution slot.
    #[cfg(test)]
    pub(crate) fn wall_groups(&self) -> &[usize] {
        &self.ws.default_session().projection().wall_groups
    }

    /// The Context wall's index, rows and references.
    #[cfg(test)]
    pub(crate) fn context(&self) -> &crate::context::Context {
        &self.ws.default_session().projection().context
    }

    /// The newest activity of the current session, for test assertions.
    #[cfg(test)]
    pub(crate) fn live_id(&self) -> Option<DetailId> {
        self.ws.default_session().projection().live_id.clone()
    }

    // ---- Session views ----

    /// The Session view input and unpinned Detail act on by default.
    ///
    /// It is the view the user last reached, then the first view allocated — the pane
    /// that existed before any split. Tests and the headless bench address this view
    /// through `view` and `view_mut`.
    #[cfg(test)]
    pub(crate) fn view(&self) -> &SessionView {
        self.win
            .views
            .get(self.default_view_id().expect("no Session view is open"))
    }

    #[cfg(test)]
    pub(crate) fn view_mut(&mut self) -> &mut SessionView {
        let id = self.default_view_id().expect("no Session view is open");
        self.win.views.get_mut(id)
    }

    fn default_view_id(&self) -> Option<SessionViewId> {
        self.win
            .session_focus
            .filter(|id| self.win.views.contains(*id))
            .or_else(|| self.win.views.ids().next())
    }

    /// The Session view the focused pane is showing or, failing that, the Session tab it
    /// keeps open. `None` when that pane has neither.
    pub(crate) fn focused_session_view(&self) -> Option<SessionViewId> {
        self.session_view(self.win.layout.focus())
            .or_else(|| self.view_id(self.win.layout.focus(), None))
    }

    /// The session a new inspection view in `pane` should inspect: the pane's
    /// existing Session view binding when available, else the focused Session
    /// view's binding, else the workspace's default inspection target.
    pub(crate) fn inspection_session_in(&self, pane: crate::bsp::PaneId) -> SessionId {
        let bound = self
            .pane_session_view(pane)
            .and_then(|view| self.win.views.get(view).session)
            .or_else(|| {
                self.focused_session_view()
                    .and_then(|view| self.win.views.get(view).session)
            })
            .filter(|session| self.ws.get(*session).is_some());
        bound.unwrap_or_else(|| self.ws.default_id())
    }

    /// The wall mode of the Session view an unpinned Detail reads. Detail
    /// presentation follows the same view its selection comes from.
    pub(crate) fn detail_mode(&self) -> WallMode {
        self.default_view_id()
            .map_or(WallMode::Round, |id| self.win.views.get(id).mode)
    }

    #[cfg(test)]
    pub(crate) fn detail_in_context(&self) -> bool {
        self.detail_mode().is_context()
    }

    /// The Session view for one Session-tab compatibility slot: `None` is the
    /// pane's default `session` tab (slot 0), `Some(n)` its additional
    /// `session-n` tab. The strip is the only source of this mapping.
    pub(crate) fn view_id(
        &self,
        pane: crate::bsp::PaneId,
        tab: Option<usize>,
    ) -> Option<SessionViewId> {
        let slot = tab.unwrap_or(0);
        self.win.tab_strip(pane)?.tabs().iter().find_map(|tab| {
            match (tab.kind(), tab.session_slot()) {
                (TabKind::Session(view), s) if s == slot => Some(view),
                _ => None,
            }
        })
    }

    /// The view of the Session tab this pane is showing right now.
    ///
    /// A Session tab resolves to its own view; every other active tab resolves
    /// to the pane's default Session tab (slot 0), matching the pre-strip
    /// accessor that all input and tests used.
    pub(crate) fn session_view(&self, pane: crate::bsp::PaneId) -> Option<SessionViewId> {
        match self.kind_in(pane) {
            pane::Kind::SessionTab(tab) => self.view_id(pane, Some(tab)),
            _ => self.view_id(pane, None),
        }
    }

    /// A pane's Session view: the displayed one, else its primary Session tab,
    /// else any Session tab it keeps open.
    pub(crate) fn pane_session_view(&self, pane: crate::bsp::PaneId) -> Option<SessionViewId> {
        let strip = self.win.tab_strip(pane)?;
        if let Some(tab) = strip.active_tab() {
            if let TabKind::Session(view) = tab.kind() {
                return Some(view);
            }
        }
        strip
            .tabs()
            .iter()
            .find_map(|tab| match tab.kind() {
                TabKind::Session(view) if tab.session_slot() == 0 => Some(view),
                _ => None,
            })
            .or_else(|| {
                strip.tabs().iter().find_map(|tab| match tab.kind() {
                    TabKind::Session(view) => Some(view),
                    _ => None,
                })
            })
    }

    /// Whether the pane's Session view shows an installed snapshot. Pane
    /// operations resolve through the pane's SessionId, never the default
    /// inspection session when a view exists.
    pub(crate) fn pane_imported(&self, pane: crate::bsp::PaneId) -> bool {
        match self.pane_session_view(pane) {
            Some(view) => self
                .view_record(view)
                .is_some_and(|record| record.snapshot().is_some() || record.loading().is_some()),
            None => self.snapshot().is_some(),
        }
    }

    /// Record that input reached a Session view. Unpinned Detail follows this view.
    fn note_session_input(&mut self, view: SessionViewId) {
        self.win.session_focus = Some(view);
    }

    /// Keep one view per open Session tab and drop the rest.
    ///
    /// Session tabs allocate their view when the tab is created, so this only
    /// fills in strips for panes split without one and garbage-collects views
    /// (or Detail/Answer state) no strip references any more. Views of tabs
    /// that stay open are untouched, which is what keeps a tab's mode and
    /// inspection position across switches.
    pub(crate) fn sync_session_views(&mut self) {
        let panes: Vec<crate::bsp::PaneId> = self
            .win
            .layout
            .panes(ratatui::layout::Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        for pane in panes {
            if !self.win.tabs.contains_key(&pane) {
                self.add_default_strip(pane);
            }
        }
        let mut views = Vec::new();
        let mut tabs = Vec::new();
        for strip in self.win.tabs.values() {
            for tab in strip.tabs() {
                tabs.push(tab.id());
                if let TabKind::Session(view) = tab.kind() {
                    views.push(view);
                }
            }
        }
        let stale: Vec<SessionViewId> = self
            .win
            .views
            .ids()
            .filter(|id| !views.contains(id))
            .collect();
        for id in stale {
            self.win.views.remove(id);
            if self.win.session_focus == Some(id) {
                self.win.session_focus = None;
            }
        }
        self.win.details.retain(|tab, _| tabs.contains(tab));
        self.win.answers.retain(|tab, _| tabs.contains(tab));
        self.reconcile_loading_consumers();
    }

    /// Slots in `mode` for the view, read from the record the view is bound to.
    /// An installed snapshot projects its own per-mode count; a demo record reads
    /// its shared arrival count.
    pub(crate) fn mode_slots(&self, view: &SessionView, mode: WallMode) -> usize {
        match view.session.and_then(|session| self.ws.get(session)) {
            Some(record) if record.snapshot().is_some() => view.state(mode).slots,
            Some(record) => record.events().len(),
            None => 0,
        }
    }

    /// Slots in the view's current mode.
    pub(crate) fn slots(&self, view: &SessionView) -> usize {
        self.mode_slots(view, view.mode)
    }

    // ---- wall access for the binaries and headless benches ----

    /// Drop the cached wall geometry so the next draw re-flows at the new size.
    pub fn invalidate_wall_geometry(&mut self) {
        if let Some(id) = self.default_view_id() {
            self.win.views.get_mut(id).flow.width = 0;
        }
    }

    /// Brick size for the wall (`bench --size`).
    pub fn set_wall_size(&mut self, size: Size) {
        if let Some(id) = self.default_view_id() {
            self.win.views.get_mut(id).size = size;
        }
    }

    /// Select a wall slot, or clear the selection (`bench --select`).
    pub fn select_wall(&mut self, slot: Option<usize>) {
        if let Some(id) = self.default_view_id() {
            self.win.views.get_mut(id).sel = slot;
        }
    }

    /// Place the wall viewport without moving Follow to the end (`bench --scroll`).
    pub fn scroll_wall_to(&mut self, row: usize) {
        if let Some(id) = self.default_view_id() {
            let view = self.win.views.get_mut(id);
            view.follow = false;
            view.scroll = row;
        }
    }

    /// Rows the current wall geometry occupies, for the bench report.
    pub fn wall_rows(&self) -> usize {
        self.default_view_id()
            .map_or(0, |id| self.win.views.get(id).flow.rows)
    }

    /// Rebuild one view's geometry at the width of the pane that displays it, then
    /// clamp its viewport. Views whose pane has not been drawn yet keep an empty
    /// geometry, so the next draw lays them out at their own width.
    fn refresh_view_geometry(&mut self, view_id: SessionViewId) {
        let body = self
            .win
            .tabs
            .iter()
            .find_map(|(&pane, strip)| {
                strip
                    .tabs()
                    .iter()
                    .any(|tab| tab.kind() == TabKind::Session(view_id))
                    .then_some(pane)
            })
            .and_then(|pane| {
                self.hits
                    .wall_bodies
                    .iter()
                    .find(|(owner, _)| *owner == pane)
                    .map(|(_, body)| *body)
            });
        let Some(body) = body.filter(|body| body.width > 0) else {
            self.win.views.get_mut(view_id).flow.width = 0;
            return;
        };
        self.refresh_layout(view_id, body.width);
        let context_empty = self
            .win
            .views
            .get(view_id)
            .session
            .and_then(|session| self.ws.get(session))
            .is_none_or(|record| record.projection().context.rows.is_empty());
        let view = self.win.views.get_mut(view_id);
        let mode = view.mode;
        let window_h = view.wall_window_h(self.win.window_rows, body.height);
        view.clamp_scroll(window_h);
        if mode.is_context() {
            let left = view.left_column();
            view.left = left;
        }
        if context_empty {
            let context = view.state_mut(WallMode::Context);
            context.left = 0;
            context.context_panned = false;
        }
    }

    fn workspace(imported: Option<crate::session::Session>) -> Self {
        let source = imported.map_or_else(
            || SessionSource::Demo(DemoSession::new(Mode::Live)),
            |snapshot| SessionSource::Static(StaticSession { snapshot }),
        );
        Self::with_source(source)
    }

    fn with_source(source: SessionSource) -> Self {
        let mut ws = Workspace::new();
        ws.install(source);
        let mut app = Self {
            ws,
            win: WindowState::new(),
            timeline_drag: None,
            playback_frame: None,
            mode: Mode::Live,
            glyphs: Glyphs::Text,
            animate: true,
            drag: None,
            context_drag: None,
            detail_scroll_drag: None,
            notepad_drag: None,
            notepad_scroll_drag: None,
            child_drag: None,
            shell_scroll_drag: None,
            hits: HitRects::default(),
            selection: None,
            terminal_selection: None,
            copy_selection: false,
            markdown_copy: None,
            clipboard_copy: None,
            feedback: None,
            quit: false,
            confirm_quit: false,
            quit_focus: QuitChoice::Detach,
            detach_requested: false,
            pending_discard: None,
            pending_terminal_replace: None,
            note_conflict: None,
            layout_menu: None,
            layout_name: None,
            layout_presets: Vec::new(),
            settings_open: false,
            detail_settings: DetailSettings::default(),
            detail_settings_menu: None,
            notepad_settings: NotepadSettings::default(),
            notepad_settings_menu: None,
            tab_menu: None,
            tab_menu_tab: None,
            shell_menu: None,
            detached_menu: None,
            session_menu: None,
            discover_menu: None,
            custom_shell: None,
            export_prompt: None,
            export_menu: None,
            session_search: None,
            closed_searches: std::collections::BTreeMap::new(),
            settings_page: SettingsPage::default(),
            editor_mode: EditorMode::default(),
            editor_path: String::new(),
            editor_path_edit: None,
            storage_page: storage::StoragePageState::default(),
            border_color_edit: None,
            storage_roots_override: None,
            recording_directory_override: None,
            notes_directory: None,
            notepad_paste_target: None,
            notepad_paste_menu: None,
            note_menu: None,
            note_rename: None,
            shell_rename: None,
            quit_after_save_failure: false,
            retention_rx: None,
            quit_retention_triggered: false,
            loader: loading::SessionLoader::default(),
            catalog_counts: catalog::CountCache::default(),
            last_retention_report: None,
            terminal_events: terminal_events::TerminalEventTracker::default(),
            theme: crate::appearance::Theme::default(),
            session_colors: crate::appearance::SessionColors::default(),
            brick_weight: crate::appearance::BrickWeight::default(),
            border_style: crate::appearance::BorderStyle::default(),
            border_focused_color: Some(crate::appearance::DEFAULT_BORDER_FOCUSED_COLOR),
            border_unfocused_color: Some(crate::appearance::DEFAULT_BORDER_UNFOCUSED_COLOR),
            show_top_bar: true,
            show_bottom_bar: true,
            show_timeline: true,
            show_shortcut_hints: true,
            git_repository: crate::git_metadata::current_checkout(),
            monitor_gev: true,
            monitor_codex: true,
            record_terminal_input: true,
            record_terminal_output: true,
            codex_startup_override: false,
            shortcuts: crate::shortcuts::Shortcuts::new(),
            last_tick: Instant::now(),
            system_metrics: crate::metrics::Metrics::default(),
            osc8: true,
            prompt: PromptInput::default(),
            changes: changes::ChangesState::default(),
            spinner_phase: 0,
        };
        app.install_initial_strip();
        app.sync_session_views();
        if app.installed_snapshot().is_some() {
            // A recording starts parked at the top until the user follows it.
            for id in app.win.views.ids().collect::<Vec<_>>() {
                app.win.views.get_mut(id).follow = false;
            }
        }
        app.sync_wall();
        app
    }

    // ---- the default inspection session's owned data ----

    /// The snapshot the record installed directly, ignoring a playback engine's
    /// open prefix. Formerly the `imported` field.
    pub(crate) fn installed_snapshot(&self) -> Option<&crate::session::Session> {
        self.ws.default_session().installed_snapshot()
    }

    /// Install a snapshot into the record that owns the session data.
    ///
    /// A synthetic session has no installed snapshot to update, so imported
    /// evidence replaces it with a static import — the pre-ownership behaviour.
    #[cfg(test)]
    pub(crate) fn install_snapshot(&mut self, session: crate::session::Session) {
        if self.ws.default_session().demo().is_some() {
            let old = self.ws.default_id();
            let (new, _) =
                self.ws
                    .install_with_placeholders(SessionSource::Static(StaticSession {
                        snapshot: session,
                    }));
            self.adopt_placeholders(&[old], new);
        } else {
            self.ws.default_session_mut().install_snapshot(session);
        }
    }

    /// Reset and rebind only views and Detail state naming retired placeholder
    /// records (demo and waiting pre-recording placeholders). Real-session views
    /// and pins are untouched.
    pub(crate) fn adopt_placeholders(&mut self, placeholders: &[SessionId], new: SessionId) {
        if placeholders.is_empty() {
            return;
        }
        self.clear_text_selection();
        self.context_drag = None;
        for id in self.win.views.ids().collect::<Vec<_>>() {
            let view = self.win.views.get_mut(id);
            if view
                .session
                .is_some_and(|session| placeholders.contains(&session))
            {
                let follow = view.follow;
                view.session = Some(new);
                view.reset_for_replacement(follow);
            }
        }
        for detail in self.win.details.values_mut() {
            if detail
                .pinned
                .as_ref()
                .is_some_and(|target| placeholders.contains(&target.session))
            {
                detail.pinned = None;
                detail.cache.clear();
            }
            if detail
                .viewport
                .event
                .as_ref()
                .is_none_or(|target| placeholders.contains(&target.session))
            {
                detail.viewport = Default::default();
                detail.cache.clear();
            }
        }
    }

    /// Bind every automatic empty Session presentation to a newly registered
    /// live session, so the next discovered session adopts the empty tab
    /// instead of adding a redundant one. Manual/rebound views are untouched.
    pub(crate) fn adopt_empty_session_views(&mut self, session: SessionId) {
        for id in self.win.views.ids().collect::<Vec<_>>() {
            let view = self.win.views.get_mut(id);
            if view.session.is_none() && view.automatic {
                let follow = view.follow;
                view.session = Some(session);
                view.reset_for_replacement(follow);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn installed_snapshot_mut(&mut self) -> Option<&mut crate::session::Session> {
        self.ws.default_session_mut().installed_snapshot_mut()
    }

    pub(crate) fn demo(&self) -> Option<&DemoSession> {
        self.ws.default_session().demo()
    }

    pub(crate) fn demo_mut(&mut self) -> Option<&mut DemoSession> {
        self.ws.default_session_mut().demo_mut()
    }

    /// The demo simulation clock. Zero when the current session is not the demo.
    pub fn demo_clock(&self) -> u64 {
        self.ws.default_session().demo_clock()
    }

    /// How many demo events have arrived. Zero when the session is not the demo.
    pub fn demo_arrived(&self) -> usize {
        self.demo().map_or(0, |demo| demo.arrived)
    }

    /// Fast-forward the demo to `clock_ms`, arriving every event it reaches.
    pub fn seek_demo(&mut self, clock_ms: u64) {
        let Some(demo) = self.demo_mut() else { return };
        demo.clock_ms = clock_ms;
        demo.arrived = demo
            .session
            .events
            .partition_point(|event| event.start_ms <= clock_ms);
    }

    /// Move the demo clock without changing which events have arrived.
    pub fn advance_demo_clock(&mut self, ms: u64) {
        let Some(demo) = self.demo_mut() else { return };
        demo.clock_ms = demo.clock_ms.wrapping_add(ms);
    }

    /// The playback engine of the active recorded session, when any.
    ///
    /// Installing a recording selects the single playback transport; registering
    /// or discovering a live session never redirects it.
    pub(crate) fn playback(&self) -> Option<&Playback> {
        self.ws.playback_record().and_then(SessionRecord::playback)
    }

    /// Start shell-independent monitoring of Codex rollout recordings under
    /// `root` (the resolved `sessions` directory).
    pub fn watch_codex(&mut self, root: std::path::PathBuf) {
        self.ws.watch_codex(root);
    }

    /// Configure the Codex sessions directory for the on-demand recording
    /// catalog without starting automatic live discovery.
    pub fn configure_codex_recordings(&mut self, root: std::path::PathBuf) {
        self.ws.configure_codex_recordings(root);
    }

    /// Configure the Codex recordings root at startup. `startup_override` is
    /// the explicit `--watch-codex` flag: it forces monitoring for this run
    /// without modifying the saved preference.
    pub fn configure_codex_startup(&mut self, root: std::path::PathBuf, startup_override: bool) {
        self.codex_startup_override = startup_override;
        if self.codex_monitoring_enabled() {
            self.ws.watch_codex(root);
        } else {
            self.ws.configure_codex_recordings(root);
        }
    }

    pub(crate) fn workspace_mouse_targets(&self) -> WorkspaceMouseTargets {
        use WorkspaceMenuTarget as Target;

        let modals = [
            self.settings_open,
            self.settings_open && self.settings_page == SettingsPage::DataStorage,
            self.confirm_quit,
            self.pending_discard.is_some(),
            self.pending_terminal_replace.is_some(),
            self.note_conflict.is_some(),
            self.custom_shell.is_some(),
            self.layout_name.is_some(),
            self.note_rename.is_some(),
            self.shell_rename.is_some(),
            self.export_prompt.is_some(),
            self.export_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.saved.is_some()),
        ];
        let panes = self
            .hits
            .bodies
            .iter()
            .map(|&(pane, kind, _)| {
                let session = matches!(kind, pane::Kind::Wall | pane::Kind::SessionTab(_))
                    .then(|| self.session_view(pane))
                    .flatten()
                    .and_then(|view| self.win.views.get(view).session);
                (pane, self.effective_tab_id(pane), session)
            })
            .collect();
        let mut menus = Vec::new();
        if self.hits.tab_menu.is_some() {
            menus.extend(self.tab_menu_target_tab().map(|tab| Target::Tab(tab.id())));
            menus.extend(
                self.tab_menu_rows()
                    .into_iter()
                    .map(|row| Target::TabAction(row.action)),
            );
        }
        if let Some(popup) = self.hits.layout_menu {
            menus.extend(visible_menu_rows(self.layout_labels(), popup).map(Target::Layout));
        }
        if let (Some(popup), Some(menu)) = (self.hits.shell_menu, &self.shell_menu) {
            menus.extend(
                visible_menu_rows(&menu.choices, popup)
                    .cloned()
                    .map(Target::Shell),
            );
        }
        if let Some(popup) = self.hits.detached_menu {
            menus.extend(visible_menu_rows(self.detached_terminals(), popup).map(Target::Detached));
        }
        if let Some(popup) = self.hits.session_menu {
            menus.extend(
                visible_menu_rows(self.session_menu_entries(), popup)
                    .map(|entry| Target::Session(entry.id)),
            );
        }
        if let Some(popup) = self.hits.note_menu {
            let notes = self.saved_notes().into_iter().map(|note| Some(note.id));
            menus.extend(
                visible_menu_rows(std::iter::once(None).chain(notes), popup).map(Target::Note),
            );
        }
        if let (Some(hits), Some(menu)) = (&self.hits.discover, &self.discover_menu) {
            menus.extend(menu.target_tab.map(Target::Tab));
            if hits.inspect.is_some() || hits.follow.is_some() {
                menus.push(Target::DiscoverSelection(menu.selected));
            }
            menus.extend(
                menu.visible_entries()
                    .skip(hits.first)
                    .take(usize::from(hits.rows_height))
                    .map(|entry| {
                        Target::DiscoverRow(
                            entry.harness,
                            entry.native_id.clone(),
                            entry.path.clone(),
                        )
                    }),
            );
        }
        WorkspaceMouseTargets {
            modals,
            panes,
            menus,
        }
    }

    /// Configure startup state for a headless terminal-server instance.
    /// Global Codex monitoring stays off so a headless server never duplicates
    /// a running TUI's wall; terminal-owned session monitoring remains on.
    pub fn configure_headless_startup(&mut self) {
        self.monitor_codex = false;
        self.codex_startup_override = false;
        self.ws.stop_codex_watch();
    }

    pub(crate) fn gev_monitoring_enabled(&self) -> bool {
        self.monitor_gev
    }

    pub(crate) fn codex_monitoring_enabled(&self) -> bool {
        self.monitor_codex || self.codex_startup_override
    }

    /// Apply the gev automatic-discovery preference. Existing readers and
    /// retained sessions are untouched; only new automatic scans are gated.
    pub(crate) fn set_gev_monitoring(&mut self, enabled: bool) {
        self.monitor_gev = enabled;
    }

    /// Apply the Codex monitoring preference immediately: disabling drops the
    /// watcher (existing readers stay alive) and enabling starts a fresh
    /// watcher, which baselines current recordings on its first scan.
    pub(crate) fn set_codex_monitoring(&mut self, enabled: bool) {
        self.monitor_codex = enabled;
        self.codex_startup_override = false;
        if enabled {
            if let Some(root) = self
                .ws
                .codex_catalog_root()
                .map(std::path::Path::to_path_buf)
            {
                if !self.ws.has_codex_watch() {
                    self.ws.watch_codex(root);
                }
            }
        } else {
            self.ws.stop_codex_watch();
        }
    }

    /// Restrict the on-demand gev catalog to explicit trusted roots.
    pub fn configure_gev_recordings(&mut self, roots: Vec<std::path::PathBuf>) {
        self.ws.configure_gev_recordings(roots);
    }

    /// The live binding of the default inspection session, when it is live.
    #[cfg(test)]
    pub(crate) fn live(&self) -> Option<&workspace::LiveBinding> {
        self.ws.default_session().live()
    }

    #[cfg(test)]
    pub(crate) fn session_count(&self) -> usize {
        self.ws.len()
    }

    #[cfg(test)]
    pub(crate) fn current_session_id(&self) -> SessionId {
        self.ws.default_id_for_test()
    }

    #[cfg(test)]
    pub(crate) fn live_reader_count(&self) -> usize {
        self.ws.live_reader_count()
    }

    /// Qualify a `DetailId` with the workspace's current session, for tests and
    /// workspace-level callers that already hold a bare identity.
    #[cfg(test)]
    pub(crate) fn current_target(&self, id: DetailId) -> DetailTarget {
        DetailTarget::new(self.ws.default_id(), id)
    }

    pub fn restart_session(&mut self, mode: Mode) {
        let session = self.ws.default_id();
        if self
            .ws
            .get(session)
            .is_none_or(|record| record.snapshot().is_some())
        {
            return;
        }
        self.clear_text_selection();
        self.mode = mode;
        if let Some(demo) = self.ws.get_mut(session).and_then(|r| r.demo_mut()) {
            demo.restart(mode);
        }
        let stale_details: Vec<TabId> = self
            .win
            .details
            .iter()
            .filter(|(_, detail)| {
                let session_for = if detail.live {
                    self.detail_source_session()
                } else if let Some(target) = &detail.pinned {
                    Some(target.session)
                } else {
                    self.detail_source_session()
                };
                session_for == Some(session)
            })
            .map(|(tab, _)| *tab)
            .collect();
        for tab in stale_details {
            self.win.details.remove(&tab);
        }
        let stale_answers: Vec<TabId> = self
            .win
            .answers
            .iter()
            .filter(|(_, viewport)| {
                viewport
                    .event
                    .as_ref()
                    .is_none_or(|target| target.session == session)
            })
            .map(|(tab, _)| *tab)
            .collect();
        for tab in stale_answers {
            self.win.answers.remove(&tab);
        }
        self.detail_scroll_drag = None;
        // A new clock invalidates every bound view's inspection position. A live
        // stream keeps following; there is no parked recording to preserve.
        for id in self.win.views.ids().collect::<Vec<_>>() {
            if self.win.views.get(id).session == Some(session) {
                self.win.views.get_mut(id).reset_for_replacement(true);
            }
        }
        self.last_tick = Instant::now();
    }

    pub fn events(&self) -> &[Event] {
        if self.snapshot().is_some() {
            return &[];
        }
        self.demo().map_or(&[], DemoSession::events)
    }

    /// The authoritative record a Session view inspects, resolved through the
    /// view's own session binding.
    pub(crate) fn view_record(&self, view_id: SessionViewId) -> Option<&SessionRecord> {
        self.win
            .views
            .get(view_id)
            .session
            .and_then(|session| self.ws.get(session))
    }

    /// The session identity a Session view is bound to, or `None` for the empty
    /// Session presentation.
    pub(crate) fn view_session_binding(&self, view_id: SessionViewId) -> Option<SessionId> {
        self.win.views.get(view_id).session
    }

    /// The session identity a bound Session view is inspecting.
    #[cfg(test)]
    pub(crate) fn view_session(&self, view_id: SessionViewId) -> SessionId {
        self.win
            .views
            .get(view_id)
            .session
            .expect("a Session view is bound to a session")
    }

    /// Identity of slot `i` in the named mode's projection `view_id`, qualified
    /// with the session whose projection it came from.
    pub(crate) fn slot_id_in(
        &self,
        view_id: SessionViewId,
        mode: WallMode,
        i: usize,
    ) -> DetailTarget {
        let view = self.win.views.get(view_id);
        let session = view
            .session
            .expect("a Session view is bound to a live session");
        let record = self
            .ws
            .get(session)
            .expect("a Session view is bound to a live session");
        DetailTarget::new(session, record.slot_id(mode, i))
    }

    /// Identity of slot `i` in the projection `view_id` is showing, qualified with
    /// the session whose projection it came from. The view's mode picks the slot
    /// domain; the ids themselves come from the record's projection.
    pub(crate) fn slot_id(&self, view_id: SessionViewId, i: usize) -> DetailTarget {
        let mode = self.win.views.get(view_id).mode;
        self.slot_id_in(view_id, mode, i)
    }

    /// Resolve a qualified target to its slot in the named mode's domain. The
    /// session is resolved first; a missing session resolves to nothing.
    pub(crate) fn slot_in_wall(&self, target: &DetailTarget, mode: WallMode) -> Option<usize> {
        self.ws.get(target.session)?.slot_in_wall(&target.id, mode)
    }

    /// Toggles the Session wall the user is working in. Pane-routed input calls
    /// `toggle_wall_in` with the receiving view instead.
    #[cfg(test)]
    pub(crate) fn toggle_wall(&mut self) {
        let Some(view) = self.default_view_id() else {
            return;
        };
        self.toggle_wall_in(view);
    }

    /// Advance one view to the next wall mode in [`WallMode::ALL`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn toggle_wall_in(&mut self, view_id: SessionViewId) {
        let target = self.win.views.get(view_id).mode.next();
        self.switch_wall_mode_in(view_id, target);
    }

    /// Switch one view to a named wall mode and restore that mode's saved
    /// inspection position.
    ///
    /// Mode, brick size, slot count and geometry change in one step, so a renderer can
    /// never build tiles from one mode's geometry against another mode's projection.
    /// Each mode keeps its own inspection state, so adding a mode does not introduce a
    /// new current/other pair.
    pub(crate) fn switch_wall_mode_in(&mut self, view_id: SessionViewId, target: WallMode) {
        let (session, source_mode) = {
            let view = self.win.views.get(view_id);
            (view.session, view.mode)
        };
        let Some(session) = session else {
            return;
        };
        if source_mode == target {
            return;
        }
        if self
            .ws
            .get(session)
            .is_none_or(|record| record.snapshot().is_none())
        {
            return;
        }
        self.remember_wall_anchor(view_id);
        // Read the source position after anchoring so the mapped selection is the
        // one whose reflow anchor was just recorded.
        let (mapped, restored, prefer_restored, had_previous, slots) = {
            let record = self.ws.get(session).expect("the record exists");
            let snapshot = record.snapshot().expect("toggle requires a snapshot");
            let view = self.win.views.get(view_id);
            let source = view.state(source_mode);
            let dest = view.state(target);
            let dest_slots = record.slots_in_mode(target);
            let saved_target = dest
                .sel
                .filter(|&slot| slot < dest_slots)
                .map(|slot| self.slot_id_in(view_id, target, slot));
            let mapped = source
                .sel
                .filter(|&slot| slot < record.slots_in_mode(source_mode))
                .and_then(|slot| {
                    Self::map_wall_slot(
                        record,
                        snapshot,
                        source_mode,
                        target,
                        slot,
                        saved_target.as_ref(),
                    )
                });
            let restored = saved_target.as_ref().and_then(|saved| {
                if saved.session != session {
                    return None;
                }
                record.slot_in_wall(&saved.id, target)
            });
            let prefer_restored = source_mode == WallMode::Round
                && target == WallMode::Context
                && restored.is_some()
                && Self::same_context_subject(
                    record,
                    snapshot,
                    source.sel,
                    saved_target
                        .as_ref()
                        .filter(|saved| saved.session == session),
                );
            (
                mapped,
                restored,
                prefer_restored,
                dest.initialized,
                dest_slots,
            )
        };
        let view = self.win.views.get_mut(view_id);
        let dest = view.state_mut(target);
        dest.slots = slots;
        dest.flow = Flow::default();
        dest.sel = if prefer_restored {
            restored
        } else {
            mapped.or_else(|| {
                if had_previous {
                    restored
                } else {
                    (slots > 0).then_some(0)
                }
            })
        };
        dest.reveal_mapped =
            mapped.is_some() && !(target == WallMode::Context && dest.context_panned);
        dest.initialized = true;
        view.state_mut(source_mode).reveal_mapped = false;
        view.set_mode(target);
        self.context_drag = None;
        self.hits.blocks.clear();
    }

    fn map_wall_slot(
        record: &SessionRecord,
        snapshot: &crate::session::Session,
        from: WallMode,
        to: WallMode,
        slot: usize,
        saved_target: Option<&DetailTarget>,
    ) -> Option<usize> {
        let projection = record.projection();
        match (from, to) {
            (WallMode::Context, WallMode::Round) => {
                let id = projection.context.execution_id(snapshot, slot)?;
                projection.round_slot_for_activity(snapshot, id)
            }
            (WallMode::Round, WallMode::Context) => {
                let previous = saved_target.map(|target| &target.id);
                let preferred = match previous {
                    Some(DetailId::Input { round, source }) => {
                        projection.context.slot(round, Some(*source))
                    }
                    Some(DetailId::Imported(id)) => projection.context.slot(id, None),
                    _ => None,
                };
                projection.context.matching_slot(
                    snapshot,
                    projection.wall_ids.get(slot)?,
                    preferred,
                )
            }
            (WallMode::Round, WallMode::Turn) => {
                let id = projection.wall_ids.get(slot)?;
                projection.turn_slot_for_round(snapshot, id)
            }
            (WallMode::Context, WallMode::Turn) => {
                let id = projection.context.execution_id(snapshot, slot)?;
                let round = projection.round_slot_for_activity(snapshot, id)?;
                projection.turn_slot_for_round(snapshot, projection.wall_ids.get(round)?)
            }
            (WallMode::Turn, WallMode::Round) => {
                let DetailId::Turn(turn_id) = record.slot_id(WallMode::Turn, slot) else {
                    return None;
                };
                if let Some(DetailTarget {
                    id: DetailId::Imported(round_id),
                    ..
                }) = saved_target
                {
                    if projection.round_belongs_to_turn(snapshot, round_id, &turn_id) {
                        if let Some(saved) = projection.brick_slot(round_id) {
                            return Some(saved);
                        }
                    }
                }
                let round = projection.first_round_for_turn(snapshot, &turn_id)?;
                projection.brick_slot(round)
            }
            (WallMode::Turn, WallMode::Context) => {
                let DetailId::Turn(turn_id) = record.slot_id(WallMode::Turn, slot) else {
                    return None;
                };
                if let Some(saved) = saved_target {
                    let (round, source) = match &saved.id {
                        DetailId::Input { round, source } => (round.as_str(), Some(*source)),
                        DetailId::Imported(id) if projection.context.slot(id, None).is_some() => {
                            (id.as_str(), None)
                        }
                        _ => ("", None),
                    };
                    if !round.is_empty()
                        && projection.round_belongs_to_turn(snapshot, round, &turn_id)
                    {
                        if let Some(saved) = projection.context.slot(round, source) {
                            return Some(saved);
                        }
                    }
                }
                let round = projection.first_round_for_turn(snapshot, &turn_id)?;
                projection.context.slot(round, None)
            }
            (WallMode::Round, WallMode::Execution) => {
                let round_id = projection.wall_ids.get(slot)?;
                if let Some(DetailTarget {
                    id: DetailId::Execution(execution_id),
                    ..
                }) = saved_target
                {
                    if projection.execution_belongs_to_round(snapshot, execution_id, round_id) {
                        if let Some(saved) = projection.execution_slot(snapshot, execution_id) {
                            return Some(saved);
                        }
                    }
                }
                projection.execution_slot_for_round(snapshot, round_id)
            }
            (WallMode::Context, WallMode::Execution) => {
                let activity_id = projection.context.execution_id(snapshot, slot)?;
                if let Some(saved) = projection.execution_slot(snapshot, activity_id) {
                    return Some(saved);
                }
                let round = projection.round_slot_for_activity(snapshot, activity_id)?;
                projection.execution_slot_for_round(snapshot, projection.wall_ids.get(round)?)
            }
            (WallMode::Turn, WallMode::Execution) => {
                let DetailId::Turn(turn_id) = record.slot_id(WallMode::Turn, slot) else {
                    return None;
                };
                if let Some(DetailTarget {
                    id: DetailId::Execution(execution_id),
                    ..
                }) = saved_target
                {
                    if let Some(saved) = projection.execution_slot(snapshot, execution_id) {
                        if projection.execution_belongs_to_turn(snapshot, saved, &turn_id) {
                            return Some(saved);
                        }
                    }
                }
                projection.first_execution_for_turn(snapshot, &turn_id)
            }
            (WallMode::Execution, WallMode::Round) => {
                let DetailId::Execution(execution_id) = record.slot_id(WallMode::Execution, slot)
                else {
                    return None;
                };
                let round = projection.execution_round_id(snapshot, &execution_id)?;
                projection.brick_slot(round)
            }
            (WallMode::Execution, WallMode::Context) => {
                let DetailId::Execution(execution_id) = record.slot_id(WallMode::Execution, slot)
                else {
                    return None;
                };
                let round = projection.execution_round_id(snapshot, &execution_id)?;
                projection.context.slot(round, None)
            }
            (WallMode::Execution, WallMode::Turn) => {
                let DetailId::Execution(execution_id) = record.slot_id(WallMode::Execution, slot)
                else {
                    return None;
                };
                let turn = projection.execution_turn_id(snapshot, &execution_id)?;
                projection.turn_slot(snapshot, turn)
            }
            _ => None,
        }
    }

    fn same_context_subject(
        record: &SessionRecord,
        snapshot: &crate::session::Session,
        current_slot: Option<usize>,
        saved: Option<&DetailTarget>,
    ) -> bool {
        match (current_slot, saved) {
            (
                Some(slot),
                Some(DetailTarget {
                    id: DetailId::Input { round, source },
                    ..
                }),
            ) => {
                let context = &record.projection().context;
                if context.slot(round, Some(*source)).is_none() {
                    return false;
                }
                record.projection().wall_ids.get(slot) == Some(round)
                    || context
                        .slot(round, Some(*source))
                        .and_then(|slot| context.execution_id(snapshot, slot))
                        .and_then(|id| record.projection().round_slot_for_activity(snapshot, id))
                        == Some(slot)
            }
            (
                Some(slot),
                Some(DetailTarget {
                    id: DetailId::Imported(id),
                    ..
                }),
            ) => record.projection().brick_slot(id) == Some(slot),
            _ => false,
        }
    }

    // Reindex on snapshot installation, never on a static redraw.
    //
    // The projection is built once per record and only the views bound to that
    // session are reindexed from it: the ids are mode-independent, while each mode of
    // a view keeps its own slot count, selection by identity and geometry. A view
    // inspecting an older part of the recording therefore survives new evidence
    // without losing its position, and views of other sessions are untouched.
    pub(crate) fn sync_wall(&mut self) {
        let session = self.ws.default_id();
        self.sync_session(session);
    }

    /// Rebuild one session's projection and reindex only the views bound to it.
    pub(crate) fn sync_session(&mut self, session: SessionId) {
        if self.ws.get(session).is_none() {
            return;
        }
        let ids = self.session_view_ids(session);
        for &view_id in &ids {
            self.remember_wall_anchor(view_id);
        }
        if self
            .ws
            .get(session)
            .is_none_or(|record| record.snapshot().is_none())
        {
            return;
        }
        let before = self.capture_session_views(&ids);
        // The record rebuilds its projection once; every view of this session
        // reindexes from that same projection.
        let lengths_changed = self
            .ws
            .get_mut(session)
            .expect("the record exists")
            .reproject();
        self.apply_session_reindex(session, before, lengths_changed);
    }

    fn session_view_ids(&self, session: SessionId) -> Vec<SessionViewId> {
        self.win
            .views
            .ids()
            .filter(|&id| self.win.views.get(id).session == Some(session))
            .collect()
    }

    fn capture_session_views(&self, ids: &[SessionViewId]) -> Vec<ViewBefore> {
        ids.iter()
            .map(|&view_id| {
                let view = self.win.views.get(view_id);
                let modes = WallMode::ALL
                    .into_iter()
                    .map(|mode| {
                        let state = view.state(mode);
                        let selected = state
                            .sel
                            .filter(|&i| i < state.slots)
                            .map(|i| self.slot_id_in(view_id, mode, i));
                        ModeBefore {
                            mode,
                            initialized: state.initialized,
                            was_empty: state.slots == 0,
                            selected,
                        }
                    })
                    .collect();
                ViewBefore { view_id, modes }
            })
            .collect()
    }

    fn apply_session_reindex(
        &mut self,
        session: SessionId,
        before: Vec<ViewBefore>,
        lengths_changed: bool,
    ) {
        if let Some(search) = self.session_search.as_ref() {
            if search.session == session {
                let revision = self
                    .ws
                    .get(session)
                    .map(SessionRecord::snapshot_revision)
                    .unwrap_or(u64::MAX);
                if search.revision != revision
                    && (search.submitted.is_some() || !search.results.is_empty())
                {
                    if let Some(search) = self.session_search.as_mut() {
                        search.submitted = None;
                        search.results.clear();
                        search.by_resource.clear();
                        search.selected = 0;
                        search.stale = true;
                    }
                }
            }
        }
        let (exec_slots, context_slots, turn_slots, execution_slots) = {
            let record = self.ws.get(session).expect("the record exists");
            (
                record.slots_in_mode(WallMode::Round),
                record.slots_in_mode(WallMode::Context),
                record.slots_in_mode(WallMode::Turn),
                record.slots_in_mode(WallMode::Execution),
            )
        };
        let slots_for = |mode: WallMode| match mode {
            WallMode::Round => exec_slots,
            WallMode::Context => context_slots,
            WallMode::Turn => turn_slots,
            WallMode::Execution => execution_slots,
        };
        for view_before in before {
            let view_id = view_before.view_id;
            let current_mode = self.win.views.get(view_id).mode;
            for mode_before in view_before.modes {
                let mode = mode_before.mode;
                let slots = slots_for(mode);
                let sel = if mode_before.initialized {
                    mode_before
                        .selected
                        .as_ref()
                        .filter(|target| target.session == session)
                        .and_then(|target| {
                            self.ws
                                .get(target.session)
                                .and_then(|record| record.slot_in_wall(&target.id, mode))
                        })
                        .or_else(|| {
                            (mode == current_mode && mode_before.was_empty && slots > 0)
                                .then_some(0)
                        })
                } else {
                    None
                };
                let reset = mode.is_context() && lengths_changed;
                let state = self.win.views.get_mut(view_id).state_mut(mode);
                state.slots = slots;
                if mode_before.initialized {
                    state.sel = sel;
                }
                if reset {
                    state.flow = Flow::default();
                }
            }
            let current_reset = self.win.views.get(view_id).mode.is_context() && lengths_changed;
            if !current_reset {
                self.restore_wall_anchor(view_id);
            }
        }
    }

    /// Atomically install one prepared live revision into its stable record
    /// and reindex bound views without rebuilding semantic/wall/Context
    /// projections on the UI thread.
    pub(crate) fn install_live_prepared_session(
        &mut self,
        session: SessionId,
        prepared: workspace::PreparedLive,
    ) -> bool {
        if self.ws.get(session).is_none() || prepared.session != session {
            return false;
        }
        let ids = self.session_view_ids(session);
        for &view_id in &ids {
            self.remember_wall_anchor(view_id);
        }
        let before = self.capture_session_views(&ids);
        let Some(lengths_changed) = self.ws.install_live_prepared(session, prepared) else {
            return false;
        };
        self.apply_session_reindex(session, before, lengths_changed);
        self.hits = HitRects::default();
        true
    }

    /// Atomically install a prepared background result into its existing
    /// stable record and reindex bound views without rebuilding projections.
    pub(crate) fn install_prepared_session(
        &mut self,
        session: SessionId,
        request: u64,
        prepared: loading::PreparedRecording,
    ) {
        let Some(record) = self.ws.get(session) else {
            return;
        };
        if record.loading().is_none_or(|loading| {
            loading.request != request
                || (!loading.is_active() && loading.phase != loading::LoadPhase::Ready)
        }) {
            return;
        }
        let ids = self.session_view_ids(session);
        for &view_id in &ids {
            self.remember_wall_anchor(view_id);
        }
        let before = self.capture_session_views(&ids);
        let Some(lengths_changed) = self.ws.install_prepared(session, request, prepared) else {
            return;
        };
        self.apply_session_reindex(session, before, lengths_changed);
        self.hits = HitRects::default();
    }

    /// Keep the top visible identity across reflow while Follow is off.
    fn remember_wall_anchor(&mut self, view_id: SessionViewId) {
        enum Next {
            Keep,
            Set(Option<(DetailTarget, usize)>),
        }
        let next = {
            let view = self.win.views.get(view_id);
            let session = view.session;
            let snapshot = session
                .and_then(|session| self.ws.get(session))
                .is_some_and(|record| record.snapshot().is_some());
            if view.follow {
                Next::Set(None)
            } else if snapshot
                && view
                    .wall_anchor
                    .as_ref()
                    .is_none_or(|(target, y)| *y != view.scroll || Some(target.session) != session)
            {
                let top = view.scroll - view.scroll % usize::from(view.flow.size.pitch());
                Next::Set(
                    view.flow
                        .visible(top, 1)
                        .first()
                        .map(|b| (self.slot_id(view_id, b.ev), view.scroll)),
                )
            } else {
                Next::Keep
            }
        };
        if let Next::Set(anchor) = next {
            self.win.views.get_mut(view_id).wall_anchor = anchor;
        }
    }

    fn restore_wall_anchor(&mut self, view_id: SessionViewId) {
        let target = {
            let view = self.win.views.get(view_id);
            let Some(session) = view.session else {
                return;
            };
            view.wall_anchor.as_ref().and_then(|(id, _)| {
                if id.session != session {
                    return None;
                }
                let slot = self.ws.get(id.session)?.slot_in_wall(&id.id, view.mode)?;
                let block = view.flow.block(slot)?;
                Some((id.clone(), block.y))
            })
        };
        if let Some((id, y)) = target {
            let view = self.win.views.get_mut(view_id);
            view.scroll = y;
            view.wall_anchor = Some((id, y));
        }
    }
    fn submit_question(&mut self, prompt: String, question: Question) -> Option<usize> {
        self.last_tick = Instant::now();
        let demo = self.demo_mut()?;
        demo.started = true;
        let index = demo
            .session
            .submit_question(demo.clock_ms, prompt, question);
        demo.arrived = demo
            .session
            .events
            .partition_point(|event| event.start_ms <= demo.clock_ms);
        demo.latest_question = Some(index);
        Some(index)
    }

    fn submit_prompt(&mut self) {
        let prompt = self.prompt.text.iter().collect::<String>();
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return;
        }
        self.prompt = PromptInput::default();
        let Some(index) = self.submit_question(
            prompt.to_owned(),
            Question {
                source: QuestionSource::User,
                answer: data::prototype_answer(),
            },
        ) else {
            return;
        };
        // Reveal the new question in a Session view the user can see: the receiving
        // pane's own when it shows one, else the view input last reached. A pane that
        // only keeps a hidden Session tab must not absorb the reveal.
        let demo_session = self.ws.default_id();
        let shown = match self.kind() {
            pane::Kind::Wall | pane::Kind::SessionTab(_) => {
                self.session_view(self.win.layout.focus())
            }
            _ => None,
        };
        if let Some(view) = shown.or_else(|| self.default_view_id()) {
            if self.win.views.get(view).session == Some(demo_session) {
                let view = self.win.views.get_mut(view);
                view.sel = Some(index);
                view.follow = true;
            }
        }
    }

    /// Glyph string for the status column. Text mode uses fixed-width ASCII/box glyphs;
    /// emoji mode deliberately uses double-width emoji so width bugs show up in real terminals.
    /// The brick size comes from the view that will draw the glyph.
    pub fn status_glyph(&self, size: Size, st: Status, spin: usize) -> &'static str {
        let glyphs = if size == Size::Micro {
            Glyphs::Text
        } else {
            self.glyphs
        };
        match (glyphs, st) {
            (_, Status::Incomplete) => "…",
            (_, Status::Unknown) => "?",
            (Glyphs::Text, Status::Running) => SPINNER_TEXT[spin % SPINNER_TEXT.len()],
            (Glyphs::Text, Status::Completed) => "✓",
            (Glyphs::Text, Status::Failed) => "✗",
            (Glyphs::Text, Status::Cancelled) => "⊘",
            (Glyphs::Emoji, Status::Running) => SPINNER_EMOJI[spin % SPINNER_EMOJI.len()],
            (Glyphs::Emoji, Status::Completed) => "✅",
            (Glyphs::Emoji, Status::Failed) => "❌",
            (Glyphs::Emoji, Status::Cancelled) => "🚫",
        }
    }

    pub(crate) fn kind_glyph(&self, size: Size, kind: data::Kind, text: char) -> String {
        use unicode_width::UnicodeWidthChar;
        if self.glyphs == Glyphs::Emoji
            && kind
                .emoji()
                .width()
                .is_some_and(|w| w <= usize::from(size.dims().0))
        {
            kind.emoji().to_string()
        } else {
            text.to_string()
        }
    }

    pub fn tile_glyph(&self, size: Size, ev: &Event) -> String {
        self.tile_glyph_at(size, ev, self.demo_clock())
    }

    pub(crate) fn tile_glyph_at(&self, size: Size, ev: &Event, clock: u64) -> String {
        let st = ev.status_at(clock);
        if st == Status::Failed
            || (st == Status::Running
                && !matches!(ev.kind, data::Kind::Context | data::Kind::Question))
        {
            return self.status_glyph(size, st, (clock / 90) as usize).into();
        }
        self.kind_glyph(size, ev.kind, ev.glyph)
    }

    /// Rebuild one view's geometry cache for the width it is about to draw at.
    ///
    /// The cache is keyed by size, glyph mode and the view's own slot count, so a
    /// view that has never been laid out at this width cannot reuse another view's
    /// (or another mode's) flow.
    pub(crate) fn refresh_layout(&mut self, view_id: SessionViewId, width: u16) {
        let glyphs = match self.glyphs {
            Glyphs::Text => 1u8,
            Glyphs::Emoji => 2u8,
        };
        {
            let view = self.win.views.get(view_id);
            if view.flow.width == width
                && view.flow.glyphs == glyphs
                && view.flow.count == self.slots(view)
                && view.flow.size == view.size
            {
                return;
            }
        }
        self.remember_wall_anchor(view_id);
        let (session, mode, size, slots) = {
            let view = self.win.views.get(view_id);
            (view.session, view.mode, view.size, self.slots(view))
        };
        let margin_and_lengths = if mode.is_context() {
            session
                .and_then(|session| self.ws.get(session))
                .map(|record| {
                    let context = &record.projection().context;
                    (
                        Some(context.margin(width, size.dims().0)),
                        context
                            .rows
                            .iter()
                            .map(|r| r.dot + 1 - r.start)
                            .collect::<Vec<_>>(),
                    )
                })
        } else {
            None
        };
        let mut flow = std::mem::take(&mut self.win.views.get_mut(view_id).flow);
        if let Some((margin, lengths)) = margin_and_lengths {
            flow.recompute_rows(slots, width, size, glyphs, margin, lengths);
        } else {
            flow.recompute(slots, width, size, glyphs);
        }
        self.win.views.get_mut(view_id).flow = flow;
        self.restore_wall_anchor(view_id);
    }

    /// Simulated time advance. Returns true when the visible state changed.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.last_tick).as_millis() as u64;
        self.last_tick += Duration::from_millis(elapsed_ms);
        let retention_changed = self.poll_quit_retention();
        let storage_changed = self.poll_storage();
        let loading_changed = self.poll_loading();
        let term_changed = self.pump_shells() | self.poll_managed();
        let notes_changed = self.autosave_notes(now);
        let changes_changed = self.poll_changes();
        self.advance_playback(now)
            || self.advance_session(elapsed_ms)
            || term_changed
            || retention_changed
            || storage_changed
            || loading_changed
            || notes_changed
            || changes_changed
    }

    fn advance_session(&mut self, elapsed_ms: u64) -> bool {
        let detail_end = self.next_detail_completion();
        // Avoid animation-driven redraws while typing in a shell.
        let quiet = self.kind_is_shell();
        let (arrived_changed, previous_clock, clock, running) = {
            let Some(demo) = self.demo_mut() else {
                return false;
            };
            if !demo.started || elapsed_ms == 0 || demo.clock_ms == demo.session.total_ms {
                return false;
            }
            let before_arrived = demo.arrived;
            let previous_clock = demo.clock_ms;
            demo.advance(elapsed_ms);
            (
                demo.arrived != before_arrived,
                previous_clock,
                demo.clock_ms,
                demo.any_running(),
            )
        };
        let phase = clock / 90;
        let phase_changed = !quiet && self.animate && running && phase != self.spinner_phase;
        self.spinner_phase = phase;
        let detail_changed = !quiet && detail_end.is_some() && previous_clock / 100 != clock / 100;
        let detail_finished = detail_end.is_some_and(|end| end <= clock);
        arrived_changed || phase_changed || detail_changed || detail_finished
    }

    /// How long the loop may block: `None` = indefinitely (no timers, no redraws).
    pub fn next_wakeup(&self) -> Option<Duration> {
        if let Some(note) = self.next_note_wakeup() {
            return Some(note.min(Duration::from_millis(250)));
        }
        if self.storage_page.busy() {
            return Some(Duration::from_millis(50));
        }
        if self.loading_busy() {
            return Some(Duration::from_millis(50));
        }
        if self.ws.has_live_reader() {
            return Some(Duration::from_millis(50));
        }
        if self.ws.has_codex_watch() {
            return Some(Duration::from_millis(250));
        }
        if self.changes_watch_enabled() {
            // Drain git snapshots and expire tile pop highlights while idle.
            return Some(Duration::from_millis(250));
        }
        if self.timeline_drag.is_some() {
            return None;
        }
        if let Some(player) = self.playback() {
            let now = Instant::now();
            let next = player.wakeup(now)?;
            return Some(self.playback_frame.map_or(next, |deadline| {
                next.min(deadline.saturating_duration_since(now))
            }));
        }
        let demo = self.demo().filter(|demo| demo.started)?;
        let clock = demo.clock_ms;
        let mut next = [
            demo.session
                .events
                .get(demo.arrived)
                .map(|event| event.start_ms),
            self.next_detail_completion().map(|end| {
                if self.kind_is_shell() {
                    end
                } else {
                    end.min(clock + 100 - clock % 100)
                }
            }),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|at| Duration::from_millis(at.saturating_sub(clock).max(1)));
        // spinner: only while something is running and motion is allowed, and never while a real
        // shell has focus (see `tick`).
        if self.animate && demo.any_running() && !self.kind_is_shell() {
            let to_next_frame = 90 - (clock % 90);
            let d = Duration::from_millis(to_next_frame.max(1));
            next = Some(next.map_or(d, |n| n.min(d)));
        }
        next
    }

    fn next_detail_completion(&self) -> Option<u64> {
        let clock = self.demo_clock();
        let panes: Vec<_> = self.win.tabs.keys().copied().collect();
        panes
            .into_iter()
            .filter(|&pane| self.active_pane_kind(pane) == pane::Kind::Detail)
            .filter_map(|pane| self.detail_event(pane))
            .filter(|event| event.status_at(clock) == Status::Running)
            .map(Event::end_ms)
            .min()
    }

    /// The "current" node: the newest event that is still running. This is the only block that
    /// gets a border, so the board always has exactly one live position to look at.
    pub fn current_running(&self) -> Option<usize> {
        self.ws.default_session().current_running()
    }

    pub fn pump_shells(&mut self) -> bool {
        let mut changed = false;
        for tab in self.ws.shells.values_mut() {
            changed |= tab.pump();
        }
        self.poll_recording_feedback();
        if changed {
            self.sync_terminal_selection_state();
        }
        self.collect_terminal_events();
        changed
    }

    pub fn any_running(&self) -> bool {
        self.demo().is_some_and(DemoSession::any_running)
    }

    // ---- input ----

    fn open_shell_menu(&mut self) {
        self.detached_menu = None;
        self.session_menu = None;
        self.discover_menu = None;
        self.note_menu = None;
        self.shell_menu = Some(ShellMenu {
            choices: crate::shell::detected(),
            selected: 0,
        });
    }

    fn choose_shell(&mut self, index: usize) {
        let Some(menu) = &self.shell_menu else {
            return;
        };
        if index == menu.choices.len() {
            self.shell_menu = None;
            self.custom_shell = Some(CustomShell::default());
            return;
        }
        let Some(path) = menu.choices.get(index).cloned() else {
            return;
        };
        let options = crate::pty::ShellOptions::default();
        if self.tab_menu.is_some() {
            if let Err(error) = self.replace_clicked_with_shell(&path, &options) {
                if self.feedback.is_none() {
                    self.feedback = Some(format!("Cannot replace tab · {error}"));
                }
                self.close_tab_menu();
            }
        } else {
            self.open_shell_with(&path);
        }
    }

    fn submit_custom_shell(&mut self, text: &str) -> std::io::Result<()> {
        let tokens = parse_shell_command(text)?;
        let Some((executable, args)) = tokens.split_first() else {
            return Err(std::io::Error::other("Enter an executable path."));
        };
        let path = std::path::absolute(executable)?;
        if !path.metadata()?.is_file() {
            return Err(std::io::Error::other("Choose an executable file."));
        }
        let options = crate::pty::ShellOptions {
            args: args.to_vec(),
            ..Default::default()
        };
        if self.tab_menu.is_some() {
            self.replace_clicked_with_shell(&path, &options)
                .map_err(std::io::Error::other)?;
        } else {
            self.try_open_shell_with_options(&path, &options)?;
        }
        self.custom_shell = None;
        self.close_tab_menu();
        Ok(())
    }

    pub(crate) fn clear_terminal_selection(&mut self) {
        if let Some(selection) = self.terminal_selection.take() {
            if let Some(tab) = self.ws.shells.get_mut(&selection.shell) {
                tab.clear_selection();
            }
            if self.selection.is_none() {
                self.copy_selection = false;
            }
        }
    }

    pub fn clear_rendered_selection(&mut self) {
        if self.selection.take().is_some() && self.terminal_selection.is_none() {
            self.copy_selection = false;
        }
    }

    pub fn clear_text_selection(&mut self) {
        self.clear_terminal_selection();
        self.selection = None;
        self.copy_selection = false;
    }

    fn sync_terminal_selection_state(&mut self) {
        let Some(selection) = self.terminal_selection.as_ref() else {
            return;
        };
        let valid = self.kind_in(selection.pane) == pane::Kind::Shell(selection.shell)
            && self
                .ws
                .shells
                .get(&selection.shell)
                .is_some_and(crate::pty::PtyTab::has_selection_state);
        if !valid {
            self.clear_terminal_selection();
        }
    }

    pub(crate) fn sync_terminal_selection(&mut self, hits: &HitRects) {
        let Some(selection) = self.terminal_selection.as_ref() else {
            return;
        };
        let area = hits
            .text_areas
            .iter()
            .find(|a| a.pane == selection.pane && a.kind == pane::Kind::Shell(selection.shell))
            .map(|a| a.rect);
        let valid = area.is_some()
            && self.kind_in(selection.pane) == pane::Kind::Shell(selection.shell)
            && self
                .ws
                .shells
                .get(&selection.shell)
                .is_some_and(crate::pty::PtyTab::has_selection_state);
        if !valid {
            self.clear_terminal_selection();
        } else if let (Some(area), Some(selection)) = (area, self.terminal_selection.as_mut()) {
            selection.area = area;
        }
    }

    fn terminal_selection_text(&self) -> Option<String> {
        let selection = self.terminal_selection.as_ref()?;
        self.ws
            .shells
            .get(&selection.shell)
            .and_then(crate::pty::PtyTab::selection_text)
    }

    /// Clipboard I/O follows the next draw so it uses the revalidated visible range.
    pub fn take_selection_copy(&mut self) -> Option<&str> {
        if !std::mem::take(&mut self.copy_selection) {
            return None;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(crate::selection::Selection::is_detail)
        {
            if !self.detail_selection_current() {
                self.clear_text_selection();
                return None;
            }
            if self
                .selection
                .as_ref()
                .is_some_and(crate::selection::Selection::detail_needs_text)
            {
                let surfaces = self.hits.detail_surfaces.clone();
                self.resolve_detail_selection_text(&surfaces);
            }
        }
        if let Some(selection) = self.selection.as_ref() {
            return selection.text();
        }
        let text = self.terminal_selection_text()?;
        let selection = self.terminal_selection.as_mut()?;
        selection.text = text;
        Some(selection.text.as_str())
    }

    /// Markdown queued by the Detail Copy control for the next clipboard write.
    pub fn take_markdown_copy(&mut self) -> Option<String> {
        self.markdown_copy.take()
    }

    /// Plain text (for example a recording source path) queued for the next
    /// clipboard write through the same transport as selection and Markdown.
    pub fn take_clipboard_copy(&mut self) -> Option<String> {
        self.clipboard_copy.take()
    }

    /// Move the selection in the view that is receiving the key. `pane` names the
    /// receiving pane; this stage resolves it to the one existing view.
    fn move_sel(&mut self, view_id: SessionViewId, dir: i8, viewport_h: u16) {
        let (slots, imported) = (
            self.slots(self.win.views.get(view_id)),
            self.view_record(view_id)
                .is_some_and(|record| record.snapshot().is_some()),
        );
        self.win
            .views
            .get_mut(view_id)
            .move_sel(dir, viewport_h, slots, imported);
    }

    fn move_sel_linear(&mut self, view_id: SessionViewId, dir: i8, viewport_h: u16) {
        let (slots, imported) = (
            self.slots(self.win.views.get(view_id)),
            self.view_record(view_id)
                .is_some_and(|record| record.snapshot().is_some()),
        );
        self.win
            .views
            .get_mut(view_id)
            .move_sel_linear(dir, viewport_h, slots, imported);
    }

    /// Show a host-input notice, such as a rejected oversized Windows paste,
    /// using the normal bottom feedback line.
    pub fn show_feedback(&mut self, message: impl Into<String>) {
        self.feedback = Some(message.into());
    }

    pub fn feedback_message(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    pub fn handle_paste(&mut self, text: &str) {
        self.clear_text_selection();
        if self.notepad_search_focused() && self.handle_notepad_search_paste(text) {
            return;
        }
        if let Some(search) = self.session_search.as_mut().filter(|search| search.focused) {
            search.input.paste(text);
            search.submitted = None;
            search.results.clear();
            search.by_resource.clear();
            search.selected = 0;
            search.stale = false;
            return;
        }
        if let Some(prompt) = &mut self.layout_name {
            prompt.input.paste(text);
            return;
        }
        if let Some(prompt) = &mut self.shell_rename {
            prompt.input.paste(text);
            prompt.error = None;
            return;
        }
        if let Some(prompt) = &mut self.note_rename {
            prompt.input.paste(text);
            prompt.error = None;
            return;
        }
        if let Some(prompt) = &mut self.export_prompt {
            if prompt.saved.is_none() {
                prompt.input.paste(text);
                prompt.error = None;
            }
            return;
        }
        if let Some(edit) = &mut self.border_color_edit {
            edit.input.paste(text);
            edit.error = None;
            return;
        }
        if let Some(input) = &mut self.editor_path_edit {
            input.paste(text);
            return;
        }
        if self.layout_menu.is_some()
            || self.tab_menu.is_some() && self.custom_shell.is_none()
            || self.discover_menu.is_some()
        {
            return;
        }
        if self.settings_open
            || self.confirm_quit
            || self.pending_discard.is_some()
            || self.pending_terminal_replace.is_some()
            || self.note_conflict.is_some()
        {
            return;
        }
        if let Some(prompt) = &mut self.custom_shell {
            prompt.input.paste(text);
            return;
        }
        match self.kind() {
            pane::Kind::System if !self.pane_imported(self.win.layout.focus()) => {
                self.prompt.paste(text)
            }
            pane::Kind::Shell(shell_id) => {
                let result = self.ws.shells.get_mut(&shell_id).map(|tab| tab.paste(text));
                if let Some(Err(rejection)) = result {
                    self.feedback = Some(format!("Paste refused · {}", rejection.reason()));
                }
            }
            pane::Kind::Notepad | pane::Kind::Empty => self.handle_notepad_paste(text),
            _ => {}
        }
    }

    /// The Session view the focused pane is inspecting: the active Session tab
    /// when one is shown, else that pane's default Session tab, else the
    /// focused Session view resolved through the window.
    pub(crate) fn inspected_view(&self) -> Option<SessionViewId> {
        let focus = self.win.layout.focus();
        let focus_tab = match self.kind_in(focus) {
            pane::Kind::SessionTab(tab) => Some(tab),
            _ => None,
        };
        self.view_id(focus, focus_tab)
            .or_else(|| self.focused_session_view())
    }

    /// The record the focused pane's inspected Session view displays. When the
    /// focused pane has no Session view, fall back only to another open Session
    /// view — never to the workspace's default inspection record, which can
    /// outlive a closed view and show stale session metadata.
    pub(crate) fn inspected_record(&self) -> Option<&SessionRecord> {
        match self.inspected_view() {
            Some(view) => self.view_record(view),
            None => self
                .default_view_id()
                .and_then(|view| self.view_record(view)),
        }
    }

    pub(crate) fn chrome(&self) -> [bool; 4] {
        [
            self.show_top_bar,
            self.show_shortcut_hints,
            self.playback().is_some() && self.show_timeline,
            self.show_bottom_bar,
        ]
    }

    fn current_geometry(&self) -> bool {
        self.hits.tree.is_none_or(|(area, chrome)| {
            chrome == self.chrome()
                && self
                    .pane_areas(area)
                    .into_iter()
                    .map(|p| (p.id, p.area))
                    .eq(self.hits.pane_rects.iter().copied())
                && self
                    .hits
                    .bodies
                    .iter()
                    .all(|&(id, kind, _)| self.kind_in(id) == kind)
        })
    }

    /// Opens a `file://` URL (or path) with the platform opener on a best-effort basis.
    pub fn open_path(&mut self, target: &str) {
        let url = if target.starts_with("file://") {
            target.to_string()
        } else {
            format!("file://{}", target)
        };
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", &url])
                .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
                .spawn();
        }
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
    }
}

const SPINNER_TEXT: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPINNER_EMOJI: &[&str] = &["🕐", "🕑", "🕒", "🕓", "🕔", "🕕", "🕖", "🕗", "🕘", "🕙"];

/// A panel pane: what it shows, and which shell tab backs it.
pub mod pane {
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
    pub enum Kind {
        /// The Session itself. It is a pane, so it can be split and resized like the rest.
        Wall,
        /// An additional Session view owned by this pane.
        SessionTab(usize),
        /// Detail for the selected event.
        Detail,
        /// The answer associated with the selected question, or the latest question.
        Answer,
        /// Compose a question for the model.
        System,
        /// Modified files in the repository, as glyph tiles with diffs.
        Changes,
        /// A shell tab by its stable identity.
        Shell(super::ShellId),
        /// A lightweight in-memory plain-text document.
        Notepad,
        /// A pane with no active tab content. The pane remains a focusable layout
        /// container and can open new content from this empty state.
        Empty,
    }

    impl Kind {
        pub(super) fn config_name(self) -> Option<String> {
            Some(
                match self {
                    Self::Wall => "session",
                    Self::Detail => "detail",
                    Self::Answer => "answer",
                    Self::System => "system",
                    Self::Changes => "changes",
                    Self::Empty => "empty",
                    Self::Notepad => return None,
                    Self::SessionTab(tab) => return Some(format!("session-{tab}")),
                    Self::Shell(_) => return None,
                }
                .to_owned(),
            )
        }

        pub(super) fn from_config(name: &str) -> Option<Self> {
            Some(match name {
                "session" => Self::Wall,
                "detail" => Self::Detail,
                "answer" => Self::Answer,
                "system" => Self::System,
                "changes" => Self::Changes,
                "empty" => Self::Empty,
                _ => Self::SessionTab(name.strip_prefix("session-")?.parse().ok()?),
            })
        }
    }
}

mod catalog;
mod changes;
mod codex_watch;
mod detail;
mod discovery;
mod export;
mod input_key;
mod input_mouse;
mod loading;
mod notepad;
mod notes;
mod panes;
mod persist;
mod playback;
mod search;
mod sessions;
mod storage;
mod tab_strip;
mod tabs;
mod terminal_access;
mod terminal_events;
mod terminal_recording;
mod terminals;
mod window;
mod workspace;

// Test modules live beside this file in `src/app/`; the declarations stay here so
// every test keeps its `app::<module>` path and access to private `App` internals.
// `test_support` holds the fixtures several of them share; it is compiled only for tests.
#[cfg(test)]
mod automatic_tab_lifecycle_tests;
#[cfg(test)]
mod automatic_tabs_tests;
#[cfg(test)]
mod background_live_tests;
#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod codex_monitoring_tests;
#[cfg(test)]
mod content_access_tests;
#[cfg(test)]
mod detached_tests;
#[cfg(test)]
mod detail_restyle_tests;
#[cfg(test)]
mod detail_settings_tests;
#[cfg(test)]
mod detail_tests;
#[cfg(test)]
mod execution_wall_tests;
#[cfg(test)]
mod flow_detail_tests;
#[cfg(test)]
mod ipc_integration_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod loading_tests;
#[cfg(test)]
mod monitoring_tests;
#[cfg(test)]
mod nav_tests;
#[cfg(test)]
mod note_conflict_tests;
#[cfg(test)]
mod notepad_paste_tests;
#[cfg(test)]
mod notepad_tests;
#[cfg(test)]
mod notepad_usability_tests;
#[cfg(test)]
mod notes_tests;
#[cfg(test)]
mod pane_lifecycle_tests;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
mod question_tests;
#[cfg(test)]
mod quit_choice_tests;
#[cfg(test)]
mod recording_browser_tests;
#[cfg(test)]
mod repository_metadata_tests;
#[cfg(test)]
mod resource_lifecycle_tests;
#[cfg(test)]
mod retention_tests;
#[cfg(test)]
mod round_detail_tests;
#[cfg(test)]
mod round_normalization_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod session_history_tests;
#[cfg(test)]
mod session_metadata_tests;
#[cfg(test)]
mod session_target_tests;
#[cfg(test)]
mod shell_identity_tests;
#[cfg(test)]
mod shortcut_tests;
#[cfg(test)]
mod storage_tests;
#[cfg(test)]
mod tab_interaction_tests;
#[cfg(test)]
mod tab_strip_tests;
#[cfg(test)]
mod terminal_access_tests;
#[cfg(test)]
mod terminal_paste_tests;
#[cfg(test)]
mod terminal_recording_tests;
#[cfg(test)]
mod terminal_replace_confirmation_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod turn_wall_tests;
#[cfg(test)]
mod view_tests;
#[cfg(test)]
mod viewport_tests;
#[cfg(test)]
mod wall_mode_tests;
#[cfg(test)]
mod window_state_tests;
#[cfg(test)]
mod workspace_tests;

mod managed;
