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
}

struct Job {
    request: u64,
    session: SessionId,
    adapter: String,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    started: bool,
    #[cfg(test)]
    gate: Option<Arc<LoadGate>>,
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
        self.jobs.insert(
            request,
            Job {
                request,
                session,
                adapter,
                path,
                cancel: Arc::new(AtomicBool::new(false)),
                done: Arc::new(AtomicBool::new(false)),
                started: false,
                #[cfg(test)]
                gate,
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
                let session = job.session;
                let _ = self.tx.send(LoaderEvent::Finished {
                    request,
                    session,
                    result: LoadResult::Cancelled,
                });
                continue;
            }
            let request = job.request;
            let session = job.session;
            let adapter = job.adapter.clone();
            let path = job.path.clone();
            let cancel = job.cancel.clone();
            let done = job.done.clone();
            #[cfg(test)]
            let gate = job.gate.clone();
            #[cfg(not(test))]
            let gate = ();
            let tx = self.tx.clone();
            job.started = true;
            self.active += 1;
            let spawned = thread::Builder::new()
                .name("session-load".into())
                .spawn(move || {
                    worker(
                        request,
                        session,
                        adapter,
                        path,
                        cancel,
                        done.clone(),
                        gate,
                        tx,
                    );
                    done.store(true, Ordering::Release);
                });
            if let Err(error) = spawned {
                self.active = self.active.saturating_sub(1);
                if let Some(job) = self.jobs.get_mut(&request) {
                    job.done.store(true, Ordering::Release);
                }
                let _ = self.tx.send(LoaderEvent::Finished {
                    request,
                    session,
                    result: LoadResult::Failed(format!(
                        "cannot start session loading worker: {error}"
                    )),
                });
            }
        }
    }

    pub(crate) fn poll(&mut self) -> Vec<LoaderEvent> {
        let mut events = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(event) => {
                    if let LoaderEvent::Finished { request, .. } = &event {
                        if let Some(job) = self.jobs.remove(request) {
                            if job.started {
                                self.active = self.active.saturating_sub(1);
                            }
                        }
                        events.push(event);
                    } else {
                        events.push(event);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    for (request, job) in std::mem::take(&mut self.jobs) {
                        if job.started {
                            self.active = self.active.saturating_sub(1);
                        }
                        events.push(LoaderEvent::Finished {
                            request,
                            session: job.session,
                            result: LoadResult::Failed(
                                "session loading worker stopped unexpectedly".into(),
                            ),
                        });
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
        if let Some(job) = self.jobs.get_mut(&request) {
            job.cancel.store(true, Ordering::Relaxed);
            if !job.started {
                self.queue.retain(|id| *id != request);
                job.done.store(true, Ordering::Release);
                let session = job.session;
                self.jobs.remove(&request);
                let _ = self.tx.send(LoaderEvent::Finished {
                    request,
                    session,
                    result: LoadResult::Cancelled,
                });
            }
        }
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
    pub(crate) fn tokens(&self, session: SessionId) -> Option<(Arc<AtomicBool>, Arc<AtomicBool>)> {
        self.jobs
            .values()
            .find(|job| job.session == session)
            .map(|job| (job.cancel.clone(), job.done.clone()))
    }
}

#[cfg(test)]
type WorkerGate = Option<Arc<LoadGate>>;
#[cfg(not(test))]
type WorkerGate = ();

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

fn worker(
    request: u64,
    session: SessionId,
    adapter: String,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    _done: Arc<AtomicBool>,
    gate: WorkerGate,
    tx: Sender<LoaderEvent>,
) {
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
        let _ = tx.send(LoaderEvent::Finished {
            request,
            session,
            result: LoadResult::Cancelled,
        });
        return;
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
        let _ = tx.send(LoaderEvent::Finished {
            request,
            session,
            result: LoadResult::Cancelled,
        });
        return;
    }
    let (playback, snapshot) = match loaded {
        Ok(loaded) => loaded,
        Err(LoadError::Cancelled) => {
            let _ = tx.send(LoaderEvent::Finished {
                request,
                session,
                result: LoadResult::Cancelled,
            });
            return;
        }
        Err(LoadError::Io(error)) => {
            let _ = tx.send(LoaderEvent::Finished {
                request,
                session,
                result: LoadResult::Failed(format!("{}: {error}", path.display())),
            });
            return;
        }
    };
    if snapshot.activities.is_empty() {
        let _ = tx.send(LoaderEvent::Finished {
            request,
            session,
            result: LoadResult::Failed(format!(
                "no {adapter} activities found ({} diagnostics), check the file and adapter",
                snapshot.diagnostics.len()
            )),
        });
        return;
    }
    send_progress(LoadPhase::PreparingProjection, true);
    gate_pause(&gate, LoadGateStage::BeforeProjection);
    if cancel.load(Ordering::Relaxed) {
        let _ = tx.send(LoaderEvent::Finished {
            request,
            session,
            result: LoadResult::Cancelled,
        });
        return;
    }
    let projection = Projection::build(&snapshot);
    if cancel.load(Ordering::Relaxed) {
        let _ = tx.send(LoaderEvent::Finished {
            request,
            session,
            result: LoadResult::Cancelled,
        });
        return;
    }
    gate_pause(&gate, LoadGateStage::BeforeResult);
    let _ = tx.send(LoaderEvent::Finished {
        request,
        session,
        result: LoadResult::Ready(PreparedRecording {
            playback,
            snapshot,
            projection,
        }),
    });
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
