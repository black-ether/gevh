//! Persistent, append-only terminal I/O recording.
//!
//! Each `PtyTab` owns one `TerminalRecorder`. Events are queued without disk
//! I/O on the terminal hot path and written by a dedicated bounded writer
//! thread. The format is JSONL with one versioned event per line; arbitrary
//! input/output bytes use standard base64 so invalid UTF-8, split Unicode and
//! escape sequences round-trip unchanged.
//!
//! Queue limits are bounded: an individual event larger than `queue_bytes`
//! cannot fit and is dropped into the explicit `recording_gap` accounting
//! (which also makes the recording incomplete). Flushing a `BufWriter` makes
//! records visible to other processes at ordinary filesystem level; it is not
//! `fsync` and does not promise power-loss durability. On a shutdown timeout,
//! the recorder detaches from the writer but the writer keeps ownership of the
//! recording file and companion lock until it finishes draining accepted events
//! and writes an incomplete `recording_end`. When terminal finalization has an
//! unresolved in-flight input delivery outcome, `recording_end` carries the
//! explicit optional `input_evidence = "unknown_in_flight"` marker together
//! with `complete = false` and an explanatory reason; this is distinct from
//! confirmed recording loss (`recording_gap`/failure reasons) and confirmed
//! non-delivery, and never fabricates delivered or lost byte counts.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const FORMAT_NAME: &str = "gevh-terminal-recording";
pub(crate) const FORMAT_VERSION: u32 = 1;
const BYTE_ENCODING: &str = "base64";
const WRITER_BUFFER_BYTES: usize = 64 * 1024;
const WRITER_FLUSH_INTERVAL: Duration = Duration::from_secs(1);
pub(crate) const DEFAULT_QUEUE_EVENTS: usize = 256;
pub(crate) const DEFAULT_QUEUE_BYTES: usize = 2 * 1024 * 1024;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_TIMEOUT_REASON: &str = "recorder writer did not finish before the shutdown deadline";
const INPUT_INCOMPLETE_REASON: &str =
    "input delivery outcome unknown at shutdown; input evidence may be incomplete";
const UNKNOWN_INPUT_EVIDENCE: &str = "unknown_in_flight";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InputOrigin {
    Key,
    Paste,
    Mouse,
    ProtocolReply,
    External,
    Attach,
}

/// Input and output capture are independent so a later settings surface can
/// control them without changing the recording transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CaptureOptions {
    pub input: bool,
    pub output: bool,
}

impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            input: true,
            output: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RecordingLimits {
    pub queue_events: usize,
    pub queue_bytes: usize,
}

impl Default for RecordingLimits {
    fn default() -> Self {
        Self {
            queue_events: DEFAULT_QUEUE_EVENTS,
            queue_bytes: DEFAULT_QUEUE_BYTES,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RecorderOptions {
    pub capture: CaptureOptions,
    pub limits: RecordingLimits,
    #[cfg(test)]
    pub(crate) paused_writer: bool,
    #[cfg(test)]
    pub(crate) fail_once_after_records: Option<u64>,
    #[cfg(test)]
    pub(crate) gate_after_records: Option<u64>,
    #[cfg(test)]
    pub(crate) gate_after_end_write: bool,
    #[cfg(test)]
    pub(crate) writer_delay: Option<Duration>,
    #[cfg(test)]
    pub(crate) flush_interval: Option<Duration>,
}

#[derive(Clone, Debug)]
pub(crate) struct StartInfo {
    pub shell_path: String,
    pub shell_title: String,
    pub shell_argv: Vec<String>,
    pub initial_columns: u16,
    pub initial_rows: u16,
    pub working_directory: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordingState {
    Active,
    Complete,
    Incomplete,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordingStatus {
    pub recording_id: String,
    pub path: Option<PathBuf>,
    pub state: RecordingState,
    pub reason: Option<String>,
}

struct Shared {
    recording_id: String,
    path: Option<PathBuf>,
    limits: RecordingLimits,
    state: Mutex<WriterState>,
    wake: Condvar,
    status: Mutex<RecordingStatus>,
    #[cfg(test)]
    gate: Option<Arc<TestWriterGate>>,
}

#[cfg(test)]
struct TestWriterGate {
    state: Mutex<TestGateState>,
    wake: Condvar,
}

#[cfg(test)]
#[derive(Default)]
struct TestGateState {
    entered: bool,
    released: bool,
}

#[cfg(test)]
impl TestWriterGate {
    fn new() -> Self {
        Self {
            state: Mutex::new(TestGateState::default()),
            wake: Condvar::new(),
        }
    }

    fn block(&self) {
        let mut state = lock(&self.state);
        state.entered = true;
        self.wake.notify_all();
        while !state.released {
            state = self
                .wake
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn wait_until_entered(&self) {
        let mut state = lock(&self.state);
        while !state.entered {
            state = self
                .wake
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn release(&self) {
        let mut state = lock(&self.state);
        state.released = true;
        self.wake.notify_all();
    }
}

struct WriterState {
    capture: CaptureOptions,
    queue: VecDeque<Queued>,
    queued_bytes: usize,
    pending_gap: Option<Gap>,
    closing: Option<CloseRequest>,
    writer_finished: bool,
    loss_reason: Option<String>,
    abandoned_reason: Option<String>,
    input_incomplete_reason: Option<String>,
    #[cfg(test)]
    paused: bool,
}

struct QueuedEvent {
    timestamp_unix_ms: u64,
    body: EventBody,
}

enum Queued {
    Event(QueuedEvent),
    Gap(Gap),
}

impl Queued {
    fn data_len(&self) -> usize {
        match self {
            Self::Event(event) => event.body.data_len(),
            Self::Gap(_) => 0,
        }
    }
}

enum EventBody {
    Input { origin: InputOrigin, bytes: Vec<u8> },
    Output { bytes: Vec<u8> },
    Resize { columns: u16, rows: u16 },
    CaptureState { input: bool, output: bool },
}

impl EventBody {
    fn data_len(&self) -> usize {
        match self {
            Self::Input { bytes, .. } | Self::Output { bytes } => bytes.len(),
            Self::Resize { .. } | Self::CaptureState { .. } => 0,
        }
    }
}

struct Gap {
    reason: String,
    dropped_events: u64,
    dropped_bytes: u64,
    first_timestamp_unix_ms: u64,
    last_timestamp_unix_ms: u64,
}

struct CloseRequest {
    process_status: Option<String>,
}

enum WriterItem {
    Event(QueuedEvent),
    Gap(Gap),
    Close(CloseRequest),
}

#[derive(Clone)]
pub(crate) struct TerminalRecorderHandle {
    shared: Arc<Shared>,
}

impl TerminalRecorderHandle {
    pub(crate) fn recording_id(&self) -> &str {
        &self.shared.recording_id
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.shared.path.as_deref()
    }

    pub(crate) fn status(&self) -> RecordingStatus {
        lock(&self.shared.status).clone()
    }

    #[cfg(test)]
    pub(crate) fn capture(&self) -> CaptureOptions {
        lock(&self.shared.state).capture
    }

    pub(crate) fn set_capture(&self, capture: CaptureOptions) {
        let mut state = lock(&self.shared.state);
        if state.capture == capture {
            return;
        }
        state.capture = capture;
        if state.writer_finished || state.closing.is_some() {
            return;
        }
        self.push_event(
            &mut state,
            EventBody::CaptureState {
                input: capture.input,
                output: capture.output,
            },
        );
    }

    pub(crate) fn record_input(&self, origin: InputOrigin, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut state = lock(&self.shared.state);
        if state.writer_finished || state.closing.is_some() || !state.capture.input {
            return;
        }
        self.push_event(
            &mut state,
            EventBody::Input {
                origin,
                bytes: bytes.to_vec(),
            },
        );
    }

    pub(crate) fn record_output(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut state = lock(&self.shared.state);
        if state.writer_finished || state.closing.is_some() || !state.capture.output {
            return;
        }
        self.push_event(
            &mut state,
            EventBody::Output {
                bytes: bytes.to_vec(),
            },
        );
    }

    pub(crate) fn record_resize(&self, columns: u16, rows: u16) {
        let mut state = lock(&self.shared.state);
        if state.writer_finished || state.closing.is_some() {
            return;
        }
        if !state.capture.input && !state.capture.output {
            return;
        }
        self.push_event(&mut state, EventBody::Resize { columns, rows });
    }

    fn push_event(&self, state: &mut WriterState, body: EventBody) {
        let timestamp = now_unix_ms();
        // Move a pending gap ahead of newer events as soon as the queue has room.
        if let Some(gap) = state.pending_gap.take() {
            if state.queue.len() < self.shared.limits.queue_events {
                state.queue.push_back(Queued::Gap(gap));
            } else {
                state.pending_gap = Some(gap);
            }
        }
        let data_len = body.data_len();
        let fits_events = state.queue.len() < self.shared.limits.queue_events;
        let fits_bytes = state
            .queued_bytes
            .checked_add(data_len)
            .is_some_and(|total| total <= self.shared.limits.queue_bytes);
        if fits_events && fits_bytes && state.pending_gap.is_none() {
            state.queued_bytes += data_len;
            state.queue.push_back(Queued::Event(QueuedEvent {
                timestamp_unix_ms: timestamp,
                body,
            }));
            self.shared.wake.notify_one();
            return;
        }
        let gap = state.pending_gap.get_or_insert_with(|| Gap {
            reason: "queue_saturation".into(),
            dropped_events: 0,
            dropped_bytes: 0,
            first_timestamp_unix_ms: timestamp,
            last_timestamp_unix_ms: timestamp,
        });
        gap.dropped_events = gap.dropped_events.saturating_add(1);
        gap.dropped_bytes = gap
            .dropped_bytes
            .saturating_add(u64::try_from(data_len).unwrap_or(u64::MAX));
        gap.last_timestamp_unix_ms = timestamp;
        state
            .loss_reason
            .get_or_insert_with(|| "queue saturation dropped recording events".into());
    }

    fn begin_close(&self, process_status: Option<String>, input_incomplete: bool) {
        let mut state = lock(&self.shared.state);
        if !state.writer_finished && state.closing.is_none() {
            if input_incomplete && state.input_incomplete_reason.is_none() {
                state.input_incomplete_reason = Some(INPUT_INCOMPLETE_REASON.into());
            }
            state.closing = Some(CloseRequest { process_status });
            #[cfg(test)]
            {
                state.paused = false;
            }
            self.shared.wake.notify_one();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_paused(&self, paused: bool) {
        let mut state = lock(&self.shared.state);
        state.paused = paused;
        if !paused {
            self.shared.wake.notify_one();
        }
    }

    #[cfg(test)]
    pub(crate) fn wait_until_gate_entered(&self) {
        if let Some(gate) = &self.shared.gate {
            gate.wait_until_entered();
        }
    }

    #[cfg(test)]
    pub(crate) fn release_gate(&self) {
        if let Some(gate) = &self.shared.gate {
            gate.release();
        }
    }

    #[cfg(test)]
    pub(crate) fn wait_until_writer_finished(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.shared.state);
        loop {
            if state.writer_finished {
                return true;
            }
            let now = Instant::now();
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

    fn set_status(&self, state: RecordingState, reason: Option<String>) {
        let mut status = lock(&self.shared.status);
        status.state = state;
        status.reason = reason;
    }

    fn input_evidence(&self) -> Option<&'static str> {
        let state = lock(&self.shared.state);
        state
            .input_incomplete_reason
            .as_ref()
            .map(|_| UNKNOWN_INPUT_EVIDENCE)
    }

    fn mark_writer_finished(&self) {
        let mut state = lock(&self.shared.state);
        state.writer_finished = true;
        state.queue.clear();
        state.queued_bytes = 0;
        state.pending_gap = None;
        self.shared.wake.notify_one();
    }
}

fn combined_incomplete_reason(state: &WriterState) -> Option<String> {
    let mut reasons: Vec<&str> = Vec::new();
    for reason in [
        state.loss_reason.as_deref(),
        state.abandoned_reason.as_deref(),
        state.input_incomplete_reason.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    if reasons.is_empty() {
        None
    } else {
        Some(reasons.join("; "))
    }
}

pub(crate) struct TerminalRecorder {
    handle: TerminalRecorderHandle,
    thread: Option<JoinHandle<()>>,
}

impl TerminalRecorder {
    pub(crate) fn start(
        directory: Option<PathBuf>,
        start: StartInfo,
        options: RecorderOptions,
    ) -> Self {
        let recording_id = generate_recording_id();
        let path = directory
            .as_ref()
            .map(|dir| dir.join(format!("{recording_id}.jsonl")));
        let initial_status = if directory.is_some() {
            RecordingStatus {
                recording_id: recording_id.clone(),
                path: path.clone(),
                state: RecordingState::Active,
                reason: None,
            }
        } else {
            RecordingStatus {
                recording_id: recording_id.clone(),
                path: None,
                state: RecordingState::Failed,
                reason: Some("cannot resolve application data directory".into()),
            }
        };
        #[cfg(test)]
        let gate = (options.gate_after_records.is_some() || options.gate_after_end_write)
            .then(|| Arc::new(TestWriterGate::new()));
        let handle = TerminalRecorderHandle {
            shared: Arc::new(Shared {
                recording_id,
                path: path.clone(),
                limits: options.limits,
                state: Mutex::new(WriterState {
                    capture: options.capture,
                    queue: VecDeque::new(),
                    queued_bytes: 0,
                    pending_gap: None,
                    closing: None,
                    writer_finished: directory.is_none(),
                    loss_reason: None,
                    abandoned_reason: None,
                    input_incomplete_reason: None,
                    #[cfg(test)]
                    paused: options.paused_writer,
                }),
                wake: Condvar::new(),
                status: Mutex::new(initial_status),
                #[cfg(test)]
                gate,
            }),
        };
        let Some(directory) = directory else {
            return Self {
                handle,
                thread: None,
            };
        };
        let timestamp_unix_ms = now_unix_ms();
        let worker_handle = handle.clone();
        let spawn = thread::Builder::new()
            .name("terminal-recording".into())
            .spawn(move || {
                writer_main(worker_handle, &directory, start, timestamp_unix_ms, options);
            });
        let thread = match spawn {
            Ok(thread) => Some(thread),
            Err(error) => {
                handle.set_status(
                    RecordingState::Failed,
                    Some(format!("cannot start recorder writer: {error}")),
                );
                handle.mark_writer_finished();
                None
            }
        };
        Self { handle, thread }
    }

    pub(super) fn handle(&self) -> TerminalRecorderHandle {
        self.handle.clone()
    }

    pub(super) fn handle_ref(&self) -> &TerminalRecorderHandle {
        &self.handle
    }

    pub(crate) fn status(&self) -> RecordingStatus {
        self.handle.status()
    }

    #[cfg(test)]
    pub(crate) fn recording_id(&self) -> &str {
        self.handle.recording_id()
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.handle.path()
    }

    #[cfg(test)]
    pub(crate) fn set_paused(&self, paused: bool) {
        self.handle.set_paused(paused);
    }

    #[cfg(test)]
    pub(crate) fn finalize(self, process_status: Option<String>) -> RecordingStatus {
        self.finalize_with_input_outcome(process_status, false)
    }

    pub(crate) fn finalize_with_input_outcome(
        mut self,
        process_status: Option<String>,
        input_incomplete: bool,
    ) -> RecordingStatus {
        self.close_inner(process_status, input_incomplete);
        self.handle.status()
    }

    fn close_inner(&mut self, process_status: Option<String>, input_incomplete: bool) {
        self.handle.begin_close(process_status, input_incomplete);
        let Some(thread) = self.thread.take() else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        let mut finished = false;
        let mut timed_out = false;
        let mut timeout_status_reason = None;
        {
            let mut state = lock(&self.handle.shared.state);
            loop {
                if state.writer_finished {
                    finished = true;
                    break;
                }
                if thread.is_finished() {
                    break;
                }
                let now = Instant::now();
                if now >= deadline {
                    // Linearize the shutdown deadline under the same lock the
                    // writer uses to commit its final status. Keep queued
                    // events and pending gaps intact for the detached writer to
                    // drain; they are accepted data, not discarded data.
                    if state.abandoned_reason.is_none() {
                        state.abandoned_reason = Some(SHUTDOWN_TIMEOUT_REASON.into());
                    }
                    timeout_status_reason = combined_incomplete_reason(&state);
                    timed_out = true;
                    break;
                }
                let (next, _) = self
                    .handle
                    .shared
                    .wake
                    .wait_timeout(state, deadline.saturating_duration_since(now))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = next;
            }
        }
        if finished || thread.is_finished() {
            if thread.join().is_err() {
                self.handle.set_status(
                    RecordingState::Incomplete,
                    Some("recorder writer thread failed".into()),
                );
                self.handle.mark_writer_finished();
            }
        } else if timed_out {
            // A wedged writer must not block application exit indefinitely. The
            // detached writer retains the file and lock until it can finish and
            // must write an incomplete end record because of abandoned_reason.
            drop(thread);
            self.handle
                .set_status(RecordingState::Incomplete, timeout_status_reason);
        }
    }
}

impl Drop for TerminalRecorder {
    fn drop(&mut self) {
        self.close_inner(None, false);
    }
}

fn writer_main(
    handle: TerminalRecorderHandle,
    directory: &Path,
    start: StartInfo,
    start_timestamp_unix_ms: u64,
    mut options: RecorderOptions,
) {
    let Some(path) = handle.path().map(Path::to_path_buf) else {
        handle.set_status(
            RecordingState::Failed,
            Some("recording path is unavailable".into()),
        );
        handle.mark_writer_finished();
        return;
    };
    if let Err(error) = fs::create_dir_all(directory) {
        handle.set_status(
            RecordingState::Failed,
            Some(format!("cannot create recording directory: {error}")),
        );
        handle.mark_writer_finished();
        return;
    }
    let lock_path = recording_lock_path(&path);
    let _lock = match RecordingLock::acquire(lock_path) {
        Ok(lock) => lock,
        Err(error) => {
            handle.set_status(
                RecordingState::Failed,
                Some(format!("cannot lock recording file: {error}")),
            );
            handle.mark_writer_finished();
            return;
        }
    };
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) => {
            handle.set_status(
                RecordingState::Failed,
                Some(format!("cannot create recording file: {error}")),
            );
            handle.mark_writer_finished();
            return;
        }
    };
    let mut writer = BufWriter::with_capacity(WRITER_BUFFER_BYTES, file);
    let flush_interval = {
        #[cfg(test)]
        {
            options.flush_interval.unwrap_or(WRITER_FLUSH_INTERVAL)
        }
        #[cfg(not(test))]
        {
            WRITER_FLUSH_INTERVAL
        }
    };
    let mut seq = 1u64;
    let mut records_written = 0u64;

    let start_record = Envelope {
        format: FORMAT_NAME,
        version: FORMAT_VERSION,
        seq,
        timestamp_unix_ms: start_timestamp_unix_ms,
        body: Body::TerminalStart {
            recording_id: handle.recording_id(),
            encoding: BYTE_ENCODING,
            shell: ShellInfo {
                path: &start.shell_path,
                title: &start.shell_title,
                argv: &start.shell_argv,
            },
            initial_columns: start.initial_columns,
            initial_rows: start.initial_rows,
            working_directory: start.working_directory.as_deref(),
            capture_input: options.capture.input,
            capture_output: options.capture.output,
        },
    };
    if let Err(error) = write_envelope(&mut writer, &start_record).and_then(|()| writer.flush()) {
        fail_recording(
            &handle,
            writer,
            &mut seq,
            &mut records_written,
            "start",
            &error.to_string(),
            false,
        );
        return;
    }
    seq += 1;
    records_written += 1;
    maybe_wait_gate_after_records(&handle, &options, records_written);
    let mut last_flush = Instant::now();
    let mut dirty = false;

    loop {
        // Enforce the maximum ordinary buffering interval even under sustained
        // output, where the queue may never become empty.
        if dirty && last_flush.elapsed() >= flush_interval {
            if let Err(error) = writer.flush() {
                fail_recording(
                    &handle,
                    writer,
                    &mut seq,
                    &mut records_written,
                    "flush",
                    &error.to_string(),
                    false,
                );
                return;
            }
            dirty = false;
            last_flush = Instant::now();
        }

        enum Next {
            Item(WriterItem),
            Flush,
        }
        let next = {
            let mut state = lock(&handle.shared.state);
            loop {
                #[cfg(test)]
                while state.paused && state.closing.is_none() {
                    state = handle
                        .shared
                        .wake
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                if let Some(item) = state.queue.pop_front() {
                    state.queued_bytes = state.queued_bytes.saturating_sub(item.data_len());
                    break Next::Item(WriterItem::from(item));
                }
                if let Some(gap) = state.pending_gap.take() {
                    break Next::Item(WriterItem::Gap(gap));
                }
                if let Some(close) = state.closing.take() {
                    break Next::Item(WriterItem::Close(close));
                }
                if dirty {
                    let elapsed = last_flush.elapsed();
                    if elapsed >= flush_interval {
                        break Next::Flush;
                    }
                    let (waiting, _) = handle
                        .shared
                        .wake
                        .wait_timeout(state, flush_interval.saturating_sub(elapsed))
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = waiting;
                } else {
                    state = handle
                        .shared
                        .wake
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
        };
        let item = match next {
            Next::Flush => {
                if let Err(error) = writer.flush() {
                    fail_recording(
                        &handle,
                        writer,
                        &mut seq,
                        &mut records_written,
                        "flush",
                        &error.to_string(),
                        false,
                    );
                    return;
                }
                dirty = false;
                last_flush = Instant::now();
                continue;
            }
            Next::Item(item) => item,
        };

        if let Some(failure) = injected_write_failure(&mut options, records_written) {
            fail_recording(
                &handle,
                writer,
                &mut seq,
                &mut records_written,
                "write",
                &failure.to_string(),
                false,
            );
            return;
        }

        match item {
            WriterItem::Event(event) => {
                let timestamp_unix_ms = event.timestamp_unix_ms;
                let is_capture_state = matches!(event.body, EventBody::CaptureState { .. });
                let body = match event.body {
                    EventBody::Input { origin, bytes } => Body::Input {
                        origin,
                        bytes: base64_encode(&bytes),
                    },
                    EventBody::Output { bytes } => Body::Output {
                        bytes: base64_encode(&bytes),
                    },
                    EventBody::Resize { columns, rows } => Body::Resize { columns, rows },
                    EventBody::CaptureState { input, output } => {
                        Body::CaptureState { input, output }
                    }
                };
                let record = Envelope {
                    format: FORMAT_NAME,
                    version: FORMAT_VERSION,
                    seq,
                    timestamp_unix_ms,
                    body,
                };
                if let Err(error) = write_envelope(&mut writer, &record) {
                    fail_recording(
                        &handle,
                        writer,
                        &mut seq,
                        &mut records_written,
                        "write",
                        &error.to_string(),
                        false,
                    );
                    return;
                }
                seq += 1;
                records_written += 1;
                maybe_wait_gate_after_records(&handle, &options, records_written);
                #[cfg(test)]
                if let Some(delay) = options.writer_delay {
                    thread::sleep(delay);
                }
                let flush_now = is_capture_state || {
                    let state = lock(&handle.shared.state);
                    state.queue.is_empty()
                };
                if flush_now {
                    if let Err(error) = writer.flush() {
                        fail_recording(
                            &handle,
                            writer,
                            &mut seq,
                            &mut records_written,
                            "flush",
                            &error.to_string(),
                            false,
                        );
                        return;
                    }
                    dirty = false;
                    last_flush = Instant::now();
                } else {
                    dirty = true;
                }
            }
            WriterItem::Gap(gap) => {
                let record = Envelope {
                    format: FORMAT_NAME,
                    version: FORMAT_VERSION,
                    seq,
                    timestamp_unix_ms: gap.last_timestamp_unix_ms,
                    body: Body::RecordingGap {
                        reason: &gap.reason,
                        dropped_events: gap.dropped_events,
                        dropped_bytes: gap.dropped_bytes,
                        first_timestamp_unix_ms: gap.first_timestamp_unix_ms,
                        last_timestamp_unix_ms: gap.last_timestamp_unix_ms,
                    },
                };
                if let Err(error) = write_envelope(&mut writer, &record) {
                    fail_recording(
                        &handle,
                        writer,
                        &mut seq,
                        &mut records_written,
                        "gap",
                        &error.to_string(),
                        false,
                    );
                    return;
                }
                seq += 1;
                records_written += 1;
                maybe_wait_gate_after_records(&handle, &options, records_written);
                // Gaps report loss and must become visible without waiting for
                // another event to drain the queue or for the timer.
                if let Err(error) = writer.flush() {
                    fail_recording(
                        &handle,
                        writer,
                        &mut seq,
                        &mut records_written,
                        "flush",
                        &error.to_string(),
                        false,
                    );
                    return;
                }
                dirty = false;
                last_flush = Instant::now();
            }
            WriterItem::Close(close) => {
                terminal_end_cleanup(
                    &handle,
                    writer,
                    &mut seq,
                    &mut records_written,
                    close,
                    &options,
                );
                return;
            }
        }
    }
}

fn terminal_end_cleanup(
    handle: &TerminalRecorderHandle,
    mut writer: BufWriter<File>,
    seq: &mut u64,
    records_written: &mut u64,
    close: CloseRequest,
    options: &RecorderOptions,
) {
    let mut terminal_end_confirmed = false;
    if let Some(status) = close.process_status.as_deref() {
        let record = Envelope {
            format: FORMAT_NAME,
            version: FORMAT_VERSION,
            seq: *seq,
            timestamp_unix_ms: now_unix_ms(),
            body: Body::TerminalEnd {
                confirmed: true,
                status,
            },
        };
        if let Err(error) = write_envelope(&mut writer, &record) {
            fail_recording(
                handle,
                writer,
                seq,
                records_written,
                "terminal_end",
                &error.to_string(),
                false,
            );
            return;
        }
        *seq += 1;
        *records_written += 1;
        terminal_end_confirmed = true;
        maybe_wait_gate_after_records(handle, options, *records_written);
    }
    // Flush all accepted events and terminal_end before recording_end so the
    // end record starts at a known, complete line boundary.
    if let Err(error) = writer.flush() {
        fail_recording(
            handle,
            writer,
            seq,
            records_written,
            "flush",
            &error.to_string(),
            terminal_end_confirmed,
        );
        return;
    }
    let end_offset = match writer.get_ref().metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            fail_recording(
                handle,
                writer,
                seq,
                records_written,
                "recording_end",
                &error.to_string(),
                terminal_end_confirmed,
            );
            return;
        }
    };

    let (mut written_reason, input_evidence) = {
        let state = lock(&handle.shared.state);
        (
            combined_incomplete_reason(&state),
            state
                .input_incomplete_reason
                .as_ref()
                .map(|_| UNKNOWN_INPUT_EVIDENCE),
        )
    };
    let mut written_complete = written_reason.is_none();
    if let Err(error) = write_recording_end(
        &mut writer,
        *seq,
        written_complete,
        terminal_end_confirmed,
        input_evidence,
        written_reason.as_deref(),
    ) {
        fail_recording(
            handle,
            writer,
            seq,
            records_written,
            "recording_end",
            &error.to_string(),
            terminal_end_confirmed,
        );
        return;
    }
    #[cfg(test)]
    if options.gate_after_end_write {
        if let Some(gate) = &handle.shared.gate {
            gate.block();
        }
    }

    loop {
        let mut state = lock(&handle.shared.state);
        let latest_reason = combined_incomplete_reason(&state);
        let latest_complete = latest_reason.is_none();
        if latest_complete == written_complete
            && (latest_complete || latest_reason == written_reason)
        {
            {
                let mut status = lock(&handle.shared.status);
                if latest_complete {
                    status.state = RecordingState::Complete;
                    status.reason = None;
                } else {
                    status.state = RecordingState::Incomplete;
                    status.reason = latest_reason;
                }
            }
            state.writer_finished = true;
            state.queue.clear();
            state.queued_bytes = 0;
            state.pending_gap = None;
            handle.shared.wake.notify_all();
            return;
        }
        drop(state);
        // The shutdown deadline established an abandoned/incomplete state while
        // the complete end record was being written. Rewrite the tail from the
        // known record boundary so no valid complete marker remains.
        let rewritten = truncate_writer_to(&mut writer, end_offset).and_then(|()| {
            write_recording_end(
                &mut writer,
                *seq,
                latest_complete,
                terminal_end_confirmed,
                input_evidence,
                latest_reason.as_deref(),
            )
        });
        if let Err(error) = rewritten {
            let reason = format!("cannot rewrite recording end after shutdown timeout: {error}");
            handle.set_status(RecordingState::Incomplete, Some(reason));
            handle.mark_writer_finished();
            return;
        }
        written_complete = latest_complete;
        written_reason = latest_reason;
    }
}

#[cfg(test)]
fn maybe_wait_gate_after_records(
    handle: &TerminalRecorderHandle,
    options: &RecorderOptions,
    records_written: u64,
) {
    if options.gate_after_records == Some(records_written) {
        if let Some(gate) = &handle.shared.gate {
            gate.block();
        }
    }
}

#[cfg(not(test))]
fn maybe_wait_gate_after_records(
    _handle: &TerminalRecorderHandle,
    _options: &RecorderOptions,
    _records_written: u64,
) {
}

fn write_recording_end(
    writer: &mut BufWriter<File>,
    seq: u64,
    complete: bool,
    terminal_end_confirmed: bool,
    input_evidence: Option<&str>,
    reason: Option<&str>,
) -> io::Result<()> {
    let record = Envelope {
        format: FORMAT_NAME,
        version: FORMAT_VERSION,
        seq,
        timestamp_unix_ms: now_unix_ms(),
        body: Body::RecordingEnd {
            complete,
            event_count: seq - 1,
            terminal_end_confirmed,
            input_evidence,
            reason,
        },
    };
    write_envelope(writer, &record).and_then(|()| writer.flush())
}

fn truncate_writer_to(writer: &mut BufWriter<File>, len: u64) -> io::Result<()> {
    writer.flush()?;
    let file = writer.get_mut();
    file.set_len(len)?;
    file.seek(SeekFrom::Start(len))?;
    Ok(())
}

fn fail_recording(
    handle: &TerminalRecorderHandle,
    writer: BufWriter<File>,
    seq: &mut u64,
    records_written: &mut u64,
    operation: &str,
    message: &str,
    terminal_end_confirmed: bool,
) {
    let input_evidence = handle.input_evidence();
    let reason = write_failure_marker(
        writer,
        seq,
        records_written,
        operation,
        message,
        terminal_end_confirmed,
        input_evidence,
    );
    handle.set_status(RecordingState::Incomplete, Some(reason));
    handle.mark_writer_finished();
}

impl From<Queued> for WriterItem {
    fn from(value: Queued) -> Self {
        match value {
            Queued::Event(event) => Self::Event(event),
            Queued::Gap(gap) => Self::Gap(gap),
        }
    }
}

#[cfg(test)]
fn injected_write_failure(
    options: &mut RecorderOptions,
    records_written: u64,
) -> Option<io::Error> {
    if options.fail_once_after_records == Some(records_written) {
        options.fail_once_after_records = None;
        Some(io::Error::new(
            io::ErrorKind::StorageFull,
            "injected terminal recorder write failure",
        ))
    } else {
        None
    }
}

#[cfg(not(test))]
fn injected_write_failure(
    _options: &mut RecorderOptions,
    _records_written: u64,
) -> Option<io::Error> {
    None
}

pub(crate) fn recording_lock_path(path: &Path) -> PathBuf {
    path.with_extension("jsonl.lock")
}

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(windows)]
    volume_serial: u32,
    #[cfg(windows)]
    file_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub(crate) identity: FileIdentity,
    pub(crate) modified: SystemTime,
}

pub(crate) fn file_identity(file: &File) -> io::Result<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        Ok(FileIdentity {
            dev: metadata.dev(),
            ino: metadata.ino(),
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        let success =
            unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut information) };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(FileIdentity {
            volume_serial: information.dwVolumeSerialNumber,
            file_index: (u64::from(information.nFileIndexHigh) << 32)
                | u64::from(information.nFileIndexLow),
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "filesystem identity is unavailable on this platform",
        ))
    }
}

pub(crate) fn file_stamp(file: &File) -> io::Result<FileStamp> {
    let metadata = file.metadata()?;
    Ok(FileStamp {
        identity: file_identity(file)?,
        modified: metadata.modified()?,
    })
}

pub(crate) fn plain_path_stamp(path: &Path) -> io::Result<FileStamp> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || is_link_metadata(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is not a plain file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(FileStamp {
            identity: FileIdentity {
                dev: metadata.dev(),
                ino: metadata.ino(),
            },
            modified: metadata.modified()?,
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let handle_metadata = file.metadata()?;
        if !handle_metadata.is_file() || is_link_metadata(&handle_metadata) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is not a plain file",
            ));
        }
        Ok(FileStamp {
            identity: file_identity(&file)?,
            modified: handle_metadata.modified()?,
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "filesystem identity is unavailable on this platform",
        ))
    }
}

fn is_link_metadata(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

struct RecordingLock {
    file: Option<File>,
    path: PathBuf,
}

impl RecordingLock {
    fn acquire(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self {
                file: Some(file),
                path,
            }),
            Err(TryLockError::WouldBlock) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "recording is locked by another process",
            )),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

impl Drop for RecordingLock {
    fn drop(&mut self) {
        let Some(file) = self.file.take() else {
            return;
        };
        // Keep the lock held while unlinking and only remove the path if it
        // still names this lock object; a replaced lock path belongs to a newer
        // owner and must be preserved.
        let same_object = file_identity(&file).ok().is_some_and(|expected| {
            plain_path_stamp(&self.path)
                .map(|stamp| stamp.identity == expected)
                .unwrap_or(false)
        });
        if same_object {
            let _ = fs::remove_file(&self.path);
        }
        drop(file);
    }
}

fn write_failure_marker(
    mut writer: BufWriter<File>,
    seq: &mut u64,
    records_written: &mut u64,
    operation: &str,
    message: &str,
    terminal_end_confirmed: bool,
    input_evidence: Option<&str>,
) -> String {
    // Preserve already-buffered complete records before recovery discards the
    // buffer. For a failed recording_end, never retry flushing it: it could
    // complete a misleading complete marker.
    if operation != "recording_end" {
        let _ = writer.flush();
    }
    let failure = Envelope {
        format: FORMAT_NAME,
        version: FORMAT_VERSION,
        seq: *seq,
        timestamp_unix_ms: now_unix_ms(),
        body: Body::RecordingFailure { operation, message },
    };
    let failure_line = serialize_envelope(&failure).ok();
    let (file, _) = writer.into_parts();
    let Ok(file) = recover_file_after_write_failure(file) else {
        // Do not append to a potentially torn line when the boundary cannot be
        // re-established: the missing/invalid end record already leaves the
        // file recognizably incomplete.
        return message.to_owned();
    };
    let mut writer = BufWriter::with_capacity(WRITER_BUFFER_BYTES, file);
    let Some(failure_line) = failure_line else {
        return message.to_owned();
    };
    if writer.write_all(&failure_line).is_err() {
        return message.to_owned();
    }
    *seq += 1;
    *records_written += 1;
    let event_count = *seq - 1;
    let end = Envelope {
        format: FORMAT_NAME,
        version: FORMAT_VERSION,
        seq: *seq,
        timestamp_unix_ms: now_unix_ms(),
        body: Body::RecordingEnd {
            complete: false,
            event_count,
            terminal_end_confirmed,
            input_evidence,
            reason: Some(message),
        },
    };
    let Ok(end_line) = serialize_envelope(&end) else {
        return message.to_owned();
    };
    let _ = writer.write_all(&end_line).and_then(|()| writer.flush());
    message.to_owned()
}

fn recover_file_after_write_failure(mut file: File) -> io::Result<File> {
    let len = file.metadata()?.len();
    let mut boundary = 0u64;
    let mut end = len;
    let mut buffer = [0u8; 8192];
    while end > 0 {
        let start = end.saturating_sub(buffer.len() as u64);
        let count = usize::try_from(end - start).unwrap_or(buffer.len());
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buffer[..count])?;
        if let Some(position) = buffer[..count].iter().rposition(|&byte| byte == b'\n') {
            boundary = start + u64::try_from(position + 1).unwrap_or(0);
            break;
        }
        end = start;
    }
    file.set_len(boundary)?;
    file.seek(SeekFrom::Start(boundary))?;
    Ok(file)
}

#[derive(Serialize)]
struct ShellInfo<'a> {
    path: &'a str,
    title: &'a str,
    argv: &'a [String],
}

#[derive(Serialize)]
struct Envelope<'a> {
    format: &'static str,
    version: u32,
    seq: u64,
    timestamp_unix_ms: u64,
    #[serde(flatten)]
    body: Body<'a>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Body<'a> {
    TerminalStart {
        recording_id: &'a str,
        encoding: &'static str,
        shell: ShellInfo<'a>,
        initial_columns: u16,
        initial_rows: u16,
        working_directory: Option<&'a str>,
        capture_input: bool,
        capture_output: bool,
    },
    Input {
        origin: InputOrigin,
        bytes: String,
    },
    Output {
        bytes: String,
    },
    Resize {
        columns: u16,
        rows: u16,
    },
    CaptureState {
        input: bool,
        output: bool,
    },
    RecordingGap {
        reason: &'a str,
        dropped_events: u64,
        dropped_bytes: u64,
        first_timestamp_unix_ms: u64,
        last_timestamp_unix_ms: u64,
    },
    RecordingFailure {
        operation: &'a str,
        message: &'a str,
    },
    TerminalEnd {
        confirmed: bool,
        status: &'a str,
    },
    RecordingEnd {
        complete: bool,
        event_count: u64,
        terminal_end_confirmed: bool,
        /// Distinguishes unresolved input delivery from confirmed recording
        /// loss (`recording_gap`/failure reasons) and confirmed non-delivery.
        #[serde(skip_serializing_if = "Option::is_none")]
        input_evidence: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<&'a str>,
    },
}

fn serialize_envelope(record: &Envelope<'_>) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(record).map_err(io::Error::other)?;
    line.push(b'\n');
    Ok(line)
}

fn write_envelope(writer: &mut impl Write, record: &Envelope<'_>) -> io::Result<()> {
    let line = serialize_envelope(record)?;
    writer.write_all(&line)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn generate_recording_id() -> String {
    use std::hash::BuildHasher;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let random = std::collections::hash_map::RandomState::new().hash_one((nanos, pid, counter));
    let mut sha = Sha256::new();
    sha.update(pid.to_le_bytes());
    sha.update(counter.to_le_bytes());
    sha.update(nanos.to_le_bytes());
    sha.update(random.to_le_bytes());
    let digest = sha.finalize();
    let mut id = String::with_capacity(32);
    use std::fmt::Write as _;
    for byte in &digest[..16] {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        output.push(TABLE[(b0 >> 2) as usize] as char);
        output.push(TABLE[(((b0 & 0b11) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            output.push(TABLE[(((b1 & 0b1111) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(TABLE[(b2 & 0b11_1111) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

/// Canonical terminal recordings directory under gevh's application-data root.
///
/// Production resolution comes from the shared home convention. Unit tests use
/// an isolated temporary home so they never write into the developer's real
/// recordings directory.
pub(crate) fn terminal_recordings_dir() -> Option<PathBuf> {
    #[cfg(test)]
    let paths = crate::app_data::app_data_paths_for_home(&super::test_home()).ok();
    #[cfg(not(test))]
    let paths = crate::app_data::application_data_paths().ok();
    paths.map(|paths| paths.terminal_recordings)
}

#[cfg(test)]
pub(crate) fn wait_for_recording_artifacts(paths: impl IntoIterator<Item = PathBuf>) {
    let paths: Vec<PathBuf> = paths.into_iter().collect();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let missing: Vec<PathBuf> = paths
            .iter()
            .flat_map(|path| {
                let lock = recording_lock_path(path);
                let mut missing = Vec::new();
                if !path.exists() {
                    missing.push(path.clone());
                }
                if !lock.exists() {
                    missing.push(lock);
                }
                missing
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "recording artifacts did not appear: {missing:?}"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::sync::Barrier;

    fn temp_dir(label: &str) -> crate::temp::TestDir {
        crate::temp::TestDir::new(label)
    }

    fn start_info() -> StartInfo {
        StartInfo {
            shell_path: "/bin/sh".into(),
            shell_title: "sh".into(),
            shell_argv: vec!["sh".into(), "--login".into()],
            initial_columns: 80,
            initial_rows: 24,
            working_directory: Some("/workspace".into()),
        }
    }

    fn start_recorder(dir: &Path, options: RecorderOptions) -> TerminalRecorder {
        TerminalRecorder::start(Some(dir.to_path_buf()), start_info(), options)
    }

    fn wait_until_removed(path: &Path, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if !path.exists() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn read_records(path: &Path) -> Vec<Value> {
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn base64_decode(text: &str) -> Vec<u8> {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut output = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let value = |byte: u8| {
                TABLE
                    .iter()
                    .position(|&candidate| candidate == byte)
                    .unwrap() as u32
            };
            let a = value(bytes[i]);
            let b = value(bytes[i + 1]);
            let c = if bytes[i + 2] == b'=' {
                0
            } else {
                value(bytes[i + 2])
            };
            let d = if bytes[i + 3] == b'=' {
                0
            } else {
                value(bytes[i + 3])
            };
            output.push(((a << 2) | (b >> 4)) as u8);
            if bytes[i + 2] != b'=' {
                output.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
            }
            if bytes[i + 3] != b'=' {
                output.push((((c & 0x03) << 6) | d) as u8);
            }
            i += 4;
        }
        output
    }

    fn event_bytes(event: &Value) -> Vec<u8> {
        base64_decode(event["bytes"].as_str().unwrap())
    }

    fn assert_sequences(records: &[Value]) {
        for (index, record) in records.iter().enumerate() {
            assert_eq!(record["format"], FORMAT_NAME);
            assert_eq!(record["version"], FORMAT_VERSION);
            assert_eq!(record["seq"], (index + 1) as u64);
            assert!(record["timestamp_unix_ms"].as_u64().is_some());
        }
    }

    #[test]
    fn format_version_identity_and_lifecycle_records() {
        let dir = temp_dir("format");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let id = recorder.recording_id().to_owned();
        let path = recorder.path().unwrap().to_path_buf();
        recorder.handle().record_input(InputOrigin::Key, b"ls\r");
        recorder.handle().record_resize(100, 30);
        recorder.handle().record_output(b"ok\r\n");
        let status = recorder.finalize(Some("exited: 0".into()));
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        assert_eq!(status.recording_id, id);
        assert_eq!(status.path.as_deref(), Some(path.as_path()));

        let records = read_records(&path);
        assert_sequences(&records);
        assert_eq!(records[0]["kind"], "terminal_start");
        assert_eq!(records[0]["recording_id"], id);
        assert_eq!(records[0]["encoding"], "base64");
        assert_eq!(records[0]["shell"]["path"], "/bin/sh");
        assert_eq!(records[0]["shell"]["title"], "sh");
        assert_eq!(records[0]["shell"]["argv"][0], "sh");
        assert_eq!(records[0]["initial_columns"], 80);
        assert_eq!(records[0]["initial_rows"], 24);
        assert_eq!(records[0]["working_directory"], "/workspace");

        assert_eq!(records[1]["kind"], "input");
        assert_eq!(records[1]["origin"], "key");
        assert_eq!(event_bytes(&records[1]), b"ls\r");
        assert_eq!(records[2]["kind"], "resize");
        assert_eq!(records[2]["columns"], 100);
        assert_eq!(records[2]["rows"], 30);
        assert_eq!(records[3]["kind"], "output");
        assert_eq!(event_bytes(&records[3]), b"ok\r\n");
        assert_eq!(records[4]["kind"], "terminal_end");
        assert_eq!(records[4]["confirmed"], true);
        assert_eq!(records[4]["status"], "exited: 0");
        assert_eq!(records[5]["kind"], "recording_end");
        assert_eq!(records[5]["complete"], true);
        assert_eq!(records[5]["terminal_end_confirmed"], true);
        assert_eq!(records[5]["event_count"], 5);
        assert!(records[5].get("reason").is_none());
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            format!("{id}.jsonl")
        );
    }

    #[test]
    fn persistent_identity_is_unique_and_independent_per_terminal() {
        let dir = temp_dir("identity");
        let mut ids = std::collections::BTreeSet::new();
        for _ in 0..32 {
            let recorder = TerminalRecorder::start(
                Some(dir.to_path_buf()),
                start_info(),
                RecorderOptions::default(),
            );
            let id = recorder.recording_id().to_owned();
            assert!(ids.insert(id.clone()), "duplicate recording id {id}");
            assert!(recorder.path().unwrap().ends_with(format!("{id}.jsonl")));
            let status = recorder.finalize(None);
            assert_eq!(status.state, RecordingState::Complete);
            assert_eq!(status.reason, None);
        }
        assert_eq!(ids.len(), 32);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn input_origins_output_and_resize_are_distinct() {
        let dir = temp_dir("origins");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let handle = recorder.handle();
        handle.record_input(InputOrigin::Key, b"k");
        handle.record_input(InputOrigin::Paste, b"p");
        handle.record_input(InputOrigin::Mouse, b"m");
        handle.record_input(InputOrigin::ProtocolReply, b"r");
        handle.record_input(InputOrigin::External, b"e");
        handle.record_output(b"o");
        handle.record_resize(90, 20);
        let status = recorder.finalize(None);
        let records = read_records(status.path.as_ref().unwrap());
        assert_sequences(&records);
        let kinds: Vec<&str> = records
            .iter()
            .map(|record| record["kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "terminal_start",
                "input",
                "input",
                "input",
                "input",
                "input",
                "output",
                "resize",
                "recording_end"
            ]
        );
        let origins: Vec<&str> = records[1..6]
            .iter()
            .map(|record| record["origin"].as_str().unwrap())
            .collect();
        assert_eq!(
            origins,
            ["key", "paste", "mouse", "protocol_reply", "external"]
        );
        // Existing recordings without the new value still parse as input origins.
        for existing in ["key", "paste", "mouse", "protocol_reply"] {
            let parsed: InputOrigin = serde_json::from_value(serde_json::json!(existing)).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), existing);
        }
        assert_eq!(
            serde_json::to_value(InputOrigin::External).unwrap(),
            "external"
        );
        assert_eq!(event_bytes(&records[6]), b"o");
        assert_eq!(records[7]["columns"], 90);
        assert_eq!(records[7]["rows"], 20);
        assert_eq!(records[8]["complete"], true);
        assert_eq!(records[8]["terminal_end_confirmed"], false);
        assert_eq!(records[8]["event_count"], 8);
        assert!(!records
            .iter()
            .any(|record| record["kind"] == "terminal_end"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn arbitrary_bytes_fragmented_unicode_and_escape_sequences_round_trip_losslessly() {
        let dir = temp_dir("lossless");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let handle = recorder.handle();
        let all_bytes: Vec<u8> = (0..=255).collect();
        handle.record_output(&all_bytes);
        let fragments: [&[u8]; 4] = [
            &[b'a', 0xf0, 0x9f],       // first half of an emoji
            &[0x98, 0x80, b' ', 0xff], // continuation, invalid byte
            &[0x1b, b'[', 0x33, 0x31], // split escape sequence
            &[b'm', b'r', b'e', b'd', 0x1b, b'[', b'0', b'm', 0x00, b'\n'],
        ];
        for fragment in fragments {
            handle.record_output(fragment);
        }
        handle.record_input(InputOrigin::Paste, &all_bytes);
        let status = recorder.finalize(None);
        let records = read_records(status.path.as_ref().unwrap());
        assert_sequences(&records);
        let mut output = Vec::new();
        for record in &records {
            if record["kind"] == "output" {
                output.extend(event_bytes(record));
            }
        }
        let mut expected = all_bytes.clone();
        for fragment in fragments {
            expected.extend_from_slice(fragment);
        }
        assert_eq!(output, expected);
        let input = records
            .iter()
            .find(|record| record["kind"] == "input")
            .unwrap();
        assert_eq!(event_bytes(input), all_bytes);
        let text = String::from_utf8_lossy(&output);
        assert!(text.contains("\u{1f600}"));
        assert!(text.contains("\u{1b}[31mred\u{1b}[0m"));
        assert_eq!(records.last().unwrap()["complete"], true);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn concurrent_input_and_output_preserve_sequence_and_bytes() {
        let dir = temp_dir("concurrent");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let handle = recorder.handle();
        let barrier = Arc::new(Barrier::new(2));
        let input_handle = handle.clone();
        let input_barrier = Arc::clone(&barrier);
        let input = thread::spawn(move || {
            input_barrier.wait();
            for i in 0..48u8 {
                input_handle.record_input(InputOrigin::Key, &[i, i.wrapping_add(1)]);
            }
        });
        let output_handle = handle.clone();
        let output = thread::spawn(move || {
            barrier.wait();
            for i in 0..48u8 {
                output_handle.record_output(&[0x80 | i, i]);
            }
        });
        input.join().unwrap();
        output.join().unwrap();
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        let records = read_records(status.path.as_ref().unwrap());
        assert_sequences(&records);
        let mut input_bytes = Vec::new();
        let mut output_bytes = Vec::new();
        for record in &records {
            match record["kind"].as_str().unwrap() {
                "input" => input_bytes.extend(event_bytes(record)),
                "output" => output_bytes.extend(event_bytes(record)),
                _ => {}
            }
        }
        let expected_input: Vec<u8> = (0..48u8).flat_map(|i| [i, i.wrapping_add(1)]).collect();
        let expected_output: Vec<u8> = (0..48u8).flat_map(|i| [0x80 | i, i]).collect();
        assert_eq!(input_bytes, expected_input);
        assert_eq!(output_bytes, expected_output);
        assert_eq!(records.last().unwrap()["complete"], true);
        assert_eq!(records.len(), 1 + 48 + 48 + 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn independent_concurrent_recordings_do_not_mix_events() {
        let dir = temp_dir("independent");
        let first = start_recorder(&dir, RecorderOptions::default());
        let second = start_recorder(&dir, RecorderOptions::default());
        assert_ne!(first.recording_id(), second.recording_id());
        assert_ne!(first.path(), second.path());
        let first_id = first.recording_id().to_owned();
        let second_id = second.recording_id().to_owned();
        let first_handle = first.handle();
        let second_handle = second.handle();
        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let t1 = thread::spawn(move || {
            b1.wait();
            for i in 0..32u8 {
                first_handle.record_output(&[b'A', i]);
                first_handle.record_input(InputOrigin::Key, &[b'a', i]);
            }
        });
        let b2 = Arc::clone(&barrier);
        let t2 = thread::spawn(move || {
            b2.wait();
            for i in 0..32u8 {
                second_handle.record_output(&[b'B', i]);
                second_handle.record_input(InputOrigin::Key, &[b'b', i]);
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let first_status = first.finalize(None);
        let second_status = second.finalize(None);
        let first_records = read_records(first_status.path.as_ref().unwrap());
        let second_records = read_records(second_status.path.as_ref().unwrap());
        assert_sequences(&first_records);
        assert_sequences(&second_records);
        assert_eq!(first_records[0]["recording_id"], first_id);
        assert_eq!(second_records[0]["recording_id"], second_id);
        for record in first_records.iter().skip(1) {
            if let Some(bytes) = record.get("bytes").and_then(Value::as_str) {
                let bytes = base64_decode(bytes);
                assert!(
                    bytes.starts_with(b"A") || bytes.starts_with(b"a"),
                    "{record}"
                );
            }
        }
        for record in second_records.iter().skip(1) {
            if let Some(bytes) = record.get("bytes").and_then(Value::as_str) {
                let bytes = base64_decode(bytes);
                assert!(
                    bytes.starts_with(b"B") || bytes.starts_with(b"b"),
                    "{record}"
                );
            }
        }
        assert_eq!(first_records.last().unwrap()["complete"], true);
        assert_eq!(second_records.last().unwrap()["complete"], true);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn queue_saturation_is_bounded_and_explicitly_incomplete() {
        let dir = temp_dir("saturation");
        let options = RecorderOptions {
            limits: RecordingLimits {
                queue_events: 2,
                queue_bytes: 1024,
            },
            paused_writer: true,
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let id = recorder.recording_id().to_owned();
        let path = recorder.path().unwrap().to_path_buf();
        let handle = recorder.handle();
        handle.record_output(b"one");
        handle.record_output(b"two");
        handle.record_output(b"three");
        handle.record_output(b"four");
        handle.record_output(b"five");
        #[cfg(test)]
        recorder.set_paused(false);
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        assert!(status
            .reason
            .as_deref()
            .unwrap()
            .contains("queue saturation"));
        let records = read_records(&path);
        assert_sequences(&records);
        assert_eq!(records[0]["recording_id"], id);
        let mut output = Vec::new();
        let mut gaps = Vec::new();
        for record in &records {
            match record["kind"].as_str().unwrap() {
                "output" => output.extend(event_bytes(record)),
                "recording_gap" => gaps.push(record.clone()),
                _ => {}
            }
        }
        assert_eq!(output, b"onetwo");
        assert_eq!(gaps.len(), 1, "{records:#?}");
        assert_eq!(gaps[0]["reason"], "queue_saturation");
        assert_eq!(gaps[0]["dropped_events"], 3);
        assert_eq!(gaps[0]["dropped_bytes"], "threefourfive".len() as u64);
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert!(end["reason"].as_str().unwrap().contains("queue saturation"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn recording_open_failure_marks_resources_failed_without_a_file() {
        let root = temp_dir("open-failure");
        let file = root.join("not-a-directory");
        fs::write(&file, b"blocker").unwrap();
        let recorder = TerminalRecorder::start(
            Some(file.join("recordings")),
            start_info(),
            RecorderOptions::default(),
        );
        recorder.handle().record_output(b"still works");
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Failed, "{status:?}");
        assert!(status.reason.is_some());
        let path = status.path.unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mid_stream_write_failure_is_explicit_and_never_complete() {
        let dir = temp_dir("disk-failure");
        let options = RecorderOptions {
            fail_once_after_records: Some(2),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        handle.record_output(b"first");
        handle.record_output(b"second");
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        assert!(status.reason.as_deref().unwrap().contains("injected"));
        let records = read_records(status.path.as_ref().unwrap());
        assert_eq!(records[0]["kind"], "terminal_start");
        assert_eq!(records[1]["kind"], "output");
        assert_eq!(records[2]["kind"], "recording_failure");
        assert_eq!(records[2]["operation"], "write");
        assert!(records[2]["message"].as_str().unwrap().contains("injected"));
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert!(end["reason"].as_str().unwrap().contains("injected"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn capture_options_are_independent() {
        let dir = temp_dir("capture");
        let options = RecorderOptions {
            capture: CaptureOptions {
                input: false,
                output: true,
            },
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        recorder.handle().record_input(InputOrigin::Key, b"secret");
        recorder.handle().record_output(b"visible");
        let status = recorder.finalize(None);
        let records = read_records(status.path.as_ref().unwrap());
        assert!(!records.iter().any(|record| record["kind"] == "input"));
        assert!(records.iter().any(|record| record["kind"] == "output"));

        let dir = temp_dir("capture-output-off");
        let options = RecorderOptions {
            capture: CaptureOptions {
                input: true,
                output: false,
            },
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        recorder.handle().record_input(InputOrigin::Key, b"kept");
        recorder.handle().record_output(b"hidden");
        let status = recorder.finalize(None);
        let records = read_records(status.path.as_ref().unwrap());
        assert!(records.iter().any(|record| record["kind"] == "input"));
        assert!(!records.iter().any(|record| record["kind"] == "output"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn capture_state_transitions_are_explicit_and_disable_payloads() {
        let dir = temp_dir("capture-transitions");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let id = recorder.recording_id().to_owned();
        let path = recorder.path().unwrap().to_path_buf();
        let handle = recorder.handle();
        handle.record_output(b"one");
        handle.set_capture(CaptureOptions {
            input: false,
            output: true,
        });
        handle.record_input(InputOrigin::Key, b"hidden-input");
        handle.record_output(b"two");
        handle.set_capture(CaptureOptions {
            input: false,
            output: false,
        });
        handle.record_input(InputOrigin::Paste, b"hidden-both");
        handle.record_output(b"hidden-output");
        handle.record_resize(120, 40);
        handle.set_capture(CaptureOptions {
            input: true,
            output: false,
        });
        handle.record_input(InputOrigin::Key, b"visible-input");
        handle.record_output(b"hidden-output-2");
        handle.set_capture(CaptureOptions {
            input: false,
            output: true,
        });
        handle.record_output(b"visible-output");
        let status = recorder.finalize(Some("exited: 0".into()));
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        assert_eq!(status.recording_id, id);
        let records = read_records(&path);
        assert_sequences(&records);
        assert_eq!(records[0]["kind"], "terminal_start");
        assert_eq!(records[0]["recording_id"], id);
        assert_eq!(records[0]["capture_input"], true);
        assert_eq!(records[0]["capture_output"], true);
        assert_eq!(
            records
                .iter()
                .filter(|r| r["kind"] == "terminal_start")
                .count(),
            1
        );

        let transitions: Vec<(bool, bool)> = records
            .iter()
            .filter(|r| r["kind"] == "capture_state")
            .map(|r| {
                (
                    r["input"].as_bool().unwrap(),
                    r["output"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            transitions,
            vec![(false, true), (false, false), (true, false), (false, true)]
        );
        let mut outputs = Vec::new();
        let mut inputs = Vec::new();
        let mut kinds = Vec::new();
        for record in &records {
            kinds.push(record["kind"].as_str().unwrap());
            match record["kind"].as_str().unwrap() {
                "output" => outputs.extend(event_bytes(record)),
                "input" => inputs.extend(event_bytes(record)),
                _ => {}
            }
        }
        assert_eq!(outputs, b"onetwovisible-output");
        assert_eq!(inputs, b"visible-input");
        assert!(
            !kinds.contains(&"resize"),
            "both disabled stays minimal: {kinds:?}"
        );
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], true);
        assert_eq!(end["terminal_end_confirmed"], true);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn writer_failure_finalizes_promptly_with_incomplete_end() {
        let dir = temp_dir("failure-finalize");
        let options = RecorderOptions {
            fail_once_after_records: Some(2),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        handle.record_output(b"first");
        handle.record_output(b"second");
        let start = std::time::Instant::now();
        let status = recorder.finalize(Some("exited: 0".into()));
        assert!(
            start.elapsed() < SHUTDOWN_TIMEOUT,
            "failed writer must not block finalization"
        );
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        assert!(status.reason.as_deref().unwrap().contains("injected"));
        let records = read_records(status.path.as_ref().unwrap());
        let failure = records
            .iter()
            .find(|record| record["kind"] == "recording_failure")
            .expect("failure marker");
        assert!(failure["message"].as_str().unwrap().contains("injected"));
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert!(end["reason"].as_str().unwrap().contains("injected"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shutdown_timeout_preserves_queued_event_and_never_commits_complete() {
        let dir = temp_dir("shutdown-timeout");
        let options = RecorderOptions {
            gate_after_records: Some(1),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        let lock_path = recording_lock_path(&path);
        handle.wait_until_gate_entered();
        handle.record_output(b"accepted-behind-gate");
        let start = Instant::now();
        let status = recorder.finalize(Some("exited: 0".into()));
        let elapsed = start.elapsed();
        assert!(
            elapsed >= SHUTDOWN_TIMEOUT && elapsed < SHUTDOWN_TIMEOUT + Duration::from_secs(1),
            "unexpected bounded shutdown duration: {elapsed:?}"
        );
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        assert!(status
            .reason
            .as_deref()
            .unwrap()
            .contains("shutdown deadline"));

        // The detached writer still owns the recording and its companion lock.
        let probe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        assert!(
            matches!(probe.try_lock(), Err(TryLockError::WouldBlock)),
            "detached writer must keep the companion lock until it finishes"
        );
        drop(probe);

        handle.release_gate();
        assert!(handle.wait_until_writer_finished(Duration::from_secs(5)));
        let final_status = handle.status();
        assert_eq!(
            final_status.state,
            RecordingState::Incomplete,
            "{final_status:?}"
        );
        assert!(final_status
            .reason
            .as_deref()
            .unwrap()
            .contains("shutdown deadline"));
        let records = read_records(&path);
        assert_sequences(&records);
        let mut output = Vec::new();
        for record in &records {
            match record["kind"].as_str().unwrap() {
                "output" => output.extend(event_bytes(record)),
                "terminal_end" => {
                    assert_eq!(record["confirmed"], true);
                    assert_eq!(record["status"], "exited: 0");
                }
                _ => {}
            }
        }
        assert_eq!(output, b"accepted-behind-gate");
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert_eq!(end["terminal_end_confirmed"], true);
        assert!(end["reason"]
            .as_str()
            .unwrap()
            .contains("shutdown deadline"));
        assert!(!records
            .iter()
            .any(|record| record["kind"] == "recording_end" && record["complete"] == true));
        assert!(
            wait_until_removed(&lock_path, Duration::from_secs(5)),
            "writer did not release companion lock on exit: {} still exists",
            lock_path.display()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shutdown_timeout_without_confirmed_terminal_status_keeps_end_unconfirmed() {
        let dir = temp_dir("shutdown-timeout-no-status");
        let options = RecorderOptions {
            gate_after_records: Some(1),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        handle.wait_until_gate_entered();
        handle.record_output(b"queued-without-status");
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        handle.release_gate();
        assert!(handle.wait_until_writer_finished(Duration::from_secs(5)));
        let records = read_records(&path);
        assert_sequences(&records);
        assert!(!records
            .iter()
            .any(|record| record["kind"] == "terminal_end"));
        assert!(records.iter().any(|record| record["kind"] == "output"));
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert_eq!(end["terminal_end_confirmed"], false);
        assert!(end["reason"]
            .as_str()
            .unwrap()
            .contains("shutdown deadline"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shutdown_timeout_races_with_normal_finalization_paths() {
        let dir = temp_dir("shutdown-timeout-race");
        let options = RecorderOptions {
            gate_after_records: Some(3),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        handle.record_output(b"event-before-terminal-end");
        let start = Instant::now();
        // Writer processes output (record 2) and terminal_end (record 3), then
        // blocks inside close finalization before recording_end.
        let status = recorder.finalize(Some("exited: 0".into()));
        assert!(start.elapsed() >= SHUTDOWN_TIMEOUT);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        handle.release_gate();
        assert!(handle.wait_until_writer_finished(Duration::from_secs(5)));
        let records = read_records(&path);
        assert_sequences(&records);
        assert!(records
            .iter()
            .any(|record| record["kind"] == "terminal_end"));
        assert!(records.iter().any(|record| record["kind"] == "output"));
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert_eq!(end["terminal_end_confirmed"], true);
        assert!(end["reason"]
            .as_str()
            .unwrap()
            .contains("shutdown deadline"));
        drop(handle);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shutdown_timeout_rewrites_already_flushed_complete_end() {
        let dir = temp_dir("shutdown-timeout-end-rewrite");
        let options = RecorderOptions {
            gate_after_end_write: true,
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        let status = recorder.finalize(Some("exited: 0".into()));
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        handle.release_gate();
        assert!(handle.wait_until_writer_finished(Duration::from_secs(5)));
        let final_status = handle.status();
        assert_eq!(
            final_status.state,
            RecordingState::Incomplete,
            "{final_status:?}"
        );
        let records = read_records(&path);
        assert_sequences(&records);
        let ends: Vec<&Value> = records
            .iter()
            .filter(|record| record["kind"] == "recording_end")
            .collect();
        assert_eq!(ends.len(), 1, "{records:#?}");
        assert_eq!(ends[0]["complete"], false);
        assert_eq!(ends[0]["terminal_end_confirmed"], true);
        assert!(ends[0]["reason"]
            .as_str()
            .unwrap()
            .contains("shutdown deadline"));
        assert!(!records
            .iter()
            .any(|record| record["kind"] == "recording_end" && record["complete"] == true));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn saturating_queue_exposes_retained_events_and_gap_while_active() {
        let dir = temp_dir("live-saturation");
        let options = RecorderOptions {
            limits: RecordingLimits {
                queue_events: 2,
                queue_bytes: 1024,
            },
            paused_writer: true,
            // Keep the timer out of the way so visibility depends on the
            // drain/gap flush policy rather than the one-second bound.
            flush_interval: Some(Duration::from_secs(60)),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !fs::read_to_string(&path)
            .unwrap_or_default()
            .contains("terminal_start")
        {
            assert!(
                Instant::now() < deadline,
                "writer did not flush start record"
            );
            thread::sleep(Duration::from_millis(5));
        }
        handle.record_output(b"one");
        handle.record_output(b"two");
        handle.record_output(b"three");
        handle.record_output(b"four");
        recorder.set_paused(false);
        let deadline = Instant::now() + Duration::from_secs(2);
        let records = loop {
            let text = fs::read_to_string(&path).unwrap_or_default();
            if let Ok(records) = text
                .lines()
                .map(serde_json::from_str::<Value>)
                .collect::<Result<Vec<_>, _>>()
            {
                let outputs: Vec<u8> = records
                    .iter()
                    .filter(|record| record["kind"] == "output")
                    .flat_map(event_bytes)
                    .collect();
                let gaps = records
                    .iter()
                    .filter(|record| record["kind"] == "recording_gap")
                    .count();
                if outputs == b"onetwo" && gaps == 1 {
                    break records;
                }
            }
            assert!(
                Instant::now() < deadline,
                "kept events/gap were not flushed while active; file: {text:?}"
            );
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(handle.status().state, RecordingState::Active);
        assert!(!records
            .iter()
            .any(|record| record["kind"] == "recording_end"));
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        let records = read_records(&path);
        assert_sequences(&records);
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn small_interactive_output_is_visible_before_finalize() {
        let dir = temp_dir("interactive-visible");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        handle.record_output(b"small-interactive-prompt");
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let text = fs::read_to_string(&path).unwrap_or_default();
            if let Ok(records) = text
                .lines()
                .map(serde_json::from_str::<Value>)
                .collect::<Result<Vec<_>, _>>()
            {
                let output: Vec<u8> = records
                    .iter()
                    .filter(|record| record["kind"] == "output")
                    .flat_map(event_bytes)
                    .collect();
                if output == b"small-interactive-prompt" {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "interactive output was not visible while active; file: {text:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(handle.status().state, RecordingState::Active);
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn sustained_output_flushes_while_queue_stays_busy() {
        let dir = temp_dir("sustained-visible");
        let options = RecorderOptions {
            limits: RecordingLimits {
                queue_events: 32,
                queue_bytes: 4096,
            },
            // Simulate a slow writer while the queue remains non-empty; the
            // timer must make records visible before the queue drains.
            writer_delay: Some(Duration::from_millis(60)),
            flush_interval: Some(Duration::from_millis(80)),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !fs::read_to_string(&path)
            .unwrap_or_default()
            .contains("terminal_start")
        {
            assert!(
                Instant::now() < deadline,
                "writer did not flush start record"
            );
            thread::sleep(Duration::from_millis(5));
        }
        for index in 0..10u8 {
            handle.record_output(&[b'a' + index; 8]);
        }
        let deadline = Instant::now() + Duration::from_millis(400);
        loop {
            let text = fs::read_to_string(&path).unwrap_or_default();
            if let Ok(records) = text
                .lines()
                .map(serde_json::from_str::<Value>)
                .collect::<Result<Vec<_>, _>>()
            {
                let outputs = records
                    .iter()
                    .filter(|record| record["kind"] == "output")
                    .count();
                if outputs >= 1 {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "sustained output exceeded the buffering interval; file: {text:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(handle.status().state, RecordingState::Active);
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        let records = read_records(&path);
        assert_sequences(&records);
        assert_eq!(
            records
                .iter()
                .filter(|record| record["kind"] == "output")
                .count(),
            10
        );
        assert_eq!(records.last().unwrap()["complete"], true);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn torn_partial_record_is_truncated_before_failure_marker() {
        let dir = temp_dir("torn-failure");
        let path = dir.join("recording.jsonl");
        fs::write(
            &path,
            "{\"seq\":1,\"kind\":\"terminal_start\"}\n{\"seq\":2,\"kind\":\"recording_end\",\"complete\":true",
        )
        .unwrap();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.seek(SeekFrom::End(0)).unwrap();
        let writer = BufWriter::new(file);
        let mut seq = 2u64;
        let mut records_written = 1u64;
        let reason = write_failure_marker(
            writer,
            &mut seq,
            &mut records_written,
            "write",
            "disk full mid-record",
            false,
            None,
        );
        assert_eq!(reason, "disk full mid-record");
        let records = read_records(&path);
        assert_eq!(records.len(), 3, "{records:#?}");
        assert!(records.iter().all(|record| record["complete"] != true));
        assert_eq!(records[1]["kind"], "recording_failure");
        assert_eq!(records[2]["kind"], "recording_end");
        assert_eq!(records[2]["complete"], false);
        assert!(records[2]["reason"]
            .as_str()
            .unwrap()
            .contains("disk full mid-record"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn companion_lock_unlink_preserves_replacement_path() {
        let dir = temp_dir("lock-replacement");
        let lock_path = dir.join("recording.jsonl.lock");
        let lock = RecordingLock::acquire(lock_path.clone()).unwrap();
        fs::remove_file(&lock_path).unwrap();
        fs::write(&lock_path, b"replacement-lock").unwrap();
        drop(lock);
        assert_eq!(
            fs::read_to_string(&lock_path).unwrap(),
            "replacement-lock",
            "a replaced lock path must not be unlinked by the old owner"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn application_recordings_directory_is_dedicated_and_isolated_in_tests() {
        let dir = terminal_recordings_dir().unwrap();
        assert!(dir.ends_with(Path::new(".gev").join("gevh").join("terminal-recordings")));
        assert!(
            dir.starts_with(crate::temp::tests_root()),
            "unit tests must not use the developer's real home: {}",
            dir.display()
        );
    }

    #[test]
    fn canonical_recording_directory_is_created_only_when_recording_starts() {
        let base = temp_dir("canonical-home");
        let home = base.join("home");
        let paths = crate::app_data::app_data_paths_for_home(&home).unwrap();
        assert!(!paths.terminal_recordings.exists());
        let recorder = start_recorder(&paths.terminal_recordings, RecorderOptions::default());
        let path = recorder.path().unwrap().to_path_buf();
        assert_eq!(path.parent(), Some(paths.terminal_recordings.as_path()));
        assert!(path.starts_with(std::path::absolute(&home).unwrap()));
        let handle = recorder.handle();
        handle.record_output(b"canonical");
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        let records = read_records(&path);
        assert_sequences(&records);
        assert_eq!(records.last().unwrap()["complete"], true);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn missing_recording_destination_fails_without_temp_fallback() {
        let recorder = TerminalRecorder::start(None, start_info(), RecorderOptions::default());
        let status = recorder.status();
        assert_eq!(status.state, RecordingState::Failed);
        assert!(status.path.is_none());
        assert!(status
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("cannot resolve application data directory")));
    }

    #[test]
    fn unwritable_recording_destination_fails_without_blocking_terminal() {
        let base = temp_dir("unwritable-destination");
        let blocker = base.join("not-a-directory");
        fs::write(&blocker, b"blocker").unwrap();
        let destination = blocker.join("terminal-recordings");
        let recorder = TerminalRecorder::start(
            Some(destination.clone()),
            start_info(),
            RecorderOptions::default(),
        );
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Failed, "{status:?}");
        assert!(status
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("cannot create recording directory")));
        assert!(!destination.exists());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn input_unknown_marker_persists_through_queue_saturation() {
        let dir = temp_dir("input-unknown-saturation");
        let options = RecorderOptions {
            limits: RecordingLimits {
                queue_events: 2,
                queue_bytes: 1024,
            },
            paused_writer: true,
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        for chunk in [b"one".as_slice(), b"two", b"three", b"four", b"five"] {
            handle.record_output(chunk);
        }
        let status = recorder.finalize_with_input_outcome(None, true);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        let reason = status.reason.as_deref().unwrap();
        assert!(reason.contains("queue saturation"), "{reason}");
        assert!(
            reason.contains("input delivery outcome unknown"),
            "{reason}"
        );
        let records = read_records(&path);
        assert_sequences(&records);
        assert!(records
            .iter()
            .any(|record| record["kind"] == "recording_gap"));
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert_eq!(end["input_evidence"], "unknown_in_flight");
        let end_reason = end["reason"].as_str().unwrap();
        assert!(end_reason.contains("queue saturation"), "{end_reason}");
        assert!(
            end_reason.contains("input delivery outcome unknown"),
            "{end_reason}"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn input_unknown_marker_persists_through_shutdown_timeout_rewrite() {
        let dir = temp_dir("input-unknown-timeout");
        let options = RecorderOptions {
            gate_after_end_write: true,
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        let status = recorder.finalize_with_input_outcome(Some("exited: 0".into()), true);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        let timeout_reason = status.reason.as_deref().unwrap();
        assert!(timeout_reason.contains("shutdown deadline"));
        assert!(timeout_reason.contains("input delivery outcome unknown"));
        handle.release_gate();
        assert!(handle.wait_until_writer_finished(Duration::from_secs(5)));
        let final_status = handle.status();
        assert_eq!(
            final_status.state,
            RecordingState::Incomplete,
            "{final_status:?}"
        );
        let final_reason = final_status.reason.as_deref().unwrap();
        assert!(final_reason.contains("shutdown deadline"));
        assert!(final_reason.contains("input delivery outcome unknown"));
        let records = read_records(&path);
        assert_sequences(&records);
        let ends: Vec<&Value> = records
            .iter()
            .filter(|record| record["kind"] == "recording_end")
            .collect();
        assert_eq!(ends.len(), 1, "{records:#?}");
        let end = ends[0];
        assert_eq!(end["complete"], false);
        assert_eq!(end["terminal_end_confirmed"], true);
        assert_eq!(end["input_evidence"], "unknown_in_flight");
        let reason = end["reason"].as_str().unwrap();
        assert!(reason.contains("shutdown deadline"), "{reason}");
        assert!(
            reason.contains("input delivery outcome unknown"),
            "{reason}"
        );
        assert!(!records
            .iter()
            .any(|record| record["kind"] == "recording_end" && record["complete"] == true));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn input_unknown_marker_persists_through_write_failure_marker() {
        let dir = temp_dir("input-unknown-failure");
        let options = RecorderOptions {
            paused_writer: true,
            fail_once_after_records: Some(2),
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        handle.record_output(b"first");
        handle.record_output(b"second");
        let status = recorder.finalize_with_input_outcome(Some("exited: 0".into()), true);
        assert_eq!(status.state, RecordingState::Incomplete, "{status:?}");
        let records = read_records(&path);
        assert_sequences(&records);
        assert!(records
            .iter()
            .any(|record| record["kind"] == "recording_failure"));
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert_eq!(end["input_evidence"], "unknown_in_flight");
        assert!(end["reason"].as_str().unwrap().contains("injected"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn complete_recordings_omit_input_evidence_and_tolerate_old_records() {
        let dir = temp_dir("input-evidence-compat");
        let recorder = start_recorder(&dir, RecorderOptions::default());
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        handle.record_input(InputOrigin::Paste, b"ok");
        let status = recorder.finalize(Some("exited: 0".into()));
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        let records = read_records(&path);
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], true);
        assert!(end.get("input_evidence").is_none());

        let old_end: Value = serde_json::from_str(
            "{\"format\":\"gevh-terminal-recording\",\"version\":1,\"seq\":2,\"timestamp_unix_ms\":1,\"kind\":\"recording_end\",\"complete\":true,\"event_count\":1,\"terminal_end_confirmed\":true}",
        )
        .unwrap();
        assert_eq!(old_end["complete"], true);
        assert!(old_end.get("input_evidence").is_none());

        let marked_end: Value = serde_json::from_str(
            "{\"format\":\"gevh-terminal-recording\",\"version\":1,\"seq\":2,\"timestamp_unix_ms\":1,\"kind\":\"recording_end\",\"complete\":false,\"event_count\":1,\"terminal_end_confirmed\":true,\"input_evidence\":\"unknown_in_flight\",\"reason\":\"input delivery outcome unknown at shutdown; input evidence may be incomplete\"}",
        )
        .unwrap();
        assert_eq!(marked_end["complete"], false);
        assert_eq!(marked_end["input_evidence"], "unknown_in_flight");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "manual bounded terminal recording overhead measurement"]
    fn measure_recording_overhead() {
        let dir = temp_dir("benchmark");
        let payload_bytes = 4 * 1024 * 1024usize;
        let chunk = [b'x'; 8192];
        let chunks = payload_bytes / chunk.len();
        // Keep the synthetic producer from saturating the default queue while
        // isolating hot-path enqueue and writer throughput.
        let options = RecorderOptions {
            limits: RecordingLimits {
                queue_events: chunks + 1,
                queue_bytes: payload_bytes + 1,
            },
            ..Default::default()
        };
        let recorder = start_recorder(&dir, options);
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        let start = std::time::Instant::now();
        for _ in 0..chunks {
            handle.record_output(&chunk);
        }
        let enqueue = start.elapsed();
        let status = recorder.finalize(None);
        let total = start.elapsed();
        assert_eq!(status.state, RecordingState::Complete, "{status:?}");
        let records = read_records(&path);
        let output_events = records
            .iter()
            .filter(|record| record["kind"] == "output")
            .count();
        let gaps = records
            .iter()
            .filter(|record| record["kind"] == "recording_gap")
            .count();
        assert_eq!(gaps, 0);
        assert_eq!(output_events, chunks);
        let file_bytes = fs::metadata(&path).unwrap().len();
        let payload_mib = payload_bytes as f64 / (1024.0 * 1024.0);
        eprintln!(
            "terminal-recording benchmark: payload={payload_mib:.1} MiB chunks={chunks} chunk_bytes=8192 enqueue_ms={:.3} total_ms={:.3} enqueue_mib_s={:.1} end_to_end_mib_s={:.1} file_bytes={file_bytes} expansion={:.3}x complete={}",
            enqueue.as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0,
            payload_mib / enqueue.as_secs_f64(),
            payload_mib / total.as_secs_f64(),
            file_bytes as f64 / payload_bytes as f64,
            status.state == RecordingState::Complete,
        );
        let _ = fs::remove_dir_all(dir);
    }
}
