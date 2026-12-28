//! Bounded asynchronous PTY input delivery.
//!
//! Each terminal resource owns one `InputDelivery`: a bounded FIFO of complete
//! logical input operations and one writer thread that exclusively owns the
//! portable-pty writer. UI input and emulator replies only enqueue; they never
//! perform a blocking PTY write or wait for capacity.
//!
//! Limits are hard and account for queued plus in-flight payloads. The base
//! budget supports the 16 MiB Windows host paste cap plus bracketed-paste
//! framing and a small amount of interactive headroom. Terminal protocol
//! replies get a small extra reserved allowance; FIFO order is never changed.
//! One process-wide terminal resource registry bounds occupied reservations
//! across both reader and writer worker lifetimes. A reservation remains held
//! while either worker lives, including after workspace removal, so detached
//! readers, parked writers, retained in-flight payloads, portable writer
//! handles, emulator/scrollback state, recorder handles and delivery shared
//! state are bounded together. Blocked workers are detached, never joined
//! indefinitely, and the reservation is released only when both workers have
//! exited (or startup rollback cancels never-started slots). Recorder handles
//! are cloned into the writer, so a late writer can never reopen or corrupt a
//! finalized recording: `record_input` is ignored once recorder shutdown
//! begins.

use super::emulator::Emulator;
use super::recording::{InputOrigin, TerminalRecorderHandle};
use super::PasteRejection;
use crate::host_input::MAX_PASTE_BYTES;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(not(test))]
use std::sync::LazyLock;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
#[cfg(test)]
use std::time::Duration;

/// Bracketed paste framing is 6 bytes on each side.
pub(crate) const PASTE_FRAMING_BYTES: usize = 12;
/// Small interactive headroom above the 16 MiB host paste cap.
const INTERACTIVE_HEADROOM_BYTES: usize = 64 * 1024;
/// Base byte budget shared by all non-reply input origins (queued + in-flight).
pub(crate) const INPUT_QUEUE_BYTES: usize =
    MAX_PASTE_BYTES + PASTE_FRAMING_BYTES + INTERACTIVE_HEADROOM_BYTES;
/// Base operation-count budget shared by all non-reply input origins.
pub(crate) const INPUT_QUEUE_OPS: usize = 1024;
/// Extra byte allowance reserved for terminal-generated protocol replies.
pub(crate) const PROTOCOL_REPLY_RESERVE_BYTES: usize = 64 * 1024;
/// Extra operation allowance reserved for terminal-generated protocol replies.
pub(crate) const PROTOCOL_REPLY_RESERVE_OPS: usize = 64;
/// Hard process-wide cap on occupied terminal resource reservations. Each
/// reservation covers one terminal resource's reader and writer lifetimes and
/// remains occupied until both workers exit (including after workspace removal),
/// so detached readers, parked writers, emulator/scrollback state, recorder
/// handles and delivery shared state are bounded together.
pub(crate) const MAX_TERMINAL_RESOURCES: usize = 32;
const MAX_FEEDBACK_NOTICES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InputLimits {
    pub(crate) base_bytes: usize,
    pub(crate) base_ops: usize,
    pub(crate) reply_reserve_bytes: usize,
    pub(crate) reply_reserve_ops: usize,
}

impl Default for InputLimits {
    fn default() -> Self {
        Self {
            base_bytes: INPUT_QUEUE_BYTES,
            base_ops: INPUT_QUEUE_OPS,
            reply_reserve_bytes: PROTOCOL_REPLY_RESERVE_BYTES,
            reply_reserve_ops: PROTOCOL_REPLY_RESERVE_OPS,
        }
    }
}

impl InputLimits {
    fn hard_bytes(self) -> usize {
        self.base_bytes.saturating_add(self.reply_reserve_bytes)
    }

    fn hard_ops(self) -> usize {
        self.base_ops.saturating_add(self.reply_reserve_ops)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InputOutcome {
    Confirmed {
        bytes: usize,
    },
    Rejected {
        reason: String,
    },
    Cancelled,
    Failed {
        written: usize,
        total: usize,
        reason: String,
    },
    Unknown {
        reason: String,
    },
}

struct InputCompletion {
    outcome: Mutex<Option<InputOutcome>>,
}

impl InputCompletion {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            outcome: Mutex::new(None),
        })
    }

    fn completed(outcome: InputOutcome) -> Arc<Self> {
        Arc::new(Self {
            outcome: Mutex::new(Some(outcome)),
        })
    }

    fn complete(&self, outcome: InputOutcome) {
        let mut slot = self
            .outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(outcome);
        }
    }

    fn outcome(&self) -> Option<InputOutcome> {
        self.outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Per-operation completion handle returned for externally submitted input.
/// Queue admission is not delivery: `outcome` stays `None` until the writer
/// confirms, rejects, cancels or loses the operation.
#[derive(Clone)]
pub(crate) struct InputTicket {
    completion: Arc<InputCompletion>,
    cancel: Arc<AtomicBool>,
}

impl InputTicket {
    fn new() -> (Self, Arc<InputCompletion>, Arc<AtomicBool>) {
        let completion = InputCompletion::new();
        let cancel = Arc::new(AtomicBool::new(false));
        (
            Self {
                completion: Arc::clone(&completion),
                cancel: Arc::clone(&cancel),
            },
            completion,
            cancel,
        )
    }

    fn confirmed_empty() -> Self {
        Self {
            completion: InputCompletion::completed(InputOutcome::Confirmed { bytes: 0 }),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn outcome(&self) -> Option<InputOutcome> {
        self.completion.outcome()
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InputRejection {
    Paste(PasteRejection),
    QueueFull { origin: InputOrigin, bytes: usize },
    Closed,
}

impl InputRejection {
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Paste(rejection) => rejection.reason(),
            Self::QueueFull { origin, bytes } => format!(
                "terminal input queue full for {} ({bytes} bytes)",
                origin_label(*origin)
            ),
            Self::Closed => "terminal input is closed".into(),
        }
    }
}

impl From<PasteRejection> for InputRejection {
    fn from(rejection: PasteRejection) -> Self {
        Self::Paste(rejection)
    }
}

fn origin_label(origin: InputOrigin) -> &'static str {
    match origin {
        InputOrigin::Key => "key input",
        InputOrigin::Paste => "paste",
        InputOrigin::Mouse => "mouse report",
        InputOrigin::ProtocolReply => "protocol reply",
        InputOrigin::External => "external input",
        InputOrigin::Attach => "attach input",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CloseReport {
    pub(crate) cancelled_ops: usize,
    pub(crate) cancelled_bytes: usize,
    pub(crate) unknown_in_flight_origin: Option<InputOrigin>,
    pub(crate) unknown_in_flight_bytes: usize,
    pub(crate) joined_idle_writer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InFlightStatus {
    pub(crate) origin: InputOrigin,
    pub(crate) accounted_bytes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeliveryStatus {
    pub(crate) queued_ops: usize,
    pub(crate) queued_bytes: usize,
    pub(crate) accounted_ops: usize,
    pub(crate) accounted_bytes: usize,
    pub(crate) in_flight: Option<InFlightStatus>,
    pub(crate) written_ops: u64,
    pub(crate) written_bytes: u64,
    pub(crate) partial_ops: u64,
    pub(crate) partial_written_bytes: u64,
    pub(crate) partial_undelivered_bytes: u64,
    pub(crate) failed_ops: u64,
    pub(crate) failed_written_bytes: u64,
    pub(crate) delivery_rejected_ops: u64,
    pub(crate) rejected_before_acceptance_ops: u64,
    pub(crate) cancelled_ops: u64,
    pub(crate) cancelled_bytes: u64,
    pub(crate) unknown_shutdown_ops: u64,
    pub(crate) unknown_shutdown_bytes: u64,
    pub(crate) protocol_replies_dropped: u64,
    pub(crate) writer_finished: bool,
}

struct InputOperation {
    origin: InputOrigin,
    payload: OperationPayload,
    accounted_bytes: usize,
    cancel: Option<Arc<AtomicBool>>,
    completion: Option<Arc<InputCompletion>>,
}

pub(crate) struct InputSegment {
    pub(crate) origin: InputOrigin,
    pub(crate) bytes: Vec<u8>,
}

enum OperationPayload {
    Encoded(Vec<InputSegment>),
    /// Notepad delivery captures the current input mode snapshot and builds
    /// framing immediately before writing, not from enqueue-time state.
    Notepad(String),
}

struct InFlight {
    origin: InputOrigin,
    accounted_bytes: usize,
    completion: Option<Arc<InputCompletion>>,
}

struct DeliveryState {
    queue: VecDeque<InputOperation>,
    queued_ops: usize,
    queued_bytes: usize,
    accounted_ops: usize,
    accounted_bytes: usize,
    in_flight: Option<InFlight>,
    closing: bool,
    writer_finished: bool,
    #[cfg(test)]
    paused: bool,
    feedback: VecDeque<String>,
    status: DeliveryStatus,
}

struct DeliveryShared {
    state: Mutex<DeliveryState>,
    wake: Condvar,
    limits: InputLimits,
    emulator: Arc<Mutex<Emulator>>,
    recorder: OnceLock<TerminalRecorderHandle>,
}

impl DeliveryShared {
    fn lock(&self) -> MutexGuard<'_, DeliveryState> {
        lock(&self.state)
    }
}

pub(crate) struct ResourceWorkerGuard {
    registry: Arc<WorkerRegistry>,
    reservation_id: u64,
    worker_id: u64,
}

impl Drop for ResourceWorkerGuard {
    fn drop(&mut self) {
        self.registry
            .worker_exit(self.reservation_id, self.worker_id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WorkerToken {
    reservation_id: u64,
    worker_id: u64,
}

#[derive(Clone, Copy)]
struct AbandonedWorker {
    reservation_id: u64,
    #[cfg_attr(not(test), allow(dead_code))]
    retained_bytes: usize,
}

struct ReservationState {
    pending_workers: usize,
    live_workers: usize,
    active_tokens: BTreeSet<u64>,
}

struct RegistryState {
    live: usize,
    next_id: u64,
    next_worker_id: u64,
    reservations: BTreeMap<u64, ReservationState>,
    abandoned: BTreeMap<u64, AbandonedWorker>,
}

#[derive(Debug)]
pub(crate) struct TerminalResourceLimitError {
    limit: usize,
    live: usize,
    abandoned: usize,
}

impl std::fmt::Display for TerminalResourceLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "terminal resource limit reached ({}/{} live terminal resources, {} pending shutdown); wait for terminated terminals whose readers or input writers are still finishing before opening another terminal",
            self.live, self.limit, self.abandoned
        )
    }
}

impl std::error::Error for TerminalResourceLimitError {}

struct WorkerRegistry {
    limit: usize,
    state: Mutex<RegistryState>,
    reclaim: Condvar,
}

impl WorkerRegistry {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            state: Mutex::new(RegistryState {
                live: 0,
                next_id: 1,
                next_worker_id: 1,
                reservations: BTreeMap::new(),
                abandoned: BTreeMap::new(),
            }),
            reclaim: Condvar::new(),
        }
    }

    fn acquire(&self, pending_workers: usize) -> Result<u64, TerminalResourceLimitError> {
        let mut state = lock(&self.state);
        if state.live >= self.limit {
            return Err(TerminalResourceLimitError {
                limit: self.limit,
                live: state.live,
                abandoned: state.abandoned.len(),
            });
        }
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1).max(1);
        state.live += 1;
        state.reservations.insert(
            id,
            ReservationState {
                pending_workers,
                live_workers: 0,
                active_tokens: BTreeSet::new(),
            },
        );
        Ok(id)
    }

    fn claim(self: &Arc<Self>, reservation_id: u64) -> Option<(ResourceWorkerGuard, WorkerToken)> {
        let mut state = lock(&self.state);
        let worker_id = state.next_worker_id;
        {
            let reservation = state.reservations.get_mut(&reservation_id)?;
            if reservation.pending_workers == 0 {
                return None;
            }
            reservation.pending_workers -= 1;
            reservation.live_workers += 1;
            reservation.active_tokens.insert(worker_id);
        }
        state.next_worker_id = state.next_worker_id.wrapping_add(1).max(1);
        Some((
            ResourceWorkerGuard {
                registry: Arc::clone(self),
                reservation_id,
                worker_id,
            },
            WorkerToken {
                reservation_id,
                worker_id,
            },
        ))
    }

    fn cancel_pending(&self, reservation_id: u64, count: usize) {
        let mut state = lock(&self.state);
        let mut release = false;
        if let Some(reservation) = state.reservations.get_mut(&reservation_id) {
            reservation.pending_workers = reservation.pending_workers.saturating_sub(count);
            release = reservation.pending_workers == 0 && reservation.live_workers == 0;
        }
        if release {
            if let Some(reservation) = state.reservations.remove(&reservation_id) {
                debug_assert_eq!(reservation.live_workers, 0);
                state.live = state.live.saturating_sub(1);
            }
            state
                .abandoned
                .retain(|_, worker| worker.reservation_id != reservation_id);
            self.reclaim.notify_all();
        }
    }

    fn mark_abandoned(&self, token: WorkerToken, retained_bytes: usize) {
        let mut state = lock(&self.state);
        let active = state
            .reservations
            .get(&token.reservation_id)
            .is_some_and(|reservation| reservation.active_tokens.contains(&token.worker_id));
        if !active {
            return;
        }
        state.abandoned.insert(
            token.worker_id,
            AbandonedWorker {
                reservation_id: token.reservation_id,
                retained_bytes,
            },
        );
        self.reclaim.notify_all();
    }

    fn worker_exit(&self, reservation_id: u64, worker_id: u64) {
        let mut state = lock(&self.state);
        let abandoned_removed = state.abandoned.remove(&worker_id).is_some();
        let mut release = false;
        if let Some(reservation) = state.reservations.get_mut(&reservation_id) {
            if reservation.active_tokens.remove(&worker_id) {
                reservation.live_workers = reservation.live_workers.saturating_sub(1);
            }
            release = reservation.live_workers == 0 && reservation.pending_workers == 0;
        }
        if release {
            if let Some(reservation) = state.reservations.remove(&reservation_id) {
                debug_assert_eq!(reservation.live_workers, 0);
                state.live = state.live.saturating_sub(1);
            }
            state
                .abandoned
                .retain(|_, worker| worker.reservation_id != reservation_id);
        }
        if release || abandoned_removed {
            self.reclaim.notify_all();
        }
    }

    #[cfg(test)]
    fn abandoned_snapshot(&self) -> (usize, usize, usize) {
        let state = lock(&self.state);
        (
            state.abandoned.len(),
            state
                .abandoned
                .values()
                .map(|worker| worker.retained_bytes)
                .sum(),
            state.live,
        )
    }

    #[cfg(test)]
    fn wait_for_no_abandoned(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut state = lock(&self.state);
        while !state.abandoned.is_empty() {
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .reclaim
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
        true
    }

    #[cfg(test)]
    fn wait_for_empty(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut state = lock(&self.state);
        while state.live != 0 {
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .reclaim
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
        true
    }
}

#[cfg(not(test))]
static GLOBAL_WORKERS: LazyLock<Arc<WorkerRegistry>> =
    LazyLock::new(|| Arc::new(WorkerRegistry::new(MAX_TERMINAL_RESOURCES)));

#[cfg(test)]
thread_local! {
    // Each test gets its own default resource registry on its test thread so
    // parallel tests cannot exhaust the production process-wide resource cap.
    static TEST_DEFAULT_REGISTRY: Arc<WorkerRegistry> =
        Arc::new(WorkerRegistry::new(MAX_TERMINAL_RESOURCES));
    static TEST_REGISTRY: std::cell::RefCell<Option<Arc<WorkerRegistry>>> =
        const { std::cell::RefCell::new(None) };
    static FAIL_NEXT_INPUT_WRITER_SPAWN: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn fail_next_input_writer_spawn() {
    FAIL_NEXT_INPUT_WRITER_SPAWN.with(|flag| flag.set(true));
}

#[cfg(test)]
fn take_fail_input_writer_spawn() -> bool {
    FAIL_NEXT_INPUT_WRITER_SPAWN.with(|flag| flag.replace(false))
}

#[cfg(test)]
fn active_registry() -> Arc<WorkerRegistry> {
    if let Some(registry) = TEST_REGISTRY.with(|slot| slot.borrow().clone()) {
        return registry;
    }
    TEST_DEFAULT_REGISTRY.with(Arc::clone)
}

#[cfg(not(test))]
fn active_registry() -> Arc<WorkerRegistry> {
    Arc::clone(&GLOBAL_WORKERS)
}

#[cfg(test)]
pub(crate) struct RegistryScope {
    registry: Arc<WorkerRegistry>,
    previous: Option<Arc<WorkerRegistry>>,
}

#[cfg(test)]
pub(crate) fn registry_scope(limit: usize) -> RegistryScope {
    let registry = Arc::new(WorkerRegistry::new(limit));
    let previous = TEST_REGISTRY.with(|slot| slot.borrow_mut().replace(Arc::clone(&registry)));
    RegistryScope { registry, previous }
}

#[cfg(test)]
impl RegistryScope {
    pub(crate) fn snapshot(&self) -> (usize, usize, usize) {
        self.registry.abandoned_snapshot()
    }

    pub(crate) fn wait_for_empty(&self, timeout: Duration) -> bool {
        self.registry.wait_for_empty(timeout)
    }
}

#[cfg(test)]
impl Drop for RegistryScope {
    fn drop(&mut self) {
        TEST_REGISTRY.with(|slot| {
            slot.borrow_mut().clone_from(&self.previous);
        });
    }
}

/// One terminal resource's shared reservation. The reservation is occupied
/// from startup until both reader and writer workers have exited, or until
/// startup rollback cancels pending worker slots after proving neither worker
/// remains alive.
#[derive(Clone)]
pub(crate) struct TerminalResourceReservation {
    registry: Arc<WorkerRegistry>,
    id: u64,
}

impl TerminalResourceReservation {
    pub(crate) fn acquire_global(
        pending_workers: usize,
    ) -> Result<Self, TerminalResourceLimitError> {
        let registry = active_registry();
        let id = registry.acquire(pending_workers)?;
        Ok(Self { registry, id })
    }

    pub(crate) fn claim_worker(&self) -> Option<(ResourceWorkerGuard, WorkerToken)> {
        self.registry.claim(self.id)
    }

    pub(crate) fn cancel_pending_workers(&self, count: usize) {
        self.registry.cancel_pending(self.id, count);
    }

    pub(crate) fn mark_abandoned(&self, token: WorkerToken, retained_bytes: usize) {
        self.registry.mark_abandoned(token, retained_bytes);
    }

    #[cfg(test)]
    pub(crate) fn reservation_id(&self) -> u64 {
        self.id
    }

    #[cfg(test)]
    fn acquire_in(
        registry: &Arc<WorkerRegistry>,
        pending_workers: usize,
    ) -> Result<Self, TerminalResourceLimitError> {
        let id = registry.acquire(pending_workers)?;
        Ok(Self {
            registry: Arc::clone(registry),
            id,
        })
    }
}

#[cfg(test)]
pub(super) fn global_resource_snapshot() -> (usize, usize, usize) {
    active_registry().abandoned_snapshot()
}

static NEXT_DELIVERY_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub(crate) struct InputDeliveryHandle {
    shared: Arc<DeliveryShared>,
}

impl InputDeliveryHandle {
    pub(crate) fn enqueue_protocol_reply(&self, bytes: Vec<u8>) -> Result<(), InputRejection> {
        enqueue_protocol_reply_shared(&self.shared, bytes)
    }

    pub(crate) fn note_feedback(&self, message: String) {
        let mut state = self.shared.lock();
        push_feedback(&mut state, message);
    }
}

pub(crate) struct InputDelivery {
    shared: Arc<DeliveryShared>,
    resources: TerminalResourceReservation,
    worker_token: WorkerToken,
    thread: Option<JoinHandle<()>>,
    closed_report: Option<CloseReport>,
}

impl InputDelivery {
    pub(crate) fn spawn_global(
        resources: TerminalResourceReservation,
        writer: Box<dyn Write + Send>,
        emulator: Arc<Mutex<Emulator>>,
        recorder: Option<TerminalRecorderHandle>,
    ) -> io::Result<Self> {
        Self::spawn_with_reservation(
            resources,
            writer,
            emulator,
            recorder,
            InputLimits::default(),
        )
    }

    pub(crate) fn attach_recorder(&self, recorder: TerminalRecorderHandle) {
        let _ = self.shared.recorder.set(recorder);
    }

    fn spawn_with_reservation(
        resources: TerminalResourceReservation,
        writer: Box<dyn Write + Send>,
        emulator: Arc<Mutex<Emulator>>,
        recorder: Option<TerminalRecorderHandle>,
        limits: InputLimits,
    ) -> io::Result<Self> {
        let Some((guard, worker_token)) = resources.claim_worker() else {
            return Err(io::Error::other(
                "terminal resource reservation has no input writer slot",
            ));
        };
        let recorder_cell = OnceLock::new();
        if let Some(recorder) = recorder {
            let _ = recorder_cell.set(recorder);
        }
        let shared = Arc::new(DeliveryShared {
            state: Mutex::new(DeliveryState {
                queue: VecDeque::new(),
                queued_ops: 0,
                queued_bytes: 0,
                accounted_ops: 0,
                accounted_bytes: 0,
                in_flight: None,
                closing: false,
                writer_finished: false,
                #[cfg(test)]
                paused: false,
                feedback: VecDeque::new(),
                status: DeliveryStatus::default(),
            }),
            wake: Condvar::new(),
            limits,
            emulator,
            recorder: recorder_cell,
        });
        let thread_shared = Arc::clone(&shared);
        let delivery_id = NEXT_DELIVERY_ID.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        if take_fail_input_writer_spawn() {
            drop(guard);
            return Err(io::Error::other(
                "injected input writer thread spawn failure",
            ));
        }
        let thread = thread::Builder::new()
            .name(format!("terminal-input-{delivery_id}"))
            .spawn(move || {
                let _guard = guard;
                writer_main(writer, thread_shared);
            })
            .map_err(|error| {
                io::Error::other(format!("cannot start terminal input writer: {error}"))
            })?;
        Ok(Self {
            shared,
            resources,
            worker_token,
            thread: Some(thread),
            closed_report: None,
        })
    }

    #[cfg(test)]
    fn spawn_with_registry(
        writer: Box<dyn Write + Send>,
        emulator: Arc<Mutex<Emulator>>,
        recorder: Option<TerminalRecorderHandle>,
        limits: InputLimits,
        registry: Arc<WorkerRegistry>,
    ) -> io::Result<Self> {
        let resources = TerminalResourceReservation::acquire_in(&registry, 1)
            .map_err(|error| io::Error::other(error.to_string()))?;
        Self::spawn_with_reservation(resources, writer, emulator, recorder, limits)
    }

    /// Enqueue already-encoded bytes (`Key`, clipboard `Paste`, `Mouse`, or
    /// `ProtocolReply`). Rejects before acceptance when capacity is exhausted.
    pub(crate) fn enqueue_bytes(
        &self,
        origin: InputOrigin,
        bytes: Vec<u8>,
    ) -> Result<(), InputRejection> {
        if bytes.is_empty() {
            return Ok(());
        }
        let accounted_bytes = bytes.len();
        self.enqueue_operation(
            InputOperation {
                origin,
                payload: OperationPayload::Encoded(vec![InputSegment { origin, bytes }]),
                accounted_bytes,
                cancel: None,
                completion: None,
            },
            accounted_bytes,
        )
    }

    /// Enqueue one complete external input operation as an ordered sequence of
    /// already-encoded segments. The operation is delivered atomically within
    /// the FIFO queue and returns a completion ticket whose outcome is only
    /// populated after the writer confirms, rejects, cancels or loses it.
    pub(crate) fn enqueue_segments(
        &self,
        segments: Vec<InputSegment>,
    ) -> Result<InputTicket, InputRejection> {
        let segments: Vec<InputSegment> = segments
            .into_iter()
            .filter(|segment| !segment.bytes.is_empty())
            .collect();
        let total = segments
            .iter()
            .try_fold(0usize, |total, segment| {
                total.checked_add(segment.bytes.len())
            })
            .ok_or(InputRejection::QueueFull {
                origin: InputOrigin::Paste,
                bytes: usize::MAX,
            })?;
        if total == 0 {
            return Ok(InputTicket::confirmed_empty());
        }
        let origin = segments
            .first()
            .map(|segment| segment.origin)
            .unwrap_or(InputOrigin::Paste);
        let (ticket, completion, cancel) = InputTicket::new();
        self.enqueue_operation(
            InputOperation {
                origin,
                payload: OperationPayload::Encoded(segments),
                accounted_bytes: total,
                cancel: Some(cancel),
                completion: Some(completion),
            },
            total,
        )?;
        Ok(ticket)
    }

    /// Reserve queue capacity for a Notepad document using its maximum framed
    /// size. The current text is validated before acceptance and cloned once;
    /// final mode eligibility and framing happen immediately before delivery.
    pub(crate) fn enqueue_notepad(&self, text: &str) -> Result<(), InputRejection> {
        if text.is_empty() {
            return Ok(());
        }
        let Some(accounted_bytes) = text.len().checked_add(PASTE_FRAMING_BYTES) else {
            return Err(InputRejection::QueueFull {
                origin: InputOrigin::Paste,
                bytes: usize::MAX,
            });
        };
        // Check capacity before copying a large disk-loaded document.
        {
            let state = self.shared.lock();
            if state.closing || state.writer_finished {
                let mut state = state;
                state.status.rejected_before_acceptance_ops = state
                    .status
                    .rejected_before_acceptance_ops
                    .saturating_add(1);
                return Err(InputRejection::Closed);
            }
            if !fits(
                &state,
                self.shared.limits,
                InputOrigin::Paste,
                accounted_bytes,
            ) {
                let mut state = state;
                state.status.rejected_before_acceptance_ops = state
                    .status
                    .rejected_before_acceptance_ops
                    .saturating_add(1);
                return Err(InputRejection::QueueFull {
                    origin: InputOrigin::Paste,
                    bytes: accounted_bytes,
                });
            }
        }
        let text = text.to_owned();
        self.enqueue_operation(
            InputOperation {
                origin: InputOrigin::Paste,
                payload: OperationPayload::Notepad(text),
                accounted_bytes,
                cancel: None,
                completion: None,
            },
            accounted_bytes,
        )
    }

    pub(crate) fn handle(&self) -> InputDeliveryHandle {
        InputDeliveryHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Add a terminal-generated protocol reply to the same FIFO queue. Reply
    /// reserve is extra capacity, not priority: an accepted reply stays behind
    /// every earlier accepted operation.
    #[cfg(test)]
    pub(crate) fn enqueue_protocol_reply(&self, bytes: Vec<u8>) -> Result<(), InputRejection> {
        enqueue_protocol_reply_shared(&self.shared, bytes)
    }

    fn enqueue_operation(
        &self,
        operation: InputOperation,
        accounted_bytes: usize,
    ) -> Result<(), InputRejection> {
        let origin = operation.origin;
        let mut state = self.shared.lock();
        if state.closing || state.writer_finished {
            state.status.rejected_before_acceptance_ops = state
                .status
                .rejected_before_acceptance_ops
                .saturating_add(1);
            return Err(InputRejection::Closed);
        }
        if !fits(&state, self.shared.limits, origin, accounted_bytes) {
            state.status.rejected_before_acceptance_ops = state
                .status
                .rejected_before_acceptance_ops
                .saturating_add(1);
            return Err(InputRejection::QueueFull {
                origin,
                bytes: accounted_bytes,
            });
        }
        state.queue.push_back(operation);
        state.queued_ops += 1;
        state.queued_bytes += accounted_bytes;
        state.accounted_ops += 1;
        state.accounted_bytes += accounted_bytes;
        self.shared.wake.notify_one();
        Ok(())
    }

    pub(crate) fn note_feedback(&self, message: String) {
        let mut state = self.shared.lock();
        push_feedback(&mut state, message);
    }

    pub(crate) fn take_feedback(&self) -> Option<String> {
        let mut state = self.shared.lock();
        state.feedback.pop_front()
    }

    #[cfg(test)]
    pub(crate) fn status(&self) -> DeliveryStatus {
        let state = self.shared.lock();
        let mut status = state.status.clone();
        status.queued_ops = state.queued_ops;
        status.queued_bytes = state.queued_bytes;
        status.accounted_ops = state.accounted_ops;
        status.accounted_bytes = state.accounted_bytes;
        status.in_flight = state.in_flight.as_ref().map(|flight| InFlightStatus {
            origin: flight.origin,
            accounted_bytes: flight.accounted_bytes,
        });
        status.writer_finished = state.writer_finished;
        status
    }

    #[cfg(test)]
    pub(crate) fn wait_until_idle(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut state = self.shared.lock();
        loop {
            if state.queued_ops == 0 && state.in_flight.is_none() {
                return true;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .shared
                .wake
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
    }

    #[cfg(test)]
    pub(crate) fn wait_for_writer_finished(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut state = self.shared.lock();
        loop {
            if state.writer_finished {
                return true;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .shared
                .wake
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
    }

    #[cfg(test)]
    pub(crate) fn set_paused(&self, paused: bool) {
        let mut state = self.shared.lock();
        state.paused = paused;
        if !paused {
            self.shared.wake.notify_all();
        }
    }

    pub(crate) fn close(&mut self) -> CloseReport {
        if let Some(report) = self.closed_report.as_ref() {
            return report.clone();
        }
        let mut report = CloseReport::default();
        let in_flight = {
            let mut state = self.shared.lock();
            state.closing = true;
            let queued_ops = state.queued_ops;
            let queued_bytes = state.queued_bytes;
            for operation in state.queue.drain(..) {
                if let Some(completion) = operation.completion {
                    completion.complete(InputOutcome::Cancelled);
                }
            }
            state.queued_ops = 0;
            state.queued_bytes = 0;
            state.accounted_ops = state.accounted_ops.saturating_sub(queued_ops);
            state.accounted_bytes = state.accounted_bytes.saturating_sub(queued_bytes);
            state.status.cancelled_ops =
                state.status.cancelled_ops.saturating_add(queued_ops as u64);
            state.status.cancelled_bytes = state
                .status
                .cancelled_bytes
                .saturating_add(queued_bytes as u64);
            report.cancelled_ops = queued_ops;
            report.cancelled_bytes = queued_bytes;
            let in_flight = state
                .in_flight
                .as_ref()
                .map(|flight| (flight.origin, flight.accounted_bytes));
            if let Some((origin, bytes)) = in_flight {
                if let Some(completion) = state
                    .in_flight
                    .as_ref()
                    .and_then(|flight| flight.completion.as_ref())
                {
                    completion.complete(InputOutcome::Unknown {
                        reason: "terminal input closed while delivery was in flight".into(),
                    });
                }
                report.unknown_in_flight_origin = Some(origin);
                report.unknown_in_flight_bytes = bytes;
                state.status.unknown_shutdown_ops =
                    state.status.unknown_shutdown_ops.saturating_add(1);
                state.status.unknown_shutdown_bytes = state
                    .status
                    .unknown_shutdown_bytes
                    .saturating_add(bytes as u64);
            }
            let mut notice = String::new();
            if queued_ops > 0 {
                notice.push_str(&format!(
                    "Terminal input cancelled · {queued_ops} queued operation{} and {queued_bytes} bytes not delivered",
                    if queued_ops == 1 { "" } else { "s" }
                ));
            }
            if let Some((origin, bytes)) = in_flight {
                if !notice.is_empty() {
                    notice.push_str("; ");
                }
                notice.push_str(&format!(
                    "{} ({} bytes) in flight with unknown outcome at shutdown",
                    origin_label(origin),
                    bytes
                ));
            }
            if !notice.is_empty() {
                push_feedback(&mut state, notice);
            }
            self.shared.wake.notify_all();
            in_flight
        };
        if in_flight.is_some() {
            // Portable blocking writes cannot be cancelled. Detach the worker
            // and account for its retained operation until it exits.
            self.resources
                .mark_abandoned(self.worker_token, report.unknown_in_flight_bytes);
            self.thread = self.thread.take();
        } else if let Some(thread) = self.thread.take() {
            // The writer is idle (or already finishing its exit path), so its
            // join is bounded by thread teardown, never by a PTY write.
            let _ = thread.join();
            report.joined_idle_writer = true;
        }
        self.closed_report = Some(report.clone());
        report
    }
}

impl Drop for InputDelivery {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn enqueue_protocol_reply_shared(
    shared: &Arc<DeliveryShared>,
    bytes: Vec<u8>,
) -> Result<(), InputRejection> {
    if bytes.is_empty() {
        return Ok(());
    }
    let origin = InputOrigin::ProtocolReply;
    let accounted_bytes = bytes.len();
    let mut state = shared.lock();
    if state.closing || state.writer_finished {
        state.status.rejected_before_acceptance_ops = state
            .status
            .rejected_before_acceptance_ops
            .saturating_add(1);
        return Err(InputRejection::Closed);
    }
    if !fits(&state, shared.limits, origin, accounted_bytes) {
        state.status.rejected_before_acceptance_ops = state
            .status
            .rejected_before_acceptance_ops
            .saturating_add(1);
        state.status.protocol_replies_dropped =
            state.status.protocol_replies_dropped.saturating_add(1);
        return Err(InputRejection::QueueFull {
            origin,
            bytes: accounted_bytes,
        });
    }
    state.queue.push_back(InputOperation {
        origin,
        payload: OperationPayload::Encoded(vec![InputSegment { origin, bytes }]),
        accounted_bytes,
        cancel: None,
        completion: None,
    });
    state.queued_ops += 1;
    state.queued_bytes += accounted_bytes;
    state.accounted_ops += 1;
    state.accounted_bytes += accounted_bytes;
    shared.wake.notify_one();
    Ok(())
}

fn fits(state: &DeliveryState, limits: InputLimits, origin: InputOrigin, bytes: usize) -> bool {
    let is_reply = origin == InputOrigin::ProtocolReply;
    let byte_limit = if is_reply {
        limits.hard_bytes()
    } else {
        limits.base_bytes
    };
    let op_limit = if is_reply {
        limits.hard_ops()
    } else {
        limits.base_ops
    };
    state
        .accounted_bytes
        .checked_add(bytes)
        .is_some_and(|total| total <= byte_limit)
        && state
            .accounted_ops
            .checked_add(1)
            .is_some_and(|total| total <= op_limit)
}

fn push_feedback(state: &mut DeliveryState, message: String) {
    if state.feedback.len() >= MAX_FEEDBACK_NOTICES {
        state.feedback.pop_front();
    }
    state.feedback.push_back(message);
}

fn writer_main(mut writer: Box<dyn Write + Send>, shared: Arc<DeliveryShared>) {
    loop {
        let operation = {
            let mut state = shared.lock();
            loop {
                #[cfg(test)]
                while state.paused && !state.closing {
                    state = shared
                        .wake
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                if let Some(operation) = state.queue.pop_front() {
                    let bytes = operation.accounted_bytes;
                    state.queued_ops = state.queued_ops.saturating_sub(1);
                    state.queued_bytes = state.queued_bytes.saturating_sub(bytes);
                    state.in_flight = Some(InFlight {
                        origin: operation.origin,
                        accounted_bytes: bytes,
                        completion: operation.completion.clone(),
                    });
                    break Some(operation);
                }
                if state.closing {
                    break None;
                }
                state = shared
                    .wake
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        let Some(operation) = operation else {
            break;
        };
        let InputOperation {
            origin,
            payload,
            accounted_bytes,
            cancel,
            completion,
        } = operation;
        if cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Acquire))
        {
            complete_operation(
                &shared,
                origin,
                accounted_bytes,
                0,
                completion.as_ref(),
                CompletedOperation::Cancelled,
            );
            if shared.lock().closing {
                break;
            }
            continue;
        }
        let segments = match payload {
            OperationPayload::Encoded(segments) => segments,
            OperationPayload::Notepad(text) => {
                // Capture one current mode snapshot, unlock the emulator
                // before any PTY write, then recheck multiline eligibility and
                // build framing from that same snapshot.
                let modes = {
                    let emulator = lock(&shared.emulator);
                    emulator.modes()
                };
                match modes.paste(&text, true) {
                    Ok(bytes) => vec![InputSegment {
                        origin: InputOrigin::Paste,
                        bytes,
                    }],
                    Err(rejection) => {
                        let _ = text;
                        complete_operation(
                            &shared,
                            origin,
                            accounted_bytes,
                            0,
                            completion.as_ref(),
                            CompletedOperation::Rejected(rejection),
                        );
                        if shared.lock().closing {
                            break;
                        }
                        continue;
                    }
                }
            }
        };
        let total = segments.iter().map(|segment| segment.bytes.len()).sum();
        let report = write_segments(&mut *writer, &segments, shared.recorder.get());
        complete_operation(
            &shared,
            origin,
            accounted_bytes,
            total,
            completion.as_ref(),
            CompletedOperation::Written(report),
        );
        if shared.lock().closing {
            break;
        }
    }
    let mut state = shared.lock();
    state.writer_finished = true;
    state.status.writer_finished = true;
    shared.wake.notify_all();
}

enum CompletedOperation {
    Written(WriteReport),
    Rejected(PasteRejection),
    Cancelled,
}

fn complete_operation(
    shared: &Arc<DeliveryShared>,
    _origin: InputOrigin,
    accounted_bytes: usize,
    total: usize,
    completion: Option<&Arc<InputCompletion>>,
    completed: CompletedOperation,
) {
    let mut state = shared.lock();
    state.in_flight = None;
    state.accounted_ops = state.accounted_ops.saturating_sub(1);
    state.accounted_bytes = state.accounted_bytes.saturating_sub(accounted_bytes);
    match completed {
        CompletedOperation::Rejected(rejection) => {
            state.status.delivery_rejected_ops =
                state.status.delivery_rejected_ops.saturating_add(1);
            let reason = rejection.reason();
            push_feedback(
                &mut state,
                format!("Note paste refused at delivery · {reason}"),
            );
            if let Some(completion) = completion {
                completion.complete(InputOutcome::Rejected { reason });
            }
        }
        CompletedOperation::Cancelled => {
            state.status.cancelled_ops = state.status.cancelled_ops.saturating_add(1);
            state.status.cancelled_bytes = state
                .status
                .cancelled_bytes
                .saturating_add(accounted_bytes as u64);
            if let Some(completion) = completion {
                completion.complete(InputOutcome::Cancelled);
            }
        }
        CompletedOperation::Written(report) => {
            let failure = match (&report.write_error, &report.flush_error) {
                (Some(error), _) => Some((error.kind(), error.to_string())),
                (None, Some(error)) => Some((error.kind(), error.to_string())),
                (None, None) => None,
            };
            match failure {
                None => {
                    state.status.written_ops = state.status.written_ops.saturating_add(1);
                    state.status.written_bytes = state
                        .status
                        .written_bytes
                        .saturating_add(report.written as u64);
                    if let Some(completion) = completion {
                        completion.complete(InputOutcome::Confirmed {
                            bytes: report.written,
                        });
                    }
                }
                Some((kind, reason)) => {
                    let written = report.written;
                    let undelivered = total.saturating_sub(written);
                    if written > 0 && undelivered > 0 {
                        state.status.partial_ops = state.status.partial_ops.saturating_add(1);
                        state.status.partial_written_bytes = state
                            .status
                            .partial_written_bytes
                            .saturating_add(written as u64);
                        state.status.partial_undelivered_bytes = state
                            .status
                            .partial_undelivered_bytes
                            .saturating_add(undelivered as u64);
                        push_feedback(
                            &mut state,
                            format!(
                                "Terminal input partially written · {written} of {total} bytes delivered, {undelivered} not delivered ({kind:?}: {reason})"
                            ),
                        );
                    } else {
                        state.status.failed_ops = state.status.failed_ops.saturating_add(1);
                        state.status.failed_written_bytes = state
                            .status
                            .failed_written_bytes
                            .saturating_add(written as u64);
                        if written == total && total > 0 {
                            push_feedback(
                                &mut state,
                                format!(
                                    "Terminal input flush failed · {written} of {total} bytes written ({kind:?}: {reason})"
                                ),
                            );
                        } else {
                            push_feedback(
                                &mut state,
                                format!(
                                    "Terminal input failed · {written} of {total} bytes delivered ({kind:?}: {reason})"
                                ),
                            );
                        }
                    }
                    if let Some(completion) = completion {
                        completion.complete(InputOutcome::Failed {
                            written,
                            total,
                            reason: format!("{kind:?}: {reason}"),
                        });
                    }
                }
            }
        }
    }
    shared.wake.notify_all();
}

struct WriteReport {
    written: usize,
    write_error: Option<io::Error>,
    flush_error: Option<io::Error>,
}

/// Existing write boundary: loop over partial writes, retry `Interrupted`,
/// record only the confirmed written prefix of each segment, then flush even
/// after a write error. Callers surface the write error in preference to a
/// flush error.
fn write_segments(
    writer: &mut dyn Write,
    segments: &[InputSegment],
    recorder: Option<&TerminalRecorderHandle>,
) -> WriteReport {
    let mut written = 0usize;
    let mut write_error = None;
    for segment in segments {
        let bytes = &segment.bytes;
        let mut segment_written = 0usize;
        while segment_written < bytes.len() {
            match writer.write(&bytes[segment_written..]) {
                Ok(0) => {
                    write_error = Some(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "failed to write whole input buffer",
                    ));
                    break;
                }
                Ok(count) => {
                    let count = count.min(bytes.len() - segment_written);
                    segment_written += count;
                    written += count;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    write_error = Some(error);
                    break;
                }
            }
        }
        if segment_written > 0 {
            if let Some(recorder) = recorder {
                recorder.record_input(segment.origin, &bytes[..segment_written]);
            }
        }
        if write_error.is_some() {
            break;
        }
    }
    let flush_error = writer.flush().err();
    WriteReport {
        written,
        write_error,
        flush_error,
    }
}

#[cfg(test)]
pub(super) fn write_to_pty(
    writer: &mut dyn Write,
    bytes: &[u8],
    origin: InputOrigin,
    recorder: &TerminalRecorderHandle,
) -> io::Result<()> {
    let segments = [InputSegment {
        origin,
        bytes: bytes.to_vec(),
    }];
    let report = write_segments(writer, &segments, Some(recorder));
    match report.write_error {
        Some(error) => Err(error),
        None => match report.flush_error {
            Some(error) => Err(error),
            None => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests;
