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

// Test modules live beside this file in `src/app/`; the declarations stay here so
// every test keeps its `app::<module>` path and access to private `App` internals.
#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
mod question_tests;
#[cfg(test)]
mod shell_identity_tests;
#[cfg(test)]
mod shortcut_tests;
#[cfg(test)]
mod viewport_tests;

mod managed;
