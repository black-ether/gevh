//! Follow one append-only recording. Only the owner knows when EOF is permanent.
use super::{io, File, Ingestor, PathBuf, Read, Session};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(not(test))]
use std::sync::LazyLock;

const POLL: Duration = Duration::from_millis(150);

#[cfg(unix)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok((m.dev(), m.ino()))
}

#[cfg(windows)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: file owns a valid handle for the call, which initializes info on success.
    let info = unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
            return Err(io::Error::last_os_error());
        }
        info.assume_init()
    };
    Ok((
        info.dwVolumeSerialNumber.into(),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

struct Stream {
    file: File,
    path: PathBuf,
    offset: u64,
    input: Ingestor,
    pending: Vec<u8>,
    retry: Option<Instant>,
}

impl Stream {
    fn open(adapter: &str, path: PathBuf) -> io::Result<Self> {
        let file = File::open(&path)?;
        let input = Ingestor::new(adapter, &path)?;
        Ok(Self {
            file,
            path,
            offset: 0,
            input,
            pending: vec![],
            retry: None,
        })
    }

    // Return true when there is another batch to drain without waiting.
    fn batch(&mut self, exiting: bool) -> io::Result<bool> {
        let current = File::open(&self.path)?;
        if identity(&current)? != identity(&self.file)? {
            return Err(io::Error::other("recording replaced"));
        }
        let len = current.metadata()?.len();
        if len < self.offset {
            return Err(io::Error::other("recording truncated"));
        }
        if self.pending.is_empty() && len > self.offset {
            self.pending
                .resize((len - self.offset).min(65536) as usize, 0);
            let n = self.file.read(&mut self.pending)?;
            if n == 0 {
                return Err(io::Error::other("unexpected recording EOF"));
            }
            self.pending.truncate(n);
            self.offset += n as u64;
        }
        if let Some(since) = self.retry {
            if exiting || since.elapsed() >= Duration::from_secs(3) {
                // Commit only this record with the ordinary missing-evidence semantics.
                self.input.push(b"\n");
                self.pending.remove(0);
                self.retry = None;
            }
        }
        let n = self.input.feed(&self.pending, !exiting);
        self.pending.drain(..n);
        if !self.pending.is_empty() {
            self.retry.get_or_insert_with(Instant::now);
            return Ok(exiting);
        }
        self.retry = None;
        Ok(self.offset < len)
    }
}

/// One immutable snapshot with its prepared projection and worker revision.
///
/// `revision` is monotonic within one live reader lifecycle, so the UI can
/// reject stale or out-of-order prepared results before installation.
pub struct PreparedSnapshot<P> {
    pub snapshot: Session,
    pub prepared: P,
    pub revision: u64,
}

pub enum Update<P = ()> {
    Snapshot(PreparedSnapshot<P>),
    Finished(PreparedSnapshot<P>, bool),
    Error(io::Error),
}

enum RawJob {
    Snapshot {
        snapshot: Session,
        revision: u64,
    },
    Finished {
        snapshot: Session,
        revision: u64,
        partial: bool,
    },
    Error {
        error: io::Error,
    },
}

impl RawJob {
    fn is_terminal(&self) -> bool {
        !matches!(self, Self::Snapshot { .. })
    }
}

struct MailboxState {
    pending: Option<RawJob>,
    closed: bool,
    cancelled: bool,
}

/// One-slot latest-wins handoff from the reader/ingestion worker to the
/// projection preparation worker. Pending work is strictly bounded by one job;
/// a terminal final/error job is never replaced by an ordinary snapshot.
struct Mailbox {
    state: Mutex<MailboxState>,
    cv: Condvar,
}

impl Mailbox {
    fn new() -> Self {
        Self {
            state: Mutex::new(MailboxState {
                pending: None,
                closed: false,
                cancelled: false,
            }),
            cv: Condvar::new(),
        }
    }

    fn send_latest(&self, job: RawJob) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.cancelled
            || state.closed
            || state.pending.as_ref().is_some_and(RawJob::is_terminal)
        {
            return false;
        }
        state.pending = Some(job);
        self.cv.notify_one();
        true
    }

    fn send_terminal(&self, job: RawJob) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.cancelled
            || state.closed
            || state.pending.as_ref().is_some_and(RawJob::is_terminal)
        {
            return false;
        }
        state.pending = Some(job);
        self.cv.notify_one();
        true
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        self.cv.notify_all();
    }

    fn cancel(&self) {
        let mut state = self.state.lock().unwrap();
        state.cancelled = true;
        state.closed = true;
        self.cv.notify_all();
    }

    fn take(&self, cancel: &AtomicBool) -> Option<RawJob> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.cancelled || cancel.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(job) = state.pending.take() {
                return Some(job);
            }
            if state.closed {
                return None;
            }
            state = self.cv.wait(state).unwrap();
        }
    }

    fn discard_pending(&self) {
        let pending = {
            let mut state = self.state.lock().unwrap();
            state.pending.take()
        };
        drop(pending);
    }
}

/// Hard process/application-wide cap on occupied live worker-group
/// reservations. One reservation covers one live reader's ingestion and
/// projection worker lifetimes. It is occupied from admission through worker
/// exit, including after cancellation/removal while either worker is still
/// running, so active, starting and retiring groups are bounded together and
/// repeated removal/reopening cannot bypass the bound. Exhaustion fails new
/// live registration/follow with an observable error and existing discovery
/// retry behavior; no separate user-facing capacity control is required.
pub(crate) const MAX_LIVE_WORKER_GROUPS: usize = 32;

#[derive(Debug)]
pub(crate) struct LiveWorkerLimitError {
    limit: usize,
    live: usize,
}

impl std::fmt::Display for LiveWorkerLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "live session worker limit reached ({}/{} live session worker groups); wait for retired live sessions to finish preparation before following another recording",
            self.live, self.limit
        )
    }
}

impl std::error::Error for LiveWorkerLimitError {}

struct LiveReservationState {
    pending_workers: usize,
    live_workers: usize,
}

struct LiveRegistryState {
    live: usize,
    next_id: u64,
    reservations: BTreeMap<u64, LiveReservationState>,
}

struct LiveWorkerRegistry {
    limit: usize,
    state: Mutex<LiveRegistryState>,
    reclaim: Condvar,
}

fn registry_lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl LiveWorkerRegistry {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            state: Mutex::new(LiveRegistryState {
                live: 0,
                next_id: 1,
                reservations: BTreeMap::new(),
            }),
            reclaim: Condvar::new(),
        }
    }

    fn acquire(&self, pending_workers: usize) -> Result<u64, LiveWorkerLimitError> {
        let mut state = registry_lock(&self.state);
        if state.live >= self.limit {
            return Err(LiveWorkerLimitError {
                limit: self.limit,
                live: state.live,
            });
        }
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1).max(1);
        state.live += 1;
        state.reservations.insert(
            id,
            LiveReservationState {
                pending_workers,
                live_workers: 0,
            },
        );
        Ok(id)
    }

    fn claim(self: &Arc<Self>, reservation_id: u64) -> Option<LiveWorkerGuard> {
        let mut state = registry_lock(&self.state);
        let reservation = state.reservations.get_mut(&reservation_id)?;
        if reservation.pending_workers == 0 {
            return None;
        }
        reservation.pending_workers -= 1;
        reservation.live_workers += 1;
        Some(LiveWorkerGuard {
            registry: Arc::clone(self),
            reservation_id,
        })
    }

    fn cancel_pending(&self, reservation_id: u64, count: usize) {
        let mut state = registry_lock(&self.state);
        let mut release = false;
        if let Some(reservation) = state.reservations.get_mut(&reservation_id) {
            reservation.pending_workers = reservation.pending_workers.saturating_sub(count);
            release = reservation.pending_workers == 0 && reservation.live_workers == 0;
        }
        if release {
            state.reservations.remove(&reservation_id);
            state.live = state.live.saturating_sub(1);
            self.reclaim.notify_all();
        }
    }

    fn worker_exit(&self, reservation_id: u64) {
        let mut state = registry_lock(&self.state);
        let mut release = false;
        if let Some(reservation) = state.reservations.get_mut(&reservation_id) {
            reservation.live_workers = reservation.live_workers.saturating_sub(1);
            release = reservation.pending_workers == 0 && reservation.live_workers == 0;
        }
        if release {
            state.reservations.remove(&reservation_id);
            state.live = state.live.saturating_sub(1);
            self.reclaim.notify_all();
        }
    }

    #[cfg(test)]
    fn snapshot(&self) -> (usize, usize, usize) {
        let state = registry_lock(&self.state);
        (
            state.live,
            state.reservations.values().map(|r| r.pending_workers).sum(),
            state.reservations.values().map(|r| r.live_workers).sum(),
        )
    }

    #[cfg(test)]
    fn wait_for_empty(&self, timeout: Duration) -> bool {
        self.wait_for_at_most(0, timeout)
    }

    #[cfg(test)]
    fn wait_for_at_most(&self, limit: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = registry_lock(&self.state);
        while state.live > limit {
            let now = Instant::now();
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
static GLOBAL_LIVE_WORKERS: LazyLock<Arc<LiveWorkerRegistry>> =
    LazyLock::new(|| Arc::new(LiveWorkerRegistry::new(MAX_LIVE_WORKER_GROUPS)));

#[cfg(test)]
thread_local! {
    // Each test gets its own default registry on its test thread so parallel
    // tests cannot exhaust the production process-wide worker-group cap.
    static TEST_DEFAULT_LIVE_REGISTRY: Arc<LiveWorkerRegistry> =
        Arc::new(LiveWorkerRegistry::new(MAX_LIVE_WORKER_GROUPS));
    static TEST_LIVE_REGISTRY: std::cell::RefCell<Option<Arc<LiveWorkerRegistry>>> =
        const { std::cell::RefCell::new(None) };
    static FAIL_LIVE_SPAWN_AT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static LIVE_SPAWN_ATTEMPT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn active_live_registry() -> Arc<LiveWorkerRegistry> {
    if let Some(registry) = TEST_LIVE_REGISTRY.with(|slot| slot.borrow().clone()) {
        return registry;
    }
    TEST_DEFAULT_LIVE_REGISTRY.with(Arc::clone)
}

#[cfg(not(test))]
fn active_live_registry() -> Arc<LiveWorkerRegistry> {
    Arc::clone(&GLOBAL_LIVE_WORKERS)
}

#[cfg(test)]
pub(crate) struct LiveRegistryScope {
    registry: Arc<LiveWorkerRegistry>,
    previous: Option<Arc<LiveWorkerRegistry>>,
}

#[cfg(test)]
pub(crate) fn live_registry_scope(limit: usize) -> LiveRegistryScope {
    let registry = Arc::new(LiveWorkerRegistry::new(limit));
    let previous = TEST_LIVE_REGISTRY.with(|slot| slot.borrow_mut().replace(Arc::clone(&registry)));
    LiveRegistryScope { registry, previous }
}

#[cfg(test)]
impl LiveRegistryScope {
    /// `(occupied_groups, pending_workers, live_workers)`.
    pub(crate) fn snapshot(&self) -> (usize, usize, usize) {
        self.registry.snapshot()
    }

    pub(crate) fn wait_for_empty(&self, timeout: Duration) -> bool {
        self.registry.wait_for_empty(timeout)
    }

    pub(crate) fn wait_for_groups_at_most(&self, limit: usize, timeout: Duration) -> bool {
        self.registry.wait_for_at_most(limit, timeout)
    }
}

#[cfg(test)]
impl Drop for LiveRegistryScope {
    fn drop(&mut self) {
        TEST_LIVE_REGISTRY.with(|slot| {
            slot.borrow_mut().clone_from(&self.previous);
        });
    }
}

#[cfg(test)]
pub(crate) fn fail_live_worker_spawn_at(attempt: usize) {
    LIVE_SPAWN_ATTEMPT.with(|value| value.set(0));
    FAIL_LIVE_SPAWN_AT.with(|value| value.set(Some(attempt)));
}

#[cfg(test)]
fn take_fail_live_spawn() -> bool {
    LIVE_SPAWN_ATTEMPT.with(|attempt| {
        let next = attempt.get() + 1;
        attempt.set(next);
        FAIL_LIVE_SPAWN_AT.with(|fail_at| {
            let fail = fail_at.get() == Some(next);
            if fail {
                fail_at.set(None);
            }
            fail
        })
    })
}

struct LiveWorkerGuard {
    registry: Arc<LiveWorkerRegistry>,
    reservation_id: u64,
}

impl Drop for LiveWorkerGuard {
    fn drop(&mut self) {
        self.registry.worker_exit(self.reservation_id);
    }
}

struct LiveWorkerReservation {
    registry: Arc<LiveWorkerRegistry>,
    id: u64,
}

impl LiveWorkerReservation {
    fn acquire_global(pending_workers: usize) -> Result<Self, LiveWorkerLimitError> {
        let registry = active_live_registry();
        let id = registry.acquire(pending_workers)?;
        Ok(Self { registry, id })
    }

    fn claim_worker(&self) -> Option<LiveWorkerGuard> {
        self.registry.claim(self.id)
    }

    fn cancel_pending_workers(&self, count: usize) {
        self.registry.cancel_pending(self.id, count);
    }
}

/// One-slot prepared publication with cancellation linearized against writes:
/// after cancellation no further publication is accepted and unread prepared
/// values are never exposed, while the worker keeps ownership until it exits.
struct OutputState<P> {
    pending: Option<Update<P>>,
    cancelled: bool,
}

struct Output<P> {
    state: Mutex<OutputState<P>>,
}

impl<P> Output<P> {
    fn new() -> Self {
        Self {
            state: Mutex::new(OutputState {
                pending: None,
                cancelled: false,
            }),
        }
    }

    fn publish(&self, update: Update<P>) -> bool {
        let mut state = registry_lock(&self.state);
        if state.cancelled {
            return false;
        }
        state.pending = Some(update);
        true
    }

    fn take(&self) -> Option<Update<P>> {
        let mut state = self.state.try_lock().ok()?;
        if state.cancelled {
            return None;
        }
        state.pending.take()
    }

    fn cancel(&self) {
        let mut state = registry_lock(&self.state);
        state.cancelled = true;
    }
}

pub struct Reader<P = ()> {
    output: Arc<Output<P>>,
    mailbox: Arc<Mailbox>,
    cancel: Arc<AtomicBool>,
    finish: Option<mpsc::Sender<()>>,
    ingestion: Option<thread::JoinHandle<()>>,
    projection: Option<thread::JoinHandle<()>>,
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "recording preparation panicked".into()
    }
}

fn reclaim_finished_handle(worker: Option<thread::JoinHandle<()>>) {
    if let Some(worker) = worker {
        if worker.is_finished() {
            let _ = worker.join();
        }
        // An unfinished handle is dropped/detached; its own worker guard keeps
        // the reservation occupied until the thread actually exits.
    }
}

fn abort_start<P>(
    cancel: &AtomicBool,
    mailbox: &Mailbox,
    output: &Output<P>,
    finish: Option<mpsc::Sender<()>>,
    started: Option<thread::JoinHandle<()>>,
    reservation: &LiveWorkerReservation,
) {
    cancel.store(true, Ordering::SeqCst);
    mailbox.cancel();
    output.cancel();
    drop(finish);
    reclaim_finished_handle(started);
    reservation.cancel_pending_workers(2);
}

impl<P: Send + 'static> Reader<P> {
    /// Resolve once, allowing a managed child to create the file after startup.
    ///
    /// The existing `"recording"` worker keeps reading/ingesting and handoff
    /// cadence; a separate bounded `"recording-projections"` worker runs
    /// `prepare` over one latest-wins pending snapshot at a time. Snapshot and
    /// prepared value are transferred and installed together without another
    /// clone. Preparation panics publish an observable `Update::Error`.
    ///
    /// Startup reserves one bounded live worker group before spawning either
    /// worker. If either spawn fails, already-started work is cancelled and
    /// detached without waiting, publication is closed, and any still-running
    /// worker keeps the group reservation until it exits. Retirement cancels
    /// and detaches unfinished workers without joining them.
    pub fn start(
        adapter: &'static str,
        mut resolve: impl FnMut() -> io::Result<Option<PathBuf>> + Send + 'static,
        prepare: impl Fn(&Session) -> P + Send + 'static,
    ) -> io::Result<Self> {
        let reservation = LiveWorkerReservation::acquire_global(2)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let output = Arc::new(Output::<P>::new());
        let mailbox = Arc::new(Mailbox::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let (finish, rx) = mpsc::channel();
        let mut finish = Some(finish);

        let out = output.clone();
        let worker_mail = mailbox.clone();
        let worker_cancel = cancel.clone();
        let Some(projection_guard) = reservation.claim_worker() else {
            reservation.cancel_pending_workers(2);
            return Err(io::Error::other(
                "live worker reservation has no projection slot",
            ));
        };
        #[cfg(test)]
        if take_fail_live_spawn() {
            drop(projection_guard);
            abort_start(
                &cancel,
                &mailbox,
                &output,
                finish.take(),
                None,
                &reservation,
            );
            return Err(io::Error::other(
                "injected live projection worker spawn failure",
            ));
        }
        let projection = thread::Builder::new()
            .name("recording-projections".into())
            .spawn(move || {
                let _guard = projection_guard;
                let publish = |update: Update<P>| out.publish(update);
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    while let Some(job) = worker_mail.take(&worker_cancel) {
                        match job {
                            RawJob::Snapshot { snapshot, revision } => {
                                let prepared = prepare(&snapshot);
                                if !publish(Update::Snapshot(PreparedSnapshot {
                                    snapshot,
                                    prepared,
                                    revision,
                                })) {
                                    return;
                                }
                            }
                            RawJob::Finished {
                                snapshot,
                                revision,
                                partial,
                            } => {
                                let prepared = prepare(&snapshot);
                                let _ = publish(Update::Finished(
                                    PreparedSnapshot {
                                        snapshot,
                                        prepared,
                                        revision,
                                    },
                                    partial,
                                ));
                                return;
                            }
                            RawJob::Error { error } => {
                                if !worker_cancel.load(Ordering::SeqCst) {
                                    let _ = publish(Update::Error(error));
                                }
                                worker_cancel.store(true, Ordering::SeqCst);
                                return;
                            }
                        }
                    }
                }));
                if let Err(payload) = outcome {
                    if !worker_cancel.load(Ordering::SeqCst) {
                        let _ = publish(Update::Error(io::Error::other(format!(
                            "recording projection worker panicked: {}",
                            panic_message(payload)
                        ))));
                    }
                    worker_cancel.store(true, Ordering::SeqCst);
                }
                worker_mail.discard_pending();
                worker_mail.close();
            });
        let projection = match projection {
            Ok(worker) => worker,
            Err(error) => {
                let error =
                    io::Error::other(format!("cannot start live projection worker: {error}"));
                abort_start(
                    &cancel,
                    &mailbox,
                    &output,
                    finish.take(),
                    None,
                    &reservation,
                );
                return Err(error);
            }
        };

        let worker_mail = mailbox.clone();
        let worker_cancel = cancel.clone();
        let Some(ingestion_guard) = reservation.claim_worker() else {
            abort_start(
                &cancel,
                &mailbox,
                &output,
                finish.take(),
                Some(projection),
                &reservation,
            );
            return Err(io::Error::other(
                "live worker reservation has no ingestion slot",
            ));
        };
        #[cfg(test)]
        if take_fail_live_spawn() {
            drop(ingestion_guard);
            abort_start(
                &cancel,
                &mailbox,
                &output,
                finish.take(),
                Some(projection),
                &reservation,
            );
            return Err(io::Error::other(
                "injected live ingestion worker spawn failure",
            ));
        }
        let ingestion = thread::Builder::new()
            .name("recording".into())
            .spawn(move || {
                let _guard = ingestion_guard;
                let outcome =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> io::Result<()> {
                        let mut stream = None;
                        let mut exiting = false;
                        let mut delay = Duration::ZERO;
                        let mut published = None;
                        let mut last = Instant::now();
                        let mut revision = 0u64;
                        loop {
                            if worker_cancel.load(Ordering::SeqCst) {
                                return Ok(());
                            }
                            match rx.recv_timeout(delay) {
                                Ok(()) => exiting = true,
                                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                                Err(RecvTimeoutError::Timeout) => {}
                            }
                            if worker_cancel.load(Ordering::SeqCst) {
                                return Ok(());
                            }
                            delay = POLL;
                            if stream.is_none() {
                                if let Some(path) = resolve()? {
                                    stream = Some(Stream::open(adapter, path)?);
                                } else if exiting {
                                    return Err(io::Error::other("exited without recording"));
                                } else {
                                    continue;
                                }
                            }
                            let s = stream.as_mut().unwrap();
                            let more = s.batch(exiting)?;
                            if more {
                                delay = Duration::ZERO
                            }
                            if exiting && !more {
                                let partial = !s.input.tail.is_empty();
                                let snapshot = stream.take().unwrap().input.finish();
                                revision = revision.wrapping_add(1);
                                worker_mail.send_terminal(RawJob::Finished {
                                    snapshot,
                                    revision,
                                    partial,
                                });
                                return Ok(());
                            }
                            if published != Some(s.input.line) && (!more || last.elapsed() >= POLL)
                            {
                                let snapshot = s.input.snapshot().clone();
                                revision = revision.wrapping_add(1);
                                if !worker_mail.send_latest(RawJob::Snapshot { snapshot, revision })
                                {
                                    return Ok(());
                                }
                                published = Some(s.input.line);
                                last = Instant::now();
                            }
                        }
                    }));
                match outcome {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        worker_mail.send_terminal(RawJob::Error { error });
                    }
                    Err(payload) => {
                        worker_mail.send_terminal(RawJob::Error {
                            error: io::Error::other(format!(
                                "recording worker panicked: {}",
                                panic_message(payload)
                            )),
                        });
                    }
                }
                worker_mail.close();
            });
        let ingestion = match ingestion {
            Ok(worker) => worker,
            Err(error) => {
                let error =
                    io::Error::other(format!("cannot start live ingestion worker: {error}"));
                abort_start(
                    &cancel,
                    &mailbox,
                    &output,
                    finish.take(),
                    Some(projection),
                    &reservation,
                );
                return Err(error);
            }
        };
        Ok(Self {
            output,
            mailbox,
            cancel,
            finish,
            ingestion: Some(ingestion),
            projection: Some(projection),
        })
    }
}

impl<P> Reader<P> {
    pub fn finish(&self) {
        if let Some(tx) = &self.finish {
            let _ = tx.send(());
        }
    }
    pub fn take(&self) -> Option<Update<P>> {
        self.output.take()
    }

    /// Signal cancellation of both workers and release ownership of any
    /// completed handles. Unfinished workers are detached and retain their own
    /// resources plus the live worker-group reservation until actual exit.
    fn retire(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.mailbox.cancel();
        self.output.cancel();
        self.finish.take();
        reclaim_finished_handle(self.ingestion.take());
        reclaim_finished_handle(self.projection.take());
    }

    #[cfg(test)]
    fn pending_for_test(&self) -> bool {
        registry_lock(&self.output.state).pending.is_some()
    }
}

impl<P> Drop for Reader<P> {
    fn drop(&mut self) {
        self.retire();
    }
}

#[cfg(test)]
#[derive(Default)]
struct PrepareProbeState {
    calls: usize,
    blocked: bool,
    released: bool,
}

/// Deterministic blocked-preparation probe for tests. The outer handle
/// releases the gate on drop so a failed test cannot strand a worker forever.
#[cfg(test)]
pub(crate) struct PrepareProbe {
    shared: Arc<(Mutex<PrepareProbeState>, Condvar)>,
}

#[cfg(test)]
pub(crate) struct PrepareHook {
    shared: Arc<(Mutex<PrepareProbeState>, Condvar)>,
}

#[cfg(test)]
impl PrepareProbe {
    pub(crate) fn new() -> Self {
        Self {
            shared: Arc::new((Mutex::new(PrepareProbeState::default()), Condvar::new())),
        }
    }

    pub(crate) fn hook(&self) -> PrepareHook {
        PrepareHook {
            shared: Arc::clone(&self.shared),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PrepareProbeState> {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn wait_started(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        while !state.blocked {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .shared
                .1
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
        true
    }

    pub(crate) fn is_blocked(&self) -> bool {
        let state = self.lock();
        state.blocked && !state.released
    }

    pub(crate) fn calls(&self) -> usize {
        self.lock().calls
    }

    pub(crate) fn release(&self) {
        let mut state = self.lock();
        state.released = true;
        self.shared.1.notify_all();
    }
}

#[cfg(test)]
impl Drop for PrepareProbe {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
impl PrepareHook {
    pub(crate) fn block(&self) {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.calls += 1;
        state.blocked = true;
        cv.notify_all();
        while !state.released {
            state = cv
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        state.blocked = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    fn fixture(name: &str) -> (crate::temp::TestDir, PathBuf) {
        let dir = crate::temp::TestDir::new(name);
        let path = dir.join("events.jsonl");
        (dir, path)
    }
    #[test]
    fn growing() {
        let (_fixture, path) = fixture("growth");
        let base = std::path::Path::new("tests/fixtures/gev/direct");
        let text = fs::read_to_string(base.join("events.jsonl"))
            .unwrap()
            .replace("sample", "漢");
        let split = text.find('漢').unwrap() + 1;
        let mut file = File::create(&path).unwrap();
        file.write_all(&text.as_bytes()[..split]).unwrap();
        let mut s = Stream::open("gev", path.clone()).unwrap();
        for _ in 0..3 {
            assert!(!s.batch(false).unwrap());
            assert_eq!(s.input.line, 1);
        }
        file.write_all(&text.as_bytes()[split..]).unwrap();
        s.batch(false).unwrap();
        assert_eq!(s.input.line, 2);
        let dir = path.parent().unwrap().join("payloads");
        fs::create_dir(&dir).unwrap();
        for name in ["t1-r1-request.json", "t1-r1-response.json"] {
            fs::copy(base.join("payloads").join(name), dir.join(name)).unwrap();
            s.batch(false).unwrap();
            assert_eq!(s.input.snapshot().activities.len(), 1);
        }
        let result = s.input.finish();
        let expected = super::super::import("gev", &path).unwrap();
        assert_eq!(result.content, expected.content);
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
    #[test]
    fn cancel_and_read_failure() {
        let (_fixture, path) = fixture("failure");
        std::fs::write(&path, b"{}\n").unwrap();
        let start = || {
            let file = path.clone();
            Reader::start("gev", move || Ok(Some(file.clone())), |_| ()).unwrap()
        };
        let wait = |r: &Reader| {
            for _ in 0..200 {
                if let Some(update) = r.take() {
                    return update;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("reader timed out")
        };
        let r = start();
        assert!(matches!(wait(&r), Update::Snapshot(_)));
        drop(r);
        let r = start();
        assert!(matches!(wait(&r), Update::Snapshot(_)));
        fs::rename(&path, path.with_extension("old")).unwrap();
        assert!(matches!(wait(&r), Update::Error(_)));
    }

    #[test]
    #[ignore = "manual idle resource measurement"]
    fn idle_probe() {
        let path = std::path::PathBuf::from("tests/fixtures/gev/direct/events.jsonl");
        thread::sleep(Duration::from_secs(2));
        let r = Reader::start("gev", move || Ok(Some(path.clone())), |_| ()).unwrap();
        thread::sleep(Duration::from_secs(10));
        assert!(matches!(r.take(), Some(Update::Snapshot(_))));
        let start = Instant::now();
        drop(r);
        eprintln!("reader shutdown {:?}", start.elapsed());
        thread::sleep(Duration::from_secs(2));
    }

    #[test]
    fn changed_file() {
        for replace in [true, false] {
            let (_fixture, path) = fixture("change");
            fs::write(&path, b"{}\n").unwrap();
            let mut s = Stream::open("gev", path.clone()).unwrap();
            s.batch(false).unwrap();
            if replace {
                fs::rename(&path, path.with_extension("old")).unwrap();
                fs::write(&path, b"{}\n").unwrap();
            } else {
                fs::write(&path, b"").unwrap();
            }
            assert!(s.batch(false).is_err());
        }
    }

    #[test]
    fn prepared_snapshot_is_built_once_before_publication_and_latest_wins() {
        let (_fixture, path) = fixture("prepared-latest-wins");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        let lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
        let initial = lines[..2].concat();
        fs::write(&path, initial).unwrap();
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_path = path.clone();
        let worker_started = started.clone();
        let worker_release = release.clone();
        let worker_calls = calls.clone();
        let reader = Reader::<usize>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |session| {
                let n = worker_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    worker_started.store(true, std::sync::atomic::Ordering::SeqCst);
                    while !worker_release.load(std::sync::atomic::Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                session.raw_records.len()
            },
        )
        .unwrap();
        let wait_start = Instant::now();
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        // Append many records while the first preparation is still running.
        // The one-slot publication must not accumulate one pending update per
        // record; the next prepared revision carries the complete evidence.
        {
            let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
            for line in &lines[2..] {
                file.write_all(line.as_bytes()).unwrap();
            }
            file.flush().unwrap();
        }
        assert!(
            !reader.pending_for_test(),
            "nothing is published while the first preparation is in flight"
        );
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        let expect = super::super::import("codex", &path)
            .unwrap()
            .raw_records
            .len();
        let wait_start = Instant::now();
        loop {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            let built = calls.load(std::sync::atomic::Ordering::SeqCst);
            let has_latest = {
                let state = registry_lock(&reader.output.state);
                state.pending.as_ref().is_some_and(|update| {
                    matches!(
                        update,
                        Update::Snapshot(prepared)
                            if prepared.revision == 2
                                && prepared.snapshot.raw_records.len() == expect
                    )
                })
            };
            if built >= 2 && has_latest {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let update = reader.take().expect("latest prepared revision pending");
        match update {
            Update::Snapshot(prepared) => {
                assert_eq!(prepared.revision, 2);
                assert_eq!(prepared.prepared, expect);
                assert_eq!(prepared.snapshot.raw_records.len(), expect);
            }
            _ => panic!("expected snapshot update"),
        }
        assert!(
            reader.take().is_none(),
            "only one pending update is retained"
        );
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) <= 3,
            "many appended records must coalesce into bounded preparation work"
        );
        assert!(!reader.pending_for_test());
    }

    #[test]
    fn finish_during_preparation_delivers_final_prepared_revision() {
        let (_fixture, path) = fixture("prepared-finish");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        let lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
        fs::write(&path, lines[..2].concat()).unwrap();
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_path = path.clone();
        let worker_started = started.clone();
        let worker_release = release.clone();
        let worker_calls = calls.clone();
        let reader = Reader::<usize>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |session| {
                let n = worker_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    worker_started.store(true, std::sync::atomic::Ordering::SeqCst);
                    while !worker_release.load(std::sync::atomic::Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                session.raw_records.len()
            },
        )
        .unwrap();
        let wait_start = Instant::now();
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        {
            let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
            for line in &lines[2..] {
                file.write_all(line.as_bytes()).unwrap();
            }
            file.flush().unwrap();
        }
        reader.finish();
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        let expected = super::super::import("codex", &path)
            .unwrap()
            .raw_records
            .len();
        let mut last_revision = 0u64;
        let mut saw_final = false;
        let wait_start = Instant::now();
        while !saw_final {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            let Some(update) = reader.take() else {
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            match update {
                Update::Snapshot(prepared) => {
                    assert!(prepared.revision > last_revision);
                    last_revision = prepared.revision;
                }
                Update::Finished(prepared, partial) => {
                    assert!(!partial);
                    assert!(prepared.revision > last_revision);
                    assert_eq!(prepared.snapshot.raw_records.len(), expected);
                    assert_eq!(prepared.prepared, expected);
                    saw_final = true;
                }
                Update::Error(error) => panic!("unexpected error: {error}"),
            }
        }
        thread::sleep(Duration::from_millis(20));
        assert!(reader.take().is_none(), "finalization is terminal");
    }

    #[test]
    fn panicking_preparation_publishes_error_and_does_not_hang() {
        let (_fixture, path) = fixture("prepared-panic");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        fs::write(&path, text).unwrap();
        let reader_path = path.clone();
        let reader = Reader::<()>::start(
            "codex",
            move || Ok(Some(reader_path.clone())),
            |_| panic!("projection preparation failed"),
        )
        .unwrap();
        let wait_start = Instant::now();
        let error = loop {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            match reader.take() {
                Some(Update::Error(error)) => break error.to_string(),
                Some(_) => continue,
                None => thread::sleep(Duration::from_millis(1)),
            }
        };
        assert!(
            error.contains("panicked") && error.contains("projection preparation failed"),
            "unexpected error: {error}"
        );
        drop(reader);
    }

    #[test]
    fn drop_during_blocked_preparation_returns_then_releases_reservation_on_exit() {
        let scope = live_registry_scope(1);
        let (_fixture, path) = fixture("prepared-drop");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        fs::write(&path, text).unwrap();
        let probe = PrepareProbe::new();
        let hook = probe.hook();
        let worker_path = path.clone();
        let reader = Reader::<()>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |_| hook.block(),
        )
        .unwrap();
        assert!(probe.wait_started(Duration::from_secs(5)));
        let drop_start = Instant::now();
        drop(reader);
        let elapsed = drop_start.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "drop waited for blocked preparation: {elapsed:?}"
        );
        assert!(
            probe.is_blocked(),
            "preparation must still be blocked after reader retirement"
        );
        assert_eq!(
            scope.snapshot().0,
            1,
            "retired group keeps its reservation while the worker remains blocked"
        );
        probe.release();
        assert!(
            scope.wait_for_empty(Duration::from_secs(5)),
            "reservation not released after worker termination: {:?}",
            scope.snapshot()
        );
        assert_eq!(scope.snapshot(), (0, 0, 0));
        assert_eq!(probe.calls(), 1);
    }

    #[test]
    fn first_and_second_worker_spawn_failure_is_observable_and_leaks_nothing() {
        for fail_at in [1usize, 2] {
            let scope = live_registry_scope(2);
            let (_fixture, path) = fixture(&format!("prepared-spawn-{fail_at}"));
            let probe = PrepareProbe::new();
            let hook = probe.hook();
            let worker_path = path.clone();
            fail_live_worker_spawn_at(fail_at);
            let result = Reader::<()>::start(
                "codex",
                move || Ok(Some(worker_path.clone())),
                move |_| hook.block(),
            );
            let error = result.err().expect("startup failure must be observable");
            let message = error.to_string();
            assert!(
                message.contains("injected live") && message.contains("spawn failure"),
                "unexpected startup error: {message}"
            );
            assert!(
                scope.wait_for_empty(Duration::from_secs(5)),
                "startup failure leaked a worker reservation: {:?}",
                scope.snapshot()
            );
            assert_eq!(scope.snapshot(), (0, 0, 0));
            assert_eq!(probe.calls(), 0, "no preparation job should run");
        }
    }

    #[test]
    fn cancellation_racing_prepared_publication_suppresses_result() {
        let scope = live_registry_scope(1);
        let (_fixture, path) = fixture("prepared-cancel-snapshot");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        fs::write(&path, text).unwrap();
        let probe = PrepareProbe::new();
        let hook = probe.hook();
        let worker_path = path.clone();
        let mut reader = Reader::<usize>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |session| {
                hook.block();
                session.raw_records.len()
            },
        )
        .unwrap();
        assert!(probe.wait_started(Duration::from_secs(5)));
        reader.retire();
        assert!(reader.take().is_none());
        assert!(probe.is_blocked());
        assert_eq!(scope.snapshot().0, 1);
        probe.release();
        assert!(scope.wait_for_empty(Duration::from_secs(5)));
        assert!(
            reader.take().is_none(),
            "prepared result published after cancellation must not be observable"
        );
        assert_eq!(probe.calls(), 1);
    }

    #[test]
    fn cancellation_racing_final_publication_suppresses_finished() {
        let scope = live_registry_scope(1);
        let (_fixture, path) = fixture("prepared-cancel-final");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        fs::write(&path, text).unwrap();
        let probe = PrepareProbe::new();
        let hook = probe.hook();
        let worker_path = path.clone();
        let mut reader = Reader::<usize>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |session| {
                hook.block();
                session.raw_records.len()
            },
        )
        .unwrap();
        assert!(probe.wait_started(Duration::from_secs(5)));
        reader.finish();
        let wait_start = Instant::now();
        loop {
            let queued = {
                let state = reader.mailbox.state.lock().unwrap();
                matches!(state.pending, Some(RawJob::Finished { .. }))
            };
            if queued {
                break;
            }
            assert!(
                wait_start.elapsed() < Duration::from_secs(5),
                "final job was not queued while preparation stayed blocked"
            );
            thread::sleep(Duration::from_millis(1));
        }
        reader.retire();
        assert!(reader.take().is_none());
        assert!(probe.is_blocked());
        assert_eq!(scope.snapshot().0, 1);
        probe.release();
        assert!(scope.wait_for_empty(Duration::from_secs(5)));
        assert!(
            reader.take().is_none(),
            "final publication after cancellation must not be observable"
        );
        assert_eq!(probe.calls(), 1);
    }
}
