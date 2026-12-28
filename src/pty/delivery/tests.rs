use super::*;
use crate::pty::emulator::Emulator;
use crate::pty::recording::{RecorderOptions, StartInfo, TerminalRecorder};
use serde_json::Value;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(3);

fn start_info() -> StartInfo {
    StartInfo {
        shell_path: "/bin/sh".into(),
        shell_title: "sh".into(),
        shell_argv: vec!["sh".into()],
        initial_columns: 80,
        initial_rows: 24,
        working_directory: None,
    }
}

struct Recording {
    _dir: crate::temp::TestDir,
    recorder: Option<TerminalRecorder>,
    handle: Option<TerminalRecorderHandle>,
    path: std::path::PathBuf,
}

impl Recording {
    fn start(label: &str) -> Self {
        let dir = crate::temp::TestDir::new(label);
        let path = dir.path().to_path_buf();
        let recorder =
            TerminalRecorder::start(Some(path.clone()), start_info(), RecorderOptions::default());
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();
        Self {
            _dir: dir,
            recorder: Some(recorder),
            handle: Some(handle),
            path,
        }
    }

    fn handle(&self) -> TerminalRecorderHandle {
        self.handle.clone().unwrap()
    }

    fn finalize_with_input_outcome(&mut self, input_incomplete: bool) {
        if let Some(recorder) = self.recorder.take() {
            let _ = recorder.finalize_with_input_outcome(None, input_incomplete);
        }
        self.handle = None;
    }

    fn finish(&mut self) -> Vec<(String, Vec<u8>)> {
        self.finalize_with_input_outcome(false);
        read_inputs(&self.path)
    }

    fn records_with_input_outcome(&mut self, input_incomplete: bool) -> Vec<Value> {
        self.finalize_with_input_outcome(input_incomplete);
        read_records(&self.path)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if let Some(recorder) = self.recorder.take() {
            let _ = recorder.finalize(None);
        }
    }
}

fn decode_bytes(record: &Value) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text = record["bytes"].as_str().unwrap();
    let bytes = text.as_bytes();
    let mut output = Vec::new();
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

fn read_inputs(path: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["kind"] == "input")
        .map(|record| {
            (
                record["origin"].as_str().unwrap().to_owned(),
                decode_bytes(&record),
            )
        })
        .collect()
}

fn read_records(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn reservation(reg: &Arc<WorkerRegistry>, workers: usize) -> TerminalResourceReservation {
    TerminalResourceReservation::acquire_in(reg, workers).unwrap()
}

fn emulator() -> Arc<Mutex<Emulator>> {
    Arc::new(Mutex::new(Emulator::with_history(24, 80, 10)))
}

fn registry(limit: usize) -> Arc<WorkerRegistry> {
    Arc::new(WorkerRegistry::new(limit))
}

fn spawn(
    writer: Box<dyn Write + Send>,
    emulator: Arc<Mutex<Emulator>>,
    recorder: Option<TerminalRecorderHandle>,
    limits: InputLimits,
    registry: Arc<WorkerRegistry>,
) -> InputDelivery {
    InputDelivery::spawn_with_registry(writer, emulator, recorder, limits, registry).unwrap()
}

struct Gate {
    state: Mutex<GateState>,
    wake: Condvar,
}

#[derive(Default)]
struct GateState {
    armed: bool,
    entered: bool,
    released: bool,
}

impl Gate {
    fn new() -> Self {
        Self {
            state: Mutex::new(GateState::default()),
            wake: Condvar::new(),
        }
    }

    fn block_next(&self) {
        let mut state = lock(&self.state);
        state.armed = true;
        state.entered = false;
        state.released = false;
    }

    fn wait_entered(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        loop {
            if state.entered {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .wake
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
    }

    fn release(&self) {
        let mut state = lock(&self.state);
        state.released = true;
        self.wake.notify_all();
    }
}

struct GateWriter {
    gate: Arc<Gate>,
    data: Arc<Mutex<Vec<u8>>>,
}

impl Write for GateWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = lock(&self.gate.state);
        if state.armed {
            state.armed = false;
            state.entered = true;
            self.gate.wake.notify_all();
            while !state.released {
                state = self
                    .gate
                    .wake
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
        drop(state);
        lock(&self.data).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type GatedWriter = (Box<dyn Write + Send>, Arc<Gate>, Arc<Mutex<Vec<u8>>>);

fn gate_writer() -> GatedWriter {
    let gate = Arc::new(Gate::new());
    let data = Arc::new(Mutex::new(Vec::new()));
    (
        Box::new(GateWriter {
            gate: Arc::clone(&gate),
            data: Arc::clone(&data),
        }),
        gate,
        data,
    )
}

struct CaptureWriter {
    data: Arc<Mutex<Vec<u8>>>,
    max_chunk: Option<usize>,
    interrupt_once: bool,
    interrupted: bool,
}

impl CaptureWriter {
    fn new(max_chunk: Option<usize>, interrupt_once: bool) -> (Self, Arc<Mutex<Vec<u8>>>) {
        let data = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                data: Arc::clone(&data),
                max_chunk,
                interrupt_once,
                interrupted: false,
            },
            data,
        )
    }
}

impl Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.interrupt_once && !self.interrupted {
            self.interrupted = true;
            return Err(io::Error::new(io::ErrorKind::Interrupted, "interrupted"));
        }
        let count = self
            .max_chunk
            .map(|max| buf.len().min(max))
            .unwrap_or(buf.len());
        lock(&self.data).extend_from_slice(&buf[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct PartialThenFail {
    data: Arc<Mutex<Vec<u8>>>,
    calls: usize,
}

impl Write for PartialThenFail {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.calls == 1 {
            let count = buf.len().min(3);
            lock(&self.data).extend_from_slice(&buf[..count]);
            Ok(count)
        } else {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "partial failure"))
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailWriter;

impl Write for FailWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "write failed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FlushFailWriter {
    data: Arc<Mutex<Vec<u8>>>,
}

impl Write for FlushFailWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        lock(&self.data).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("flush failed"))
    }
}

struct ZeroWriter;

impl Write for ZeroWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Ok(0)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn fifo_order_across_all_sources_and_paste_atomicity() {
    let mut recording = Recording::start("delivery-fifo");
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Key, b"k".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT), "writer did not enter first write");
    let paste = b"\x1b[200~paste\nbody\x1b[201~".to_vec();
    delivery
        .enqueue_bytes(InputOrigin::Paste, paste.clone())
        .unwrap();
    delivery
        .enqueue_bytes(InputOrigin::Mouse, b"\x1b[<0;1;1M".to_vec())
        .unwrap();
    delivery
        .enqueue_protocol_reply(b"\x1b[1;1R".to_vec())
        .unwrap();
    delivery
        .enqueue_bytes(InputOrigin::Key, b"x".to_vec())
        .unwrap();
    gate.release();
    assert!(delivery.wait_until_idle(WAIT), "delivery did not drain");
    let mut expected = b"k".to_vec();
    expected.extend_from_slice(&paste);
    expected.extend_from_slice(b"\x1b[<0;1;1M\x1b[1;1R");
    expected.push(b'x');
    assert_eq!(*lock(&data), expected);
    let _ = delivery.close();
    assert_eq!(
        recording.finish(),
        vec![
            ("key".into(), b"k".to_vec()),
            ("paste".into(), b"\x1b[200~paste\nbody\x1b[201~".to_vec()),
            ("mouse".into(), b"\x1b[<0;1;1M".to_vec()),
            ("protocol_reply".into(), b"\x1b[1;1R".to_vec()),
            ("key".into(), b"x".to_vec()),
        ]
    );
}

#[test]
fn interrupted_and_chunked_writes_keep_one_paste_recording() {
    let mut recording = Recording::start("delivery-chunked");
    let (writer, data) = CaptureWriter::new(Some(3), true);
    let mut delivery = spawn(
        Box::new(writer),
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    let paste = b"\x1b[200~chunked paste payload\x1b[201~".to_vec();
    delivery
        .enqueue_bytes(InputOrigin::Paste, paste.clone())
        .unwrap();
    delivery
        .enqueue_bytes(InputOrigin::Key, b"z".to_vec())
        .unwrap();
    assert!(delivery.wait_until_idle(WAIT));
    let mut expected = paste.clone();
    expected.push(b'z');
    assert_eq!(*lock(&data), expected);
    let _ = delivery.close();
    assert_eq!(
        recording.finish(),
        vec![("paste".into(), paste), ("key".into(), b"z".to_vec()),]
    );
}

#[test]
fn partial_failure_records_only_confirmed_prefix_and_reports_once() {
    let mut recording = Recording::start("delivery-partial");
    let data = Arc::new(Mutex::new(Vec::new()));
    let writer = PartialThenFail {
        data: Arc::clone(&data),
        calls: 0,
    };
    let mut delivery = spawn(
        Box::new(writer),
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"abcdef".to_vec())
        .unwrap();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(*lock(&data), b"abc");
    let status = delivery.status();
    assert_eq!(status.partial_ops, 1);
    assert_eq!(status.partial_written_bytes, 3);
    assert_eq!(status.partial_undelivered_bytes, 3);
    let feedback = delivery.take_feedback().expect("partial feedback");
    assert!(feedback.contains("partially written"), "{feedback}");
    assert!(feedback.contains("3 of 6"), "{feedback}");
    let _ = delivery.close();
    assert_eq!(recording.finish(), vec![("paste".into(), b"abc".to_vec())]);
}

#[test]
fn write_zero_write_and_flush_failures_are_distinguished() {
    let mut fail_recording = Recording::start("delivery-write-fail");
    let mut delivery = spawn(
        Box::new(FailWriter),
        emulator(),
        Some(fail_recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Key, b"xy".to_vec())
        .unwrap();
    assert!(delivery.wait_until_idle(WAIT));
    let status = delivery.status();
    assert_eq!(status.failed_ops, 1);
    assert_eq!(status.failed_written_bytes, 0);
    let feedback = delivery.take_feedback().expect("write failure feedback");
    assert!(feedback.contains("Terminal input failed"), "{feedback}");
    assert!(feedback.contains("0 of 2"), "{feedback}");
    let _ = delivery.close();
    assert!(fail_recording.finish().is_empty());

    let mut zero_delivery = spawn(
        Box::new(ZeroWriter),
        emulator(),
        None,
        InputLimits::default(),
        registry(4),
    );
    zero_delivery
        .enqueue_bytes(InputOrigin::Mouse, b"m".to_vec())
        .unwrap();
    assert!(zero_delivery.wait_until_idle(WAIT));
    assert_eq!(zero_delivery.status().failed_ops, 1);
    let feedback = zero_delivery.take_feedback().expect("write-zero feedback");
    assert!(feedback.contains("WriteZero"), "{feedback}");
    let _ = zero_delivery.close();

    let mut flush_recording = Recording::start("delivery-flush-fail");
    let flush_data = Arc::new(Mutex::new(Vec::new()));
    let mut flush_delivery = spawn(
        Box::new(FlushFailWriter {
            data: Arc::clone(&flush_data),
        }),
        emulator(),
        Some(flush_recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    flush_delivery
        .enqueue_bytes(InputOrigin::Paste, b"ok".to_vec())
        .unwrap();
    assert!(flush_delivery.wait_until_idle(WAIT));
    assert_eq!(*lock(&flush_data), b"ok");
    let status = flush_delivery.status();
    assert_eq!(status.failed_ops, 1);
    assert_eq!(status.failed_written_bytes, 2);
    let feedback = flush_delivery.take_feedback().expect("flush feedback");
    assert!(feedback.contains("flush failed"), "{feedback}");
    let _ = flush_delivery.close();
    assert_eq!(
        flush_recording.finish(),
        vec![("paste".into(), b"ok".to_vec())]
    );
}

#[test]
fn byte_and_operation_limits_include_in_flight_payloads() {
    let limits = InputLimits {
        base_bytes: 16,
        base_ops: 8,
        reply_reserve_bytes: 0,
        reply_reserve_ops: 0,
    };
    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(writer, emulator(), None, limits, registry(4));
    delivery
        .enqueue_bytes(InputOrigin::Key, b"four".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let status = delivery.status();
    assert!(status.in_flight.is_some());
    assert_eq!(status.accounted_bytes, 4);
    assert_eq!(status.accounted_ops, 1);
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"twelve bytes".to_vec())
        .unwrap();
    let status = delivery.status();
    assert_eq!(status.accounted_bytes, 16);
    assert_eq!(status.accounted_ops, 2);
    let rejection = delivery
        .enqueue_bytes(InputOrigin::Key, b"x".to_vec())
        .unwrap_err();
    assert!(matches!(
        rejection,
        InputRejection::QueueFull {
            origin: InputOrigin::Key,
            bytes: 1
        }
    ));
    gate.release();
    assert!(delivery.wait_until_idle(WAIT));
    assert!(delivery
        .enqueue_bytes(InputOrigin::Key, b"y".to_vec())
        .is_ok());
    assert!(delivery.wait_until_idle(WAIT));
    let _ = delivery.close();

    let op_limits = InputLimits {
        base_bytes: 1024,
        base_ops: 2,
        reply_reserve_bytes: 0,
        reply_reserve_ops: 0,
    };
    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut ops = spawn(writer, emulator(), None, op_limits, registry(4));
    ops.enqueue_bytes(InputOrigin::Key, b"a".to_vec()).unwrap();
    assert!(gate.wait_entered(WAIT));
    ops.enqueue_bytes(InputOrigin::Key, b"b".to_vec()).unwrap();
    let rejection = ops
        .enqueue_bytes(InputOrigin::Key, b"c".to_vec())
        .unwrap_err();
    assert!(matches!(
        rejection,
        InputRejection::QueueFull {
            origin: InputOrigin::Key,
            ..
        }
    ));
    assert_eq!(ops.status().rejected_before_acceptance_ops, 1);
    gate.release();
    assert!(ops.wait_until_idle(WAIT));
    let _ = ops.close();
}

#[test]
fn protocol_reply_reserve_preserves_fifo_and_overflow_is_bounded() {
    let limits = InputLimits {
        base_bytes: 12,
        base_ops: 2,
        reply_reserve_bytes: 4,
        reply_reserve_ops: 1,
    };
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(writer, emulator(), None, limits, registry(4));
    delivery
        .enqueue_bytes(InputOrigin::Key, b"first".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    delivery
        .enqueue_bytes(InputOrigin::Mouse, b"1234567".to_vec())
        .unwrap();
    let user_overflow = delivery
        .enqueue_bytes(InputOrigin::Key, b"u".to_vec())
        .unwrap_err();
    assert!(matches!(user_overflow, InputRejection::QueueFull { .. }));
    delivery.enqueue_protocol_reply(b"repl".to_vec()).unwrap();
    let reply_overflow = delivery
        .enqueue_protocol_reply(b"extra".to_vec())
        .unwrap_err();
    assert!(matches!(reply_overflow, InputRejection::QueueFull { .. }));
    assert_eq!(delivery.status().protocol_replies_dropped, 1);
    gate.release();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(&*lock(&data), b"first1234567repl");
    let _ = delivery.close();
}

#[test]
fn enqueue_rejection_never_writes_or_records() {
    let mut recording = Recording::start("delivery-reject");
    let limits = InputLimits {
        base_bytes: 4,
        base_ops: 4,
        reply_reserve_bytes: 0,
        reply_reserve_ops: 0,
    };
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        limits,
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Key, b"1234".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    assert!(matches!(
        delivery.enqueue_bytes(InputOrigin::Paste, b"5678".to_vec()),
        Err(InputRejection::QueueFull { .. })
    ));
    gate.release();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(&*lock(&data), b"1234");
    let status = delivery.status();
    assert_eq!(status.rejected_before_acceptance_ops, 1);
    let _ = delivery.close();
    assert_eq!(recording.finish(), vec![("key".into(), b"1234".to_vec())]);
}

#[test]
fn notepad_mode_change_between_enqueue_and_delivery_rejects_or_reframes() {
    let recording = Recording::start("delivery-notepad-mode");
    let emu = emulator();
    lock(&emu).feed(b"\x1b[?2004h");
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        Arc::clone(&emu),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Key, b"a".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    delivery.enqueue_notepad("line1\nline2").unwrap();
    lock(&emu).feed(b"\x1b[?2004l");
    gate.release();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(&*lock(&data), b"a");
    let status = delivery.status();
    assert_eq!(status.delivery_rejected_ops, 1);
    let feedback = delivery.take_feedback().expect("delivery refusal feedback");
    assert!(
        feedback.contains("Note paste refused at delivery"),
        "{feedback}"
    );
    assert!(feedback.contains("multiline"), "{feedback}");

    // A later single-line Notepad paste uses the current (disabled) snapshot
    // and is delivered raw without applying stale enqueue-time framing.
    delivery.enqueue_notepad("single").unwrap();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(&*lock(&data), b"asingle");
    let _ = delivery.close();
    let mut recording = recording;
    assert_eq!(
        recording.finish(),
        vec![
            ("key".into(), b"a".to_vec()),
            ("paste".into(), b"single".to_vec()),
        ]
    );
}

#[test]
fn close_cancels_queued_reports_and_marks_in_flight_unknown() {
    let mut recording = Recording::start("delivery-close");
    let reg = registry(4);
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        Arc::clone(&reg),
    );
    delivery
        .enqueue_bytes(InputOrigin::Key, b"first".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"queued".to_vec())
        .unwrap();
    delivery
        .enqueue_bytes(InputOrigin::Mouse, b"more".to_vec())
        .unwrap();
    let report = delivery.close();
    assert_eq!(report.cancelled_ops, 2);
    assert_eq!(report.cancelled_bytes, 10);
    assert_eq!(report.unknown_in_flight_origin, Some(InputOrigin::Key));
    assert_eq!(report.unknown_in_flight_bytes, 5);
    assert!(!report.joined_idle_writer);
    let feedback = delivery.take_feedback().expect("close feedback");
    assert!(feedback.contains("cancelled"), "{feedback}");
    assert!(feedback.contains("unknown outcome"), "{feedback}");
    let (abandoned, bytes, live) = reg.abandoned_snapshot();
    assert_eq!((abandoned, bytes, live), (1, 5, 1));
    gate.release();
    assert!(delivery.wait_for_writer_finished(WAIT));
    assert!(reg.wait_for_no_abandoned(WAIT));
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
    assert_eq!(&*lock(&data), b"first");
    assert_eq!(recording.finish(), vec![("key".into(), b"first".to_vec())]);
}

#[test]
fn recorder_finalized_before_late_writer_is_not_reopened_or_corrupted() {
    let mut recording = Recording::start("delivery-recorder-shutdown");
    let reg = registry(4);
    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        Arc::clone(&reg),
    );
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"late-bytes".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let report = delivery.close();
    assert_eq!(report.unknown_in_flight_bytes, 10);
    let before = {
        let recorder = recording.recorder.take().unwrap();
        let _ = recorder.finalize_with_input_outcome(None, true);
        std::fs::read(&recording.path).unwrap()
    };
    recording.handle = None;
    gate.release();
    assert!(delivery.wait_for_writer_finished(WAIT));
    assert!(reg.wait_for_no_abandoned(WAIT));
    let after = std::fs::read(&recording.path).unwrap();
    assert_eq!(before, after, "late writer changed a finalized recording");
    let records = read_records(&recording.path);
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], false);
    assert_eq!(end["input_evidence"], "unknown_in_flight");
    assert!(end["reason"]
        .as_str()
        .unwrap()
        .contains("input delivery outcome unknown"));
    assert!(!records.iter().any(|record| record["kind"] == "input"));
    assert!(records
        .iter()
        .all(|record| record["kind"] != "recording_gap"));
}

#[test]
fn worker_registry_bounds_live_and_abandoned_resources_and_reclaims() {
    let reg = registry(2);
    let (writer1, gate, _data1) = gate_writer();
    gate.block_next();
    let mut first = spawn(
        writer1,
        emulator(),
        None,
        InputLimits::default(),
        Arc::clone(&reg),
    );
    first
        .enqueue_bytes(InputOrigin::Key, b"park".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let (writer2, _data2) = CaptureWriter::new(None, false);
    let mut second = spawn(
        Box::new(writer2),
        emulator(),
        None,
        InputLimits::default(),
        Arc::clone(&reg),
    );
    let error = InputDelivery::spawn_with_registry(
        Box::new(CaptureWriter::new(None, false).0),
        emulator(),
        None,
        InputLimits::default(),
        Arc::clone(&reg),
    )
    .err()
    .expect("resource limit must reject another terminal writer");
    let message = error.to_string();
    assert!(
        message.contains("terminal resource limit reached"),
        "{message}"
    );
    assert!(message.contains("2/2"), "{message}");

    let report = first.close();
    assert_eq!(report.unknown_in_flight_bytes, 4);
    assert_eq!(reg.abandoned_snapshot(), (1, 4, 2));
    gate.release();
    assert!(first.wait_for_writer_finished(WAIT));
    assert!(reg.wait_for_no_abandoned(WAIT));
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 1));

    let (writer3, _data3) = CaptureWriter::new(None, false);
    let mut third = spawn(
        Box::new(writer3),
        emulator(),
        None,
        InputLimits::default(),
        Arc::clone(&reg),
    );
    assert!(second.close().joined_idle_writer);
    assert!(third.close().joined_idle_writer);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn closing_idle_delivery_releases_worker() {
    let reg = registry(2);
    let (writer, _data) = CaptureWriter::new(None, false);
    let mut delivery = spawn(
        Box::new(writer),
        emulator(),
        None,
        InputLimits::default(),
        Arc::clone(&reg),
    );
    let report = delivery.close();
    assert!(report.joined_idle_writer);
    assert_eq!(report.cancelled_ops, 0);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
    assert!(delivery.status().writer_finished);
}

#[test]
fn blocked_reader_with_completed_writer_retains_reservation() {
    let reg = registry(2);
    let res = reservation(&reg, 2);
    let (writer_guard, _) = res.claim_worker().unwrap();
    let (reader_guard, reader_token) = res.claim_worker().unwrap();
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 1));
    drop(writer_guard);
    res.mark_abandoned(reader_token, 0);
    assert_eq!(reg.abandoned_snapshot(), (1, 0, 1));
    drop(reader_guard);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn blocked_writer_with_completed_reader_retains_reservation() {
    let reg = registry(2);
    let res = reservation(&reg, 2);
    let (writer_guard, writer_token) = res.claim_worker().unwrap();
    let (reader_guard, _) = res.claim_worker().unwrap();
    drop(reader_guard);
    res.mark_abandoned(writer_token, 5);
    assert_eq!(reg.abandoned_snapshot(), (1, 5, 1));
    drop(writer_guard);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn both_blocked_workers_retain_one_reservation() {
    let reg = registry(3);
    let res = reservation(&reg, 2);
    let (writer_guard, writer_token) = res.claim_worker().unwrap();
    let (reader_guard, reader_token) = res.claim_worker().unwrap();
    res.mark_abandoned(writer_token, 7);
    res.mark_abandoned(reader_token, 0);
    assert_eq!(reg.abandoned_snapshot(), (2, 7, 1));
    drop(writer_guard);
    assert_eq!(reg.abandoned_snapshot(), (1, 0, 1));
    drop(reader_guard);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn final_worker_exit_releases_reservation_exactly_once() {
    let reg = registry(3);
    let first = reservation(&reg, 2);
    let (w1, _) = first.claim_worker().unwrap();
    let (r1, _) = first.claim_worker().unwrap();
    let second = reservation(&reg, 2);
    let (w2, _) = second.claim_worker().unwrap();
    let (r2, _) = second.claim_worker().unwrap();
    assert_eq!(reg.abandoned_snapshot().2, 2);
    drop(w1);
    drop(r1);
    assert_eq!(
        reg.abandoned_snapshot().2,
        1,
        "releasing the first reservation must decrement occupancy exactly once"
    );
    drop(w2);
    assert_eq!(reg.abandoned_snapshot().2, 1);
    drop(r2);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn repeated_abandoned_reader_cycles_cannot_exceed_resource_limit() {
    let reg = registry(2);
    let mut blocked = Vec::new();
    for cycle in 0..2 {
        let res = reservation(&reg, 2);
        let (writer_guard, _) = res.claim_worker().unwrap();
        let (reader_guard, reader_token) = res.claim_worker().unwrap();
        drop(writer_guard);
        res.mark_abandoned(reader_token, 0);
        blocked.push(reader_guard);
        assert_eq!(reg.abandoned_snapshot().2, cycle + 1);
    }
    let error = TerminalResourceReservation::acquire_in(&reg, 2)
        .err()
        .expect("resource limit must reject another terminal");
    let message = error.to_string();
    assert!(
        message.contains("terminal resource limit reached"),
        "{message}"
    );
    assert!(message.contains("2/2"), "{message}");
    assert!(message.contains("readers or input writers"), "{message}");

    drop(blocked.remove(0));
    assert_eq!(reg.abandoned_snapshot(), (1, 0, 1));
    let replacement = reservation(&reg, 2);
    assert_eq!(reg.abandoned_snapshot().2, 2);
    replacement.cancel_pending_workers(2);
    assert_eq!(reg.abandoned_snapshot().2, 1);
    drop(blocked.remove(0));
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn startup_rollback_waits_for_live_worker_and_releases_cancelled_slots() {
    let reg = registry(1);
    let res = reservation(&reg, 2);
    let (writer_guard, _) = res.claim_worker().unwrap();
    res.cancel_pending_workers(1);
    assert_eq!(
        reg.abandoned_snapshot().2,
        1,
        "cancelling the unspawned worker must not release a live worker's reservation"
    );
    drop(writer_guard);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));

    let unspawned = reservation(&reg, 2);
    unspawned.cancel_pending_workers(2);
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
}

#[test]
fn concurrent_final_worker_exit_releases_reservation_once() {
    use std::sync::Barrier;
    let reg = registry(4);
    for _ in 0..40 {
        let res = reservation(&reg, 2);
        let (writer_guard, _) = res.claim_worker().unwrap();
        let (reader_guard, _) = res.claim_worker().unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let writer_barrier = Arc::clone(&barrier);
        let writer = thread::spawn(move || {
            writer_barrier.wait();
            drop(writer_guard);
        });
        let reader_barrier = Arc::clone(&barrier);
        let reader = thread::spawn(move || {
            reader_barrier.wait();
            drop(reader_guard);
        });
        writer.join().unwrap();
        reader.join().unwrap();
        assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
    }
}

#[test]
fn detached_writer_exit_releases_unified_reservation() {
    let reg = registry(2);
    let res = reservation(&reg, 2);
    let (reader_guard, _) = res.claim_worker().unwrap();
    drop(reader_guard);
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = InputDelivery::spawn_with_reservation(
        res,
        writer,
        emulator(),
        None,
        InputLimits::default(),
    )
    .unwrap();
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"parked".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 1));
    let report = delivery.close();
    assert_eq!(report.unknown_in_flight_origin, Some(InputOrigin::Paste));
    assert_eq!(reg.abandoned_snapshot(), (1, 6, 1));
    gate.release();
    assert!(delivery.wait_for_writer_finished(WAIT));
    assert!(reg.wait_for_no_abandoned(WAIT));
    assert_eq!(reg.abandoned_snapshot(), (0, 0, 0));
    assert_eq!(&*lock(&data), b"parked");
}

#[test]
fn successful_delivery_shutdown_remains_complete_with_one_paste_event() {
    let mut recording = Recording::start("d2-success");
    let (writer, data) = CaptureWriter::new(None, false);
    let mut delivery = spawn(
        Box::new(writer),
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    let payload = b"\x1b[200~ok\x1b[201~".to_vec();
    delivery
        .enqueue_bytes(InputOrigin::Paste, payload.clone())
        .unwrap();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(&*lock(&data), &payload);
    let report = delivery.close();
    assert_eq!(report.unknown_in_flight_origin, None);
    let records = recording.records_with_input_outcome(false);
    let inputs: Vec<&Value> = records
        .iter()
        .filter(|record| record["kind"] == "input")
        .collect();
    assert_eq!(inputs.len(), 1, "{records:#?}");
    assert_eq!(inputs[0]["origin"], "paste");
    assert_eq!(decode_bytes(inputs[0]), payload);
    assert!(records
        .iter()
        .all(|record| record["kind"] != "recording_gap"));
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], true);
    assert!(end.get("input_evidence").is_none());
}

#[test]
fn cancelled_queued_input_without_inflight_keeps_complete_recording() {
    let mut recording = Recording::start("d2-cancelled");
    let (writer, data) = CaptureWriter::new(None, false);
    let mut delivery = spawn(
        Box::new(writer),
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery.set_paused(true);
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"queued-payload".to_vec())
        .unwrap();
    let status = delivery.status();
    assert_eq!(status.queued_ops, 1);
    assert_eq!(status.queued_bytes, 14);
    assert!(status.in_flight.is_none());
    let report = delivery.close();
    assert_eq!(report.cancelled_ops, 1);
    assert_eq!(report.cancelled_bytes, 14);
    assert_eq!(report.unknown_in_flight_origin, None);
    assert!(report.joined_idle_writer);
    assert!(lock(&data).is_empty());
    let records = recording.records_with_input_outcome(false);
    assert!(!records.iter().any(|record| record["kind"] == "input"));
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], true);
    assert!(end.get("input_evidence").is_none());
}

#[test]
fn shutdown_with_unresolved_inflight_marks_input_evidence_incomplete() {
    let mut recording = Recording::start("d2-unknown");
    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"unknown-payload".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let report = delivery.close();
    assert_eq!(report.unknown_in_flight_origin, Some(InputOrigin::Paste));
    assert_eq!(report.unknown_in_flight_bytes, 15);
    let records = recording.records_with_input_outcome(true);
    assert!(!records.iter().any(|record| record["kind"] == "input"));
    assert!(records
        .iter()
        .all(|record| record["kind"] != "recording_gap"));
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], false);
    assert_eq!(end["terminal_end_confirmed"], false);
    assert_eq!(end["input_evidence"], "unknown_in_flight");
    assert!(end["reason"]
        .as_str()
        .unwrap()
        .contains("input delivery outcome unknown"));
    assert!(end["reason"].as_str().unwrap().contains("incomplete"));
    assert!(end.get("dropped_bytes").is_none());
    gate.release();
    assert!(delivery.wait_for_writer_finished(WAIT));
}

#[test]
fn partial_delivery_failure_before_shutdown_records_confirmed_prefix_only() {
    let mut recording = Recording::start("d2-partial");
    let data = Arc::new(Mutex::new(Vec::new()));
    let writer = PartialThenFail {
        data: Arc::clone(&data),
        calls: 0,
    };
    let mut delivery = spawn(
        Box::new(writer),
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"abcdef".to_vec())
        .unwrap();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(*lock(&data), b"abc");
    let status = delivery.status();
    assert_eq!(status.partial_ops, 1);
    assert_eq!(status.partial_undelivered_bytes, 3);
    let report = delivery.close();
    assert_eq!(report.unknown_in_flight_origin, None);
    let records = recording.records_with_input_outcome(false);
    let inputs: Vec<(String, Vec<u8>)> = records
        .iter()
        .filter(|record| record["kind"] == "input")
        .map(|record| {
            (
                record["origin"].as_str().unwrap().to_owned(),
                decode_bytes(record),
            )
        })
        .collect();
    assert_eq!(inputs, vec![("paste".into(), b"abc".to_vec())]);
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], true);
    assert!(end.get("input_evidence").is_none());
}

#[test]
fn writer_completion_between_close_and_finalize_keeps_incomplete_marker() {
    let mut recording = Recording::start("d2-before-finalize");
    let reg = registry(4);
    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        Arc::clone(&reg),
    );
    delivery
        .enqueue_bytes(InputOrigin::Paste, b"late-bytes".to_vec())
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let report = delivery.close();
    assert_eq!(report.unknown_in_flight_origin, Some(InputOrigin::Paste));
    gate.release();
    assert!(delivery.wait_for_writer_finished(WAIT));
    assert!(reg.wait_for_no_abandoned(WAIT));
    let records = recording.records_with_input_outcome(true);
    let pastes: Vec<Vec<u8>> = records
        .iter()
        .filter(|record| record["kind"] == "input")
        .map(decode_bytes)
        .collect();
    assert_eq!(pastes, vec![b"late-bytes".to_vec()]);
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], false);
    assert_eq!(end["input_evidence"], "unknown_in_flight");
    assert!(records
        .iter()
        .all(|record| record["kind"] != "recording_gap"));
}

#[test]
fn writer_completion_racing_recorder_finalization_preserves_marker_and_integrity() {
    for iteration in 0..6 {
        let mut recording = Recording::start(&format!("d2-race-{iteration}"));
        let reg = registry(4);
        let (writer, gate, _data) = gate_writer();
        gate.block_next();
        let mut delivery = spawn(
            writer,
            emulator(),
            Some(recording.handle()),
            InputLimits::default(),
            Arc::clone(&reg),
        );
        let payload = b"race-payload".to_vec();
        delivery
            .enqueue_bytes(InputOrigin::Paste, payload.clone())
            .unwrap();
        assert!(gate.wait_entered(WAIT));
        let report = delivery.close();
        assert_eq!(report.unknown_in_flight_origin, Some(InputOrigin::Paste));
        let recorder = recording.recorder.take().unwrap();
        recording.handle = None;
        let finalizer = thread::spawn(move || {
            recorder.finalize_with_input_outcome(Some("exited: 0".into()), true)
        });
        gate.release();
        let status = finalizer.join().unwrap();
        assert_eq!(
            status.state,
            crate::pty::recording::RecordingState::Incomplete
        );
        assert!(delivery.wait_for_writer_finished(WAIT));
        assert!(reg.wait_for_no_abandoned(WAIT));
        let records = read_records(&recording.path);
        for (index, record) in records.iter().enumerate() {
            assert_eq!(record["seq"], (index + 1) as u64, "{records:#?}");
        }
        assert_eq!(
            records
                .iter()
                .filter(|record| record["kind"] == "recording_end")
                .count(),
            1
        );
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], false);
        assert_eq!(end["terminal_end_confirmed"], true);
        assert_eq!(end["input_evidence"], "unknown_in_flight");
        assert!(end["reason"]
            .as_str()
            .unwrap()
            .contains("input delivery outcome unknown"));
        for input in records.iter().filter(|record| record["kind"] == "input") {
            assert_eq!(decode_bytes(input), payload);
        }
        assert!(records
            .iter()
            .all(|record| record["kind"] != "recording_gap"));
    }
}

#[test]
fn external_input_tickets_confirm_after_delivery_and_preserve_run_atomicity() {
    let mut recording = Recording::start("delivery-ticket-order");
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        Some(recording.handle()),
        InputLimits::default(),
        registry(4),
    );
    let first = delivery
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Key,
            bytes: b"k".to_vec(),
        }])
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    assert_eq!(first.outcome(), None, "queue admission is not confirmation");
    let run = delivery
        .enqueue_segments(vec![
            InputSegment {
                origin: InputOrigin::Paste,
                bytes: b"echo".to_vec(),
            },
            InputSegment {
                origin: InputOrigin::Key,
                bytes: b"\r".to_vec(),
            },
        ])
        .unwrap();
    let other = delivery
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Key,
            bytes: b"x".to_vec(),
        }])
        .unwrap();
    assert_eq!(run.outcome(), None);
    assert_eq!(other.outcome(), None);
    gate.release();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(first.outcome(), Some(InputOutcome::Confirmed { bytes: 1 }));
    assert_eq!(run.outcome(), Some(InputOutcome::Confirmed { bytes: 5 }));
    assert_eq!(other.outcome(), Some(InputOutcome::Confirmed { bytes: 1 }));
    assert_eq!(&*lock(&data), b"kecho\rx");
    let _ = delivery.close();
    assert_eq!(
        recording.finish(),
        vec![
            ("key".into(), b"k".to_vec()),
            ("paste".into(), b"echo".to_vec()),
            ("key".into(), b"\r".to_vec()),
            ("key".into(), b"x".to_vec()),
        ]
    );
}

#[test]
fn external_input_ticket_cancellation_failure_and_close_are_distinct() {
    let (writer, gate, data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        None,
        InputLimits::default(),
        registry(4),
    );
    let first = delivery
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Key,
            bytes: b"a".to_vec(),
        }])
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let cancelled = delivery
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Paste,
            bytes: b"cancel-me".to_vec(),
        }])
        .unwrap();
    cancelled.cancel();
    gate.release();
    assert!(delivery.wait_until_idle(WAIT));
    assert_eq!(first.outcome(), Some(InputOutcome::Confirmed { bytes: 1 }));
    assert_eq!(cancelled.outcome(), Some(InputOutcome::Cancelled));
    assert_eq!(&*lock(&data), b"a");
    let _ = delivery.close();

    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut delivery = spawn(
        writer,
        emulator(),
        None,
        InputLimits::default(),
        registry(4),
    );
    let in_flight = delivery
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Key,
            bytes: b"first".to_vec(),
        }])
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let queued = delivery
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Paste,
            bytes: b"queued".to_vec(),
        }])
        .unwrap();
    let report = delivery.close();
    assert_eq!(report.cancelled_ops, 1);
    assert_eq!(queued.outcome(), Some(InputOutcome::Cancelled));
    assert_eq!(
        in_flight.outcome(),
        Some(InputOutcome::Unknown {
            reason: "terminal input closed while delivery was in flight".into()
        })
    );
    gate.release();
    assert!(delivery.wait_for_writer_finished(WAIT));
    assert_eq!(
        in_flight.outcome(),
        Some(InputOutcome::Unknown {
            reason: "terminal input closed while delivery was in flight".into()
        }),
        "late writer completion cannot overwrite the unknown close outcome"
    );

    let mut failed = spawn(
        Box::new(PartialThenFail {
            data: Arc::new(Mutex::new(Vec::new())),
            calls: 0,
        }),
        emulator(),
        None,
        InputLimits::default(),
        registry(4),
    );
    let partial = failed
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Paste,
            bytes: b"abcdef".to_vec(),
        }])
        .unwrap();
    assert!(failed.wait_until_idle(WAIT));
    match partial.outcome() {
        Some(InputOutcome::Failed {
            written,
            total,
            reason,
        }) => {
            assert_eq!((written, total), (3, 6));
            assert!(
                reason.contains("BrokenPipe") || reason.contains("partial"),
                "{reason}"
            );
        }
        other => panic!("expected failed outcome, got {other:?}"),
    }
    let _ = failed.close();

    let limits = InputLimits {
        base_bytes: 4,
        base_ops: 1,
        reply_reserve_bytes: 0,
        reply_reserve_ops: 0,
    };
    let (writer, gate, _data) = gate_writer();
    gate.block_next();
    let mut saturated = spawn(writer, emulator(), None, limits, registry(4));
    let admitted = saturated
        .enqueue_segments(vec![InputSegment {
            origin: InputOrigin::Paste,
            bytes: b"four".to_vec(),
        }])
        .unwrap();
    assert!(gate.wait_entered(WAIT));
    let rejected = match saturated.enqueue_segments(vec![InputSegment {
        origin: InputOrigin::Key,
        bytes: b"x".to_vec(),
    }]) {
        Err(rejection) => rejection,
        Ok(_) => panic!("full input queue accepted another operation"),
    };
    assert!(matches!(rejected, InputRejection::QueueFull { .. }));
    gate.release();
    assert!(saturated.wait_until_idle(WAIT));
    assert_eq!(
        admitted.outcome(),
        Some(InputOutcome::Confirmed { bytes: 4 })
    );
    let _ = saturated.close();
}
