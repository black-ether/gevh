//! Session and terminal ownership.
//!
//! A [`SessionRecord`] owns one session — its source, its installed snapshot and,
//! from the projection checkpoint, the shared projection derived from it — and
//! exists whether or not any Session view shows it. Views, panes and tabs
//! reference sessions by stable id; nothing here names a pane, tab or view.
//!
//! [`Workspace`] owns the session registry and every terminal resource: the
//! `BTreeMap<ShellId, PtyTab>`, failed-start placeholders and the monotonic
//! [`ShellId`] allocator. Window-local presentation and placement never live
//! here; a terminal's placement is the explicit `TabKind::Shell(ShellId)` tab in
//! a pane strip, and nothing in a workspace terminal entry names a pane, tab or
//! view. A resource with no strip placement is detached, so no second detached
//! collection exists. The test-only explicit sharing set is lifecycle state for
//! that sharing model, not a detached-terminal registry. Registered sessions are
//! retained: completed and disconnected records keep their snapshots and
//! projections until explicitly removed, `monitored` names the one session being
//! followed (distinct from per-view inspection), and demo/waiting placeholders
//! are retired when the first real session installs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{DetailId, ShellId};
use crate::context::Context;
use crate::data;
use crate::pty::PtyTab;
use crate::session::gev;
use crate::session::live::{Reader, Update};
use crate::session::playback::{Playback, PlaybackAction};
use crate::session::Session as Snapshot;

/// Identifies one session for the lifetime of the workspace.
///
/// Allocated monotonically and never reused. Deliberately not derived from a
/// shell, a Session view, a pane, a recording path or the harness's own session
/// id: those are associations and evidence, not identity, and the type has no
/// conversion to any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SessionId(u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
impl SessionId {
    pub(crate) fn value(self) -> u64 {
        self.0
    }

    pub(crate) fn from_test(value: u64) -> Self {
        Self(value)
    }
}

/// A terminal tab whose saved shell could not be started.
///
/// The strip tab naming the reserved `ShellId` is the only placement record;
/// this workspace entry keeps the executable and the failure text so the pane
/// can explain itself instead of silently substituting another shell.
pub(crate) struct MissingShell {
    pub(crate) path: PathBuf,
    pub(crate) error: String,
}

/// Workspace-wide discovery coordination: throttle, last error and whether new
/// terminals receive private discovery roots. `discovery::scan` gathers
/// candidates, `discovery::policy` selects at most one winner, and
/// [`Workspace::register_live`] registers it.
pub(crate) struct Discovery {
    next_scan: Instant,
    pub(crate) error: Option<String>,
    enabled: bool,
}

impl Discovery {
    fn new() -> Self {
        Self {
            next_scan: Instant::now(),
            error: None,
            enabled: false,
        }
    }
}

/// One registered session as the picker displays it.
pub(crate) struct SessionEntry {
    pub(crate) id: SessionId,
    pub(crate) harness: String,
    pub(crate) status: &'static str,
    pub(crate) monitored: bool,
}

/// What registering a recording did.
pub(crate) enum RegisterOutcome {
    Registered {
        id: SessionId,
        placeholders: Vec<SessionId>,
    },
    Duplicate,
    Busy,
}

/// The session registry, the monitored session and workspace terminal resources.
pub(crate) struct Workspace {
    sessions: Sessions,
    /// The session currently being monitored (the most recently installed or
    /// registered real session). Inspection selection lives on Session views and
    /// never moves this pointer.
    monitored: Option<SessionId>,
    /// Discovery throttle, last error and root-generation policy.
    discovery: Discovery,
    /// Terminal processes, keyed by monotonically assigned, workspace-local
    /// [`ShellId`]. Key order is creation order.
    pub(crate) shells: BTreeMap<ShellId, PtyTab>,
    /// Terminal tabs whose saved shell would not start.
    pub(crate) missing_shells: BTreeMap<ShellId, MissingShell>,
    /// Explicit-attachment terminals from the test-only sharing model: retained
    /// across layout replacement and explicitly placed in default strips, but
    /// never created by a user action and never persisted. This set is distinct
    /// from detachment, which is derived from missing strip placement.
    shared: BTreeSet<ShellId>,
    next_shell_id: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            sessions: Sessions::default(),
            monitored: None,
            discovery: Discovery::new(),
            shells: BTreeMap::new(),
            missing_shells: BTreeMap::new(),
            shared: BTreeSet::new(),
            next_shell_id: 0,
        }
    }
}

impl Workspace {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Allocate the next workspace-local terminal identity. Monotonic and never
    /// reused for the lifetime of the workspace.
    pub(crate) fn allocate_shell_id(&mut self) -> ShellId {
        let id = ShellId(self.next_shell_id);
        self.next_shell_id = self
            .next_shell_id
            .checked_add(1)
            .expect("shell ID exhausted");
        id
    }

    /// Store a running terminal process under its identity.
    pub(crate) fn insert_shell_process(&mut self, id: ShellId, tab: PtyTab) {
        debug_assert!(!self.shells.contains_key(&id), "a ShellId is never reused");
        self.shells.insert(id, tab);
    }

    /// Record a failed terminal start under its reserved identity.
    pub(crate) fn record_missing_shell(&mut self, id: ShellId, path: PathBuf, error: String) {
        self.missing_shells.insert(id, MissingShell { path, error });
    }

    pub(crate) fn missing_shell(&self, id: ShellId) -> Option<&MissingShell> {
        self.missing_shells.get(&id)
    }

    /// Mark a terminal as an explicit-attachment (shared) shell. Only tests
    /// create one; placement still comes exclusively from pane tab strips.
    #[cfg(test)]
    pub(crate) fn mark_shared_shell(&mut self, id: ShellId) {
        self.shared.insert(id);
    }

    pub(crate) fn is_shared(&self, id: ShellId) -> bool {
        self.shared.contains(&id)
    }

    /// The explicit-attachment shells in creation order.
    pub(crate) fn shared_shells(&self) -> impl Iterator<Item = ShellId> + '_ {
        self.shared.iter().copied()
    }

    /// Remove a terminal process or failure placeholder and forget its sharing
    /// class.
    pub(crate) fn remove_terminal(&mut self, id: ShellId) {
        self.shells.remove(&id);
        self.missing_shells.remove(&id);
        self.shared.remove(&id);
    }

    /// Install a source and make it the monitored session. Real records are
    /// retained; installing any source retires the demo placeholder (and a
    /// waiting pre-recording placeholder for a real source).
    pub(crate) fn install(&mut self, source: SessionSource) -> SessionId {
        self.insert_session(source, None).0
    }

    /// Install a source and report the placeholder records it retired so the
    /// window can auto-bind placeholder views to the first real session.
    #[cfg(test)]
    pub(crate) fn install_with_placeholders(
        &mut self,
        source: SessionSource,
    ) -> (SessionId, Vec<SessionId>) {
        self.insert_session(source, None)
    }

    fn insert_session(
        &mut self,
        source: SessionSource,
        recording_key: Option<PathBuf>,
    ) -> (SessionId, Vec<SessionId>) {
        let real = !matches!(source, SessionSource::Demo(_));
        let placeholders: Vec<SessionId> = self
            .sessions
            .records
            .iter()
            .filter(|(_, record)| record.is_demo() || (real && record.is_waiting_placeholder()))
            .map(|(id, _)| *id)
            .collect();
        let enabled = matches!(source, SessionSource::Demo(_) | SessionSource::Live(_));
        let id = self.sessions.allocate();
        self.sessions
            .insert(SessionRecord::new(id, source).with_recording_key(recording_key));
        self.monitored = Some(id);
        for placeholder in &placeholders {
            self.sessions.remove(*placeholder);
        }
        self.discovery.enabled = enabled;
        (id, placeholders)
    }

    /// Register a live recording under the single-reader contract.
    ///
    /// Duplicate canonical paths resolve to the existing record without a new
    /// reader; a live reader elsewhere refuses registration. Only the reader
    /// count is guarded here: L4.2 also changes discovery gating/polling,
    /// monitored-session policy and waiting-launch association.
    pub(crate) fn register_live(
        &mut self,
        shell: ShellId,
        harness: &'static str,
        path: PathBuf,
    ) -> RegisterOutcome {
        let key = canonical_recording_path(&path);
        if self.sessions.find_by_recording(&key).is_some() {
            return RegisterOutcome::Duplicate;
        }
        if self.live_reader_count() > 0 {
            return RegisterOutcome::Busy;
        }
        let mut binding = LiveBinding::waiting(shell, harness);
        if let Some(previous) = self.monitored().and_then(SessionRecord::live) {
            binding.adopt_start(previous);
        }
        // From the moment of attachment the session is live with an empty snapshot.
        binding.installed = Some(Default::default());
        if let Err(error) = binding.attach(path) {
            binding.state = Lifecycle::Disconnected;
            binding.status = format!("Recording error · {error}");
        }
        self.discovery.error = None;
        let (id, placeholders) = self.insert_session(SessionSource::Live(binding), Some(key));
        debug_assert!(
            self.live_reader_count() <= 1,
            "L4.1 keeps at most one live reader"
        );
        RegisterOutcome::Registered { id, placeholders }
    }

    /// Explicitly remove one session record. Processes and terminals are not
    /// touched; views and Detail targets naming this identity stay unresolved
    /// rather than resolving against another record.
    pub(crate) fn remove_session(&mut self, id: SessionId) -> bool {
        if !self.sessions.contains(id) {
            return false;
        }
        let was_monitored = self.monitored == Some(id);
        self.sessions.remove(id);
        if was_monitored {
            self.monitored = self.sessions.records.keys().next_back().copied();
            if self.monitored.is_none() {
                let next = self.sessions.allocate();
                self.sessions.insert(SessionRecord::new(
                    next,
                    SessionSource::Demo(DemoSession::new(super::Mode::Live)),
                ));
                self.monitored = Some(next);
            }
            self.discovery.enabled = self
                .monitored()
                .is_some_and(|record| record.is_demo() || record.live().is_some());
        }
        true
    }

    /// The number of live readers currently held by the registry. L4.1 keeps
    /// this at most one; L4.2 must also change discovery, polling and lifecycle
    /// policy rather than only lifting this guard.
    pub(crate) fn live_reader_count(&self) -> usize {
        self.sessions
            .records
            .values()
            .filter(|record| record.live().is_some_and(|live| live.reader.is_some()))
            .count()
    }

    /// Registered sessions in creation order, for the session picker.
    pub(crate) fn session_entries(&self) -> Vec<SessionEntry> {
        self.sessions
            .records
            .values()
            .map(|record| SessionEntry {
                id: record.id,
                harness: record.harness(),
                status: record.lifecycle_status(),
                monitored: self.monitored == Some(record.id),
            })
            .collect()
    }

    pub(crate) fn monitored(&self) -> Option<&SessionRecord> {
        self.monitored.and_then(|id| self.sessions.records.get(&id))
    }

    pub(crate) fn monitored_mut(&mut self) -> Option<&mut SessionRecord> {
        let id = self.monitored?;
        self.sessions.records.get_mut(&id)
    }

    pub(crate) fn current(&self) -> &SessionRecord {
        self.sessions.get(self.current_id())
    }

    pub(crate) fn current_mut(&mut self) -> &mut SessionRecord {
        let id = self.current_id();
        self.sessions.get_mut(id)
    }

    pub(crate) fn current_id(&self) -> SessionId {
        self.monitored
            .expect("the workspace has a monitored session")
    }

    /// The monitored session, when one exists.
    pub(crate) fn monitored_id(&self) -> Option<SessionId> {
        self.monitored
    }

    pub(crate) fn discovery_scan_due(&mut self, now: Instant) -> bool {
        if now < self.discovery.next_scan {
            return false;
        }
        if self.shells.is_empty() && self.monitored_live_waiting_shell().is_none() {
            return false;
        }
        self.discovery.next_scan = now + Duration::from_millis(250);
        true
    }

    pub(crate) fn scan_discovery(&mut self) -> io::Result<super::discovery::Scan> {
        let waiting = self.monitored_live_waiting_shell();
        super::discovery::scan(&mut self.shells, waiting)
    }

    /// Poll every session with a live reader. L4.1's single-reader guard keeps
    /// this list at most one; the loop itself is per-session, but
    /// `App::poll_managed` currently reaches it only while the monitored record
    /// has a live reader.
    pub(crate) fn poll_live_readers(&mut self) -> Vec<(SessionId, LivePoll)> {
        let ids: Vec<SessionId> = self
            .sessions
            .records
            .iter()
            .filter(|(_, record)| record.live().is_some_and(|live| live.reader.is_some()))
            .map(|(id, _)| *id)
            .collect();
        let mut polls = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(shell) = self
                .sessions
                .records
                .get(&id)
                .and_then(SessionRecord::live)
                .map(|live| live.shell)
            else {
                continue;
            };
            let shell_exited = self.shells.get_mut(&shell).is_none_or(PtyTab::exited);
            if let Some(polled) = self
                .sessions
                .records
                .get_mut(&id)
                .and_then(SessionRecord::live_mut)
                .map(|live| live.poll(shell_exited))
            {
                polls.push((id, polled));
            }
        }
        polls
    }

    fn monitored_live_waiting_shell(&self) -> Option<ShellId> {
        self.monitored()
            .and_then(SessionRecord::live)
            .filter(|live| live.state == Lifecycle::Waiting)
            .map(|live| live.shell)
    }

    pub(crate) fn discovery_error(&self) -> Option<&str> {
        self.discovery.error.as_deref()
    }

    pub(crate) fn record_discovery_error(&mut self, message: String) -> bool {
        if self.discovery.error.as_ref() == Some(&message) {
            return false;
        }
        self.discovery.error = Some(message);
        true
    }

    pub(crate) fn discovery_enabled(&self) -> bool {
        self.discovery.enabled
    }

    pub(crate) fn set_discovery_enabled(&mut self, enabled: bool) {
        self.discovery.enabled = enabled;
    }

    /// Look up a session by identity. A stale or unknown identity resolves to
    /// nothing instead of the monitored session.
    pub(crate) fn get(&self, id: SessionId) -> Option<&SessionRecord> {
        self.sessions.records.get(&id)
    }

    pub(crate) fn get_mut(&mut self, id: SessionId) -> Option<&mut SessionRecord> {
        self.sessions.records.get_mut(&id)
    }

    #[cfg(test)]
    pub(crate) fn current_id_for_test(&self) -> SessionId {
        self.current_id()
    }

    /// Insert a synthetic record into the registry for identity-isolation
    /// tests. The monitored session is unchanged.
    #[cfg(test)]
    pub(crate) fn insert_synthetic(&mut self, source: SessionSource) -> SessionId {
        let id = self.sessions.allocate();
        let mut record = SessionRecord::new(id, source);
        record.reproject();
        self.sessions.insert(record);
        id
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.sessions.len()
    }
}

/// Canonical registration key for a recording file. Missing files fall back to
/// an absolute path so repeated registrations still deduplicate.
pub(crate) fn canonical_recording_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

fn adapter_name(snapshot: &Snapshot) -> &str {
    snapshot
        .source
        .split_once(':')
        .map_or("session", |(name, _)| name)
}

/// The registry of session records, keyed by a never-reused identity.
#[derive(Default)]
struct Sessions {
    next: u64,
    records: BTreeMap<SessionId, SessionRecord>,
    by_recording: BTreeMap<PathBuf, SessionId>,
}

impl Sessions {
    fn allocate(&mut self) -> SessionId {
        let id = SessionId(self.next);
        self.next = self.next.checked_add(1).expect("session ID exhausted");
        id
    }

    fn insert(&mut self, record: SessionRecord) {
        if let Some(key) = record.recording_key() {
            self.by_recording.insert(key.to_path_buf(), record.id);
        }
        self.records.insert(record.id, record);
    }

    fn remove(&mut self, id: SessionId) -> Option<SessionRecord> {
        let record = self.records.remove(&id)?;
        if let Some(key) = record.recording_key() {
            self.by_recording.remove(key);
        }
        Some(record)
    }

    fn contains(&self, id: SessionId) -> bool {
        self.records.contains_key(&id)
    }

    fn find_by_recording(&self, key: &Path) -> Option<SessionId> {
        self.by_recording.get(key).copied()
    }

    fn get(&self, id: SessionId) -> &SessionRecord {
        self.records.get(&id).expect("session id is live")
    }

    fn get_mut(&mut self, id: SessionId) -> &mut SessionRecord {
        self.records.get_mut(&id).expect("session id is live")
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.records.len()
    }
}

/// The derived, mode-independent view of one session's installed snapshot.
#[derive(Default)]
pub(crate) struct Projection {
    /// Activity ids in display order; the Execution wall's slots.
    pub(crate) wall_ids: Vec<String>,
    /// The round group each slot belongs to, for tile colour intervals.
    pub(crate) wall_groups: Vec<usize>,
    /// The Context wall's rows, inputs and references.
    pub(crate) context: Context,
    /// The newest activity of this session, for Live Detail.
    pub(crate) live_id: Option<DetailId>,
}

/// One session. The record is the authoritative owner of everything the session
/// itself provides; presentation state lives in `WindowState`.
pub(crate) struct SessionRecord {
    id: SessionId,
    source: SessionSource,
    /// Canonical recording path used to deduplicate live registrations. One
    /// recording path is one session record.
    recording_key: Option<PathBuf>,
    /// The mode-independent projection of the installed snapshot: the same
    /// activity ids, round groups, Context index and Live target for every view.
    projection: Projection,
}

impl SessionRecord {
    fn new(id: SessionId, source: SessionSource) -> Self {
        Self {
            id,
            source,
            recording_key: None,
            projection: Projection::default(),
        }
    }

    fn with_recording_key(mut self, key: Option<PathBuf>) -> Self {
        self.recording_key = key;
        self
    }

    pub(crate) fn recording_key(&self) -> Option<&Path> {
        self.recording_key.as_deref()
    }

    pub(crate) fn is_demo(&self) -> bool {
        self.demo().is_some()
    }

    fn is_waiting_placeholder(&self) -> bool {
        self.live()
            .is_some_and(|live| live.state == Lifecycle::Waiting && live.path.is_none())
    }

    /// Harness label for the picker: `demo`, the adapter that produced a
    /// snapshot, or the live binding's harness.
    pub(crate) fn harness(&self) -> String {
        match &self.source {
            SessionSource::Demo(_) => "demo".into(),
            SessionSource::Static(static_session) => {
                adapter_name(&static_session.snapshot).to_owned()
            }
            SessionSource::Recorded(recorded) => recorded
                .snapshot()
                .map_or("session", adapter_name)
                .to_owned(),
            SessionSource::Live(live) => live.harness.to_owned(),
        }
    }

    /// Coarse lifecycle label for the picker.
    pub(crate) fn lifecycle_status(&self) -> &'static str {
        match &self.source {
            SessionSource::Demo(demo) => {
                if demo.started {
                    "running"
                } else {
                    "idle"
                }
            }
            SessionSource::Static(_) => "loaded",
            SessionSource::Recorded(recorded) => {
                if recorded.playback.playing() {
                    "playing"
                } else {
                    "recorded"
                }
            }
            SessionSource::Live(live) => match live.state {
                Lifecycle::Waiting => "waiting",
                Lifecycle::Following => "following",
                Lifecycle::Draining => "draining",
                Lifecycle::Ended => "ended",
                Lifecycle::Disconnected => "disconnected",
            },
        }
    }

    /// The shared projection of this session's installed snapshot.
    pub(crate) fn projection(&self) -> &Projection {
        &self.projection
    }

    /// Rebuild the shared projection from the installed snapshot.
    ///
    /// Returns whether the Context rows' dot lengths changed, which is the only
    /// part of a rebuild that invalidates a view's geometry cache.
    pub(crate) fn reproject(&mut self) -> bool {
        let Some(snapshot) = self.snapshot() else {
            self.projection = Projection::default();
            return false;
        };
        let order = crate::execution::wall_order(snapshot);
        let context = Context::new(snapshot);
        let lengths_changed = self
            .projection
            .context
            .rows
            .iter()
            .map(|row| row.dot)
            .ne(context.rows.iter().map(|row| row.dot));
        // Count preceding boundaries in display order, including those above the viewport.
        // The dot closes its interval. This says nothing about the round's actual inputs.
        let mut group = 0;
        let (wall_ids, wall_groups) = order
            .into_iter()
            .map(|activity| {
                let slot = (activity.id.clone(), group);
                group += usize::from(activity.round.is_some());
                slot
            })
            .unzip();
        let live_id = snapshot
            .execution()
            .max_by_key(|activity| {
                // A message or tool and its model can share an observation.
                // Prefer the owner of the actual content on ties.
                (
                    crate::session::semantic::status(activity)
                        == crate::session::semantic::Status::Running,
                    // Accounting can update the dot just milliseconds after a
                    // call or answer. Keep its content visible in Live.
                    activity
                        .records
                        .iter()
                        .rev()
                        .find(|record| record.event != "token_usage_record")
                        .or_else(|| activity.records.first())
                        .map(|record| record.line),
                    activity.round.is_none(),
                )
            })
            .map(|activity| DetailId::Imported(activity.id.clone()));
        self.projection = Projection {
            wall_ids,
            wall_groups,
            context,
            live_id,
        };
        lengths_changed
    }

    /// Identity of slot `i` in this session's projection, for a view showing the
    /// Execution (`in_context == false`) or Context wall.
    pub(crate) fn slot_id(&self, in_context: bool, i: usize) -> DetailId {
        if in_context {
            let (_, row) = self.projection.context.locate(i);
            if i == row.dot {
                DetailId::Imported(row.id.clone())
            } else {
                DetailId::Input {
                    round: row.id.clone(),
                    source: row.source(i),
                }
            }
        } else if self.snapshot().is_some() {
            DetailId::Imported(self.projection.wall_ids[i].clone())
        } else {
            DetailId::Demo(
                self.demo()
                    .expect("the demo session is current")
                    .session
                    .events[i]
                    .id,
            )
        }
    }

    /// Whether `id` still has a slot in the named mode's projection.
    pub(crate) fn slot_in_wall(&self, id: &DetailId, context: bool) -> Option<usize> {
        match id {
            DetailId::Input { round, source } => self.projection.context.slot(round, Some(*source)),
            DetailId::Imported(id) if context => self.projection.context.slot(id, None),
            DetailId::Imported(id) => self.projection.wall_ids.iter().position(|slot| slot == id),
            DetailId::Demo(_) => None,
        }
    }

    /// The installed snapshot every caller means by "the session", if it has one.
    /// The demo session is model data rather than an installed snapshot.
    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        match &self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => Some(&static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.snapshot(),
            SessionSource::Live(live) => live.snapshot(),
        }
    }

    /// Demo events that have arrived. A record without a demo source has none.
    pub(crate) fn events(&self) -> &[data::Event] {
        self.demo().map_or(&[], DemoSession::events)
    }

    /// The demo simulation clock, or zero for any other source.
    pub(crate) fn demo_clock(&self) -> u64 {
        self.demo().map_or(0, |demo| demo.clock_ms)
    }

    /// The newest arrived demo event that is still running at the demo clock.
    pub(crate) fn current_running(&self) -> Option<usize> {
        let clock = self.demo_clock();
        self.events()
            .iter()
            .enumerate()
            .rev()
            .find(|(_, e)| e.status_at(clock) == crate::data::Status::Running)
            .map(|(i, _)| i)
    }

    /// The snapshot this record owns directly, ignoring a playback engine's open
    /// prefix. This is the field former callers knew as the installed import, and
    /// it outlives a reader that has finished or been dropped.
    pub(crate) fn installed_snapshot(&self) -> Option<&Snapshot> {
        match &self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => Some(&static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.installed.as_ref(),
            SessionSource::Live(live) => live.installed.as_ref(),
        }
    }

    /// Install a snapshot into the record that owns the session data.
    #[cfg(test)]
    pub(crate) fn install_snapshot(&mut self, session: Snapshot) {
        match &mut self.source {
            SessionSource::Demo(_) => {}
            SessionSource::Static(static_session) => static_session.snapshot = session,
            SessionSource::Recorded(recorded) => recorded.installed = Some(session),
            SessionSource::Live(live) => live.installed = Some(session),
        }
    }

    /// The installed snapshot as a test fixture mutates it in place.
    #[cfg(test)]
    pub(crate) fn installed_snapshot_mut(&mut self) -> Option<&mut Snapshot> {
        match &mut self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => Some(&mut static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.installed.as_mut(),
            SessionSource::Live(live) => live.installed.as_mut(),
        }
    }

    /// Turn this record into a live one, keeping the snapshot it already owns.
    ///
    /// A managed launch begins without a recording, so the workspace's current
    /// (empty) import must stay visible while the reader waits.
    pub(crate) fn begin_live(&mut self, mut binding: LiveBinding) {
        binding.installed = self.installed_snapshot().cloned();
        self.source = SessionSource::Live(binding);
    }

    pub(crate) fn live(&self) -> Option<&LiveBinding> {
        match &self.source {
            SessionSource::Live(live) => Some(live),
            _ => None,
        }
    }

    pub(crate) fn live_mut(&mut self) -> Option<&mut LiveBinding> {
        match &mut self.source {
            SessionSource::Live(live) => Some(live),
            _ => None,
        }
    }

    pub(crate) fn demo(&self) -> Option<&DemoSession> {
        match &self.source {
            SessionSource::Demo(demo) => Some(demo),
            _ => None,
        }
    }

    pub(crate) fn demo_mut(&mut self) -> Option<&mut DemoSession> {
        match &mut self.source {
            SessionSource::Demo(demo) => Some(demo),
            _ => None,
        }
    }

    pub(crate) fn playback(&self) -> Option<&Playback> {
        match &self.source {
            SessionSource::Recorded(recorded) => Some(&recorded.playback),
            _ => None,
        }
    }

    pub(crate) fn recorded_mut(&mut self) -> Option<&mut RecordedSession> {
        match &mut self.source {
            SessionSource::Recorded(recorded) => Some(recorded),
            _ => None,
        }
    }
}

/// What a session's data comes from. One variant, so incompatible combinations —
/// a demo with a reader, a static import with a playback engine — are not
/// representable.
// A record exists once per session and is never held in a dense collection, so
// the playback engine's size is not worth a heap indirection.
#[allow(clippy::large_enum_variant)]
pub(crate) enum SessionSource {
    /// Synthetic demo: model data plus its simulated clock.
    Demo(DemoSession),
    /// A statically imported session (`--session` without a recording to play).
    Static(StaticSession),
    /// A recorded session playing back through an `Ingestor`.
    Recorded(RecordedSession),
    /// A recording followed by a live reader.
    Live(LiveBinding),
}

/// A completed import, owned by the record.
pub(crate) struct StaticSession {
    pub(crate) snapshot: Snapshot,
}

/// A recorded session: the engine and the snapshot it finalized, if any.
pub(crate) struct RecordedSession {
    pub(crate) playback: Playback,
    pub(crate) installed: Option<Snapshot>,
}

impl RecordedSession {
    fn snapshot(&self) -> Option<&Snapshot> {
        self.installed.as_ref().or_else(|| self.playback.open())
    }

    pub(crate) fn control(&mut self, action: PlaybackAction, now: Instant) {
        self.playback.control(action, now, &mut self.installed);
    }

    pub(crate) fn seek(&mut self, target: Duration) {
        self.playback.seek(target, &mut self.installed);
    }

    pub(crate) fn advance(&mut self, now: Instant) -> bool {
        self.playback.advance(now, &mut self.installed)
    }
}

/// A recording followed by a reader.
///
/// The binding state machine and the installed snapshot belong to the record, not
/// to the reader: the snapshot is this session's data, so it stays owned and
/// readable after the reader finishes, disconnects or is dropped.
pub(crate) struct LiveBinding {
    /// The shell whose process was launched to produce the recording; an
    /// association, never an identity.
    pub(crate) shell: ShellId,
    pub(crate) reader: Option<Reader>,
    harness: &'static str,
    /// The harness's own session id. Evidence and display only, never identity.
    pub(crate) native_id: Option<String>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) state: Lifecycle,
    pub(crate) status: String,
    start: Instant,
    pub(crate) seconds: u64,
    /// The reader's latest published snapshot.
    pub(crate) installed: Option<Snapshot>,
}

/// What a live binding is doing. Completion, process exit and recording failure
/// remain distinct outcomes; the old `managed::State` values are preserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifecycle {
    Waiting,
    Following,
    Draining,
    Ended,
    Disconnected,
}

/// What one poll changed, so the caller knows whether to rebuild the projection.
pub(crate) struct LivePoll {
    pub(crate) changed: bool,
    pub(crate) installed: bool,
}

impl LiveBinding {
    pub(crate) fn waiting(shell: ShellId, harness: &'static str) -> Self {
        Self {
            shell,
            harness,
            native_id: None,
            path: None,
            reader: None,
            state: Lifecycle::Waiting,
            status: "Waiting for recording".into(),
            start: Instant::now(),
            seconds: 0,
            installed: None,
        }
    }

    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        self.installed.as_ref()
    }

    // Explicit registration needs no directory resolver.
    pub(crate) fn attach(&mut self, path: PathBuf) -> io::Result<()> {
        if self.path.is_some() {
            return Err(io::Error::other("already attached"));
        }
        let source = path.clone();
        self.reader = Some(Reader::start(self.harness, move || {
            Ok(Some(source.clone()))
        })?);
        self.path = Some(path);
        self.state = Lifecycle::Following;
        Ok(())
    }

    /// Keep the pre-recording timestamp when a waiting launch registers.
    pub(crate) fn adopt_start(&mut self, previous: &LiveBinding) {
        if previous.state == Lifecycle::Waiting && previous.shell == self.shell {
            self.start = previous.start;
        }
    }

    /// Drain the reader and install whatever it published.
    ///
    /// Loss of the shell ends observation but never proves harness completion.
    pub(crate) fn poll(&mut self, shell_exited: bool) -> LivePoll {
        if self.state == Lifecycle::Following && shell_exited {
            if let Some(reader) = &self.reader {
                reader.finish();
            }
            self.state = Lifecycle::Draining;
        }
        let elapsed = self.start.elapsed().as_secs();
        let mut changed = self.seconds != elapsed;
        self.seconds = elapsed;
        let Some(update) = self.reader.as_ref().and_then(Reader::take) else {
            return LivePoll {
                changed,
                installed: false,
            };
        };
        let session = match update {
            Update::Snapshot(session) => {
                if self.state == Lifecycle::Following
                    && self.harness == "gev"
                    && gev::ended(&session)
                {
                    if let Some(reader) = &self.reader {
                        reader.finish();
                    }
                    self.state = Lifecycle::Draining;
                }
                self.status = "Monitoring".into();
                session
            }
            Update::Finished(session, partial) => {
                self.reader = None;
                self.status = if self.harness == "gev"
                    && !partial
                    && gev::ended(&session)
                    && !session
                        .diagnostics
                        .iter()
                        .any(|(_, message)| message == "malformed record")
                {
                    self.state = Lifecycle::Ended;
                    "Session ended"
                } else {
                    self.state = Lifecycle::Disconnected;
                    "Disconnected · incomplete recording"
                }
                .into();
                session
            }
            Update::Error(error) => {
                self.reader = None;
                self.state = Lifecycle::Disconnected;
                self.status = format!("Recording error · {error}");
                return LivePoll {
                    changed: true,
                    installed: false,
                };
            }
        };
        self.native_id.clone_from(&session.session_id);
        self.installed = Some(session);
        changed = true;
        LivePoll {
            changed,
            installed: true,
        }
    }
}

/// The synthetic session's data and its simulated clock.
pub(crate) struct DemoSession {
    pub(crate) session: data::Session,
    pub(crate) clock_ms: u64,
    /// How many events have "arrived" (they arrive in order).
    pub(crate) arrived: usize,
    pub(crate) started: bool,
    pub(crate) latest_question: Option<usize>,
}

impl DemoSession {
    /// The demo a fresh workspace starts with.
    pub(crate) fn new(mode: super::Mode) -> Self {
        let mut demo = Self {
            session: data::Session {
                events: vec![],
                total_ms: 0,
            },
            clock_ms: 0,
            arrived: 0,
            started: false,
            latest_question: None,
        };
        demo.restart(mode);
        demo
    }

    /// Regenerate the stream and reset its clock, as `r` and `--stress` do.
    pub(crate) fn restart(&mut self, mode: super::Mode) {
        self.session = match mode {
            super::Mode::Live => data::Session::generate_live(0x5EED),
            super::Mode::Stress => data::Session::generate_stress(5000),
        };
        self.clock_ms = match mode {
            super::Mode::Live => 0,
            super::Mode::Stress => self.session.total_ms,
        };
        self.started = mode == super::Mode::Stress;
        self.arrived = if self.started {
            self.session.events.len()
        } else {
            0
        };
        self.latest_question = None;
    }

    /// Events that have arrived, in order.
    pub(crate) fn events(&self) -> &[data::Event] {
        &self.session.events[..self.arrived]
    }

    /// Advance the simulated clock and arrive every event it reaches.
    pub(crate) fn advance(&mut self, elapsed_ms: u64) {
        let target = (self.clock_ms + elapsed_ms).min(self.session.total_ms);
        self.clock_ms = target;
        while self.arrived < self.session.events.len()
            && self.session.events[self.arrived].start_ms <= self.clock_ms
        {
            self.arrived += 1;
        }
    }

    /// Whether any recently arrived event is still running at the demo clock.
    pub(crate) fn any_running(&self) -> bool {
        self.events()
            .iter()
            .rev()
            .take(64)
            .any(|event| event.status_at(self.clock_ms) == data::Status::Running)
    }
}
