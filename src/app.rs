//! App state, input handling and the redraw schedule.
//!
//! The redraw rule lives here: `next_wakeup()` returns how long the event loop may block.
//! `None` means "nothing can change until input arrives" — the loop then blocks with no timer,
//! so an idle wall costs no redraws.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::data::{self, Event, Question, QuestionSource, Status};
use crate::layout::{Flow, Size};
use crate::session::playback::{Playback, PlaybackAction};
use crate::session_view::{SavedWall, SessionView, SessionViewId, Views};
pub(crate) use detail::{DetailId, DetailTarget, DetailView, TextViewport};
use input_mouse::{ContextDrag, Drag};
use persist::PendingTabs;
use playback::TimelineDrag;
use terminals::MissingShell;
pub(crate) use workspace::SessionId;
use workspace::{
    DemoSession, LiveBinding, RecordedSession, SessionRecord, SessionSource, StaticSession,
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

pub struct App {
    /// Sessions and the one current session. Session data outlives every view.
    pub(crate) ws: Workspace,
    next_scan: Instant,
    pub(crate) discovery_error: Option<String>,
    timeline_drag: Option<TimelineDrag>,
    pub(crate) ascii_playback: bool,
    pub(crate) reveal_rate: u32,
    pub(crate) playback_frame: Option<Instant>,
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

    /// The installed snapshot, borrowed from the record that owns it.
    ///
    /// A temporary current-session accessor: it delegates to the workspace's
    /// current record rather than holding a snapshot of its own.
    pub fn snapshot(&self) -> Option<&crate::session::Session> {
        self.ws.current().snapshot()
    }

    // ---- the shared projection, owned by the current session's record ----
    // Test-facing views of the workspace's current session; production rendering
    // and interpretation resolve through the receiving view's own record.

    /// Activity ids in display order; the Execution wall's slots.
    #[cfg(test)]
    pub(crate) fn wall_ids(&self) -> &[String] {
        &self.ws.current().projection().wall_ids
    }

    /// The round group of each Execution slot.
    #[cfg(test)]
    pub(crate) fn wall_groups(&self) -> &[usize] {
        &self.ws.current().projection().wall_groups
    }

    /// The Context wall's index, rows and references.
    #[cfg(test)]
    pub(crate) fn context(&self) -> &crate::context::Context {
        &self.ws.current().projection().context
    }

    /// The newest activity of the current session, for test assertions.
    #[cfg(test)]
    pub(crate) fn live_id(&self) -> Option<DetailId> {
        self.ws.current().projection().live_id.clone()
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
        let session = self.ws.current_id();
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
        let projection = self.ws.get(session).and_then(|record| {
            record.snapshot().map(|_| {
                (
                    record.projection().wall_ids.len(),
                    record.projection().context.count,
                )
            })
        });
        for key in wanted {
            if !self.view_ids.contains_key(&key) {
                let id = self.views.allocate(session);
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

    /// Slots in the view's current mode, read from the record the view is bound to.
    /// An installed snapshot projects its own count; a demo record reads its shared
    /// arrival count.
    pub(crate) fn slots(&self, view: &SessionView) -> usize {
        match self.ws.get(view.session) {
            Some(record) if record.snapshot().is_some() => view.slots,
            Some(record) => record.events().len(),
            None => 0,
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
        let context_empty = self
            .ws
            .get(self.views.get(view_id).session)
            .is_none_or(|record| record.projection().context.rows.is_empty());
        let view = self.views.get_mut(view_id);
        let window_h = view.wall_window_h(self.window_rows, body.height);
        view.clamp_scroll(window_h);
        if view.in_context {
            let left = view.left_column();
            view.left = left;
        }
        if context_empty {
            view.left = 0;
            view.context_panned = false;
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
            next_scan: Instant::now(),
            discovery_error: None,
            timeline_drag: None,
            ascii_playback: std::env::var_os("GEVH_ASCII").is_some()
                || std::env::var("TERM").is_ok_and(|term| term == "dumb"),
            reveal_rate: std::env::var("GEVH_REVEAL_CPS")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|n| *n > 0)
                .unwrap_or(60),
            playback_frame: None,
            views: Views::new(),
            view_ids: std::collections::HashMap::new(),
            session_focus: None,
            mode: Mode::Live,
            glyphs: Glyphs::Text,
            animate: true,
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
        };
        app.sync_session_views();
        if app.installed_snapshot().is_some() {
            // A recording starts parked at the top until the user follows it.
            for id in app.views.ids().collect::<Vec<_>>() {
                app.views.get_mut(id).follow = false;
            }
        }
        app.sync_wall();
        app
    }

    // ---- the current session's owned data ----

    /// The snapshot the record installed directly, ignoring a playback engine's
    /// open prefix. Formerly the `imported` field.
    pub(crate) fn installed_snapshot(&self) -> Option<&crate::session::Session> {
        self.ws.current().installed_snapshot()
    }

    /// Install a snapshot into the record that owns the session data.
    ///
    /// A synthetic session has no installed snapshot to update, so imported
    /// evidence replaces it with a static import — the pre-ownership behaviour.
    #[cfg(test)]
    pub(crate) fn install_snapshot(&mut self, session: crate::session::Session) {
        if self.ws.current().demo().is_some() {
            let old = self.ws.current_id();
            for id in self.views.ids().collect::<Vec<_>>() {
                if self.views.get(id).session == old {
                    let follow = self.views.get(id).follow;
                    self.views.get_mut(id).reset_for_replacement(follow);
                }
            }
            let new = self
                .ws
                .install(SessionSource::Static(StaticSession { snapshot: session }));
            self.rebind_views(old, new);
        } else {
            self.ws.current_mut().install_snapshot(session);
        }
    }

    #[cfg(test)]
    pub(crate) fn installed_snapshot_mut(&mut self) -> Option<&mut crate::session::Session> {
        self.ws.current_mut().installed_snapshot_mut()
    }

    pub(crate) fn demo(&self) -> Option<&DemoSession> {
        self.ws.current().demo()
    }

    pub(crate) fn demo_mut(&mut self) -> Option<&mut DemoSession> {
        self.ws.current_mut().demo_mut()
    }

    /// The demo simulation clock. Zero when the current session is not the demo.
    pub fn demo_clock(&self) -> u64 {
        self.ws.current().demo_clock()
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

    /// The playback engine of the current session, when it is a recording.
    pub(crate) fn playback(&self) -> Option<&Playback> {
        self.ws.current().playback()
    }

    /// The live binding of the current session, when it is being recorded.
    pub(crate) fn live(&self) -> Option<&LiveBinding> {
        self.ws.current().live()
    }

    #[cfg(test)]
    pub(crate) fn session_count(&self) -> usize {
        self.ws.len()
    }

    #[cfg(test)]
    pub(crate) fn current_session_id(&self) -> SessionId {
        self.ws.current_id_for_test()
    }

    /// Qualify a `DetailId` with the workspace's current session, for tests and
    /// workspace-level callers that already hold a bare identity.
    #[cfg(test)]
    pub(crate) fn current_target(&self, id: DetailId) -> DetailTarget {
        DetailTarget::new(self.ws.current_id(), id)
    }

    pub fn restart_session(&mut self, mode: Mode) {
        let session = self.ws.current_id();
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
        let stale_details: Vec<crate::bsp::PaneId> = self
            .details
            .keys()
            .copied()
            .filter(|&pane| self.detail_session(pane) == Some(session))
            .collect();
        for pane in stale_details {
            self.details.remove(&pane);
        }
        let stale_answers: Vec<crate::bsp::PaneId> = self
            .answers
            .iter()
            .filter(|(_, viewport)| {
                viewport
                    .event
                    .as_ref()
                    .is_none_or(|target| target.session == session)
            })
            .map(|(&pane, _)| pane)
            .collect();
        for pane in stale_answers {
            self.answers.remove(&pane);
        }
        self.detail_scroll_drag = None;
        // A new clock invalidates every bound view's inspection position. A live
        // stream keeps following; there is no parked recording to preserve.
        for id in self.views.ids().collect::<Vec<_>>() {
            if self.views.get(id).session == session {
                self.views.get_mut(id).reset_for_replacement(true);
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
        let session = self.views.get(view_id).session;
        self.ws.get(session)
    }

    /// The session identity a Session view is bound to.
    pub(crate) fn view_session(&self, view_id: SessionViewId) -> SessionId {
        self.views.get(view_id).session
    }

    /// Rebind views that inspected `old` to the replacement session `new`.
    fn rebind_views(&mut self, old: SessionId, new: SessionId) {
        for id in self.views.ids().collect::<Vec<_>>() {
            let view = self.views.get_mut(id);
            if view.session == old {
                view.session = new;
            }
        }
    }

    /// Identity of slot `i` in the projection `view_id` is showing, qualified with
    /// the session whose projection it came from. The view's mode picks the slot
    /// domain; the ids themselves come from the record's projection.
    pub(crate) fn slot_id(&self, view_id: SessionViewId, i: usize) -> DetailTarget {
        let view = self.views.get(view_id);
        let record = self
            .ws
            .get(view.session)
            .expect("a Session view is bound to a live session");
        DetailTarget::new(view.session, record.slot_id(view.in_context, i))
    }

    /// Resolve a qualified target to its slot in the named mode's domain. The
    /// session is resolved first; a missing session resolves to nothing.
    pub(crate) fn slot_in_wall(&self, target: &DetailTarget, context: bool) -> Option<usize> {
        self.ws
            .get(target.session)?
            .slot_in_wall(&target.id, context)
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
    /// Toggle a wall between Execution and Context for the view's bound session.
    pub(crate) fn toggle_wall_in(&mut self, view_id: SessionViewId) {
        let session = self.views.get(view_id).session;
        let mapped = {
            let view = self.views.get(view_id);
            let record = self.ws.get(session);
            let Some((record, snapshot)) = record.and_then(|r| r.snapshot().map(|s| (r, s))) else {
                return;
            };
            let projection = record.projection();
            view.sel.and_then(|slot| {
                if view.in_context {
                    let id = projection.context.execution_id(snapshot, slot)?;
                    projection.wall_ids.iter().position(|v| v == id)
                } else {
                    let previous = view
                        .other_wall
                        .as_ref()
                        .and_then(|state| state.selected.as_ref())
                        .filter(|target| target.session == session)
                        .map(|target| &target.id);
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
                .and_then(|target| {
                    if target.session != session {
                        return None;
                    }
                    let record = self.ws.get(target.session)?;
                    record.slot_in_wall(&target.id, !was_context)
                })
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
        let slots = self.ws.get(session).map_or(0, |record| {
            if was_context {
                record.projection().wall_ids.len()
            } else {
                record.projection().context.count
            }
        });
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
    // The projection is built once per record and only the views bound to that
    // session are reindexed from it: the ids are mode-independent, while each view
    // keeps its own slot count, selection by identity and geometry. A view
    // inspecting an older part of the recording therefore survives new evidence
    // without losing its position, and views of other sessions are untouched.
    pub(crate) fn sync_wall(&mut self) {
        let session = self.ws.current_id();
        self.sync_session(session);
    }

    /// Rebuild one session's projection and reindex only the views bound to it.
    pub(crate) fn sync_session(&mut self, session: SessionId) {
        if self.ws.get(session).is_none() {
            return;
        }
        let ids: Vec<SessionViewId> = self
            .views
            .ids()
            .filter(|&id| self.views.get(id).session == session)
            .collect();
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
        let before: Vec<(SessionViewId, bool, Option<DetailTarget>, bool)> = ids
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
        // The record rebuilds its projection once; every view of this session
        // reindexes from that same projection.
        let lengths_changed = self
            .ws
            .get_mut(session)
            .expect("the record exists")
            .reproject();
        let (exec_slots, context_slots) = {
            let record = self.ws.get(session).expect("the record exists");
            (
                record.projection().wall_ids.len(),
                record.projection().context.count,
            )
        };
        for (view_id, was_empty, selected, in_context) in before {
            let slots = if in_context {
                context_slots
            } else {
                exec_slots
            };
            let sel = selected
                .as_ref()
                .filter(|target| target.session == session)
                .and_then(|target| {
                    self.ws
                        .get(target.session)
                        .and_then(|record| record.slot_in_wall(&target.id, in_context))
                })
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
            Set(Option<(DetailTarget, usize)>),
        }
        let next = {
            let view = self.views.get(view_id);
            let session = view.session;
            let snapshot = self
                .ws
                .get(session)
                .is_some_and(|record| record.snapshot().is_some());
            if view.follow {
                Next::Set(None)
            } else if snapshot
                && view
                    .wall_anchor
                    .as_ref()
                    .is_none_or(|(target, y)| *y != view.scroll || target.session != session)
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
            let session = view.session;
            view.wall_anchor.as_ref().and_then(|(id, _)| {
                if id.session != session {
                    return None;
                }
                let slot = self
                    .ws
                    .get(id.session)?
                    .slot_in_wall(&id.id, view.in_context)?;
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
        let demo_session = self.ws.current_id();
        let shown = match self.kind() {
            pane::Kind::Wall | pane::Kind::SessionTab(_) => self.session_view(self.layout.focus()),
            _ => None,
        };
        if let Some(view) = shown.or_else(|| self.default_view_id()) {
            if self.views.get(view).session == demo_session {
                let view = self.views.get_mut(view);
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
                .is_some_and(|w| w <= size.dims().0.into())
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
        let (session, in_context, size, slots) = {
            let view = self.views.get(view_id);
            (view.session, view.in_context, view.size, self.slots(view))
        };
        let margin_and_lengths = if in_context {
            self.ws.get(session).map(|record| {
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
        let mut flow = std::mem::take(&mut self.views.get_mut(view_id).flow);
        if let Some((margin, lengths)) = margin_and_lengths {
            flow.recompute_rows(slots, width, size, glyphs, margin, lengths);
        } else {
            flow.recompute(slots, width, size, glyphs);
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
        if self.live().is_some_and(|live| live.reader.is_some()) {
            return Some(Duration::from_millis(50));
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
        self.kinds
            .iter()
            .filter(|(_, kind)| **kind == pane::Kind::Detail)
            .filter_map(|(&pane, _)| self.detail_event(pane))
            .filter(|event| event.status_at(clock) == Status::Running)
            .map(Event::end_ms)
            .min()
    }

    /// The "current" node: the newest event that is still running. This is the only block that
    /// gets a border, so the board always has exactly one live position to look at.
    pub fn current_running(&self) -> Option<usize> {
        self.ws.current().current_running()
    }

    pub fn pump_shells(&mut self) -> bool {
        let mut changed = false;
        for tab in self.shells.values_mut() {
            changed |= tab.pump();
        }
        changed
    }

    pub fn any_running(&self) -> bool {
        self.demo().is_some_and(DemoSession::any_running)
    }

    // ---- input ----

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

    pub(crate) fn bottom_options(&self, field: BottomField) -> &'static [&'static str] {
        if self.snapshot().is_some() {
            &["Read only"]
        } else {
            field.options()
        }
    }

    /// Move the selection in the view that is receiving the key. `pane` names the
    /// receiving pane; this stage resolves it to the one existing view.
    fn move_sel(&mut self, view_id: SessionViewId, dir: i8, viewport_h: u16) {
        let (slots, imported) = (
            self.slots(self.views.get(view_id)),
            self.view_record(view_id)
                .is_some_and(|record| record.snapshot().is_some()),
        );
        self.views
            .get_mut(view_id)
            .move_sel(dir, viewport_h, slots, imported);
    }

    fn move_sel_linear(&mut self, view_id: SessionViewId, dir: i8, viewport_h: u16) {
        let (slots, imported) = (
            self.slots(self.views.get(view_id)),
            self.view_record(view_id)
                .is_some_and(|record| record.snapshot().is_some()),
        );
        self.views
            .get_mut(view_id)
            .move_sel_linear(dir, viewport_h, slots, imported);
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

mod detail;
mod input_key;
mod input_mouse;
mod panes;
mod persist;
mod playback;
mod tabs;
mod terminals;
mod workspace;

// Test modules live beside this file in `src/app/`; the declarations stay here so
// every test keeps its `app::<module>` path and access to private `App` internals.
// `test_support` holds the fixtures several of them share; it is compiled only for tests.
#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod detail_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod nav_tests;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
mod question_tests;
#[cfg(test)]
mod session_target_tests;
#[cfg(test)]
mod shell_identity_tests;
#[cfg(test)]
mod shortcut_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod view_tests;
#[cfg(test)]
mod viewport_tests;
#[cfg(test)]
mod workspace_tests;

mod managed;
