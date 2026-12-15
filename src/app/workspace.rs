//! Session ownership.
//!
//! A [`SessionRecord`] owns one session — its source, its installed snapshot and,
//! from the projection checkpoint, the shared projection derived from it — and
//! exists whether or not any Session view shows it. Views, panes and tabs
//! reference sessions by stable id; nothing here names a pane, tab or view.
//!
//! [`Workspace`] owns the registry: a `BTreeMap` by [`SessionId`], the same shape
//! `App::shells` uses, so key order is creation order and identities are never
//! reused. L4.1a operates on one current session, so installing a new source
//! replaces the record rather than retaining history.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::DetailId;
use crate::context::Context;
use crate::data;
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

#[cfg(test)]
impl SessionId {
    pub(crate) fn value(self) -> u64 {
        self.0
    }
}

/// The session registry and the session L4.1a currently operates on.
#[derive(Default)]
pub(crate) struct Workspace {
    sessions: Sessions,
    active: Option<SessionId>,
}

impl Workspace {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Install a record for a source and make it the current session.
    ///
    /// L4.1a keeps one current session: a new source replaces the current record
    /// instead of accumulating history, and the replacement gets a fresh id.
    pub(crate) fn install(&mut self, source: SessionSource) -> SessionId {
        let id = self.sessions.allocate();
        self.sessions.clear();
        self.sessions.insert(SessionRecord::new(id, source));
        self.active = Some(id);
        id
    }

    pub(crate) fn current(&self) -> &SessionRecord {
        self.sessions.get(self.current_id())
    }

    pub(crate) fn current_mut(&mut self) -> &mut SessionRecord {
        let id = self.current_id();
        self.sessions.get_mut(id)
    }

    fn current_id(&self) -> SessionId {
        self.active.expect("the workspace has a current session")
    }

    #[cfg(test)]
    pub(crate) fn current_id_for_test(&self) -> SessionId {
        self.current_id()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.sessions.len()
    }
}

/// The registry of session records, keyed by a never-reused identity.
#[derive(Default)]
struct Sessions {
    next: u64,
    records: BTreeMap<SessionId, SessionRecord>,
}

impl Sessions {
    fn allocate(&mut self) -> SessionId {
        let id = SessionId(self.next);
        self.next = self.next.checked_add(1).expect("session ID exhausted");
        id
    }

    fn insert(&mut self, record: SessionRecord) {
        self.records.insert(record.id, record);
    }

    fn clear(&mut self) {
        self.records.clear();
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
/// itself provides; presentation state stays on `App`.
pub(crate) struct SessionRecord {
    id: SessionId,
    source: SessionSource,
    /// The mode-independent projection of the installed snapshot: the same
    /// activity ids, round groups, Context index and Live target for every view.
    projection: Projection,
}

impl SessionRecord {
    fn new(id: SessionId, source: SessionSource) -> Self {
        Self {
            id,
            source,
            projection: Projection::default(),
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
        }
    }

    /// The snapshot this record owns directly, ignoring a playback engine's open
    /// prefix. This is the field former callers knew as the installed import, and
    /// it outlives a reader that has finished or been dropped.
    pub(crate) fn installed_snapshot(&self) -> Option<&Snapshot> {
        match &self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => Some(&static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.installed.as_ref(),
        }
    }

    /// Install a snapshot into the record that owns the session data.
    pub(crate) fn install_snapshot(&mut self, session: Snapshot) {
        match &mut self.source {
            SessionSource::Demo(_) => {}
            SessionSource::Static(static_session) => static_session.snapshot = session,
            SessionSource::Recorded(recorded) => recorded.installed = Some(session),
        }
    }

    /// The installed snapshot as a test fixture mutates it in place.
    #[cfg(test)]
    pub(crate) fn installed_snapshot_mut(&mut self) -> Option<&mut Snapshot> {
        match &mut self.source {
            SessionSource::Demo(_) => None,
            SessionSource::Static(static_session) => Some(&mut static_session.snapshot),
            SessionSource::Recorded(recorded) => recorded.installed.as_mut(),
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
