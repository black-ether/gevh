//! App state, input handling and the redraw schedule.
//!
//! The redraw rule lives here: `next_wakeup()` returns how long the event loop may block.
//! `None` means "nothing can change until input arrives" — the loop then blocks with no timer,
//! so an idle wall costs no redraws.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::data::{self, Event, Question, QuestionSource, Session, Status};
use crate::layout::{Flow, Size};
use crate::session::playback::{Playback, PlaybackAction};
use crate::session_view::{SavedWall, SessionView, SessionViewId, Views};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BottomField {
    Provider,
    Model,
    Profile,
}

impl BottomField {
    pub(crate) fn options(self) -> &'static [&'static str] {
        match self {
            Self::Provider => &["Ollama", "OpenAI"],
            Self::Model => &["--"],
            Self::Profile => &["p1", "p2", "p3"],
        }
    }
}

pub const TAB_TYPES: [(&str, Option<pane::Kind>); 5] = [
    ("Session", Some(pane::Kind::Wall)),
    ("Details", Some(pane::Kind::Detail)),
    ("Feedback", Some(pane::Kind::Answer)),
    ("Request", Some(pane::Kind::System)),
    ("Shell", None),
];

pub struct ShellMenu {
    pub choices: Vec<std::path::PathBuf>,
    pub selected: usize,
}

#[derive(Default)]
pub struct CustomShell {
    pub input: PromptInput,
    pub error: Option<String>,
}

/// Identifies a shell for the lifetime of this workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShellId(u64);

/// Rects captured during the last draw. Clicks are resolved against these, same pattern as
/// ai.outer_rect: the draw pass is the only source of truth for where things are.
#[derive(Default, Clone)]
pub struct HitRects {
    pub(crate) tree: Option<(Rect, [bool; 4])>,
    pub(crate) bodies: Vec<(crate::bsp::PaneId, pane::Kind, Rect)>,
    pub(crate) text_areas: Vec<crate::selection::TextArea>,
    pub(crate) timeline_toggle: Option<Rect>,
    pub(crate) timeline_track: Option<Rect>,
    pub(crate) playback_buttons: Vec<(PlaybackAction, Rect)>,
    pub(crate) live_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub(crate) bottom_buttons: Vec<(BottomField, Rect)>,
    pub(crate) bottom_popup: Option<Rect>,
    pub layout_button: Option<Rect>,
    pub layout_menu: Option<(Rect, usize)>,
    pub wall: Rect,
    pub(crate) size_buttons: Vec<(crate::bsp::PaneId, Rect, Size)>,
    pub(crate) mode_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub wall_scroll: usize,
    pub wall_max_scroll: usize,
    /// (event id, rect) for every tile drawn last frame.
    pub blocks: Vec<(usize, Rect)>,
    /// Clickable file links in visible detail panes.
    pub file_links: Vec<FileLink>,
    pub detail_scrollbars: Vec<Scrollbar>,
    pub metadata_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub detail_pin_buttons: Vec<(crate::bsp::PaneId, Rect)>,
    pub shell_scrollbars: Vec<(ShellId, Scrollbar)>,
    /// (view, owning pane, rect) for each tab drawn last frame.
    pub tabs: Vec<(pane::Kind, crate::bsp::PaneId, Rect)>,
    pub tab_menu: Option<Rect>,
    pub shell_menu_trigger: Option<Rect>,
    pub shell_menu: Option<(Rect, usize)>,
    pub add_session_tabs: Vec<(crate::bsp::PaneId, Rect)>,
    /// Divider lines between panes, for dragging.
    pub dividers: Vec<crate::bsp::Divider>,
    /// Which pane is at a given cell, so clicks and the wheel land in the pane under the pointer.
    pub pane_rects: Vec<(crate::bsp::PaneId, Rect)>,
    /// The focused pane's body, used as the initial size for new shells.
    pub panel: Option<Rect>,
    /// Visible wall pane bodies, used to recognize clicks on empty cells.
    pub wall_bodies: Vec<(crate::bsp::PaneId, Rect)>,
}

#[derive(Clone, Copy)]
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

#[derive(Default)]
pub struct PromptInput {
    pub text: Vec<char>,
    pub cursor: usize,
}

impl PromptInput {
    fn edit(&mut self, key: KeyEvent) {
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

    fn paste(&mut self, text: &str) {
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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    Shortcuts,
    Display,
    Theme,
    Session,
}

impl SettingsPage {
    fn adjacent(self, reverse: bool) -> Self {
        const PAGES: [SettingsPage; 4] = [
            SettingsPage::Shortcuts,
            SettingsPage::Display,
            SettingsPage::Theme,
            SettingsPage::Session,
        ];
        PAGES[(self as usize + if reverse { PAGES.len() - 1 } else { 1 }) % PAGES.len()]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DetailId {
    Demo(u64),
    Imported(String),
    Input {
        round: String,
        source: crate::context::Source,
    },
}

struct TimelineDrag {
    track: Rect,
    total: Duration,
    target: Duration,
}

impl TimelineDrag {
    fn update(&mut self, column: u16) {
        let span = u128::from(self.track.width - 1);
        let offset = u128::from(column.saturating_sub(self.track.x)).min(span);
        let nanos = (self.total.as_nanos() * offset + span / 2) / span;
        self.target = Duration::new(
            (nanos / 1_000_000_000) as u64,
            (nanos % 1_000_000_000) as u32,
        );
    }
}

struct ContextDrag {
    pane: crate::bsp::PaneId,
    x: u16,
    y: u16,
}

// Retain partial tile movement between events. Discard overshoot at either
// edge so reversing direction immediately moves the content back.
fn drag_axis(anchor: &mut u16, cursor: u16, stride: usize, start: usize, max: usize) -> usize {
    let delta = *anchor as isize - cursor as isize;
    let stride = stride as isize;
    let next = start.saturating_add_signed(delta / stride).min(max);
    *anchor = if (next == 0 && delta < 0) || (next == max && delta > 0) {
        cursor
    } else {
        (cursor as isize + delta % stride) as u16
    };
    next
}

#[derive(Default)]
pub(crate) struct TextViewport {
    pub(crate) metadata: bool,
    content_scroll: u16,
    event: Option<DetailId>,
    scroll: u16,
    page: u16,
    max_scroll: u16,
}

impl TextViewport {
    pub(crate) fn show(&mut self, event: Option<DetailId>) {
        if self.event != event {
            *self = Self {
                event,
                ..Self::default()
            };
        }
    }

    pub(crate) fn fit(&mut self, page: u16, max_scroll: usize) -> u16 {
        self.page = page;
        self.max_scroll = max_scroll.min(usize::from(u16::MAX)) as u16;
        self.scroll = self.scroll.min(self.max_scroll);
        self.scroll
    }

    fn scroll_by(&mut self, rows: i16) {
        self.scroll = self.scroll.saturating_add_signed(rows).min(self.max_scroll);
    }

    fn handle_scroll_key(&mut self, code: KeyCode) -> bool {
        self.scroll = match code {
            KeyCode::Char('j') => self.scroll.saturating_add(1),
            KeyCode::Char('k') => self.scroll.saturating_sub(1),
            KeyCode::PageUp => self.scroll.saturating_sub(self.page),
            KeyCode::PageDown => self.scroll.saturating_add(self.page),
            KeyCode::Home => 0,
            KeyCode::End => self.max_scroll,
            _ => return false,
        }
        .min(self.max_scroll);
        true
    }
}

#[derive(Default)]
pub(crate) struct DetailView {
    pub(crate) live: bool,
    pub(crate) pinned: Option<DetailId>,
    pub(crate) viewport: TextViewport,
}

pub struct App {
    pub(crate) managed: Option<managed::Binding>,
    next_scan: Instant,
    pub(crate) discovery_error: Option<String>,
    pub session: Session,
    pub(crate) imported: Option<crate::session::Session>,
    pub(crate) playback: Option<Playback>,
    timeline_drag: Option<TimelineDrag>,
    pub(crate) ascii_playback: bool,
    live_id: Option<DetailId>,
    pub(crate) reveal_rate: u32,
    pub(crate) playback_frame: Option<Instant>,
    // ---- shared projection of the installed snapshot ----
    // Mode-independent, so every Session view indexes the same slots. Rebuilt by
    // `sync_wall`; the per-view slot count lives in `SessionView::slots`.
    // Selection and hit testing use slots in this projection, never evidence offsets.
    pub(crate) wall_ids: Vec<String>,
    pub(crate) wall_groups: Vec<usize>,
    pub(crate) context: crate::context::Context,
    // ---- Session views ----
    /// Per-view presentation and inspection state, by stable identity. One view is
    /// allocated for every open Session tab, so two panels or two tabs in one panel
    /// inspect independently.
    pub(crate) views: Views,
    /// Which view displays each Session tab. `None` is the pane's Session tab, `Some(n)`
    /// is its extra Session tab `n`. `sync_session_views` keeps this in step with the
    /// open tabs, so a closed tab or pane takes its view with it.
    view_ids: std::collections::HashMap<(crate::bsp::PaneId, Option<usize>), SessionViewId>,
    /// The Session view input last reached. Unpinned Detail reads its selection by
    /// default, so two Details show the wall the user was just working in.
    session_focus: Option<SessionViewId>,
    pub mode: Mode,
    pub glyphs: Glyphs,
    pub animate: bool,
    /// Simulated session clock.
    pub clock_ms: u64,
    /// How many events of the live demo session have "arrived" (they arrive in order).
    /// Imported walls take their length from the view's projection instead.
    pub arrived: usize,
    /// What each panel pane is showing, by pane id. Per-pane, so splitting can give the new pane a
    /// shell while the first keeps the detail — or vice versa.
    session_tabs: std::collections::HashMap<crate::bsp::PaneId, Vec<usize>>,
    closed_tabs: std::collections::HashSet<(crate::bsp::PaneId, pane::Kind)>,
    pub kinds: std::collections::HashMap<crate::bsp::PaneId, pane::Kind>,
    /// BSP tree of panel panes, herdr style.
    pub layout: crate::bsp::Layout,
    /// Transient presentation override: this pane fills the workspace while it keeps focus.
    /// The tree above is never rewritten by zooming, so leaving zoom restores the split.
    zoom: Option<crate::bsp::PaneId>,
    /// Terminal tabs a restored layout still has to spawn, per pane.
    pending_shells: std::collections::HashMap<crate::bsp::PaneId, PendingTabs>,
    /// Terminal tabs whose saved shell would not start. They stay in the strip and explain
    /// themselves instead of being replaced by a different shell.
    pub(crate) missing_shells: std::collections::BTreeMap<ShellId, MissingShell>,
    /// The pane a mouse drag is currently resizing, plus where the drag started.
    drag: Option<Drag>,
    /// Middle-button Context pan in progress: which pane started it and where.
    context_drag: Option<ContextDrag>,
    detail_scroll_drag: Option<(crate::bsp::PaneId, u16)>,
    child_drag: Option<(crate::bsp::PaneId, ShellId, MouseButton)>,
    shell_scroll_drag: Option<(crate::bsp::PaneId, ShellId, u16)>,
    pub(crate) details: std::collections::HashMap<crate::bsp::PaneId, DetailView>,
    pub(crate) answers: std::collections::HashMap<crate::bsp::PaneId, TextViewport>,
    /// The wall is a rolling window: this many block rows are shown at most, newest at the
    /// bottom, older ones scrolling out of the top.
    pub window_rows: u16,
    pub hits: HitRects,
    pub(crate) selection: Option<crate::selection::Selection>,
    copy_selection: bool,
    pub quit: bool,
    pub confirm_quit: bool,
    pub(crate) bottom_values: [usize; 3],
    pub(crate) bottom_menu: Option<(BottomField, usize)>,
    pub layout_menu: Option<usize>,
    pub layout_name: Option<CustomShell>,
    pub layout_presets: Vec<(String, String)>,
    pub settings_open: bool,
    pub tab_menu: Option<(crate::bsp::PaneId, Rect)>,
    pub shell_menu: Option<ShellMenu>,
    pub custom_shell: Option<CustomShell>,
    pub settings_page: SettingsPage,
    pub theme: crate::appearance::Theme,
    pub session_colors: crate::appearance::SessionColors,
    pub brick_weight: crate::appearance::BrickWeight,
    pub show_top_bar: bool,
    pub show_timeline: bool,
    pub show_bottom_bar: bool,
    pub show_shortcut_hints: bool,
    pub shortcuts: crate::shortcuts::Shortcuts,

    last_tick: Instant,
    pub system_metrics: crate::metrics::Metrics,
    // IDs increase monotonically, so key order is tab creation order.
    pub shells: BTreeMap<ShellId, crate::pty::PtyTab>,
    next_shell_id: u64,
    pub(crate) prompt: PromptInput,
    latest_question: Option<usize>,
    session_started: bool,
    /// Which 90 ms bucket the spinner was in, so phase changes are detectable.
    spinner_phase: u64,
    /// Emit OSC 8 hyperlinks after each frame so terminals that support them (Windows Terminal,
    /// kitty, iTerm2, WezTerm) make the link ctrl/cmd-clickable. Off with `--no-osc8`.
    pub osc8: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// The installed snapshot, borrowed from the two fields that own one. Callers that
/// also hold a mutable borrow of a Session view can use this instead of
/// `App::snapshot`, which borrows the whole app.
fn open_snapshot<'a>(
    imported: &'a Option<crate::session::Session>,
    playback: &'a Option<Playback>,
) -> Option<&'a crate::session::Session> {
    imported.as_ref().or_else(|| playback.as_ref()?.open())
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
        let mut app = Self::from_session(session);
        app.playback = Some(playback);
        Ok(app)
    }

    pub fn snapshot(&self) -> Option<&crate::session::Session> {
        open_snapshot(&self.imported, &self.playback)
    }

    // ---- Session views ----

    /// The Session view input and unpinned Detail act on by default.
    ///
    /// It is the view the user last reached, then the first view allocated — the pane
    /// that existed before any split. Tests and the headless bench address this view
    /// through `view` and `view_mut`.
    #[cfg(test)]
    pub(crate) fn view(&self) -> &SessionView {
        self.views
            .get(self.default_view_id().expect("no Session view is open"))
    }

    #[cfg(test)]
    pub(crate) fn view_mut(&mut self) -> &mut SessionView {
        let id = self.default_view_id().expect("no Session view is open");
        self.views.get_mut(id)
    }

    fn default_view_id(&self) -> Option<SessionViewId> {
        self.session_focus
            .filter(|id| self.views.contains(*id))
            .or_else(|| self.views.ids().next())
    }

    /// The Session view the focused pane is showing or, failing that, the Session tab it
    /// keeps open. `None` when that pane has neither.
    pub(crate) fn focused_session_view(&self) -> Option<SessionViewId> {
        self.session_view(self.layout.focus())
            .or_else(|| self.view_id(self.layout.focus(), None))
    }

    /// Whether the Session view an unpinned Detail reads is showing Context. Detail
    /// presentation follows the same view its selection comes from.
    pub(crate) fn detail_in_context(&self) -> bool {
        self.default_view_id()
            .is_some_and(|id| self.views.get(id).in_context)
    }

    /// The view that displays this pane's Session tab.
    ///
    /// One view is allocated per open Session tab, so two panes and two tabs never
    /// share inspection state. `None` names the pane's Session tab and `Some(n)` its
    /// extra Session tab `n`. A key with no view — a tab that is not open, or a pane
    /// that does not exist — resolves to nothing rather than to another tab's view.
    pub(crate) fn view_id(
        &self,
        pane: crate::bsp::PaneId,
        tab: Option<usize>,
    ) -> Option<SessionViewId> {
        self.view_ids.get(&(pane, tab)).copied()
    }

    /// The view of the Session tab this pane is showing right now.
    pub(crate) fn session_view(&self, pane: crate::bsp::PaneId) -> Option<SessionViewId> {
        self.view_id(pane, self.session_tab_of(pane))
    }

    /// Record that input reached a Session view. Unpinned Detail follows this view.
    fn note_session_input(&mut self, view: SessionViewId) {
        self.session_focus = Some(view);
    }

    /// Keep one view per open Session tab and drop the rest.
    ///
    /// Called by every operation that opens or closes a Session tab, a pane or a whole
    /// layout, so the mapping is derived from the workspace state rather than patched
    /// by each caller. Views of tabs that stay open are untouched, which is what keeps
    /// a tab's mode and inspection position across switches.
    fn sync_session_views(&mut self) {
        let panes: Vec<crate::bsp::PaneId> = self
            .layout
            .panes(ratatui::layout::Rect::default())
            .into_iter()
            .map(|pane| pane.id)
            .collect();
        let mut wanted: Vec<(crate::bsp::PaneId, Option<usize>)> = Vec::new();
        for pane in panes {
            if self.tab_is_open(pane, pane::Kind::Wall) {
                wanted.push((pane, None));
            }
            for &tab in self.extra_session_tabs(pane) {
                if self.tab_is_open(pane, pane::Kind::SessionTab(tab)) {
                    wanted.push((pane, Some(tab)));
                }
            }
        }
        let stale: Vec<SessionViewId> = self
            .view_ids
            .iter()
            .filter(|(key, _)| !wanted.contains(key))
            .map(|(_, &id)| id)
            .collect();
        for id in stale {
            self.views.remove(id);
            if self.session_focus == Some(id) {
                self.session_focus = None;
            }
        }
        self.view_ids.retain(|key, _| wanted.contains(key));
        let projection = if self.snapshot().is_some() {
            Some((self.wall_ids.len(), self.context.count))
        } else {
            None
        };
        for key in wanted {
            if !self.view_ids.contains_key(&key) {
                let id = self.views.allocate();
                self.view_ids.insert(key, id);
                // A view opened after a snapshot was installed starts on the current
                // projection, exactly as the first view of that snapshot does.
                if let Some((exec_slots, context_slots)) = projection {
                    let view = self.views.get_mut(id);
                    let slots = if view.in_context {
                        context_slots
                    } else {
                        exec_slots
                    };
                    view.slots = slots;
                    view.sel = (slots > 0).then_some(0);
                    // Recordings stay parked at the top until the user follows them.
                    view.follow = false;
                }
            }
        }
    }

    /// Slots in the view's current mode. An installed snapshot projects its own count;
    /// the live demo wall reads the shared clock.
    pub(crate) fn slots(&self, view: &SessionView) -> usize {
        if self.snapshot().is_some() {
            view.slots
        } else {
            self.arrived
        }
    }

    // ---- wall access for the binaries and headless benches ----

    /// Drop the cached wall geometry so the next draw re-flows at the new size.
    pub fn invalidate_wall_geometry(&mut self) {
        if let Some(id) = self.default_view_id() {
            self.views.get_mut(id).flow.width = 0;
        }
    }

    /// Brick size for the wall (`bench --size`).
    pub fn set_wall_size(&mut self, size: Size) {
        if let Some(id) = self.default_view_id() {
            self.views.get_mut(id).size = size;
        }
    }

    /// Select a wall slot, or clear the selection (`bench --select`).
    pub fn select_wall(&mut self, slot: Option<usize>) {
        if let Some(id) = self.default_view_id() {
            self.views.get_mut(id).sel = slot;
        }
    }

    /// Place the wall viewport without moving Follow to the end (`bench --scroll`).
    pub fn scroll_wall_to(&mut self, row: usize) {
        if let Some(id) = self.default_view_id() {
            let view = self.views.get_mut(id);
            view.follow = false;
            view.scroll = row;
        }
    }

    /// Rows the current wall geometry occupies, for the bench report.
    pub fn wall_rows(&self) -> usize {
        self.default_view_id()
            .map_or(0, |id| self.views.get(id).flow.rows)
    }

    pub fn playback_control(&mut self, action: PlaybackAction) {
        self.control_at(action, Instant::now());
    }

    fn control_at(&mut self, action: PlaybackAction, now: Instant) {
        let Some(player) = &self.playback else { return };
        if player.restarting(action) {
            self.clear_text_selection();
            // Restarting the recording drops every view's inspection position.
            for id in self.views.ids().collect::<Vec<_>>() {
                self.views.get_mut(id).reset_for_replacement(false);
            }
            self.context_drag = None;
            self.hits.blocks.clear();
        } else {
            self.advance_playback(now);
            if self.playback.as_ref().unwrap().restarting(action) {
                return; // The pause click coincided with EOF.
            }
        }
        self.playback
            .as_mut()
            .unwrap()
            .control(action, now, &mut self.imported);
        self.advance_playback(now);
    }

    pub(crate) fn timeline_preview(&self) -> Option<Duration> {
        self.timeline_drag.as_ref().map(|drag| drag.target)
    }

    fn seek(&mut self, target: Duration) {
        // Capture every view's selection before the projection is replaced: the slot
        // index is only meaningful against the projection it was read from.
        let before: Vec<(SessionViewId, Option<usize>)> = self
            .views
            .ids()
            .map(|id| (id, self.views.get(id).sel))
            .collect();
        self.playback
            .as_mut()
            .unwrap()
            .seek(target, &mut self.imported);
        self.playback_frame = None;
        self.sync_wall();
        // Preserve surviving identities. Only the manual selection can
        // fall back to a nearby slot. Pins wait for their exact identity.
        for (view_id, selected) in before {
            let slots = self.slots(self.views.get(view_id));
            let mut selection = self.views.get(view_id).sel;
            if selection.is_none() && slots > 0 {
                selection = selected.map(|i| i.min(slots - 1));
            }
            let (anchor_alive, saved_anchor_alive, saved_selected_alive) = {
                let view = self.views.get(view_id);
                (
                    view.wall_anchor
                        .as_ref()
                        .is_none_or(|(id, _)| self.slot_in_wall(id, view.in_context).is_some()),
                    view.other_wall
                        .as_ref()
                        .and_then(|saved| saved.anchor.as_ref())
                        .is_none_or(|(id, _)| self.slot_in_wall(id, !view.in_context).is_some()),
                    view.other_wall
                        .as_ref()
                        .and_then(|saved| saved.selected.as_ref())
                        .is_none_or(|id| self.slot_in_wall(id, !view.in_context).is_some()),
                )
            };
            let view = self.views.get_mut(view_id);
            view.sel = selection;
            if !anchor_alive {
                view.wall_anchor = None;
            }
            if let Some(mut saved) = view.other_wall.take() {
                if !saved_anchor_alive {
                    saved.anchor = None;
                    saved.scroll = 0;
                }
                if !saved_selected_alive {
                    saved.selected = None;
                }
                view.other_wall = Some(saved);
            }
            view.reveal_mapped = false;
            view.flow = Flow::default();
        }
        self.hits.blocks.clear();
        self.hits.file_links.clear();
        self.hits.text_areas.clear();
        for id in self.views.ids().collect::<Vec<_>>() {
            self.refresh_view_geometry(id);
        }
    }

    /// Rebuild one view's geometry at the width of the pane that displays it, then
    /// clamp its viewport. Views whose pane has not been drawn yet keep an empty
    /// geometry, so the next draw lays them out at their own width.
    fn refresh_view_geometry(&mut self, view_id: SessionViewId) {
        let body = self
            .view_ids
            .iter()
            .find(|(_, &id)| id == view_id)
            .and_then(|(&(pane, _), _)| {
                self.hits
                    .wall_bodies
                    .iter()
                    .find(|(owner, _)| *owner == pane)
                    .map(|(_, body)| *body)
            });
        let Some(body) = body.filter(|body| body.width > 0) else {
            self.views.get_mut(view_id).flow.width = 0;
            return;
        };
        self.refresh_layout(view_id, body.width);
        let view = self.views.get_mut(view_id);
        let window_h = view.wall_window_h(self.window_rows, body.height);
        view.clamp_scroll(window_h);
        if view.in_context {
            let left = view.left_column();
            view.left = left;
        }
        if self.context.rows.is_empty() {
            view.left = 0;
            view.context_panned = false;
        }
    }

    fn advance_playback(&mut self, now: Instant) -> bool {
        if self.timeline_drag.is_some() {
            return false;
        }
        if self
            .playback
            .as_mut()
            .is_some_and(|player| player.advance(now, &mut self.imported))
        {
            self.sync_wall();
            true
        } else {
            self.playback_frame.is_some_and(|deadline| now >= deadline)
                && self.playback.as_ref().is_some_and(Playback::playing)
        }
    }

    fn workspace(imported: Option<crate::session::Session>) -> Self {
        let session = Session {
            events: vec![],
            total_ms: 0,
        };
        let mut app = Self {
            session,
            imported,
            playback: None,
            managed: None,
            next_scan: Instant::now(),
            discovery_error: None,
            timeline_drag: None,
            ascii_playback: std::env::var_os("GEVH_ASCII").is_some()
                || std::env::var("TERM").is_ok_and(|term| term == "dumb"),
            live_id: None,
            reveal_rate: std::env::var("GEVH_REVEAL_CPS")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|n| *n > 0)
                .unwrap_or(60),
            playback_frame: None,
            wall_ids: Vec::new(),
            wall_groups: Vec::new(),
            context: Default::default(),
            views: Views::new(),
            view_ids: std::collections::HashMap::new(),
            session_focus: None,
            mode: Mode::Live,
            glyphs: Glyphs::Text,
            animate: true,
            clock_ms: 0,
            arrived: 0,
            // The wall is pane 0: same tree, same dividers, same drag-to-resize as everything else.
            session_tabs: std::collections::HashMap::new(),
            closed_tabs: std::collections::HashSet::new(),
            kinds: std::collections::HashMap::from([(0, pane::Kind::Wall)]),
            layout: crate::bsp::Layout::new(0),
            zoom: None,
            pending_shells: std::collections::HashMap::new(),
            missing_shells: std::collections::BTreeMap::new(),
            drag: None,
            context_drag: None,
            detail_scroll_drag: None,
            child_drag: None,
            shell_scroll_drag: None,
            details: Default::default(),
            answers: Default::default(),
            window_rows: 5,
            hits: HitRects::default(),
            selection: None,
            copy_selection: false,
            quit: false,
            confirm_quit: false,
            bottom_values: [0; 3],
            bottom_menu: None,
            layout_menu: None,
            layout_name: None,
            layout_presets: Vec::new(),
            settings_open: false,
            tab_menu: None,
            shell_menu: None,
            custom_shell: None,
            settings_page: SettingsPage::default(),
            theme: crate::appearance::Theme::default(),
            session_colors: crate::appearance::SessionColors::default(),
            brick_weight: crate::appearance::BrickWeight::default(),
            show_top_bar: true,
            show_bottom_bar: true,
            show_timeline: true,
            show_shortcut_hints: true,
            shortcuts: crate::shortcuts::Shortcuts::new(),
            last_tick: Instant::now(),
            system_metrics: crate::metrics::Metrics::default(),
            osc8: true,
            spinner_phase: 0,
            shells: BTreeMap::new(),
            next_shell_id: 0,
            prompt: PromptInput::default(),
            latest_question: None,
            session_started: false,
        };
        if app.imported.is_some() {
            app.sync_session_views();
            // A recording starts parked at the top until the user follows it.
            for id in app.views.ids().collect::<Vec<_>>() {
                app.views.get_mut(id).follow = false;
            }
            app.sync_wall();
        } else {
            app.sync_session_views();
            app.restart_session(app.mode);
        }
        app
    }

    pub fn restart_session(&mut self, mode: Mode) {
        if self.snapshot().is_some() {
            return;
        }
        self.clear_text_selection();
        self.mode = mode;
        self.session = match mode {
            Mode::Live => Session::generate_live(0x5EED),
            Mode::Stress => Session::generate_stress(5000),
        };
        self.clock_ms = match mode {
            Mode::Live => 0,
            Mode::Stress => self.session.total_ms,
        };
        self.session_started = mode == Mode::Stress;
        self.arrived = if self.session_started {
            self.session.events.len()
        } else {
            0
        };
        self.latest_question = None;
        self.details.clear();
        self.answers.clear();
        self.detail_scroll_drag = None;
        // A new clock invalidates every view's inspection position, not just one. A
        // live stream keeps following; there is no parked recording to preserve.
        for id in self.views.ids().collect::<Vec<_>>() {
            self.views.get_mut(id).reset_for_replacement(true);
        }
        self.last_tick = Instant::now();
    }

    pub fn events(&self) -> &[Event] {
        if self.snapshot().is_some() {
            return &[];
        }
        &self.session.events[..self.arrived]
    }

    /// Identity of slot `i` in the projection `view_id` is showing. The view's mode
    /// picks the slot domain; the ids themselves come from the shared projection.
    fn slot_id(&self, view_id: SessionViewId, i: usize) -> DetailId {
        let view = self.views.get(view_id);
        if view.in_context {
            let (_, row) = self.context.locate(i);
            if i == row.dot {
                DetailId::Imported(row.id.clone())
            } else {
                DetailId::Input {
                    round: row.id.clone(),
                    source: row.source(i),
                }
            }
        } else if open_snapshot(&self.imported, &self.playback).is_some() {
            DetailId::Imported(self.wall_ids[i].clone())
        } else {
            DetailId::Demo(self.session.events[i].id)
        }
    }

    /// Whether `id` still has a slot in the named mode's domain. Takes the mode
    /// explicitly so callers can ask about the mode a view is *not* showing.
    fn slot_in_wall(&self, id: &DetailId, context: bool) -> Option<usize> {
        match id {
            DetailId::Input { round, source } => self.context.slot(round, Some(*source)),
            DetailId::Imported(id) if context => self.context.slot(id, None),
            DetailId::Imported(id) => self.wall_ids.iter().position(|x| x == id),
            DetailId::Demo(_) => None,
        }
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

    /// Switch one view between Execution and Context and restore that mode's saved
    /// inspection position.
    ///
    /// Mode, brick size, slot count and geometry change in one step, so a renderer can
    /// never build tiles from one mode's geometry against the other mode's projection.
    pub(crate) fn toggle_wall_in(&mut self, view_id: SessionViewId) {
        let Some(s) = open_snapshot(&self.imported, &self.playback) else {
            return;
        };
        let mapped = {
            let view = self.views.get(view_id);
            view.sel.and_then(|slot| {
                if view.in_context {
                    let id = self.context.execution_id(s, slot)?;
                    self.wall_ids.iter().position(|v| v == id)
                } else {
                    let previous = view
                        .other_wall
                        .as_ref()
                        .and_then(|state| state.selected.as_ref());
                    let preferred = match previous {
                        Some(DetailId::Input { round, source }) => {
                            self.context.slot(round, Some(*source))
                        }
                        Some(DetailId::Imported(id)) => self.context.slot(id, None),
                        _ => None,
                    };
                    self.context
                        .matching_slot(s, self.wall_ids.get(slot)?, preferred)
                }
            })
        };
        self.remember_wall_anchor(view_id);
        let (selected, anchor, was_context) = {
            let view = self.views.get(view_id);
            (
                view.sel.map(|i| self.slot_id(view_id, i)),
                view.wall_anchor.clone(),
                view.in_context,
            )
        };
        // The destination mode decides which domain the saved selection resolves in.
        let restored = {
            let view = self.views.get(view_id);
            view.other_wall
                .as_ref()
                .and_then(|state| state.selected.as_ref())
                .and_then(|id| self.slot_in_wall(id, !was_context))
        };
        let saved = SavedWall {
            selected,
            anchor,
            scroll: self.views.get(view_id).scroll,
            follow: self.views.get(view_id).follow,
        };
        let had_previous = self.views.get(view_id).other_wall.is_some();
        let previous = self.views.get_mut(view_id).other_wall.replace(saved);
        self.context_drag = None;
        let state = previous.unwrap_or_default();
        let slots = if was_context {
            self.wall_ids.len()
        } else {
            self.context.count
        };
        let view = self.views.get_mut(view_id);
        view.in_context = !view.in_context;
        std::mem::swap(&mut view.size, &mut view.other_size);
        view.slots = slots;
        view.flow = Flow::default();
        view.reveal_mapped = mapped.is_some();
        view.sel = mapped.or_else(|| {
            if had_previous {
                restored
            } else {
                (slots > 0).then_some(0)
            }
        });
        view.wall_anchor = state.anchor;
        view.scroll = state.scroll;
        view.follow = state.follow;
        self.hits.blocks.clear();
    }

    // Reindex on snapshot installation, never on a static redraw.
    //
    // The projection is built once and every view is reindexed from it: the ids are
    // mode-independent, while each view keeps its own slot count, selection by
    // identity and geometry. A view inspecting an older part of the recording
    // therefore survives new evidence without losing its position.
    pub(crate) fn sync_wall(&mut self) {
        let ids: Vec<SessionViewId> = self.views.ids().collect();
        for &view_id in &ids {
            self.remember_wall_anchor(view_id);
        }
        let Some(s) = open_snapshot(&self.imported, &self.playback) else {
            return;
        };
        let before: Vec<(SessionViewId, bool, Option<DetailId>, bool)> = ids
            .iter()
            .map(|&view_id| {
                let view = self.views.get(view_id);
                (
                    view_id,
                    view.slots == 0,
                    view.sel
                        .filter(|&i| i < view.slots)
                        .map(|i| self.slot_id(view_id, i)),
                    view.in_context,
                )
            })
            .collect();
        let order = crate::execution::wall_order(s);
        let context = crate::context::Context::new(s);
        let lengths_changed = self
            .context
            .rows
            .iter()
            .map(|r| r.dot)
            .ne(context.rows.iter().map(|r| r.dot));
        // Count preceding boundaries in display order, including those above the viewport.
        // The dot closes its interval. This says nothing about the round's actual inputs.
        let mut group = 0;
        (self.wall_ids, self.wall_groups) = order
            .into_iter()
            .map(|activity| {
                let slot = (activity.id.clone(), group);
                group += usize::from(activity.round.is_some());
                slot
            })
            .unzip();
        self.live_id = s
            .execution()
            .max_by_key(|a| {
                // A message or tool and its model can share an observation.
                // Prefer the owner of the actual content on ties.
                (
                    crate::session::semantic::status(a)
                        == crate::session::semantic::Status::Running,
                    // Accounting can update the dot just milliseconds after a
                    // call or answer. Keep its content visible in Live.
                    a.records
                        .iter()
                        .rev()
                        .find(|r| r.event != "token_usage_record")
                        .or_else(|| a.records.first())
                        .map(|r| r.line),
                    a.round.is_none(),
                )
            })
            .map(|a| DetailId::Imported(a.id.clone()));
        self.context = context;
        let exec_slots = self.wall_ids.len();
        let context_slots = self.context.count;
        for (view_id, was_empty, selected, in_context) in before {
            let slots = if in_context {
                context_slots
            } else {
                exec_slots
            };
            let sel = selected
                .as_ref()
                .and_then(|id| self.slot_in_wall(id, in_context))
                .or_else(|| (was_empty && slots > 0).then_some(0));
            let reset = in_context && lengths_changed;
            {
                let view = self.views.get_mut(view_id);
                view.slots = slots;
                view.sel = sel;
                if reset {
                    view.flow = Flow::default();
                }
            }
            if !reset {
                self.restore_wall_anchor(view_id);
            }
        }
    }

    /// Keep the top visible identity across reflow while Follow is off.
    fn remember_wall_anchor(&mut self, view_id: SessionViewId) {
        enum Next {
            Keep,
            Set(Option<(DetailId, usize)>),
        }
        let next = {
            let view = self.views.get(view_id);
            if view.follow {
                Next::Set(None)
            } else if open_snapshot(&self.imported, &self.playback).is_some()
                && view
                    .wall_anchor
                    .as_ref()
                    .is_none_or(|(_, y)| *y != view.scroll)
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
            self.views.get_mut(view_id).wall_anchor = anchor;
        }
    }

    fn restore_wall_anchor(&mut self, view_id: SessionViewId) {
        let target = {
            let view = self.views.get(view_id);
            view.wall_anchor.as_ref().and_then(|(id, _)| {
                let slot = self.slot_in_wall(id, view.in_context)?;
                let block = view.flow.block(slot)?;
                Some((id.clone(), block.y))
            })
        };
        if let Some((id, y)) = target {
            let view = self.views.get_mut(view_id);
            view.scroll = y;
            view.wall_anchor = Some((id, y));
        }
    }

    // Detail indices refer to demo events or Execution activities, even when
    // following an input. An input's owner is its model, never a similar tile.
    //
    // An unpinned Detail reads the Session view input last reached, so two Details
    // show the wall the user was just working in instead of an ambiguous global
    // selection. Pinned and Live are unchanged.
    pub(crate) fn detail_event_index(&self, pane: crate::bsp::PaneId) -> Option<usize> {
        let view = self.views.get(self.default_view_id()?);
        if self
            .details
            .get(&pane)
            .is_none_or(|v| !v.live && v.pinned.is_none())
            && !view.in_context
        {
            return view.sel.filter(|&i| i < self.slots(view));
        }
        match self.detail_id(pane)? {
            DetailId::Demo(id) => self.events().iter().position(|e| e.id == id),
            DetailId::Imported(id) => self.wall_ids.iter().position(|x| *x == id),
            DetailId::Input { round, source } => {
                self.context.slot(&round, Some(source))?;
                self.wall_ids.iter().position(|x| *x == round)
            }
        }
    }

    fn detail_event(&self, pane: crate::bsp::PaneId) -> Option<&Event> {
        self.detail_event_index(pane)
            .and_then(|index| self.events().get(index))
    }

    fn detail_id(&self, pane: crate::bsp::PaneId) -> Option<DetailId> {
        if self.details.get(&pane).is_some_and(|v| v.live) {
            return self.live_id.clone();
        }
        if let Some(id) = self.details.get(&pane).and_then(|v| v.pinned.as_ref()) {
            return match id {
                DetailId::Demo(i) if !self.events().iter().any(|e| e.id == *i) => None,
                DetailId::Imported(i) if !self.wall_ids.contains(i) => None,
                _ => Some(id.clone()),
            };
        }
        let view = self.views.get(self.default_view_id()?);
        view.sel
            .filter(|&i| i < self.slots(view))
            .map(|i| self.slot_id(view.id(), i))
    }

    pub(crate) fn detail_input(
        &self,
        pane: crate::bsp::PaneId,
    ) -> Option<crate::context::Input<'_>> {
        let DetailId::Input { round, source } = self.detail_id(pane)? else {
            return None;
        };
        self.context
            .input(self.snapshot()?, self.context.slot(&round, Some(source))?)
    }

    pub(crate) fn prepare_detail(&mut self, pane: crate::bsp::PaneId) -> &mut DetailView {
        let mut event = self.detail_id(pane);
        if event.is_none() && self.playback.is_none() {
            // A pin whose event disappeared becomes a Follow view.
            if let Some(view) = self.details.get_mut(&pane) {
                view.pinned = None;
            }
            event = self.detail_id(pane);
        }
        let view = self.details.entry(pane).or_default();
        view.viewport.show(event);
        view
    }

    /// Sets the initial output offset for a headless Detail render.
    pub fn set_detail_scroll(&mut self, pane: crate::bsp::PaneId, scroll: u16) {
        self.prepare_detail(pane).viewport.scroll = scroll;
    }

    fn toggle_metadata(&mut self, pane: crate::bsp::PaneId) {
        let view = &mut self.prepare_detail(pane).viewport;
        view.metadata = !view.metadata;
        if view.metadata {
            view.content_scroll = view.scroll;
            view.scroll = 0;
        } else {
            view.scroll = view.content_scroll;
        }
        self.detail_scroll_drag = None;
    }

    fn open_imported_file(&mut self, pane: crate::bsp::PaneId) {
        let Some(index) = self.detail_event_index(pane) else {
            return;
        };
        let Some(path) = self.snapshot().and_then(|s| {
            if let Some(input) = self.detail_input(pane) {
                crate::execution::target(&s.semantic_input(input.model, input.item).content)
            } else {
                crate::execution::file(s, s.resolve(&self.wall_ids[index])?)
            }
        }) else {
            return;
        };
        // Keep imported filenames out of the Windows command interpreter.
        #[cfg(windows)]
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
        #[cfg(not(windows))]
        self.open_path(&crate::ui::file_url(&path.to_string_lossy()));
    }

    fn toggle_live(&mut self, pane: crate::bsp::PaneId) {
        let view = self.details.entry(pane).or_default();
        view.live = !view.live;
        view.pinned = None;
        self.prepare_detail(pane);
        self.detail_scroll_drag = None;
    }

    fn toggle_detail_pin(&mut self, pane: crate::bsp::PaneId) {
        let view = self.prepare_detail(pane);
        if view.viewport.event.is_none() && view.pinned.is_none() {
            return;
        }
        view.live = false;
        view.pinned = if view.pinned.is_some() {
            None
        } else {
            view.viewport.event.clone()
        };
        self.prepare_detail(pane);
        self.detail_scroll_drag = None;
    }

    pub(crate) fn answer_viewport(&mut self, pane: crate::bsp::PaneId) -> &mut TextViewport {
        let event = self.answer_event().map(|event| DetailId::Demo(event.id));
        let viewport = self.answers.entry(pane).or_default();
        viewport.show(event);
        viewport
    }

    pub fn answer_event(&self) -> Option<&Event> {
        let view = self.views.get(self.default_view_id()?);
        view.sel
            .and_then(|index| self.events().get(index))
            .and_then(|event| {
                if event.kind == data::Kind::Answer {
                    let parent = event.parent?;
                    self.events().iter().find(|request| request.id == parent)
                } else {
                    event.question.as_ref().map(|_| event)
                }
            })
            .or_else(|| {
                self.latest_question
                    .and_then(|index| self.events().get(index))
            })
    }

    fn submit_question(&mut self, prompt: String, question: Question) -> usize {
        self.session_started = true;
        self.last_tick = Instant::now();
        let index = self
            .session
            .submit_question(self.clock_ms, prompt, question);
        self.arrived = self
            .session
            .events
            .partition_point(|event| event.start_ms <= self.clock_ms);
        self.latest_question = Some(index);
        index
    }

    fn submit_prompt(&mut self) {
        let prompt = self.prompt.text.iter().collect::<String>();
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return;
        }
        self.prompt = PromptInput::default();
        let index = self.submit_question(
            prompt.to_owned(),
            Question {
                source: QuestionSource::User,
                answer: data::prototype_answer(),
            },
        );
        // Reveal the new question in a Session view the user can see: the receiving
        // pane's own when it shows one, else the view input last reached. A pane that
        // only keeps a hidden Session tab must not absorb the reveal.
        let shown = match self.kind() {
            pane::Kind::Wall | pane::Kind::SessionTab(_) => self.session_view(self.layout.focus()),
            _ => None,
        };
        if let Some(view) = shown.or_else(|| self.default_view_id()) {
            let view = self.views.get_mut(view);
            view.sel = Some(index);
            view.follow = true;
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
                .is_some_and(|w| w <= size.dims().0.into())
        {
            kind.emoji().to_string()
        } else {
            text.to_string()
        }
    }

    pub fn tile_glyph(&self, size: Size, ev: &Event) -> String {
        let st = ev.status_at(self.clock_ms);
        if st == Status::Failed
            || (st == Status::Running
                && !matches!(ev.kind, data::Kind::Context | data::Kind::Question))
        {
            return self
                .status_glyph(size, st, (self.clock_ms / 90) as usize)
                .into();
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
            let view = self.views.get(view_id);
            if view.flow.width == width
                && view.flow.glyphs == glyphs
                && view.flow.count == self.slots(view)
                && view.flow.size == view.size
            {
                return;
            }
        }
        self.remember_wall_anchor(view_id);
        let slots = self.slots(self.views.get(view_id));
        let mut flow = std::mem::take(&mut self.views.get_mut(view_id).flow);
        let view = self.views.get(view_id);
        if view.in_context {
            flow.recompute_rows(
                slots,
                width,
                view.size,
                glyphs,
                Some(self.context.margin(width, view.size.dims().0)),
                self.context.rows.iter().map(|r| r.dot + 1 - r.start),
            );
        } else {
            flow.recompute(slots, width, view.size, glyphs);
        }
        self.views.get_mut(view_id).flow = flow;
        self.restore_wall_anchor(view_id);
    }

    /// Simulated time advance. Returns true when the visible state changed.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.last_tick).as_millis() as u64;
        self.last_tick += Duration::from_millis(elapsed_ms);
        let term_changed = self.pump_shells() | self.poll_managed();
        self.advance_playback(now) || self.advance_session(elapsed_ms) || term_changed
    }

    fn advance_session(&mut self, elapsed_ms: u64) -> bool {
        if !self.session_started || elapsed_ms == 0 || self.clock_ms == self.session.total_ms {
            return false;
        }
        let target = (self.clock_ms + elapsed_ms).min(self.session.total_ms);
        let before_arrived = self.arrived;
        let detail_end = self.next_detail_completion();
        let detail_finished = detail_end.is_some_and(|end| end <= target);
        let previous_clock = self.clock_ms;
        self.clock_ms = target.min(self.session.total_ms);
        while self.arrived < self.session.events.len()
            && self.session.events[self.arrived].start_ms <= self.clock_ms
        {
            self.arrived += 1;
        }
        // Avoid animation-driven redraws while typing in a shell.
        let quiet = self.kind_is_shell();
        let phase = self.spinner_phase_at(self.clock_ms);
        let phase_changed =
            !quiet && self.animate && self.any_running() && phase != self.spinner_phase;
        self.spinner_phase = phase;
        let detail_changed =
            !quiet && detail_end.is_some() && previous_clock / 100 != self.clock_ms / 100;
        self.arrived != before_arrived || phase_changed || detail_changed || detail_finished
    }

    /// The spinner glyph only changes every 90 ms; comparing the phase rather than the clock means
    /// a tick that does not cross a frame boundary is not a reason to redraw.
    fn spinner_phase_at(&self, clock: u64) -> u64 {
        clock / 90
    }

    /// How long the loop may block: `None` = indefinitely (no timers, no redraws).
    pub fn next_wakeup(&self) -> Option<Duration> {
        if self.managed.as_ref().is_some_and(|m| m.reader.is_some()) {
            return Some(Duration::from_millis(50));
        }
        if self.timeline_drag.is_some() {
            return None;
        }
        if let Some(player) = &self.playback {
            let now = Instant::now();
            let next = player.wakeup(now)?;
            return Some(self.playback_frame.map_or(next, |deadline| {
                next.min(deadline.saturating_duration_since(now))
            }));
        }
        if !self.session_started {
            return None;
        }
        let mut next = [
            self.session
                .events
                .get(self.arrived)
                .map(|event| event.start_ms),
            self.next_detail_completion().map(|end| {
                if self.kind_is_shell() {
                    end
                } else {
                    end.min(self.clock_ms + 100 - self.clock_ms % 100)
                }
            }),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|at| Duration::from_millis(at.saturating_sub(self.clock_ms).max(1)));
        // spinner: only while something is running and motion is allowed, and never while a real
        // shell has focus (see `tick`).
        if self.animate && self.any_running() && !self.kind_is_shell() {
            let to_next_frame = 90 - (self.clock_ms % 90);
            let d = Duration::from_millis(to_next_frame.max(1));
            next = Some(next.map_or(d, |n| n.min(d)));
        }
        next
    }

    fn next_detail_completion(&self) -> Option<u64> {
        self.kinds
            .iter()
            .filter(|(_, kind)| **kind == pane::Kind::Detail)
            .filter_map(|(&pane, _)| self.detail_event(pane))
            .filter(|event| event.status_at(self.clock_ms) == Status::Running)
            .map(Event::end_ms)
            .min()
    }

    /// The "current" node: the newest event that is still running. This is the only block that
    /// gets a border, so the board always has exactly one live position to look at.
    pub fn current_running(&self) -> Option<usize> {
        self.events()
            .iter()
            .enumerate()
            .rev()
            .find(|(_, e)| e.status_at(self.clock_ms) == Status::Running)
            .map(|(i, _)| i)
    }

    pub fn pump_shells(&mut self) -> bool {
        let mut changed = false;
        for tab in self.shells.values_mut() {
            changed |= tab.pump();
        }
        changed
    }

    pub fn any_running(&self) -> bool {
        self.events()
            .iter()
            .rev()
            .take(64)
            .any(|e| e.status_at(self.clock_ms) == Status::Running)
    }

    // ---- input ----

    pub fn layout_preferences(&self) -> String {
        let mut output = self.current_layout_preferences();
        for (name, saved) in &self.layout_presets {
            output.push_str(&format!("\n[preset {name}]\n{saved}"));
        }
        output
    }

    /// The persisted layout: the tree and focus, then one line per pane.
    ///
    /// A pane line carries its whole tab strip, so duplicate tabs, terminals and the active tab all
    /// survive a relaunch. Fields 2-4 keep the original meaning (active tab, extra Session tabs,
    /// closed default tabs) so older files still read exactly as they did; fields 5-6 add the strip
    /// and the active position, which the older three cannot express once a pane owns terminals.
    fn current_layout_preferences(&self) -> String {
        use std::fmt::Write;

        let mut output = self.layout.preferences();
        output.push('\n');
        for pane in self.layout.panes(ratatui::layout::Rect::default()) {
            let id = pane.id;
            let slots = self.pane_tab_slots(id);
            let index = self.active_tab_index(id, &slots);
            let extra = slots
                .iter()
                .filter_map(|slot| match slot {
                    TabSlot::Named(pane::Kind::SessionTab(tab)) => Some(tab.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(",");
            let hidden = [
                pane::Kind::Wall,
                pane::Kind::Detail,
                pane::Kind::Answer,
                pane::Kind::System,
            ]
            .into_iter()
            .filter(|&kind| self.closed_tabs.contains(&(id, kind)))
            .filter_map(pane::Kind::config_name)
            .filter(|name| name != &slots[index].active_name())
            .collect::<Vec<_>>()
            .join(",");
            let tabs = slots
                .iter()
                .map(|slot| slot.token())
                .collect::<Vec<_>>()
                .join(",");
            let active = slots[index].active_name();
            writeln!(output, "{id}|{active}|{extra}|{hidden}|{tabs}|{index}").unwrap();
        }
        output
    }

    /// Every tab a pane should remember, in strip order.
    ///
    /// This is the open set, not the drawn set: a read-only import cannot display Answer or System,
    /// but the pane still remembers them so the same file restores its demo tabs again.
    fn pane_tab_slots(&self, id: crate::bsp::PaneId) -> Vec<TabSlot> {
        use pane::Kind;

        // Only owned terminals belong to this pane's saved strip: a detached shell is a runtime
        // attachment, and inventing a private copy of it on the next launch would be wrong.
        let open = |kind: Kind| match kind {
            Kind::Shell(shell) => self.shells.get(&shell).is_some_and(|tab| {
                tab.owner == Some(id) && !self.closed_tabs.contains(&(id, kind))
            }),
            kind => !self.closed_tabs.contains(&(id, kind)),
        };
        let mut slots: Vec<TabSlot> = [Kind::Wall]
            .into_iter()
            .chain(
                self.extra_session_tabs(id)
                    .iter()
                    .copied()
                    .map(Kind::SessionTab),
            )
            .chain([Kind::Detail, Kind::Answer, Kind::System])
            .chain(self.terminal_ids().into_iter().map(Kind::Shell))
            .filter(|&kind| open(kind))
            .map(|kind| match kind {
                Kind::Shell(shell) => TabSlot::Terminal(self.terminal_shell(shell)),
                kind => TabSlot::of(kind),
            })
            .collect();
        if slots.is_empty() {
            // A pane always shows something, so the line has to name a tab even in a degenerate
            // state where every default is closed.
            let fallback = self.configured_kind(id);
            let fallback = match fallback.config_name() {
                Some(_) => fallback,
                None => Kind::Detail,
            };
            slots.push(TabSlot::of(fallback));
        }
        slots
    }

    /// Where the pane's configured tab sits in its strip.
    ///
    /// Terminals share one token, so the shell identity decides which of them was active; without
    /// that, a pane whose second terminal is active would come back on its first.
    fn active_tab_index(&self, id: crate::bsp::PaneId, slots: &[TabSlot]) -> usize {
        let terminals = self.pane_terminals(id);
        let first_terminal = slots
            .iter()
            .position(|slot| matches!(slot, TabSlot::Terminal(_)))
            .unwrap_or(slots.len());
        let index = match self.configured_kind(id) {
            pane::Kind::Shell(shell) => terminals
                .iter()
                .position(|&terminal| terminal == shell)
                .map(|position| first_terminal + position),
            kind => slots.iter().position(|slot| *slot == TabSlot::Named(kind)),
        };
        index.unwrap_or(0).min(slots.len() - 1)
    }

    /// Restores a saved layout. `None` means the whole file was rejected and nothing changed.
    pub fn restore_layout(&mut self, saved: &str) -> Option<()> {
        let normalized = saved.replace("\r\n", "\n");
        let saved = normalized.as_str();
        let mut sections = saved.split("\n[preset ");
        let saved = sections.next()?;
        let mut presets = Vec::new();
        for section in sections {
            let (name, body) = section.split_once("]\n")?;
            if name.trim().is_empty() || name.contains(['[', ']', '\r', '\n']) {
                return None;
            }
            let mut validation =
                App::workspace(self.snapshot().map(|_| crate::session::Session::default()));
            validation.restore_layout(body)?;
            if presets.iter().any(|(existing, _)| existing == name) {
                return None;
            }
            presets.push((name.to_owned(), body.to_owned()));
        }
        let (tree, tabs) = saved
            .split_once("\n\n")
            .or_else(|| saved.split_once("\r\n\r\n"))?;
        let layout = crate::bsp::Layout::from_preferences(tree)?;
        let panes = layout.panes(ratatui::layout::Rect::default());
        let mut kinds = std::collections::HashMap::new();
        let mut session_tabs = std::collections::HashMap::new();
        let mut closed_tabs = std::collections::HashSet::new();
        let mut pending_shells = std::collections::HashMap::new();
        for line in tabs.lines() {
            let fields: Vec<&str> = line.split('|').collect();
            // Four fields is the original format; six adds the tab strip and its active position.
            if !matches!(fields.len(), 4 | 6) {
                return None;
            }
            let id: crate::bsp::PaneId = fields[0].parse().ok()?;
            if !panes.iter().any(|pane| pane.id == id) {
                return None;
            }
            let parsed = parse_pane_tabs(&fields)?;
            if kinds.insert(id, parsed.active).is_some() {
                return None;
            }
            for kind in parsed.closed {
                closed_tabs.insert((id, kind));
            }
            if !parsed.pending.shells.is_empty() {
                pending_shells.insert(id, parsed.pending);
            }
            session_tabs.insert(id, parsed.session);
        }
        if kinds.len() != panes.len() {
            return None;
        }
        self.replace_layout(layout);
        self.kinds = kinds;
        self.session_tabs = session_tabs;
        self.closed_tabs = closed_tabs;
        self.pending_shells = pending_shells;
        self.layout_presets = presets;
        // Restored Session tabs get fresh views; a mode is not part of a layout file.
        self.sync_session_views();
        Some(())
    }

    fn replace_layout(&mut self, layout: crate::bsp::Layout) {
        // A replacement creates new panes, even when their numeric IDs match the old ones.
        // Shared shells remain available through the new tab lists.
        self.layout = layout;
        self.kinds.clear();
        self.session_tabs.clear();
        self.closed_tabs.clear();
        self.details.clear();
        self.answers.clear();
        self.shells.retain(|_, shell| shell.owner.is_none());
        // Session views belong to the replaced layout's tabs, so none of them outlives it.
        for id in self.views.ids().collect::<Vec<_>>() {
            self.views.remove(id);
        }
        self.view_ids.clear();
        self.session_focus = None;
        // A failed tab belongs to the layout that asked for it.
        self.missing_shells.clear();
        self.invalidate_pane_geometry();
    }

    pub fn layout_labels(&self) -> Vec<String> {
        ["Single", "Columns", "Rows", "Workspace"]
            .into_iter()
            .map(str::to_owned)
            .chain(self.layout_presets.iter().map(|(name, _)| name.clone()))
            .chain(std::iter::once("Save current as…".to_owned()))
            .collect()
    }

    fn choose_layout(&mut self, index: usize) {
        self.layout_menu = None;
        if index == 4 + self.layout_presets.len() {
            self.layout_name = Some(CustomShell::default());
            return;
        }
        if index >= 4 {
            if let Some((_, saved)) = self.layout_presets.get(index - 4) {
                let saved = saved.clone();
                let presets = self.layout_presets.clone();
                if self.restore_layout(&saved).is_some() {
                    self.layout_presets = presets;
                    // A preset remembers its terminals too; they come back as fresh shells.
                    self.open_restored_terminals();
                }
            }
        } else {
            self.replace_layout(crate::bsp::Layout::new(0));
            self.kinds.insert(0, pane::Kind::Wall);
            match index {
                1 | 2 => {
                    let dir = if index == 1 {
                        crate::bsp::Dir::Horizontal
                    } else {
                        crate::bsp::Dir::Vertical
                    };
                    if let Some(id) = self.layout.split(0, dir, 0.5) {
                        self.set_kind_in(id, pane::Kind::Detail);
                    }
                    self.layout.set_focus(0);
                }
                3 => self.open_prompt_workspace(),
                _ => {}
            }
        }
        self.sync_session_views();
    }

    pub fn appearance_preferences(&self) -> String {
        let colors = &self.session_colors;
        // Brick sizes are saved for the workspace, so they come from the view the user
        // was last working in; restoring them seeds every view.
        let (execution, context) = match self.default_view_id() {
            Some(id) => {
                let view = self.views.get(id);
                if view.in_context {
                    (view.other_size, view.size)
                } else {
                    (view.size, view.other_size)
                }
            }
            None => (Size::default(), Size::default()),
        };
        format!(
            "top={}\nbottom={}\ntimeline={}\nhints={}\ntheme={}\nweight={}\nbackground={}\ninput={}\noutput={}\nrequest={}\nanswer={}\nselection={}\nexecution_size={}\ncontext_size={}\ncolor_profile={:?}\nduration_thresholds_ms={:?}\n",
            self.show_top_bar, self.show_bottom_bar, self.show_timeline, self.show_shortcut_hints,
            self.theme.label(), self.brick_weight.label(), colors.background.label(),
            colors.input.label(), colors.output.label(), colors.request.label(),
            colors.answer.label(), colors.selection.label(), execution.label(), context.label(), colors.profile, colors.thresholds.0,
        )
    }

    pub fn restore_appearance(&mut self, saved: &str) {
        use crate::appearance::{BrickWeight, ColorChoice, Theme};

        let colors = &mut self.session_colors;
        for (key, value) in saved.lines().filter_map(|line| line.split_once('=')) {
            let (choice, palette) = match key.trim() {
                "color_profile" => {
                    colors.profile = match value.trim() {
                        "Duration" => crate::appearance::ColorProfile::Duration,
                        _ => crate::appearance::ColorProfile::Rounds,
                    };
                    continue;
                }
                "duration_thresholds_ms" => {
                    colors.thresholds =
                        crate::appearance::Thresholds::parse(value).unwrap_or_default();
                    continue;
                }
                "execution_size" | "context_size" => {
                    if let Some(size) = Size::ALL.into_iter().find(|s| s.label() == value) {
                        // A saved size seeds every view: appearance is workspace-wide.
                        for id in self.views.ids().collect::<Vec<_>>() {
                            let view = self.views.get_mut(id);
                            if view.in_context == (key == "context_size") {
                                view.size = size;
                            } else {
                                view.other_size = size;
                            }
                        }
                    }
                    continue;
                }
                "top" => {
                    self.show_top_bar = value.parse().unwrap_or(self.show_top_bar);
                    continue;
                }
                "bottom" => {
                    self.show_bottom_bar = value.parse().unwrap_or(self.show_bottom_bar);
                    continue;
                }
                "timeline" => {
                    self.show_timeline = value.parse().unwrap_or(self.show_timeline);
                    continue;
                }
                "hints" => {
                    self.show_shortcut_hints = value.parse().unwrap_or(self.show_shortcut_hints);
                    continue;
                }
                "theme" => {
                    if let Some(theme) = [Theme::Slate, Theme::Ocean, Theme::Forest, Theme::Plum]
                        .into_iter()
                        .find(|theme| theme.label() == value)
                    {
                        self.theme = theme;
                    }
                    continue;
                }
                "weight" => {
                    if let Some(weight) =
                        [BrickWeight::Auto, BrickWeight::Regular, BrickWeight::Bold]
                            .into_iter()
                            .find(|weight| weight.label() == value)
                    {
                        self.brick_weight = weight;
                    }
                    continue;
                }
                "background" => (&mut colors.background, ColorChoice::BACKGROUNDS),
                "input" => (&mut colors.input, ColorChoice::BRICKS),
                "output" => (&mut colors.output, ColorChoice::BRICKS),
                "request" => (&mut colors.request, ColorChoice::BRICKS),
                "answer" => (&mut colors.answer, ColorChoice::BRICKS),
                "selection" => (&mut colors.selection, ColorChoice::HIGHLIGHTS),
                _ => continue,
            };
            if let Some(preset) = palette.iter().find(|preset| preset.label() == value) {
                *choice = *preset;
            }
        }
    }

    fn handle_settings_key(&mut self, key: KeyEvent) {
        use crate::appearance::ColorChoice;
        use SettingsPage::*;

        if self.settings_page == Shortcuts && (self.shortcuts.searching || self.shortcuts.capturing)
        {
            self.settings_open = self.shortcuts.edit(key);
            return;
        }
        match (key.code, key.modifiers) {
            (KeyCode::Tab, KeyModifiers::NONE) => {
                self.settings_page = self.settings_page.adjacent(false);
                return;
            }
            (KeyCode::BackTab | KeyCode::Tab, KeyModifiers::SHIFT)
            | (KeyCode::BackTab, KeyModifiers::NONE) => {
                self.settings_page = self.settings_page.adjacent(true);
                return;
            }
            _ => {}
        }
        if self.settings_page == Shortcuts {
            self.settings_open = self.shortcuts.edit(key);
            return;
        }
        if !key.modifiers.is_empty() {
            return;
        }
        match (self.settings_page, key.code) {
            (_, KeyCode::Esc) => self.settings_open = false,
            (Display, KeyCode::Char('1')) => self.show_top_bar = !self.show_top_bar,
            (Display, KeyCode::Char('2')) => self.show_bottom_bar = !self.show_bottom_bar,
            (Display, KeyCode::Char('3')) => self.show_shortcut_hints = !self.show_shortcut_hints,
            (Display, KeyCode::Char('4')) => self.show_timeline = !self.show_timeline,
            (Theme, KeyCode::Char('1')) => self.theme = self.theme.next(),
            (Session, KeyCode::Char('1')) => {
                self.session_colors.input = self.session_colors.input.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('3')) => {
                self.session_colors.output = self.session_colors.output.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('4')) => {
                self.session_colors.background = self
                    .session_colors
                    .background
                    .next(ColorChoice::BACKGROUNDS)
            }
            (Session, KeyCode::Char('5')) => {
                self.session_colors.request = self.session_colors.request.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('6')) => {
                self.session_colors.answer = self.session_colors.answer.next(ColorChoice::BRICKS)
            }
            (Session, KeyCode::Char('7')) => {
                self.session_colors.selection =
                    self.session_colors.selection.next(ColorChoice::HIGHLIGHTS)
            }
            (Session, KeyCode::Char('8')) => {
                use crate::appearance::ColorProfile::*;
                self.session_colors.profile = match self.session_colors.profile {
                    Rounds => Duration,
                    Duration => Rounds,
                };
            }
            (Session, KeyCode::Char('2')) => self.brick_weight = self.brick_weight.next(),
            _ => {}
        }
    }

    pub(crate) fn tab_types(&self) -> &'static [(&'static str, Option<pane::Kind>)] {
        if self.snapshot().is_some() {
            &[TAB_TYPES[0], TAB_TYPES[1], TAB_TYPES[4]]
        } else {
            &TAB_TYPES
        }
    }

    fn choose_tab_type(&mut self, index: usize) {
        if let (Some((id, _)), Some((_, kind))) =
            (self.tab_menu.take(), self.tab_types().get(index))
        {
            self.layout.set_focus(id);
            if let Some(kind) = kind {
                self.set_kind_in(id, *kind);
            } else {
                self.open_shell();
            }
        }
    }

    fn open_shell_menu(&mut self) {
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
        if let Some((id, _)) = self.tab_menu.take() {
            self.shell_menu = None;
            self.layout.set_focus(id);
            self.open_shell_with(&path);
        }
    }

    fn submit_custom_shell(&mut self, text: &str) -> std::io::Result<()> {
        let text = text.trim();
        let text = text
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .unwrap_or(text);
        if text.is_empty() {
            return Err(std::io::Error::other("Enter an executable path."));
        }
        let path = std::path::absolute(text)?;
        if !path.metadata()?.is_file() {
            return Err(std::io::Error::other("Choose an executable file."));
        }
        if let Some((id, _)) = self.tab_menu {
            self.layout.set_focus(id);
        }
        self.try_open_shell(&path)?;
        self.tab_menu = None;
        Ok(())
    }

    pub fn clear_text_selection(&mut self) {
        self.selection = None;
        self.copy_selection = false;
    }

    /// Clipboard I/O follows the next draw so it uses the revalidated visible range.
    pub fn take_selection_copy(&mut self) -> Option<&str> {
        if std::mem::take(&mut self.copy_selection) {
            return self.selection.as_ref()?.text();
        }
        None
    }

    pub fn handle_key(&mut self, key: KeyEvent, viewport_h: u16) {
        let had_selection = self
            .selection
            .as_ref()
            .is_some_and(crate::selection::Selection::is_active);
        let copy_chord = key.modifiers == KeyModifiers::CONTROL
            || (key.modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT)
                && !self.shortcuts.is_bound(key));
        if had_selection
            && matches!(key.code, KeyCode::Char('c' | 'C'))
            && copy_chord
            && self.selection.as_ref().and_then(|s| s.text()).is_some()
        {
            self.copy_selection = true;
            return;
        }
        self.clear_text_selection();
        if had_selection
            && !self.kind_is_shell()
            && key.code == KeyCode::Esc
            && key.modifiers.is_empty()
        {
            return;
        }

        if let Some((field, selected)) = self.bottom_menu {
            match key.code {
                KeyCode::Esc => self.bottom_menu = None,
                KeyCode::Up => self.bottom_menu = Some((field, selected.saturating_sub(1))),
                KeyCode::Down => {
                    self.bottom_menu = Some((
                        field,
                        (selected + 1).min(self.bottom_options(field).len() - 1),
                    ));
                }
                KeyCode::Enter => {
                    if self.snapshot().is_none() {
                        self.bottom_values[field as usize] = selected;
                    }
                    self.bottom_menu = None;
                }
                _ => {}
            }
            return;
        }

        use crate::shortcuts::Scope;

        if let Some(mut prompt) = self.custom_shell.take() {
            match key.code {
                KeyCode::Esc => self.tab_menu = None,
                KeyCode::Enter => {
                    let text = prompt.input.text.iter().collect::<String>();
                    if let Err(error) = self.submit_custom_shell(&text) {
                        prompt.error = Some(error.to_string());
                        self.custom_shell = Some(prompt);
                    }
                }
                _ => {
                    prompt.input.edit(key);
                    self.custom_shell = Some(prompt);
                }
            }
            return;
        }

        if self.confirm_quit {
            match (key.code, key.modifiers) {
                (KeyCode::Enter | KeyCode::Char('y'), KeyModifiers::NONE) => {
                    self.confirm_quit = false;
                    self.quit = true;
                }
                (KeyCode::Char('n') | KeyCode::Esc, KeyModifiers::NONE) => {
                    self.confirm_quit = false;
                }
                _ => {}
            }
            return;
        }
        // Physical interrupt and Escape belong to the focused terminal even
        // before discovery or after a recording ends. Modal controls win.
        if self.kind_is_shell()
            && self.layout_menu.is_none()
            && !self.settings_open
            && self.layout_name.is_none()
            && self.tab_menu.is_none()
            && matches!(
                (key.code, key.modifiers),
                (KeyCode::Char('c' | 'C'), KeyModifiers::CONTROL)
                    | (KeyCode::Esc, KeyModifiers::NONE)
            )
        {
            self.send_terminal_key(key);
            return;
        }
        if self
            .shortcuts
            .resolve(key, Scope::Global)
            .is_some_and(|binding| binding.code == KeyCode::Char('c'))
        {
            self.confirm_quit = true;
            return;
        }

        if let Some(mut prompt) = self.layout_name.take() {
            match key.code {
                KeyCode::Esc => return,
                KeyCode::Enter => {
                    let name: String = prompt.input.text.iter().collect();
                    let name = name.trim();
                    if name.is_empty() || name.contains(['[', ']', '\r', '\n']) {
                        prompt.error = Some("Enter a name without [ or ].".into());
                    } else {
                        let saved = self.current_layout_preferences();
                        if let Some((_, body)) = self
                            .layout_presets
                            .iter_mut()
                            .find(|(label, _)| label == name)
                        {
                            *body = saved;
                        } else {
                            self.layout_presets.push((name.to_owned(), saved));
                        }
                        return;
                    }
                }
                _ => prompt.input.edit(key),
            }
            self.layout_name = Some(prompt);
            return;
        }
        if let Some(selected) = self.layout_menu {
            match key.code {
                KeyCode::Esc => self.layout_menu = None,
                KeyCode::Up => self.layout_menu = Some(selected.saturating_sub(1)),
                KeyCode::Down => {
                    self.layout_menu = Some((selected + 1).min(self.layout_labels().len() - 1))
                }
                KeyCode::Enter => self.choose_layout(selected),
                _ => {}
            }
            return;
        }
        if self.settings_open {
            self.handle_settings_key(key);
            return;
        }
        if self.tab_menu.is_some() {
            if let Some(menu) = &mut self.shell_menu {
                match key.code {
                    KeyCode::Esc | KeyCode::Left => self.shell_menu = None,
                    KeyCode::Up => menu.selected = menu.selected.saturating_sub(1),
                    KeyCode::Down => {
                        menu.selected = (menu.selected + 1).min(menu.choices.len());
                    }
                    KeyCode::Enter => {
                        let index = menu.selected;
                        self.choose_shell(index);
                    }
                    _ => {}
                }
                return;
            }
            match key.code {
                KeyCode::Esc => self.tab_menu = None,
                KeyCode::Right => self.open_shell_menu(),
                KeyCode::Char(number @ '1'..='5') if key.modifiers.is_empty() => {
                    self.choose_tab_type((number as u8 - b'1') as usize);
                }
                _ => {}
            }
            return;
        }
        if self.shortcuts.resolve(key, Scope::Settings).is_some() {
            self.settings_open = true;
            self.context_drag = None;
            self.drag = None;
            self.detail_scroll_drag = None;
            self.shell_scroll_drag = None;
            return;
        }

        let global = self
            .shortcuts
            .resolve(key, Scope::Global)
            .unwrap_or_else(|| KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
        let ctrl = global.modifiers.contains(KeyModifiers::CONTROL);
        let alt = global.modifiers.contains(KeyModifiers::ALT);

        if ctrl && alt {
            use crate::bsp::Direction;
            let direction = match global.code {
                KeyCode::Left => Direction::Left,
                KeyCode::Right => Direction::Right,
                KeyCode::Up => Direction::Up,
                KeyCode::Down => Direction::Down,
                _ => unreachable!("only pane navigation uses Ctrl+Alt"),
            };
            if let Some(id) =
                crate::bsp::neighbor(&self.hits.pane_rects, self.layout.focus(), direction)
            {
                self.layout.set_focus(id);
            }
            return;
        }

        if global.code == KeyCode::Esc {
            self.context_drag = None;
            self.drag = None;
            self.detail_scroll_drag = None;
            self.shell_scroll_drag = None;
            if !matches!(self.kind(), pane::Kind::Wall | pane::Kind::SessionTab(_)) {
                if let Some(id) = self
                    .kinds
                    .iter()
                    .filter_map(|(&id, kind)| {
                        matches!(kind, pane::Kind::Wall | pane::Kind::SessionTab(_)).then_some(id)
                    })
                    .min()
                {
                    self.layout.set_focus(id);
                } else {
                    self.set_kind(pane::Kind::Wall);
                }
            }
            return;
        }

        // Close the tab in the pane marked focused, even if the pointer has drifted away.
        if global.code == KeyCode::Char('w') && alt {
            self.close_focused_tab();
            return;
        }

        match global.code {
            KeyCode::Char('r') if ctrl => {
                self.open_shell();
                return;
            }
            KeyCode::Char('w') if ctrl => {
                self.close_focused_pane();
                return;
            }
            // Splits. Ctrl-V and Ctrl-- were a mistake: same direction as Vim's `:vsplit` but the
            // opposite of tmux's ctrl+b %, Ctrl-- needs three keys (ctrl+shift+-) on most layouts,
            // and Windows Terminal maps ctrl+v to paste — a paste needs an explicit confirmation
            // dialog, so Ctrl-V arrives late or not at all. Alt is a single modifier that no shell
            // steals, and j/k/l/h mirror the vim directions that people already know.
            KeyCode::Char('l') if alt => {
                self.split_focused(crate::bsp::Dir::Horizontal);
                return;
            }
            KeyCode::Char('j') if alt => {
                self.split_focused(crate::bsp::Dir::Vertical);
                return;
            }
            KeyCode::Char('z') if alt => {
                self.toggle_zoom();
                return;
            }
            KeyCode::Char('g') if ctrl => {
                self.set_kind(pane::Kind::Wall);
                return;
            }
            KeyCode::Char('d') if ctrl => {
                self.set_kind(pane::Kind::Detail);
                return;
            }
            KeyCode::Right if ctrl => {
                self.next_tab();
                return;
            }
            KeyCode::Left if ctrl => {
                self.prev_tab();
                return;
            }
            KeyCode::Up if alt => {
                self.nudge_focused(-1);
                return;
            }
            KeyCode::Down if alt => {
                self.nudge_focused(1);
                return;
            }
            _ => {}
        }

        if self.kind_is_shell() {
            self.send_terminal_key(key);
            return;
        }
        if self.kind() == pane::Kind::System {
            if self.snapshot().is_some() {
                return;
            }
            match self.shortcuts.resolve(key, Scope::Prompt) {
                Some(binding) if binding.code == KeyCode::Enter => self.submit_prompt(),
                Some(binding) => self.prompt.edit(binding),
                None if matches!(key.code, KeyCode::Char(_)) => self.prompt.edit(key),
                None => {}
            }
            return;
        }
        let Some(key) = self.shortcuts.resolve(key, Scope::Local) else {
            return;
        };
        let pane = self.layout.focus();
        // Every local Session action is applied to the view of the pane receiving the key.
        // A pane that shows no Session tab has no view to act on; the arms below keep the
        // kinds that do not need one (Detail's pin and scroll, Answer's scroll).
        let view = self.session_view(pane);
        if matches!(self.kind(), pane::Kind::Wall | pane::Kind::SessionTab(_)) {
            if let Some(view) = view {
                self.note_session_input(view);
            }
        }
        if key.modifiers == KeyModifiers::SHIFT
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
        {
            if let Some(view) = view.filter(|&view| {
                self.views.get(view).in_context
                    && matches!(self.kind(), pane::Kind::Wall | pane::Kind::SessionTab(_))
            }) {
                self.session_input_geometry(view, pane, viewport_h);
                self.pan_horizontal(view, key.code == KeyCode::Right);
            }
            return;
        }
        match self.kind() {
            pane::Kind::Detail => {
                if self.snapshot().is_some() && key.code == KeyCode::Enter {
                    self.toggle_metadata(pane);
                    return;
                }
                if self.snapshot().is_some() && key.code == KeyCode::Char('o') {
                    self.open_imported_file(pane);
                    return;
                }
                if key.code == KeyCode::Char('p') {
                    self.toggle_detail_pin(pane);
                    return;
                }
                if self
                    .prepare_detail(pane)
                    .viewport
                    .handle_scroll_key(key.code)
                {
                    return;
                }
            }
            pane::Kind::Answer if self.answer_viewport(pane).handle_scroll_key(key.code) => return,
            _ => {}
        }
        let viewport_h = match view {
            Some(view) => self.session_input_geometry(view, pane, viewport_h),
            None => viewport_h,
        };
        if matches!(
            key.code,
            KeyCode::Home | KeyCode::End | KeyCode::PageDown | KeyCode::PageUp
        ) {
            if let Some(view) = view {
                self.views.get_mut(view).reveal_mapped = false;
            }
        }

        match key.code {
            KeyCode::Enter => {
                // Show the detail of whatever is selected in *this* pane.
                if view.is_some_and(|view| self.views.get(view).sel.is_some()) {
                    self.set_kind(pane::Kind::Detail);
                }
            }
            KeyCode::Char('o') => {
                let event = if self.kind() == pane::Kind::Detail {
                    self.detail_event(pane)
                } else {
                    let selected = view.and_then(|view| self.views.get(view).sel);
                    selected.and_then(|i| self.events().get(i))
                };
                if let Some(ev) = event {
                    if let Some(f) = ev.file.clone() {
                        self.open_path(&f.display().to_string());
                    }
                }
            }
            KeyCode::Char('a') if self.snapshot().is_none() => {
                self.animate = !self.animate;
                self.last_tick = Instant::now();
            }
            KeyCode::Char('e') => {
                self.glyphs = match self.glyphs {
                    Glyphs::Text => Glyphs::Emoji,
                    Glyphs::Emoji => Glyphs::Text,
                };
            }
            KeyCode::Char('t') => {
                if let Some(view) = view {
                    let next = self.views.get(view).size.next();
                    self.views.get_mut(view).size = next;
                }
            }
            KeyCode::Char('s') => {
                let next = match self.mode {
                    Mode::Live => Mode::Stress,
                    Mode::Stress => Mode::Live,
                };
                self.restart_session(next);
            }
            KeyCode::Char('r') => {
                let m = self.mode;
                self.restart_session(m);
            }
            KeyCode::Home => {
                if let Some(view) = view {
                    let view = self.views.get_mut(view);
                    view.follow = false;
                    view.scroll = 0;
                }
            }
            KeyCode::End => {
                if let Some(id) = view {
                    let max = self.views.get(id).max_scroll(viewport_h);
                    let view = self.views.get_mut(id);
                    view.follow = true;
                    view.scroll = max;
                }
            }
            KeyCode::PageDown => {
                if let Some(view) = view {
                    let view = self.views.get_mut(view);
                    view.follow = false;
                    view.scroll = view.scroll.saturating_add(viewport_h.into());
                    view.clamp_scroll(viewport_h);
                }
            }
            KeyCode::PageUp => {
                if let Some(view) = view {
                    let view = self.views.get_mut(view);
                    view.follow = false;
                    view.scroll = view.scroll.saturating_sub(viewport_h.into());
                }
            }
            KeyCode::Char('j') => {
                if let Some(view) = view {
                    self.move_sel(view, 1, viewport_h);
                }
            }
            KeyCode::Char('k') => {
                if let Some(view) = view {
                    self.move_sel(view, -1, viewport_h);
                }
            }
            KeyCode::Right => {
                if let Some(view) = view {
                    self.move_sel_linear(view, 1, viewport_h);
                }
            }
            KeyCode::Left => {
                if let Some(view) = view {
                    self.move_sel_linear(view, -1, viewport_h);
                }
            }
            _ => {
                let _ = ctrl;
            }
        }
    }

    fn next_tab(&mut self) {
        self.cycle_tab(false);
    }

    fn prev_tab(&mut self) {
        self.cycle_tab(true);
    }

    fn cycle_tab(&mut self, reverse: bool) {
        let tabs = self.open_tabs(self.layout.focus()).collect::<Vec<_>>();
        let current = tabs
            .iter()
            .position(|&tab| tab == self.kind())
            .unwrap_or_default();
        let offset = if reverse { tabs.len() - 1 } else { 1 };
        self.set_kind(tabs[(current + offset) % tabs.len()]);
    }

    fn open_tabs(&self, id: crate::bsp::PaneId) -> impl Iterator<Item = pane::Kind> + '_ {
        use pane::Kind;
        std::iter::once(Kind::Wall)
            .chain(
                self.extra_session_tabs(id)
                    .iter()
                    .copied()
                    .map(Kind::SessionTab),
            )
            .chain([Kind::Detail, Kind::Answer, Kind::System])
            .chain(self.terminal_ids().into_iter().map(Kind::Shell))
            .filter(move |&tab| self.tab_is_open(id, tab))
    }

    pub fn can_close_focused_tab(&self) -> bool {
        self.open_tabs(self.layout.focus())
            .any(|tab| tab != self.kind())
    }

    pub(crate) fn bottom_options(&self, field: BottomField) -> &'static [&'static str] {
        if self.snapshot().is_some() {
            &["Read only"]
        } else {
            field.options()
        }
    }

    fn supports_tab(&self, kind: pane::Kind) -> bool {
        self.snapshot().is_none() || !matches!(kind, pane::Kind::Answer | pane::Kind::System)
    }

    pub fn tab_is_open(&self, id: crate::bsp::PaneId, kind: pane::Kind) -> bool {
        if let pane::Kind::Shell(shell_id) = kind {
            return self.terminal_owner(shell_id).is_some_and(|owner| {
                owner.is_none_or(|owner| owner == id) && !self.closed_tabs.contains(&(id, kind))
            });
        }
        self.supports_tab(kind)
            && (!self.closed_tabs.contains(&(id, kind))
                || (!self.supports_tab(self.configured_kind(id)) && self.kind_in(id) == kind))
    }

    /// The focused pane's kind, defaulting to detail for a pane that has not been told otherwise.
    pub fn kind(&self) -> pane::Kind {
        self.kind_in(self.layout.focus())
    }

    pub fn extra_session_tabs(&self, id: crate::bsp::PaneId) -> &[usize] {
        self.session_tabs
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// The extra Session tab a pane is showing, if any. `view_id` takes it so
    /// L4.0b can give each (pane, tab) its own view; this stage ignores it.
    fn session_tab_of(&self, id: crate::bsp::PaneId) -> Option<usize> {
        match self.kind_in(id) {
            pane::Kind::SessionTab(tab) => Some(tab),
            _ => None,
        }
    }

    fn add_session_tab(&mut self, id: crate::bsp::PaneId) {
        let tabs = self.session_tabs.entry(id).or_default();
        let tab = tabs.last().copied().unwrap_or_default() + 1;
        tabs.push(tab);
        self.layout.set_focus(id);
        self.set_kind_in(id, pane::Kind::SessionTab(tab));
    }

    /// The kind shown in a specific pane.
    pub fn kind_in(&self, id: crate::bsp::PaneId) -> pane::Kind {
        let active = self.configured_kind(id);
        if self.supports_tab(active) {
            active
        } else if !self.closed_tabs.contains(&(id, pane::Kind::Detail)) {
            pane::Kind::Detail
        } else {
            pane::Kind::Wall
        }
    }

    fn configured_kind(&self, id: crate::bsp::PaneId) -> pane::Kind {
        self.kinds.get(&id).copied().unwrap_or(pane::Kind::Detail)
    }

    pub fn set_kind_in(&mut self, id: crate::bsp::PaneId, kind: pane::Kind) {
        if !self.supports_tab(kind) {
            return;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|selection| selection.area.pane == id && selection.area.kind != kind)
        {
            self.clear_text_selection();
        }
        if self
            .shell_scroll_drag
            .is_some_and(|(owner, shell, _)| owner == id && kind != pane::Kind::Shell(shell))
        {
            self.shell_scroll_drag = None;
        }
        if self
            .child_drag
            .is_some_and(|(pane, shell, _)| pane == id && kind != pane::Kind::Shell(shell))
        {
            self.child_drag = None;
        }
        self.closed_tabs.remove(&(id, kind));
        self.kinds.insert(id, kind);
        if kind != pane::Kind::Detail && self.detail_scroll_drag.is_some_and(|(pane, _)| pane == id)
        {
            self.detail_scroll_drag = None;
        }
        // Showing a Session tab is what opens it, so it gets a view of its own here.
        self.sync_session_views();
    }

    /// Sets the kind of the focused pane.
    pub fn set_kind(&mut self, kind: pane::Kind) {
        let id = self.layout.focus();
        self.set_kind_in(id, kind);
    }

    pub fn kind_is_shell(&self) -> bool {
        matches!(self.kind(), pane::Kind::Shell(_))
    }

    pub fn open_prompt_workspace(&mut self) {
        use crate::bsp::Dir;

        let wall = self.layout.focus();
        if self.snapshot().is_some() {
            if let Some(detail) = self.layout.split(wall, Dir::Horizontal, 0.45) {
                self.set_kind_in(detail, pane::Kind::Detail);
            }
            self.layout.set_focus(wall);
            return;
        }
        if let Some(answer) = self.layout.split(wall, Dir::Horizontal, 0.60) {
            self.set_kind_in(answer, pane::Kind::Answer);
        }
        if let Some(system) = self.layout.split(wall, Dir::Vertical, 0.64) {
            self.set_kind_in(system, pane::Kind::System);
        }
        self.layout.set_focus(wall);
    }

    /// Grows or shrinks the focused pane by 2% along the axis of the split that encloses it.
    fn nudge_focused(&mut self, sign: i32) {
        // Work out the axis from the enclosing split, so one key pair serves both directions.
        let dir = self.layout.focused_axis();
        self.layout.nudge(dir, 0.02 * sign as f32);
    }

    /// The pane currently maximized over the workspace, if zoom is in effect.
    ///
    /// Zoom only applies while its pane still exists and still owns focus. Focus moving elsewhere
    /// therefore ends the override, which keeps the maximized pane and the key recipient the same
    /// pane.
    pub(crate) fn zoomed(&self) -> Option<crate::bsp::PaneId> {
        self.zoom
            .filter(|id| *id == self.layout.focus() && self.layout.contains(*id))
    }

    /// The panes to draw and hit-test this frame: the whole tree, or the zoomed pane alone.
    ///
    /// Every hit rectangle is recorded from this list, so mouse routing follows zoom without a
    /// second geometry path.
    pub(crate) fn pane_areas(&self, area: Rect) -> Vec<crate::bsp::Pane> {
        match self.zoomed() {
            Some(id) => vec![crate::bsp::Pane { id, area }],
            None => self.layout.panes(area),
        }
    }

    /// Alt+Z. Shows the focused pane over the whole workspace, or restores the split layout.
    pub fn toggle_zoom(&mut self) {
        if self.zoomed().is_some() {
            self.zoom = None;
        } else if self.layout.pane_count() > 1 {
            // A single pane already fills the workspace, so there is nothing to maximize.
            self.zoom = Some(self.layout.focus());
        }
    }

    /// Drops an override whose pane lost focus or disappeared.
    pub(crate) fn settle_zoom(&mut self) {
        if self.zoom.is_some_and(|id| self.zoomed() != Some(id)) {
            self.zoom = None;
        }
    }

    /// Splits the focused pane and opens a single real shell in the new pane.
    pub fn split_focused(&mut self, dir: crate::bsp::Dir) {
        // Splitting targets the workspace, not the maximized view.
        self.zoom = None;
        if let Some(id) = self.layout.split(self.layout.focus(), dir, 0.62) {
            use pane::Kind;
            self.closed_tabs.extend(
                [Kind::Wall, Kind::Detail, Kind::Answer, Kind::System]
                    .into_iter()
                    .chain(self.shells.keys().copied().map(Kind::Shell))
                    .map(|kind| (id, kind)),
            );
            match self.spawn_shell(&crate::shell::executable()) {
                Ok(shell) => {
                    let shell_id = self.insert_shell(shell, id);
                    self.set_kind_in(id, Kind::Shell(shell_id));
                }
                Err(_) => self.set_kind_in(id, Kind::Detail),
            }
        }
    }

    /// Ctrl-W closes the focused pane or requests confirmation to quit.
    fn close_focused_pane(&mut self) {
        let focused = self.layout.focus();
        if !self.layout.close(focused) {
            self.confirm_quit = true;
            return;
        }
        self.session_tabs.remove(&focused);
        self.details.remove(&focused);
        self.answers.remove(&focused);
        self.closed_tabs.retain(|(id, _)| *id != focused);
        let active = self.kinds.remove(&focused);
        let mut shells_to_close: Vec<_> = self
            .shells
            .iter()
            .rev()
            .filter_map(|(&shell_id, shell)| {
                (shell.owner == Some(focused) || active == Some(pane::Kind::Shell(shell_id)))
                    .then_some(shell_id)
            })
            .collect();
        shells_to_close.extend(
            self.missing_shells
                .iter()
                .filter(|(&id, shell)| {
                    shell.owner == Some(focused) || active == Some(pane::Kind::Shell(id))
                })
                .map(|(&id, _)| id),
        );
        for shell_id in shells_to_close {
            self.remove_unused_shell(shell_id);
        }
        self.sync_session_views();
        self.invalidate_pane_geometry();
    }

    fn invalidate_pane_geometry(&mut self) {
        self.clear_text_selection();
        self.child_drag = None;
        // A removed split can move every surviving pane, and a new layout can reuse IDs.
        self.hits = HitRects::default();
        self.drag = None;
        self.detail_scroll_drag = None;
        self.shell_scroll_drag = None;
        self.tab_menu = None;
        self.shell_menu = None;
        self.custom_shell = None;
        // Zoom is presentation over one tree, so a structural change drops it, and so does a tab
        // plan that belonged to the replaced layout.
        self.zoom = None;
        self.pending_shells.clear();
    }

    fn close_focused_tab(&mut self) {
        use pane::Kind;
        let kind = self.kind();
        let id = self.layout.focus();
        let Some(fallback) = self.open_tabs(id).find(|&tab| tab != kind) else {
            return;
        };
        self.set_kind(fallback);
        if let Kind::SessionTab(tab) = kind {
            if let Some(tabs) = self.session_tabs.get_mut(&id) {
                tabs.retain(|&open| open != tab);
            }
        } else {
            self.closed_tabs.insert((id, kind));
        }
        if let Kind::Shell(shell_id) = kind {
            if self
                .shell_scroll_drag
                .is_some_and(|(pane, shell, _)| pane == id && shell == shell_id)
            {
                self.shell_scroll_drag = None;
            }
            self.remove_unused_shell(shell_id);
        }
        match kind {
            Kind::Detail => {
                self.details.remove(&id);
            }
            Kind::Answer => {
                self.answers.remove(&id);
            }
            _ => {}
        }
        // The closed tab's view goes with it; every other view keeps its state.
        self.sync_session_views();
        self.hits = HitRects::default();
    }

    /// Keeps a terminal tab whose shell would not start, so the pane can explain itself.
    fn insert_missing_shell(
        &mut self,
        pane: crate::bsp::PaneId,
        path: std::path::PathBuf,
        error: String,
    ) -> ShellId {
        let id = ShellId(self.next_shell_id);
        self.next_shell_id = self
            .next_shell_id
            .checked_add(1)
            .expect("shell ID exhausted");
        self.missing_shells.insert(
            id,
            MissingShell {
                owner: Some(pane),
                path,
                error,
            },
        );
        id
    }

    fn remove_unused_shell(&mut self, shell_id: ShellId) {
        let shell_kind = pane::Kind::Shell(shell_id);
        if self.kinds.values().any(|&kind| kind == shell_kind) {
            return;
        }
        self.shells.remove(&shell_id);
        self.missing_shells.remove(&shell_id);
        self.closed_tabs.retain(|&(_, kind)| kind != shell_kind);
        if self
            .shell_scroll_drag
            .is_some_and(|(_, shell, _)| shell == shell_id)
        {
            self.shell_scroll_drag = None;
        }
    }

    /// Move the selection in the view that is receiving the key. `pane` names the
    /// receiving pane; this stage resolves it to the one existing view.
    fn move_sel(&mut self, view_id: SessionViewId, dir: i8, viewport_h: u16) {
        let (slots, imported) = (
            self.slots(self.views.get(view_id)),
            self.snapshot().is_some(),
        );
        self.views
            .get_mut(view_id)
            .move_sel(dir, viewport_h, slots, imported);
    }

    fn move_sel_linear(&mut self, view_id: SessionViewId, dir: i8, viewport_h: u16) {
        let (slots, imported) = (
            self.slots(self.views.get(view_id)),
            self.snapshot().is_some(),
        );
        self.views
            .get_mut(view_id)
            .move_sel_linear(dir, viewport_h, slots, imported);
    }

    /// `Flow` is a reusable cache. Input must query it at the receiving pane's width
    /// before the default wall height is derived from it.
    fn session_input_geometry(
        &mut self,
        view_id: SessionViewId,
        pane: crate::bsp::PaneId,
        fallback_height: u16,
    ) -> u16 {
        let body = self
            .hits
            .wall_bodies
            .iter()
            .find(|(owner, _)| *owner == pane)
            .map_or(self.hits.wall, |(_, body)| *body);
        if body.width == 0 {
            return fallback_height;
        }
        self.refresh_layout(view_id, body.width);
        self.views
            .get(view_id)
            .wall_window_h(self.window_rows, body.height)
    }

    fn scroll_session_wheel(
        &mut self,
        view_id: SessionViewId,
        pane: crate::bsp::PaneId,
        height: u16,
        rows: i16,
    ) {
        let height = self.session_input_geometry(view_id, pane, height);
        let view = self.views.get_mut(view_id);
        let start = view.scroll_rows(height);
        view.follow = false;
        view.scroll = start.saturating_add_signed(rows.into());
        view.clamp_scroll(height);
    }

    fn pan_horizontal(&mut self, view_id: SessionViewId, right: bool) {
        self.views.get_mut(view_id).pan_horizontal(right);
    }

    fn drag_context(&mut self, column: u16, row: u16, viewport_h: u16) {
        let Some(mut drag) = self.context_drag.take() else {
            return;
        };
        if !self.hits.wall_bodies.iter().any(|(id, _)| *id == drag.pane)
            || !matches!(
                self.kind_in(drag.pane),
                pane::Kind::Wall | pane::Kind::SessionTab(_)
            )
        {
            return;
        }
        let view_id = match self.session_view(drag.pane) {
            Some(view) => view,
            None => return,
        };
        // A pan is input: this view becomes the unpinned Detail source.
        self.note_session_input(view_id);
        let height = self.session_input_geometry(view_id, drag.pane, viewport_h);
        let view = self.views.get_mut(view_id);
        let left = view.left_column();
        let top = view.scroll_rows(height);
        let pitch = usize::from(view.size.pitch());
        view.left = drag_axis(
            &mut drag.x,
            column,
            view.size.stride(),
            left,
            view.max_left(),
        );
        let next = drag_axis(
            &mut drag.y,
            row,
            pitch,
            top / pitch,
            view.max_scroll(height) / pitch,
        ) * pitch;
        if next != top {
            view.follow = false;
            view.scroll = next;
        }
        view.context_panned |= view.left != left || next != top;
        self.context_drag = Some(drag);
    }

    // A held button stays with the original tab, even across focus changes.
    fn child_gesture(&mut self, m: MouseEvent) -> bool {
        match m.kind {
            MouseEventKind::Down(_) => {
                self.child_drag = None;
                false
            }
            MouseEventKind::Drag(b) | MouseEventKind::Up(b) => {
                let Some((pane, shell, button)) = self.child_drag else {
                    return false;
                };
                if button != b {
                    return true;
                }
                if matches!(m.kind, MouseEventKind::Up(_)) {
                    self.child_drag = None;
                }
                if self.kind_in(pane) == pane::Kind::Shell(shell) && self.current_geometry() {
                    if let Some(area) = self
                        .hits
                        .text_areas
                        .iter()
                        .find(|a| a.pane == pane && a.kind == pane::Kind::Shell(shell))
                    {
                        self.send_mouse(shell, area.rect, m);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn send_mouse(&mut self, shell: ShellId, rect: Rect, m: MouseEvent) -> bool {
        let x = m.column.saturating_sub(rect.x).min(rect.width - 1);
        let y = m.row.saturating_sub(rect.y).min(rect.height - 1);
        self.shells
            .get_mut(&shell)
            .is_some_and(|tab| tab.mouse(m.kind, m.modifiers, x, y))
    }

    pub fn handle_mouse(&mut self, m: MouseEvent, viewport_h: u16) {
        if matches!(m.kind, MouseEventKind::Down(_)) {
            self.drag = None;
            self.shell_scroll_drag = None;
            self.detail_scroll_drag = None;
        }
        if self.child_gesture(m) {
            return;
        }
        if let Some(mut drag) = self.timeline_drag.take() {
            match m.kind {
                // A new press can also end a drag if the release was lost.
                MouseEventKind::Down(_) => self.seek(drag.target),
                MouseEventKind::Up(MouseButton::Left) => {
                    drag.update(m.column);
                    self.seek(drag.target);
                }
                _ => {
                    if m.kind == MouseEventKind::Drag(MouseButton::Left) {
                        drag.update(m.column);
                    }
                    self.timeline_drag = Some(drag);
                }
            }
            return;
        }
        if matches!(
            m.kind,
            MouseEventKind::Down(_) | MouseEventKind::Up(MouseButton::Middle)
        ) {
            self.context_drag = None;
        }
        if matches!(
            m.kind,
            MouseEventKind::Down(_) | MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) {
            self.clear_text_selection();
        }
        if self.settings_open
            || self.confirm_quit
            || self.custom_shell.is_some()
            || self.layout_name.is_some()
        {
            return;
        }
        if !matches!(m.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
            && !self.current_geometry()
        {
            return;
        }
        let point = (m.column, m.row).into();
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            if self.hits.timeline_toggle.is_some_and(|r| r.contains(point)) {
                self.show_timeline = !self.show_timeline;
                self.bottom_menu = None;
                return;
            }
            if let Some(&(action, _)) = self
                .hits
                .playback_buttons
                .iter()
                .find(|(_, r)| r.contains(point))
            {
                self.bottom_menu = None;
                self.layout_menu = None;
                self.tab_menu = None;
                self.shell_menu = None;
                self.playback_control(action);
                return;
            }
            if let Some((field, _)) = self
                .hits
                .bottom_buttons
                .iter()
                .find(|(_, rect)| rect.contains(point))
            {
                let field = *field;
                self.bottom_menu = if self.bottom_menu.is_some_and(|(open, _)| open == field) {
                    None
                } else {
                    Some((field, self.bottom_values[field as usize]))
                };
                self.layout_menu = None;
                self.tab_menu = None;
                self.shell_menu = None;
                return;
            }
        }
        if let Some((field, _)) = self.bottom_menu {
            if m.kind == MouseEventKind::Down(MouseButton::Left) {
                if let Some(rect) = self.hits.bottom_popup.filter(|rect| rect.contains(point)) {
                    if self.snapshot().is_none()
                        && m.row > rect.y
                        && m.row < rect.bottom() - 1
                        && m.column > rect.x
                        && m.column < rect.right() - 1
                    {
                        self.bottom_values[field as usize] = usize::from(m.row - rect.y - 1);
                    }
                }
                self.bottom_menu = None;
            }
            return;
        }

        if m.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .hits
                .layout_button
                .is_some_and(|rect| rect.contains(point))
        {
            self.layout_menu = if self.layout_menu.is_some() {
                None
            } else {
                Some(0)
            };
            self.tab_menu = None;
            self.shell_menu = None;
            return;
        }
        if self.layout_menu.is_some() {
            if let Some((rect, first)) = self.hits.layout_menu {
                match m.kind {
                    MouseEventKind::ScrollUp => {
                        self.layout_menu = Some(self.layout_menu.unwrap().saturating_sub(1))
                    }
                    MouseEventKind::ScrollDown => {
                        self.layout_menu = Some(
                            (self.layout_menu.unwrap() + 1).min(self.layout_labels().len() - 1),
                        )
                    }
                    MouseEventKind::Down(MouseButton::Left) => {
                        if rect.contains(point)
                            && m.row > rect.y
                            && m.row < rect.bottom() - 1
                            && m.column > rect.x
                            && m.column < rect.right() - 1
                        {
                            self.choose_layout(first + usize::from(m.row - rect.y - 1));
                        } else {
                            self.layout_menu = None;
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        if self.tab_menu.is_some() {
            let point = (m.column, m.row).into();
            if let Some((popup, first)) = self
                .hits
                .shell_menu
                .filter(|(area, _)| area.contains(point))
            {
                if let Some(menu) = &mut self.shell_menu {
                    match m.kind {
                        MouseEventKind::ScrollUp => menu.selected = menu.selected.saturating_sub(1),
                        MouseEventKind::ScrollDown => {
                            menu.selected = (menu.selected + 1).min(menu.choices.len());
                        }
                        MouseEventKind::Down(MouseButton::Left)
                            if m.row > popup.y
                                && m.row < popup.bottom() - 1
                                && m.column > popup.x
                                && m.column < popup.right() - 1 =>
                        {
                            self.choose_shell(first + usize::from(m.row - popup.y - 1));
                        }
                        _ => {}
                    }
                    return;
                }
            }
            if !matches!(m.kind, MouseEventKind::Down(_)) {
                return;
            }
            if m.kind == MouseEventKind::Down(MouseButton::Left)
                && self
                    .hits
                    .shell_menu_trigger
                    .is_some_and(|area| area.contains(point))
            {
                if self.shell_menu.is_some() {
                    self.shell_menu = None;
                } else {
                    self.open_shell_menu();
                }
                return;
            }
            self.shell_menu = None;
            if let Some(area) = self
                .hits
                .tab_menu
                .filter(|area| area.contains((m.column, m.row).into()))
            {
                if m.kind == MouseEventKind::Down(MouseButton::Left) {
                    let row = usize::from(m.row - area.y);
                    if row > 0 && row <= self.tab_types().len() {
                        self.choose_tab_type(row - 1);
                    }
                }
                return;
            }
            self.tab_menu = None;
            if m.kind == MouseEventKind::Down(MouseButton::Left) {
                return;
            }
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some(track) = self.hits.timeline_track.filter(|r| r.contains(point)) {
                let mut drag = TimelineDrag {
                    track,
                    total: self.playback.as_ref().unwrap().total().unwrap().0,
                    target: Duration::ZERO,
                };
                drag.update(m.column);
                self.timeline_drag = Some(drag);
                return;
            }
        }
        let target = self
            .hits
            .bodies
            .iter()
            .copied()
            .find(|&(pane, kind, rect)| rect.contains(point) && self.kind_in(pane) == kind);
        if let Some((pane, pane::Kind::Shell(shell), _)) = target {
            if let Some(area) = self
                .hits
                .text_areas
                .iter()
                .copied()
                .find(|a| a.pane == pane && a.rect.contains(point))
            {
                let select = matches!(m.kind, MouseEventKind::Down(MouseButton::Left))
                    && m.modifiers.contains(KeyModifiers::SHIFT);
                if matches!(m.kind, MouseEventKind::Down(_)) {
                    self.layout.set_focus(pane);
                }
                if !select
                    && !matches!(m.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
                    && self.send_mouse(shell, area.rect, m)
                {
                    if let MouseEventKind::Down(button) = m.kind {
                        self.child_drag = Some((pane, shell, button));
                    }
                    return;
                }
            }
        }
        if m.kind == MouseEventKind::Down(MouseButton::Right) {
            if let Some(&(_, id, anchor)) = self
                .hits
                .tabs
                .iter()
                .find(|(_, _, rect)| rect.contains((m.column, m.row).into()))
            {
                self.layout.set_focus(id);
                self.tab_menu = Some((id, anchor));
            }
            return;
        }
        let wall = target.and_then(|(id, kind, _)| {
            matches!(kind, pane::Kind::Wall | pane::Kind::SessionTab(_)).then_some(id)
        });
        // The responsive view is the one under the pointer, or the one that started a pan.
        let pan_view = wall.and_then(|pane| self.session_view(pane)).or_else(|| {
            let drag = self.context_drag.as_ref()?;
            self.session_view(drag.pane)
        });
        if pan_view.is_some_and(|view| self.views.get(view).in_context) {
            if m.kind == MouseEventKind::Drag(MouseButton::Middle) {
                self.drag_context(m.column, m.row, viewport_h);
                return;
            }
            let shift = m.modifiers.contains(KeyModifiers::SHIFT);
            if let (Some(pane), Some(view)) = (wall, pan_view) {
                let right = match m.kind {
                    MouseEventKind::Down(MouseButton::Middle) => {
                        self.context_drag = Some(ContextDrag {
                            pane,
                            x: m.column,
                            y: m.row,
                        });
                        return;
                    }
                    MouseEventKind::ScrollLeft => Some(false),
                    MouseEventKind::ScrollRight => Some(true),
                    MouseEventKind::ScrollUp if shift => Some(false),
                    MouseEventKind::ScrollDown if shift => Some(true),
                    _ => None,
                };
                if let Some(right) = right {
                    self.note_session_input(view);
                    self.session_input_geometry(view, pane, viewport_h);
                    self.pan_horizontal(view, right);
                    return;
                }
            }
        }
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let point = (m.column, m.row).into();
                if let Some(&(pane, _, size)) = self
                    .hits
                    .size_buttons
                    .iter()
                    .find(|(_, r, _)| r.contains(point))
                {
                    self.layout.set_focus(pane);
                    if let Some(view) = self.session_view(pane) {
                        self.note_session_input(view);
                        self.views.get_mut(view).size = size;
                    }
                    return;
                }
                if let Some(&(pane, _)) = self
                    .hits
                    .mode_buttons
                    .iter()
                    .find(|(_, r)| r.contains(point))
                {
                    self.layout.set_focus(pane);
                    if let Some(view) = self.session_view(pane) {
                        self.note_session_input(view);
                        self.toggle_wall_in(view);
                    }
                    return;
                }
                if let Some(&(shell_id, bar)) = self
                    .hits
                    .shell_scrollbars
                    .iter()
                    .find(|(_, bar)| bar.track.contains(point))
                {
                    self.drag = None;
                    let grab_offset = if bar.thumb.contains(point) {
                        m.row - bar.thumb.y
                    } else {
                        let offset = bar.thumb.height / 2;
                        if let Some(tab) = self.shells.get_mut(&shell_id) {
                            tab.scroll_to(bar.max_scroll - bar.scroll_at(m.row, offset));
                        }
                        offset
                    };
                    self.shell_scroll_drag = Some((bar.pane, shell_id, grab_offset));
                    return;
                }
                if let Some(&(pane, _)) = self.hits.live_buttons.iter().find(|(pane, rect)| {
                    rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                }) {
                    self.layout.set_focus(pane);
                    self.toggle_live(pane);
                    return;
                }
                if let Some(&(pane, _)) =
                    self.hits.detail_pin_buttons.iter().find(|(pane, rect)| {
                        rect.contains(point) && self.kind_in(*pane) == pane::Kind::Detail
                    })
                {
                    self.layout.set_focus(pane);
                    self.toggle_detail_pin(pane);
                    return;
                }
                if let Some(&(pane, _)) = self
                    .hits
                    .metadata_buttons
                    .iter()
                    .find(|(_, r)| r.contains(point))
                {
                    self.layout.set_focus(pane);
                    self.toggle_metadata(pane);
                    return;
                }
                if let Some(bar) = self.hits.detail_scrollbars.iter().copied().find(|bar| {
                    bar.track.contains(point) && self.kind_in(bar.pane) == pane::Kind::Detail
                }) {
                    self.layout.set_focus(bar.pane);
                    self.drag = None;
                    let grab_offset = if bar.thumb.contains(point) {
                        m.row - bar.thumb.y
                    } else {
                        let offset = bar.thumb.height / 2;
                        let viewport = &mut self.prepare_detail(bar.pane).viewport;
                        viewport.scroll = bar.scroll_at(m.row, offset).min(viewport.max_scroll);
                        offset
                    };
                    self.detail_scroll_drag = Some((bar.pane, grab_offset));
                    return;
                }

                // The file link in the detail pane is a real link: try to open it.
                let position = (m.column, m.row).into();
                if let Some(link) = self
                    .hits
                    .file_links
                    .iter()
                    .find(|link| link.rect.contains(position))
                {
                    if let Some(pane) = link.imported_pane {
                        self.open_imported_file(pane);
                        return;
                    }
                    let url = link.url.clone();
                    self.open_path(&url);
                    return;
                }
                if let Some(&(id, _)) = self
                    .hits
                    .add_session_tabs
                    .iter()
                    .find(|(_, rect)| rect.contains(position))
                {
                    if m.modifiers.contains(KeyModifiers::SHIFT) {
                        self.closed_tabs.retain(|(owner, _)| *owner != id);
                    } else {
                        self.add_session_tab(id);
                    }
                    return;
                }
                // A divider line: start dragging it. This is hit first, so a drag on the border
                // between two panes resizes them instead of selecting text in either.
                if let Some(d) = self
                    .hits
                    .dividers
                    .iter()
                    .find(|d| grabs(d, m.column, m.row))
                {
                    // Read the ratio from the tree, not from the drawn divider: the drawn one is
                    // from the last frame, so chaining drags would start from a stale value.
                    let start_ratio = self.layout.ratio_of(d.split).unwrap_or(d.ratio);
                    self.drag = Some(Drag {
                        split: d.split,
                        dir: d.dir,
                        start: (m.column, m.row),
                        start_ratio,
                        parent: d.parent,
                    });
                    return;
                }
                if let Some((id, _, _)) = target {
                    self.layout.set_focus(id);
                }
                if let Some(pane) = wall {
                    if let Some(view) = self.session_view(pane) {
                        self.note_session_input(view);
                        let selected = self
                            .hits
                            .blocks
                            .iter()
                            .find(|(_, rect)| rect.contains(position))
                            .map(|(event, _)| *event);
                        let view = self.views.get_mut(view);
                        if view.in_context {
                            view.context_panned = false;
                        }
                        view.sel = selected;
                    }
                    return;
                }

                if let Some(&(kind, owner, _)) = self
                    .hits
                    .tabs
                    .iter()
                    .find(|(_, _, rect)| rect.contains(position))
                {
                    if !matches!(kind, pane::Kind::Shell(_)) || self.tab_is_open(owner, kind) {
                        self.layout.set_focus(owner);
                        self.set_kind_in(owner, kind);
                    }
                    return;
                }
                if !m.modifiers.contains(KeyModifiers::SHIFT)
                    || matches!(target, Some((_, pane::Kind::Shell(_), _)))
                {
                    if let Some(area) = self.hits.text_areas.iter().copied().find(|area| {
                        area.rect.contains(position) && self.kind_in(area.pane) == area.kind
                    }) {
                        self.selection =
                            Some(crate::selection::Selection::new(area, (m.column, m.row)));
                    }
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let Some((id, kind, _)) = target else { return };
                let rows = if m.kind == MouseEventKind::ScrollUp {
                    -3
                } else {
                    3
                };
                match kind {
                    pane::Kind::Detail => {
                        // The action row is chrome. The text rectangle includes the
                        // scrollbar, which scrolls this same viewport.
                        if self
                            .hits
                            .text_areas
                            .iter()
                            .any(|a| a.pane == id && a.rect.contains(point))
                        {
                            self.prepare_detail(id).viewport.scroll_by(rows);
                        }
                    }
                    pane::Kind::Answer => self.answer_viewport(id).scroll_by(rows),
                    // Content wheels are resolved inside PtyTab. Only the
                    // scrollbar gutter can reach this branch.
                    pane::Kind::Shell(shell) => {
                        if let Some(tab) = self.shells.get_mut(&shell) {
                            tab.history_wheel(m.kind);
                        }
                    }
                    pane::Kind::System => {}
                    pane::Kind::Wall | pane::Kind::SessionTab(_) => {
                        if let Some(view) = self.session_view(id) {
                            self.note_session_input(view);
                            self.scroll_session_wheel(view, id, viewport_h, rows)
                        }
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(selection) = &mut self.selection {
                    if selection.dragging {
                        selection.extend((m.column, m.row));
                    }
                    return;
                }
                if let Some((pane, shell_id, grab_offset)) = self.shell_scroll_drag {
                    if let Some((_, bar)) = self
                        .hits
                        .shell_scrollbars
                        .iter()
                        .find(|(shell, bar)| *shell == shell_id && bar.pane == pane)
                    {
                        if let Some(tab) = self.shells.get_mut(&shell_id) {
                            let scroll =
                                bar.scroll_at(m.row, grab_offset.min(bar.thumb.height - 1));
                            tab.scroll_to(bar.max_scroll - scroll);
                        }
                    }
                    return;
                }
                if let Some((pane, grab_offset)) = self.detail_scroll_drag {
                    if let Some(bar) =
                        self.hits.detail_scrollbars.iter().copied().find(|bar| {
                            bar.pane == pane && self.kind_in(pane) == pane::Kind::Detail
                        })
                    {
                        let viewport = &mut self.prepare_detail(pane).viewport;
                        viewport.scroll = bar
                            .scroll_at(m.row, grab_offset.min(bar.thumb.height - 1))
                            .min(viewport.max_scroll);
                    }
                    return;
                }

                // Resize relative to where the drag started, so the grabbed line does not jump to
                // the pointer. Ratio is clamped by the layout, which also keeps both panes usable.
                if let Some(d) = self.drag {
                    let (ratio, span, start_coord, now) = match d.dir {
                        crate::bsp::Dir::Horizontal => (
                            d.parent.width.saturating_sub(1),
                            d.parent.width.saturating_sub(1),
                            d.start.0,
                            m.column,
                        ),
                        crate::bsp::Dir::Vertical => (
                            d.parent.height.saturating_sub(1),
                            d.parent.height.saturating_sub(1),
                            d.start.1,
                            m.row,
                        ),
                    };
                    let _ = ratio;
                    if span > 0 {
                        let delta = (now as i32 - start_coord as i32) as f32 / span as f32;
                        self.layout.set_ratio(d.split, d.start_ratio + delta);
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(selection) = self
                    .selection
                    .as_mut()
                    .filter(|selection| selection.dragging)
                {
                    if selection.finish((m.column, m.row)) {
                        self.copy_selection = true;
                    } else {
                        self.clear_text_selection();
                    }
                }
                self.drag = None;
                self.detail_scroll_drag = None;
                self.shell_scroll_drag = None;
            }
            _ => {}
        }
    }

    fn spawn_shell(&self, shell: &std::path::Path) -> std::io::Result<crate::pty::PtyTab> {
        let (cols, rows) = self
            .hits
            .panel
            .map(|p| (p.width.saturating_sub(1), p.height))
            .unwrap_or((79, 24));
        if self.playback.is_some() || (self.imported.is_some() && self.managed.is_none()) {
            return crate::pty::PtyTab::spawn_command(
                cols,
                rows,
                shell,
                portable_pty::CommandBuilder::new(shell),
            );
        }
        crate::pty::PtyTab::spawn(cols, rows, shell)
    }

    /// Adds a shell to the workspace and binds it to the pane that asked for it.
    ///
    /// Ownership is an argument rather than something each caller remembers to set: a shell with
    /// no owner is visible in every pane, which is exactly the implicit sharing this signature
    /// rules out.
    fn insert_shell(&mut self, mut tab: crate::pty::PtyTab, owner: crate::bsp::PaneId) -> ShellId {
        tab.owner = Some(owner);
        self.allocate_shell(tab)
    }

    /// Adds a shell with no pane owner. That is the explicit-attachment model — deliberately not
    /// reachable from any user action today — so only tests build one.
    #[cfg(test)]
    fn insert_detached_shell(&mut self, mut tab: crate::pty::PtyTab) -> ShellId {
        tab.owner = None;
        self.allocate_shell(tab)
    }

    fn allocate_shell(&mut self, tab: crate::pty::PtyTab) -> ShellId {
        let id = ShellId(self.next_shell_id);
        self.next_shell_id = self
            .next_shell_id
            .checked_add(1)
            .expect("shell ID exhausted");
        self.shells.insert(id, tab);
        id
    }

    #[cfg(test)]
    fn focused_shell_id(&self) -> ShellId {
        let pane::Kind::Shell(shell_id) = self.kind() else {
            panic!("expected a shell in the focused pane");
        };
        assert!(self.shells.contains_key(&shell_id));
        shell_id
    }

    fn open_shell(&mut self) {
        self.open_shell_with(&crate::shell::executable());
    }

    fn open_shell_with(&mut self, shell: &std::path::Path) {
        let _ = self.try_open_shell(shell);
    }

    fn try_open_shell(&mut self, shell: &std::path::Path) -> std::io::Result<()> {
        let tab = self.spawn_shell(shell)?;
        let shell_id = self.insert_shell(tab, self.layout.focus());
        self.set_kind(pane::Kind::Shell(shell_id));
        Ok(())
    }

    /// The terminals this pane owns, in strip order.
    ///
    /// Detached shells are excluded on purpose: they are visible everywhere but belong nowhere, so
    /// they are neither restored, reused nor counted among the pane's tabs.
    fn pane_terminals(&self, id: crate::bsp::PaneId) -> Vec<ShellId> {
        self.terminal_ids()
            .into_iter()
            .filter(|&shell| {
                self.terminal_owner(shell) == Some(Some(id))
                    && !self.closed_tabs.contains(&(id, pane::Kind::Shell(shell)))
            })
            .collect()
    }

    /// Every terminal tab id, live or failed, in creation order.
    fn terminal_ids(&self) -> Vec<ShellId> {
        let mut ids: Vec<ShellId> = self
            .shells
            .keys()
            .chain(self.missing_shells.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The pane a terminal tab belongs to, or `None` when the tab does not exist. The inner
    /// `Option` is the detached case, where the tab belongs to no pane.
    fn terminal_owner(&self, id: ShellId) -> Option<Option<crate::bsp::PaneId>> {
        self.shells
            .get(&id)
            .map(|tab| tab.owner)
            .or_else(|| self.missing_shells.get(&id).map(|shell| shell.owner))
    }

    /// The shell a terminal tab runs, live or failed.
    fn terminal_shell(&self, id: ShellId) -> Option<std::path::PathBuf> {
        self.shells
            .get(&id)
            .map(|tab| tab.shell_path().to_path_buf())
            .or_else(|| self.missing_shells.get(&id).map(|shell| shell.path.clone()))
    }

    /// The label a terminal tab shows in the strip.
    pub(crate) fn terminal_title(&self, id: ShellId) -> Option<String> {
        match self.shells.get(&id) {
            Some(tab) => Some(tab.title().to_owned()),
            None => self
                .missing_shells
                .get(&id)
                .map(|shell| format!("{} unavailable", crate::shell::label(&shell.path))),
        }
    }

    /// Why a terminal tab has no running shell, if it failed to start.
    pub(crate) fn missing_shell(&self, id: ShellId) -> Option<&MissingShell> {
        self.missing_shells.get(&id)
    }

    /// Tab-strip labels for every terminal tab, in creation order.
    pub(crate) fn terminal_tab_labels(&self) -> Vec<(Option<pane::Kind>, String)> {
        self.terminal_ids()
            .into_iter()
            .filter_map(|id| {
                self.terminal_title(id)
                    .map(|title| (Some(pane::Kind::Shell(id)), format!(" {title} ")))
            })
            .collect()
    }

    /// Spawns the terminal tabs a restored layout asked for, in strip order.
    ///
    /// Restoring a layout must not start processes on its own: the same parser also validates
    /// preset bodies in a throwaway `App`. This runs once a layout has been accepted. Shells that
    /// already serve the pane — shared tabs with no owner — are reused rather than duplicated, so
    /// the strip ends up exactly as wide as the saved one.
    pub fn open_restored_terminals(&mut self) {
        let mut pending: Vec<_> = std::mem::take(&mut self.pending_shells)
            .into_iter()
            .collect();
        pending.sort_by_key(|(pane, _)| *pane);
        for (pane, plan) in pending {
            if !self.layout.contains(pane) {
                continue;
            }
            let mut terminals = self.pane_terminals(pane);
            for (index, shell) in plan.shells.iter().enumerate() {
                if index < terminals.len() {
                    // A tab this pane already has keeps its slot.
                    continue;
                }
                let path = shell.clone().unwrap_or_else(crate::shell::executable);
                match self.spawn_shell(&path) {
                    Ok(tab) => {
                        let id = self.insert_shell(tab, pane);
                        terminals.push(id);
                    }
                    // Report the failure in the tab itself: opening some other shell would make
                    // the saved layout a lie.
                    Err(error) => {
                        let id = self.insert_missing_shell(pane, path, error.to_string());
                        terminals.push(id);
                    }
                }
            }
            if let Some(id) = plan.active.and_then(|index| terminals.get(index).copied()) {
                self.set_kind_in(pane, pane::Kind::Shell(id));
            }
        }
    }

    fn send_terminal_key(&mut self, key: KeyEvent) {
        if let pane::Kind::Shell(shell_id) = self.kind() {
            if let Some(tab) = self.shells.get_mut(&shell_id) {
                tab.key(key);
            }
        }
    }

    pub fn handle_paste(&mut self, text: &str) {
        self.clear_text_selection();
        if let Some(prompt) = &mut self.layout_name {
            prompt.input.paste(text);
            return;
        }
        if self.layout_menu.is_some()
            || self.bottom_menu.is_some()
            || self.tab_menu.is_some() && self.custom_shell.is_none()
        {
            return;
        }
        if self.settings_open || self.confirm_quit {
            return;
        }
        if let Some(prompt) = &mut self.custom_shell {
            prompt.input.paste(text);
            return;
        }
        match self.kind() {
            pane::Kind::System if self.snapshot().is_none() => self.prompt.paste(text),
            pane::Kind::Shell(shell_id) => {
                if let Some(tab) = self.shells.get_mut(&shell_id) {
                    tab.paste(text);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn chrome(&self) -> [bool; 4] {
        [
            self.show_top_bar,
            self.show_shortcut_hints,
            self.playback.is_some() && self.show_timeline,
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
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn();
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
    }
}

const SPINNER_TEXT: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPINNER_EMOJI: &[&str] = &["🕐", "🕑", "🕒", "🕓", "🕔", "🕕", "🕖", "🕗", "🕘", "🕙"];

/// One tab slot as it is written to `layout.conf`.
///
/// A terminal tab has no identity of its own: it comes back as a fresh shell in the same position,
/// so every terminal shares one token and the strip order carries the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TabSlot {
    Named(pane::Kind),
    /// A terminal tab and the shell it must run. `None` is the generic token written before shells
    /// were recorded, which keeps following whatever default shell the next launch has.
    Terminal(Option<std::path::PathBuf>),
}

impl TabSlot {
    fn of(kind: pane::Kind) -> Self {
        match kind {
            pane::Kind::Shell(_) => Self::Terminal(None),
            kind => Self::Named(kind),
        }
    }

    /// What field 2 writes for this tab. A terminal's shell lives in the strip, not in this name.
    fn active_name(&self) -> String {
        match self {
            Self::Terminal(_) => TERMINAL_TOKEN.to_owned(),
            Self::Named(kind) => kind.config_name().expect("named tabs are serializable"),
        }
    }

    fn token(&self) -> String {
        match self {
            Self::Terminal(None) => TERMINAL_TOKEN.to_owned(),
            Self::Terminal(Some(shell)) => format!(
                "{TERMINAL_TOKEN}{SHELL_SEPARATOR}{}",
                escape_shell(&shell.to_string_lossy())
            ),
            Self::Named(kind) => kind.config_name().expect("named tabs are serializable"),
        }
    }

    fn parse(token: &str) -> Option<Self> {
        if let Some(encoded) = token
            .strip_prefix(TERMINAL_TOKEN)
            .and_then(|rest| rest.strip_prefix(SHELL_SEPARATOR))
        {
            let shell = unescape_shell(encoded)?;
            return (!shell.is_empty()).then(|| Self::Terminal(Some(shell.into())));
        }
        if token == TERMINAL_TOKEN {
            return Some(Self::Terminal(None));
        }
        match pane::Kind::from_config(token)? {
            // Session tab indices start at one, so zero is a corrupt entry rather than a tab.
            pane::Kind::SessionTab(0) | pane::Kind::SessionTab(usize::MAX) => None,
            pane::Kind::Shell(_) => None,
            kind => Some(Self::Named(kind)),
        }
    }
}

const TERMINAL_TOKEN: &str = "terminal";
/// Separates a terminal token from the shell it runs.
const SHELL_SEPARATOR: char = '@';

/// A pane line is `|`-separated and its strip is `,`-separated, so a shell path escapes those and
/// `%` itself. Windows paths keep their own backslashes and drive colon, neither being a separator.
fn escape_shell(text: &str) -> String {
    text.replace('%', "%25")
        .replace(',', "%2C")
        .replace('|', "%7C")
}

fn unescape_shell(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('%') {
        out.push_str(rest.get(..index)?);
        let code = rest.get(index + 1..index + 3)?;
        out.push(match code {
            "25" => '%',
            "2C" | "2c" => ',',
            "7C" | "7c" => '|',
            _ => return None,
        });
        rest = rest.get(index + 3..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// Terminal tabs a restored layout still has to spawn, and which of them was active.
#[derive(Clone, Debug, Default)]
struct PendingTabs {
    /// One entry per terminal slot, in strip order: the shell that tab must run.
    shells: Vec<Option<std::path::PathBuf>>,
    active: Option<usize>,
}

/// A terminal tab whose saved shell could not be started.
pub(crate) struct MissingShell {
    pub(crate) owner: Option<crate::bsp::PaneId>,
    pub(crate) path: std::path::PathBuf,
    pub(crate) error: String,
}

/// One validated pane line from a saved layout.
struct PaneTabs {
    active: pane::Kind,
    session: Vec<usize>,
    closed: Vec<pane::Kind>,
    pending: PendingTabs,
}

/// Reads one pane line, preferring the full tab strip and falling back to the original fields.
///
/// The fallback is deliberate: a corrupt or hand-edited strip costs the pane its tab order, not the
/// whole workspace.
fn parse_pane_tabs(fields: &[&str]) -> Option<PaneTabs> {
    let extra = fields[2]
        .split(',')
        .filter(|field| !field.is_empty())
        .map(str::parse)
        .collect::<Result<Vec<usize>, _>>()
        .ok()?;
    if extra.iter().any(|&tab| tab == 0 || tab == usize::MAX)
        || extra.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return None;
    }
    let hidden = fields[3]
        .split(',')
        .filter(|field| !field.is_empty())
        .map(pane::Kind::from_config)
        .collect::<Option<Vec<_>>>()?;
    if hidden.iter().any(|kind| {
        !matches!(
            kind,
            pane::Kind::Wall | pane::Kind::Detail | pane::Kind::Answer | pane::Kind::System
        )
    }) {
        return None;
    }
    if let (Some(strip), Some(index)) = (fields.get(4), fields.get(5)) {
        if let Some(tabs) = parse_tab_strip(strip, index, fields[1], &extra, &hidden) {
            return Some(tabs);
        }
    }
    let active = pane::Kind::from_config(fields[1])?;
    if matches!(active, pane::Kind::SessionTab(tab) if !extra.contains(&tab))
        || hidden.contains(&active)
    {
        return None;
    }
    Some(PaneTabs {
        active,
        session: extra,
        closed: hidden,
        pending: PendingTabs::default(),
    })
}

/// Reads the tab strip field and its active position, rejecting any disagreement with fields 2-4.
fn parse_tab_strip(
    strip: &str,
    index: &str,
    active_name: &str,
    extra: &[usize],
    hidden: &[pane::Kind],
) -> Option<PaneTabs> {
    let index: usize = index.parse().ok()?;
    let mut slots = Vec::new();
    for token in strip.split(',') {
        let slot = TabSlot::parse(token)?;
        // Any number of terminals may appear; every other tab exists at most once per pane.
        if !matches!(slot, TabSlot::Terminal(_)) && slots.contains(&slot) {
            return None;
        }
        slots.push(slot);
    }
    if slots.is_empty() || index >= slots.len() {
        return None;
    }
    match (&slots[index], pane::Kind::from_config(active_name)) {
        (TabSlot::Terminal(_), None) if active_name == TERMINAL_TOKEN => {}
        (TabSlot::Named(kind), Some(named)) if *kind == named => {}
        _ => return None,
    }
    let session = slots
        .iter()
        .filter_map(|slot| match slot {
            TabSlot::Named(pane::Kind::SessionTab(tab)) => Some(*tab),
            _ => None,
        })
        .collect::<Vec<_>>();
    if session != extra {
        return None;
    }
    let mut closed = [
        pane::Kind::Wall,
        pane::Kind::Detail,
        pane::Kind::Answer,
        pane::Kind::System,
    ]
    .into_iter()
    .filter(|kind| !slots.contains(&TabSlot::Named(*kind)))
    .collect::<Vec<_>>();
    let mut declared = hidden.to_vec();
    closed.sort_by_key(|kind| kind.config_name());
    declared.sort_by_key(|kind| kind.config_name());
    if closed != declared {
        return None;
    }
    // The terminal slots in strip order: index 0 of this list is the pane's first terminal tab.
    let terminals = slots
        .iter()
        .filter_map(|slot| match slot {
            TabSlot::Terminal(shell) => Some(shell.clone()),
            TabSlot::Named(_) => None,
        })
        .collect::<Vec<_>>();
    let active = slots
        .iter()
        .take(index + 1)
        .filter(|slot| matches!(slot, TabSlot::Terminal(_)))
        .count();
    Some(PaneTabs {
        active: match &slots[index] {
            TabSlot::Named(kind) => *kind,
            // The shell that owns this tab does not exist yet, so the pane keeps a placeholder
            // until `open_restored_terminals` binds the real one.
            TabSlot::Terminal(_) => pane::Kind::Detail,
        },
        session,
        closed,
        pending: PendingTabs {
            shells: terminals,
            active: matches!(slots[index], TabSlot::Terminal(_)).then(|| active - 1),
        },
    })
}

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
        /// A shell tab by its stable identity.
        Shell(super::ShellId),
    }

    impl Kind {
        pub(super) fn config_name(self) -> Option<String> {
            Some(
                match self {
                    Self::Wall => "session",
                    Self::Detail => "detail",
                    Self::Answer => "answer",
                    Self::System => "system",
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
                _ => Self::SessionTab(name.strip_prefix("session-")?.parse().ok()?),
            })
        }
    }
}

/// Does a press at `(col, row)` grab this divider? The line is one cell wide, which is a very small
/// mouse target, so a press within one cell of it counts — the same forgiveness a window border
/// has. Ties go to the nearer side, and the divider is checked before panes, so it wins.
fn grabs(d: &crate::bsp::Divider, col: u16, row: u16) -> bool {
    let l = d.line;
    let within_cols = col + 1 >= l.x && col <= l.x + l.width;
    let within_rows = row + 1 >= l.y && row <= l.y + l.height;
    within_cols && within_rows
}

/// An in-progress drag of a divider line.
#[derive(Clone, Copy, Debug)]
struct Drag {
    split: u32,
    dir: crate::bsp::Dir,
    /// Mouse position when the drag started, so ratio changes are relative, not absolute.
    start: (u16, u16),
    start_ratio: f32,
    parent: ratatui::layout::Rect,
}

#[cfg(test)]
mod layout_tests {
    #[test]
    fn imported_layout_keeps_demo_tabs_and_presets_across_resize() {
        use pane::Kind;
        let mut demo = App::new();
        demo.open_prompt_workspace();
        let preset = demo.layout_preferences();
        demo.layout_presets.push(("demo".into(), preset));
        let saved = demo.layout_preferences();
        let mut imported = App::from_session(crate::session::Session::default());
        imported.restore_layout(&saved).unwrap();
        assert_eq!(imported.layout_preferences(), saved);
        assert_eq!(imported.kind_in(1), Kind::Detail);
        assert_eq!(imported.kind_in(2), Kind::Detail);
        assert!(!imported.tab_is_open(2, Kind::System));
        imported.nudge_focused(1);
        let changed = imported.layout_preferences();
        assert_ne!(changed, saved);
        demo.restore_layout(&changed).unwrap();
        assert_eq!(demo.kind_in(1), Kind::Answer);
        assert_eq!(demo.kind_in(2), Kind::System);
        assert_eq!(demo.layout_preferences(), changed);
    }

    use super::*;

    #[test]
    fn built_in_layout_replacement_releases_pane_shells_and_keeps_shared_shells() {
        use pane::Kind;

        let mut app = App::new();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let owner = app.layout.focus();
        let owned = app.focused_shell_id();
        let shared = detached_terminal(&mut app);
        app.set_kind(Kind::Detail);
        assert!(app.tab_is_open(owner, Kind::Shell(owned)));

        app.choose_layout(0);
        assert_eq!(app.shells.keys().copied().collect::<Vec<_>>(), [shared]);
        assert!(app.tab_is_open(0, Kind::Shell(shared)));
        assert!(app.shells[&shared].owner.is_none());
        assert!(!app.shells.get_mut(&shared).unwrap().exited());
        app.set_kind(Kind::Shell(shared));
        app.close_focused_tab();
        assert!(app.shells.is_empty());
    }

    #[test]
    fn saved_layout_replacement_releases_shells_even_when_it_reuses_pane_ids() {
        use pane::Kind;

        let mut app = App::new();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let owner = app.layout.focus();
        let owned = app.focused_shell_id();
        let shared = detached_terminal(&mut app);
        app.set_kind(Kind::Shell(owned));
        let saved = app.current_layout_preferences();
        app.layout_presets.push(("Split".to_owned(), saved.clone()));

        app.choose_layout(4);
        assert_eq!(app.layout.focus(), owner);
        assert_eq!(app.current_layout_preferences(), saved);
        assert_eq!(app.layout_presets.len(), 1);
        // The pane-owned shell is released with the old layout, the shared one survives and the
        // preset's second terminal comes back as one fresh shell owned by that pane.
        let shells = app.shells.keys().copied().collect::<Vec<_>>();
        assert_eq!(shells.len(), 2);
        assert_eq!(shells[0], shared);
        assert!(app.shells[&shared].owner.is_none());
        assert_eq!(app.shells[&shells[1]].owner, Some(owner));
        assert!(app.tab_is_open(owner, Kind::Shell(shared)));
        assert!(!app.tab_is_open(owner, Kind::Shell(owned)));
        app.try_open_shell(&crate::shell::executable()).unwrap();
        assert!(app.focused_shell_id() > shared);
    }

    #[test]
    fn rejected_layout_replacement_preserves_pane_shells() {
        use pane::Kind;

        let mut app = App::new();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let owner = app.layout.focus();
        let owned = app.focused_shell_id();
        let saved = app.layout_preferences();
        let area = Rect::new(0, 0, 80, 20);
        app.hits.add_session_tabs.push((owner, area));
        app.tab_menu = Some((owner, area));
        app.shell_scroll_drag = Some((owner, owned, 0));

        assert!(app.restore_layout(&format!("{saved}invalid\n")).is_none());
        assert!(app
            .restore_layout(&format!("{saved}\n[preset Bad]\ninvalid\n"))
            .is_none());
        assert_eq!(app.layout_preferences(), saved);
        assert_eq!(app.layout.focus(), owner);
        assert_eq!(app.kind(), Kind::Shell(owned));
        assert_eq!(app.shells.len(), 1);
        assert_eq!(app.shells[&owned].owner, Some(owner));
        assert!(!app.shells.get_mut(&owned).unwrap().exited());
        assert_eq!(app.hits.add_session_tabs, [(owner, area)]);
        assert_eq!(app.tab_menu, Some((owner, area)));
        assert_eq!(app.shell_scroll_drag, Some((owner, owned, 0)));
    }

    #[test]
    fn direct_restore_clears_input_targets_even_when_pane_ids_are_reused() {
        let mut app = App::new();
        app.choose_layout(1);
        let pane = app.layout.focus();
        let area = Rect::new(2, 2, 8, 1);
        let saved = app.layout_preferences();
        app.hits.add_session_tabs.push((pane, area));
        app.tab_menu = Some((pane, area));
        app.detail_scroll_drag = Some((pane, 0));

        app.restore_layout(&saved).unwrap();

        assert_eq!(app.layout.focus(), pane);
        assert!(app.tab_menu.is_none());
        assert!(app.detail_scroll_drag.is_none());
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: area.x,
                row: area.y,
                modifiers: KeyModifiers::NONE,
            },
            10,
        );
        assert_eq!(app.kind(), pane::Kind::Wall);
        assert!(app.extra_session_tabs(pane).is_empty());
    }

    use crate::bsp::{Dir, PaneId};
    use pane::Kind;
    use ratatui::{backend::TestBackend, Terminal};

    /// Adds a shell no pane owns, for the layout-replacement contract that keeps detached shells.
    fn detached_terminal(app: &mut App) -> ShellId {
        let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
        let id = app.insert_detached_shell(tab);
        app.set_kind(Kind::Shell(id));
        id
    }

    /// A shell that is not the launching shell, so a test can prove two types are kept apart.
    #[cfg(windows)]
    fn other_shell() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var_os("ComSpec").expect("ComSpec is set"))
    }

    #[cfg(not(windows))]
    fn other_shell() -> std::path::PathBuf {
        std::path::PathBuf::from("/bin/sh")
    }

    fn shells_of(app: &App, pane: PaneId) -> Vec<std::path::PathBuf> {
        app.pane_terminals(pane)
            .iter()
            .map(|id| app.shells[id].shell_path().to_path_buf())
            .collect()
    }

    #[test]
    fn terminal_tabs_remember_which_shell_they_run() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let b = app.layout.focus();

        let default = crate::shell::executable();
        let other = other_shell();
        app.layout.set_focus(a);
        app.try_open_shell(&default).unwrap();
        app.try_open_shell(&other).unwrap();
        app.layout.set_focus(b);
        app.try_open_shell(&other).unwrap();
        // Pane A owns exactly the two types the test opened; pane B keeps the shell its split
        // gave it and then the one opened there.
        let before_a = shells_of(&app, a);
        let before_b = shells_of(&app, b);
        assert_eq!(before_a, [default.clone(), other.clone()]);
        assert_eq!(before_b, [default.clone(), other.clone()]);
        assert_ne!(before_a[0], before_a[1], "two different shell types");

        let saved = app.layout_preferences();
        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        reopened.open_restored_terminals();

        assert_eq!(
            shells_of(&reopened, a),
            before_a,
            "the two types in one panel come back in order"
        );
        assert_eq!(
            shells_of(&reopened, b),
            before_b,
            "the other panel's terminals come back with their own types"
        );
    }

    /// A saved layout with a single pane, written by hand so the file can say exactly what the
    /// test needs to read.
    fn hand_written(line: &str) -> String {
        format!("focus 0\npane 0\n\n{line}")
    }

    fn shell_token(path: &std::path::Path) -> String {
        format!("terminal@{}", escape_shell(&path.to_string_lossy()))
    }

    #[cfg(windows)]
    fn powershell_shell() -> Option<std::path::PathBuf> {
        [
            "C:/Program Files/PowerShell/7/pwsh.exe",
            "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
        ]
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file())
    }

    #[cfg(not(windows))]
    fn powershell_shell() -> Option<std::path::PathBuf> {
        None
    }

    #[test]
    fn an_explicit_saved_shell_ignores_the_default_shell() {
        // Field 2 stays the generic name; the strip carries the shell.
        let explicit = other_shell();
        let line = format!(
            "0|terminal||session,answer,system|detail,terminal,{}|1",
            shell_token(&explicit)
        );
        let mut app = App::new();
        app.restore_layout(&hand_written(&line))
            .expect("the saved layout loads");
        app.open_restored_terminals();

        assert_eq!(
            shells_of(&app, 0),
            [crate::shell::executable(), explicit],
            "the generic token follows the default, the explicit one does not"
        );
    }

    #[test]
    fn a_generic_terminal_token_still_restores_the_default_shell() {
        // Exactly the token 81257e6 wrote.
        let mut app = App::new();
        app.restore_layout(&hand_written(
            "0|terminal||session,answer,system|detail,terminal|1",
        ))
        .expect("a pre-shell layout still loads");
        app.open_restored_terminals();

        assert_eq!(shells_of(&app, 0), [crate::shell::executable()]);
        assert!(app.missing_shells.is_empty());
    }

    #[test]
    fn each_panel_restores_its_own_shell_type() {
        let default = crate::shell::executable();
        let other = other_shell();
        let mut expected = vec![default.clone(), other.clone()];
        if let Some(powershell) = powershell_shell() {
            expected.push(powershell);
        }
        assert!(
            expected
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                >= 2,
            "the test needs at least two shell types"
        );

        let mut app = App::new();
        let first = app.layout.focus();
        let mut panes = vec![first];
        for path in expected.iter().skip(1) {
            app.layout.set_focus(*panes.last().unwrap());
            app.split_focused(crate::bsp::Dir::Horizontal);
            let pane = app.layout.focus();
            app.try_open_shell(path).unwrap();
            panes.push(pane);
        }
        // Pane one holds the default shell and the second type.
        app.layout.set_focus(first);
        app.try_open_shell(&expected[0]).unwrap();
        app.try_open_shell(&expected[1]).unwrap();

        let saved = app.layout_preferences();
        let before: Vec<_> = panes.iter().map(|pane| shells_of(&app, *pane)).collect();
        assert!(saved.contains(&shell_token(&expected[0])));
        assert!(saved.contains(&shell_token(&expected[1])));

        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        reopened.open_restored_terminals();
        let after: Vec<_> = panes
            .iter()
            .map(|pane| shells_of(&reopened, *pane))
            .collect();
        assert_eq!(after, before, "every panel keeps its own shell types");
        assert_eq!(shells_of(&reopened, first), [default, other]);
    }

    #[test]
    fn an_unavailable_saved_shell_is_reported_not_replaced() {
        let present = crate::shell::executable();
        let absent = if cfg!(windows) {
            std::path::PathBuf::from("C:/gevh/definitely/not/here/missing.exe")
        } else {
            std::path::PathBuf::from("/gevh/definitely/not/here/missing")
        };
        let line = format!(
            "0|terminal||session,answer,system|detail,{},{}|2",
            shell_token(&present),
            shell_token(&absent)
        );
        let mut app = App::new();
        app.restore_layout(&hand_written(&line)).unwrap();
        app.open_restored_terminals();

        // The missing shell is a tab of its own, not a replacement and not a silent default.
        let terminals = app.pane_terminals(0);
        assert_eq!(terminals.len(), 2, "both slots are still there");
        assert_eq!(app.shells[&terminals[0]].shell_path(), present.as_path());
        assert!(
            !app.shells.contains_key(&terminals[1]),
            "nothing was started for the missing shell"
        );
        let missing = app
            .missing_shell(terminals[1])
            .expect("the failure is recorded");
        assert_eq!(missing.path, absent);
        assert_eq!(missing.owner, Some(0));
        assert!(!missing.error.is_empty());
        assert_eq!(app.kind_in(0), pane::Kind::Shell(terminals[1]));

        // The strip names it, and the pane body explains it.
        let title = app.terminal_title(terminals[1]).unwrap();
        assert!(title.contains("unavailable"), "strip title: {title}");
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let text = terminal.backend().to_string();
        assert!(text.contains("shell unavailable"), "body:\n{text}");
        assert!(text.contains("missing.exe"));
        // The working terminal in the same pane is untouched.
        assert!(app.shells.contains_key(&terminals[0]));
    }

    #[test]
    fn presets_keep_each_terminals_shell() {
        let mut app = App::new();
        let pane = app.layout.focus();
        app.try_open_shell(&crate::shell::executable()).unwrap();
        app.try_open_shell(&other_shell()).unwrap();
        let before = shells_of(&app, pane);
        let body = app.current_layout_preferences();
        app.layout_presets.push(("Shells".to_owned(), body.clone()));

        app.choose_layout(0);
        assert!(app.shells.is_empty());
        app.choose_layout(4);

        assert_eq!(
            shells_of(&app, pane),
            before,
            "the preset restores both types"
        );
        assert_eq!(app.current_layout_preferences(), body);

        let mut reopened = App::new();
        reopened.restore_layout(&app.layout_preferences()).unwrap();
        reopened.open_restored_terminals();
        assert_eq!(shells_of(&reopened, pane), before);
    }

    #[test]
    fn zooming_does_not_change_a_terminals_shell() {
        let mut app = App::new();
        let pane = app.layout.focus();
        app.try_open_shell(&crate::shell::executable()).unwrap();
        app.try_open_shell(&other_shell()).unwrap();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let before = shells_of(&app, pane);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();

        app.layout.set_focus(pane);
        app.toggle_zoom();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert_eq!(app.zoomed(), Some(pane));
        assert_eq!(shells_of(&app, pane), before);

        app.toggle_zoom();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert_eq!(shells_of(&app, pane), before);
    }

    /// One token per open tab, in strip order, using the persisted vocabulary.
    fn tab_tokens(app: &App, pane: PaneId) -> Vec<String> {
        app.open_tabs(pane)
            .map(|kind| match kind {
                Kind::Shell(_) => "terminal".to_owned(),
                kind => kind.config_name().expect("named tab"),
            })
            .collect()
    }

    fn active_token(app: &App, pane: PaneId) -> String {
        match app.kind_in(pane) {
            Kind::Shell(_) => "terminal".to_owned(),
            kind => kind.config_name().expect("named tab"),
        }
    }

    /// Adds a private shell tab to `pane` and returns its kind.
    fn open_terminal(app: &mut App, pane: PaneId) -> Kind {
        let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
        let id = app.insert_shell(tab, pane);
        let kind = Kind::Shell(id);
        app.set_kind_in(pane, kind);
        kind
    }

    #[test]
    fn session_tab_duplicates_and_active_index_survive() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let b = app.layout.focus();
        app.add_session_tab(b);
        app.add_session_tab(b);
        open_terminal(&mut app, b);
        let saved = app.layout_preferences();
        let before = (tab_tokens(&app, a), tab_tokens(&app, b));
        assert_eq!(
            before.1,
            ["session-1", "session-2", "terminal", "terminal"],
            "two Session views and two terminals, in creation order"
        );

        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        reopened.open_restored_terminals();

        assert_eq!(tab_tokens(&reopened, a), before.0);
        assert_eq!(tab_tokens(&reopened, b), before.1);
        // The last terminal was active, and it is the last one again after the relaunch.
        let terminals = reopened.pane_terminals(b);
        assert_eq!(terminals.len(), 2);
        assert_eq!(reopened.kind_in(b), Kind::Shell(terminals[1]));
        assert_eq!(reopened.layout_preferences(), saved);
    }

    #[test]
    fn closed_default_tabs_stay_closed_across_a_relaunch() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.set_kind_in(a, Kind::Answer);
        app.close_focused_tab();
        app.set_kind_in(a, Kind::System);
        app.close_focused_tab();
        app.set_kind_in(a, Kind::Wall);
        let saved = app.layout_preferences();

        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        reopened.open_restored_terminals();

        assert_eq!(reopened.kind_in(a), Kind::Wall);
        assert!(reopened.tab_is_open(a, Kind::Wall));
        assert!(reopened.tab_is_open(a, Kind::Detail));
        assert!(
            !reopened.tab_is_open(a, Kind::Answer),
            "closed stays closed"
        );
        assert!(!reopened.tab_is_open(a, Kind::System));
        assert_eq!(reopened.layout_preferences(), saved);

        // They must not creep back on the next cycle either.
        let mut third = App::new();
        third
            .restore_layout(&reopened.layout_preferences())
            .unwrap();
        assert!(!third.tab_is_open(a, Kind::Answer));
        assert!(!third.tab_is_open(a, Kind::System));
    }

    #[test]
    fn saving_while_zoomed_keeps_the_split_layout() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        app.split_focused(Dir::Vertical);
        app.layout.set_focus(a);
        let saved = app.layout_preferences();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();

        app.toggle_zoom();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert_eq!(app.zoomed(), Some(a));

        assert_eq!(
            app.layout_preferences(),
            saved,
            "zoom is presentation only, so it cannot leak into the saved layout"
        );
        let mut reopened = App::new();
        reopened.restore_layout(&app.layout_preferences()).unwrap();
        reopened.open_restored_terminals();
        assert_eq!(reopened.layout.pane_count(), 3, "the split, not the zoom");
        assert_eq!(reopened.layout.preferences(), app.layout.preferences());
    }

    #[test]
    fn presets_carry_their_panels_tabs() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let b = app.layout.focus();
        app.set_kind_in(b, Kind::Detail);
        app.add_session_tab(b);
        open_terminal(&mut app, b);
        app.set_kind_in(a, Kind::Wall);
        let body = app.current_layout_preferences();
        let tabs = tab_tokens(&app, b);
        app.layout_presets.push(("Tabs".to_owned(), body.clone()));

        app.choose_layout(0);
        assert_eq!(app.layout.pane_count(), 1);
        assert!(app.shells.is_empty());

        app.choose_layout(4);
        assert_eq!(app.layout.pane_count(), 2);
        assert_eq!(app.current_layout_preferences(), body);
        assert_eq!(
            tab_tokens(&app, b),
            tabs,
            "the preset brings its terminals back"
        );

        let mut reopened = App::new();
        reopened.restore_layout(&app.layout_preferences()).unwrap();
        reopened.open_restored_terminals();
        assert_eq!(reopened.current_layout_preferences(), body);
        assert_eq!(reopened.layout_presets.len(), 1);
    }

    #[test]
    fn legacy_four_field_layouts_still_load() {
        let mut app = App::new();
        let legacy =
            "focus 1\nhorizontal 0.5\npane 0\npane 1\n\n0|session||\n1|detail||answer,system\n";
        app.restore_layout(legacy)
            .expect("an older file still loads");

        assert_eq!(app.layout.pane_count(), 2);
        assert_eq!(app.kind_in(0), Kind::Wall);
        assert_eq!(app.kind_in(1), Kind::Detail);
        assert!(app.tab_is_open(1, Kind::Wall));
        assert!(!app.tab_is_open(1, Kind::Answer));
        assert!(!app.tab_is_open(1, Kind::System));
        assert!(app.shells.is_empty(), "an older file has no terminals");

        // The next save writes the wider line without changing what it means.
        let upgraded = app.layout_preferences();
        assert!(upgraded.lines().all(|line| line.split('|').count() != 4));
        let mut reopened = App::new();
        reopened.restore_layout(&upgraded).unwrap();
        assert_eq!(reopened.layout_preferences(), upgraded);
        assert_eq!(reopened.kind_in(1), Kind::Detail);
        assert!(!reopened.tab_is_open(1, Kind::Answer));
    }

    #[test]
    fn unreadable_tab_entries_fall_back_to_the_older_fields() {
        let mut app = App::new();
        let mixed = "focus 0\nhorizontal 0.5\npane 0\npane 1\n\n0|session|||session,detail|0\n1|detail|||garbage,body|0\n";
        app.restore_layout(mixed)
            .expect("one unreadable strip must not cost the workspace");

        assert_eq!(app.layout.pane_count(), 2);
        assert_eq!(app.kind_in(0), Kind::Wall);
        assert_eq!(app.kind_in(1), Kind::Detail);
        assert!(app.tab_is_open(1, Kind::Wall));
        assert!(app.tab_is_open(1, Kind::Answer));

        // A line that is neither four nor six fields still rejects the file.
        assert!(app
            .restore_layout("focus 0\npane 0\n\n0|session|||\n")
            .is_none());
        assert_eq!(app.layout.pane_count(), 2);
    }

    #[test]
    fn repeated_relaunches_neither_duplicate_nor_lose_tabs() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let b = app.layout.focus();
        app.set_kind_in(b, Kind::Detail);
        open_terminal(&mut app, b);
        app.add_session_tab(b);
        let expected = (tab_tokens(&app, a), tab_tokens(&app, b));
        let mut saved = app.layout_preferences();

        for cycle in 0..4 {
            let mut next = App::new();
            next.restore_layout(&saved).unwrap();
            next.open_restored_terminals();
            assert_eq!(tab_tokens(&next, a), expected.0, "cycle {cycle}");
            assert_eq!(tab_tokens(&next, b), expected.1, "cycle {cycle}");
            let resaved = next.layout_preferences();
            assert_eq!(resaved, saved, "cycle {cycle} must be idempotent");
            saved = resaved;
        }
    }

    #[test]
    fn panel_tabs_survive_a_relaunch() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let b = app.layout.focus();
        app.split_focused(Dir::Vertical);
        let c = app.layout.focus();

        // Panel A: [Session] [Detail], Detail active.
        app.set_kind_in(a, Kind::Detail);
        // Panel B: [Detail] [Terminal] [Terminal], the second Terminal active.
        let first = match app.kind_in(b) {
            Kind::Shell(id) => Kind::Shell(id),
            other => panic!("the split shell tab is missing: {other:?}"),
        };
        app.set_kind_in(b, Kind::Detail);
        let second = open_terminal(&mut app, b);
        assert_ne!(first, second);
        // Panel C: [Session] [Detail], Session active.
        app.set_kind_in(c, Kind::Detail);
        app.set_kind_in(c, Kind::Wall);

        let expected: Vec<_> = [a, b, c]
            .into_iter()
            .map(|pane| (tab_tokens(&app, pane), active_token(&app, pane)))
            .collect();
        assert_eq!(
            expected[0],
            (
                // A pane that was never split keeps every default tab open.
                ["session", "detail", "answer", "system"]
                    .map(str::to_owned)
                    .to_vec(),
                "detail".to_owned()
            )
        );
        assert_eq!(
            expected[1],
            (
                vec![
                    "detail".to_owned(),
                    "terminal".to_owned(),
                    "terminal".to_owned()
                ],
                "terminal".to_owned()
            ),
            "two terminals and Detail, in strip order"
        );
        assert_eq!(
            expected[2],
            (
                vec![
                    "session".to_owned(),
                    "detail".to_owned(),
                    "terminal".to_owned()
                ],
                "session".to_owned()
            ),
            "an inactive terminal tab still belongs to its pane"
        );

        let saved = app.layout_preferences();
        let mut reopened = App::new();
        reopened
            .restore_layout(&saved)
            .expect("the saved layout loads");
        reopened.open_restored_terminals();

        let actual: Vec<_> = [a, b, c]
            .into_iter()
            .map(|pane| (tab_tokens(&reopened, pane), active_token(&reopened, pane)))
            .collect();
        assert_eq!(actual, expected, "every panel comes back tab for tab");
        assert_eq!(reopened.layout_preferences(), saved);
    }

    #[test]
    fn enter_accepts_quit_confirmation() {
        let mut app = App::new();
        app.confirm_quit = true;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
        assert!(app.quit);
        assert!(!app.confirm_quit);
    }

    #[test]
    fn named_presets_round_trip_and_restore_geometry() {
        let mut app = App::new();
        app.choose_layout(1);
        let columns = app.current_layout_preferences();
        app.choose_layout(4);
        app.handle_paste("My columns");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
        app.choose_layout(0);
        let saved = app.layout_preferences();
        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        assert_eq!(reopened.layout_preferences(), saved);
        reopened.choose_layout(4);
        assert_eq!(reopened.current_layout_preferences(), columns);
        assert_eq!(reopened.layout_presets.len(), 1);
        for index in 0..4 {
            reopened.choose_layout(index);
            assert_eq!(reopened.layout.pane_count(), [1, 2, 2, 3][index]);
        }
    }

    #[test]
    fn layout_preferences_restore_splits_focus_and_panel_tabs() {
        use crate::bsp::Dir;

        let mut original = App::new();
        original.open_prompt_workspace();
        original.split_focused(Dir::Horizontal);
        let focused = original.layout.focus();
        original.nudge_focused(1);
        original.set_kind(pane::Kind::Wall);
        original.close_focused_tab();
        original.add_session_tab(focused);
        let saved = original.layout_preferences();

        let path =
            std::env::temp_dir().join(format!("gevh-layout-test-{}.conf", std::process::id()));
        crate::appearance::save_preferences(&path, &saved).unwrap();
        let mut reopened = App::new();
        reopened
            .restore_layout(&std::fs::read_to_string(&path).unwrap())
            .unwrap();
        // Shells are processes, so a restored layout asks for them and this step starts them.
        reopened.open_restored_terminals();
        std::fs::remove_file(path).unwrap();

        assert_eq!(reopened.layout_preferences(), saved);
        assert_eq!(reopened.layout.focus(), focused);
        assert_eq!(reopened.kind(), pane::Kind::SessionTab(1));
        assert!(!reopened.tab_is_open(focused, pane::Kind::Wall));
        assert!(reopened.restore_layout("focus 0\npane 1\n").is_none());
        assert_eq!(reopened.layout_preferences(), saved);
        reopened.split_focused(Dir::Vertical);
        assert_ne!(reopened.layout.focus(), focused);
        assert_eq!(
            reopened.layout.pane_count(),
            original.layout.pane_count() + 1
        );
    }

    /// Pane 0 must be the wall from the first frame and stay that way through every way a session
    /// can be reset. This is the bug where the wall vanished and only the panes were left.
    #[test]
    fn the_wall_pane_survives_a_restart() {
        let mut app = App::new();
        assert_eq!(app.kind_in(0), pane::Kind::Wall, "fresh app shows the wall");
        app.restart_session(Mode::Stress);
        assert_eq!(
            app.kind_in(0),
            pane::Kind::Wall,
            "stress mode keeps the wall"
        );
        app.restart_session(Mode::Live);
        assert_eq!(
            app.kind_in(0),
            pane::Kind::Wall,
            "restart by `r` keeps the wall"
        );
    }

    #[test]
    fn clicking_a_wall_node_updates_the_detail_pane_in_place() {
        use ratatui::backend::TestBackend;

        let mut app = App::new();
        app.restart_session(Mode::Stress);
        assert!(app.shells.is_empty());
        let detail = app
            .layout
            .split(0, crate::bsp::Dir::Horizontal, 0.62)
            .unwrap();
        app.set_kind_in(detail, pane::Kind::Detail);
        assert_eq!(app.layout.pane_count(), 2);
        let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 34)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let (event, rect) = app.hits.blocks[0];

        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );

        assert_eq!(app.view().sel, Some(event));
        assert_eq!(app.kind_in(0), pane::Kind::Wall);
        assert_eq!(app.kind_in(detail), pane::Kind::Detail);
        assert_eq!(app.layout.focus(), 0);
        let marker = format!("#{} ", app.events()[event].id);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains(&marker));
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn simulation_waits_for_a_nonempty_request_and_resets_to_idle() {
        let mut app = App::new();
        assert!(app.events().is_empty());
        assert!(app.next_wakeup().is_none());
        assert!(!app.advance_session(60_000));
        assert_eq!(app.clock_ms, 0);
        app.set_kind(pane::Kind::System);
        app.handle_paste("   ");
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        app.handle_key(enter, 20);
        assert!(!app.session_started);
        assert!(app.events().is_empty());
        app.handle_paste("Explain this change");
        app.handle_key(enter, 20);
        assert!(app.session_started);
        assert!(app.next_wakeup().is_some());
        assert_eq!(app.events().last().unwrap().kind, data::Kind::Question);
        app.advance_session(15_000);
        assert_eq!(app.events().last().unwrap().kind, data::Kind::Answer);
        app.restart_session(Mode::Live);
        assert!(app.events().is_empty());
        assert!(!app.advance_session(60_000));
        assert!(app.next_wakeup().is_none());
    }

    #[test]
    fn demo_question_stops_context_and_reveals_its_answer() {
        let mut app = App::new();
        app.open_prompt_workspace();
        let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 34)).unwrap();

        app.session_started = true;
        app.advance_session(6499);
        assert_eq!(app.events()[0].status_at(app.clock_ms), Status::Running);
        assert!(app.answer_event().is_none());

        app.advance_session(1);
        let (prompt, answer) = data::demo_question(0x5EED);
        app.submit_question(
            prompt.into(),
            Question {
                source: QuestionSource::Demo,
                answer,
            },
        );
        assert_eq!(app.events()[0].status_at(app.clock_ms), Status::Cancelled);
        assert_eq!(app.events().last().unwrap().kind, data::Kind::Question);
        let event = app.answer_event().unwrap();
        let answer = event.question.as_ref().unwrap();
        assert_eq!(answer.source, QuestionSource::Demo);
        let remaining = event.end_ms() - app.clock_ms;
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(terminal
            .backend()
            .to_string()
            .contains("Waiting for a reply"));
        app.advance_session(remaining);
        assert_eq!(app.events().last().unwrap().kind, data::Kind::Answer);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("Prototype answer"));
        assert_eq!(app.kind_in(0), pane::Kind::Wall);
        assert!(app.next_wakeup().is_none());
    }

    #[test]
    fn overlapping_requests_keep_separate_answer_bricks() {
        let mut app = App::new();
        let submit = |app: &mut App, title: &str| {
            app.submit_question(
                title.into(),
                Question {
                    source: QuestionSource::User,
                    answer: data::prototype_answer(),
                },
            )
        };
        let first = submit(&mut app, "First");
        app.advance_session(200);
        let second = submit(&mut app, "Second");
        for request in [first, second] {
            let event = &app.session.events[request];
            let id = event.id;
            let contexts: Vec<_> = app
                .session
                .events
                .iter()
                .filter(|event| event.parent == Some(id) && event.kind == data::Kind::Context)
                .collect();
            assert!((9..=15).contains(&contexts.len()));
            assert!(contexts
                .windows(2)
                .all(|pair| pair[0].start_ms < pair[1].start_ms));
            assert!(contexts
                .iter()
                .all(|context| context.start_ms > event.start_ms
                    && context.dur_ms > 0
                    && context.end_ms() <= event.end_ms()));
        }
        assert_eq!(app.events().last().unwrap().kind, data::Kind::Question);
        app.advance_session(15_000);
        for request in [first, second] {
            let id = app.events()[request].id;
            let answer = app
                .events()
                .iter()
                .position(|event| event.parent == Some(id) && event.kind == data::Kind::Answer)
                .unwrap();
            app.view_mut().sel = Some(answer);
            assert_eq!(app.answer_event().unwrap().id, id);
        }
        assert!(app.next_wakeup().is_none());
    }

    #[test]
    fn ctrl_backspace_deletes_the_previous_request_word_and_encodes_shell_erase() {
        let mut app = App::new();
        app.set_kind(pane::Kind::System);
        app.handle_paste("first café  tail");
        app.prompt.cursor = "first café  ".chars().count();
        let erase_word = KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL);
        app.handle_key(erase_word, 5);
        assert_eq!(app.prompt.text.iter().collect::<String>(), "first tail");
        assert_eq!(app.prompt.cursor, 6);
        app.handle_key(erase_word, 5);
        app.handle_key(erase_word, 5);
        assert_eq!(app.prompt.text.iter().collect::<String>(), "tail");
        assert_eq!(app.prompt.cursor, 0);
    }

    #[test]
    fn system_prompt_adds_a_question_brick_and_keeps_the_editor_open() {
        let mut app = App::new();
        app.set_kind(pane::Kind::System);
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        app.handle_key(enter, 5);
        assert!(app.answer_event().is_none());

        app.handle_paste("What\nchanged?");
        app.handle_key(enter, 5);
        assert!(app.prompt.text.is_empty());
        assert_eq!(app.kind(), pane::Kind::System);
        let event = app.answer_event().unwrap();
        assert_eq!(event.title, "What changed?");
        assert_eq!(event.status_at(app.clock_ms), Status::Running);
        assert_eq!(
            event.question.as_ref().unwrap().source,
            QuestionSource::User
        );
        assert_eq!(app.events().last().unwrap().id, event.id);
    }

    #[test]
    fn detail_scrollbar_drags_to_both_ends_and_hides_when_content_fits() {
        let mut app = App::new();
        app.open_prompt_workspace();
        app.set_kind(pane::Kind::System);
        app.handle_paste("What changed?");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 5);
        app.advance_session(15_000);
        app.set_kind(pane::Kind::Detail);
        let mut terminal = ratatui::Terminal::new(TestBackend::new(80, 16)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();

        let bar = app.hits.detail_scrollbars[0];
        assert_eq!(bar.thumb.y, bar.track.y);
        assert_eq!(
            terminal.backend().buffer()[(bar.thumb.x, bar.thumb.y)].symbol(),
            "█"
        );
        let mut mouse = |kind, column, row| {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                },
                5,
            );
        };
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            bar.thumb.x,
            bar.thumb.bottom() - 1,
        );
        mouse(
            MouseEventKind::Drag(MouseButton::Left),
            0,
            bar.track.bottom(),
        );
        assert_eq!(app.details[&bar.pane].viewport.scroll, bar.max_scroll);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert_eq!(
            app.hits.detail_scrollbars[0].thumb.bottom(),
            bar.track.bottom()
        );

        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Drag(MouseButton::Left),
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );
        assert_eq!(app.details[&bar.pane].viewport.scroll, 0);
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );
        assert!(app.detail_scroll_drag.is_none());

        let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 100)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(app.hits.detail_scrollbars.is_empty());
    }

    #[test]
    fn detail_shows_context_and_keeps_the_model_answer_in_a() {
        let mut app = App::new();
        app.open_prompt_workspace();
        app.set_kind(pane::Kind::System);
        app.handle_paste("What changed?");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 5);
        app.advance_session(15_000);
        app.set_kind(pane::Kind::Detail);
        let detail = app.layout.focus();
        let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 34)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();

        let (_, rect) = app
            .hits
            .pane_rects
            .iter()
            .find(|(id, _)| *id == detail)
            .unwrap();
        let buffer = terminal.backend().buffer();
        let context = (rect.y..rect.bottom())
            .map(|y| {
                (rect.x..rect.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(context.contains("Model context"));
        assert!(context.contains("User prompt"));
        assert!(context.contains("Edit"));
        assert!(context.contains("Clean"));
        assert!(context.contains("Restore"));
        assert!(!context.contains("Prompt received"));
        assert!(terminal.backend().to_string().contains("Prompt received"));
    }
}

#[cfg(test)]
mod playback_tests;

#[cfg(test)]
mod viewport_tests {
    use super::*;
    use crate::bsp::{Dir, PaneId};
    use pane::Kind;
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn imported_reprojection_tracks_selection_scroll_follow_and_pin() {
        use crate::session::{Ingestor, Kind as ActivityKind};
        let mut r =
            Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
        r.push(br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"start"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":"checking"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x"}}
{"type":"token_usage_record","payload":{"response_id":"a","usage":{}}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"end"}}
"#);
        let mut s = r.finish();
        assert_eq!(s.activities[1].kind, ActivityKind::Assistant);
        let ids: Vec<_> = s.execution().map(|a| a.id.clone()).collect();
        let links = std::mem::take(&mut s.activities[1].links);
        let mut app = App::from_session(s);
        app.refresh_layout(app.view().id(), 3);
        app.view_mut().sel = Some(2);
        app.toggle_detail_pin(0);
        app.view_mut().sel = Some(1);
        app.view_mut().scroll = 1;
        app.prepare_detail(1).viewport.scroll = 7;
        app.imported.as_mut().unwrap().activities[1].links = links;
        app.sync_wall();
        assert_eq!(app.view().sel, Some(2));
        assert_eq!(app.view().scroll, 2);
        assert_eq!(app.detail_event_index(0), Some(1));
        assert_eq!(app.detail_id(0), Some(DetailId::Imported(ids[2].clone())));
        assert_eq!(app.detail_id(1), Some(DetailId::Imported(ids[1].clone())));
        assert_eq!(app.prepare_detail(1).viewport.scroll, 7);
        assert_eq!(&app.wall_ids[3..], &ids[3..]);
        app.refresh_layout(app.view().id(), 6);
        assert_eq!(app.view().scroll, 1);
        app.refresh_layout(app.view().id(), 3);
        assert_eq!(app.view().scroll, 2);
        app.toggle_detail_pin(0);
        assert_eq!(app.detail_id(0), app.detail_id(1));
        assert!(app
            .imported
            .as_ref()
            .unwrap()
            .execution()
            .map(|a| &a.id)
            .eq(&ids));
    }

    #[test]
    fn imported_codex_navigation_and_pin() {
        let session =
            crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let mut app = App::from_session(session);
        assert_eq!(app.view().slots, 169);
        assert_eq!(app.next_wakeup(), None);
        assert!(app.events().is_empty());
        let mut terminal = Terminal::new(TestBackend::new(64, 18)).unwrap();
        frame(&mut app, &mut terminal);
        for i in 1..app.view().slots {
            key(&mut app, KeyCode::Right);
            assert_eq!(app.view().sel, Some(i));
        }
        frame(&mut app, &mut terminal);
        assert!(
            app.view().scroll > 0
                && app
                    .hits
                    .blocks
                    .iter()
                    .any(|(i, _)| *i == app.view().slots - 1)
        );
        key(&mut app, KeyCode::Home);
        frame(&mut app, &mut terminal);
        let (i, area) = *app
            .hits
            .blocks
            .iter()
            .find(|(i, _)| {
                app.imported
                    .as_ref()
                    .unwrap()
                    .resolve(&app.wall_ids[*i])
                    .unwrap()
                    .kind
                    == crate::session::Kind::Tool
            })
            .unwrap();
        click(&mut app, area);
        assert_eq!(app.view().sel, Some(i));
        key(&mut app, KeyCode::Enter);
        frame(&mut app, &mut terminal);
        let session = app.imported.as_ref().unwrap();
        let id = app.wall_ids[i].clone();
        let native = session.execution().position(|a| a.id == id).unwrap();
        assert!(body_text(&app, &terminal, 0).contains("sample input 17"));
        assert!(
            crate::execution::metadata(session, &session.activities[native])
                .iter()
                .any(|line| line.to_string().contains(&id))
        );
        key(&mut app, KeyCode::Char('p'));
        app.view_mut().sel = Some(3);
        app.imported.as_mut().unwrap().activities.swap(native, 4);
        app.sync_wall();
        frame(&mut app, &mut terminal);
        assert_eq!(app.detail_event_index(0), Some(4));
        assert!(body_text(&app, &terminal, 0).contains("sample input 17"));
        assert_eq!(app.imported.as_ref().unwrap().activities[4].id, id);
        key(&mut app, KeyCode::Char('p'));
        assert_eq!(app.detail_event_index(0), Some(3));
        assert!(app.hits.file_links.is_empty());
    }

    #[test]
    fn imported_inference_slots_follow_and_pin_by_round() {
        let session = crate::session::import(
            "gev",
            std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
        )
        .unwrap();
        let mut app = App::from_session(session);
        app.open_prompt_workspace();
        let detail = *app
            .kinds
            .iter()
            .find(|(_, k)| **k == Kind::Detail)
            .unwrap()
            .0;
        let mut terminal = Terminal::new(TestBackend::new(112, 24)).unwrap();
        frame(&mut app, &mut terminal);
        let slots = app.hits.blocks.clone();
        assert_eq!(slots.len(), 3);
        let dot = slots[2].1;
        assert_eq!((dot.width, dot.height), (3, 1));
        assert_eq!(
            terminal.backend().buffer()[(dot.x + 1, dot.y)].symbol(),
            "●"
        );
        click(&mut app, dot); // Padding still belongs to the dot.
        frame(&mut app, &mut terminal);
        assert_eq!(app.view().sel, Some(2));
        assert!(body_text(&app, &terminal, detail).contains("#3 Model inference  done"));
        app.toggle_detail_pin(detail);
        key(&mut app, KeyCode::Left);
        key(&mut app, KeyCode::Left);
        frame(&mut app, &mut terminal);
        assert_eq!(app.view().sel, Some(0));
        assert_eq!(app.hits.blocks, slots);
        assert_eq!(
            app.detail_id(detail),
            Some(DetailId::Imported(app.wall_ids[2].clone()))
        );
        assert!(body_text(&app, &terminal, detail).contains("#3 Model inference"));
        app.toggle_detail_pin(detail);
        frame(&mut app, &mut terminal);
        let text = body_text(&app, &terminal, detail);
        assert!(text.contains("#1 Model inference  done") && text.contains("first token 3 ms"));
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            dot.x + 1,
            dot.y,
        );
        assert_eq!(app.view().sel, Some(2));
    }

    #[test]
    fn imported_gev_workspace_and_shell() {
        let session = crate::session::import(
            "gev",
            std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
        )
        .unwrap();
        let mut app = App::from_session(session);
        app.open_prompt_workspace();
        let saved = app.layout_preferences();
        app.choose_layout(0);
        app.restore_layout(&saved).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
        frame(&mut app, &mut terminal);
        assert_eq!(app.hits.blocks.len(), 3);
        let area = app.hits.blocks[1].1;
        click(&mut app, area);
        frame(&mut app, &mut terminal);
        let detail = *app
            .kinds
            .iter()
            .find(|(_, kind)| **kind == Kind::Detail)
            .unwrap()
            .0;
        let text = body_text(&app, &terminal, detail);
        assert!(
            text.contains("Retrieval")
                && text.contains("fixture data")
                && !text.contains("Parent · Recorded")
        );
        assert!(app.hits.file_links.is_empty());
        let area = app
            .hits
            .text_areas
            .iter()
            .find(|a| a.pane == detail)
            .unwrap()
            .rect;
        for (kind, x) in [
            (MouseEventKind::Down(MouseButton::Left), area.x),
            (MouseEventKind::Drag(MouseButton::Left), area.x + 11),
            (MouseEventKind::Up(MouseButton::Left), area.x + 11),
        ] {
            mouse(&mut app, kind, x, area.y);
            frame(&mut app, &mut terminal);
        }
        assert!(app.take_selection_copy().unwrap().contains("Retrieval"));
        let toggle = app
            .hits
            .metadata_buttons
            .iter()
            .find(|(p, _)| *p == detail)
            .unwrap()
            .1;
        click(&mut app, toggle);
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, detail).contains("Parent · Recorded"));
        key(&mut app, KeyCode::Enter);
        frame(&mut app, &mut terminal);
        assert!(!body_text(&app, &terminal, detail).contains("Parent · Recorded"));
        app.layout.set_focus(0);
        for code in ['s', 'r', 'o'] {
            key(&mut app, KeyCode::Char(code))
        }
        app.set_kind(Kind::System);
        app.handle_paste("ignored");
        assert!(app.prompt.text.is_empty());
        assert_eq!(app.kind(), Kind::Wall);
        assert_eq!(app.view().slots, 3);
        app.try_open_shell(&crate::shell::executable()).unwrap();
        assert!(app.kind_is_shell());
        frame(&mut app, &mut terminal);
        app.close_focused_tab();
        assert!(app.shells.is_empty());
        assert_eq!(app.view().sel, Some(1));
        assert_eq!(app.next_wakeup(), None);
    }

    fn app_with_events(count: usize) -> App {
        let mut app = App::new();
        app.session = Session::generate_stress(count);
        app.arrived = count;
        app.clock_ms = app.session.total_ms;
        for (index, event) in app.session.events.iter_mut().enumerate() {
            event.title = format!("Brick {index}");
            event.output = (0..48)
                .map(|row| {
                    format!("Brick {index}, context row {row} with wrapping at narrow widths")
                })
                .collect();
        }
        app.view_mut().sel = Some(0);
        app
    }

    fn two_panes(app: &mut App, kind: Kind) -> (PaneId, PaneId) {
        let left = app.layout.focus();
        let right = app.layout.split(left, Dir::Horizontal, 0.67).unwrap();
        app.set_kind_in(left, kind);
        app.set_kind_in(right, kind);
        app.layout.set_focus(left);
        (left, right)
    }

    // L4.0b: every open Session tab owns its view, so two panels or two tabs inspect
    // independently. Identities are allocated per (pane, tab) and dropped with the tab,
    // never derived from a pane's position or from the tab that currently has focus.
    #[test]
    fn each_session_tab_and_pane_owns_a_distinct_session_view() {
        let session =
            crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let mut app = App::from_session(session);
        let wall = app
            .view_id(0, None)
            .expect("pane 0 opens on its Session tab");
        assert_eq!(app.views.len(), 1);

        app.add_session_tab(0);
        let first_extra = app.view_id(0, Some(1)).unwrap();
        app.add_session_tab(0);
        let second_extra = app.view_id(0, Some(2)).unwrap();
        assert!(
            wall != first_extra && first_extra != second_extra && second_extra != wall,
            "every Session tab has its own view"
        );

        let (left, right) = two_panes(&mut app, Kind::Wall);
        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();
        assert_eq!(left_view, wall, "the first pane keeps its Session view");
        assert_ne!(right_view, wall, "a split pane does not share its view");
        assert_ne!(left_view, right_view);
        assert_eq!(app.view_id(0, Some(1)), Some(first_extra));
        assert_eq!(app.view_id(0, Some(2)), Some(second_extra));

        // Closing a Session tab takes its view with it and leaves the others untouched.
        app.layout.set_focus(left);
        app.set_kind_in(left, Kind::SessionTab(2));
        app.toggle_wall_in(second_extra);
        assert!(app.views.get(second_extra).in_context);
        app.close_focused_tab();
        assert_eq!(app.view_id(left, Some(2)), None);
        assert!(!app.views.contains(second_extra));
        assert_eq!(app.view_id(left, Some(1)), Some(first_extra));
        assert!(!app.views.get(first_extra).in_context);

        // Closing a pane takes every view it owned, and no other pane's.
        app.layout.set_focus(right);
        app.close_focused_pane();
        assert!(!app.views.contains(right_view));
        assert!(app.views.contains(left_view));
        assert!(app.views.contains(first_extra));
    }

    // Two panels showing Execution and Context in the same frame, each at its own
    // width, with each view's slot count and geometry matching the mode it draws.
    #[test]
    fn two_panes_render_different_modes_in_one_frame() {
        let session =
            crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let mut app = App::from_session(session);
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        frame(&mut app, &mut terminal);

        // The right pane switches itself to Context through its own mode control.
        let button = app
            .hits
            .mode_buttons
            .iter()
            .find(|(pane, _)| *pane == right)
            .unwrap()
            .1;
        click(&mut app, button);
        frame(&mut app, &mut terminal);

        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();
        assert_ne!(left_view, right_view);
        assert!(
            !app.views.get(left_view).in_context,
            "the left pane kept Execution"
        );
        assert!(
            app.views.get(right_view).in_context,
            "the right pane shows Context"
        );
        assert_ne!(app.wall_ids.len(), app.context.count);
        assert_eq!(app.views.get(left_view).slots, app.wall_ids.len());
        assert_eq!(app.views.get(right_view).slots, app.context.count);

        let body = |pane: PaneId| {
            app.hits
                .wall_bodies
                .iter()
                .find(|(id, _)| *id == pane)
                .unwrap()
                .1
        };
        assert_ne!(body(left).width, body(right).width);
        assert_eq!(app.views.get(left_view).flow.width, body(left).width);
        assert_eq!(app.views.get(right_view).flow.width, body(right).width);
        assert_eq!(
            app.views.get(left_view).flow.count,
            app.views.get(left_view).slots
        );
        assert_eq!(
            app.views.get(right_view).flow.count,
            app.views.get(right_view).slots
        );

        // Context numbers its rows and indexes slots past the Execution projection.
        let context_text = body_text(&app, &terminal, right);
        assert!(context_text.contains("01"), "{context_text}");
        assert!(app
            .hits
            .blocks
            .iter()
            .any(|(slot, _)| *slot >= app.wall_ids.len()));
        assert!(app
            .hits
            .blocks
            .iter()
            .all(|(slot, _)| *slot < app.context.count));

        // Leaving Context on the right leaves the left pane where it was.
        click(&mut app, button);
        frame(&mut app, &mut terminal);
        assert!(!app.views.get(right_view).in_context);
        assert_eq!(app.views.get(right_view).slots, app.wall_ids.len());
        assert!(!app.views.get(left_view).in_context);
        assert_eq!(app.views.get(left_view).slots, app.wall_ids.len());
    }

    // Two Session tabs in one pane, each with its own mode, restored on switch.
    #[test]
    fn two_session_tabs_in_one_pane_keep_their_own_modes() {
        let session =
            crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let mut app = App::from_session(session);
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        frame(&mut app, &mut terminal);
        app.add_session_tab(0);
        frame(&mut app, &mut terminal);

        let wall = app.view_id(0, None).unwrap();
        let extra = app.view_id(0, Some(1)).unwrap();
        assert_ne!(wall, extra);

        // S1 opens on Execution; only it switches to Context.
        let button = app
            .hits
            .mode_buttons
            .iter()
            .find(|(pane, _)| *pane == 0)
            .unwrap()
            .1;
        click(&mut app, button);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(extra).in_context);
        assert_eq!(app.views.get(extra).slots, app.context.count);
        assert!(
            !app.views.get(wall).in_context,
            "the pane's Session tab kept Execution"
        );
        assert_eq!(app.views.get(wall).slots, app.wall_ids.len());

        let tab = |app: &App, kind: Kind| {
            app.hits
                .tabs
                .iter()
                .find(|(tab, pane, _)| *tab == kind && *pane == 0)
                .unwrap()
                .2
        };
        // Switching away and back restores each tab's own mode.
        let wall_tab = tab(&app, Kind::Wall);
        click(&mut app, wall_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(0), Kind::Wall);
        assert!(!app.views.get(wall).in_context);
        assert!(app.views.get(extra).in_context);

        let extra_tab = tab(&app, Kind::SessionTab(1));
        click(&mut app, extra_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(0), Kind::SessionTab(1));
        assert!(
            app.views.get(extra).in_context,
            "S1 came back showing Context"
        );
        assert_eq!(app.views.get(extra).slots, app.context.count);
        assert_eq!(app.views.get(extra).flow.count, app.context.count);
        assert_eq!(app.views.get(wall).flow.count, app.wall_ids.len());
    }

    // New evidence reindexes every view once, without resetting an independent
    // inspection position, and each view re-lays out at its own pane's width.
    #[test]
    fn a_session_update_reindexes_every_view_without_moving_its_position() {
        use crate::session::Ingestor;
        let first = br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"start"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":"checking"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x"}}
"#;
        let second =
            br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"end"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"y"}}
"#;
        let ingest = |batches: &[&[u8]]| {
            let mut reader =
                Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
            for batch in batches {
                reader.push(batch);
            }
            reader.finish()
        };
        let mut app = App::from_session(ingest(&[first]));
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        frame(&mut app, &mut terminal);
        let button = app
            .hits
            .mode_buttons
            .iter()
            .find(|(pane, _)| *pane == right)
            .unwrap()
            .1;
        click(&mut app, button);
        frame(&mut app, &mut terminal);

        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();
        assert!(app.views.get(right_view).in_context);
        let execution_id = app
            .views
            .get(left_view)
            .sel
            .map(|slot| app.wall_ids[slot].clone())
            .expect("the Execution view has a selection");
        let context_slot = app
            .views
            .get(right_view)
            .sel
            .expect("the Context view has a selection");
        let context_id = app.slot_id(right_view, context_slot);

        let updated = ingest(&[first, second]);
        let expected = (crate::execution::wall_order(&updated).len(), {
            let context = crate::context::Context::new(&updated);
            context.count
        });
        app.imported = Some(updated);
        app.sync_wall();

        assert_eq!(app.wall_ids.len(), expected.0);
        assert_eq!(app.context.count, expected.1);
        assert_eq!(app.views.get(left_view).slots, app.wall_ids.len());
        assert_eq!(app.views.get(right_view).slots, app.context.count);
        assert_eq!(
            app.views
                .get(left_view)
                .sel
                .map(|slot| app.wall_ids[slot].clone()),
            Some(execution_id),
            "the Execution view kept the activity it was inspecting"
        );
        assert_eq!(
            app.views
                .get(right_view)
                .sel
                .map(|slot| app.slot_id(right_view, slot)),
            Some(context_id),
            "the Context view kept the occurrence it was inspecting"
        );

        // Both views re-lay out for the pane that draws them, not for a shared width.
        frame(&mut app, &mut terminal);
        let body = |pane: PaneId| {
            app.hits
                .wall_bodies
                .iter()
                .find(|(id, _)| *id == pane)
                .unwrap()
                .1
        };
        assert_ne!(body(left).width, body(right).width);
        assert_eq!(app.views.get(left_view).flow.width, body(left).width);
        assert_eq!(app.views.get(right_view).flow.width, body(right).width);
        assert_eq!(
            app.views.get(left_view).flow.count,
            app.views.get(left_view).slots
        );
        assert_eq!(
            app.views.get(right_view).flow.count,
            app.views.get(right_view).slots
        );
    }

    // The intended default for an unpinned Detail: the Session view input last reached.
    #[test]
    fn an_unpinned_detail_reads_the_session_view_input_last_reached() {
        let mut app = app_with_events(3);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let lower = app.layout.split(left, Dir::Vertical, 0.55).unwrap();
        app.set_kind_in(lower, Kind::Wall);
        app.layout.set_focus(lower);
        let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let block_in = |app: &App, pane: PaneId, nth: usize| {
            let body = app
                .hits
                .wall_bodies
                .iter()
                .find(|(id, _)| *id == pane)
                .unwrap()
                .1;
            app.hits
                .blocks
                .iter()
                .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
                .nth(nth)
                .unwrap()
                .1
        };

        let target = block_in(&app, lower, 1);
        click(&mut app, target);
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, right).contains("Brick 1"));
        assert!(body_text(&app, &terminal, left).contains("Brick 1"));

        let upper = app.layout.split(lower, Dir::Horizontal, 0.4).unwrap();
        app.set_kind_in(upper, Kind::Wall);
        frame(&mut app, &mut terminal);
        let target = block_in(&app, upper, 0);
        click(&mut app, target);
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, right).contains("Brick 0"));
        assert!(body_text(&app, &terminal, left).contains("Brick 0"));
        assert_eq!(app.detail_event_index(right), Some(0));
    }

    // Regression guard for the defect the first L4.0 port hit while building an
    // Execution tile: geometry built for one mode was indexed against the other
    // mode's projection. Both slot domains are asserted after every mode switch and
    // at two widths, so a view whose flow outlives its projection fails here.
    #[test]
    fn drawn_tiles_index_the_projection_of_the_mode_they_draw() {
        let session =
            crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let mut app = App::from_session(session);
        for (width, height) in [(140, 32), (72, 18)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for _ in 0..2 {
                for size in [Size::Small, Size::Compact] {
                    app.view_mut().size = size;
                    app.invalidate_wall_geometry();
                    frame(&mut app, &mut terminal);
                    assert_eq!(app.view().flow.count, app.view().slots);
                    for (slot, rect) in &app.hits.blocks {
                        if app.view().in_context {
                            assert!(*slot < app.context.count, "{width}x{height} ctx {slot}");
                        } else {
                            assert!(*slot < app.wall_ids.len(), "{width}x{height} exec {slot}");
                        }
                        assert!(rect.width > 0 && rect.height > 0);
                    }
                }
                app.toggle_wall();
            }
        }
    }

    // ---- L4.0c: independent navigation and input routing ----

    /// The wall body a pane drew: the rectangle its mouse events land in.
    fn wall_body(app: &App, pane: PaneId) -> Rect {
        app.hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == pane)
            .map(|(_, body)| *body)
            .unwrap_or_else(|| panic!("pane {pane} drew no Session wall"))
    }

    /// The slot and rectangle of the `nth` tile one pane drew, in draw order.
    fn tile(app: &App, pane: PaneId, nth: usize) -> (usize, Rect) {
        let body = wall_body(app, pane);
        app.hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .nth(nth)
            .copied()
            .unwrap_or_else(|| panic!("pane {pane} drew no Session tile {nth}"))
    }

    fn wheel(app: &mut App, kind: MouseEventKind, pane: PaneId) {
        let body = wall_body(app, pane);
        mouse(app, kind, body.x + 1, body.y + 1);
    }

    fn shift_wheel(app: &mut App, kind: MouseEventKind, pane: PaneId) {
        let body = wall_body(app, pane);
        app.handle_mouse(
            MouseEvent {
                kind,
                column: body.x + 1,
                row: body.y + 1,
                modifiers: KeyModifiers::SHIFT,
            },
            2,
        );
    }

    fn mode_button(app: &App, pane: PaneId) -> Rect {
        app.hits
            .mode_buttons
            .iter()
            .find(|(id, _)| *id == pane)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("pane {pane} drew no mode control"))
    }

    fn tab_rect(app: &App, pane: PaneId, kind: Kind) -> Rect {
        app.hits
            .tabs
            .iter()
            .find(|(tab, owner, _)| *tab == kind && *owner == pane)
            .map(|(_, _, rect)| *rect)
            .unwrap_or_else(|| panic!("pane {pane} drew no {kind:?} tab"))
    }

    fn imported_session() -> crate::session::Session {
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap()
    }

    // Two visible Session panels: selection, scrolling and Follow each belong to the
    // view of the pane that received the event, driven through real key and mouse
    // dispatch and asserted on the rendered walls.
    #[test]
    fn two_session_panels_navigate_selection_scroll_and_follow_independently() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let (left_view, right_view) = (
            app.view_id(left, None).unwrap(),
            app.view_id(right, None).unwrap(),
        );
        assert_ne!(left_view, right_view);
        assert_eq!(app.views.get(left_view).sel, Some(0));
        assert_eq!(app.views.get(right_view).sel, Some(0));

        // A click selects in the pane under the pointer, and only there.
        let (slot, target) = tile(&app, right, 4);
        assert_ne!(slot, 0);
        click(&mut app, target);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(right_view).sel, Some(slot));
        assert_eq!(app.views.get(left_view).sel, Some(0));

        // Arrow keys move the focused view one slot, leaving the other alone.
        key(&mut app, KeyCode::Right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(right_view).sel, Some(slot + 1));
        assert_eq!(app.views.get(left_view).sel, Some(0));

        // The wheel scrolls and drops Follow in the view it lands on.
        let scroll_before = app.views.get(right_view).scroll;
        wheel(&mut app, MouseEventKind::ScrollDown, right);
        wheel(&mut app, MouseEventKind::ScrollDown, right);
        frame(&mut app, &mut terminal);
        assert!(
            app.views.get(right_view).scroll > scroll_before,
            "the wheel did not scroll the pane it landed in"
        );
        assert!(!app.views.get(right_view).follow);
        assert_eq!(app.views.get(left_view).scroll, 0);
        assert_eq!(app.views.get(left_view).sel, Some(0));

        // Follow is per view: End engages it in one wall only.
        let lower = tile(&app, left, 2).1;
        click(&mut app, lower);
        frame(&mut app, &mut terminal);
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(left_view).follow);
        assert!(!app.views.get(right_view).follow);
        let right_scroll = app.views.get(right_view).scroll;
        key(&mut app, KeyCode::Home);
        frame(&mut app, &mut terminal);
        assert!(!app.views.get(left_view).follow);
        assert_eq!(app.views.get(left_view).scroll, 0);
        assert_eq!(app.views.get(right_view).scroll, right_scroll);
    }

    // Two Session tabs inside one pane: keys act on the tab on display, and each tab
    // comes back with the selection it had.
    #[test]
    fn two_session_tabs_in_one_panel_navigate_independently() {
        let mut app = app_with_events(6);
        let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
        frame(&mut app, &mut terminal);
        app.add_session_tab(0);
        frame(&mut app, &mut terminal);
        let wall_view = app.view_id(0, None).unwrap();
        let extra = app.view_id(0, Some(1)).unwrap();
        assert_eq!(app.kind_in(0), Kind::SessionTab(1));

        // S1 receives the keys; the pane's own Session tab keeps its position.
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(extra).sel, Some(1));
        assert_eq!(app.views.get(wall_view).sel, Some(0));

        // Switching to the Wall tab moves the keys to the Wall view.
        let wall_tab = tab_rect(&app, 0, Kind::Wall);
        click(&mut app, wall_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(0), Kind::Wall);
        key(&mut app, KeyCode::Right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(wall_view).sel, Some(1));
        assert_eq!(
            app.views.get(extra).sel,
            Some(1),
            "the hidden Session tab did not move"
        );

        // Coming back restores S1's own position, and keys act on it again.
        let extra_tab = tab_rect(&app, 0, Kind::SessionTab(1));
        click(&mut app, extra_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(0), Kind::SessionTab(1));
        assert_eq!(app.views.get(extra).sel, Some(1));
        key(&mut app, KeyCode::Right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(extra).sel, Some(2));
        assert_eq!(app.views.get(wall_view).sel, Some(1));
    }

    // Execution and Context in one frame, each navigating on its own: selection,
    // horizontal pan and the Detail source all follow the receiving view.
    #[test]
    fn execution_and_context_panes_navigate_and_pan_independently() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let (left_view, right_view) = (
            app.view_id(left, None).unwrap(),
            app.view_id(right, None).unwrap(),
        );

        // The left pane is the Detail source after a click in its wall.
        let first = tile(&app, left, 1).1;
        click(&mut app, first);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(left_view));

        // The right pane switches itself to Context with its own mode control.
        let mode = mode_button(&app, right);
        click(&mut app, mode);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(right_view).in_context);
        assert!(!app.views.get(left_view).in_context);

        // Context navigation happens in the Context pane only.
        let left_before = app.views.get(left_view).sel;
        key(&mut app, KeyCode::Right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(left_view).sel, left_before);
        assert_eq!(app.default_view_id(), Some(right_view));

        // A larger brick makes the Context row overflow its pane, so it can pan.
        key(&mut app, KeyCode::Char('t'));
        frame(&mut app, &mut terminal);
        let view = app.views.get(right_view);
        assert!(
            view.max_left() > 0,
            "longest {} per_row {}",
            view.flow.longest,
            view.flow.per_row
        );

        // Panning is input: the view it lands on becomes the Detail source.
        let left_tile = tile(&app, left, 1).1;
        click(&mut app, left_tile);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(left_view));
        shift_wheel(&mut app, MouseEventKind::ScrollLeft, right);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.default_view_id(),
            Some(right_view),
            "panning left the other view as the Detail source"
        );

        // Shift+wheel pans the Context view under the pointer, and only it.
        let context_slot = app.views.get(right_view).sel;
        shift_wheel(&mut app, MouseEventKind::ScrollRight, right);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(right_view).left > 0);
        assert!(app.views.get(right_view).context_panned);
        assert_eq!(app.views.get(right_view).sel, context_slot);
        assert_eq!(app.views.get(left_view).left, 0);
        assert_eq!(app.views.get(left_view).sel, left_before);
        assert_eq!(app.views.get(right_view).left_column(), {
            let left = app.views.get(right_view).left;
            assert!(left >= 3, "pan moved {left} occurrences");
            left
        });

        // A middle-button drag pans the same way and is input to that view too.
        let left_tile = tile(&app, left, 1).1;
        click(&mut app, left_tile);
        let body = wall_body(&app, right);
        let points = [(4, 2), (7, 2), (7, 2)];
        for (kind, (dx, dy)) in [
            (MouseEventKind::Down(MouseButton::Middle), points[0]),
            (MouseEventKind::Drag(MouseButton::Middle), points[1]),
            (MouseEventKind::Up(MouseButton::Middle), points[2]),
        ] {
            mouse(&mut app, kind, body.x + dx, body.y + dy);
        }
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.default_view_id(),
            Some(right_view),
            "a Context drag did not become the Detail source"
        );
        assert_eq!(app.views.get(left_view).left, 0);
    }

    // Brick size and Follow belong to one view; the other keeps its own.
    #[test]
    fn brick_size_and_follow_stay_per_view() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let (left_view, right_view) = (
            app.view_id(left, None).unwrap(),
            app.view_id(right, None).unwrap(),
        );
        let default_size = app.views.get(right_view).size;

        app.layout.set_focus(left);
        key(&mut app, KeyCode::Char('t'));
        frame(&mut app, &mut terminal);
        let sized = app.views.get(left_view).size;
        assert_ne!(sized, default_size);
        assert_eq!(app.views.get(right_view).size, default_size);
        assert_eq!(app.views.get(left_view).flow.size, sized);
        assert_eq!(app.views.get(right_view).flow.size, default_size);

        // The rendered walls show each view's own brick height.
        let heights = |pane: PaneId| {
            let body = wall_body(&app, pane);
            let mut seen: Vec<u16> = app
                .hits
                .blocks
                .iter()
                .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
                .map(|(_, rect)| rect.height)
                .collect();
            seen.sort_unstable();
            seen.dedup();
            seen
        };
        assert_eq!(heights(left), vec![sized.tile_h()]);
        assert_eq!(heights(right), vec![default_size.tile_h()]);

        // Follow ends up per view: one wall follows, the other stays parked.
        key(&mut app, KeyCode::End);
        app.layout.set_focus(right);
        key(&mut app, KeyCode::Home);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(left_view).follow);
        assert!(!app.views.get(right_view).follow);
        assert_eq!(app.views.get(right_view).scroll, 0);
    }

    // Everything a view decides about how it is shown and inspected. Two of these
    // must be equal when only one view was rendered or navigated.
    #[derive(Debug, PartialEq)]
    struct Inspection {
        mode: bool,
        size: Size,
        other_size: Size,
        sel: Option<usize>,
        scroll: usize,
        follow: bool,
        left: usize,
        panned: bool,
        slots: usize,
        anchor: Option<(DetailId, usize)>,
        saved: Option<SavedWall>,
        reveal: bool,
        flow: (u16, usize, usize),
    }

    fn inspection(app: &App, id: SessionViewId) -> Inspection {
        let view = app.views.get(id);
        Inspection {
            mode: view.in_context,
            size: view.size,
            other_size: view.other_size,
            sel: view.sel,
            scroll: view.scroll,
            follow: view.follow,
            left: view.left,
            panned: view.context_panned,
            slots: view.slots,
            anchor: view.wall_anchor.clone(),
            saved: view.other_wall.as_ref().cloned(),
            reveal: view.reveal_mapped,
            flow: (view.flow.width, view.flow.count, view.flow.rows),
        }
    }

    /// Selection, scroll and Follow: what a view remembers about where it is.
    fn position(app: &App, view: SessionViewId) -> (Option<usize>, usize, bool) {
        let view = app.views.get(view);
        (view.sel, view.scroll, view.follow)
    }

    /// A cell inside a pane's wall that no tile covers, so a click clears the
    /// selection instead of picking a tile.
    fn empty_cell(app: &App, pane: PaneId) -> (u16, u16) {
        let body = wall_body(app, pane);
        for y in body.top()..body.bottom() {
            for x in body.left()..body.right() {
                if !app
                    .hits
                    .blocks
                    .iter()
                    .any(|(_, rect)| rect.contains((x, y).into()))
                {
                    return (x, y);
                }
            }
        }
        panic!("pane {pane} has no empty wall cell")
    }

    fn identity(app: &App, view: SessionViewId) -> Option<DetailId> {
        app.views
            .get(view)
            .sel
            .filter(|&slot| slot < app.views.get(view).slots)
            .map(|slot| app.slot_id(view, slot))
    }

    // Rendering and ingestion are passive: they may re-index every view, but they
    // never move another view's inspection position or the Detail source.
    #[test]
    fn rendering_and_ingestion_leave_other_views_and_the_detail_source_alone() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        app.add_session_tab(left);
        let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
        frame(&mut app, &mut terminal);
        // S1 stays open but out of sight: the wall below is the pane's own Session tab.
        let wall_tab = tab_rect(&app, left, Kind::Wall);
        click(&mut app, wall_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(left), Kind::Wall);
        let left_view = app.view_id(left, None).unwrap();
        let extra = app.view_id(left, Some(1)).unwrap();
        let right_view = app.view_id(right, None).unwrap();

        // Three views with three different inspection states, all set by input.
        let (slot, rect) = tile(&app, left, 2);
        click(&mut app, rect);
        key(&mut app, KeyCode::Char('t'));
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        let mode = mode_button(&app, right);
        click(&mut app, mode);
        wheel(&mut app, MouseEventKind::ScrollDown, right);
        wheel(&mut app, MouseEventKind::ScrollDown, right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(right_view));
        let source = app.default_view_id();

        let before: Vec<(SessionViewId, Inspection)> = [left_view, extra, right_view]
            .into_iter()
            .map(|id| (id, inspection(&app, id)))
            .collect();
        assert!(before[0].1.sel.is_some() && before[2].1.mode);
        assert_ne!(before[0].1.size, before[2].1.size);
        assert!(before[0].1.follow && !before[2].1.follow);
        let _ = slot;

        // Two identical frames change nothing in any view, and keep the source.
        frame(&mut app, &mut terminal);
        frame(&mut app, &mut terminal);
        for (id, seen) in &before {
            assert_eq!(&inspection(&app, *id), seen, "rendering moved a view");
        }
        assert_eq!(app.default_view_id(), source, "rendering moved the source");
        assert!(app.detail_in_context());

        // Background ingestion re-indexes every view but keeps the source.
        let mut grown = app.imported.clone().unwrap();
        let mut reader = crate::session::Ingestor::new(
            "codex",
            std::path::Path::new("tests/fixtures/codex.jsonl"),
        )
        .unwrap();
        reader.push(
            br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"more"}}
"#,
        );
        let extra_session = reader.finish();
        grown.activities.extend(extra_session.activities);
        app.imported = Some(grown);
        app.sync_wall();
        assert_eq!(app.default_view_id(), source, "ingestion moved the source");
        assert!(app.detail_in_context());

        // A geometry refresh of one view is local: the others are untouched.
        let survivors: Vec<(SessionViewId, Inspection)> = [left_view, extra]
            .into_iter()
            .map(|id| (id, inspection(&app, id)))
            .collect();
        app.refresh_view_geometry(right_view);
        for (id, seen) in &survivors {
            assert_eq!(
                &inspection(&app, *id),
                seen,
                "geometry refresh reached a view"
            );
        }
        assert_eq!(app.default_view_id(), source);
    }

    // Each view's saved position for the other display mode survives the toggle.
    #[test]
    fn switching_display_mode_restores_each_views_saved_position() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();
        let right_before = inspection(&app, right_view);

        // Left parks its Execution wall above the end, with nothing selected, so the
        // saved position is exact rather than a subject mapped into the other mode.
        let empty = empty_cell(&app, left);
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            empty.0,
            empty.1,
        );
        wheel(&mut app, MouseEventKind::ScrollDown, left);
        wheel(&mut app, MouseEventKind::ScrollDown, left);
        frame(&mut app, &mut terminal);
        let execution_position = position(&app, left_view);
        assert_eq!(execution_position.0, None);
        assert!(execution_position.1 > 0);
        assert!(!execution_position.2);

        // Context has a position of its own.
        let mode = mode_button(&app, left);
        click(&mut app, mode);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(left_view).in_context);
        let context_empty = empty_cell(&app, left);
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            context_empty.0,
            context_empty.1,
        );
        wheel(&mut app, MouseEventKind::ScrollDown, left);
        frame(&mut app, &mut terminal);
        let context_position = position(&app, left_view);
        assert_eq!(context_position.0, None);
        assert!(context_position.1 > 0);
        assert!(!context_position.2);

        // Execution comes back at the position it was left in.
        click(&mut app, mode);
        frame(&mut app, &mut terminal);
        assert!(!app.views.get(left_view).in_context);
        assert_eq!(position(&app, left_view), execution_position);

        // Context comes back at its own position.
        click(&mut app, mode);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(left_view).in_context);
        assert_eq!(position(&app, left_view), context_position);

        // None of that reached the other pane.
        assert_eq!(inspection(&app, right_view), right_before);
    }

    // Panel widths, a divider drag and panel zoom each re-flow their own view.
    #[test]
    fn resizing_and_zoom_keep_each_views_geometry_and_position() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
        frame(&mut app, &mut terminal);
        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();

        let left_rect = tile(&app, left, 2).1;
        click(&mut app, left_rect);
        let right_rect = tile(&app, right, 6).1;
        click(&mut app, right_rect);
        frame(&mut app, &mut terminal);
        let left_subject = identity(&app, left_view).unwrap();
        let right_subject = identity(&app, right_view).unwrap();
        let widths = (wall_body(&app, left).width, wall_body(&app, right).width);

        // Dragging the divider widens the left pane.
        let divider = app.hits.dividers[0].line;
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            divider.x,
            divider.y,
        );
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            divider.x + 10,
            divider.y,
        );
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            divider.x + 10,
            divider.y,
        );
        frame(&mut app, &mut terminal);
        assert!(wall_body(&app, left).width > widths.0);
        assert_eq!(
            app.views.get(left_view).flow.width,
            wall_body(&app, left).width
        );
        assert_eq!(
            app.views.get(right_view).flow.width,
            wall_body(&app, right).width
        );
        assert_eq!(identity(&app, left_view).unwrap(), left_subject);
        assert_eq!(identity(&app, right_view).unwrap(), right_subject);

        // Zoom re-flows the focused pane at the full width without touching the other.
        let hidden = inspection(&app, left_view);
        app.layout.set_focus(right);
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), Some(right));
        assert!(wall_body(&app, right).width > widths.1);
        assert_eq!(
            app.views.get(right_view).flow.width,
            wall_body(&app, right).width
        );
        assert_eq!(inspection(&app, left_view), hidden);

        // Leaving zoom restores both widths and both positions.
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), None);
        assert_eq!(
            app.views.get(left_view).flow.width,
            wall_body(&app, left).width
        );
        assert_eq!(
            app.views.get(right_view).flow.width,
            wall_body(&app, right).width
        );
        assert_eq!(identity(&app, left_view).unwrap(), left_subject);
        assert_eq!(identity(&app, right_view).unwrap(), right_subject);
    }

    #[test]
    fn closing_and_reopening_a_session_tab_leaves_surviving_views_alone() {
        let mut app = App::from_session(imported_session());
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        app.add_session_tab(0);
        frame(&mut app, &mut terminal);
        let wall_view = app.view_id(0, None).unwrap();
        let extra = app.view_id(0, Some(1)).unwrap();

        // S1 inspects Context while the pane's own Session tab stays in Execution.
        let mode = mode_button(&app, 0);
        click(&mut app, mode);
        frame(&mut app, &mut terminal);
        let context_rect = tile(&app, 0, 3).1;
        click(&mut app, context_rect);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(extra).in_context);
        let wall_before = inspection(&app, wall_view);
        assert!(!wall_before.mode);

        // Alt+W closes S1 and takes its view with it.
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
        frame(&mut app, &mut terminal);
        assert!(!app.views.contains(extra));
        assert_eq!(inspection(&app, wall_view), wall_before);

        // Reopening gives a fresh view; identities are never reused and the
        // surviving view keeps its position.
        app.add_session_tab(0);
        frame(&mut app, &mut terminal);
        let reopened = app.view_id(0, Some(1)).unwrap();
        assert_ne!(reopened, extra);
        assert!(!app.views.get(reopened).in_context);
        assert_eq!(inspection(&app, wall_view), wall_before);
    }

    // Pinned and Live keep their own subject while Session input moves elsewhere.
    #[test]
    fn pinned_and_live_details_ignore_input_in_another_session_view() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        app.set_kind_in(right, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
        frame(&mut app, &mut terminal);
        let left_view = app.view_id(left, None).unwrap();

        // An unpinned Detail reads the Session view input last reached.
        let (first_slot, first) = tile(&app, left, 1);
        click(&mut app, first);
        frame(&mut app, &mut terminal);
        let first_id = app.slot_id(left_view, first_slot);
        assert_eq!(app.detail_id(right), Some(first_id.clone()));

        // Pinning keeps it while the wall moves on.
        let detail_body = app
            .hits
            .bodies
            .iter()
            .find(|(pane, _, _)| *pane == right)
            .unwrap()
            .2;
        click(&mut app, Rect::new(detail_body.x + 1, detail_body.y, 1, 1));
        key(&mut app, KeyCode::Char('p'));
        frame(&mut app, &mut terminal);
        assert_eq!(app.details[&right].pinned, Some(first_id.clone()));
        let (second_slot, second) = tile(&app, left, 3);
        click(&mut app, second);
        frame(&mut app, &mut terminal);
        let moved_to = app.slot_id(left_view, second_slot);
        assert_ne!(moved_to, first_id);
        assert_eq!(app.detail_id(right), Some(first_id));

        // Live reads the shared newest activity, whatever the Session input does.
        // The Live control only draws for a recording, so this drives the same
        // handler its button calls.
        app.toggle_live(right);
        frame(&mut app, &mut terminal);
        let live = app.live_id.clone();
        assert_eq!(app.detail_id(right), live);
        let third_rect = tile(&app, left, 0).1;
        click(&mut app, third_rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.detail_id(right), live);
    }

    // The demo's System pane owns a hidden Session tab. Typing there must reveal the
    // question in the Session view the workspace is showing, not in the hidden one.
    #[test]
    fn typing_a_prompt_reveals_the_question_in_the_visible_session_view() {
        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
        app.open_prompt_workspace();
        frame(&mut app, &mut terminal);
        let system = app
            .kinds
            .iter()
            .find(|(_, kind)| matches!(kind, Kind::System))
            .map(|(pane, _)| *pane)
            .expect("the demo prompt workspace has a System pane");
        let wall_view = app.view_id(0, None).unwrap();
        let system_view = app
            .session_view(system)
            .expect("the System pane keeps its own Session tab");

        app.layout.set_focus(system);
        app.handle_paste("Explain this change");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
        frame(&mut app, &mut terminal);
        assert!(app.session_started);
        let question = app.events().len() - 1;
        assert_eq!(app.views.get(wall_view).sel, Some(question));
        assert!(app.views.get(wall_view).follow);
        assert_eq!(
            app.views.get(system_view).sel,
            None,
            "the hidden Session tab absorbed the reveal"
        );
    }

    // ---- L4.0d: shared updates, playback and Detail linking ----

    fn recording(name: &str) -> App {
        App::load_recording("codex", &std::path::Path::new("tests/fixtures").join(name)).unwrap()
    }

    /// Advance the one shared playback clock to `target`, delivering every batch due by
    /// then. Bounded batches mean one call may not carry the whole prefix.
    fn play_to(app: &mut App, target: Instant) {
        for _ in 0..64 {
            let before = app.wall_ids.len();
            app.advance_playback(target);
            if app.wall_ids.len() == before {
                break;
            }
        }
    }

    /// The slots one pane drew tiles for, in draw order.
    fn drawn_slots(app: &App, pane: PaneId) -> Vec<usize> {
        let body = wall_body(app, pane);
        app.hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .map(|(slot, _)| *slot)
            .collect()
    }

    fn playback_button(app: &App, action: PlaybackAction) -> Rect {
        app.hits
            .playback_buttons
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("no {action:?} transport control"))
    }

    // Two walls select the same activity. One shows it at the top; the other has been
    // wheeled away from it. Drawing the first wall must not scroll the second: the
    // question "is the selection visible?" has to be asked of the view that is drawn.
    #[test]
    fn a_parked_wall_keeps_its_selection_out_of_view_when_the_other_wall_draws_it() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();

        let (slot, rect) = tile(&app, left, 3);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(
            identity(&app, left_view),
            Some(app.slot_id(left_view, slot))
        );

        let (same, rect) = tile(&app, right, 3);
        assert_eq!(same, slot, "both walls index the same projection");
        click(&mut app, rect);
        for _ in 0..6 {
            wheel(&mut app, MouseEventKind::ScrollDown, right);
        }
        frame(&mut app, &mut terminal);
        let parked = position(&app, right_view);
        assert_eq!(parked.0, Some(slot));
        assert!(
            parked.1 > 0,
            "the wheel parked the right wall below the top"
        );
        assert!(!parked.2);
        assert!(
            !drawn_slots(&app, right).contains(&slot),
            "the parked wall scrolled away from its selection"
        );

        frame(&mut app, &mut terminal);
        frame(&mut app, &mut terminal);
        assert_eq!(
            position(&app, right_view),
            parked,
            "drawing the other wall pulled the parked selection back into view"
        );
        assert_eq!(position(&app, left_view), (Some(slot), 0, false));
    }

    // Resizing re-flows both walls. A wall that was wheeled away from its own selection
    // must not be pulled back to it because the other wall happens to show that slot.
    #[test]
    fn a_resize_never_pulls_a_parked_selection_into_view() {
        let mut app = App::from_session(imported_session());
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let right_view = app.view_id(right, None).unwrap();

        // The left wall shows the top of the projection, including the slot the right
        // wall will select.
        let (slot, rect) = tile(&app, right, 4);
        click(&mut app, rect);
        for _ in 0..6 {
            wheel(&mut app, MouseEventKind::ScrollDown, right);
        }
        frame(&mut app, &mut terminal);
        assert_eq!(position(&app, right_view).0, Some(slot));
        assert!(!position(&app, right_view).2);
        assert!(
            drawn_slots(&app, left).contains(&slot),
            "the other wall draws the parked wall's selection"
        );
        assert!(!drawn_slots(&app, right).contains(&slot));

        // Dragging the divider re-flows both walls at new widths.
        let divider = app.hits.dividers[0].line;
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            divider.x,
            divider.y,
        );
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            divider.x - 8,
            divider.y,
        );
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            divider.x - 8,
            divider.y,
        );
        frame(&mut app, &mut terminal);
        frame(&mut app, &mut terminal);
        assert_eq!(
            position(&app, right_view).0,
            Some(slot),
            "the parked wall lost its selection"
        );
        assert!(
            !drawn_slots(&app, right).contains(&slot),
            "resizing pulled the parked selection back into view"
        );
    }

    // A playing recording reaches every open view, including a tab that is not on
    // display, and only the wall that follows advances with it.
    #[test]
    fn a_playing_recording_reaches_every_view_and_only_following_walls_advance() {
        for width in [120u16, 88] {
            let mut app = recording("codex.jsonl");
            let (left, right) = two_panes(&mut app, Kind::Wall);
            app.add_session_tab(left);
            let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
            frame(&mut app, &mut terminal);
            let wall_tab = tab_rect(&app, left, Kind::Wall);
            click(&mut app, wall_tab);
            frame(&mut app, &mut terminal);
            assert_eq!(app.kind_in(left), Kind::Wall);
            let parked = app.view_id(left, None).unwrap();
            let hidden = app.view_id(left, Some(1)).unwrap();
            let following = app.view_id(right, None).unwrap();
            assert_ne!(parked, hidden);
            let full = app.wall_ids.len();
            assert!(full > 0);

            // The recording opens at its end, so Toggle restarts it from zero.
            let t = Instant::now();
            app.control_at(PlaybackAction::Toggle, t);
            assert!(app.playback.as_ref().unwrap().playing());
            play_to(&mut app, t + Duration::from_secs(5));
            frame(&mut app, &mut terminal);
            let early = app.wall_ids.len();
            assert!(early > 0 && early < full);

            // Park the left wall at the top; let the right one follow the newest rows.
            app.layout.set_focus(left);
            let (subject_slot, rect) = tile(&app, left, 0);
            click(&mut app, rect);
            key(&mut app, KeyCode::Home);
            frame(&mut app, &mut terminal);
            let parked_before = position(&app, parked);
            let hidden_before = (
                app.views.get(hidden).sel,
                app.views.get(hidden).scroll,
                app.views.get(hidden).follow,
            );
            // Restarting playback drops the geometry cache too; a tab that is out of
            // sight is never laid out again, so it must stay empty.
            let hidden_geometry = app.views.get(hidden).flow.width;
            let subject = app.slot_id(parked, subject_slot);
            app.layout.set_focus(right);
            key(&mut app, KeyCode::End);
            frame(&mut app, &mut terminal);
            assert!(app.views.get(following).follow);

            for at in [10u64, 20, 40, 80] {
                play_to(&mut app, t + Duration::from_secs(at));
                frame(&mut app, &mut terminal);
                let slots = app.wall_ids.len();
                assert!(slots > early, "{width}: no new data arrived at {at}s");
                for view in [parked, following, hidden] {
                    assert_eq!(
                        app.views.get(view).slots,
                        slots,
                        "{width}: a view missed new data at {at}s"
                    );
                }
                // The hidden tab was reindexed without being laid out or moved.
                assert_eq!(
                    app.views.get(hidden).flow.width,
                    hidden_geometry,
                    "{width}: the hidden Session tab was laid out at {at}s"
                );
                assert_eq!(hidden_geometry, 0);
                assert_eq!(
                    (
                        app.views.get(hidden).sel,
                        app.views.get(hidden).scroll,
                        app.views.get(hidden).follow,
                    ),
                    hidden_before,
                    "{width}: the hidden Session tab lost its inspection state at {at}s"
                );
                // The parked wall inspects the same activity from the same place.
                assert_eq!(app.views.get(parked).sel, parked_before.0);
                assert_eq!(app.slot_id(parked, subject_slot), subject);
                assert_eq!(
                    (app.views.get(parked).scroll, app.views.get(parked).follow,),
                    (parked_before.1, parked_before.2),
                    "{width}: the parked wall moved at {at}s"
                );
                // The following wall advances with the recording.
                let view = app.views.get(following);
                let window_h = view.wall_window_h(app.window_rows, wall_body(&app, right).height);
                assert_eq!(view.scroll_rows(window_h), view.max_scroll(window_h));
                assert!(
                    drawn_slots(&app, right).contains(&(slots - 1)),
                    "{width}: the follower did not reach the newest activity at {at}s"
                );
                assert_eq!(
                    app.default_view_id(),
                    Some(following),
                    "{width}: background ingestion moved the Detail source"
                );
            }
        }
    }

    // Execution and Context views — one visible, one in a hidden tab — each track their
    // own domain of the one shared projection while the recording plays.
    #[test]
    fn execution_and_context_views_track_their_own_projections_during_playback() {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(130, 32)).unwrap();
        frame(&mut app, &mut terminal);
        let execution = app.view_id(left, None).unwrap();
        let context = app.view_id(right, None).unwrap();
        let mode = mode_button(&app, right);
        click(&mut app, mode);
        app.add_session_tab(left);
        frame(&mut app, &mut terminal);
        let hidden = app.view_id(left, Some(1)).unwrap();
        let mode = mode_button(&app, left);
        click(&mut app, mode);
        let wall_tab = tab_rect(&app, left, Kind::Wall);
        click(&mut app, wall_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(left), Kind::Wall);
        assert!(app.views.get(hidden).in_context);
        assert!(app.views.get(context).in_context);
        assert!(!app.views.get(execution).in_context);
        // The toggle cleared this view's geometry and it has not been drawn since.
        let drawn_width = app.views.get(hidden).flow.width;
        assert_eq!(drawn_width, 0);

        // Restarting playback drops every view's inspection position. The first
        // occurrences then give every view slot 0, which is the position that must
        // survive each later arrival.
        let t = Instant::now();
        app.control_at(PlaybackAction::Toggle, t);
        play_to(&mut app, t + Duration::from_secs(10));
        frame(&mut app, &mut terminal);
        let hidden_before = (
            app.views.get(hidden).sel.map(|i| app.slot_id(hidden, i)),
            app.views.get(hidden).scroll,
            app.views.get(hidden).left,
        );
        assert!(
            hidden_before.0.is_some(),
            "the Context view has no position"
        );
        let mut widened = false;
        for at in [20u64, 40, 80] {
            play_to(&mut app, t + Duration::from_secs(at));
            frame(&mut app, &mut terminal);
            assert_eq!(
                app.views.get(execution).slots,
                app.wall_ids.len(),
                "{at}s: the Execution view missed new activities"
            );
            assert_eq!(
                app.views.get(context).slots,
                app.context.count,
                "{at}s: the Context view missed new occurrences"
            );
            assert_eq!(
                app.views.get(hidden).slots,
                app.context.count,
                "{at}s: the hidden Context view missed new occurrences"
            );
            assert_eq!(app.views.get(execution).flow.count, app.wall_ids.len());
            assert_eq!(app.views.get(context).flow.count, app.context.count);
            assert_eq!(
                app.views.get(hidden).flow.width,
                drawn_width,
                "{at}s: the hidden Context view was laid out"
            );
            assert_eq!(
                (
                    app.views.get(hidden).sel.map(|i| app.slot_id(hidden, i)),
                    app.views.get(hidden).scroll,
                    app.views.get(hidden).left,
                ),
                hidden_before,
                "{at}s: the hidden Context view lost its inspection state"
            );
            let blocks = drawn_slots(&app, right);
            assert!(blocks.iter().all(|slot| *slot < app.context.count));
            widened |= blocks.iter().any(|slot| *slot >= app.wall_ids.len());
        }
        assert!(
            widened,
            "the Context view never indexed its own, wider domain"
        );
    }

    // Playback ingestion and passive rendering leave the unpinned Detail source and its
    // subject alone; Live reads the newest recorded activity whatever the wall inspects.
    #[test]
    fn playback_and_rendering_never_move_the_detail_source_and_live_tracks_the_recording() {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        app.set_kind_in(right, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
        frame(&mut app, &mut terminal);
        let wall = app.view_id(left, None).unwrap();

        let t = Instant::now();
        app.control_at(PlaybackAction::Toggle, t);
        play_to(&mut app, t + Duration::from_secs(5));
        frame(&mut app, &mut terminal);
        // The user picks an activity once playback is running.
        let (slot, rect) = tile(&app, left, 2);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(wall));
        let subject = app.slot_id(wall, slot);
        assert_eq!(app.detail_id(right), Some(subject.clone()));
        assert_eq!(app.details[&right].viewport.event, Some(subject.clone()));

        for at in [10u64, 20, 40] {
            play_to(&mut app, t + Duration::from_secs(at));
            frame(&mut app, &mut terminal);
            assert_eq!(
                app.default_view_id(),
                Some(wall),
                "{at}s: ingestion moved the Detail source"
            );
            assert_eq!(app.views.get(wall).sel, Some(slot));
            assert_eq!(app.detail_id(right), Some(subject.clone()));
            assert_eq!(app.details[&right].viewport.event, Some(subject.clone()));
        }

        // Transport clicks are playback input, not Session input.
        let toggle = playback_button(&app, PlaybackAction::Toggle);
        click(&mut app, toggle);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.default_view_id(),
            Some(wall),
            "a transport click moved the source"
        );

        // Live reads the shared newest activity: it follows the projection as it grows,
        // and neither the wall selection nor the Detail source steers it.
        app.toggle_live(right);
        frame(&mut app, &mut terminal);
        let first_live = app
            .live_id
            .clone()
            .expect("the recording has a live activity");
        assert_eq!(app.detail_id(right), Some(first_live.clone()));
        for at in [60u64, 120, 200] {
            play_to(&mut app, t + Duration::from_secs(at));
            frame(&mut app, &mut terminal);
            let live = app.live_id.clone().expect("a live activity exists");
            let DetailId::Imported(id) = &live else {
                panic!("a recording's Live subject is an activity");
            };
            assert!(
                app.wall_ids.contains(id),
                "{at}s: Live named an activity the recording had not revealed"
            );
            assert_eq!(app.detail_id(right), Some(live));
            let (other_slot, rect) = tile(&app, left, 1);
            click(&mut app, rect);
            frame(&mut app, &mut terminal);
            assert_eq!(app.views.get(wall).sel, Some(other_slot));
            assert_eq!(
                app.detail_id(right),
                Some(app.live_id.clone().unwrap()),
                "{at}s: the wall selection steered Live"
            );
            assert_eq!(app.default_view_id(), Some(wall));
        }
    }

    /// The rectangle one pane drew for a specific slot.
    fn block_for(app: &App, pane: PaneId, slot: usize) -> Rect {
        let body = wall_body(app, pane);
        app.hits
            .blocks
            .iter()
            .find(|(s, rect)| *s == slot && body.contains((rect.x, rect.y).into()))
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("pane {pane} did not draw slot {slot}"))
    }

    // The unpinned Detail takes both its subject and its presentation from the Session
    // view that received the last input, so switching the source switches both.
    #[test]
    fn switching_the_source_between_views_switches_the_details_mode_and_subject() {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let detail = app.layout.split(right, Dir::Vertical, 0.45).unwrap();
        app.set_kind_in(detail, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
        frame(&mut app, &mut terminal);
        let left_view = app.view_id(left, None).unwrap();
        let right_view = app.view_id(right, None).unwrap();

        // Execution: a tile in the left wall.
        let (slot, rect) = tile(&app, left, 2);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        let execution = app.slot_id(left_view, slot);
        assert_eq!(app.default_view_id(), Some(left_view));
        assert_eq!(app.detail_id(detail), Some(execution.clone()));
        assert!(!app.detail_in_context());
        assert!(app.detail_input(detail).is_none());
        let execution_text = body_text(&app, &terminal, detail);

        // Context: a round dot in the right wall.
        let mode = mode_button(&app, right);
        click(&mut app, mode);
        frame(&mut app, &mut terminal);
        let dot = app.context.rows[0].dot;
        let rect = block_for(&app, right, dot);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        let round = app.slot_id(right_view, dot);
        assert_eq!(app.default_view_id(), Some(right_view));
        assert_eq!(app.detail_id(detail), Some(round.clone()));
        assert!(app.detail_in_context());
        assert_ne!(round, execution);
        assert!(app.detail_input(detail).is_none());
        assert_eq!(
            app.detail_event_index(detail),
            app.wall_ids.iter().position(|id| Some(id)
                == match &round {
                    DetailId::Imported(id) => Some(id),
                    _ => None,
                })
        );
        let round_text = body_text(&app, &terminal, detail);
        assert_ne!(
            round_text, execution_text,
            "the Detail kept the Execution presentation"
        );

        // Context input: the same wall, a different kind of subject.
        let start = app
            .context
            .rows
            .iter()
            .find(|row| row.start != row.dot)
            .expect("the recording has a round with inputs")
            .start;
        let rect = block_for(&app, right, start);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        let input = app
            .detail_id(detail)
            .expect("the selected input is the subject");
        assert!(matches!(input, DetailId::Input { .. }), "{input:?}");
        assert_eq!(input, app.slot_id(right_view, start));
        assert!(app.detail_input(detail).is_some());
        assert!(app.detail_in_context());
        assert_eq!(app.default_view_id(), Some(right_view));

        // Back to Execution: presentation and subject follow the click again.
        let (slot, rect) = tile(&app, left, 4);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(left_view));
        assert!(!app.detail_in_context());
        assert_eq!(app.detail_id(detail), Some(app.slot_id(left_view, slot)));
        assert_ne!(app.detail_id(detail), Some(round.clone()));
    }

    // A pinned Detail keeps its own subject while the Session input moves between views,
    // and waits for that identity through a seek that has not revealed it yet.
    #[test]
    fn a_pinned_detail_keeps_its_identity_across_sources_and_seeks() {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        app.set_kind_in(right, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
        frame(&mut app, &mut terminal);
        let wall = app.view_id(left, None).unwrap();
        app.add_session_tab(left);
        frame(&mut app, &mut terminal);
        let extra = app.view_id(left, Some(1)).unwrap();
        let wall_tab = tab_rect(&app, left, Kind::Wall);
        click(&mut app, wall_tab);
        frame(&mut app, &mut terminal);

        // Pin an activity near the end of the recording.
        let last = app.wall_ids.len() - 3;
        app.views.get_mut(wall).sel = Some(last);
        frame(&mut app, &mut terminal);
        let pinned = app
            .detail_id(right)
            .expect("the wall selection is the subject");
        let pin_button = app
            .hits
            .detail_pin_buttons
            .iter()
            .find(|(pane, _)| *pane == right)
            .unwrap()
            .1;
        click(&mut app, pin_button);
        frame(&mut app, &mut terminal);
        assert_eq!(app.details[&right].pinned, Some(pinned.clone()));
        assert!(!app.details[&right].live);

        // Moving the Session input to the other tab does not move the pin.
        let extra_tab = tab_rect(&app, left, Kind::SessionTab(1));
        click(&mut app, extra_tab);
        key(&mut app, KeyCode::Right);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(extra));
        assert_eq!(app.detail_id(right), Some(pinned.clone()));
        assert!(app.detail_in_context() == app.views.get(extra).in_context);

        // A seek that has not revealed the pinned activity waits for it.
        app.seek(Duration::from_secs(40));
        frame(&mut app, &mut terminal);
        assert_eq!(app.details[&right].pinned, Some(pinned.clone()));
        assert_eq!(app.detail_id(right), None);
        assert!(body_text(&app, &terminal, right).contains("Waiting for pinned item"));
        assert_eq!(
            app.default_view_id(),
            Some(extra),
            "the seek moved the source"
        );

        // Seeking forward restores it by identity, not by slot.
        app.seek(Duration::MAX);
        frame(&mut app, &mut terminal);
        assert_eq!(app.detail_id(right), Some(pinned.clone()));
        assert!(!body_text(&app, &terminal, right).contains("Waiting for pinned item"));
        assert_eq!(app.default_view_id(), Some(extra));
    }

    // Seeking with several independent views: a revealed subject keeps its identity, a
    // dead one is clamped into the revealed prefix, and nothing is ever left out of
    // bounds. The single shared clock is what every view reads.
    #[test]
    fn seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view() {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
        frame(&mut app, &mut terminal);
        let execution = app.view_id(left, None).unwrap();
        let context = app.view_id(right, None).unwrap();
        let mode = mode_button(&app, right);
        click(&mut app, mode);
        frame(&mut app, &mut terminal);

        // Late subjects, chosen through the walls after following to the end.
        app.layout.set_focus(left);
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        let body = wall_body(&app, left);
        let last_execution = app
            .hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .map(|(slot, _)| *slot)
            .next_back()
            .unwrap();
        let rect = block_for(&app, left, last_execution);
        click(&mut app, rect);
        app.layout.set_focus(right);
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        let body = wall_body(&app, right);
        let last_context = app
            .hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .map(|(slot, _)| *slot)
            .next_back()
            .unwrap();
        let rect = block_for(&app, right, last_context);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        let late_execution = app.slot_id(execution, app.views.get(execution).sel.unwrap());
        let late_context = app.slot_id(context, app.views.get(context).sel.unwrap());

        // Backwards past both subjects: nothing survives, nothing panics.
        app.seek(Duration::from_secs(40));
        frame(&mut app, &mut terminal);
        for view in [execution, context] {
            let seen = app.views.get(view);
            assert_eq!(seen.slots, app.slots(seen));
            assert!(
                seen.sel.is_none_or(|slot| slot < seen.slots),
                "a seek left a selection out of bounds"
            );
            assert_eq!(seen.flow.count, seen.slots);
        }
        // The dead selection falls back to the last revealed slot, not to the old subject.
        assert_eq!(
            app.views.get(execution).sel,
            Some(app.views.get(execution).slots - 1)
        );
        let clamped = app.slot_id(execution, app.views.get(execution).sel.unwrap());
        assert_ne!(clamped, late_execution, "a dead subject came back");
        assert!(app
            .views
            .get(context)
            .sel
            .is_none_or(|slot| slot < app.views.get(context).slots));

        // Forward again: the clamped subject is preserved by identity; the old one is not
        // restored by a manual selection (only a pin waits for its subject).
        app.seek(Duration::MAX);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.views
                .get(execution)
                .sel
                .map(|i| app.slot_id(execution, i)),
            Some(clamped.clone())
        );
        assert_ne!(
            app.views
                .get(execution)
                .sel
                .map(|i| app.slot_id(execution, i)),
            Some(late_execution)
        );
        assert!(app
            .views
            .get(context)
            .sel
            .is_none_or(|slot| slot < app.views.get(context).slots));
        assert_ne!(
            app.views.get(context).sel.map(|i| app.slot_id(context, i)),
            Some(late_context),
            "a dead occurrence came back"
        );

        // Empty recording: no selection anywhere until activities arrive again.
        app.seek(Duration::ZERO);
        frame(&mut app, &mut terminal);
        assert_eq!(app.wall_ids.len(), 0);
        for view in [execution, context] {
            assert_eq!(app.views.get(view).sel, None);
            assert_eq!(app.views.get(view).slots, 0);
            assert_eq!(app.views.get(view).scroll, 0);
        }
        app.seek(Duration::from_secs(1));
        frame(&mut app, &mut terminal);
        for view in [execution, context] {
            let seen = app.views.get(view);
            if app.slots(seen) > 0 {
                assert_eq!(seen.sel, Some(0), "the revealed activity was not selected");
            } else {
                assert_eq!(seen.sel, None, "an empty wall selected a slot");
            }
        }
    }

    // Playing to a time and seeking to it install the same projection in every view: one
    // playback clock, one session, no per-view copy.
    #[test]
    fn playing_and_seeking_deliver_the_same_projection_to_every_view() {
        let mut played = recording("codex.jsonl");
        let mut sought = recording("codex.jsonl");
        for app in [&mut played, &mut sought] {
            let (_left, right) = two_panes(app, Kind::Wall);
            let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
            frame(app, &mut terminal);
            let mode = mode_button(app, right);
            click(app, mode);
            frame(app, &mut terminal);
            assert!(app
                .view_id(right, None)
                .is_some_and(|id| app.views.get(id).in_context));
        }
        let t = Instant::now();
        for app in [&mut played, &mut sought] {
            app.control_at(PlaybackAction::Toggle, t);
        }
        play_to(&mut played, t + Duration::from_secs(40));
        sought.seek(Duration::from_secs(40));
        assert_eq!(
            played.playback.as_ref().unwrap().elapsed(),
            Duration::from_secs(40)
        );
        assert_eq!(
            sought.playback.as_ref().unwrap().elapsed(),
            Duration::from_secs(40)
        );
        assert_eq!(played.wall_ids, sought.wall_ids);
        assert_eq!(played.context.count, sought.context.count);
        assert_eq!(played.context.references, sought.context.references);
        assert_eq!(played.live_id, sought.live_id);
        for (a, b) in [
            (
                played.view_id(0, None).unwrap(),
                sought.view_id(0, None).unwrap(),
            ),
            (
                played.view_id(1, None).unwrap(),
                sought.view_id(1, None).unwrap(),
            ),
        ] {
            let (left, right) = (played.views.get(a), sought.views.get(b));
            assert_eq!(left.slots, right.slots);
            assert_eq!(left.in_context, right.in_context);
            assert_eq!(left.sel, right.sel);
            assert_eq!(left.scroll, right.scroll);
            assert_eq!(left.follow, right.follow);
        }
        assert_eq!(played.views.len(), 2);
        assert_eq!(sought.views.len(), 2);
    }

    // Restart, seek and a replaced session reset different things. Restart drops every
    // view's inspection position; completion keeps it; a new session starts fresh views.
    #[test]
    fn restart_completion_and_replacement_have_distinct_reset_rules() {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
        frame(&mut app, &mut terminal);
        let execution = app.view_id(left, None).unwrap();
        let context = app.view_id(right, None).unwrap();
        let mode = mode_button(&app, right);
        click(&mut app, mode);
        app.layout.set_focus(left);
        key(&mut app, KeyCode::Char('t'));
        frame(&mut app, &mut terminal);
        let execution_size = app.views.get(execution).size;
        let context_size = app.views.get(context).size;
        assert_ne!(execution_size, context_size);

        // Start playback, then give both views an inspection position to lose.
        let t = Instant::now();
        app.control_at(PlaybackAction::Toggle, t);
        play_to(&mut app, t + Duration::from_secs(40));
        frame(&mut app, &mut terminal);
        let body = wall_body(&app, left);
        let first = app
            .hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .map(|(slot, _)| *slot)
            .next()
            .unwrap();
        let rect = block_for(&app, left, first);
        click(&mut app, rect);
        key(&mut app, KeyCode::Home);
        app.layout.set_focus(right);
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(context).follow);
        assert_eq!(app.views.get(execution).sel, Some(first));
        assert_eq!(app.views.get(execution).scroll, 0);

        // Completion keeps every view's position and stops the clock.
        play_to(&mut app, t + Duration::from_secs(3600));
        frame(&mut app, &mut terminal);
        assert!(!app.playback.as_ref().unwrap().playing());
        assert!(app.snapshot().is_some());
        assert_eq!(app.views.get(execution).sel, Some(first));
        assert_eq!(app.views.get(execution).scroll, 0);
        assert!(!app.views.get(execution).follow);
        assert!(app.views.get(context).follow);
        assert_eq!(
            app.views.get(execution).slots,
            app.wall_ids.len(),
            "completion left a view short of the recording"
        );

        // Restarting drops inspection in every view, keeps appearance and the pins.
        // Asserted before the next draw, which legitimately rebuilds geometry.
        app.control_at(PlaybackAction::Toggle, t + Duration::from_secs(3601));
        assert!(app.playback.as_ref().unwrap().playing());
        for view in [execution, context] {
            let seen = app.views.get(view);
            assert!(seen.sel.is_none_or(|slot| slot < seen.slots));
            assert_eq!(seen.scroll, 0, "restart kept a scroll position");
            assert!(!seen.follow, "restart kept Follow");
            assert_eq!(seen.left, 0, "restart kept a horizontal pan");
            assert!(!seen.context_panned);
            assert!(
                seen.other_wall.is_none(),
                "restart kept a saved mode position"
            );
            assert!(seen.wall_anchor.is_none());
            assert_eq!(seen.flow.width, 0, "restart kept geometry");
        }
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(execution).size, execution_size);
        assert_eq!(app.views.get(context).size, context_size);
        assert!(!app.views.get(execution).in_context);
        assert!(app.views.get(context).in_context);
        assert!(app.wall_ids.len() < 8);

        // Seeking within the same recording keeps Follow and size; only positions move.
        app.seek(Duration::from_secs(40));
        frame(&mut app, &mut terminal);
        assert!(app.wall_ids.len() > 8);
        assert_eq!(app.views.get(execution).size, execution_size);
        for view in [execution, context] {
            let seen = app.views.get(view);
            assert!(seen.sel.is_none_or(|slot| slot < seen.slots));
            assert_eq!(seen.flow.count, seen.slots);
        }

        // A replaced session starts from fresh views, not from the old inspection state.
        let fresh = App::from_session(imported_session());
        assert_eq!(fresh.views.len(), 1);
        let only = fresh.view_id(0, None).unwrap();
        assert_eq!(fresh.default_view_id(), Some(only));
        assert_eq!(fresh.views.get(only).sel, Some(0));
        assert!(!fresh.views.get(only).follow);
        assert!(fresh.views.get(only).other_wall.is_none());
        assert_eq!(fresh.session_focus, None);
        let demo = App::new();
        let only = demo.view_id(0, None).unwrap();
        assert_eq!(demo.views.get(only).sel, None);
        assert!(demo.views.get(only).follow);
    }

    // Restarting the stream itself (`r`, or the `s` mode switch) is the same reset as a
    // recording restart: positions that name the previous session's slots go, while the
    // display mode and brick size stay. Follow stays on because a live stream should
    // track the new one.
    #[test]
    fn restarting_the_demo_stream_drops_positions_that_name_the_old_session() {
        let mut app = app_with_events(4);
        let stale = DetailId::Demo(1);
        {
            let view = app.view_mut();
            view.in_context = true;
            view.size = Size::Large;
            view.left = 6;
            view.context_panned = true;
            view.other_wall = Some(SavedWall {
                selected: Some(stale.clone()),
                anchor: Some((stale.clone(), 2)),
                scroll: 4,
                follow: false,
            });
            view.wall_anchor = Some((stale, 3));
            view.reveal_mapped = true;
        }

        app.restart_session(Mode::Live);

        let view = app.view();
        assert!(view.in_context, "the restart changed the display mode");
        assert_eq!(view.size, Size::Large, "the restart changed the brick size");
        assert_eq!(view.left, 0, "a Context pan survived the restart");
        assert!(!view.context_panned);
        assert!(
            view.other_wall.is_none(),
            "a saved mode position survived the restart"
        );
        assert!(view.wall_anchor.is_none());
        assert!(!view.reveal_mapped);
        assert!(view.sel.is_none());
        assert!(view.follow, "a live stream should follow after a restart");
    }

    // The source can disappear under an unpinned Detail. The fallback is the first
    // surviving view; with no Session view left the workspace still renders, and a
    // reopened one resumes normal Detail operation.
    #[test]
    fn closing_the_source_falls_back_and_closing_every_session_view_is_safe() {
        let mut app = recording("codex.jsonl");
        let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
        app.add_session_tab(0);
        let detail = app.layout.split(0, Dir::Horizontal, 0.5).unwrap();
        app.set_kind_in(detail, Kind::Detail);
        frame(&mut app, &mut terminal);
        let wall_view = app.view_id(0, None).unwrap();
        let extra = app.view_id(0, Some(1)).unwrap();

        // S1 is the interaction source.
        let (slot, rect) = tile(&app, 0, 2);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(extra));
        assert_eq!(app.detail_id(detail), Some(app.slot_id(extra, slot)));

        // Closing S1 takes its view; the fallback is deterministic, not empty.
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
        frame(&mut app, &mut terminal);
        assert!(!app.views.contains(extra));
        assert_eq!(app.default_view_id(), Some(wall_view));
        let fallback = app
            .views
            .get(wall_view)
            .sel
            .expect("the survivor has a position");
        assert_eq!(
            app.detail_id(detail),
            Some(app.slot_id(wall_view, fallback))
        );

        // Close this pane's surviving Session tab, then the one the Detail pane keeps
        // open without showing it. Every open Session tab owns a view, shown or not, so
        // only closing both leaves no Session view behind.
        app.set_kind_in(0, Kind::Wall);
        frame(&mut app, &mut terminal);
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(0), Kind::Detail);
        app.layout.set_focus(detail);
        app.set_kind_in(detail, Kind::Wall);
        frame(&mut app, &mut terminal);
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(detail), Kind::Detail);
        assert_eq!(
            app.views.ids().count(),
            0,
            "a Session view outlived its tab"
        );
        assert_eq!(app.default_view_id(), None);
        assert!(!app.detail_in_context());
        assert_eq!(app.detail_id(detail), None);
        assert_eq!(app.details[&detail].viewport.event, None);
        assert!(app.snapshot().is_some());
        assert!(app
            .hits
            .bodies
            .iter()
            .any(|(pane, kind, _)| *pane == detail && *kind == Kind::Detail));

        // Reopening a Session view seeds it from the projection and resumes Detail.
        app.set_kind_in(0, Kind::Wall);
        frame(&mut app, &mut terminal);
        let reopened = app.view_id(0, None).unwrap();
        assert_eq!(app.default_view_id(), Some(reopened));
        assert_eq!(app.views.get(reopened).sel, Some(0));
        assert_eq!(app.detail_id(detail), Some(app.slot_id(reopened, 0)));
        let (slot, rect) = tile(&app, 0, 3);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.default_view_id(), Some(reopened));
        assert_eq!(app.detail_id(detail), Some(app.slot_id(reopened, slot)));
        assert!(app.hits.wall_bodies.iter().any(|(pane, _)| *pane == 0));
    }

    fn frame(app: &mut App, terminal: &mut Terminal<TestBackend>) {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    }

    fn body_text(app: &App, terminal: &Terminal<TestBackend>, pane: PaneId) -> String {
        let (_, area) = app
            .hits
            .pane_rects
            .iter()
            .find(|(id, _)| *id == pane)
            .unwrap();
        let buffer = terminal.backend().buffer();
        (area.top()..area.bottom())
            .map(|y| {
                (area.left()..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(
                "
",
            )
    }

    fn key(app: &mut App, code: KeyCode) {
        // Text pages use their own height, even with a different Session height.
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 2);
    }

    fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
        app.handle_mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            2,
        );
    }

    fn click(app: &mut App, area: Rect) {
        mouse(app, MouseEventKind::Down(MouseButton::Left), area.x, area.y);
    }

    #[test]
    fn follow_views_share_session_selection_until_one_is_pinned() {
        let mut app = app_with_events(2);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let wall = app.layout.split(left, Dir::Vertical, 0.68).unwrap();
        app.set_kind_in(wall, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(160, 28)).unwrap();
        frame(&mut app, &mut terminal);
        for pane in [left, right] {
            assert!(body_text(&app, &terminal, pane).contains("Brick 0"));
        }

        let button = app
            .hits
            .detail_pin_buttons
            .iter()
            .find(|(pane, _)| *pane == right)
            .unwrap()
            .1;
        let toolbar = terminal.backend().buffer();
        assert_eq!(toolbar[(button.x, button.y)].symbol(), "");
        assert_eq!(toolbar[(button.x + 1, button.y)].symbol(), "│");
        click(&mut app, button);
        assert_eq!(app.layout.focus(), right);
        let second_brick = app
            .hits
            .blocks
            .iter()
            .find(|(index, _)| *index == 1)
            .unwrap()
            .1;
        click(&mut app, second_brick);
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, left).contains("Brick 1"));
        assert!(body_text(&app, &terminal, right).contains("Brick 0"));
        assert_eq!(
            terminal.backend().buffer()[(button.x, button.y)].fg,
            app.theme.palette().accent
        );

        // Focus the right pane through its actual tab hit target, then use the pin shortcut.
        let detail_tab = app
            .hits
            .tabs
            .iter()
            .find(|(kind, pane, _)| *kind == Kind::Detail && *pane == right)
            .unwrap()
            .2;
        click(&mut app, detail_tab);
        key(&mut app, KeyCode::Char('p'));
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, right).contains("Brick 1"));
        assert_ne!(
            terminal.backend().buffer()[(button.x, button.y)].fg,
            app.theme.palette().accent
        );
    }

    #[test]
    fn text_selection_stays_in_its_pane_in_both_split_directions() {
        for dir in [Dir::Horizontal, Dir::Vertical] {
            let mut app = app_with_events(4);
            let origin = app.layout.focus();
            let other = app.layout.split(origin, dir, 0.59).unwrap();
            app.set_kind_in(origin, Kind::Answer);
            app.set_kind_in(other, Kind::System);
            app.handle_paste("NEIGHBOR");
            let mut terminal = Terminal::new(TestBackend::new(95, 26)).unwrap();
            frame(&mut app, &mut terminal);
            let source = app
                .hits
                .text_areas
                .iter()
                .find(|a| a.pane == origin)
                .unwrap()
                .rect;
            let neighbor = app
                .hits
                .text_areas
                .iter()
                .find(|a| a.pane == other)
                .unwrap()
                .rect;
            mouse(
                &mut app,
                MouseEventKind::Down(MouseButton::Left),
                source.x,
                source.y,
            );
            frame(&mut app, &mut terminal);
            mouse(
                &mut app,
                MouseEventKind::Drag(MouseButton::Left),
                neighbor.x,
                neighbor.y,
            );
            frame(&mut app, &mut terminal);
            assert!(app.take_selection_copy().is_none());
            mouse(
                &mut app,
                MouseEventKind::Up(MouseButton::Left),
                neighbor.x,
                neighbor.y,
            );
            frame(&mut app, &mut terminal);
            let copied = app.take_selection_copy().unwrap().to_owned();
            assert!(copied.starts_with("Waiting for a question."));
            assert!(!copied.contains("NEIGHBOR"));
            assert_eq!(app.selection.as_ref().unwrap().area.pane, origin);
            assert!(terminal.backend().buffer()[(source.x, source.y)]
                .modifier
                .contains(ratatui::style::Modifier::REVERSED));

            let shifted_copy = KeyEvent::new(
                KeyCode::Char('C'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            );
            app.handle_key(shifted_copy, 2);
            frame(&mut app, &mut terminal);
            assert_eq!(app.take_selection_copy(), Some(copied.as_str()));

            if dir == Dir::Horizontal {
                key(&mut app, KeyCode::Esc);
                assert_eq!(app.kind_in(origin), Kind::Answer);
            } else {
                app.shortcuts.restore_preferences("F12 = Ctrl+Shift+c\n");
                app.handle_key(shifted_copy, 2);
                assert!(app.settings_open);
                assert!(app.take_selection_copy().is_none());
            }
            assert!(app.selection.is_none());
        }
    }

    #[test]
    fn text_selection_yields_to_controls_and_shift_drag() {
        let mut app = app_with_events(4);
        let (origin, _) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        frame(&mut app, &mut terminal);
        let scrollbar = app.hits.detail_scrollbars[0];
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            scrollbar.track.x,
            scrollbar.thumb.y,
        );
        assert!(app.detail_scroll_drag.is_some());
        assert!(app.selection.is_none());
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            scrollbar.track.x,
            scrollbar.thumb.y,
        );

        let divider = app.hits.dividers[0].line;
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            divider.x,
            divider.y,
        );
        assert!(app.drag.is_some());
        assert!(app.selection.is_none());
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            divider.x,
            divider.y,
        );

        let tab = app
            .hits
            .tabs
            .iter()
            .find(|&&(kind, pane, _)| kind == Kind::System && pane == origin)
            .unwrap()
            .2;
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            tab.x,
            tab.y,
        );
        assert_eq!(app.kind_in(origin), Kind::System);
        assert!(app.selection.is_none());
        frame(&mut app, &mut terminal);

        let request = app
            .hits
            .text_areas
            .iter()
            .find(|area| area.pane == origin)
            .unwrap()
            .rect;
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column: request.x,
                    row: request.y,
                    modifiers: KeyModifiers::SHIFT,
                },
                2,
            );
        }
        assert!(app.selection.is_none());
    }

    #[test]
    fn text_selection_invalidates_before_copy_after_view_changes() {
        let mut app = app_with_events(4);
        let (origin, _) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        let select = |app: &mut App, terminal: &mut Terminal<TestBackend>| {
            frame(app, terminal);
            let rect = app
                .hits
                .text_areas
                .iter()
                .find(|area| area.pane == origin)
                .unwrap()
                .rect;
            mouse(app, MouseEventKind::Down(MouseButton::Left), rect.x, rect.y);
            frame(app, terminal);
            mouse(
                app,
                MouseEventKind::Drag(MouseButton::Left),
                rect.x + 8,
                rect.y + 2,
            );
            mouse(
                app,
                MouseEventKind::Up(MouseButton::Left),
                rect.x + 8,
                rect.y + 2,
            );
            frame(app, terminal);
            assert!(app.selection.as_ref().unwrap().text().is_some());
            rect
        };
        let rect = select(&mut app, &mut terminal);
        mouse(&mut app, MouseEventKind::ScrollDown, rect.x, rect.y);
        assert!(app.selection.is_none());

        select(&mut app, &mut terminal);
        app.view_mut().sel = Some(1);
        frame(&mut app, &mut terminal);
        assert!(app.selection.is_none());
        assert!(app.take_selection_copy().is_none());

        select(&mut app, &mut terminal);
        terminal.backend_mut().resize(90, 24);
        frame(&mut app, &mut terminal);
        assert!(app.selection.is_none());

        select(&mut app, &mut terminal);
        app.close_focused_pane();
        assert!(app.selection.is_none());
    }

    #[test]
    fn detail_input_and_scrollbars_use_the_receiving_panes_geometry() {
        let mut app = app_with_events(2);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let below = app.layout.split(left, Dir::Vertical, 0.45).unwrap();
        app.set_kind_in(below, Kind::System);
        app.layout.set_focus(left);
        let mut terminal = Terminal::new(TestBackend::new(140, 26)).unwrap();
        frame(&mut app, &mut terminal);
        let bar = |app: &App, pane| {
            *app.hits
                .detail_scrollbars
                .iter()
                .find(|bar| bar.pane == pane)
                .unwrap()
        };
        let left_bar = bar(&app, left);
        let right_bar = bar(&app, right);
        assert_ne!(left_bar.track.height, right_bar.track.height);
        assert_ne!(left_bar.max_scroll, right_bar.max_scroll);

        key(&mut app, KeyCode::PageDown);
        assert_eq!(app.details[&left].viewport.scroll, left_bar.track.height);
        mouse(
            &mut app,
            MouseEventKind::ScrollDown,
            right_bar.track.x - 1,
            right_bar.track.y,
        );
        assert_eq!(app.details[&right].viewport.scroll, 3);
        key(&mut app, KeyCode::Char('j'));
        assert_eq!(app.layout.focus(), left);
        assert_eq!(app.details[&right].viewport.scroll, 3);
        key(&mut app, KeyCode::Char('k'));
        assert_eq!(app.details[&right].viewport.scroll, 3);
        assert_eq!(app.view().sel, Some(0));

        frame(&mut app, &mut terminal);
        let right_bar = bar(&app, right);
        click(&mut app, right_bar.thumb);
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            left_bar.track.x,
            right_bar.track.bottom(),
        );
        assert_eq!(app.details[&right].viewport.scroll, right_bar.max_scroll);
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            left_bar.track.x,
            right_bar.track.bottom(),
        );
        assert_eq!(app.details[&left].viewport.scroll, left_bar.track.height);

        // Resize only the split inside the left side. The right viewport and thumb stay put.
        frame(&mut app, &mut terminal);
        let right_thumb = bar(&app, right).thumb;
        let divider = app
            .hits
            .dividers
            .iter()
            .find(|divider| divider.dir == Dir::Vertical)
            .unwrap();
        app.layout.set_ratio(divider.split, 0.62);
        frame(&mut app, &mut terminal);
        assert_ne!(bar(&app, left).track.height, left_bar.track.height);
        assert_eq!(bar(&app, right).thumb, right_thumb);
        assert_eq!(app.details[&right].viewport.scroll, right_bar.max_scroll);
    }

    #[test]
    fn clock_redraws_only_when_a_running_detail_is_visible() {
        let mut app = app_with_events(1);
        app.session_started = true;
        app.animate = false;
        app.clock_ms = 0;
        app.session.total_ms = 2000;
        app.session.events[0].start_ms = 0;
        app.session.events[0].dur_ms = 1000;
        app.kinds.clear();
        assert!(!app.advance_session(100));
        assert_eq!(app.next_wakeup(), None);

        app.set_kind(Kind::Detail);
        assert_eq!(app.next_wakeup(), Some(Duration::from_millis(100)));
        assert!(app.advance_session(100));
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        frame(&mut app, &mut terminal);
        let pane = app.layout.focus();
        assert!(body_text(&app, &terminal, pane).contains("0.2s"));

        app.set_kind(Kind::Wall);
        assert!(!app.advance_session(100));
        assert_eq!(app.next_wakeup(), None);
        app.set_kind(Kind::Detail);
        assert!(app.advance_session(700));
        assert_eq!(app.next_wakeup(), None);
        assert!(!app.advance_session(100));
    }

    #[test]
    fn pinned_running_event_updates_without_animation_or_selection() {
        let mut app = app_with_events(2);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        app.session_started = true;
        app.animate = false;
        app.clock_ms = app.events()[1].start_ms;
        app.session.events[0].dur_ms = app.clock_ms - app.events()[0].start_ms + 225;
        app.session.events[0].outcome = data::Outcome::Completed;
        key(&mut app, KeyCode::Char('p'));
        app.view_mut().sel = Some(1);
        app.layout.set_focus(right);
        let mut terminal = Terminal::new(TestBackend::new(150, 20)).unwrap();
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, left).contains("running"));
        assert!(app.next_wakeup().unwrap() <= Duration::from_millis(100));
        assert!(app.advance_session(100));
        frame(&mut app, &mut terminal);
        assert!(body_text(&app, &terminal, left).contains("running"));

        // The completion still needs a redraw when ordinary clock redraws are quiet.
        app.set_kind_in(right, Kind::Shell(ShellId(0)));
        assert_eq!(app.next_wakeup(), Some(Duration::from_millis(125)));
        assert!(app.advance_session(125));
        app.set_kind_in(right, Kind::Detail);
        frame(&mut app, &mut terminal);
        let pinned = body_text(&app, &terminal, left);
        assert!(pinned.contains("Brick 0"));
        assert!(pinned.contains("done"));
        assert!(body_text(&app, &terminal, right).contains("Brick 1"));
    }

    #[test]
    fn detail_state_survives_switching_and_is_discarded_by_close_or_replace() {
        let mut app = app_with_events(2);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
        frame(&mut app, &mut terminal);
        key(&mut app, KeyCode::Char('p'));
        key(&mut app, KeyCode::End);
        let scroll = app.details[&left].viewport.scroll;
        assert!(scroll > 0);
        app.set_kind(Kind::Wall);
        app.view_mut().sel = Some(1);
        frame(&mut app, &mut terminal);
        app.set_kind(Kind::Detail);
        frame(&mut app, &mut terminal);
        assert_eq!(app.details[&left].viewport.scroll, scroll);
        assert_eq!(app.detail_event(left).unwrap().id, 0);

        app.close_focused_tab();
        assert!(!app.details.contains_key(&left));
        app.set_kind(Kind::Detail);
        frame(&mut app, &mut terminal);
        assert_eq!(app.details[&left].viewport.scroll, 0);
        assert_eq!(app.detail_event(left).unwrap().id, 1);

        app.layout.set_focus(right);
        key(&mut app, KeyCode::Char('p'));
        app.close_focused_pane();
        assert!(!app.details.contains_key(&right));
        key(&mut app, KeyCode::Char('p'));
        let saved = app.layout_preferences();
        assert!(app.restore_layout("invalid").is_none());
        assert_eq!(app.details[&left].pinned, Some(DetailId::Demo(1)));
        app.restore_layout(&saved).unwrap();
        assert!(app.details.is_empty());
        assert!(app.hits.detail_pin_buttons.is_empty());
        frame(&mut app, &mut terminal);
        assert_eq!(app.details[&left].pinned, None);
    }

    #[test]
    fn removed_event_and_session_restart_clear_pins() {
        let mut app = app_with_events(2);
        let pane = app.layout.focus();
        app.set_kind(Kind::Detail);
        app.view_mut().sel = Some(1);
        key(&mut app, KeyCode::Char('p'));
        assert_eq!(app.details[&pane].pinned, Some(DetailId::Demo(1)));
        app.session.events.swap(0, 1);
        app.view_mut().sel = Some(1);
        assert_eq!(app.detail_event(pane).unwrap().id, 1);
        app.session.events.remove(0);
        app.arrived = 1;
        app.view_mut().sel = Some(0);
        app.prepare_detail(pane);
        assert_eq!(app.details[&pane].pinned, None);
        assert_eq!(app.detail_event(pane).unwrap().id, 0);

        key(&mut app, KeyCode::Char('p'));
        app.restart_session(Mode::Live);
        assert!(app.details.is_empty());
        assert!(app.detail_event(pane).is_none());
    }

    #[test]
    fn answer_viewports_have_independent_wrap_limits_and_page_heights() {
        let mut app = app_with_events(1);
        let (left, right) = two_panes(&mut app, Kind::Answer);
        let below = app.layout.split(right, Dir::Vertical, 0.48).unwrap();
        app.set_kind_in(below, Kind::System);
        app.session.events[0].question = Some(Question {
            source: QuestionSource::User,
            answer: data::prototype_answer(),
        });
        let mut terminal = Terminal::new(TestBackend::new(74, 21)).unwrap();
        frame(&mut app, &mut terminal);
        app.layout.set_focus(right);
        key(&mut app, KeyCode::PageDown);
        let right_viewport = &app.answers[&right];
        let scroll = right_viewport.page.min(right_viewport.max_scroll);
        assert!(scroll > 2);
        assert_eq!(right_viewport.scroll, scroll);
        assert_eq!(app.answers[&left].scroll, 0);
        frame(&mut app, &mut terminal);
        assert_eq!(app.answers[&right].scroll, scroll);
        app.set_kind(Kind::Wall);
        frame(&mut app, &mut terminal);
        app.set_kind(Kind::Answer);
        frame(&mut app, &mut terminal);
        assert_eq!(app.answers[&right].scroll, scroll);
    }

    #[test]
    fn wheel_dispatch_at_every_split_cell() {
        let mut app =
            App::load_recording("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let bottom = app.layout.split(right, Dir::Vertical, 0.55).unwrap();
        let corner = app.layout.split(bottom, Dir::Horizontal, 0.45).unwrap();
        app.set_kind_in(bottom, Kind::Detail);
        app.set_kind_in(corner, Kind::Detail);
        for (w, h, focus, timeline) in [
            (148, 36, left, true),
            (114, 29, corner, false),
            (157, 43, right, true),
        ] {
            app.layout.set_focus(focus);
            app.show_timeline = timeline;
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            frame(&mut app, &mut terminal);
            assert_eq!(app.hits.timeline_track.is_some(), timeline);
            // Derive expected cells independently of the mouse hit list. Include the
            // scrollbar, exclude the border, tab strip and Detail action row.
            let panes = app.layout.panes(app.hits.tree.unwrap().0);
            assert_eq!(panes.len(), 4);
            for p in &panes {
                // Give every viewport room to move regardless of the recorded event length.
                app.prepare_detail(p.id).viewport.fit(1, 100);
            }
            for y in 0..h {
                for x in 0..w {
                    let owner = panes
                        .iter()
                        .find(|p| {
                            let r = p.area;
                            x > r.x && x + 1 < r.right() && y >= r.y + 3 && y + 1 < r.bottom()
                        })
                        .map(|p| p.id);
                    for _ in 0..2 {
                        mouse(&mut app, MouseEventKind::ScrollDown, x, y);
                    }
                    for p in &panes {
                        let v = &mut app.details.get_mut(&p.id).unwrap().viewport;
                        assert_eq!(
                            v.scroll,
                            if Some(p.id) == owner { 6 } else { 0 },
                            "pane {} at {x},{y}",
                            p.id
                        );
                        v.scroll = 0;
                    }
                    assert_eq!(app.layout.focus(), focus);
                }
            }
            app.layout.nudge(Dir::Horizontal, 0.1);
        }
    }

    #[test]
    fn wheel_ignores_chrome_and_never_retargets_keyboard() {
        let mut app = app_with_events(120);
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let below = app.layout.split(right, Dir::Vertical, 0.5).unwrap();
        app.set_kind_in(below, Kind::System);
        app.layout.set_focus(left);
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        frame(&mut app, &mut terminal);
        let mut edges = vec![(0, 0), (99, 27)];
        for d in &app.hits.dividers {
            edges.push((d.line.x, d.line.y));
            edges.push((d.line.right() - 1, d.line.bottom() - 1));
        }
        for (_, r) in &app.hits.pane_rects {
            edges.extend([
                (r.x, r.y),
                (r.right() - 1, r.bottom() - 1),
                (r.right() - 2, r.y + 1),
            ]);
        }
        app.view_mut().follow = true;
        for (x, y) in edges {
            mouse(&mut app, MouseEventKind::ScrollUp, x, y);
            assert!(app.view().follow, "{x},{y}");
        }
        let r = app
            .hits
            .text_areas
            .iter()
            .find(|a| a.pane == below)
            .unwrap()
            .rect;
        mouse(&mut app, MouseEventKind::ScrollDown, r.x, r.y);
        app.handle_paste("ignored");
        assert_eq!(app.layout.focus(), left);
        app.set_kind_in(below, Kind::Wall);
        mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
        assert!(app.view().follow);
        frame(&mut app, &mut terminal);
        mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
        assert!(!app.view().follow);
        assert_eq!(app.layout.focus(), left);

        // Do not trust a previous frame between changing a ratio and drawing.
        app.view_mut().follow = true;
        app.layout.nudge(Dir::Horizontal, 0.2);
        mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
        assert!(app.view().follow);
        let mut resized = Terminal::new(TestBackend::new(132, 42)).unwrap();
        frame(&mut app, &mut resized);
        let body = app
            .hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == below)
            .unwrap()
            .1;
        mouse(
            &mut app,
            MouseEventKind::ScrollUp,
            body.right() - 1,
            body.bottom() - 1,
        );
        assert!(!app.view().follow);
        assert_eq!(app.view().flow.width, body.width);
    }

    #[test]
    fn session_navigation_uses_the_receiving_pane_width() {
        let mut app = app_with_events(120);
        let (left, right) = two_panes(&mut app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
        frame(&mut app, &mut terminal);
        let pane_body = |pane| {
            app.hits
                .wall_bodies
                .iter()
                .find(|(id, _)| *id == pane)
                .unwrap()
                .1
        };
        let (left_body, right_body) = (pane_body(left), pane_body(right));
        let (tile, _, gap) = app.view().size.dims();
        let per_row = |width| usize::from((width + gap) / (tile + gap));
        let expected = per_row(left_body.width);
        assert_ne!(expected, per_row(right_body.width));
        assert_eq!(app.hits.wall, left_body);
        let expected_max = (app.arrived.div_ceil(expected) as u16)
            .saturating_sub(app.view().wall_window_h(app.window_rows, left_body.height));
        assert_eq!(app.hits.wall_max_scroll, usize::from(expected_max));
        key(&mut app, KeyCode::Char('j'));
        assert_eq!(app.view().sel, Some(expected));
        mouse(
            &mut app,
            MouseEventKind::ScrollUp,
            right_body.x,
            right_body.y,
        );
        assert_eq!(app.view().flow.width, right_body.width);
        // Independent views: the wheel re-flowed the pane it landed in and left the
        // other pane's inspection position untouched.
        let right_view = app.view_id(right, None).unwrap();
        let left_view = app.view_id(left, None).unwrap();
        assert_eq!(app.views.get(right_view).flow.width, right_body.width);
        assert_eq!(app.views.get(right_view).sel, None);
        assert_eq!(app.views.get(left_view).sel, Some(expected));
    }
    fn alt_z(app: &mut App) {
        app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT), 5);
    }

    fn row_text(terminal: &Terminal<TestBackend>, y: u16, x: u16, width: u16) -> String {
        let buffer = terminal.backend().buffer();
        (x..x + width)
            .map(|column| buffer[(column, y)].symbol().to_owned())
            .collect()
    }

    #[test]
    fn zoom_maximizes_the_focused_pane_and_restores_the_nested_split() {
        let mut app = app_with_events(4);
        let left = app.layout.focus();
        let right = app.layout.split(left, Dir::Horizontal, 0.62).unwrap();
        let bottom = app.layout.split(right, Dir::Vertical, 0.45).unwrap();
        app.layout.set_ratio(2, 0.31);
        app.set_kind_in(left, Kind::Wall);
        app.set_kind_in(right, Kind::Detail);
        app.set_kind_in(bottom, Kind::Answer);
        let mut terminal = Terminal::new(TestBackend::new(140, 36)).unwrap();
        frame(&mut app, &mut terminal);

        let tree = app.hits.tree.unwrap().0;
        let before = app.hits.pane_rects.clone();
        let ratios = app.layout.ratio_of(1).zip(app.layout.ratio_of(2));
        assert_eq!(before.len(), 3);

        app.layout.set_focus(right);
        let saved = app.layout_preferences();
        alt_z(&mut app);
        frame(&mut app, &mut terminal);

        assert_eq!(app.zoomed(), Some(right));
        assert_eq!(
            app.hits.pane_rects,
            [(right, tree)],
            "one pane fills the tree"
        );
        assert!(app.hits.dividers.is_empty(), "no split lines while zoomed");
        assert!(
            app.hits.tabs.iter().all(|(_, owner, _)| *owner == right),
            "the maximized view owns every tab rectangle"
        );
        let tab = app
            .hits
            .tabs
            .iter()
            .find(|(kind, owner, _)| *owner == right && *kind == Kind::Detail)
            .expect("the zoomed pane keeps its tab strip");
        assert!(tab.2.y > tree.y && tab.2.y < tree.bottom());
        assert!(
            row_text(&terminal, tree.y, tree.x, tree.width).contains("ZOOM"),
            "the zoom indicator is drawn on the maximized border"
        );
        // Zoom is presentation: the tree, its ratios and the saved layout are untouched.
        assert_eq!(app.layout.ratio_of(1).zip(app.layout.ratio_of(2)), ratios);
        assert_eq!(app.layout_preferences(), saved);

        alt_z(&mut app);
        frame(&mut app, &mut terminal);

        assert_eq!(app.zoomed(), None);
        assert_eq!(
            app.hits.pane_rects, before,
            "the split comes back unchanged"
        );
        assert_eq!(app.hits.dividers.len(), 2);
        assert!(!row_text(&terminal, tree.y, tree.x, tree.width).contains("ZOOM"));
        assert_eq!(app.layout_preferences(), saved);
    }

    #[test]
    fn a_zoomed_pane_keeps_its_tabs_and_switches_them() {
        let mut app = app_with_events(4);
        let (left, _right) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        app.layout.set_focus(left);
        alt_z(&mut app);
        frame(&mut app, &mut terminal);

        let tree = app.hits.tree.unwrap().0;
        assert_eq!(app.hits.pane_rects, [(left, tree)]);
        let session_tab = app
            .hits
            .tabs
            .iter()
            .find(|(kind, owner, _)| *owner == left && *kind == Kind::Wall)
            .map(|(_, _, rect)| *rect)
            .expect("the Session tab is on the zoomed tab strip");
        click(&mut app, session_tab);
        assert_eq!(app.kind_in(left), Kind::Wall);
        assert_eq!(app.zoomed(), Some(left), "tab switching keeps the zoom");

        frame(&mut app, &mut terminal);
        assert_eq!(app.hits.pane_rects, [(left, tree)]);
        app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL), 5);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), Some(left));
        assert_eq!(app.hits.pane_rects, [(left, tree)]);
        assert_eq!(app.layout.focus(), left);
    }

    #[test]
    fn zoom_follows_window_resizing() {
        let mut app = app_with_events(3);
        let (left, _right) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        frame(&mut app, &mut terminal);
        app.layout.set_focus(left);
        alt_z(&mut app);
        for (width, height) in [(80, 24), (150, 40), (64, 20)] {
            terminal.resize(Rect::new(0, 0, width, height)).unwrap();
            terminal.backend_mut().resize(width, height);
            frame(&mut app, &mut terminal);
            let tree = app.hits.tree.unwrap().0;
            assert_eq!(tree.width, width);
            assert_eq!(app.zoomed(), Some(left));
            assert_eq!(
                app.hits.pane_rects,
                [(left, tree)],
                "the zoom fills {width}x{height}"
            );
            assert_eq!(app.hits.bodies.len(), 1);
        }
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        let tree = app.hits.tree.unwrap().0;
        assert_eq!(
            app.hits.pane_rects,
            app.layout
                .panes(tree)
                .into_iter()
                .map(|pane| (pane.id, pane.area))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn zoom_rebuilds_mouse_hit_regions_before_during_and_after() {
        let mut app = app_with_events(4);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        app.layout.set_focus(left);

        // Before zoom: clicking the neighbour's body moves focus there.
        let body = |app: &App, pane: PaneId| {
            app.hits
                .bodies
                .iter()
                .find(|(id, _, _)| *id == pane)
                .map(|(_, _, rect)| *rect)
                .unwrap()
        };
        let neighbour = body(&app, right);
        let hidden = body(&app, left);
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            neighbour.x + 1,
            neighbour.y + 1,
        );
        frame(&mut app, &mut terminal);
        assert_eq!(app.layout.focus(), right);

        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        let tree = app.hits.tree.unwrap().0;
        assert_eq!(app.hits.pane_rects, [(right, tree)]);
        assert!(
            app.current_geometry(),
            "hit rectangles must describe the zoomed view"
        );

        // A cell that used to belong to the hidden pane now routes to the maximized pane:
        // a click keeps focus here and a wheel scrolls this pane's viewport.
        let stale_cell = Rect::new(hidden.x + 2, hidden.y + 4, 1, 1);
        assert!(
            hidden.contains((stale_cell.x, stale_cell.y).into()),
            "the cell belonged to the pane that zoom hides"
        );
        let scroll_before = app
            .details
            .get(&right)
            .map_or(0, |view| view.viewport.scroll);
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            stale_cell.x,
            stale_cell.y,
        );
        mouse(
            &mut app,
            MouseEventKind::ScrollDown,
            stale_cell.x,
            stale_cell.y,
        );
        assert_eq!(app.layout.focus(), right);
        let scroll_after = app
            .details
            .get(&right)
            .map_or(0, |view| view.viewport.scroll);
        assert!(
            scroll_after > scroll_before,
            "the wheel reached the zoomed pane: {scroll_before} -> {scroll_after}"
        );

        // Leaving zoom puts the original regions back.
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        let neighbour = body(&app, left);
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            neighbour.x + 1,
            neighbour.y + 1,
        );
        frame(&mut app, &mut terminal);
        assert_eq!(app.layout.focus(), left);
        assert!(app.current_geometry());
    }

    #[test]
    fn zoom_resizes_the_terminal_pty_and_restores_its_dimensions() {
        let mut app = App::new();
        let wall = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let shell_pane = app.layout.focus();
        assert_ne!(shell_pane, wall);
        let shell = app.focused_shell_id();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);

        let body = |app: &App| {
            app.hits
                .bodies
                .iter()
                .find(|(id, _, _)| *id == shell_pane)
                .map(|(_, _, rect)| *rect)
                .unwrap()
        };
        // The gutter is reserved before the pty size is chosen, so the pty is one column narrower.
        let normal_body = body(&app);
        let normal = app.shells[&shell].dimensions();
        assert_eq!(normal, (normal_body.width - 1, normal_body.height));

        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        let zoom_body = body(&app);
        let zoomed = app.shells[&shell].dimensions();
        assert_eq!(zoomed, (zoom_body.width - 1, zoom_body.height));
        assert!(
            zoomed.0 > normal.0 && zoomed.1 >= normal.1,
            "the maximized pty should grow: {normal:?} -> {zoomed:?}"
        );

        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.shells[&shell].dimensions(),
            normal,
            "restoring the split restores the pty dimensions"
        );
    }

    #[test]
    fn a_hidden_shell_keeps_running_while_its_neighbour_is_zoomed() {
        let mut app = App::new();
        let wall = app.layout.focus();
        app.split_focused(Dir::Horizontal);
        let shell_pane = app.layout.focus();
        let shell = app.focused_shell_id();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);

        app.layout.set_focus(wall);
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), Some(wall));
        assert!(
            !app.hits.bodies.iter().any(|(id, _, _)| *id == shell_pane),
            "the shell pane is hidden while the wall is zoomed"
        );

        {
            let tab = app.shells.get_mut(&shell).unwrap();
            tab.paste("echo ZOOM_BACKGROUND");
            tab.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        }
        let painted = |app: &App| {
            app.shells[&shell]
                .screen_snapshot()
                .lines
                .iter()
                .any(|line| {
                    let text: String = line.iter().map(|cell| cell.text.as_str()).collect();
                    text.trim() == "ZOOM_BACKGROUND"
                })
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !painted(&app) {
            assert!(
                Instant::now() < deadline,
                "the hidden pty stopped producing output while zoomed"
            );
            std::thread::sleep(Duration::from_millis(10));
            app.pump_shells();
            frame(&mut app, &mut terminal);
        }
        // The pane is still hidden and the zoom survived the background work.
        assert_eq!(app.zoomed(), Some(wall));
        assert_eq!(app.layout.pane_count(), 2);
        assert!(app.shells[&shell].exit.is_none());
    }

    #[test]
    fn closing_the_zoomed_pane_restores_a_valid_workspace() {
        let mut app = app_with_events(3);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        frame(&mut app, &mut terminal);
        app.layout.set_focus(right);
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), Some(right));

        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL), 5);
        assert_eq!(app.layout.pane_count(), 1);
        assert_eq!(app.layout.focus(), left);
        assert_eq!(app.zoomed(), None);

        frame(&mut app, &mut terminal);
        let tree = app.hits.tree.unwrap().0;
        assert_eq!(app.hits.pane_rects, [(left, tree)]);
        assert!(app.hits.dividers.is_empty());
        assert_eq!(app.hits.bodies.len(), 1);
    }

    #[test]
    fn zoom_leaves_a_single_pane_workspace_valid() {
        let mut app = app_with_events(2);
        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        frame(&mut app, &mut terminal);
        let tree = app.hits.tree.unwrap().0;
        let before = app.layout_preferences();
        for _ in 0..3 {
            alt_z(&mut app);
            frame(&mut app, &mut terminal);
            assert_eq!(app.zoomed(), None, "there is nothing to maximize");
            assert_eq!(app.hits.pane_rects, [(app.layout.focus(), tree)]);
            assert_eq!(app.layout_preferences(), before);
        }
    }

    #[test]
    fn repeated_zoom_toggles_restore_the_layout_and_never_persist_the_override() {
        let mut app = app_with_events(3);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        app.layout.split(right, Dir::Vertical, 0.42);
        app.layout.set_ratio(2, 0.66);
        app.layout.set_focus(left);
        let mut terminal = Terminal::new(TestBackend::new(140, 36)).unwrap();
        frame(&mut app, &mut terminal);
        let before = app.hits.pane_rects.clone();
        let saved = app.layout_preferences();

        for _ in 0..4 {
            alt_z(&mut app);
            frame(&mut app, &mut terminal);
            assert_eq!(app.zoomed(), Some(left));
            assert_eq!(app.hits.pane_rects.len(), 1);
            assert_eq!(
                app.layout_preferences(),
                saved,
                "persisted preferences never describe the maximized view"
            );

            alt_z(&mut app);
            frame(&mut app, &mut terminal);
            assert_eq!(app.zoomed(), None);
            assert_eq!(app.hits.pane_rects, before);
            assert_eq!(app.layout_preferences(), saved);
        }

        // A layout saved while zoomed still restores the split, not the maximized view.
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        let saved_while_zoomed = app.layout_preferences();
        let mut restored = App::new();
        assert!(restored.restore_layout(&saved_while_zoomed).is_some());
        let mut other = Terminal::new(TestBackend::new(140, 36)).unwrap();
        frame(&mut restored, &mut other);
        assert_eq!(restored.zoomed(), None);
        assert_eq!(restored.hits.pane_rects, before);
        assert_eq!(restored.layout.preferences(), app.layout.preferences());
    }

    #[test]
    fn zoom_ends_when_focus_leaves_the_maximized_pane() {
        let mut app = app_with_events(3);
        let (left, right) = two_panes(&mut app, Kind::Detail);
        app.set_kind_in(left, Kind::Wall);
        app.set_kind_in(right, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        frame(&mut app, &mut terminal);
        app.layout.set_focus(right);
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), Some(right));

        // Esc returns to Session, which is a different pane, so the override ends.
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 5);
        frame(&mut app, &mut terminal);
        assert_eq!(app.layout.focus(), left);
        assert_eq!(app.zoomed(), None);
        assert_eq!(
            app.hits.pane_rects,
            app.layout
                .panes(app.hits.tree.unwrap().0)
                .into_iter()
                .map(|pane| (pane.id, pane.area))
                .collect::<Vec<_>>()
        );
    }
    #[test]
    fn pane_zoom_owns_its_shortcut_without_disturbing_the_others() {
        let shortcuts = crate::shortcuts::Shortcuts::new();
        let zoom = KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT);
        assert!(
            shortcuts.is_bound(zoom),
            "Alt+Z must be a registered binding"
        );
        assert_eq!(
            shortcuts.hint(KeyCode::Char('z'), KeyModifiers::ALT),
            "Alt+z"
        );
        let resolved = shortcuts
            .resolve(zoom, crate::shortcuts::Scope::Global)
            .expect("Alt+Z is global");
        assert_eq!(resolved.code, KeyCode::Char('z'));
        // The proposed Ctrl+G prefix collides with Show Session, which stays as it was.
        let show_session = shortcuts
            .resolve(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                crate::shortcuts::Scope::Global,
            )
            .expect("Ctrl+G is still Show Session");
        assert_eq!(show_session.code, KeyCode::Char('g'));
        // Ctrl+Z stays free for the terminal.
        assert!(!shortcuts.is_bound(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL)));
    }
}

#[cfg(test)]
mod close_tests {
    use super::*;

    #[test]
    fn closing_the_last_pane_requires_quit_confirmation() {
        let mut app = App::new();
        assert_eq!(app.layout.pane_count(), 1);
        app.close_focused_pane();
        assert!(app.confirm_quit);
        assert!(!app.quit);
    }

    #[test]
    fn tab_dropdown_changes_only_the_pane_that_owns_it() {
        let mut app = App::new();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let other = app.layout.focus();
        let other_kind = app.kind();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let (_, owner, tab) = *app
            .hits
            .tabs
            .iter()
            .find(|(_, id, _)| *id != other)
            .unwrap();
        let click = |button, column, row| MouseEvent {
            kind: MouseEventKind::Down(button),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_mouse(click(MouseButton::Right, tab.x, tab.y), 10);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let menu = app.hits.tab_menu.unwrap();
        app.handle_mouse(click(MouseButton::Left, menu.x + 1, menu.y + 3), 10);
        assert_eq!(app.kind_in(owner), pane::Kind::Answer);
        assert_eq!(app.kind_in(other), other_kind);
        assert!(app.tab_menu.is_none());
    }

    #[test]
    fn custom_shell_keeps_invalid_input_and_opens_a_corrected_path() {
        let mut app = App::new();
        let owner = app.layout.focus();
        app.tab_menu = Some((owner, Rect::new(2, 2, 8, 1)));
        app.open_shell_menu();
        let custom_index = app.shell_menu.as_ref().unwrap().choices.len();
        for _ in 0..custom_index {
            app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 10);
        }
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        app.handle_key(enter, 10);
        app.handle_paste(".");
        app.handle_key(enter, 10);
        let prompt = app.custom_shell.as_ref().unwrap();
        assert_eq!(prompt.input.text, ['.']);
        assert!(prompt.error.is_some());
        assert!(app.shells.is_empty());

        #[cfg(windows)]
        let shell = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
        #[cfg(not(windows))]
        let shell = std::path::PathBuf::from("/bin/sh");
        app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE), 10);
        app.handle_paste(&format!("\"{}\"", shell.display()));
        app.handle_key(enter, 10);
        assert!(app.custom_shell.is_none());
        let shell_id = app.focused_shell_id();
        assert_eq!(app.layout.focus(), owner);
        assert_eq!(app.shells[&shell_id].title(), crate::shell::label(&shell));
    }

    #[cfg(windows)]
    #[test]
    fn shell_dropdown_opens_command_prompt_in_the_menu_pane() {
        let mut app = App::new();
        let owner = app.layout.focus();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let (_, _, tab) = app.hits.tabs[0];
        let click = |button, column, row| MouseEvent {
            kind: MouseEventKind::Down(button),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_mouse(click(MouseButton::Right, tab.x, tab.y), 10);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let trigger = app.hits.shell_menu_trigger.unwrap();
        app.handle_mouse(click(MouseButton::Left, trigger.x, trigger.y), 10);
        let menu = app.shell_menu.as_ref().unwrap();
        let cmd = menu
            .choices
            .iter()
            .position(|path| crate::shell::label(path).eq_ignore_ascii_case("cmd"))
            .expect("Command Prompt should be detected on Windows");
        for _ in 0..cmd {
            app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 10);
        }
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let (popup, first) = app.hits.shell_menu.unwrap();
        assert_eq!(popup.x, app.hits.tab_menu.unwrap().right());
        app.handle_mouse(
            click(
                MouseButton::Left,
                popup.x + 1,
                popup.y + 1 + (cmd - first) as u16,
            ),
            10,
        );
        let shell_id = app.focused_shell_id();
        assert_eq!(app.layout.focus(), owner);
        assert!(app.shells[&shell_id].title().eq_ignore_ascii_case("cmd"));
        assert!(app.tab_menu.is_none());
        assert!(app.shell_menu.is_none());
    }

    #[test]
    fn clicking_plus_adds_a_tab_and_keeps_plus_at_the_same_position() {
        let mut app = App::new();
        let backend = ratatui::backend::TestBackend::new(80, 24);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let (id, plus) = app.hits.add_session_tabs[0];
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: plus.x,
            row: plus.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_mouse(click, 5);
        assert_eq!(app.kind_in(id), pane::Kind::SessionTab(1));
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert_eq!(app.hits.add_session_tabs[0], (id, plus));
        app.handle_mouse(click, 5);
        assert_eq!(app.kind_in(id), pane::Kind::SessionTab(2));
        app.prev_tab();
        assert_eq!(app.kind_in(id), pane::Kind::SessionTab(1));
        app.close_focused_tab();
        assert_eq!(app.extra_session_tabs(id), &[2]);
        assert_eq!(app.layout.pane_count(), 1);
    }

    #[test]
    fn closing_session_hides_its_tab_and_keeps_the_pane_open() {
        let mut app = App::new();
        let close = KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT);
        let id = app.layout.focus();

        app.handle_key(close, 5);
        assert_eq!(app.kind(), pane::Kind::Detail);
        assert!(!app.tab_is_open(id, pane::Kind::Wall));
        assert_eq!(app.layout.pane_count(), 1);
        assert!(!app.quit);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert!(!app
            .hits
            .tabs
            .iter()
            .any(|&(kind, _, _)| kind == pane::Kind::Wall));

        app.handle_key(close, 5);
        app.handle_key(close, 5);
        app.handle_key(close, 5);
        assert_eq!(app.kind(), pane::Kind::System);
        assert!(app.tab_is_open(id, pane::Kind::System));
        assert!(!app.can_close_focused_tab());
    }

    #[test]
    fn closing_a_tab_returns_to_session_without_closing_its_pane() {
        let mut app = App::new();
        app.set_kind(pane::Kind::Detail);
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
        assert_eq!(app.kind(), pane::Kind::Wall);
        assert_eq!(app.layout.pane_count(), 1);
        assert!(!app.quit);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert!(!app
            .hits
            .tabs
            .iter()
            .any(|(tab, _, _)| *tab == pane::Kind::Detail));
        app.next_tab();
        assert_eq!(app.kind(), pane::Kind::Answer);

        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let (_, plus) = app.hits.add_session_tabs[0];
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: plus.x,
                row: plus.y,
                modifiers: KeyModifiers::SHIFT,
            },
            5,
        );
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        assert!(app
            .hits
            .tabs
            .iter()
            .any(|(tab, _, _)| *tab == pane::Kind::Detail));
    }

    #[test]
    fn close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = App::new();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let focused = app.layout.focus();
        let shell = pane::Kind::Shell(app.focused_shell_id());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let (_, wall) = app
            .hits
            .pane_rects
            .iter()
            .find(|(id, _)| *id != focused)
            .unwrap();
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Moved,
                column: wall.x,
                row: wall.y,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );

        app.add_session_tab(focused);
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
        assert_eq!(app.layout.focus(), focused);
        assert_eq!(app.kind_in(focused), shell);
        assert!(app.extra_session_tabs(focused).is_empty());
        assert_eq!(app.layout.pane_count(), 2);
    }

    /// The wall is closable like any other pane once there is more than one.
    #[test]
    fn the_wall_pane_can_be_closed_when_it_is_not_the_last() {
        let mut app = App::new();
        app.split_focused(crate::bsp::Dir::Vertical);
        assert_eq!(app.layout.pane_count(), 2);
        app.layout.set_focus(0);
        assert_eq!(app.kind_in(0), pane::Kind::Wall);
        app.close_focused_pane();
        assert_eq!(app.layout.pane_count(), 1);
        assert!(!app.quit, "one pane is left, so the app stays up");
        assert!(
            !app.kinds.contains_key(&0),
            "the wall's kind went with its pane"
        );
    }
}

#[cfg(test)]
mod shell_identity_tests {
    use super::*;
    use pane::Kind;
    use ratatui::backend::TestBackend;

    fn open_shared_shell(app: &mut App) -> ShellId {
        #[cfg(windows)]
        let shell = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
        #[cfg(not(windows))]
        let shell = std::path::PathBuf::from("/bin/sh");
        attach_shared_shell(app, &shell)
    }

    /// How to talk to a shell: cmd.exe and POSIX shells spell these differently.
    fn flavor(app: &App, shell: ShellId) -> &'static str {
        match app.shells[&shell].title() {
            "cmd" | "powershell" | "pwsh" => "cmd",
            _ => "posix",
        }
    }

    fn screen(app: &App, shell: ShellId) -> String {
        app.shells[&shell]
            .screen_snapshot()
            .lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Types a command into `pane`'s terminal, exactly as a user would.
    fn run_in(app: &mut App, pane: crate::bsp::PaneId, shell: ShellId, command: &str) {
        app.set_kind_in(pane, pane::Kind::Shell(shell));
        app.layout.set_focus(pane);
        app.handle_paste(command);
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
    }

    /// Waits until the shell has printed something and then gone quiet.
    ///
    /// Input written while a child is still starting, or still handling an interrupt, is dropped by
    /// ConPTY, so the tests type only once the terminal has settled.
    fn wait_quiet(app: &mut App, shell: ShellId) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut idle = Instant::now();
        loop {
            if app.pump_shells() {
                idle = Instant::now();
            }
            let text = screen(app, shell);
            if !text.trim().is_empty() && idle.elapsed() >= Duration::from_millis(250) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the shell never settled:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for(app: &mut App, shell: ShellId, needle: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.pump_shells();
            if screen(app, shell).contains(needle) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "terminal never printed {needle:?}; it shows:\n{}",
                screen(app, shell)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens a terminal with Ctrl+R in the focused pane, as a user would.
    fn terminal_in_focused(app: &mut App) -> ShellId {
        let pane = app.layout.focus();
        ctrl_r(app);
        let shell = app.focused_shell_id();
        assert_eq!(app.shells[&shell].owner, Some(pane));
        wait_quiet(app, shell);
        shell
    }

    /// Splits the focused pane, which hands the new pane a terminal of its own.
    fn split_with_terminal(app: &mut App, dir: crate::bsp::Dir) -> (crate::bsp::PaneId, ShellId) {
        app.split_focused(dir);
        let pane = app.layout.focus();
        let shell = app.focused_shell_id();
        assert_eq!(app.shells[&shell].owner, Some(pane));
        wait_quiet(app, shell);
        (pane, shell)
    }

    #[test]
    fn terminals_in_two_panes_keep_working_directory_and_environment_separate() {
        let mut app = App::new();
        let a = app.layout.focus();
        let shell_a = terminal_in_focused(&mut app);
        let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
        assert_ne!(shell_a, shell_b);

        let dir_a = std::env::temp_dir().join(format!("gevh-own-a-{}", std::process::id()));
        let dir_b = std::env::temp_dir().join(format!("gevh-own-b-{}", std::process::id()));
        for dir in [&dir_a, &dir_b] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let posix_a = flavor(&app, shell_a) == "posix";
        let path_a = dir_a.to_string_lossy().replace('\\', "/");
        let path_b = dir_b.to_string_lossy().replace('\\', "/");

        if posix_a {
            run_in(&mut app, a, shell_a, &format!("cd \"{path_a}\""));
            run_in(&mut app, a, shell_a, "export GEVH_PANE_VAR=alpha");
            run_in(&mut app, a, shell_a, "echo PWD_A:$PWD");
            run_in(&mut app, a, shell_a, "echo ENV_A:$GEVH_PANE_VAR");
            run_in(&mut app, b, shell_b, &format!("cd \"{path_b}\""));
            run_in(&mut app, b, shell_b, "echo PWD_B:$PWD");
            run_in(&mut app, b, shell_b, "echo ENV_B:$GEVH_PANE_VAR");
        } else {
            run_in(&mut app, a, shell_a, &format!("cd /d \"{path_a}\""));
            run_in(&mut app, a, shell_a, "set GEVH_PANE_VAR=alpha");
            run_in(&mut app, a, shell_a, "echo PWD_A:%CD%");
            run_in(&mut app, a, shell_a, "echo ENV_A:%GEVH_PANE_VAR%");
            run_in(&mut app, b, shell_b, &format!("cd /d \"{path_b}\""));
            run_in(&mut app, b, shell_b, "echo PWD_B:%CD%");
            run_in(&mut app, b, shell_b, "echo ENV_B:%GEVH_PANE_VAR%");
        }

        wait_for(&mut app, shell_a, "ENV_A:alpha");
        wait_for(&mut app, shell_b, "ENV_B:");
        let text_a = screen(&app, shell_a);
        let text_b = screen(&app, shell_b);

        // Working directory: each pane reports its own and never the other's.
        let name_a = dir_a.file_name().unwrap().to_string_lossy().to_string();
        let name_b = dir_b.file_name().unwrap().to_string_lossy().to_string();
        let pwd_a = text_a
            .lines()
            .find(|line| line.trim_start().starts_with("PWD_A:"))
            .unwrap_or_default();
        let pwd_b = text_b
            .lines()
            .find(|line| line.trim_start().starts_with("PWD_B:"))
            .unwrap_or_default();
        assert!(
            pwd_a.contains(&name_a) && !pwd_a.contains(&name_b),
            "pane A working directory: {pwd_a:?}\n{text_a}"
        );
        assert!(
            pwd_b.contains(&name_b) && !pwd_b.contains(&name_a),
            "pane B working directory: {pwd_b:?}\n{text_b}"
        );
        assert!(
            !text_a.contains("PWD_B:"),
            "pane A never ran pane B's command"
        );
        assert!(
            !text_b.contains("PWD_A:"),
            "pane B never ran pane A's command"
        );
        // Environment: A's variable does not leak into B.
        assert!(text_a
            .lines()
            .any(|line| line.trim_start().starts_with("ENV_A:alpha")));
        assert!(
            !text_b.contains("alpha"),
            "pane B sees pane A's environment:\n{text_b}"
        );
        // Scrollback: B never saw A's output.
        assert!(!text_b.contains("ENV_A:"));

        for dir in [dir_a, dir_b] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn interrupting_one_terminal_leaves_the_other_alone() {
        let mut app = App::new();
        let a = app.layout.focus();
        let shell_a = terminal_in_focused(&mut app);
        let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);

        run_in(&mut app, b, shell_b, "echo BEFORE_B");
        wait_for(&mut app, shell_b, "BEFORE_B");

        let busy = if flavor(&app, shell_a) == "posix" {
            "sleep 30"
        } else {
            "ping -n 30 127.0.0.1 > nul"
        };
        run_in(&mut app, a, shell_a, busy);
        std::thread::sleep(Duration::from_millis(300));

        // Ctrl+C in pane A interrupts its foreground child and nothing else.
        app.layout.set_focus(a);
        app.set_kind_in(a, pane::Kind::Shell(shell_a));
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 10);
        assert!(
            !app.confirm_quit,
            "the interrupt reached the terminal, not the quit prompt"
        );
        wait_quiet(&mut app, shell_a);

        run_in(&mut app, a, shell_a, "echo AFTER_A");
        wait_for(&mut app, shell_a, "AFTER_A");
        // Pane B was never interrupted and still answers.
        run_in(&mut app, b, shell_b, "echo AFTER_B");
        wait_for(&mut app, shell_b, "AFTER_B");
        assert!(screen(&app, shell_b).contains("BEFORE_B"));
        assert!(!screen(&app, shell_b).contains("AFTER_A"));
    }

    #[test]
    fn closing_one_terminal_keeps_the_other_running() {
        let mut app = App::new();
        let a = app.layout.focus();
        let shell_a = terminal_in_focused(&mut app);
        let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
        run_in(&mut app, b, shell_b, "echo STILL_HERE");
        wait_for(&mut app, shell_b, "STILL_HERE");

        // Close pane A's terminal tab from the keyboard.
        app.layout.set_focus(a);
        app.set_kind_in(a, pane::Kind::Shell(shell_a));
        app.close_focused_tab();
        assert!(
            !app.shells.contains_key(&shell_a),
            "the closed tab's shell is released"
        );
        assert!(app.shells.contains_key(&shell_b));
        assert!(!app.shells.get_mut(&shell_b).unwrap().exited());
        assert!(app.tab_is_open(b, pane::Kind::Shell(shell_b)));

        run_in(&mut app, b, shell_b, "echo AFTER_CLOSE");
        wait_for(&mut app, shell_b, "AFTER_CLOSE");
    }

    #[test]
    fn nested_splits_each_own_their_terminal() {
        let mut app = App::new();
        let a = app.layout.focus();
        let shell_a = terminal_in_focused(&mut app);
        let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
        let (c, shell_c) = split_with_terminal(&mut app, crate::bsp::Dir::Vertical);

        let mut owned = vec![(a, shell_a), (b, shell_b), (c, shell_c)];
        owned.sort_by_key(|(pane, _)| *pane);
        assert_eq!(app.shells.len(), 3);
        for (pane, shell) in &owned {
            assert_eq!(app.shells[shell].owner, Some(*pane));
            assert_eq!(
                open_shell_tabs(&app, *pane),
                vec![*shell],
                "pane {pane} shows exactly its own terminal"
            );
        }
    }

    #[test]
    fn restored_and_preset_terminals_stay_with_their_pane() {
        let mut app = App::new();
        let a = app.layout.focus();
        let _ = terminal_in_focused(&mut app);
        let (b, _) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
        let saved = app.layout_preferences();

        let mut reopened = App::new();
        reopened.restore_layout(&saved).unwrap();
        reopened.open_restored_terminals();
        for pane in [a, b] {
            let tabs = open_shell_tabs(&reopened, pane);
            assert_eq!(tabs.len(), 1, "pane {pane} restores one terminal");
            assert_eq!(reopened.shells[&tabs[0]].owner, Some(pane));
        }
        assert_ne!(
            open_shell_tabs(&reopened, a),
            open_shell_tabs(&reopened, b),
            "restored terminals are not the same shell"
        );
        assert_eq!(reopened.layout_preferences(), saved);

        // The same holds when the layout arrives as a preset.
        app.layout_presets.push(("Owned".to_owned(), saved.clone()));
        app.choose_layout(0);
        app.choose_layout(4);
        for pane in [a, b] {
            let tabs = open_shell_tabs(&app, pane);
            assert_eq!(tabs.len(), 1);
            assert_eq!(app.shells[&tabs[0]].owner, Some(pane));
        }
        assert_eq!(app.current_layout_preferences(), saved);
    }

    #[test]
    fn zooming_a_pane_does_not_change_its_terminal() {
        let mut app = App::new();
        let a = app.layout.focus();
        let shell_a = terminal_in_focused(&mut app);
        let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        let render = |terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
                      app: &mut App| {
            terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        };
        render(&mut terminal, &mut app);

        run_in(&mut app, b, shell_b, "echo ZOOM_KEEPS");
        wait_for(&mut app, shell_b, "ZOOM_KEEPS");

        app.layout.set_focus(b);
        let before = app.kind_in(b);
        app.toggle_zoom();
        render(&mut terminal, &mut app);
        assert_eq!(app.zoomed(), Some(b));
        assert_eq!(app.kind_in(b), before, "the zoomed pane keeps its tab");
        assert_eq!(open_shell_tabs(&app, b), vec![shell_b]);
        assert_eq!(app.shells[&shell_b].owner, Some(b));

        app.toggle_zoom();
        render(&mut terminal, &mut app);
        assert_eq!(app.zoomed(), None);
        assert_eq!(app.kind_in(b), before);
        assert_eq!(open_shell_tabs(&app, a), vec![shell_a]);
        assert_eq!(open_shell_tabs(&app, b), vec![shell_b]);
        assert!(
            screen(&app, shell_b).contains("ZOOM_KEEPS"),
            "scrollback survives the zoom"
        );
    }

    /// Adds a shell no pane owns: the explicit-attachment model. Nothing a key press or a panel
    /// split does produces one any more, so these regressions attach one themselves.
    fn attach_shared_shell(app: &mut App, shell: &std::path::Path) -> ShellId {
        let tab = app.spawn_shell(shell).unwrap();
        let id = app.insert_detached_shell(tab);
        app.set_kind(pane::Kind::Shell(id));
        id
    }

    fn ctrl_r(app: &mut App) {
        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL), 5);
    }

    #[test]
    fn every_terminal_tab_belongs_to_the_pane_that_opened_it() {
        let mut app = App::new();
        let a = app.layout.focus();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let b = app.layout.focus();
        // Ctrl+R twice in the new pane: three terminals exist, one owned by each pane.
        ctrl_r(&mut app);
        let b_tabs = open_shell_tabs(&app, b);
        assert_eq!(b_tabs.len(), 2, "the split shell and the new one");

        app.layout.set_focus(a);
        ctrl_r(&mut app);
        let a_tabs = open_shell_tabs(&app, a);

        assert_eq!(a_tabs.len(), 1, "pane A shows only the terminal it opened");
        assert_eq!(
            open_shell_tabs(&app, b),
            b_tabs,
            "pane B is not handed A's terminal"
        );
        for shell in a_tabs {
            assert_eq!(app.shells[&shell].owner, Some(a));
            assert!(!b_tabs.contains(&shell));
        }
        for shell in b_tabs {
            assert_eq!(app.shells[&shell].owner, Some(b));
        }
    }

    fn open_shell_tabs(app: &App, pane: crate::bsp::PaneId) -> Vec<ShellId> {
        app.open_tabs(pane)
            .filter_map(|kind| match kind {
                Kind::Shell(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn text_selection_copies_with_ctrl_c_then_restores_interrupt() {
        let mut app = App::new();
        let id = open_shared_shell(&mut app);
        let mut terminal = ratatui::Terminal::new(TestBackend::new(90, 20)).unwrap();
        let render = |terminal: &mut ratatui::Terminal<TestBackend>, app: &mut App| {
            terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        };
        render(&mut terminal, &mut app);
        #[cfg(windows)]
        let command = "for /L %i in (1,1,60) do @echo SELECTION_TEST";
        #[cfg(not(windows))]
        let command = "i=0; while [ $i -lt 60 ]; do echo SELECTION_TEST; i=$((i+1)); done";
        app.handle_paste(command);
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        app.handle_key(enter, 20);
        app.handle_paste("echo SELECTION_DONE");
        app.handle_key(enter, 20);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let tab = app.shells.get_mut(&id).unwrap();
            let screen = tab.screen_snapshot();
            if screen.lines.iter().any(|line| {
                let text: String = line.iter().map(|cell| cell.text.as_str()).collect();
                text.trim() == "SELECTION_DONE"
            }) {
                assert!(screen.history >= 30);
                tab.scroll_to(1);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "shell did not finish writing scrollback"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        render(&mut terminal, &mut app);
        let rect = app.hits.text_areas[0].rect;
        for (kind, column) in [
            (MouseEventKind::Down(MouseButton::Left), rect.x),
            (MouseEventKind::Drag(MouseButton::Left), rect.x + 5),
            (MouseEventKind::Up(MouseButton::Left), rect.x + 5),
        ] {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column,
                    row: rect.y + 2,
                    modifiers: KeyModifiers::NONE,
                },
                20,
            );
            render(&mut terminal, &mut app);
        }
        assert_eq!(app.take_selection_copy(), Some("SELECT"));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        app.handle_key(ctrl_c, 20);
        render(&mut terminal, &mut app);
        assert_eq!(app.take_selection_copy(), Some("SELECT"));
        assert!(!app.confirm_quit);
        assert!(app.selection.as_ref().unwrap().is_active());

        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column: rect.x + 10,
                    row: rect.y + 2,
                    modifiers: KeyModifiers::NONE,
                },
                20,
            );
        }
        render(&mut terminal, &mut app);
        assert!(app.selection.is_none());
        assert!(app.take_selection_copy().is_none());
        app.handle_key(ctrl_c, 20);
        assert!(!app.confirm_quit);
        assert_eq!(app.shells[&id].screen_snapshot().scrollback, 0);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 20);

        app.shortcuts.restore_preferences("Ctrl+c = F6\n");
        app.handle_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE), 20);
        assert!(app.confirm_quit);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 20);
        app.handle_key(ctrl_c, 20);
        assert!(!app.confirm_quit);
        // PtyTab::write returns the shell to the live viewport before sending input.
        assert_eq!(app.shells[&id].screen_snapshot().scrollback, 0);
    }

    #[test]
    fn removing_first_middle_and_last_keeps_survivor_order_and_input_routing() {
        let mut app = App::new();
        let original = app.layout.focus();
        let first = open_shared_shell(&mut app);
        let survivor = open_shared_shell(&mut app);
        let middle = open_shared_shell(&mut app);
        let last = open_shared_shell(&mut app);
        let other = app
            .layout
            .split(original, crate::bsp::Dir::Horizontal, 0.5)
            .unwrap();
        app.set_kind_in(other, Kind::Shell(survivor));
        app.layout.set_focus(original);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 28)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let drawn = app
            .hits
            .tabs
            .iter()
            .filter_map(|&(kind, pane, rect)| match kind {
                Kind::Shell(id) if pane == original => Some((id, rect)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            drawn.iter().map(|&(id, _)| id).collect::<Vec<_>>(),
            [first, survivor, middle, last]
        );

        for (removed, expected) in [
            (first, &[survivor, middle, last][..]),
            (middle, &[survivor, last][..]),
            (last, &[survivor][..]),
        ] {
            app.set_kind(Kind::Shell(removed));
            app.close_focused_tab();
            assert_eq!(open_shell_tabs(&app, original), expected);
            assert_eq!(app.kind_in(other), Kind::Shell(survivor));
            assert!(!app.shells.contains_key(&removed));
        }

        let new_shell = open_shared_shell(&mut app);
        assert!(new_shell > last);
        assert_eq!(open_shell_tabs(&app, original), [survivor, new_shell]);
        let stale_rect = drawn[0].1;
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: stale_rect.x,
                row: stale_rect.y,
                modifiers: KeyModifiers::NONE,
            },
            10,
        );
        assert_eq!(app.kind_in(original), Kind::Shell(new_shell));

        app.layout.set_focus(other);
        app.handle_paste("echo H12_ROUTED");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
        let has_output = |id| {
            app.shells[&id].screen_snapshot().lines.iter().any(|line| {
                let text: String = line.iter().map(|cell| cell.text.as_str()).collect();
                text.trim() == "H12_ROUTED"
            })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !has_output(survivor) {
            assert!(
                Instant::now() < deadline,
                "surviving shell did not receive input"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!has_output(new_shell));
    }

    #[test]
    fn shared_selection_and_closed_markers_survive_unrelated_removal() {
        let mut app = App::new();
        let original = app.layout.focus();
        let earlier = open_shared_shell(&mut app);
        let shared_id = open_shared_shell(&mut app);
        let shared = Kind::Shell(shared_id);
        let other = app
            .layout
            .split(original, crate::bsp::Dir::Horizontal, 0.5)
            .unwrap();
        app.set_kind_in(other, shared);
        app.layout.set_focus(original);
        app.shell_scroll_drag = Some((original, shared_id, 0));
        app.close_focused_tab();

        assert!(app.shell_scroll_drag.is_none());
        assert!(!app.tab_is_open(original, shared));
        assert_eq!(app.kind_in(other), shared);
        assert!(app.tab_is_open(other, shared));

        app.set_kind(Kind::Shell(earlier));
        app.close_focused_tab();
        assert!(app.closed_tabs.contains(&(original, shared)));
        assert!(!app.tab_is_open(original, shared));
        assert_eq!(app.kind_in(other), shared);

        app.layout.set_focus(other);
        app.set_kind(Kind::Detail);
        assert!(app.tab_is_open(other, shared));
        app.set_kind(shared);
        app.close_focused_tab();
        assert!(!app.shells.contains_key(&shared_id));
        assert!(!app.closed_tabs.iter().any(|&(_, kind)| kind == shared));
    }

    #[test]
    fn closing_a_pane_releases_hidden_owned_shell_and_only_unselected_active_shared_shell() {
        for selected_elsewhere in [false, true] {
            let mut app = App::new();
            let survivor = open_shared_shell(&mut app);
            app.split_focused(crate::bsp::Dir::Horizontal);
            let pane = app.layout.focus();
            let owned = app.focused_shell_id();
            app.add_session_tab(pane);
            let shared = open_shared_shell(&mut app);
            if selected_elsewhere {
                app.set_kind_in(0, Kind::Shell(shared));
            }
            let area = Rect::new(50, 2, 8, 1);
            app.hits.add_session_tabs.push((pane, area));
            app.hits.tabs.push((Kind::Shell(shared), pane, area));
            app.shell_scroll_drag = Some((pane, shared, 0));
            app.tab_menu = Some((pane, area));

            app.close_focused_pane();

            assert_eq!(app.layout.focus(), 0);
            assert!(!app.kinds.contains_key(&pane));
            assert!(!app.session_tabs.contains_key(&pane));
            assert!(!app.closed_tabs.iter().any(|&(id, _)| id == pane));
            assert!(!app.shells.contains_key(&owned));
            assert!(app.shell_scroll_drag.is_none());
            assert!(app.tab_menu.is_none());
            assert!(app.hits.tabs.is_empty());
            let expected = if selected_elsewhere {
                assert_eq!(app.kind(), Kind::Shell(shared));
                vec![survivor, shared]
            } else {
                assert_eq!(app.kind(), Kind::Shell(survivor));
                vec![survivor]
            };
            assert_eq!(app.shells.keys().copied().collect::<Vec<_>>(), expected);
            assert_eq!(open_shell_tabs(&app, 0), expected);
            app.handle_mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: area.x,
                    row: area.y,
                    modifiers: KeyModifiers::NONE,
                },
                10,
            );
            assert!(!app.session_tabs.contains_key(&pane));
        }
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn shell_owns_interrupt_and_escape_until_ctrl_g() {
        let mut app = App::new();
        let shell = pane::Kind::Shell(ShellId(0));
        app.set_kind(shell);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        app.handle_key(ctrl_c, 5);
        assert!(!app.confirm_quit);
        assert!(!app.quit);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 5);
        assert!(!app.confirm_quit);
        assert_eq!(app.kind(), shell);
        app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL), 5);
        app.handle_key(ctrl_c, 5);
        assert!(app.confirm_quit);
        app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE), 5);
        assert!(app.quit);
    }

    #[test]
    fn splitting_opens_one_real_shell_tab_in_the_new_pane() {
        let mut app = App::new();
        let original = app.layout.focus();
        app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::ALT), 5);
        let split = app.layout.focus();
        assert_ne!(split, original);
        let shell = pane::Kind::Shell(app.focused_shell_id());
        assert_eq!(app.open_tabs(split).collect::<Vec<_>>(), [shell]);
        assert!(!app.tab_is_open(original, shell));

        app.set_kind(pane::Kind::Detail);
        app.close_focused_pane();
        assert!(app.shells.is_empty());
    }

    #[test]
    fn directional_focus_follows_split_geometry_and_stops_at_edges() {
        let mut app = App::new();
        let left = app.layout.focus();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let top_right = app.layout.focus();
        app.split_focused(crate::bsp::Dir::Vertical);
        let bottom_right = app.layout.focus();
        app.hits.pane_rects = app
            .layout
            .panes(Rect::new(0, 0, 81, 25))
            .into_iter()
            .map(|pane| (pane.id, pane.area))
            .collect();

        for (arrow, expected) in [
            (KeyCode::Up, top_right),
            (KeyCode::Up, top_right),
            (KeyCode::Down, bottom_right),
            (KeyCode::Left, left),
            (KeyCode::Right, top_right),
        ] {
            app.handle_key(
                KeyEvent::new(arrow, KeyModifiers::CONTROL | KeyModifiers::ALT),
                5,
            );
            assert_eq!(app.layout.focus(), expected);
        }
    }

    #[test]
    fn escape_returns_to_session_from_every_auxiliary_panel() {
        use pane::Kind;

        let mut app = App::new();
        let session = app.layout.focus();
        app.split_focused(crate::bsp::Dir::Horizontal);
        let auxiliary = app.layout.focus();
        let escape = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        for kind in [Kind::Detail, Kind::Answer, Kind::System] {
            app.layout.set_focus(auxiliary);
            app.set_kind(kind);
            app.handle_key(escape, 5);
            assert_eq!(app.layout.focus(), session);
            assert_eq!(app.kind_in(auxiliary), kind);
        }

        let mut app = App::new();
        app.set_kind(Kind::System);
        app.handle_key(escape, 5);
        assert_eq!(app.kind(), Kind::Wall);
    }

    #[test]
    fn appearance_preferences_survive_a_new_app() {
        let path =
            std::env::temp_dir().join(format!("gevh-appearance-test-{}.conf", std::process::id()));
        let mut original = App::new();
        crate::appearance::save_preferences(&path, &original.appearance_preferences()).unwrap();
        original.show_top_bar = false;
        original.show_shortcut_hints = false;
        original.theme = crate::appearance::Theme::Ocean;
        original.session_colors.background = crate::appearance::ColorChoice::White;
        let expected = original.appearance_preferences();
        crate::appearance::save_preferences(&path, &expected).unwrap();

        let mut reopened = App::new();
        reopened.restore_appearance(&std::fs::read_to_string(&path).unwrap());
        std::fs::remove_file(path).unwrap();
        assert_eq!(reopened.appearance_preferences(), expected);
    }

    #[test]
    fn settings_rebinds_a_shortcut_and_rejects_duplicates() {
        let mut app = App::new();
        let settings_key = KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE);
        app.handle_key(settings_key, 5);
        assert!(app.settings_open);

        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        app.handle_key(press(KeyCode::Char('/')), 5);
        for c in "QUIT".chars() {
            app.handle_key(press(KeyCode::Char(c)), 5);
        }
        assert_eq!(app.shortcuts.matches(), vec![app.shortcuts.selected]);
        assert_eq!(app.shortcuts.bindings[app.shortcuts.selected].label, "Quit");
        app.handle_key(press(KeyCode::Enter), 5);
        app.handle_key(press(KeyCode::Enter), 5);
        app.handle_key(press(KeyCode::F(12)), 5);
        assert!(app.shortcuts.capturing);
        assert!(!app.shortcuts.message.is_empty());

        app.handle_key(press(KeyCode::F(6)), 5);
        app.handle_key(press(KeyCode::Esc), 5);
        app.handle_key(press(KeyCode::Char('q')), 5);
        assert!(!app.quit);
        app.handle_key(press(KeyCode::F(6)), 5);
        assert!(app.confirm_quit);
        app.handle_key(press(KeyCode::Char('y')), 5);
        assert!(app.quit);
        assert_eq!(
            app.shortcuts
                .hint(KeyCode::Char('c'), KeyModifiers::CONTROL),
            "F6"
        );

        let path =
            std::env::temp_dir().join(format!("gevh-shortcuts-test-{}.conf", std::process::id()));
        crate::appearance::save_preferences(&path, &app.shortcuts.preferences()).unwrap();
        let mut reopened = App::new();
        reopened
            .shortcuts
            .restore_preferences(&std::fs::read_to_string(&path).unwrap());
        std::fs::remove_file(path).unwrap();
        reopened.handle_key(press(KeyCode::Char('q')), 5);
        assert!(!reopened.quit);
        reopened.handle_key(press(KeyCode::F(6)), 5);
        assert!(reopened.confirm_quit);
        reopened.handle_key(press(KeyCode::Char('y')), 5);
        assert!(reopened.quit);
    }
}

mod managed;
