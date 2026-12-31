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
//! projections until explicitly removed. `default_session` names the default
//! inspection target (distinct from per-view inspection), while active
//! monitoring covers every live record with a reader. Default selection is
//! explicit: installation and managed launch set the default, automatic
//! registration replaces only a demo default, and removing the default prefers
//! the newest active live session over retained history. Demo and waiting
//! placeholders retire only for the launch they belong to.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::codex_watch::{self, CodexCandidate, Watch as CodexWatch};
use super::loading::{LoadPhase, PreparedRecording};
use super::{DetailId, ShellId};
use crate::context::Context;
use crate::data;
use crate::pty::PtyTab;
use crate::session::live::{Reader, Update};
use crate::session::playback::{Playback, PlaybackAction};
use crate::session::Session as Snapshot;
use crate::session::{gev, SessionAccess, SessionRepository, SessionTitle};
use crate::session_view::WallMode;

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
    pub(crate) options: crate::pty::ShellOptions,
    pub(crate) error: String,
}

const REGISTRATION_RETRY: Duration = Duration::from_millis(500);

/// Workspace-wide discovery coordination: throttle, per-root errors and
/// recoverable candidate retry cooldown. `discovery::scan` gathers candidates
/// and root-local errors, `discovery::policy` offers every candidate, and
/// [`Workspace::register_live`] registers each one.
pub(crate) struct Discovery {
    next_scan: Instant,
    /// Last error per originating root. One root's error never hides another.
    errors: BTreeMap<ShellId, String>,
    /// Earliest retry for a candidate whose registration failed recoverably.
    retry: BTreeMap<(ShellId, PathBuf), Instant>,
    #[cfg(test)]
    injected_failures: BTreeMap<PathBuf, usize>,
}

impl Discovery {
    fn new() -> Self {
        Self {
            next_scan: Instant::now(),
            errors: BTreeMap::new(),
            retry: BTreeMap::new(),
            #[cfg(test)]
            injected_failures: BTreeMap::new(),
        }
    }
}

/// One registered session as the picker displays it.
pub(crate) struct SessionEntry {
    pub(crate) id: SessionId,
    pub(crate) harness: String,
    pub(crate) status: &'static str,
    pub(crate) title: SessionTitle,
    /// Whether this is the default inspection target.
    pub(crate) default: bool,
}

/// Read-only session metadata for lightweight enumeration.
///
/// Built from in-memory records without cloning or serializing a conversation
/// snapshot, and without rescanning recording files. Suitable for future agent
/// tools and other consumers that only need identity and current metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct SessionSummary {
    pub(crate) id: SessionId,
    pub(crate) native_id: Option<String>,
    pub(crate) harness: String,
    pub(crate) title: SessionTitle,
    /// Latest title read from the Codex title index for this thread. Kept
    /// separate from the recorded metadata title above.
    pub(crate) index_title: SessionTitle,
    /// Recorded repository metadata, including its availability state.
    pub(crate) repository: SessionRepository,
    /// Latest recorded working directory (session-level or repository cwd).
    pub(crate) working_dir: Option<String>,
    pub(crate) lifecycle: &'static str,
    pub(crate) recording: Option<PathBuf>,
    pub(crate) demo: bool,
}

/// What registering a recording did.
pub(crate) enum RegisterOutcome {
    Registered {
        id: SessionId,
        placeholders: Vec<SessionId>,
    },
    /// The canonical recording path already has a session record.
    Duplicate,
    /// Registration failed before inserting a record; the candidate stays
    /// retryable under the discovery cooldown.
    Failed { message: String },
}

/// Which waiting placeholder a real insertion may retire.
enum WaitingRetirement {
    /// Only a waiting placeholder owned by this terminal shell, if any.
    MatchingShell(Option<ShellId>),
    All,
}

/// How inserting a source chooses the default inspection target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DefaultPolicy {
    /// Explicit installation or managed launch: the new record becomes default.
    Install,
    /// Automatic registration: replaces only a missing or demo default.
    Registration,
}

/// The session registry, the default inspection target and workspace terminal
/// resources.
pub(crate) struct Workspace {
    sessions: Sessions,
    /// The default inspection target for new inspection views and Detail
    /// fallbacks. Distinct from active monitoring, which covers every live
    /// record with a reader. New descriptors update it; existing views, pins,
    /// focus and playback transport are not stolen.
    default_session: Option<SessionId>,
    /// The one recorded session whose playback transport is active. Installing
    /// a recording selects it; registering a live session never redirects it.
    playback_session: Option<SessionId>,
    /// Canonical paths of explicitly removed recordings. Discovery never
    /// resurrects them automatically.
    removed_recordings: BTreeSet<PathBuf>,
    /// Discovery throttle, per-root errors and registration retry cooldown.
    discovery: Discovery,
    /// Optional bounded Codex recordings discovery, independent of terminals.
    codex_watch: Option<CodexWatch>,
    /// Trusted Codex sessions root for the on-demand recording catalog. Set
    /// independently of live discovery; catalog scans never disturb the
    /// watcher baseline.
    codex_recordings_root: Option<PathBuf>,
    /// Latest bounded read of the Codex title index beside that root. Reloaded
    /// when the root is configured and whenever the Codex catalog loads.
    codex_index: BTreeMap<String, String>,
    /// Explicit gev recording-root override for the on-demand catalog. When
    /// empty, the catalog uses the known supported logging locations.
    gev_recordings_roots: Vec<PathBuf>,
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
            default_session: None,
            playback_session: None,
            removed_recordings: BTreeSet::new(),
            discovery: Discovery::new(),
            codex_watch: None,
            codex_recordings_root: None,
            codex_index: BTreeMap::new(),
            gev_recordings_roots: Vec::new(),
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
    #[cfg(test)]
    pub(crate) fn record_missing_shell(&mut self, id: ShellId, path: PathBuf, error: String) {
        self.record_missing_shell_with_options(
            id,
            path,
            crate::pty::ShellOptions::default(),
            error,
        );
    }

    /// Record a failed terminal start together with the configuration that
    /// should survive resaving until the shell can be started again.
    pub(crate) fn record_missing_shell_with_options(
        &mut self,
        id: ShellId,
        path: PathBuf,
        options: crate::pty::ShellOptions,
        error: String,
    ) {
        self.missing_shells.insert(
            id,
            MissingShell {
                path,
                options,
                error,
            },
        );
    }

    pub(crate) fn missing_shell(&self, id: ShellId) -> Option<&MissingShell> {
        self.missing_shells.get(&id)
    }

    /// Mark a terminal as an explicit-attachment (shared) shell. Placement
    /// still comes exclusively from pane tab strips.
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
    /// class and any discovery error/retry attached to its root.
    pub(crate) fn remove_terminal(&mut self, id: ShellId) {
        self.shells.remove(&id);
        self.missing_shells.remove(&id);
        self.shared.remove(&id);
        self.discovery.errors.remove(&id);
        self.discovery.retry.retain(|(shell, _), _| *shell != id);
    }

    /// Install a source and make it the default inspection target. Real records
    /// are retained; installing any source retires the demo placeholder and,
    /// when replacing explicitly, waiting placeholders.
    pub(crate) fn install(&mut self, source: SessionSource) -> SessionId {
        self.insert_session(source, None, WaitingRetirement::All, DefaultPolicy::Install)
            .0
    }

    /// Install a source and report the placeholder records it retired so the
    /// window can auto-bind placeholder views to the first real session.
    #[cfg(test)]
    pub(crate) fn install_with_placeholders(
        &mut self,
        source: SessionSource,
    ) -> (SessionId, Vec<SessionId>) {
        self.insert_session(source, None, WaitingRetirement::All, DefaultPolicy::Install)
    }

    fn insert_session(
        &mut self,
        source: SessionSource,
        recording_key: Option<PathBuf>,
        retire_waiting: WaitingRetirement,
        default_policy: DefaultPolicy,
    ) -> (SessionId, Vec<SessionId>) {
        let real = !matches!(source, SessionSource::Demo(_));
        let has_playback = matches!(source, SessionSource::Recorded(_));
        let placeholders: Vec<SessionId> = self
            .sessions
            .records
            .iter()
            .filter(|(_, record)| {
                record.is_demo()
                    || (real
                        && match retire_waiting {
                            WaitingRetirement::All => record.is_waiting_placeholder(),
                            WaitingRetirement::MatchingShell(shell) => {
                                record.is_waiting_placeholder()
                                    && record.live().is_some_and(|live| live.shell == shell)
                            }
                        })
            })
            .map(|(id, _)| *id)
            .collect();
        let id = self.sessions.allocate();
        self.sessions
            .insert(SessionRecord::new(id, source).with_recording_key(recording_key));
        match default_policy {
            DefaultPolicy::Install => self.default_session = Some(id),
            DefaultPolicy::Registration => self.prefer_real_default(id),
        }
        if has_playback {
            self.select_playback_session(id);
        }
        for placeholder in &placeholders {
            self.sessions.remove(*placeholder);
            if self.playback_session == Some(*placeholder) {
                self.playback_session = None;
            }
        }
        (id, placeholders)
    }

    /// Replace the default only when it is missing or still a demo placeholder.
    fn prefer_real_default(&mut self, id: SessionId) {
        let valid_real = self.default_session.is_some_and(|current| {
            self.sessions
                .records
                .get(&current)
                .is_some_and(|record| !record.is_demo())
        });
        if !valid_real {
            self.default_session = Some(id);
        }
    }

    /// Make `id` the one active recorded playback transport, pausing any
    /// previous transport in place without resetting its position.
    fn select_playback_session(&mut self, id: SessionId) {
        if self.playback_session == Some(id) {
            return;
        }
        if !self
            .sessions
            .records
            .get(&id)
            .is_some_and(|record| record.playback().is_some())
        {
            return;
        }
        if let Some(previous) = self.playback_session {
            if let Some(recorded) = self
                .sessions
                .records
                .get_mut(&previous)
                .and_then(SessionRecord::recorded_mut)
            {
                recorded.pause();
            }
        }
        self.playback_session = Some(id);
    }

    /// Explicitly switch the active recorded playback transport to `id`.
    /// Returns whether the target changed; the previous transport is paused
    /// without resetting its position.
    pub(crate) fn switch_playback(&mut self, id: SessionId) -> bool {
        if self.playback_session == Some(id) {
            return false;
        }
        if !self
            .sessions
            .records
            .get(&id)
            .is_some_and(|record| record.playback().is_some())
        {
            return false;
        }
        self.select_playback_session(id);
        true
    }

    /// Begin an explicit managed launch as its own waiting record. Existing
    /// sessions are never transformed; demo placeholders retire and the new
    /// explicit launch becomes the default inspection target.
    pub(crate) fn start_waiting(
        &mut self,
        shell: ShellId,
        harness: &'static str,
    ) -> (SessionId, Vec<SessionId>) {
        let mut binding = LiveBinding::waiting(shell, harness);
        binding.installed = Some(Default::default());
        self.insert_session(
            SessionSource::Live(binding),
            None,
            WaitingRetirement::MatchingShell(Some(shell)),
            DefaultPolicy::Install,
        )
    }

    /// Register a live recording, concurrently with any other live reader.
    ///
    /// Duplicate canonical paths resolve to the existing record without a new
    /// reader. A failed attachment inserts nothing, leaving the candidate
    /// recoverable. A waiting launch owned by `shell` keeps its record identity
    /// when its own recording registers; no unrelated session is transformed.
    pub(crate) fn register_live(
        &mut self,
        shell: Option<ShellId>,
        harness: &'static str,
        path: PathBuf,
    ) -> RegisterOutcome {
        let key = canonical_recording_path(&path);
        if self.session_for_recording(&key).is_some() {
            return RegisterOutcome::Duplicate;
        }
        #[cfg(test)]
        if let Some(remaining) = self.discovery.injected_failures.get_mut(&key) {
            if *remaining > 0 {
                *remaining -= 1;
                return RegisterOutcome::Failed {
                    message: "injected registration failure".into(),
                };
            }
        }
        let waiting = shell.and_then(|shell| {
            self.sessions
                .records
                .iter()
                .find(|(_, record)| {
                    record.is_waiting_placeholder()
                        && record.live().is_some_and(|live| live.shell == Some(shell))
                })
                .map(|(id, _)| *id)
        });
        let mut binding = match shell {
            Some(shell) => LiveBinding::waiting(shell, harness),
            None => LiveBinding::monitoring(harness),
        };
        if let Some(previous) = waiting
            .and_then(|id| self.sessions.records.get(&id))
            .and_then(SessionRecord::live)
        {
            binding.adopt_start(previous);
        }
        // From the moment of attachment the session is live with an empty snapshot.
        binding.installed = Some(Default::default());
        if let Err(error) = binding.attach(path) {
            return RegisterOutcome::Failed {
                message: error.to_string(),
            };
        }
        let suppressed_key = key.clone();
        let (id, placeholders) = if let Some(id) = waiting {
            // Preserve the waiting launch's identity: its record and every
            // view or pin naming it stay bound through registration.
            let demos: Vec<SessionId> = self
                .sessions
                .records
                .values()
                .filter(|record| record.is_demo())
                .map(|record| record.id)
                .collect();
            let record = self
                .sessions
                .records
                .get_mut(&id)
                .expect("the waiting record exists");
            record.adopt_live(binding, key);
            self.sessions
                .by_recording
                .insert(suppressed_key.clone(), id);
            self.prefer_real_default(id);
            for placeholder in &demos {
                self.sessions.remove(*placeholder);
                if self.playback_session == Some(*placeholder) {
                    self.playback_session = None;
                }
            }
            (id, demos)
        } else {
            self.insert_session(
                SessionSource::Live(binding),
                Some(key),
                WaitingRetirement::MatchingShell(shell),
                DefaultPolicy::Registration,
            )
        };
        self.removed_recordings.remove(&suppressed_key);
        RegisterOutcome::Registered { id, placeholders }
    }

    /// Explicitly remove one session record. Processes and terminals are not
    /// touched; views and Detail targets naming this identity stay unresolved
    /// rather than resolving against another record. The canonical recording
    /// path is suppressed from automatic rediscovery.
    pub(crate) fn remove_session(&mut self, id: SessionId, mode: super::Mode) -> bool {
        if !self.sessions.contains(id) {
            return false;
        }
        let record = self.sessions.records.get(&id).expect("checked just above");
        let recording_key = record.recording_key().map(Path::to_path_buf);
        let was_default = self.default_session == Some(id);
        let was_playback = self.playback_session == Some(id);
        self.sessions.remove(id);
        if let Some(key) = recording_key {
            self.removed_recordings.insert(key);
        }
        if was_playback {
            self.playback_session = self
                .sessions
                .records
                .values()
                .rev()
                .find(|record| record.playback().is_some())
                .map(|record| record.id);
        }
        if was_default {
            self.default_session = self.replacement_default();
            if self.default_session.is_none() {
                let next = self.sessions.allocate();
                self.sessions.insert(SessionRecord::new(
                    next,
                    SessionSource::Demo(DemoSession::new(mode)),
                ));
                self.default_session = Some(next);
            }
        }
        true
    }

    /// Deterministic replacement for a removed default: newest active live
    /// session, else newest remaining record (retained history).
    fn replacement_default(&self) -> Option<SessionId> {
        let active = |record: &SessionRecord| {
            record.live().is_some_and(|live| {
                matches!(
                    live.state,
                    Lifecycle::Waiting | Lifecycle::Following | Lifecycle::Draining
                )
            })
        };
        self.sessions
            .records
            .values()
            .rev()
            .find(|record| active(record))
            .or_else(|| self.sessions.records.values().next_back())
            .map(|record| record.id)
    }

    /// The number of live readers currently held by the registry.
    pub(crate) fn live_reader_count(&self) -> usize {
        self.sessions
            .records
            .values()
            .filter(|record| record.live().is_some_and(|live| live.reader.is_some()))
            .count()
    }

    /// Whether any live reader needs the event loop to wake for polling.
    pub(crate) fn has_live_reader(&self) -> bool {
        self.live_reader_count() > 0
    }

    /// Registered sessions in creation order, for the session picker and
    /// identity lookups in tests.
    #[cfg(test)]
    pub(crate) fn session_entries(&self) -> Vec<SessionEntry> {
        self.sessions
            .records
            .values()
            .map(|record| self.session_entry(record))
            .collect()
    }

    /// Lightweight read-only enumeration of active and retained sessions,
    /// including records without open views. Demo placeholders are included
    /// and marked `demo`; existing history filtering excludes empty completed
    /// runtime sessions just as the History picker does. Reads only in-memory
    /// records.
    #[allow(dead_code)]
    pub(crate) fn session_summaries(&self) -> Vec<SessionSummary> {
        self.sessions
            .records
            .values()
            .filter(|record| {
                record.is_demo() || record.is_active_session() || record.is_history_session()
            })
            .map(|record| self.summary(record))
            .collect()
    }

    /// Lightweight summary for one registered workspace session identity,
    /// including records that currently have no open view.
    #[allow(dead_code)]
    pub(crate) fn session_summary(&self, id: SessionId) -> Option<SessionSummary> {
        self.sessions
            .records
            .get(&id)
            .map(|record| self.summary(record))
    }

    /// Structured access to one registered session's installed snapshot by
    /// workspace identity. Independent of panes, tabs, views and Detail state.
    #[allow(dead_code)]
    pub(crate) fn session_access(&self, id: SessionId) -> Option<SessionAccess<'_>> {
        self.sessions
            .records
            .get(&id)
            .and_then(SessionRecord::content_access)
    }

    fn summary(&self, record: &SessionRecord) -> SessionSummary {
        SessionSummary {
            id: record.id,
            native_id: record.native_id(),
            harness: record.harness(),
            title: record.title(),
            index_title: self.index_title(record),
            repository: record.repository(),
            working_dir: record.working_dir(),
            lifecycle: record.lifecycle_status(),
            recording: record.recording_path().map(Path::to_path_buf),
            demo: record.is_demo(),
        }
    }

    fn session_entry(&self, record: &SessionRecord) -> SessionEntry {
        SessionEntry {
            id: record.id,
            harness: record.harness(),
            status: record.lifecycle_status(),
            title: record.title(),
            default: self.default_session == Some(record.id),
        }
    }

    /// Active sessions for the tab menu's `Sessions` list: live records that
    /// are waiting, following or draining, in creation order.
    pub(crate) fn active_session_entries(&self) -> Vec<SessionEntry> {
        self.sessions
            .records
            .values()
            .filter(|record| record.is_active_session())
            .map(|record| self.session_entry(record))
            .collect()
    }

    /// Retained inactive sessions for the tab menu's `History` list: completed
    /// or disconnected live sessions and imported/recorded sessions, in
    /// creation order.
    pub(crate) fn history_session_entries(&self) -> Vec<SessionEntry> {
        self.sessions
            .records
            .values()
            .filter(|record| record.is_history_session())
            .map(|record| self.session_entry(record))
            .collect()
    }

    /// The default inspection target. This is not the set of monitored
    /// sessions: every live record with a reader is monitored independently.
    pub(crate) fn default_session(&self) -> &SessionRecord {
        self.sessions.get(self.default_id())
    }

    pub(crate) fn default_session_mut(&mut self) -> &mut SessionRecord {
        let id = self.default_id();
        self.sessions.get_mut(id)
    }

    pub(crate) fn default_id(&self) -> SessionId {
        self.default_session
            .expect("the workspace has a default session")
    }

    /// The default inspection target, when one exists.
    #[cfg(test)]
    pub(crate) fn default_session_id(&self) -> Option<SessionId> {
        self.default_session
    }

    /// The recorded session whose playback transport is active, when any.
    pub(crate) fn playback_id(&self) -> Option<SessionId> {
        self.playback_session
            .filter(|id| self.sessions.records.contains_key(id))
    }

    pub(crate) fn playback_record(&self) -> Option<&SessionRecord> {
        self.playback_id()
            .and_then(|id| self.sessions.records.get(&id))
    }

    pub(crate) fn discovery_scan_due(&mut self, now: Instant) -> bool {
        if now < self.discovery.next_scan {
            return false;
        }
        if self.shells.is_empty() && !self.has_waiting_live() {
            return false;
        }
        self.discovery.next_scan = now + Duration::from_millis(250);
        true
    }

    /// Start bounded Codex rollout discovery under one trusted sessions root.
    pub(crate) fn watch_codex(&mut self, root: PathBuf) {
        self.codex_recordings_root = Some(root.clone());
        self.codex_watch = Some(CodexWatch::new(root));
        self.refresh_codex_index();
    }

    /// Configure the trusted Codex sessions root for the on-demand recording
    /// catalog without enabling automatic live discovery.
    pub(crate) fn configure_codex_recordings(&mut self, root: PathBuf) {
        self.codex_recordings_root = Some(root);
        self.refresh_codex_index();
    }

    pub(crate) fn codex_catalog_root(&self) -> Option<&Path> {
        self.codex_recordings_root.as_deref()
    }

    /// Reload the bounded Codex title index beside the trusted sessions root.
    /// Called when the root is configured and whenever the Codex catalog loads,
    /// never during ticks or rendering.
    pub(crate) fn refresh_codex_index(&mut self) {
        self.codex_index = self
            .codex_recordings_root
            .as_deref()
            .map(codex_watch::index_titles)
            .unwrap_or_default();
    }

    /// The latest Codex title-index title for a record's native identity, when
    /// indexed. Recorded metadata stays separate in `SessionRecord::title`.
    pub(crate) fn index_title(&self, record: &SessionRecord) -> SessionTitle {
        if !record.harness().eq_ignore_ascii_case("codex") {
            return SessionTitle::Unavailable;
        }
        record
            .native_id()
            .and_then(|id| self.codex_index.get(&id))
            .map(|title| SessionTitle::Established(title.clone()))
            .unwrap_or(SessionTitle::Unavailable)
    }

    /// Restrict the on-demand gev catalog to explicit trusted roots.
    pub(crate) fn configure_gev_recordings(&mut self, roots: Vec<PathBuf>) {
        self.gev_recordings_roots = roots;
    }

    /// Roots for the on-demand gev catalog, using only known recording
    /// sources and supported logging locations.
    pub(crate) fn gev_catalog_roots(&self) -> Vec<PathBuf> {
        if self.gev_recordings_roots.is_empty() {
            super::catalog::known_gev_roots(self)
        } else {
            super::catalog::dedup_roots(self.gev_recordings_roots.clone())
        }
    }

    /// Existing recording roots inferred from retained or active session
    /// recording paths (both gevh launch roots and gev session directories).
    pub(crate) fn recording_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for record in self.sessions.records.values() {
            let Some(path) = record.recording_path() else {
                continue;
            };
            if path.file_name().and_then(|name| name.to_str()) != Some("events.jsonl") {
                continue;
            }
            if let Some(root) = path.parent().and_then(Path::parent) {
                roots.push(root.to_path_buf());
            }
        }
        roots
    }

    pub(crate) fn session_for_native_id(
        &self,
        harness: &str,
        native_id: &str,
    ) -> Option<SessionId> {
        if native_id.is_empty() {
            return None;
        }
        self.sessions
            .records
            .values()
            .find(|record| {
                record.harness().eq_ignore_ascii_case(harness)
                    && record.native_id().as_deref() == Some(native_id)
            })
            .map(|record| record.id)
    }

    /// The registered session whose canonical recording key matches, without
    /// re-canonicalizing the path. Catalog entries already carry canonical
    /// paths and must stay lightweight.
    pub(crate) fn session_for_recording_key(&self, key: &Path) -> Option<SessionId> {
        self.sessions.find_by_recording(key).or_else(|| {
            self.sessions
                .records
                .values()
                .find(|record| {
                    record
                        .recording_path()
                        .is_some_and(|recorded| canonical_recording_path(recorded) == key)
                })
                .map(|record| record.id)
        })
    }

    /// Whether a canonical recording key was explicitly removed.
    pub(crate) fn is_removed_recording_key(&self, key: &Path) -> bool {
        self.removed_recordings.contains(key)
    }

    /// The registered session whose recording path resolves to `path`, if any.
    /// Matches canonical paths across live and imported/recorded records.
    pub(crate) fn session_for_recording(&self, path: &Path) -> Option<SessionId> {
        let key = canonical_recording_path(path);
        self.session_for_recording_key(&key)
    }

    /// Register a stable loading placeholder for one recording. The record
    /// owns its identity immediately; successful background preparation later
    /// replaces only its source and prepared projection.
    pub(crate) fn insert_loading(
        &mut self,
        adapter: &str,
        path: PathBuf,
        key: PathBuf,
        request: u64,
    ) -> (SessionId, Vec<SessionId>) {
        let source = SessionSource::Loading(LoadingSession {
            adapter: adapter.to_owned(),
            path,
            request,
            phase: LoadPhase::Queued,
            registered_at: Instant::now(),
        });
        let (id, placeholders) = self.insert_session(
            source,
            Some(key.clone()),
            WaitingRetirement::MatchingShell(None),
            DefaultPolicy::Registration,
        );
        self.removed_recordings.remove(&key);
        (id, placeholders)
    }

    /// Restart a failed or cancelled loading record in place, preserving its
    /// stable SessionId and any views bound to it.
    pub(crate) fn restart_loading(
        &mut self,
        id: SessionId,
        adapter: &str,
        path: PathBuf,
        key: PathBuf,
        request: u64,
    ) -> bool {
        let Some(record) = self.sessions.records.get_mut(&id) else {
            return false;
        };
        let Some(loading) = record.loading_mut() else {
            return false;
        };
        loading.adapter = adapter.to_owned();
        loading.path = path;
        loading.request = request;
        loading.phase = LoadPhase::Queued;
        loading.registered_at = Instant::now();
        record.recording_key = Some(key.clone());
        record.projection = Projection::default();
        self.removed_recordings.remove(&key);
        true
    }

    /// Publish one progress phase to the UI record if it still names the
    /// request. Stale request identities are ignored.
    pub(crate) fn set_load_phase(&mut self, id: SessionId, request: u64, phase: LoadPhase) -> bool {
        let Some(loading) = self
            .sessions
            .records
            .get_mut(&id)
            .and_then(SessionRecord::loading_mut)
        else {
            return false;
        };
        if loading.request != request || (!loading.is_active() && loading.phase != LoadPhase::Ready)
        {
            return false;
        }
        if loading.phase == phase {
            return false;
        }
        loading.phase = phase;
        true
    }

    /// Cancel an active loading record's UI phase.
    pub(crate) fn cancel_loading(&mut self, id: SessionId, request: u64) -> bool {
        let Some(loading) = self
            .sessions
            .records
            .get_mut(&id)
            .and_then(SessionRecord::loading_mut)
        else {
            return false;
        };
        if loading.request != request || !loading.is_active() {
            return false;
        }
        loading.phase = LoadPhase::Cancelled;
        true
    }

    /// Atomically install prepared background resources into the existing
    /// loading record. Returns the Context row-length change for view reindex.
    pub(crate) fn install_prepared(
        &mut self,
        id: SessionId,
        request: u64,
        prepared: PreparedRecording,
    ) -> Option<bool> {
        let record = self.sessions.records.get_mut(&id)?;
        let current = record.loading()?;
        if current.request != request || (!current.is_active() && current.phase != LoadPhase::Ready)
        {
            return None;
        }
        let old_projection = std::mem::take(&mut record.projection);
        let lengths_changed = old_projection.lengths_changed_from(&prepared.projection);
        record.source = SessionSource::Recorded(RecordedSession {
            playback: prepared.playback,
            installed: Some(prepared.snapshot),
        });
        record.projection = prepared.projection;
        record.revision = record.revision.wrapping_add(1);
        // Installing a recording selects the single playback transport, as
        // the synchronous insert path does; without this the timeline never
        // appears for a freshly loaded recording.
        self.select_playback_session(id);
        Some(lengths_changed)
    }

    /// Atomically install one prepared live revision into its existing live
    /// record, validating session identity, lifecycle and worker revision.
    pub(crate) fn install_live_prepared(
        &mut self,
        session: SessionId,
        prepared: PreparedLive,
    ) -> Option<bool> {
        self.sessions
            .records
            .get_mut(&session)?
            .install_live_prepared(session, prepared)
    }

    /// Attach live following to an existing record for the same canonical
    /// recording, preserving its SessionId and installed snapshot. Used by
    /// explicit manual following of an inspected snapshot and by automatic
    /// resume-on-growth. Returns whether a reader was attached; an already live
    /// reader is left untouched.
    pub(crate) fn follow_existing_live(
        &mut self,
        id: SessionId,
        path: PathBuf,
        harness: &'static str,
    ) -> Result<bool, String> {
        let Some(record) = self.sessions.records.get(&id) else {
            return Err("session record is unavailable".into());
        };
        if record.live().is_some_and(|live| live.reader.is_some()) {
            return Ok(false);
        }
        let snapshot = record.snapshot().cloned();
        let native_id = record.native_id();
        let key = canonical_recording_path(&path);
        let mut binding = LiveBinding::monitoring(harness);
        binding.installed = snapshot;
        binding.native_id = native_id;
        binding
            .attach(key.clone())
            .map_err(|error| error.to_string())?;
        let was_playback = self.playback_session == Some(id);
        if let Some(record) = self.sessions.records.get_mut(&id) {
            record.adopt_live(binding, key.clone());
        }
        self.sessions.by_recording.insert(key.clone(), id);
        self.removed_recordings.remove(&key);
        if was_playback {
            self.playback_session = self
                .sessions
                .records
                .values()
                .rev()
                .find(|record| record.id != id && record.playback().is_some())
                .map(|record| record.id);
        }
        Ok(true)
    }

    pub(crate) fn has_codex_watch(&self) -> bool {
        self.codex_watch.is_some()
    }

    /// Stop automatic Codex discovery while keeping the trusted recordings
    /// root, cached title index and every existing session reader.
    pub(crate) fn stop_codex_watch(&mut self) {
        self.codex_watch = None;
    }

    pub(crate) fn codex_scan_due(&self, now: Instant) -> bool {
        self.codex_watch
            .as_ref()
            .is_some_and(|watch| watch.scan_due(now))
    }

    /// Run one throttled Codex discovery pass. Returns new/grown candidates;
    /// the caller commits each candidate with [`Self::codex_seen`] or
    /// [`Self::codex_failed`].
    pub(crate) fn scan_codex(&mut self, now: Instant) -> Vec<CodexCandidate> {
        self.codex_watch
            .as_mut()
            .map_or_else(Vec::new, |watch| watch.scan(now))
    }

    pub(crate) fn codex_seen(&mut self, path: &Path, len: u64) {
        if let Some(watch) = &mut self.codex_watch {
            watch.mark_seen(path, len);
        }
    }

    pub(crate) fn codex_failed(&mut self, path: &Path, now: Instant) {
        if let Some(watch) = &mut self.codex_watch {
            watch.failed(path, now);
        }
    }

    pub(crate) fn codex_retry_ready(&self, path: &Path, now: Instant) -> bool {
        self.codex_watch
            .as_ref()
            .is_none_or(|watch| watch.retry_ready(path, now))
    }

    #[cfg(test)]
    pub(crate) fn codex_watch_error(&self) -> Option<&str> {
        self.codex_watch.as_ref().and_then(CodexWatch::error)
    }

    /// Stop following a recording while retaining its snapshot and history.
    /// Observation ends without claiming the recording's session ended;
    /// the retained record stays in History as disconnected.
    pub(crate) fn stop_following(&mut self, id: SessionId) -> bool {
        let Some(live) = self
            .sessions
            .records
            .get_mut(&id)
            .and_then(SessionRecord::live_mut)
        else {
            return false;
        };
        if live.reader.is_none() && live.path.is_none() {
            return false;
        }
        if matches!(live.state, Lifecycle::Ended | Lifecycle::Disconnected) {
            return false;
        }
        // Dropping the reader stops the worker without publishing an end.
        live.reader = None;
        live.state = Lifecycle::Disconnected;
        live.status = "Stopped following".into();
        true
    }

    pub(crate) fn scan_discovery(&mut self) -> super::discovery::Scan {
        let waiting: Vec<ShellId> = self
            .sessions
            .records
            .values()
            .filter_map(SessionRecord::live)
            .filter(|live| live.state == Lifecycle::Waiting)
            .filter_map(|live| live.shell)
            .collect();
        super::discovery::scan(&mut self.shells, &waiting)
    }

    /// A recovered registration failure keeps its candidate unseen and skips
    /// the next scan cycle so retries stay throttled.
    pub(crate) fn candidate_retry_ready(&self, shell: ShellId, path: &Path, now: Instant) -> bool {
        self.discovery
            .retry
            .get(&(shell, path.to_path_buf()))
            .is_none_or(|retry_at| now >= *retry_at)
    }

    pub(crate) fn registration_failed(&mut self, shell: ShellId, path: &Path, now: Instant) {
        self.discovery
            .retry
            .insert((shell, path.to_path_buf()), now + REGISTRATION_RETRY);
    }

    pub(crate) fn pending_retry_for_shell(&self, shell: ShellId) -> bool {
        self.discovery
            .retry
            .keys()
            .any(|(retry_shell, _)| *retry_shell == shell)
    }

    /// Mark a candidate processed only after registration succeeded, resolved
    /// as a duplicate, or was suppressed as an explicitly removed recording.
    pub(crate) fn mark_candidate_processed(&mut self, shell: ShellId, path: &Path) {
        if let Some(tab) = self.shells.get_mut(&shell) {
            tab.seen.insert(path.to_path_buf());
        }
        self.discovery.retry.remove(&(shell, path.to_path_buf()));
    }

    pub(crate) fn is_removed_recording(&self, path: &Path) -> bool {
        self.removed_recordings
            .contains(&canonical_recording_path(path))
    }

    /// Poll every session with a live reader. Each poll's result stays
    /// qualified by its own session so the caller syncs only that projection.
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
                .and_then(|live| live.shell)
            else {
                let live = self
                    .sessions
                    .records
                    .get_mut(&id)
                    .and_then(SessionRecord::live_mut)
                    .map(|live| live.poll(id, false));
                if let Some(polled) = live {
                    polls.push((id, polled));
                }
                continue;
            };
            let shell_exited = self.shells.get_mut(&shell).is_none_or(PtyTab::exited);
            if let Some(polled) = self
                .sessions
                .records
                .get_mut(&id)
                .and_then(SessionRecord::live_mut)
                .map(|live| live.poll(id, shell_exited))
            {
                polls.push((id, polled));
            }
        }
        polls
    }

    fn has_waiting_live(&self) -> bool {
        self.sessions.records.values().any(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Waiting)
        })
    }

    pub(crate) fn discovery_error(&self) -> Option<&str> {
        self.discovery.errors.values().next().map(String::as_str)
    }

    #[cfg(test)]
    pub(crate) fn discovery_error_for(&self, shell: ShellId) -> Option<&str> {
        self.discovery.errors.get(&shell).map(String::as_str)
    }

    pub(crate) fn record_discovery_error(&mut self, shell: ShellId, message: String) -> bool {
        if self.discovery.errors.get(&shell) == Some(&message) {
            return false;
        }
        self.discovery.errors.insert(shell, message);
        true
    }

    /// Route a root-local discovery failure. A waiting managed shell keeps its
    /// own live status; every other error is stored per root.
    pub(crate) fn record_root_error(&mut self, shell: ShellId, message: String) -> bool {
        let formatted = format!("Recording error · {message}");
        if let Some(live) = self
            .sessions
            .records
            .values_mut()
            .filter_map(SessionRecord::live_mut)
            .find(|live| live.shell == Some(shell) && live.state == Lifecycle::Waiting)
        {
            if live.status == formatted {
                return false;
            }
            live.status = formatted;
            live.state = Lifecycle::Disconnected;
            return true;
        }
        self.record_discovery_error(shell, formatted)
    }

    /// Record a recoverable registration failure against its root without
    /// disconnecting a waiting managed launch.
    pub(crate) fn record_registration_error(&mut self, shell: ShellId, message: String) -> bool {
        self.record_discovery_error(shell, format!("Recording error · {message}"))
    }

    pub(crate) fn clear_discovery_error(&mut self, shell: ShellId) -> bool {
        self.discovery.errors.remove(&shell).is_some()
    }

    /// Look up a session by identity. A stale or unknown identity resolves to
    /// nothing instead of the default session.
    pub(crate) fn get(&self, id: SessionId) -> Option<&SessionRecord> {
        self.sessions.records.get(&id)
    }

    pub(crate) fn get_all_loading(&self) -> Vec<(SessionId, &LoadingSession)> {
        self.sessions
            .records
            .iter()
            .filter_map(|(&id, record)| record.loading().map(|loading| (id, loading)))
            .collect()
    }

    pub(crate) fn get_mut(&mut self, id: SessionId) -> Option<&mut SessionRecord> {
        self.sessions.records.get_mut(&id)
    }

    #[cfg(test)]
    pub(crate) fn default_id_for_test(&self) -> SessionId {
        self.default_id()
    }

    #[cfg(test)]
    pub(crate) fn fail_next_registrations(&mut self, path: &Path, times: usize) {
        self.discovery
            .injected_failures
            .insert(canonical_recording_path(path), times);
    }

    /// Insert a synthetic record into the registry for identity-isolation
    /// tests. The default inspection target is unchanged.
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

fn snapshot_recording_path(snapshot: &Snapshot) -> Option<&Path> {
    let (adapter, path) = snapshot.source.split_once(':')?;
    (!adapter.is_empty() && !path.is_empty()).then(|| Path::new(path))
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

// Test-only scoped count of canonical projection constructions, used to prove
// that prepared live/recorded installation never rebuilds on the UI thread.
#[cfg(test)]
thread_local! {
    static TEST_PROJECTION_BUILDS: std::cell::RefCell<
        Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    > = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct ProjectionBuildScope {
    counter: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    previous: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

#[cfg(test)]
pub(crate) fn projection_build_scope() -> ProjectionBuildScope {
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let previous = TEST_PROJECTION_BUILDS
        .with(|slot| slot.borrow_mut().replace(std::sync::Arc::clone(&counter)));
    ProjectionBuildScope { counter, previous }
}

#[cfg(test)]
impl ProjectionBuildScope {
    pub(crate) fn count(&self) -> usize {
        self.counter.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn reset(&self) {
        self.counter
            .store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
impl Drop for ProjectionBuildScope {
    fn drop(&mut self) {
        TEST_PROJECTION_BUILDS.with(|slot| {
            slot.borrow_mut().clone_from(&self.previous);
        });
    }
}

#[cfg(test)]
fn note_projection_build() {
    TEST_PROJECTION_BUILDS.with(|slot| {
        let slot = slot.borrow();
        if let Some(counter) = slot.as_ref() {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
}

#[cfg(test)]
fn active_projection_build_counter() -> Option<std::sync::Arc<std::sync::atomic::AtomicUsize>> {
    TEST_PROJECTION_BUILDS.with(|slot| slot.borrow().clone())
}

/// The derived, mode-independent view of one session's installed snapshot.
#[derive(Default)]
pub(crate) struct Projection {
    /// Round ids in authoritative order; the Round wall's slots.
    pub(crate) wall_ids: Vec<String>,
    /// The round group each slot belongs to, for tile colour intervals.
    pub(crate) wall_groups: Vec<usize>,
    /// Derived inference ownership and activity-to-brick aliases retained for
    /// Context Detail and the complete chronological export.
    pub(crate) wall: crate::session::WallProjection,
    /// The Context wall's rows, inputs and references.
    pub(crate) context: Context,
    /// The newest activity's owning round, or the activity itself when it has
    /// no round owner, for Live Detail.
    pub(crate) live_id: Option<DetailId>,
}

impl Projection {
    /// Build the complete mode-independent projection for one snapshot,
    /// including the canonical semantic projection cached on that snapshot.
    pub(crate) fn build(snapshot: &Snapshot) -> Self {
        #[cfg(test)]
        note_projection_build();
        let wall = crate::session::wall_projection(snapshot);
        let context = Context::new(snapshot);
        // Exactly one Round wall brick per model inference round, in
        // authoritative ingestion order. Usage-only and empty wake-up rounds
        // remain legitimate bricks.
        let wall_ids: Vec<String> = snapshot
            .access()
            .rounds()
            .map(|round| round.id().to_owned())
            .collect();
        let wall_groups: Vec<usize> = (0..wall_ids.len()).collect();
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
            .map(|activity| {
                let round = snapshot
                    .access()
                    .activity(&activity.id)
                    .and_then(|resource| resource.owner_round_id())
                    .unwrap_or(&activity.id);
                DetailId::Imported(round.to_owned())
            });
        Self {
            wall_ids,
            wall_groups,
            wall,
            context,
            live_id,
        }
    }

    fn lengths_changed_from(&self, next: &Self) -> bool {
        self.context
            .rows
            .iter()
            .map(|row| row.dot)
            .ne(next.context.rows.iter().map(|row| row.dot))
    }

    pub(crate) fn group(&self, id: &str) -> Option<&crate::session::InferenceGroup> {
        self.wall.group(id)
    }

    /// Exact RoundId slot on the Round wall.
    pub(crate) fn brick_slot(&self, id: &str) -> Option<usize> {
        self.wall_ids.iter().position(|round| round == id)
    }

    /// Round slot owning an activity, used only for mode projection mapping.
    pub(crate) fn round_slot_for_activity(
        &self,
        session: &crate::session::Session,
        id: &str,
    ) -> Option<usize> {
        if let Some(slot) = self.brick_slot(id) {
            return Some(slot);
        }
        let round = session.access().activity(id)?.owner_round_id()?;
        self.brick_slot(round)
    }

    /// Turn slot for a stable Turn identity, read from the shared projection.
    pub(crate) fn turn_slot(&self, session: &crate::session::Session, id: &str) -> Option<usize> {
        session.semantic_projection().turn_by_id.get(id).copied()
    }

    /// Execution wall slot for an existing execution identity.
    pub(crate) fn execution_slot(
        &self,
        session: &crate::session::Session,
        id: &str,
    ) -> Option<usize> {
        session.semantic_projection().execution_wall_slot_for_id(id)
    }

    pub(crate) fn execution_slot_for_round(
        &self,
        session: &crate::session::Session,
        round_id: &str,
    ) -> Option<usize> {
        let execution = session.access().round(round_id)?.executions().next()?;
        self.execution_slot(session, execution.id())
    }

    pub(crate) fn first_execution_for_turn(
        &self,
        session: &crate::session::Session,
        turn_id: &str,
    ) -> Option<usize> {
        let count = session.semantic_projection().execution_wall_count();
        (0..count).find(|&slot| self.execution_belongs_to_turn(session, slot, turn_id))
    }

    pub(crate) fn execution_round_id<'a>(
        &self,
        session: &'a crate::session::Session,
        execution_id: &str,
    ) -> Option<&'a str> {
        session.access().execution(execution_id)?.round_id()
    }

    pub(crate) fn execution_turn_id<'a>(
        &self,
        session: &'a crate::session::Session,
        execution_id: &str,
    ) -> Option<&'a str> {
        let projection = session.semantic_projection();
        let index = projection.activity_index(execution_id)?;
        let association = &projection.associations[index];
        if association.ambiguous {
            return None;
        }
        association
            .turn_index
            .map(|turn_index| projection.turns[turn_index].id.as_str())
    }

    pub(crate) fn execution_belongs_to_round(
        &self,
        session: &crate::session::Session,
        execution_id: &str,
        round_id: &str,
    ) -> bool {
        self.execution_round_id(session, execution_id) == Some(round_id)
    }

    pub(crate) fn execution_belongs_to_turn(
        &self,
        session: &crate::session::Session,
        slot: usize,
        turn_id: &str,
    ) -> bool {
        let projection = session.semantic_projection();
        let Some(activity_index) = projection.execution_wall_activity(slot) else {
            return false;
        };
        let association = &projection.associations[activity_index];
        !association.ambiguous
            && association
                .turn_index
                .is_some_and(|turn_index| projection.turns[turn_index].id == turn_id)
    }

    pub(crate) fn turn_slot_for_round(
        &self,
        session: &crate::session::Session,
        round_id: &str,
    ) -> Option<usize> {
        let turn = session.access().round(round_id)?.turn_id()?;
        self.turn_slot(session, turn)
    }

    pub(crate) fn round_belongs_to_turn(
        &self,
        session: &crate::session::Session,
        round_id: &str,
        turn_id: &str,
    ) -> bool {
        session
            .access()
            .round(round_id)
            .is_some_and(|round| round.turn_id() == Some(turn_id))
    }

    pub(crate) fn first_round_for_turn<'a>(
        &self,
        session: &'a crate::session::Session,
        turn_id: &str,
    ) -> Option<&'a str> {
        session
            .access()
            .turn(turn_id)?
            .rounds()
            .next()
            .map(|round| round.id())
    }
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
    /// Monotonic snapshot revision, advanced whenever the projection is rebuilt.
    revision: u64,
}

impl SessionRecord {
    fn new(id: SessionId, source: SessionSource) -> Self {
        Self {
            id,
            source,
            recording_key: None,
            projection: Projection::default(),
            revision: 0,
        }
    }

    fn with_recording_key(mut self, key: Option<PathBuf>) -> Self {
        self.recording_key = key;
        self
    }

    pub(crate) fn recording_key(&self) -> Option<&Path> {
        self.recording_key.as_deref()
    }

    pub(crate) fn id(&self) -> SessionId {
        self.id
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
            SessionSource::Loading(loading) => loading.adapter.clone(),
            SessionSource::Live(live) => live.harness.to_owned(),
        }
    }

    /// Compact tab label: a harness prefix of at most five characters followed
    /// by the workspace `SessionId`, e.g. `gev1`, `codex3`, `claud4`. Derived
    /// from existing record metadata and identity, so every view bound to this
    /// session shows the same label and no separate allocator exists.
    pub(crate) fn tab_label(&self) -> String {
        let prefix: String = self.harness().chars().take(5).collect();
        format!("{prefix}{}", self.id)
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
            SessionSource::Loading(loading) => match &loading.phase {
                LoadPhase::Queued
                | LoadPhase::Reading { .. }
                | LoadPhase::Interpreting { .. }
                | LoadPhase::PreparingProjection => "loading",
                LoadPhase::Ready => "ready",
                LoadPhase::Failed(_) => "failed",
                LoadPhase::Cancelled => "cancelled",
            },
            SessionSource::Live(live) => match live.state {
                Lifecycle::Waiting => "waiting",
                Lifecycle::Following => "following",
                Lifecycle::Draining => "draining",
                Lifecycle::Ended => "ended",
                Lifecycle::Disconnected => "disconnected",
            },
        }
    }

    /// Whether this record belongs to the picker's active list: a live session
    /// that is waiting, following or draining. Demo and historical records are
    /// not active.
    pub(crate) fn is_active_session(&self) -> bool {
        self.live().is_some_and(|live| {
            matches!(
                live.state,
                Lifecycle::Waiting | Lifecycle::Following | Lifecycle::Draining
            )
        })
    }

    /// Whether this completed runtime session has no recorded history. Only a
    /// cleanly ended live record with an installed snapshot can be proven
    /// empty; disconnected incomplete records, imported/recorded snapshots and
    /// a missing snapshot are never classified as empty. Title metadata, token
    /// accounting and the current conversation view are not evidence of user
    /// turns or execution activity.
    pub(crate) fn is_empty_completed_runtime_session(&self) -> bool {
        matches!(&self.source, SessionSource::Live(live) if live.state == Lifecycle::Ended)
            && self
                .snapshot()
                .is_some_and(|snapshot| snapshot.turns.is_empty() && snapshot.activities.is_empty())
    }

    /// Whether this record belongs to the picker's retained history: completed
    /// or disconnected live sessions and imported/recorded sessions. The
    /// synthetic demo placeholder and definitively empty completed runtime
    /// sessions are not meaningful history; their records remain registered for
    /// existing views, references and monotonic identities.
    pub(crate) fn is_history_session(&self) -> bool {
        let retained = match &self.source {
            SessionSource::Demo(_) => false,
            SessionSource::Static(_) | SessionSource::Recorded(_) => true,
            SessionSource::Loading(_) => false,
            SessionSource::Live(live) => {
                matches!(live.state, Lifecycle::Ended | Lifecycle::Disconnected)
            }
        };
        retained && !self.is_empty_completed_runtime_session()
    }

    /// The shared projection of this session's installed snapshot.
    pub(crate) fn projection(&self) -> &Projection {
        &self.projection
    }

    /// Monotonic revision of the installed snapshot/projection.
    pub(crate) fn snapshot_revision(&self) -> u64 {
        self.revision
    }

    /// Rebuild the shared projection from the installed snapshot.
    ///
    /// Returns whether the Context rows' dot lengths changed, which is the only
    /// part of a rebuild that invalidates a view's geometry cache.
    pub(crate) fn reproject(&mut self) -> bool {
        self.revision = self.revision.wrapping_add(1);
        let Some(snapshot) = self.snapshot() else {
            self.projection = Projection::default();
            return false;
        };
        let next = Projection::build(snapshot);
        let lengths_changed = self.projection.lengths_changed_from(&next);
        self.projection = next;
        lengths_changed
    }

    /// Atomically install a prepared live revision: immutable snapshot,
    /// already-initialized semantic/wall/Context projections, worker revision
    /// and lifecycle kind all belong to this same record. Stale, out-of-order,
    /// wrong-session, removed and non-live installations are rejected. Returns
    /// whether Context row dot lengths changed for view reindex.
    pub(crate) fn install_live_prepared(
        &mut self,
        session: SessionId,
        prepared: PreparedLive,
    ) -> Option<bool> {
        if self.id != session || prepared.session != session {
            return None;
        }
        let live = match &mut self.source {
            SessionSource::Live(live) => live,
            _ => return None,
        };
        if prepared.reader_revision <= live.installed_sequence
            || live.last_kind.is_some_and(LiveRevisionKind::is_finished)
        {
            return None;
        }
        match prepared.kind {
            LiveRevisionKind::Snapshot => {
                if live.reader.is_none() || live.pending_finished {
                    return None;
                }
            }
            LiveRevisionKind::Finished { .. } => {
                if live.reader.is_some() || !live.pending_finished {
                    return None;
                }
            }
        }
        let lengths_changed = self.projection.lengths_changed_from(&prepared.projection);
        let old_snapshot = live.installed.replace(prepared.snapshot);
        let old_projection = std::mem::replace(&mut self.projection, prepared.projection);
        live.installed_sequence = prepared.reader_revision;
        live.last_kind = Some(prepared.kind);
        live.pending_finished = false;
        self.revision = self.revision.wrapping_add(1);
        drop((old_snapshot, old_projection));
        Some(lengths_changed)
    }

    /// Number of slots in `mode`'s projection.
    pub(crate) fn slots_in_mode(&self, mode: WallMode) -> usize {
        match mode {
            WallMode::Round => self.projection.wall_ids.len(),
            WallMode::Context => self.projection.context.count,
            WallMode::Turn => self
                .snapshot()
                .map_or(0, |snapshot| snapshot.semantic_projection().turns.len()),
            WallMode::Execution => self.snapshot().map_or(0, |snapshot| {
                snapshot.semantic_projection().execution_wall_count()
            }),
        }
    }

    /// Identity of slot `i` in this session's projection for the named mode.
    pub(crate) fn slot_id(&self, mode: WallMode, i: usize) -> DetailId {
        match mode {
            WallMode::Context => {
                let (_, row) = self.projection.context.locate(i);
                if i == row.dot {
                    DetailId::Imported(row.id.clone())
                } else {
                    DetailId::Input {
                        round: row.id.clone(),
                        source: row.source(i),
                    }
                }
            }
            WallMode::Round => {
                if self.snapshot().is_some() {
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
            WallMode::Turn => {
                if let Some(snapshot) = self.snapshot() {
                    DetailId::Turn(snapshot.semantic_projection().turns[i].id.clone())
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
            WallMode::Execution => {
                let snapshot = self.snapshot().expect("an execution wall has a snapshot");
                let activity_index = snapshot
                    .semantic_projection()
                    .execution_wall_activity(i)
                    .expect("execution wall slot exists");
                DetailId::Execution(snapshot.activities[activity_index].id.clone())
            }
        }
    }

    /// Whether `id` still has a slot in `mode`'s projection.
    pub(crate) fn slot_in_wall(&self, id: &DetailId, mode: WallMode) -> Option<usize> {
        match (mode, id) {
            (WallMode::Context, DetailId::Input { round, source }) => {
                self.projection.context.slot(round, Some(*source))
            }
            (WallMode::Context, DetailId::Imported(id)) => self.projection.context.slot(id, None),
            (WallMode::Round, DetailId::Imported(id)) => self.projection.brick_slot(id),
            (WallMode::Turn, DetailId::Turn(id)) => self
                .snapshot()
                .and_then(|snapshot| snapshot.semantic_projection().turn_by_id.get(id).copied()),
            (WallMode::Execution, DetailId::Execution(id)) => {
                self.snapshot().and_then(|snapshot| {
                    snapshot
                        .semantic_projection()
                        .execution_wall_slot_for_id(id)
                })
            }
            (_, DetailId::Demo(_))
            | (WallMode::Round, DetailId::Input { .. })
            | (WallMode::Turn, DetailId::Input { .. })
            | (WallMode::Turn, DetailId::Imported(_))
            | (WallMode::Execution, DetailId::Input { .. })
            | (WallMode::Execution, DetailId::Imported(_))
            | (_, DetailId::Supplementary)
            | (_, DetailId::Turn(_))
            | (_, DetailId::Execution(_)) => None,
        }
    }

    /// The session's recorded native identity (Codex thread id when present),
    /// retained in full.
    pub(crate) fn native_id(&self) -> Option<String> {
        self.snapshot()
            .and_then(|snapshot| snapshot.native_id().map(str::to_owned))
            .or_else(|| self.live().and_then(|live| live.native_id.clone()))
    }

    /// The resolved presentation title: the explicit recorded title, or the
    /// first recorded user question/message fallback, or `Unavailable` when no
    /// recording metadata exists (including the demo placeholder).
    pub(crate) fn title(&self) -> SessionTitle {
        self.snapshot()
            .map_or(SessionTitle::Unavailable, |snapshot| {
                snapshot.resolved_title()
            })
    }

    /// The recorded repository metadata and its availability state, or
    /// `Unavailable` when no recording metadata exists (including the demo
    /// placeholder).
    pub(crate) fn repository(&self) -> SessionRepository {
        self.snapshot()
            .map_or(SessionRepository::Unavailable, |snapshot| {
                snapshot.metadata.repository.clone()
            })
    }

    /// The latest working directory recorded for the session, falling back to
    /// the recorded repository cwd for harnesses that only record it there.
    pub(crate) fn working_dir(&self) -> Option<String> {
        let snapshot = self.snapshot()?;
        snapshot.metadata.working_dir.clone().or_else(|| {
            snapshot
                .metadata
                .repository
                .repository()
                .and_then(|repository| repository.working_dir.clone())
        })
    }

    /// The session's recording path when its source is backed by a recording.
    pub(crate) fn recording_path(&self) -> Option<&Path> {
        match &self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => {
                snapshot_recording_path(&static_session.snapshot)
            }
            SessionSource::Recorded(recorded) => Some(recorded.playback.path()),
            SessionSource::Loading(loading) => Some(loading.path.as_path()),
            SessionSource::Live(live) => live.path.as_deref().or(self.recording_key.as_deref()),
        }
    }

    /// Structured content access to this record's current snapshot, independent
    /// of any pane, tab, view or Detail pin/follow state.
    #[allow(dead_code)]
    pub(crate) fn content_access(&self) -> Option<SessionAccess<'_>> {
        self.snapshot().map(Snapshot::access)
    }

    /// The installed snapshot every caller means by "the session", if it has one.
    /// The demo session is model data rather than an installed snapshot.
    /// Whether the bottom-bar session status has a loaded or detected session
    /// to describe. A waiting placeholder, a loading/failed/cancelled record and
    /// the synthetic demo have no session metadata to show.
    pub(crate) fn bottom_status_available(&self) -> bool {
        if self.snapshot().is_none() || self.loading().is_some() {
            return false;
        }
        !self
            .live()
            .is_some_and(|live| live.state == Lifecycle::Waiting)
    }

    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        match &self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => Some(&static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.snapshot(),
            SessionSource::Loading(_) => None,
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
            SessionSource::Loading(_) => None,
            SessionSource::Live(live) => live.installed.as_ref(),
        }
    }

    /// Install a snapshot into the record that owns the session data.
    #[cfg(test)]
    pub(crate) fn install_snapshot(&mut self, session: Snapshot) {
        match &mut self.source {
            SessionSource::Demo(_) => {}
            SessionSource::Loading(_) => {}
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
            SessionSource::Loading(_) => None,
            SessionSource::Static(static_session) => Some(&mut static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.installed.as_mut(),
            SessionSource::Live(live) => live.installed.as_mut(),
        }
    }

    /// Replace this record's source with a live binding, preserving identity.
    fn adopt_live(&mut self, binding: LiveBinding, key: PathBuf) {
        self.source = SessionSource::Live(binding);
        self.recording_key = Some(key);
    }

    pub(crate) fn live(&self) -> Option<&LiveBinding> {
        match &self.source {
            SessionSource::Live(live) => Some(live),
            _ => None,
        }
    }

    pub(crate) fn loading(&self) -> Option<&LoadingSession> {
        match &self.source {
            SessionSource::Loading(loading) => Some(loading),
            _ => None,
        }
    }

    pub(crate) fn loading_mut(&mut self) -> Option<&mut LoadingSession> {
        match &mut self.source {
            SessionSource::Loading(loading) => Some(loading),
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
    /// A recorded session being prepared on a background worker.
    Loading(LoadingSession),
    /// A recording followed by a live reader.
    Live(LiveBinding),
}

/// UI-facing state of one background recorded-session load. The worker owns
/// all parsing and preparation; this record owns only the stable workspace
/// identity and the latest progress/error published to the UI.
pub(crate) struct LoadingSession {
    pub(crate) adapter: String,
    pub(crate) path: PathBuf,
    pub(crate) request: u64,
    pub(crate) phase: LoadPhase,
    pub(crate) registered_at: Instant,
}

impl LoadingSession {
    pub(crate) const INDICATOR_DELAY: Duration = Duration::from_millis(200);

    pub(crate) fn is_active(&self) -> bool {
        matches!(
            self.phase,
            LoadPhase::Queued
                | LoadPhase::Reading { .. }
                | LoadPhase::Interpreting { .. }
                | LoadPhase::PreparingProjection
        )
    }

    pub(crate) fn should_show(&self, now: Instant) -> bool {
        !self.is_active()
            || now.saturating_duration_since(self.registered_at) >= Self::INDICATOR_DELAY
    }

    pub(crate) fn label(&self) -> &'static str {
        match self.phase {
            LoadPhase::Queued => "Queued…",
            LoadPhase::Reading { .. } | LoadPhase::Interpreting { .. } => "Loading session…",
            LoadPhase::PreparingProjection => "Preparing session…",
            LoadPhase::Ready => "Ready",
            LoadPhase::Failed(_) => "Failed to load session",
            LoadPhase::Cancelled => "Loading cancelled",
        }
    }

    /// `(processed, total)` when a real byte denominator exists, else `None`.
    pub(crate) fn progress(&self) -> Option<(u64, u64)> {
        match self.phase {
            LoadPhase::Reading { processed, total }
            | LoadPhase::Interpreting { processed, total }
                if total > 0 =>
            {
                Some((processed.min(total), total))
            }
            _ => None,
        }
    }

    pub(crate) fn error(&self) -> Option<&str> {
        match &self.phase {
            LoadPhase::Failed(message) => Some(message),
            _ => None,
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.phase == LoadPhase::Cancelled
    }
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

    /// Pause in place, preserving the elapsed position.
    pub(crate) fn pause(&mut self) {
        self.playback.pause();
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
    /// The shell whose process was launched to produce the recording, when the
    /// recording is associated with one; an association, never an identity.
    /// Shell-independent recordings (Codex rollouts) have none.
    pub(crate) shell: Option<ShellId>,
    pub(crate) reader: Option<Reader<Projection>>,
    harness: &'static str,
    /// The harness's own native identity (thread id when recorded). Evidence
    /// and display only, never identity.
    pub(crate) native_id: Option<String>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) state: Lifecycle,
    pub(crate) status: String,
    start: Instant,
    pub(crate) seconds: u64,
    /// The reader's latest published snapshot.
    pub(crate) installed: Option<Snapshot>,
    /// Highest worker revision installed for this reader lifecycle.
    installed_sequence: u64,
    /// Lifecycle kind of the last installed prepared revision.
    last_kind: Option<LiveRevisionKind>,
    /// True after a final prepared revision was taken and awaits installation.
    pending_finished: bool,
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

/// Whether a prepared live revision is an ordinary snapshot or the worker's
/// final finished snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveRevisionKind {
    Snapshot,
    Finished { partial: bool },
}

impl LiveRevisionKind {
    fn is_finished(self) -> bool {
        matches!(self, Self::Finished { .. })
    }
}

/// One atomically installable prepared live revision. The immutable snapshot
/// and its derived projection correspond to the same worker revision; session
/// identity and lifecycle kind validate installation at the record boundary.
pub(crate) struct PreparedLive {
    pub(crate) session: SessionId,
    pub(crate) reader_revision: u64,
    pub(crate) kind: LiveRevisionKind,
    pub(crate) snapshot: Snapshot,
    pub(crate) projection: Projection,
}

/// What one poll changed: a state change and/or one prepared live revision
/// waiting for atomic installation by the owner after view capture.
pub(crate) struct LivePoll {
    pub(crate) changed: bool,
    pub(crate) prepared: Option<PreparedLive>,
}

impl LiveBinding {
    pub(crate) fn waiting(shell: ShellId, harness: &'static str) -> Self {
        Self {
            shell: Some(shell),
            harness,
            native_id: None,
            path: None,
            reader: None,
            state: Lifecycle::Waiting,
            status: "Waiting for recording".into(),
            start: Instant::now(),
            seconds: 0,
            installed: None,
            installed_sequence: 0,
            last_kind: None,
            pending_finished: false,
        }
    }

    /// A recording monitored without terminal ownership. The recording exists
    /// independently of any shell; following never claims a process is alive.
    pub(crate) fn monitoring(harness: &'static str) -> Self {
        Self {
            shell: None,
            harness,
            native_id: None,
            path: None,
            reader: None,
            state: Lifecycle::Following,
            status: "Monitoring".into(),
            start: Instant::now(),
            seconds: 0,
            installed: None,
            installed_sequence: 0,
            last_kind: None,
            pending_finished: false,
        }
    }

    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        self.installed.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn installed_sequence(&self) -> u64 {
        self.installed_sequence
    }

    #[cfg(test)]
    pub(crate) fn installed_kind(&self) -> Option<LiveRevisionKind> {
        self.last_kind
    }

    // Explicit registration needs no directory resolver.
    pub(crate) fn attach(&mut self, path: PathBuf) -> io::Result<()> {
        if self.path.is_some() {
            return Err(io::Error::other("already attached"));
        }
        // Validate the candidate before a session record claims its path. A
        // failed registration leaves the candidate recoverable for discovery.
        std::fs::File::open(&path)?;
        let source = path.clone();
        #[cfg(test)]
        let prepare = {
            let counter = active_projection_build_counter();
            move |snapshot: &Snapshot| {
                if let Some(counter) = &counter {
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                Projection::build(snapshot)
            }
        };
        #[cfg(not(test))]
        let prepare = Projection::build;
        self.reader = Some(Reader::start(
            self.harness,
            move || Ok(Some(source.clone())),
            prepare,
        )?);
        self.path = Some(path);
        self.state = Lifecycle::Following;
        self.installed_sequence = 0;
        self.last_kind = None;
        self.pending_finished = false;
        Ok(())
    }

    /// Keep the pre-recording timestamp when a waiting launch registers.
    pub(crate) fn adopt_start(&mut self, previous: &LiveBinding) {
        if previous.state == Lifecycle::Waiting && previous.shell == self.shell {
            self.start = previous.start;
        }
    }

    /// Drain the reader and hand one prepared revision to the record owner.
    ///
    /// The snapshot is not installed here: the owner captures view state first
    /// and installs snapshot, projection and revision atomically together.
    /// Loss of the shell ends observation but never proves harness completion.
    pub(crate) fn poll(&mut self, session: SessionId, shell_exited: bool) -> LivePoll {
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
                prepared: None,
            };
        };
        let (prepared, kind) = match update {
            Update::Snapshot(prepared) => {
                if prepared.revision <= self.installed_sequence {
                    return LivePoll {
                        changed,
                        prepared: None,
                    };
                }
                if self.state == Lifecycle::Following
                    && self.harness == "gev"
                    && gev::ended(&prepared.snapshot)
                {
                    if let Some(reader) = &self.reader {
                        reader.finish();
                    }
                    self.state = Lifecycle::Draining;
                }
                self.status = "Monitoring".into();
                self.pending_finished = false;
                (prepared, LiveRevisionKind::Snapshot)
            }
            Update::Finished(prepared, partial) => {
                if prepared.revision <= self.installed_sequence {
                    return LivePoll {
                        changed,
                        prepared: None,
                    };
                }
                self.reader = None;
                self.status = if self.harness == "gev"
                    && !partial
                    && gev::ended(&prepared.snapshot)
                    && !prepared
                        .snapshot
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
                self.pending_finished = true;
                (prepared, LiveRevisionKind::Finished { partial })
            }
            Update::Error(error) => {
                self.reader = None;
                self.state = Lifecycle::Disconnected;
                self.status = format!("Recording error · {error}");
                self.pending_finished = false;
                return LivePoll {
                    changed: true,
                    prepared: None,
                };
            }
        };
        self.native_id = prepared.snapshot.native_id().map(str::to_owned);
        changed = true;
        LivePoll {
            changed,
            prepared: Some(PreparedLive {
                session,
                reader_revision: prepared.revision,
                kind,
                snapshot: prepared.snapshot,
                projection: prepared.prepared,
            }),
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
