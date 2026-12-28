//! Background recorded-session loading.
//!
//! One bounded scheduler owns all loading workers. Workers reuse the existing
//! `Playback` ingestion path and the canonical projection builder, returning
//! owned prepared resources through one channel. The UI thread only registers
//! records, drains progress/results and performs atomic installation.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::catalog::{self, RecordingFingerprint};
use super::workspace::{Projection, SessionId};
use crate::session::playback::{LoadError, LoadProgress, Playback};
use crate::session::Session;

const MAX_WORKERS: usize = 2;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LoadPhase {
    Queued,
    Reading { processed: u64, total: u64 },
    Interpreting { processed: u64, total: u64 },
    PreparingProjection,
    Ready,
    Failed(String),
    Cancelled,
}

pub(crate) struct PreparedRecording {
    pub(crate) playback: Playback,
    pub(crate) snapshot: Session,
    pub(crate) projection: Projection,
}

pub(crate) enum LoadResult {
    Ready(PreparedRecording),
    Failed(String),
    Cancelled,
}

pub(crate) enum LoaderEvent {
    Progress {
        request: u64,
        session: SessionId,
        phase: LoadPhase,
    },
    Finished {
        request: u64,
        session: SessionId,
        result: LoadResult,
    },
    CatalogCount {
        request: u64,
        path: PathBuf,
        fingerprint: RecordingFingerprint,
        rounds: Option<usize>,
    },
}

enum JobKind {
    Load { session: SessionId, adapter: String },
    CatalogCount { fingerprint: RecordingFingerprint },
}

struct Job {
    kind: JobKind,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    started: bool,
    #[cfg(test)]
    gate: Option<Arc<LoadGate>>,
    #[cfg(test)]
    panic_stage: Option<LoadGateStage>,
}

enum WorkerWork {
    Load { session: SessionId, adapter: String },
    Count { fingerprint: RecordingFingerprint },
}

pub(crate) struct SessionLoader {
    tx: Sender<LoaderEvent>,
    rx: Receiver<LoaderEvent>,
    next_request: u64,
    jobs: BTreeMap<u64, Job>,
    queue: VecDeque<u64>,
    active: usize,
    #[cfg(test)]
    next_gate: Option<Arc<LoadGate>>,
    #[cfg(test)]
    next_panic_stage: Option<LoadGateStage>,
    #[cfg(test)]
    fail_next_spawn: bool,
}

impl Default for SessionLoader {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            next_request: 1,
            jobs: BTreeMap::new(),
            queue: VecDeque::new(),
            active: 0,
            #[cfg(test)]
            next_gate: None,
            #[cfg(test)]
            next_panic_stage: None,
            #[cfg(test)]
            fail_next_spawn: false,
        }
    }
}

impl Drop for SessionLoader {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

impl SessionLoader {
    pub(crate) fn reserve_request(&mut self) -> u64 {
        let id = self.next_request;
        self.next_request = self.next_request.wrapping_add(1);
        id
    }

    pub(crate) fn submit(
        &mut self,
        request: u64,
        session: SessionId,
        adapter: String,
        path: PathBuf,
    ) {
        #[cfg(test)]
        let gate = self.next_gate.take();
        #[cfg(test)]
        let panic_stage = self.next_panic_stage.take();
        self.jobs.insert(
            request,
            Job {
                kind: JobKind::Load { session, adapter },
                path,
                cancel: Arc::new(AtomicBool::new(false)),
                done: Arc::new(AtomicBool::new(false)),
                started: false,
                #[cfg(test)]
                gate,
                #[cfg(test)]
                panic_stage,
            },
        );
        self.queue.push_back(request);
        self.start_queued();
    }

    pub(crate) fn submit_catalog_count(
        &mut self,
        request: u64,
        path: PathBuf,
        fingerprint: RecordingFingerprint,
    ) {
        self.jobs.insert(
            request,
            Job {
                kind: JobKind::CatalogCount { fingerprint },
                path,
                cancel: Arc::new(AtomicBool::new(false)),
                done: Arc::new(AtomicBool::new(false)),
                started: false,
                #[cfg(test)]
                gate: None,
                #[cfg(test)]
                panic_stage: None,
            },
        );
        self.queue.push_back(request);
        self.start_queued();
    }

    fn start_queued(&mut self) {
        while self.active < MAX_WORKERS {
            let Some(request) = self.queue.pop_front() else {
                break;
            };
            let Some(job) = self.jobs.get_mut(&request) else {
                continue;
            };
            if job.cancel.load(Ordering::Relaxed) {
                job.done.store(true, Ordering::Release);
                let event = match &job.kind {
                    JobKind::Load { session, .. } => LoaderEvent::Finished {
                        request,
                        session: *session,
                        result: LoadResult::Cancelled,
                    },
                    JobKind::CatalogCount { fingerprint } => LoaderEvent::CatalogCount {
                        request,
                        path: job.path.clone(),
                        fingerprint: *fingerprint,
                        rounds: None,
                    },
                };
                let _ = self.tx.send(event);
                continue;
            }
            let path = job.path.clone();
            let cancel = job.cancel.clone();
            let done = job.done.clone();
            let work = match &job.kind {
                JobKind::Load { session, adapter } => WorkerWork::Load {
                    session: *session,
                    adapter: adapter.clone(),
                },
                JobKind::CatalogCount { fingerprint } => WorkerWork::Count {
                    fingerprint: *fingerprint,
                },
            };
            #[cfg(test)]
            let gate = job.gate.clone();
            #[cfg(not(test))]
            let gate = ();
            #[cfg(test)]
            let panic_stage = job.panic_stage;
            #[cfg(not(test))]
            let panic_stage = ();
            let tx = self.tx.clone();
            job.started = true;
            self.active += 1;
            #[cfg(test)]
            let fail_next_spawn = std::mem::take(&mut self.fail_next_spawn);
            #[cfg(not(test))]
            let fail_next_spawn = false;
            let spawned = if fail_next_spawn {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "injected session loading worker spawn failure",
                ))
            } else {
                match &work {
                    WorkerWork::Load { session, adapter } => spawn_session_worker(
                        request,
                        *session,
                        adapter.clone(),
                        path.clone(),
                        cancel,
                        done,
                        gate,
                        panic_stage,
                        tx,
                    ),
                    WorkerWork::Count { fingerprint } => spawn_catalog_count_worker(
                        request,
                        path.clone(),
                        *fingerprint,
                        cancel,
                        done,
                        tx,
                    ),
                }
            };
            if let Err(error) = spawned {
                self.active = self.active.saturating_sub(1);
                if let Some(job) = self.jobs.get_mut(&request) {
                    job.started = false;
                    job.done.store(true, Ordering::Release);
                }
                let event = match work {
                    WorkerWork::Load { session, .. } => LoaderEvent::Finished {
                        request,
                        session,
                        result: LoadResult::Failed(format!(
                            "cannot start session loading worker: {error}"
                        )),
                    },
                    WorkerWork::Count { fingerprint } => LoaderEvent::CatalogCount {
                        request,
                        path,
                        fingerprint,
                        rounds: None,
                    },
                };
                let _ = self.tx.send(event);
            }
        }
    }

    pub(crate) fn poll(&mut self) -> Vec<LoaderEvent> {
        let mut events = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(event) => {
                    let terminal = match &event {
                        LoaderEvent::Finished { request, .. }
                        | LoaderEvent::CatalogCount { request, .. } => Some(*request),
                        LoaderEvent::Progress { .. } => None,
                    };
                    if let Some(request) = terminal {
                        if let Some(job) = self.jobs.remove(&request) {
                            if job.started {
                                self.active = self.active.saturating_sub(1);
                            }
                        }
                    }
                    events.push(event);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    for (request, job) in std::mem::take(&mut self.jobs) {
                        if job.started {
                            self.active = self.active.saturating_sub(1);
                        }
                        let event = match job.kind {
                            JobKind::Load { session, .. } => LoaderEvent::Finished {
                                request,
                                session,
                                result: LoadResult::Failed(
                                    "session loading worker stopped unexpectedly".into(),
                                ),
                            },
                            JobKind::CatalogCount { fingerprint } => LoaderEvent::CatalogCount {
                                request,
                                path: job.path,
                                fingerprint,
                                rounds: None,
                            },
                        };
                        events.push(event);
                    }
                    self.queue.clear();
                    break;
                }
            }
        }
        self.start_queued();
        events
    }

    pub(crate) fn cancel(&mut self, request: u64) {
        let Some(job) = self.jobs.get_mut(&request) else {
            return;
        };
        job.cancel.store(true, Ordering::Relaxed);
        if job.started {
            return;
        }
        self.queue.retain(|id| *id != request);
        job.done.store(true, Ordering::Release);
        let event = match &job.kind {
            JobKind::Load { session, .. } => LoaderEvent::Finished {
                request,
                session: *session,
                result: LoadResult::Cancelled,
            },
            JobKind::CatalogCount { fingerprint } => LoaderEvent::CatalogCount {
                request,
                path: job.path.clone(),
                fingerprint: *fingerprint,
                rounds: None,
            },
        };
        self.jobs.remove(&request);
        let _ = self.tx.send(event);
    }

    pub(crate) fn cancel_all(&mut self) {
        for job in self.jobs.values_mut() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        for request in self.queue.drain(..) {
            if let Some(job) = self.jobs.remove(&request) {
                job.done.store(true, Ordering::Release);
            }
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        !self.jobs.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn active_workers(&self) -> usize {
        self.active
    }

    #[cfg(test)]
    pub(crate) fn job_count(&self) -> usize {
        self.jobs.len()
    }

    #[cfg(test)]
    pub(crate) fn arm_gate(&mut self, gate: Arc<LoadGate>) {
        self.next_gate = Some(gate);
    }

    #[cfg(test)]
    pub(crate) fn arm_panic(&mut self, stage: LoadGateStage) {
        self.next_panic_stage = Some(stage);
    }

    #[cfg(test)]
    pub(crate) fn arm_spawn_failure(&mut self) {
        self.fail_next_spawn = true;
    }

    #[cfg(test)]
    pub(crate) fn tokens(&self, session: SessionId) -> Option<(Arc<AtomicBool>, Arc<AtomicBool>)> {
        self.jobs
            .values()
            .find(|job| matches!(job.kind, JobKind::Load { session: id, .. } if id == session))
            .map(|job| (job.cancel.clone(), job.done.clone()))
    }
}

#[cfg(test)]
type WorkerGate = Option<Arc<LoadGate>>;
#[cfg(not(test))]
type WorkerGate = ();

#[cfg(test)]
type WorkerPanic = Option<LoadGateStage>;
#[cfg(not(test))]
type WorkerPanic = ();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadGateStage {
    BeforeProjection,
    BeforeResult,
}

#[cfg(test)]
fn gate_pause(gate: &WorkerGate, stage: LoadGateStage) {
    if let Some(gate) = gate {
        if gate.stage == stage {
            gate.pause();
        }
    }
}

#[cfg(not(test))]
fn gate_pause(_gate: &WorkerGate, _stage: LoadGateStage) {}

#[cfg(test)]
fn panic_injected(stage: LoadGateStage, panic_stage: WorkerPanic) {
    if panic_stage == Some(stage) {
        panic!("injected session loading worker panic at {stage:?}");
    }
}

#[cfg(not(test))]
fn panic_injected(_stage: LoadGateStage, _panic_stage: WorkerPanic) {}

fn panic_failure_message(payload: Box<dyn std::any::Any + Send>) -> String {
    let detail = if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        String::new()
    };
    let mut cleaned = String::new();
    for ch in detail.chars() {
        if cleaned.len() >= 200 {
            cleaned.push('…');
            break;
        }
        if ch.is_control() || ch.is_whitespace() {
            if !cleaned.is_empty() && !cleaned.ends_with(' ') {
                cleaned.push(' ');
            }
        } else {
            cleaned.push(ch);
        }
    }
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "session loading worker panicked; recording was not installed".into()
    } else {
        format!("session loading worker panicked: {cleaned}; recording was not installed")
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_session_worker(
    request: u64,
    session: SessionId,
    adapter: String,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    gate: WorkerGate,
    panic_stage: WorkerPanic,
    tx: Sender<LoaderEvent>,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("session-load".into())
        .spawn(move || {
            let worker_tx = tx.clone();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                worker(
                    request,
                    session,
                    adapter,
                    path,
                    cancel,
                    gate,
                    panic_stage,
                    worker_tx,
                )
            }));
            let result = match outcome {
                Ok(result) => result,
                Err(payload) => LoadResult::Failed(panic_failure_message(payload)),
            };
            let _ = tx.send(LoaderEvent::Finished {
                request,
                session,
                result,
            });
            done.store(true, Ordering::Release);
        })
}

fn spawn_catalog_count_worker(
    request: u64,
    path: PathBuf,
    fingerprint: RecordingFingerprint,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    tx: Sender<LoaderEvent>,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("catalog-count".into())
        .spawn(move || {
            let rounds = if cancel.load(Ordering::Relaxed) {
                None
            } else {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    catalog::recording_round_count("codex", &path)
                }))
                .unwrap_or(None)
            };
            let _ = tx.send(LoaderEvent::CatalogCount {
                request,
                path,
                fingerprint,
                rounds,
            });
            done.store(true, Ordering::Release);
        })
}

fn worker(
    request: u64,
    session: SessionId,
    adapter: String,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    gate: WorkerGate,
    panic_stage: WorkerPanic,
    tx: Sender<LoaderEvent>,
) -> LoadResult {
    let mut last_progress = Instant::now() - PROGRESS_INTERVAL;
    let mut send_progress = |phase: LoadPhase, force: bool| {
        let now = Instant::now();
        if !force && now.duration_since(last_progress) < PROGRESS_INTERVAL {
            return;
        }
        last_progress = now;
        let _ = tx.send(LoaderEvent::Progress {
            request,
            session,
            phase,
        });
    };
    if cancel.load(Ordering::Relaxed) {
        return LoadResult::Cancelled;
    }
    send_progress(
        LoadPhase::Reading {
            processed: 0,
            total: 0,
        },
        true,
    );
    let loaded =
        Playback::load_controlled(&adapter, &path, &cancel, &mut |progress| match progress {
            LoadProgress::Reading { bytes, total } => send_progress(
                LoadPhase::Reading {
                    processed: bytes,
                    total,
                },
                bytes == 0 || bytes == total,
            ),
            LoadProgress::Interpreting { bytes, total } => send_progress(
                LoadPhase::Interpreting {
                    processed: bytes,
                    total,
                },
                bytes == total,
            ),
        });
    if cancel.load(Ordering::Relaxed) {
        return LoadResult::Cancelled;
    }
    let (playback, snapshot) = match loaded {
        Ok(loaded) => loaded,
        Err(LoadError::Cancelled) => return LoadResult::Cancelled,
        Err(LoadError::Io(error)) => {
            return LoadResult::Failed(format!("{}: {error}", path.display()));
        }
    };
    if snapshot.activities.is_empty() {
        return LoadResult::Failed(format!(
            "no {adapter} activities found ({} diagnostics), check the file and adapter",
            snapshot.diagnostics.len()
        ));
    }
    send_progress(LoadPhase::PreparingProjection, true);
    gate_pause(&gate, LoadGateStage::BeforeProjection);
    panic_injected(LoadGateStage::BeforeProjection, panic_stage);
    if cancel.load(Ordering::Relaxed) {
        return LoadResult::Cancelled;
    }
    let projection = Projection::build(&snapshot);
    if cancel.load(Ordering::Relaxed) {
        return LoadResult::Cancelled;
    }
    gate_pause(&gate, LoadGateStage::BeforeResult);
    panic_injected(LoadGateStage::BeforeResult, panic_stage);
    LoadResult::Ready(PreparedRecording {
        playback,
        snapshot,
        projection,
    })
}

#[cfg(test)]
pub(crate) struct LoadGate {
    stage: LoadGateStage,
    state: std::sync::Mutex<GateState>,
    cv: std::sync::Condvar,
}

#[cfg(test)]
struct GateState {
    reached: bool,
    released: bool,
}

#[cfg(test)]
impl LoadGate {
    pub(crate) fn new(stage: LoadGateStage) -> Self {
        Self {
            stage,
            state: std::sync::Mutex::new(GateState {
                reached: false,
                released: false,
            }),
            cv: std::sync::Condvar::new(),
        }
    }

    fn pause(&self) {
        let mut state = self.state.lock().unwrap();
        state.reached = true;
        self.cv.notify_all();
        while !state.released {
            state = self.cv.wait(state).unwrap();
        }
    }

    pub(crate) fn wait_reached(&self) {
        let mut state = self.state.lock().unwrap();
        while !state.reached {
            state = self.cv.wait(state).unwrap();
        }
    }

    pub(crate) fn release(&self) {
        let mut state = self.state.lock().unwrap();
        state.released = true;
        self.cv.notify_all();
    }
}

impl super::App {
    /// Poll loader events and update loading records. Successful results are
    /// installed atomically and reindexed without rebuilding projections.
    pub(crate) fn poll_loading(&mut self) -> bool {
        let events = self.loader.poll();
        let mut changed = false;
        for event in events {
            match event {
                LoaderEvent::Progress {
                    request,
                    session,
                    phase,
                } => {
                    if self.ws.set_load_phase(session, request, phase) {
                        changed = true;
                    }
                }
                LoaderEvent::Finished {
                    request,
                    session,
                    result,
                } => {
                    changed = true;
                    match result {
                        LoadResult::Ready(prepared) => {
                            self.ws.set_load_phase(session, request, LoadPhase::Ready);
                            self.install_prepared_session(session, request, prepared);
                        }
                        LoadResult::Failed(message) => {
                            self.ws
                                .set_load_phase(session, request, LoadPhase::Failed(message));
                        }
                        LoadResult::Cancelled => {
                            self.ws
                                .set_load_phase(session, request, LoadPhase::Cancelled);
                        }
                    }
                }
                LoaderEvent::CatalogCount {
                    path,
                    fingerprint,
                    rounds,
                    ..
                } => {
                    changed |= self.apply_catalog_count(&path, fingerprint, rounds);
                }
            }
        }
        if self.reconcile_loading_consumers() {
            changed = true;
        }
        changed
    }

    /// Cancel active loads whose record no longer has any open Session view.
    pub(crate) fn reconcile_loading_consumers(&mut self) -> bool {
        let candidates: Vec<(SessionId, u64)> = self
            .ws
            .get_all_loading()
            .into_iter()
            .filter(|(_, loading)| loading.is_active())
            .map(|(id, loading)| (id, loading.request))
            .collect();
        let mut changed = false;
        for (id, request) in candidates {
            let consumed = self
                .win
                .views
                .ids()
                .any(|view| self.win.views.get(view).session == Some(id));
            if !consumed {
                self.loader.cancel(request);
                if self.ws.cancel_loading(id, request) {
                    changed = true;
                }
            }
        }
        changed
    }

    pub(crate) fn loading_busy(&self) -> bool {
        self.loader.is_busy()
            || self
                .ws
                .get_all_loading()
                .into_iter()
                .any(|(_, loading)| loading.is_active())
    }

    #[cfg(test)]
    pub(crate) fn arm_loading_gate(&mut self, gate: Arc<LoadGate>) {
        self.loader.arm_gate(gate);
    }

    #[cfg(test)]
    pub(crate) fn loading_tokens(
        &self,
        session: SessionId,
    ) -> Option<(Arc<AtomicBool>, Arc<AtomicBool>)> {
        self.loader.tokens(session)
    }

    #[cfg(test)]
    pub(crate) fn active_loading_workers(&self) -> usize {
        self.loader.active_workers()
    }

    #[cfg(test)]
    pub(crate) fn loading_job_count(&self) -> usize {
        self.loader.job_count()
    }
}
