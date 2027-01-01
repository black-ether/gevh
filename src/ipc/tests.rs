//! Focused local IPC transport, discovery, authorization and protocol tests.

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::cli::{TestAutoStartProcess, TestAutoStartSpawn};
use super::discovery::{
    allocate_instance_directory, build_descriptor, build_descriptor_with_headless,
    discover_instances_in, read_instance_descriptor, write_instance_descriptor,
};
use super::identity::{InstanceId, QualifiedTerminalId};
use super::protocol::{
    self, decode_response, WireRequest, WireResponse, MAX_DESCRIPTOR_BYTES,
    MAX_LIST_RESPONSE_BYTES, MAX_REQUEST_FRAME_BYTES, MAX_RESPONSE_FRAME_BYTES,
};
use super::server::{ServerLimits, ServerThreadTracker, TerminalServer};
use super::transport::{self, LocalStream, PeerStatus};
use super::*;
#[cfg(not(unix))]
use crate::temp::TestDir;
use crate::{
    ShellId, TerminalAccessError, TerminalCapture, TerminalCreateOptions, TerminalCreation,
    TerminalCursor, TerminalDimensions, TerminalInputAction, TerminalInputOutcome,
    TerminalInputReceipt, TerminalPlacement, TerminalRecording, TerminalRecordingState,
    TerminalResize, TerminalScreenRow, TerminalStatus, TerminalSummary,
};

#[cfg(unix)]
struct ShortTestBase {
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for ShortTestBase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
fn short_test_dir(_label: &str) -> (ShortTestBase, PathBuf) {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(format!(
        "/tmp/gevh-q62-c1-t-{}-{unique}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    (ShortTestBase { path: path.clone() }, path)
}

#[cfg(not(unix))]
fn short_test_dir(label: &str) -> (TestDir, PathBuf) {
    let base = TestDir::new(label);
    let path = base.path().to_path_buf();
    (base, path)
}

pub(super) fn runtime_root(label: &str) -> (impl Sized, PathBuf) {
    let (base, base_path) = short_test_dir(label);
    let root = base_path.join("runtime");
    #[cfg(windows)]
    crate::ipc::create_owned_directory_all(&root).unwrap();
    #[cfg(not(windows))]
    fs::create_dir_all(&root).unwrap();
    (base, root)
}

pub(crate) struct StalledProbeArtifact {
    directory: PathBuf,
    acceptor: Option<(transport::Acceptor, transport::AcceptorWake)>,
}

impl Drop for StalledProbeArtifact {
    fn drop(&mut self) {
        self.acceptor.take();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// A valid runtime artifact whose endpoint listens but never accepts the
/// discovery probe, giving a deterministic deadline consumer on every platform.
pub(crate) fn stalled_probe_artifact(root: &Path, name: &str) -> StalledProbeArtifact {
    let directory = root.join(name);
    #[cfg(windows)]
    crate::ipc::create_owned_directory(&directory).unwrap();
    #[cfg(not(windows))]
    fs::create_dir_all(&directory).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let marker = directory.join(crate::temp::ARTIFACT_MARKER);
    let lock = directory.join(crate::temp::ARTIFACT_LOCK);
    #[cfg(windows)]
    {
        use std::io::Write;
        let mut marker_file = crate::ipc::create_owned_file_new(&marker, false, true).unwrap();
        marker_file
            .write_all(
                crate::temp::artifact_marker_contents(crate::app_data::TMP_RUNTIME).as_bytes(),
            )
            .unwrap();
        drop(crate::ipc::create_owned_file_new(&lock, true, true).unwrap());
    }
    #[cfg(not(windows))]
    {
        fs::write(
            &marker,
            crate::temp::artifact_marker_contents(crate::app_data::TMP_RUNTIME),
        )
        .unwrap();
        fs::write(&lock, b"").unwrap();
    }
    let descriptor = build_descriptor(&directory, InstanceId::generate()).unwrap();
    let acceptor = transport::bind(&descriptor.endpoint, 1).unwrap();
    write_instance_descriptor(&directory, &descriptor).unwrap();
    StalledProbeArtifact {
        directory,
        acceptor: Some(acceptor),
    }
}

fn shell(id: u64) -> ShellId {
    ShellId::parse_decimal(&id.to_string()).expect("valid shell id")
}

fn summary(id: ShellId, title: &str) -> TerminalSummary {
    TerminalSummary {
        id,
        title: title.to_owned(),
        status: TerminalStatus::Running,
        dimensions: Some(TerminalDimensions {
            columns: 80,
            rows: 24,
        }),
        placement: TerminalPlacement::Attached { placements: 1 },
        exit: None,
    }
}

fn capture(id: ShellId, text: &str) -> TerminalCapture {
    TerminalCapture {
        terminal: summary(id, "sh"),
        cursor: TerminalCursor {
            column: text.len().min(80) as u16,
            row: 0,
            visible: true,
        },
        alternate: false,
        rows: vec![TerminalScreenRow {
            text: text.to_owned(),
            wrapped: false,
        }],
    }
}

fn fake_responder(
    dispatcher: ServerDispatcher,
    stop: Arc<AtomicBool>,
    operations: Arc<AtomicUsize>,
    handler: impl Fn(&Operation) -> Result<OperationResult, TerminalAccessError> + Send + 'static,
) -> JoinHandle<()> {
    thread::spawn(move || {
        while !stop.load(Ordering::Acquire) {
            let Some(pending) = dispatcher.recv_timeout(Duration::from_millis(10)) else {
                continue;
            };
            operations.fetch_add(1, Ordering::Relaxed);
            let result = handler(pending.operation());
            let _ = pending.respond(result);
        }
    })
}

fn echo_handler() -> impl Fn(&Operation) -> Result<OperationResult, TerminalAccessError> + Send {
    |operation| match operation {
        Operation::List | Operation::ListStatus => Ok(OperationResult::List(vec![
            summary(shell(0), "alpha"),
            summary(shell(1), "beta"),
        ])),
        Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => {
            Ok(OperationResult::Capture(capture(
                terminal.shell_id(),
                &format!("terminal {}", terminal.shell_id()),
            )))
        }
        Operation::Input { .. }
        | Operation::New { .. }
        | Operation::Kill { .. }
        | Operation::Resize { .. }
        | Operation::Recording { .. }
        | Operation::Stop
        | Operation::Subscribe
        | Operation::SubscribeFrames { .. }
        | Operation::Attach { .. }
        | Operation::AttachWorkspace { .. } => {
            unreachable!("non-list/capture operation in fake handler")
        }
    }
}

fn raw_connect(instance: &DiscoveredInstance) -> Arc<dyn LocalStream> {
    let deadline = Instant::now() + Duration::from_secs(2);
    transport::connect(instance.endpoint(), deadline).expect("raw connection")
}

fn wait_for_ipc_state(
    what: &str,
    mut ready: impl FnMut() -> bool,
    diagnostics: impl Fn() -> String,
) -> Duration {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(2);
    loop {
        if ready() {
            return start.elapsed();
        }
        assert!(
            Instant::now() < deadline,
            "{what} after {:?}; {}",
            start.elapsed(),
            diagnostics()
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn raw_send_body(stream: &Arc<dyn LocalStream>, body: &[u8], deadline: Instant) {
    protocol::write_frame(stream.as_ref(), body, MAX_REQUEST_FRAME_BYTES, deadline).unwrap();
}

fn raw_send_request(stream: &Arc<dyn LocalStream>, request: &WireRequest, deadline: Instant) {
    let body = serde_json::to_vec(request).unwrap();
    raw_send_body(stream, &body, deadline);
}

fn raw_read_response(stream: &Arc<dyn LocalStream>, deadline: Instant) -> WireResponse {
    let body = protocol::read_frame(stream.as_ref(), MAX_RESPONSE_FRAME_BYTES, deadline).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn raw_error(stream: &Arc<dyn LocalStream>, deadline: Instant) -> WireError {
    raw_read_response(stream, deadline)
        .error
        .expect("expected error response")
}

fn valid_request(instance: &DiscoveredInstance) -> WireRequest {
    WireRequest::list(instance.instance_id())
}

#[test]
fn list_and_capture_round_trip_with_fake_dispatcher() {
    let (_base, root) = runtime_root("ipc-roundtrip");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let server_threads = server.thread_tracker();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        echo_handler(),
    );
    let instance = server.instance().unwrap().clone();
    assert_eq!(instance.directory().parent(), Some(root.as_path()));
    assert_eq!(
        instance.descriptor().instance_id,
        *server.instance_id().unwrap()
    );

    let listed = request_list(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(listed.instance_id, *instance.instance_id());
    assert_eq!(listed.terminals.len(), 2);
    assert_eq!(
        listed.terminals[0].qualified_id.instance_id(),
        instance.instance_id()
    );
    assert_eq!(listed.terminals[0].summary.id, shell(0));
    assert_eq!(
        listed.terminals[0].qualified_id.to_string(),
        format!("{}:0", instance.instance_id())
    );

    let target = listed.terminals[1].qualified_id.clone();
    let captured = request_capture(&instance, &target, Duration::from_secs(2)).unwrap();
    assert_eq!(captured.qualified_id, target);
    assert_eq!(captured.capture.terminal.id, shell(1));
    assert_eq!(captured.capture.rows[0].text, "terminal 1");
    assert_eq!(operations.load(Ordering::Relaxed), 2);

    stop.store(true, Ordering::Release);
    server.shutdown();
    let _ = responder.join();
    assert!(!instance.directory().exists());
    assert_eq!(server_threads.live(), 0);
}

#[test]
fn protocol_version_instance_operation_and_frame_errors_are_structured() {
    let (_base, root) = runtime_root("ipc-protocol-errors");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let server_threads = server.thread_tracker();
    let instance = server.instance().unwrap().clone();
    let deadline_for = || Instant::now() + Duration::from_secs(2);

    let stream = raw_connect(&instance);
    let mut request = valid_request(&instance);
    request.v = 99;
    raw_send_request(&stream, &request, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::UnsupportedVersion
    );

    let stream = raw_connect(&instance);
    let mut request = valid_request(&instance);
    request.instance_id = InstanceId::generate();
    raw_send_request(&stream, &request, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::InstanceMismatch
    );

    let stream = raw_connect(&instance);
    let body = serde_json::to_vec(&serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.instance_id().to_string(),
        "op": "frobnicate"
    }))
    .unwrap();
    raw_send_body(&stream, &body, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::UnknownOperation
    );

    let stream = raw_connect(&instance);
    let body = serde_json::to_vec(&serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.instance_id().to_string(),
        "op": "capture",
        "id": "not-qualified"
    }))
    .unwrap();
    raw_send_body(&stream, &body, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::InvalidTerminalId
    );

    let old_instance = InstanceId::generate();
    let stream = raw_connect(&instance);
    let body = serde_json::to_vec(&serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.instance_id().to_string(),
        "op": "capture",
        "id": format!("{old_instance}:0")
    }))
    .unwrap();
    raw_send_body(&stream, &body, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::InstanceMismatch
    );

    let stream = raw_connect(&instance);
    raw_send_body(&stream, b"{not json", deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::BadRequest
    );

    let stream = raw_connect(&instance);
    let body = serde_json::to_vec(&serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.instance_id().to_string(),
        "op": "list",
        "unexpected": true
    }))
    .unwrap();
    raw_send_body(&stream, &body, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::BadRequest
    );

    // Empty length prefix is rejected before allocation.
    let stream = raw_connect(&instance);
    protocol::write_all_deadline(stream.as_ref(), &[0, 0, 0, 0], deadline_for()).unwrap();
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::BadRequest
    );

    // An oversized declared frame is rejected from the header alone.
    let stream = raw_connect(&instance);
    let oversized = u32::try_from(MAX_REQUEST_FRAME_BYTES + 1)
        .unwrap()
        .to_be_bytes();
    protocol::write_all_deadline(stream.as_ref(), &oversized, deadline_for()).unwrap();
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::TooLarge
    );

    // Incomplete frames terminate the connection without crashing the server.
    let stream = raw_connect(&instance);
    protocol::write_all_deadline(stream.as_ref(), &[0, 0, 0, 10, 1, 2], deadline_for()).unwrap();
    drop(stream);
    thread::sleep(Duration::from_millis(50));

    // Server still responds to a fresh connection after incomplete/oversized
    // failures. A valid request reaches the (unserviced) dispatcher; a second
    // request is bounded by the queue/connection deadline.
    let stream = raw_connect(&instance);
    let mut request = valid_request(&instance);
    request.v = 7;
    raw_send_request(&stream, &request, deadline_for());
    assert_eq!(
        raw_error(&stream, deadline_for()).code,
        WireErrorCode::UnsupportedVersion
    );

    // Input operations validate their additive fields without changing the
    // v1 list/capture request shape or compatibility behavior.
    let qualified = format!("{}:0", instance.instance_id());
    for body in [
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "run",
            "id": qualified,
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "send",
            "id": qualified,
            "text": "x",
            "key": "enter",
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "key",
            "id": qualified,
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "key",
            "id": qualified,
            "key": "ctrl_c",
            "text": "x",
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "list",
            "text": "x",
        }),
    ] {
        let stream = raw_connect(&instance);
        raw_send_body(&stream, &serde_json::to_vec(&body).unwrap(), deadline_for());
        assert_eq!(
            raw_error(&stream, deadline_for()).code,
            WireErrorCode::BadRequest,
            "{body}"
        );
    }

    server.shutdown();
    assert_eq!(server_threads.live(), 0);
}

#[test]
fn response_decode_rejects_version_instance_and_shape_mismatches() {
    let instance = InstanceId::generate();
    let other = InstanceId::generate();
    let operation = Operation::List;

    let body = format!(
        r#"{{"v":2,"instance_id":"{instance}","error":{{"code":"bad_request","message":"x"}}}}"#
    );
    assert_eq!(
        match decode_response(body.as_bytes(), &instance, &operation) {
            Err(error) => error.code,
            Ok(_) => panic!("version mismatch accepted"),
        },
        WireErrorCode::UnsupportedVersion
    );

    let body = format!(
        r#"{{"v":1,"instance_id":"{other}","error":{{"code":"bad_request","message":"x"}}}}"#
    );
    assert_eq!(
        match decode_response(body.as_bytes(), &instance, &operation) {
            Err(error) => error.code,
            Ok(_) => panic!("instance mismatch accepted"),
        },
        WireErrorCode::InstanceMismatch
    );

    let malformed = b"{broken";
    assert_eq!(
        match decode_response(malformed, &instance, &operation) {
            Err(error) => error.code,
            Ok(_) => panic!("malformed response accepted"),
        },
        WireErrorCode::BadRequest
    );

    let body = format!(r#"{{"v":1,"instance_id":"{instance}"}}"#);
    assert_eq!(
        match decode_response(body.as_bytes(), &instance, &operation) {
            Err(error) => error.code,
            Ok(_) => panic!("empty response accepted"),
        },
        WireErrorCode::BadRequest
    );
}

#[test]
fn list_and_capture_responses_enforce_independent_serialized_bounds() {
    let (_base, root) = runtime_root("ipc-response-bounds");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = Arc::clone(&calls);
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        move |operation| match operation {
            Operation::List | Operation::ListStatus => {
                if handler_calls.fetch_add(1, Ordering::Relaxed) == 0 {
                    Ok(OperationResult::List(
                        (0..32)
                            .map(|index| {
                                summary(shell(index), &"x".repeat(MAX_LIST_RESPONSE_BYTES / 16))
                            })
                            .collect(),
                    ))
                } else {
                    Ok(OperationResult::List(vec![summary(shell(0), "small")]))
                }
            }
            Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => {
                Ok(OperationResult::Capture(TerminalCapture {
                    terminal: summary(terminal.shell_id(), "huge"),
                    cursor: TerminalCursor {
                        column: 0,
                        row: 0,
                        visible: true,
                    },
                    alternate: false,
                    rows: vec![TerminalScreenRow {
                        // Control characters expand sixfold in JSON, exceeding
                        // the global serialized response bound while remaining
                        // below the Q6.1 text-byte limit.
                        text: "\u{1}".repeat(2 * 1024 * 1024),
                        wrapped: false,
                    }],
                }))
            }
            Operation::Input { .. }
            | Operation::New { .. }
            | Operation::Kill { .. }
            | Operation::Resize { .. }
            | Operation::Recording { .. }
            | Operation::Stop
            | Operation::Subscribe
            | Operation::SubscribeFrames { .. }
            | Operation::Attach { .. }
            | Operation::AttachWorkspace { .. } => {
                unreachable!("non-list/capture operation in bounds handler")
            }
        },
    );
    let instance = server.instance().unwrap().clone();

    let list_error = request_list(&instance, Duration::from_secs(2)).unwrap_err();
    assert_eq!(
        list_error.wire_error().map(|error| error.code),
        Some(WireErrorCode::TooLarge)
    );

    let capture_error = request_capture(
        &instance,
        &QualifiedTerminalId::new(instance.instance_id().clone(), shell(0)),
        Duration::from_secs(5),
    )
    .unwrap_err();
    assert_eq!(
        capture_error.wire_error().map(|error| error.code),
        Some(WireErrorCode::TooLarge)
    );

    // The server remains healthy and can serialize a small response after
    // rejecting oversized ones without truncating them.
    let recovered = request_list(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(recovered.terminals.len(), 1);
    assert_eq!(recovered.terminals[0].summary.title, "small");

    stop.store(true, Ordering::Release);
    server.shutdown();
    let _ = responder.join();
}

struct ChunkReadStream {
    chunks: Mutex<VecDeque<Vec<u8>>>,
    delay: Duration,
}

impl LocalStream for ChunkReadStream {
    fn read(&self, buffer: &mut [u8], deadline: Instant) -> io::Result<usize> {
        if !self.delay.is_zero() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "deadline"));
            }
            thread::sleep(self.delay.min(remaining));
        }
        let mut chunks = self.chunks.lock().unwrap();
        let Some(front) = chunks.front_mut() else {
            return Ok(0);
        };
        let take = front.len().min(buffer.len()).min(1);
        buffer[..take].copy_from_slice(&front[..take]);
        front.drain(..take);
        if front.is_empty() {
            chunks.pop_front();
        }
        Ok(take)
    }

    fn write(&self, _buffer: &[u8], _deadline: Instant) -> io::Result<usize> {
        Err(io::Error::other("read-only mock"))
    }

    fn peer_status(&self) -> PeerStatus {
        PeerStatus::Open
    }

    fn cancel(&self) {}
}

struct ChunkWriteStream {
    written: Mutex<Vec<u8>>,
    chunk: usize,
    delay: Duration,
}

impl LocalStream for ChunkWriteStream {
    fn read(&self, _buffer: &mut [u8], _deadline: Instant) -> io::Result<usize> {
        Ok(0)
    }

    fn write(&self, buffer: &[u8], deadline: Instant) -> io::Result<usize> {
        if !self.delay.is_zero() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "deadline"));
            }
            thread::sleep(self.delay.min(remaining));
        }
        let take = buffer.len().min(self.chunk).max(1);
        self.written
            .lock()
            .unwrap()
            .extend_from_slice(&buffer[..take]);
        Ok(take)
    }

    fn peer_status(&self) -> PeerStatus {
        PeerStatus::Open
    }

    fn cancel(&self) {}
}

fn framed_bytes(body: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(body.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn framing_handles_partial_io_and_absolute_deadlines() {
    // Partial writes and one-byte reads reconstruct exactly one frame.
    let body = br#"{"v":1,"instance_id":"0123456789abcdef0123456789abcdef","op":"list"}"#;
    let writer = ChunkWriteStream {
        written: Mutex::new(Vec::new()),
        chunk: 3,
        delay: Duration::ZERO,
    };
    protocol::write_frame(
        &writer,
        body,
        MAX_REQUEST_FRAME_BYTES,
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(*writer.written.lock().unwrap(), framed_bytes(body));

    let bytes = framed_bytes(body);
    let reader = ChunkReadStream {
        chunks: Mutex::new(VecDeque::from(
            bytes
                .chunks(1)
                .map(|chunk| chunk.to_vec())
                .collect::<Vec<_>>(),
        )),
        delay: Duration::ZERO,
    };
    let read = protocol::read_frame(
        &reader,
        MAX_REQUEST_FRAME_BYTES,
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(read, body);

    // Incremental input cannot extend an absolute deadline.
    let bytes = framed_bytes(&[b'x'; 200]);
    let slow_reader = ChunkReadStream {
        chunks: Mutex::new(VecDeque::from(vec![bytes])),
        delay: Duration::from_millis(5),
    };
    let start = Instant::now();
    let error =
        protocol::read_frame(&slow_reader, 1024, start + Duration::from_millis(30)).unwrap_err();
    assert!(matches!(error, protocol::FrameError::Deadline), "{error:?}");
    assert!(
        start.elapsed() < Duration::from_millis(200),
        "incremental input extended the deadline: {:?}",
        start.elapsed()
    );

    let slow_writer = ChunkWriteStream {
        written: Mutex::new(Vec::new()),
        chunk: 1,
        delay: Duration::from_millis(5),
    };
    let start = Instant::now();
    let error = protocol::write_frame(
        &slow_writer,
        &[b'y'; 200],
        1024,
        start + Duration::from_millis(30),
    )
    .unwrap_err();
    assert!(matches!(error, protocol::FrameError::Deadline), "{error:?}");
    assert!(
        start.elapsed() < Duration::from_millis(200),
        "slow writes extended the deadline: {:?}",
        start.elapsed()
    );

    // Incomplete header/body and immediate close are distinct errors.
    let partial_header = ChunkReadStream {
        chunks: Mutex::new(VecDeque::from(vec![vec![0, 0]])),
        delay: Duration::ZERO,
    };
    assert!(matches!(
        protocol::read_frame(
            &partial_header,
            1024,
            Instant::now() + Duration::from_secs(1)
        ),
        Err(protocol::FrameError::Incomplete)
    ));
    let partial_body = ChunkReadStream {
        chunks: Mutex::new(VecDeque::from(vec![vec![0, 0, 0, 4, 1]])),
        delay: Duration::ZERO,
    };
    assert!(matches!(
        protocol::read_frame(&partial_body, 1024, Instant::now() + Duration::from_secs(1)),
        Err(protocol::FrameError::Incomplete)
    ));
    let empty = ChunkReadStream {
        chunks: Mutex::new(VecDeque::new()),
        delay: Duration::ZERO,
    };
    assert!(matches!(
        protocol::read_frame(&empty, 1024, Instant::now() + Duration::from_secs(1)),
        Err(protocol::FrameError::Closed)
    ));
}

#[test]
fn workspace_input_deadline_bounds_stalls_not_total_transfer() {
    // Steady progress: total transfer far exceeds the stall bound, but
    // no single gap does, so the frame completes.
    let body = [b'x'; 100];
    let steady = ChunkReadStream {
        chunks: Mutex::new(VecDeque::from(vec![framed_bytes(&body)])),
        delay: Duration::from_millis(2),
    };
    let start = Instant::now();
    let read = protocol::read_workspace_input(
        &steady,
        1024,
        start + Duration::from_secs(5),
        Duration::from_millis(30),
    )
    .unwrap();
    assert_eq!(read, body);
    assert!(
        start.elapsed() > Duration::from_millis(100),
        "transfer did not actually outlast the stall bound: {:?}",
        start.elapsed()
    );

    // A silent gap longer than the stall bound still fails.
    let stalled = ChunkReadStream {
        chunks: Mutex::new(VecDeque::from(vec![framed_bytes(&body)])),
        delay: Duration::from_millis(50),
    };
    let error = protocol::read_workspace_input(
        &stalled,
        1024,
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(30),
    )
    .unwrap_err();
    assert!(matches!(error, protocol::FrameError::Deadline), "{error:?}");
}

#[test]
fn slow_partial_client_is_bounded_by_connection_deadline() {
    let (_base, root) = runtime_root("ipc-slow-client");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 2,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_millis(120),
    };
    let (server, _dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();
    let stream = raw_connect(&instance);
    protocol::write_all_deadline(
        stream.as_ref(),
        &[0, 0, 0, 50, 1],
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    let start = Instant::now();
    let mut byte = [0u8; 1];
    let result = loop {
        match stream.read(&mut byte, start + Duration::from_secs(1)) {
            Ok(read) => break Ok(read),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => break Err(error),
        }
    };
    match result {
        Ok(0) => {}
        Ok(read) => panic!("unexpected byte {read} after server deadline"),
        Err(error) => panic!("unexpected read error after server deadline: {error}"),
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(80) && elapsed < Duration::from_secs(1),
        "server deadline was not enforced promptly: {elapsed:?}"
    );
    server.shutdown();
}

#[test]
fn slow_worker_does_not_starve_other_connections_beyond_deadline() {
    let (_base, root) = runtime_root("ipc-worker-deadline");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 1,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_millis(150),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();

    let slow_started = Instant::now();
    let slow = raw_connect(&instance);
    // A partial frame takes the only worker until its connection deadline.
    protocol::write_all_deadline(
        slow.as_ref(),
        &[0, 0, 0, 20],
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    thread::sleep(Duration::from_millis(20));

    let client = raw_connect(&instance);
    let start = Instant::now();
    raw_send_request(
        &client,
        &valid_request(&instance),
        start + Duration::from_secs(1),
    );
    let pending = dispatcher
        .recv_timeout(Duration::from_secs(1))
        .expect("request reaches dispatcher after slow worker deadline");
    let _ = pending.respond(Ok(OperationResult::List(vec![summary(shell(0), "ok")])));
    let response = raw_read_response(&client, start + Duration::from_secs(2));
    assert!(response.error.is_none());
    let elapsed = start.elapsed();
    let since_slow_started = slow_started.elapsed();
    assert!(
        since_slow_started >= Duration::from_millis(120)
            && elapsed < Duration::from_secs(1),
        "worker scheduling did not respect bounded deadline: since_slow={since_slow_started:?} since_client={elapsed:?}"
    );
    drop(slow);
    server.shutdown();
}

#[test]
fn disconnected_request_is_cancelled_before_dispatch() {
    let (_base, root) = runtime_root("ipc-disconnected");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 2,
        max_pending_requests: 4,
        max_pending_responses: 4,
        connection_deadline: Duration::from_secs(1),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();

    let stream = raw_connect(&instance);
    raw_send_request(
        &stream,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    drop(stream);
    thread::sleep(Duration::from_millis(100));
    assert!(
        dispatcher.try_recv().is_none(),
        "disconnected request must not be dispatched"
    );

    // Server remains healthy for a live request.
    let stream = raw_connect(&instance);
    raw_send_request(
        &stream,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    let pending = dispatcher
        .recv_timeout(Duration::from_secs(1))
        .expect("live request dispatched");
    let _ = pending.respond(Ok(OperationResult::List(Vec::new())));
    let response = raw_read_response(&stream, Instant::now() + Duration::from_secs(1));
    assert!(response.error.is_none());
    server.shutdown();
}

#[test]
fn expired_pending_requests_are_skipped_and_client_deadline_is_enforced() {
    let (_base, root) = runtime_root("ipc-expired");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 2,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_millis(100),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();

    let stream = raw_connect(&instance);
    raw_send_request(
        &stream,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    thread::sleep(Duration::from_millis(180));
    assert!(
        dispatcher.try_recv().is_none(),
        "expired queued request must be skipped without dispatch"
    );
    drop(stream);

    // A client timeout is enforced against an unserviced request, and the
    // disconnected/cancelled pending item is not dispatched later.
    let start = Instant::now();
    let error = request_list(&instance, Duration::from_millis(80)).unwrap_err();
    let elapsed = start.elapsed();
    assert!(matches!(error, ClientError::Io(_)), "{error:?}");
    assert!(
        elapsed >= Duration::from_millis(50) && elapsed < Duration::from_secs(1),
        "client timeout not enforced: {elapsed:?}"
    );
    thread::sleep(Duration::from_millis(50));
    assert!(dispatcher.try_recv().is_none());

    // Fresh request still works with a responsive dispatcher.
    let thread_dispatcher = thread::spawn(move || {
        if let Some(pending) = dispatcher.recv_timeout(Duration::from_secs(1)) {
            let _ = pending.respond(Ok(OperationResult::List(vec![summary(shell(3), "fresh")])));
        }
    });
    let listed = request_list(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(listed.terminals[0].summary.title, "fresh");
    thread_dispatcher.join().unwrap();
    server.shutdown();
}

#[test]
fn pending_request_queue_and_connection_limits_return_structured_busy_or_close() {
    let (_base, root) = runtime_root("ipc-saturation");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 2,
        max_pending_requests: 1,
        max_pending_responses: 2,
        connection_deadline: Duration::from_secs(1),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();

    let first = raw_connect(&instance);
    raw_send_request(
        &first,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    thread::sleep(Duration::from_millis(50));

    let second = raw_connect(&instance);
    raw_send_request(
        &second,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    let busy = raw_error(&second, Instant::now() + Duration::from_secs(1));
    assert_eq!(busy.code, WireErrorCode::Busy);

    let pending = dispatcher
        .recv_timeout(Duration::from_secs(1))
        .expect("first request queued");
    let _ = pending.respond(Ok(OperationResult::List(vec![summary(shell(0), "first")])));
    let response = raw_read_response(&first, Instant::now() + Duration::from_secs(1));
    assert!(response.error.is_none());
    server.shutdown();

    // Connection saturation: a silent connection occupies the only slot and
    // excess connections receive an explicit busy response without spawning
    // another worker or raising the connection cap.
    let limits = ServerLimits {
        max_connections: 1,
        max_workers: 1,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_millis(800),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();
    let slow = raw_connect(&instance);
    protocol::write_all_deadline(
        slow.as_ref(),
        &[0, 0, 0, 30],
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    thread::sleep(Duration::from_millis(40));
    let start = Instant::now();
    let rejected = request_list(&instance, Duration::from_millis(300)).unwrap_err();
    assert_eq!(
        rejected.wire_error().map(|error| error.code),
        Some(WireErrorCode::Busy),
        "excess connection must receive an explicit busy response: {rejected:?}"
    );
    assert!(start.elapsed() < Duration::from_millis(500));

    drop(slow);
    thread::sleep(Duration::from_millis(50));
    let stream = raw_connect(&instance);
    raw_send_request(
        &stream,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    let pending = dispatcher
        .recv_timeout(Duration::from_secs(1))
        .expect("slot freed after slow client closed");
    let _ = pending.respond(Ok(OperationResult::List(Vec::new())));
    let response = raw_read_response(&stream, Instant::now() + Duration::from_secs(1));
    assert!(response.error.is_none());
    server.shutdown();
}

#[test]
fn excess_connection_drain_does_not_stall_listener_or_new_requests() {
    let (_base, root) = runtime_root("ipc-busy-drain");
    let limits = ServerLimits {
        max_connections: 1,
        max_workers: 1,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_millis(800),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let server_threads = server.thread_tracker();
    let instance = server.instance().unwrap().clone();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::List | Operation::ListStatus => {
                Ok(OperationResult::List(vec![summary(shell(0), "served")]))
            }
            _ => unreachable!("unexpected operation"),
        },
    );

    // Occupy the only connection slot with a silent accepted client.
    let slow = raw_connect(&instance);
    let diagnostics = || {
        format!(
            "active_connections={} excess_connections={}",
            server.active_connection_count(),
            server_threads.excess_connections()
        )
    };
    let slow_accept_wait = wait_for_ipc_state(
        "slow connection did not occupy the only slot",
        || server.active_connection_count() == 1,
        diagnostics,
    );
    // Several excess clients connect and send nothing. Wait until the listener
    // has actually classified all of them as excess while the slot is still
    // occupied; otherwise one could arrive after the slot frees and hold it.
    let excess: Vec<_> = (0..4).map(|_| raw_connect(&instance)).collect();
    let excess_accept_wait = wait_for_ipc_state(
        "listener did not accept all excess connections",
        || server_threads.excess_connections() >= 4,
        diagnostics,
    );
    drop(slow);
    let slow_release_wait = wait_for_ipc_state(
        "slow connection did not release its slot",
        || server.active_connection_count() == 0,
        diagnostics,
    );
    let start = Instant::now();
    let listed = match request_list(&instance, Duration::from_millis(500)) {
        Ok(listed) => listed,
        Err(error) => panic!(
            "new request failed after {:?}; setup slow_accept={slow_accept_wait:?}; \
             excess_accept={excess_accept_wait:?}; slow_release={slow_release_wait:?}; \
             {}; error={error:?}",
            start.elapsed(),
            diagnostics()
        ),
    };
    let elapsed = start.elapsed();
    assert_eq!(listed.terminals[0].summary.title, "served");
    assert!(
        elapsed < Duration::from_millis(350),
        "listener stalled behind excess drain: request={elapsed:?}; \
         setup slow_accept={slow_accept_wait:?} excess_accept={excess_accept_wait:?} \
         slow_release={slow_release_wait:?}; {}",
        diagnostics()
    );
    drop(excess);
    stop.store(true, Ordering::Release);
    responder.join().unwrap();
    server.shutdown();
    assert_eq!(server_threads.live(), 0);
}

#[test]
fn multiple_instances_restart_identity_and_stale_descriptors_are_distinct() {
    let (_base, root) = runtime_root("ipc-instances");
    let (first, first_dispatcher) = TerminalServer::start_in(&root).unwrap();
    let first_threads = first.thread_tracker();
    let first_instance = first.instance().unwrap().clone();
    let first_id = first_instance.instance_id().clone();

    let (second, second_dispatcher) = TerminalServer::start_in(&root).unwrap();
    let second_threads = second.thread_tracker();
    let second_instance = second.instance().unwrap().clone();
    let second_id = second_instance.instance_id().clone();
    assert_ne!(first_id, second_id);

    let found = discover_instances_in(&root, Duration::from_millis(500)).unwrap();
    assert_eq!(found.live.len(), 2, "{found:?}");
    assert_eq!(found.stale, 0);
    assert_eq!(found.skipped, 0);
    assert!(found
        .live
        .iter()
        .any(|item| item.instance_id() == &first_id));
    assert!(found
        .live
        .iter()
        .any(|item| item.instance_id() == &second_id));

    // A descriptor from one instance cannot capture a terminal in another.
    let foreign = QualifiedTerminalId::new(second_id.clone(), shell(4));
    let error = request_capture(&first_instance, &foreign, Duration::from_secs(2)).unwrap_err();
    assert_eq!(
        error.wire_error().map(|error| error.code),
        Some(WireErrorCode::InstanceMismatch)
    );

    // A stale/crashed artifact without a listener is ignored and counted stale.
    let crashed_dir = allocate_instance_directory(&root).unwrap();
    let crashed_id = InstanceId::generate();
    let crashed_descriptor = build_descriptor(crashed_dir.path(), crashed_id).unwrap();
    write_instance_descriptor(crashed_dir.path(), &crashed_descriptor).unwrap();
    let crashed_path = crashed_dir.abandon();
    assert_eq!(
        read_instance_descriptor(&crashed_path).unwrap().instance_id,
        crashed_descriptor.instance_id
    );

    let found = discover_instances_in(&root, Duration::from_millis(100)).unwrap();
    assert_eq!(found.live.len(), 2, "{found:?}");
    assert_eq!(found.stale, 1, "{found:?}");

    // Shut down the first instance and start a restarted instance; old
    // qualified identifiers and old instance ids never alias the new process.
    drop(second_dispatcher);
    second.shutdown();
    let restarted = TerminalServer::start_in(&root).unwrap().0;
    let restarted_threads = restarted.thread_tracker();
    let restarted_instance = restarted.instance().unwrap().clone();
    assert_ne!(restarted_instance.instance_id(), &first_id);
    assert_ne!(restarted_instance.instance_id(), &second_id);
    let stale_terminal = QualifiedTerminalId::new(second_id.clone(), shell(0));
    let error =
        request_capture(&restarted_instance, &stale_terminal, Duration::from_secs(2)).unwrap_err();
    assert_eq!(
        error.wire_error().map(|error| error.code),
        Some(WireErrorCode::InstanceMismatch)
    );

    drop(first_dispatcher);
    first.shutdown();
    restarted.shutdown();
    let _ = fs::remove_dir_all(crashed_path);
    assert_eq!(first_threads.live(), 0);
    assert_eq!(second_threads.live(), 0);
    assert_eq!(restarted_threads.live(), 0);
}

#[test]
fn descriptor_validation_rejects_arbitrary_endpoints_oversized_and_unsafe_files() {
    let (_base, root) = runtime_root("ipc-descriptor-validation");
    #[cfg(unix)]
    let (_other_base, other_root) = short_test_dir("ipc-outside");
    fs::create_dir_all(&root).unwrap();

    // Endpoint addresses are derived from the runtime directory and cannot be
    // supplied arbitrarily by descriptor contents.
    let bad_endpoint_dir = allocate_instance_directory(&root).unwrap();
    let mut descriptor = build_descriptor(bad_endpoint_dir.path(), InstanceId::generate()).unwrap();
    descriptor.endpoint = "\\\\.\\pipe\\gevh-terminal-evil".into();
    #[cfg(unix)]
    {
        descriptor.endpoint = "/tmp/gevh-terminal-evil.sock".into();
    }
    write_instance_descriptor(bad_endpoint_dir.path(), &descriptor).unwrap();
    assert!(read_instance_descriptor(bad_endpoint_dir.path()).is_err());

    let oversized_dir = allocate_instance_directory(&root).unwrap();
    let oversized_descriptor = oversized_dir.path().join("descriptor.json");
    #[cfg(windows)]
    {
        use std::io::Write;
        let mut file =
            crate::ipc::create_owned_file_new(&oversized_descriptor, false, true).unwrap();
        file.write_all(&vec![b'x'; MAX_DESCRIPTOR_BYTES + 1])
            .unwrap();
    }
    #[cfg(not(windows))]
    fs::write(&oversized_descriptor, vec![b'x'; MAX_DESCRIPTOR_BYTES + 1]).unwrap();
    assert!(read_instance_descriptor(oversized_dir.path()).is_err());

    // An artifact directory with a valid descriptor but arbitrary endpoint is
    // skipped by discovery rather than connected to.
    let found = discover_instances_in(&root, Duration::from_millis(100)).unwrap();
    assert!(found.live.is_empty(), "{found:?}");
    assert!(found.skipped >= 2, "{found:?}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        use std::os::unix::fs::PermissionsExt;

        let outside = other_root.join("outside.json");
        let good_dir = allocate_instance_directory(&root).unwrap();
        let good = build_descriptor(good_dir.path(), InstanceId::generate()).unwrap();
        fs::write(&outside, serde_json::to_vec(&good).unwrap()).unwrap();
        let descriptor_path = good_dir.path().join("descriptor.json");
        let _ = fs::remove_file(&descriptor_path);
        symlink(&outside, &descriptor_path).unwrap();
        assert!(
            read_instance_descriptor(good_dir.path()).is_err(),
            "symlink descriptor must be rejected"
        );

        let permissions_dir = allocate_instance_directory(&root).unwrap();
        let permissions_descriptor =
            build_descriptor(permissions_dir.path(), InstanceId::generate()).unwrap();
        write_instance_descriptor(permissions_dir.path(), &permissions_descriptor).unwrap();
        fs::set_permissions(permissions_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read_instance_descriptor(permissions_dir.path()).is_err());
        fs::set_permissions(permissions_dir.path(), fs::Permissions::from_mode(0o700)).unwrap();

        let file_mode_dir = allocate_instance_directory(&root).unwrap();
        let file_mode_descriptor =
            build_descriptor(file_mode_dir.path(), InstanceId::generate()).unwrap();
        write_instance_descriptor(file_mode_dir.path(), &file_mode_descriptor).unwrap();
        fs::set_permissions(
            file_mode_dir.path().join("descriptor.json"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(read_instance_descriptor(file_mode_dir.path()).is_err());

        // Unix socket validation rejects links, wrong owner/mode and non-sockets.
        let socket_dir = allocate_instance_directory(&root).unwrap();
        let socket_path = socket_dir.path().join("terminal.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(transport::validate_socket_path(&socket_path).is_ok());
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            transport::validate_socket_path(&socket_path).is_err(),
            "socket with group/other permissions must be rejected"
        );
        drop(listener);
        let _ = fs::remove_file(&socket_path);
        let link_target = other_root.join("outside.sock");
        let target_listener = std::os::unix::net::UnixListener::bind(&link_target).unwrap();
        symlink(&link_target, &socket_path).unwrap();
        assert!(
            transport::validate_socket_path(&socket_path).is_err(),
            "symlink socket endpoint must be rejected"
        );
        drop(target_listener);
    }

    drop(bad_endpoint_dir);
    drop(oversized_dir);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn startup_failure_rolls_back_artifacts_and_reports_invalid_limits() {
    let (_base, root) = runtime_root("ipc-startup-failure");
    let invalid = ServerLimits {
        max_connections: 0,
        ..ServerLimits::default()
    };
    assert!(matches!(
        TerminalServer::start_in_with_limits(&root, invalid),
        Err(ServerError::InvalidLimits(_))
    ));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

    let failed_start_threads = ServerThreadTracker::new();
    failed_start_threads.fail_next_start_after_publish();
    assert!(TerminalServer::start_in_tracked(&root, failed_start_threads.clone()).is_err());
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        0,
        "failed startup must remove its runtime artifact"
    );
    assert_eq!(failed_start_threads.live(), 0);

    let file_root = root.join("not-a-directory");
    fs::write(&file_root, b"x").unwrap();
    assert!(TerminalServer::start_in(&file_root).is_err());
    assert_eq!(fs::read(&file_root).unwrap(), b"x");
}

#[test]
fn shutdown_cancels_blocked_clients_and_repeated_lifecycle_leaks_nothing() {
    let (_base, root) = runtime_root("ipc-shutdown");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 2,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_secs(5),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let server_threads = server.thread_tracker();
    let instance = server.instance().unwrap().clone();
    let mut trackers = vec![server_threads];

    let partial = raw_connect(&instance);
    protocol::write_all_deadline(
        partial.as_ref(),
        &[0, 0, 0, 20, 1],
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    let waiting = raw_connect(&instance);
    raw_send_request(
        &waiting,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    thread::sleep(Duration::from_millis(40));

    let start = Instant::now();
    server.shutdown();
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(1200),
        "shutdown with blocked clients took {elapsed:?}"
    );
    assert!(!instance.directory().exists());
    drop(dispatcher);
    drop(partial);
    drop(waiting);

    for _ in 0..8 {
        let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
        trackers.push(server.thread_tracker());
        let instance = server.instance().unwrap().clone();
        let listed_error = request_list(&instance, Duration::from_millis(50)).unwrap_err();
        assert!(listed_error.wire_error().is_some() || matches!(listed_error, ClientError::Io(_)));
        drop(dispatcher);
        server.shutdown();
        assert!(!instance.directory().exists());
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    for tracker in trackers {
        assert_eq!(tracker.live(), 0);
    }
}

#[test]
fn storage_cleanup_removes_only_inactive_ipc_artifacts() {
    // Verified in storage's own test module; this runs the public behavior
    // across the IPC-created artifact layout as well.
    let (_base, root) = runtime_root("ipc-storage-clean");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let descriptor_path = instance.directory().join("descriptor.json");
    assert!(descriptor_path.exists());
    server.shutdown();
    assert!(!instance.directory().exists());
}

#[test]
#[ignore = "measurement: run with --ignored --nocapture"]
fn measure_ipc_latency_idle_cpu_retention_and_shutdown() {
    let (_base, root) = runtime_root("ipc-measure");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let mut trackers = vec![server.thread_tracker()];
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        echo_handler(),
    );
    let instance = server.instance().unwrap().clone();

    for _ in 0..5 {
        let _ = request_list(&instance, Duration::from_secs(2)).unwrap();
    }
    let samples = 100usize;
    let mut latencies = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        let listed = request_list(&instance, Duration::from_secs(2)).unwrap();
        assert_eq!(listed.terminals.len(), 2);
        latencies.push(start.elapsed());
    }
    latencies.sort();
    let mean = latencies.iter().sum::<Duration>() / samples as u32;
    println!(
        "list round trip: mean {:.1}us, p50 {:.1}us, p95 {:.1}us, max {:.1}us",
        mean.as_secs_f64() * 1e6,
        latencies[samples / 2].as_secs_f64() * 1e6,
        latencies[samples * 95 / 100].as_secs_f64() * 1e6,
        latencies[samples - 1].as_secs_f64() * 1e6,
    );
    let target = QualifiedTerminalId::new(instance.instance_id().clone(), shell(0));
    let mut capture_latencies = Vec::with_capacity(50);
    for _ in 0..50 {
        let start = Instant::now();
        let captured = request_capture(&instance, &target, Duration::from_secs(2)).unwrap();
        assert_eq!(captured.capture.rows[0].text, "terminal 0");
        capture_latencies.push(start.elapsed());
    }
    capture_latencies.sort();
    println!(
        "capture round trip: mean {:.1}us, max {:.1}us",
        capture_latencies.iter().sum::<Duration>().as_secs_f64() * 1e6 / 50.0,
        capture_latencies[49].as_secs_f64() * 1e6,
    );

    let cpu_before = process_cpu_time();
    let wall = Instant::now();
    thread::sleep(Duration::from_secs(1));
    let idle_cpu = process_cpu_time().saturating_sub(cpu_before);
    println!(
        "idle over {:?}: cpu {:.3}ms ({:.4}%)",
        wall.elapsed(),
        idle_cpu.as_secs_f64() * 1000.0,
        idle_cpu.as_secs_f64() / wall.elapsed().as_secs_f64() * 100.0
    );

    let handles_before = process_handle_count();
    let threads_before = process_thread_count();
    println!(
        "active server baseline: handles {:?}, threads {:?}, descriptor bytes {}",
        handles_before,
        threads_before,
        fs::metadata(instance.directory().join("descriptor.json"))
            .map(|meta| meta.len())
            .unwrap_or(0)
    );

    stop.store(true, Ordering::Release);
    let shutdown_start = Instant::now();
    server.shutdown();
    let shutdown_elapsed = shutdown_start.elapsed();
    let _ = responder.join();
    println!(
        "shutdown latency: {:.3}ms",
        shutdown_elapsed.as_secs_f64() * 1000.0
    );

    let mut shutdowns = Vec::new();
    for _ in 0..10 {
        let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
        trackers.push(server.thread_tracker());
        drop(dispatcher);
        let start = Instant::now();
        server.shutdown();
        shutdowns.push(start.elapsed());
    }
    let handles_after = process_handle_count();
    let threads_after = process_thread_count();
    println!(
        "repeated start/shutdown: mean shutdown {:.3}ms, max {:.3}ms, handles {:?}->{:?}, threads {:?}->{:?}, artifacts {}",
        shutdowns.iter().sum::<Duration>().as_secs_f64() * 1000.0 / shutdowns.len() as f64,
        shutdowns.iter().max().unwrap().as_secs_f64() * 1000.0,
        handles_before,
        handles_after,
        threads_before,
        threads_after,
        fs::read_dir(&root).map(|entries| entries.count()).unwrap_or(usize::MAX),
    );
    for tracker in trackers {
        assert_eq!(tracker.live(), 0);
    }
}

#[test]
fn structured_dispatcher_errors_map_to_wire_codes() {
    let (_base, root) = runtime_root("ipc-errors");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::List | Operation::ListStatus => Ok(OperationResult::List(Vec::new())),
            Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => {
                match terminal.shell_id().to_string().as_str() {
                    "0" => Err(TerminalAccessError::UnknownTerminal {
                        id: terminal.shell_id(),
                    }),
                    "1" => Err(TerminalAccessError::UnavailableTerminal {
                        id: terminal.shell_id(),
                    }),
                    "2" => Err(TerminalAccessError::EmulatorUnavailable {
                        id: terminal.shell_id(),
                    }),
                    "3" => Err(TerminalAccessError::CaptureTextLimit {
                        id: terminal.shell_id(),
                        limit_bytes: 4,
                    }),
                    _ => Err(TerminalAccessError::CaptureWorkLimit {
                        id: terminal.shell_id(),
                        columns: 10,
                        rows: 10,
                        cells: 100,
                        max_cells: 50,
                    }),
                }
            }
            Operation::Input { .. }
            | Operation::New { .. }
            | Operation::Kill { .. }
            | Operation::Resize { .. }
            | Operation::Recording { .. }
            | Operation::Stop
            | Operation::Subscribe
            | Operation::SubscribeFrames { .. }
            | Operation::Attach { .. }
            | Operation::AttachWorkspace { .. } => {
                unreachable!("non-list/capture operation in errors handler")
            }
        },
    );
    let instance = server.instance().unwrap().clone();
    for (id, expected) in [
        (0, WireErrorCode::UnknownTerminal),
        (1, WireErrorCode::UnavailableTerminal),
        (2, WireErrorCode::EmulatorUnavailable),
        (3, WireErrorCode::CaptureTextLimit),
        (4, WireErrorCode::CaptureWorkLimit),
    ] {
        let target = QualifiedTerminalId::new(instance.instance_id().clone(), shell(id));
        let error = request_capture(&instance, &target, Duration::from_secs(2)).unwrap_err();
        assert_eq!(
            error.wire_error().map(|error| error.code),
            Some(expected),
            "unexpected error for shell {id}: {error:?}"
        );
    }
    stop.store(true, Ordering::Release);
    server.shutdown();
    let _ = responder.join();
}

#[test]
fn response_for_disconnected_waiter_is_discarded_without_blocking_dispatcher() {
    let (_base, root) = runtime_root("ipc-disconnect-wait");
    let limits = ServerLimits {
        max_connections: 2,
        max_workers: 2,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_secs(2),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();
    let server_threads = server.thread_tracker();

    let stream = raw_connect(&instance);
    raw_send_request(
        &stream,
        &valid_request(&instance),
        Instant::now() + Duration::from_secs(1),
    );
    let pending = dispatcher
        .recv_timeout(Duration::from_secs(1))
        .expect("request dispatched");
    drop(stream);
    let disconnect_wait = wait_for_ipc_state(
        "connection worker did not observe disconnected waiter",
        || server_threads.disconnected_waiters() >= 1,
        || {
            format!(
                "active_connections={} disconnected_waiters={} cancelled={} deadline_expired={}",
                server.active_connection_count(),
                server_threads.disconnected_waiters(),
                pending.is_cancelled(),
                pending.is_deadline_expired(),
            )
        },
    );
    let start = Instant::now();
    let outcome = pending.respond(Ok(OperationResult::List(vec![summary(shell(0), "late")])));
    assert!(
        matches!(
            outcome,
            RespondOutcome::Cancelled | RespondOutcome::Disconnected
        ),
        "unexpected respond outcome for disconnected waiter after {disconnect_wait:?}: {outcome:?}"
    );
    assert!(
        start.elapsed() < Duration::from_millis(200),
        "dispatcher response blocked on disconnected client: {:?}",
        start.elapsed()
    );
    server.shutdown();
}

#[test]
fn slow_reader_response_write_is_bounded_and_releases_worker() {
    let (_base, root) = runtime_root("ipc-slow-reader");
    let limits = ServerLimits {
        max_connections: 1,
        max_workers: 1,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_millis(150),
    };
    let (server, dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::List | Operation::ListStatus => {
                Ok(OperationResult::List(vec![summary(shell(0), "ready")]))
            }
            Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => Ok(
                OperationResult::Capture(capture(terminal.shell_id(), &"z".repeat(1024 * 1024))),
            ),
            Operation::Input { .. }
            | Operation::New { .. }
            | Operation::Kill { .. }
            | Operation::Resize { .. }
            | Operation::Recording { .. }
            | Operation::Stop
            | Operation::Subscribe
            | Operation::SubscribeFrames { .. }
            | Operation::Attach { .. }
            | Operation::AttachWorkspace { .. } => {
                unreachable!("non-list/capture operation in oversize handler")
            }
        },
    );
    let instance = server.instance().unwrap().clone();
    let target = QualifiedTerminalId::new(instance.instance_id().clone(), shell(0));
    let stream = raw_connect(&instance);
    let request = WireRequest::capture(&target);
    raw_send_request(&stream, &request, Instant::now() + Duration::from_secs(1));
    // Deliberately never read the large response; the server write deadline
    // must release the only worker.
    thread::sleep(Duration::from_millis(350));
    let listed = request_list(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(listed.terminals[0].summary.title, "ready");
    drop(stream);
    stop.store(true, Ordering::Release);
    server.shutdown();
    let _ = responder.join();
}

#[test]
#[ignore = "measurement: run with --ignored --nocapture"]
fn measure_capture_wire_retained_allocation_and_serialization() {
    let instance = InstanceId::generate();
    let terminal = QualifiedTerminalId::new(instance.clone(), shell(0));
    let rows_count = 512usize;
    let columns = 4096usize;
    let rows = (0..rows_count)
        .map(|row| TerminalScreenRow {
            text: format!("{row:04}{}", "a".repeat(columns.saturating_sub(4))),
            wrapped: false,
        })
        .collect::<Vec<_>>();
    let text_bytes: usize = rows.iter().map(|row| row.text.len()).sum();
    let retained = rows.capacity() * std::mem::size_of::<TerminalScreenRow>()
        + rows.iter().map(|row| row.text.capacity()).sum::<usize>();
    let capture = TerminalCapture {
        terminal: summary(shell(0), "measure"),
        cursor: TerminalCursor {
            column: 0,
            row: 0,
            visible: true,
        },
        alternate: false,
        rows,
    };
    let response = WireResponse::result(
        &instance,
        &Operation::Capture {
            terminal: terminal.clone(),
        },
        Ok(OperationResult::Capture(capture)),
    );
    let serialized = protocol::serialize_response(&response, MAX_RESPONSE_FRAME_BYTES)
        .expect("capture response fits the protocol bound");
    println!(
        "max-capture wire representation 4096x512: text bytes {text_bytes}, retained domain allocation {retained} bytes, serialized JSON response {} bytes, response limit {} bytes, list limit {} bytes, text limit {} bytes, cell work limit {} cells",
        serialized.len(),
        MAX_RESPONSE_FRAME_BYTES,
        MAX_LIST_RESPONSE_BYTES,
        4 * 1024 * 1024,
        2 * 1024 * 1024,
    );
    assert!(serialized.len() < MAX_RESPONSE_FRAME_BYTES);
}

#[cfg(windows)]
fn process_cpu_time() -> Duration {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        assert_ne!(
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user
            ),
            0
        );
    }
    let to_u64 =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    // FILETIME units are 100 ns.
    Duration::from_nanos((to_u64(kernel) + to_u64(user)) * 100)
}

#[cfg(windows)]
fn process_handle_count() -> Option<u32> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut count = 0u32;
    if unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) } == 0 {
        None
    } else {
        Some(count)
    }
}

#[cfg(windows)]
fn process_thread_count() -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..THREADENTRY32::default()
    };
    let mut count = 0u32;
    let pid = std::process::id();
    let mut ok = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while ok {
        if entry.th32OwnerProcessID == pid {
            count += 1;
        }
        ok = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    unsafe {
        CloseHandle(snapshot);
    }
    Some(count)
}

#[cfg(unix)]
fn process_cpu_time() -> Duration {
    // getrusage is available without adding a crate; struct layout is the
    // POSIX rusage prefix used by Linux and macOS.
    #[repr(C)]
    #[derive(Default)]
    struct Timeval {
        sec: i64,
        usec: i64,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Rusage {
        utime: Timeval,
        stime: Timeval,
        rest: [i64; 14],
    }
    extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut usage = Rusage::default();
    unsafe {
        getrusage(0, &mut usage);
    }
    let seconds = (usage.utime.sec + usage.stime.sec).max(0) as u64;
    let micros = (usage.utime.usec + usage.stime.usec).max(0) as u64;
    Duration::from_secs(seconds) + Duration::from_micros(micros)
}

#[cfg(unix)]
fn process_handle_count() -> Option<u32> {
    None
}

#[cfg(unix)]
fn process_thread_count() -> Option<u32> {
    fs::read_dir("/proc/self/task")
        .ok()
        .map(|entries| entries.count() as u32)
}

#[cfg(unix)]
mod unix_test_support {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::{AsRawFd, FromRawFd, IntoRawFd};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    extern "C" {
        fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
        fn connect(fd: i32, address: *const u8, length: u32) -> i32;
        fn close(fd: i32) -> i32;
        fn listen(fd: i32, backlog: i32) -> i32;
    }

    #[cfg(target_os = "macos")]
    const CONNECT_EAGAIN: i32 = 35;
    #[cfg(target_os = "macos")]
    const CONNECT_EINPROGRESS: i32 = 36;
    #[cfg(target_os = "macos")]
    const CONNECT_EALREADY: i32 = 37;
    #[cfg(target_os = "macos")]
    const CONNECT_ECONNREFUSED: i32 = 61;
    #[cfg(not(target_os = "macos"))]
    const CONNECT_EAGAIN: i32 = 11;
    #[cfg(not(target_os = "macos"))]
    const CONNECT_EINPROGRESS: i32 = 115;
    #[cfg(not(target_os = "macos"))]
    const CONNECT_EALREADY: i32 = 114;
    #[cfg(not(target_os = "macos"))]
    const CONNECT_ECONNREFUSED: i32 = 111;

    pub(super) struct StalledListener {
        _runtime: crate::temp::RuntimeDir,
        pub(super) instance: DiscoveredInstance,
        _listener: UnixListener,
        pending: Vec<i32>,
    }

    impl Drop for StalledListener {
        fn drop(&mut self) {
            for fd in self.pending.drain(..) {
                // SAFETY: fd was created by socket() above and is still owned here.
                unsafe { close(fd) };
            }
        }
    }

    fn nonblocking_connect(endpoint: &str) -> (i32, i32) {
        let (address, length) = transport::test_socket_address(endpoint).unwrap();
        // SAFETY: AF_UNIX/SOCK_STREAM with no pointer arguments.
        let fd = unsafe { socket(1, 1, 0) };
        assert!(fd >= 0);
        // SAFETY: fd is a newly created descriptor owned by this stream.
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        stream.set_nonblocking(true).unwrap();
        let fd = stream.into_raw_fd();
        // SAFETY: address is initialized to length bytes of sockaddr_un.
        let result = unsafe { connect(fd, address.as_ptr(), length) };
        let errno = if result == 0 {
            0
        } else {
            io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or_default()
        };
        (fd, errno)
    }

    pub(super) fn stalled_listener(root: &Path) -> StalledListener {
        let runtime = allocate_instance_directory(root).unwrap();
        let descriptor = build_descriptor(runtime.path(), InstanceId::generate()).unwrap();
        let listener = UnixListener::bind(&descriptor.endpoint).unwrap();
        fs::set_permissions(&descriptor.endpoint, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(unsafe { listen(listener.as_raw_fd(), 1) }, 0);
        let mut pending = Vec::new();
        let mut saturated = false;
        for attempt in 0..64 {
            let (fd, errno) = nonblocking_connect(&descriptor.endpoint);
            let in_progress = errno == 0
                || (cfg!(target_os = "macos")
                    && (errno == CONNECT_EINPROGRESS || errno == CONNECT_EALREADY));
            let linux_saturation = cfg!(not(target_os = "macos"))
                && (errno == CONNECT_EINPROGRESS || errno == CONNECT_EALREADY);
            if in_progress {
                pending.push(fd);
            } else if errno == CONNECT_EAGAIN || linux_saturation {
                pending.push(fd);
                saturated = true;
                break;
            } else if errno == CONNECT_ECONNREFUSED && !pending.is_empty() {
                // BSD/Darwin can report a full listen backlog as refused.
                unsafe { close(fd) };
                saturated = true;
                break;
            } else {
                unsafe { close(fd) };
                panic!(
                    "unexpected nonblocking connect error {errno} on attempt {attempt} (pending={}) endpoint={}",
                    pending.len(),
                    descriptor.endpoint
                );
            }
        }
        assert!(
            saturated,
            "listener backlog did not saturate after {} pending connections for {}",
            pending.len(),
            descriptor.endpoint
        );
        write_instance_descriptor(runtime.path(), &descriptor).unwrap();
        let instance = DiscoveredInstance::new(runtime.path().to_path_buf(), descriptor);
        StalledListener {
            _runtime: runtime,
            instance,
            _listener: listener,
            pending,
        }
    }

    pub(super) fn raw_listener_artifact(
        root: &Path,
    ) -> (crate::temp::RuntimeDir, InstanceDescriptor, UnixListener) {
        let runtime = allocate_instance_directory(root).unwrap();
        let descriptor = build_descriptor(runtime.path(), InstanceId::generate()).unwrap();
        let listener = UnixListener::bind(&descriptor.endpoint).unwrap();
        fs::set_permissions(&descriptor.endpoint, fs::Permissions::from_mode(0o600)).unwrap();
        write_instance_descriptor(runtime.path(), &descriptor).unwrap();
        (runtime, descriptor, listener)
    }

    pub(super) fn write_framed_request(
        stream: &mut UnixStream,
        request: &WireRequest,
        trailing: Option<u8>,
    ) -> io::Result<()> {
        let body = serde_json::to_vec(request).unwrap();
        let mut bytes = u32::try_from(body.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(&body);
        if let Some(byte) = trailing {
            bytes.push(byte);
        }
        stream.write_all(&bytes)
    }

    pub(super) fn read_framed(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
        let mut header = [0u8; 4];
        stream.read_exact(&mut header)?;
        let length = u32::from_be_bytes(header) as usize;
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body)?;
        Ok(body)
    }

    pub(super) fn spawn_fake_protocol_listener(
        listener: UnixListener,
        response: Option<String>,
    ) -> JoinHandle<()> {
        thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = read_framed(&mut stream);
            if let Some(body) = response {
                let header = u32::try_from(body.len()).unwrap().to_be_bytes();
                let _ = stream.write_all(&header);
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
            }
        })
    }
}

#[test]
fn response_decode_rejects_wrong_capture_identity_instance_and_operation() {
    let instance = InstanceId::generate();
    let requested = QualifiedTerminalId::new(instance.clone(), shell(7));
    let wrong_same_instance = QualifiedTerminalId::new(instance.clone(), shell(9));
    let wrong_instance = QualifiedTerminalId::new(InstanceId::generate(), shell(7));
    let capture_body = |instance_id: &InstanceId, terminal: &QualifiedTerminalId| {
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance_id.to_string(),
            "result": {
                "kind": "capture",
                "capture": {
                    "terminal": {
                        "id": terminal.to_string(),
                        "title": "sh",
                        "status": "running",
                        "dimensions": {"columns": 80, "rows": 24},
                        "placement": {"kind": "detached"}
                    },
                    "cursor": {"column": 0, "row": 0, "visible": true},
                    "alternate": false,
                    "rows": []
                }
            }
        })
        .to_string()
    };
    let capture_operation = Operation::Capture {
        terminal: requested.clone(),
    };
    let valid = capture_body(&instance, &requested);
    assert!(decode_response(valid.as_bytes(), &instance, &capture_operation).is_ok());

    let wrong_terminal = capture_body(&instance, &wrong_same_instance);
    let error = match decode_response(wrong_terminal.as_bytes(), &instance, &capture_operation) {
        Err(error) => error,
        Ok(_) => panic!("capture response for another terminal was accepted"),
    };
    assert_eq!(error.code, WireErrorCode::BadRequest, "{error:?}");

    let wrong_instance_body = capture_body(&instance, &wrong_instance);
    let error = match decode_response(
        wrong_instance_body.as_bytes(),
        &instance,
        &capture_operation,
    ) {
        Err(error) => error,
        Ok(_) => panic!("capture response for another instance was accepted"),
    };
    assert_eq!(error.code, WireErrorCode::InstanceMismatch, "{error:?}");

    let list_body = serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.to_string(),
        "result": {"kind": "list", "terminals": []}
    })
    .to_string();
    let error = match decode_response(list_body.as_bytes(), &instance, &capture_operation) {
        Err(error) => error,
        Ok(_) => panic!("capture request accepted a list response"),
    };
    assert_eq!(error.code, WireErrorCode::BadRequest, "{error:?}");

    let list_operation = Operation::List;
    let error = match decode_response(valid.as_bytes(), &instance, &list_operation) {
        Err(error) => error,
        Ok(_) => panic!("list request accepted a capture response"),
    };
    assert_eq!(error.code, WireErrorCode::BadRequest, "{error:?}");

    let oversized_list = vec![b' '; MAX_LIST_RESPONSE_BYTES + 1];
    let error = match decode_response(&oversized_list, &instance, &list_operation) {
        Err(error) => error,
        Ok(_) => panic!("oversized list response was accepted"),
    };
    assert_eq!(error.code, WireErrorCode::TooLarge, "{error:?}");
}

#[cfg(unix)]
#[test]
fn client_connect_deadline_bounds_accept_backlog_saturation() {
    let (_base, root) = runtime_root("ipc-backlog");
    let stalled = unix_test_support::stalled_listener(&root);
    let start = Instant::now();
    let error = request_list(&stalled.instance, Duration::from_millis(180)).unwrap_err();
    let elapsed = start.elapsed();
    assert!(
        matches!(&error, ClientError::Io(error) if error.kind() == io::ErrorKind::TimedOut),
        "unexpected backlog error: {error:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(100),
        "connect returned before its deadline: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "connect ignored its deadline during backlog saturation: {elapsed:?}"
    );
    drop(stalled);
}

#[cfg(unix)]
#[test]
fn discovery_reports_aggregate_deadline_for_multiple_stalled_endpoints() {
    let (_base, root) = runtime_root("ipc-discovery-budget");
    let stalled = (0..3)
        .map(|_| unix_test_support::stalled_listener(&root))
        .collect::<Vec<_>>();
    let start = Instant::now();
    let outcome = discover_instances_in(&root, Duration::from_millis(250)).unwrap();
    let elapsed = start.elapsed();
    assert!(outcome.live.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.incomplete,
        Some(DiscoveryIncomplete::Deadline { unchecked: 3 }),
        "{outcome:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "aggregate discovery returned before its deadline: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(700),
        "aggregate discovery grew across stalled endpoints: {elapsed:?}"
    );
    drop(stalled);
}

#[test]
fn partial_discovery_retains_healthy_instances_and_marks_incomplete() {
    let (_base, root) = runtime_root("ipc-partial-healthy-first");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let healthy = server.instance().unwrap().instance_id().clone();
    let stalled = stalled_probe_artifact(&root, "zzzz-stalled");
    let start = Instant::now();
    let outcome = discover_instances_in(&root, Duration::from_millis(220)).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(outcome.live.len(), 1, "{outcome:?}");
    assert_eq!(outcome.live[0].instance_id(), &healthy);
    assert_eq!(
        outcome.incomplete,
        Some(DiscoveryIncomplete::Deadline { unchecked: 1 }),
        "{outcome:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(120) && elapsed < Duration::from_millis(800),
        "partial discovery elapsed {elapsed:?}"
    );
    drop(stalled);
    drop(_dispatcher);
    server.shutdown();

    let (_base, root) = runtime_root("ipc-partial-stalled-first");
    let stalled = stalled_probe_artifact(&root, "0000-stalled");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let outcome = discover_instances_in(&root, Duration::from_millis(160)).unwrap();
    assert!(outcome.live.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.incomplete,
        Some(DiscoveryIncomplete::Deadline { unchecked: 2 }),
        "{outcome:?}"
    );
    drop(stalled);
    drop(_dispatcher);
    server.shutdown();
}

#[cfg(unix)]
#[test]
fn discovery_protocol_probe_checks_identity_and_protocol_compatibility() {
    use unix_test_support::{raw_listener_artifact, spawn_fake_protocol_listener};
    let (_base, root) = runtime_root("ipc-discovery-probe");

    // Compatible protocol error with the expected instance id is live.
    {
        let (runtime, descriptor, listener) = raw_listener_artifact(&root);
        let body = serde_json::to_string(&WireResponse::error(
            &descriptor.instance_id,
            WireError::new(WireErrorCode::UnsupportedVersion, "unsupported version"),
        ))
        .unwrap();
        let server = spawn_fake_protocol_listener(listener, Some(body));
        let found = discover_instances_in(&root, Duration::from_millis(500)).unwrap();
        assert_eq!(found.live.len(), 1, "{found:?}");
        assert_eq!(found.stale, 0, "{found:?}");
        server.join().unwrap();
        drop(runtime);
    }

    // A wrong instance id in an otherwise shaped error is stale, not live.
    {
        let (runtime, descriptor, listener) = raw_listener_artifact(&root);
        let body = serde_json::to_string(&WireResponse::error(
            &InstanceId::generate(),
            WireError::new(WireErrorCode::UnsupportedVersion, "unsupported version"),
        ))
        .unwrap();
        let server = spawn_fake_protocol_listener(listener, Some(body));
        let found = discover_instances_in(&root, Duration::from_millis(500)).unwrap();
        assert!(found.live.is_empty(), "{found:?}");
        assert_eq!(found.stale, 1, "{found:?}");
        server.join().unwrap();
        let _ = descriptor;
        drop(runtime);
    }

    // A correct instance id with an unexpected error code is stale.
    {
        let (runtime, descriptor, listener) = raw_listener_artifact(&root);
        let body = serde_json::to_string(&WireResponse::error(
            &descriptor.instance_id,
            WireError::new(WireErrorCode::BadRequest, "wrong error"),
        ))
        .unwrap();
        let server = spawn_fake_protocol_listener(listener, Some(body));
        let found = discover_instances_in(&root, Duration::from_millis(500)).unwrap();
        assert!(found.live.is_empty(), "{found:?}");
        assert_eq!(found.stale, 1, "{found:?}");
        server.join().unwrap();
        drop(runtime);
    }

    // A listener that accepts and closes without a protocol response is a
    // transport failure: it is unavailable/incomplete, never stale/missing.
    {
        let (runtime, _descriptor, listener) = raw_listener_artifact(&root);
        let server = spawn_fake_protocol_listener(listener, None);
        let found = discover_instances_in(&root, Duration::from_millis(500)).unwrap();
        assert!(found.live.is_empty(), "{found:?}");
        assert_eq!(found.stale, 0, "{found:?}");
        assert_eq!(found.unavailable, 1, "{found:?}");
        assert_eq!(
            found.incomplete,
            Some(DiscoveryIncomplete::Unavailable { count: 1 }),
            "{found:?}"
        );
        server.join().unwrap();
        drop(runtime);
    }

    // A structured busy response from the expected instance still proves the
    // endpoint belongs to a compatible live gevh instance during saturation.
    {
        let (runtime, descriptor, listener) = raw_listener_artifact(&root);
        let body = serde_json::to_string(&WireResponse::error(
            &descriptor.instance_id,
            WireError::new(WireErrorCode::Busy, "connection limit reached"),
        ))
        .unwrap();
        let server = spawn_fake_protocol_listener(listener, Some(body));
        let found = discover_instances_in(&root, Duration::from_millis(500)).unwrap();
        assert_eq!(found.live.len(), 1, "{found:?}");
        assert_eq!(found.stale, 0, "{found:?}");
        assert!(found.incomplete.is_none(), "{found:?}");
        server.join().unwrap();
        drop(runtime);
    }
}

#[cfg(unix)]
#[test]
fn discovery_deadline_is_explicit_for_connectable_silent_endpoint() {
    let (_base, root) = runtime_root("ipc-discovery-silent");
    let (runtime, _descriptor, listener) = unix_test_support::raw_listener_artifact(&root);
    let start = Instant::now();
    let outcome = discover_instances_in(&root, Duration::from_millis(180)).unwrap();
    let elapsed = start.elapsed();
    assert!(outcome.live.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.incomplete,
        Some(DiscoveryIncomplete::Deadline { unchecked: 1 }),
        "{outcome:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(100),
        "discovery silent probe returned early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "discovery silent probe exceeded its deadline: {elapsed:?}"
    );
    drop(listener);
    drop(runtime);
}

#[cfg(unix)]
#[test]
fn deep_runtime_root_uses_private_short_endpoint_and_cleans_up() {
    let (_base, base) = short_test_dir("ipc-deep");
    let mut deep = base.join("runtime");
    for _ in 0..5 {
        deep = deep.join("nested-terminal-runtime-directory");
    }
    fs::create_dir_all(&deep).unwrap();
    assert!(deep.to_str().unwrap().len() > 140);
    let (server, dispatcher) = TerminalServer::start_in(&deep).unwrap();
    let instance = server.instance().unwrap().clone();
    let endpoint = PathBuf::from(instance.endpoint());
    let parent = endpoint.parent().unwrap().to_path_buf();
    assert!(
        !parent.starts_with(&deep),
        "deep runtime root should use the short private socket directory: {endpoint:?}"
    );
    assert!(
        instance.endpoint().len() <= 103,
        "{:?}",
        instance.endpoint()
    );
    assert!(parent.exists());
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        echo_handler(),
    );
    let listed = request_list(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(listed.terminals.len(), 2);
    let found = discover_instances_in(&deep, Duration::from_secs(2)).unwrap();
    assert_eq!(found.live.len(), 1, "{found:?}");
    assert_eq!(found.live[0].instance_id(), instance.instance_id());
    assert_eq!(
        operations.load(Ordering::Relaxed),
        1,
        "discovery protocol probe must not dispatch an operation"
    );
    stop.store(true, Ordering::Release);
    server.shutdown();
    responder.join().unwrap();
    assert!(
        !parent.exists(),
        "short socket directory should be removed on shutdown: {parent:?}"
    );
    assert_eq!(fs::read_dir(&deep).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn unix_transport_rejects_unaddressable_endpoint_before_bind() {
    let (_base, root) = runtime_root("ipc-long-endpoint");
    let long_directory = root.join("x".repeat(120));
    let endpoint = long_directory.join("terminal.sock");
    let error = match transport::bind(endpoint.to_str().unwrap(), 1) {
        Err(error) => error,
        Ok(_) => panic!("unaddressable endpoint unexpectedly bound"),
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error:?}");
    assert!(!endpoint.exists());
    assert!(!long_directory.exists());
}

#[cfg(unix)]
#[test]
fn server_rejects_unsafe_runtime_roots_before_artifacts_are_published() {
    use std::os::unix::fs::PermissionsExt;
    let (_base, root) = runtime_root("ipc-unsafe-roots");
    let real = root.join("real");
    fs::create_dir_all(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(TerminalServer::start_in(&link).is_err());
    assert_eq!(
        fs::read_dir(&real).unwrap().count(),
        0,
        "symlinked root must not publish an artifact"
    );
    let world = root.join("world");
    fs::create_dir_all(&world).unwrap();
    fs::set_permissions(&world, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(TerminalServer::start_in(&world).is_err());
    assert_eq!(
        fs::read_dir(&world).unwrap().count(),
        0,
        "world-writable root must not publish an artifact"
    );
    let missing = root.join("missing-runtime");
    let (server, _dispatcher) = TerminalServer::start_in(&missing).unwrap();
    let instance = server.instance().unwrap().clone();
    assert!(instance.directory().exists());
    server.shutdown();
    assert_eq!(fs::read_dir(&missing).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn half_closed_request_receives_response_after_delayed_dispatch() {
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    let (_base, root) = runtime_root("ipc-half-close");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| {
            thread::sleep(Duration::from_millis(120));
            match operation {
                Operation::List | Operation::ListStatus => {
                    Ok(OperationResult::List(vec![summary(shell(0), "delayed")]))
                }
                Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => Ok(
                    OperationResult::Capture(capture(terminal.shell_id(), "delayed")),
                ),
                Operation::Input { .. }
                | Operation::New { .. }
                | Operation::Kill { .. }
                | Operation::Resize { .. }
                | Operation::Recording { .. }
                | Operation::Stop
                | Operation::Subscribe
                | Operation::SubscribeFrames { .. }
                | Operation::Attach { .. }
                | Operation::AttachWorkspace { .. } => {
                    unreachable!("non-list/capture operation in delayed handler")
                }
            }
        },
    );
    let mut client = UnixStream::connect(instance.endpoint()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    unix_test_support::write_framed_request(
        &mut client,
        &WireRequest::list(instance.instance_id()),
        None,
    )
    .unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    let start = Instant::now();
    let body = unix_test_support::read_framed(&mut client).unwrap();
    let elapsed = start.elapsed();
    let outcome = decode_response(&body, instance.instance_id(), &Operation::List).unwrap();
    match outcome {
        protocol::ResponseOutcome::List(list) => {
            assert_eq!(list.terminals.len(), 1);
            assert_eq!(list.terminals[0].summary.title, "delayed");
        }
        protocol::ResponseOutcome::Capture(_)
        | protocol::ResponseOutcome::Input(_)
        | protocol::ResponseOutcome::New(_)
        | protocol::ResponseOutcome::Kill(_)
        | protocol::ResponseOutcome::Resize(_)
        | protocol::ResponseOutcome::Recording(_)
        | protocol::ResponseOutcome::Stop(_) => {
            panic!("list request returned a mismatched response")
        }
    }
    assert!(elapsed >= Duration::from_millis(80), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    assert_eq!(operations.load(Ordering::Relaxed), 1);
    stop.store(true, Ordering::Release);
    server.shutdown();
    responder.join().unwrap();
}

#[cfg(unix)]
#[test]
fn trailing_request_bytes_are_rejected_deterministically_before_dispatch() {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let (_base, root) = runtime_root("ipc-trailing");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| {
            thread::sleep(Duration::from_millis(120));
            match operation {
                Operation::List | Operation::ListStatus => {
                    Ok(OperationResult::List(vec![summary(shell(0), "delayed")]))
                }
                Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => Ok(
                    OperationResult::Capture(capture(terminal.shell_id(), "delayed")),
                ),
                Operation::Input { .. }
                | Operation::New { .. }
                | Operation::Kill { .. }
                | Operation::Resize { .. }
                | Operation::Recording { .. }
                | Operation::Stop
                | Operation::Subscribe
                | Operation::SubscribeFrames { .. }
                | Operation::Attach { .. }
                | Operation::AttachWorkspace { .. } => {
                    unreachable!("non-list/capture operation in delayed handler")
                }
            }
        },
    );
    let mut client = UnixStream::connect(instance.endpoint()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let start = Instant::now();
    unix_test_support::write_framed_request(
        &mut client,
        &WireRequest::list(instance.instance_id()),
        Some(b'X'),
    )
    .unwrap();
    let body = unix_test_support::read_framed(&mut client).unwrap();
    let elapsed = start.elapsed();
    let response: WireResponse = serde_json::from_slice(&body).unwrap();
    assert!(
        elapsed < Duration::from_millis(100),
        "trailing bytes should be rejected before delayed dispatch: {elapsed:?}"
    );
    let error = response
        .error
        .expect("trailing bytes must produce an error");
    assert_eq!(error.code, WireErrorCode::BadRequest, "{error:?}");
    assert!(
        error.message.contains("trailing"),
        "unexpected trailing error message: {error:?}"
    );
    assert_eq!(operations.load(Ordering::Relaxed), 0);
    client.flush().unwrap();
    stop.store(true, Ordering::Release);
    server.shutdown();
    responder.join().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore = "measurement: run with --ignored --nocapture"]
fn measure_discovery_deadline_behavior() {
    let (_base, root) = runtime_root("ipc-measure-discovery");
    let single = unix_test_support::stalled_listener(&root);
    let start = Instant::now();
    let single_result = request_list(&single.instance, Duration::from_millis(180));
    println!(
        "backlog-saturated request_list budget 180ms: elapsed {:.3}ms result {:?}",
        start.elapsed().as_secs_f64() * 1000.0,
        single_result
            .as_ref()
            .map(|_| "ok")
            .map_err(|error| error.to_string())
    );
    assert!(single_result.is_err());
    drop(single);

    let stalled = (0..3)
        .map(|_| unix_test_support::stalled_listener(&root))
        .collect::<Vec<_>>();
    let start = Instant::now();
    let aggregate = discover_instances_in(&root, Duration::from_millis(250));
    println!(
        "discovery over 3 stalled endpoints budget 250ms: elapsed {:.3}ms live={} incomplete={:?}",
        start.elapsed().as_secs_f64() * 1000.0,
        aggregate.as_ref().map_or(0, |outcome| outcome.live.len()),
        aggregate
            .as_ref()
            .ok()
            .and_then(|outcome| outcome.incomplete)
    );
    assert_eq!(
        aggregate.unwrap().incomplete,
        Some(DiscoveryIncomplete::Deadline { unchecked: 3 })
    );
    drop(stalled);

    let (first, first_dispatcher) = TerminalServer::start_in(&root).unwrap();
    let (second, second_dispatcher) = TerminalServer::start_in(&root).unwrap();
    let start = Instant::now();
    let found = discover_instances_in(&root, Duration::from_secs(2)).unwrap();
    println!(
        "discovery of 2 live protocol-probed instances: elapsed {:.3}ms live={} stale={} skipped={}",
        start.elapsed().as_secs_f64() * 1000.0,
        found.live.len(),
        found.stale,
        found.skipped
    );
    assert_eq!(found.live.len(), 2);
    drop(first_dispatcher);
    drop(second_dispatcher);
    first.shutdown();
    second.shutdown();
}

#[test]
fn cli_reports_connection_saturation_as_busy_without_missing_resource_inference() {
    use std::ffi::OsString;

    let (_base, root) = runtime_root("ipc-cli-busy");
    let limits = ServerLimits {
        max_connections: 1,
        max_workers: 1,
        max_pending_requests: 2,
        max_pending_responses: 2,
        connection_deadline: Duration::from_secs(2),
    };
    let (server, _dispatcher) = TerminalServer::start_in_with_limits(&root, limits).unwrap();
    let instance = server.instance().unwrap().clone();
    let slow = raw_connect(&instance);
    protocol::write_all_deadline(
        slow.as_ref(),
        &[0, 0, 0, 30],
        Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    thread::sleep(Duration::from_millis(40));

    let config = CliConfig {
        runtime_root: Some(root.clone()),
        discovery_timeout: Duration::from_millis(500),
        ..CliConfig::default()
    };
    let target = format!("{}:{}", instance.instance_id(), shell(7));

    let args: Vec<OsString> = vec![OsString::from("capture"), OsString::from(&target)];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(&args, &config, &mut out, &mut err);
    let stderr = String::from_utf8_lossy(&err);
    assert_eq!(code, EXIT_REQUEST, "stdout={out:?} stderr={stderr}");
    assert!(stderr.contains("busy"), "{stderr}");
    assert!(!stderr.contains("stale"), "{stderr}");
    assert!(!stderr.contains("does not exist"), "{stderr}");

    let args: Vec<OsString> = vec![OsString::from("list"), OsString::from("--json")];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(&args, &config, &mut out, &mut err);
    let stderr = String::from_utf8_lossy(&err);
    let json: serde_json::Value = serde_json::from_slice(&out).expect("list json");
    assert_eq!(code, EXIT_REQUEST, "stdout={out:?} stderr={stderr}");
    assert_eq!(json["incomplete"], true, "{json}");
    assert_eq!(json["failed_instances"][0]["kind"], "busy", "{json}");
    assert!(stderr.contains("busy"), "{stderr}");
    assert!(!stderr.contains("stale"), "{stderr}");
    assert!(!stderr.contains("no running"), "{stderr}");

    drop(slow);
    server.shutdown();
}

#[test]
fn input_round_trip_preserves_concrete_delivery_outcomes() {
    let (_base, root) = runtime_root("ipc-input-outcomes");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::Input { terminal, action } => {
                let TerminalInputAction::Send { text } = action else {
                    panic!("unexpected input action {action:?}");
                };
                let outcome = match text.as_str() {
                    "confirm" => TerminalInputOutcome::Confirmed { bytes: 7 },
                    "reject" => TerminalInputOutcome::Rejected {
                        reason: "control character".into(),
                    },
                    "cancel" => TerminalInputOutcome::Cancelled,
                    "fail" => TerminalInputOutcome::Failed {
                        written: 2,
                        total: 5,
                        reason: "BrokenPipe".into(),
                    },
                    "unknown" => TerminalInputOutcome::Unknown {
                        reason: "in flight at close".into(),
                    },
                    other => panic!("unexpected text {other:?}"),
                };
                Ok(OperationResult::Input(TerminalInputReceipt {
                    id: terminal.shell_id(),
                    outcome,
                }))
            }
            _ => Err(TerminalAccessError::UnknownTerminal { id: shell(99) }),
        },
    );
    let instance = server.instance().unwrap().clone();
    let target = QualifiedTerminalId::new(instance.instance_id().clone(), shell(4));
    for (text, expected) in [
        ("confirm", TerminalInputOutcome::Confirmed { bytes: 7 }),
        (
            "reject",
            TerminalInputOutcome::Rejected {
                reason: "control character".into(),
            },
        ),
        ("cancel", TerminalInputOutcome::Cancelled),
        (
            "fail",
            TerminalInputOutcome::Failed {
                written: 2,
                total: 5,
                reason: "BrokenPipe".into(),
            },
        ),
        (
            "unknown",
            TerminalInputOutcome::Unknown {
                reason: "in flight at close".into(),
            },
        ),
    ] {
        let receipt = request_input(
            &instance,
            &target,
            TerminalInputAction::Send {
                text: text.to_owned(),
            },
            Duration::from_secs(2),
        )
        .unwrap_or_else(|error| panic!("{text}: {error}"));
        assert_eq!(receipt.qualified_id, target);
        assert_eq!(receipt.outcome, expected);
    }
    stop.store(true, Ordering::Release);
    responder.join().unwrap();
    server.shutdown();
}

#[test]
fn input_request_lost_response_is_unknown_delivery_not_retried() {
    let (_base, root) = runtime_root("ipc-input-unknown");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let target = QualifiedTerminalId::new(instance.instance_id().clone(), shell(2));
    let start = Instant::now();
    let error = request_input(
        &instance,
        &target,
        TerminalInputAction::Send {
            text: "possibly-delivered".into(),
        },
        Duration::from_millis(80),
    )
    .expect_err("unserviced input request must time out");
    assert!(error.is_unknown(), "{error:?}");
    assert!(error.to_string().contains("unknown"), "{error}");
    assert!(
        start.elapsed() >= Duration::from_millis(50) && start.elapsed() < Duration::from_secs(1),
        "unexpected timeout bound: {:?}",
        start.elapsed()
    );
    server.shutdown();
}

#[test]
fn new_and_kill_round_trip_and_old_wire_requests_get_unknown_operation() {
    let (_base, root) = runtime_root("ipc-new-kill");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::New { options } => {
                assert_eq!(options.name.as_deref(), Some("smoke"));
                assert_eq!(
                    options.working_directory.as_deref(),
                    Some(Path::new("work dir"))
                );
                assert_eq!(options.argv, ["prog", "--flag", "value"]);
                assert_eq!((options.columns, options.rows), (120, 40));
                Ok(OperationResult::New(TerminalCreation {
                    id: shell(7),
                    name: "smoke".into(),
                }))
            }
            Operation::Kill { terminal } => Ok(OperationResult::Kill(terminal.shell_id())),
            _ => unreachable!("unexpected operation"),
        },
    );
    let instance = server.instance().unwrap().clone();
    let options = TerminalCreateOptions {
        name: Some("smoke".into()),
        working_directory: Some(PathBuf::from("work dir")),
        columns: 120,
        rows: 40,
        argv: vec!["prog".into(), "--flag".into(), "value".into()],
    };
    let created = request_new_terminal(&instance, &options, Duration::from_secs(2)).unwrap();
    assert_eq!(created.instance_id, *instance.instance_id());
    assert_eq!(
        created.qualified_id,
        QualifiedTerminalId::new(instance.instance_id().clone(), shell(7))
    );
    assert_eq!(created.name, "smoke");
    let killed = request_kill(&instance, &created.qualified_id, Duration::from_secs(2)).unwrap();
    assert_eq!(killed.qualified_id, created.qualified_id);

    // New requests must stay within the original v1 WireRequest field set so
    // an older server deserializes them and returns structured unknown_operation.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldWireRequest {
        v: u16,
        instance_id: InstanceId,
        op: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        key: Option<serde_json::Value>,
    }
    fn old_validate(request: OldWireRequest) -> WireError {
        let _ = (request.id, request.text, request.key);
        match request.op.as_str() {
            "list" | "capture" | "run" | "send" | "key" => {
                panic!("old operations are not used by new/kill tests")
            }
            other => WireError::new(
                WireErrorCode::UnknownOperation,
                format!("unknown operation {other:?}"),
            ),
        }
    }
    for request in [
        WireRequest::new_terminal(instance.instance_id(), &options).unwrap(),
        WireRequest::kill(&created.qualified_id),
    ] {
        let value = serde_json::to_value(&request).unwrap();
        let object = value.as_object().unwrap();
        assert!(
            object.keys().all(|key| matches!(
                key.as_str(),
                "v" | "instance_id" | "op" | "id" | "text" | "key"
            )),
            "new wire request added a field an old server would reject: {object:?}"
        );
        let old: OldWireRequest = serde_json::from_value(value).unwrap();
        assert_eq!(old.v, PROTOCOL_VERSION);
        assert_eq!(&old.instance_id, instance.instance_id());
        assert_eq!(old_validate(old).code, WireErrorCode::UnknownOperation);
    }

    stop.store(true, Ordering::Release);
    responder.join().unwrap();
    server.shutdown();
}

#[test]
fn resize_and_recording_round_trip_and_old_wire_requests_get_unknown_operation() {
    let (_base, root) = runtime_root("ipc-resize-recording");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::Resize {
                terminal,
                columns,
                rows,
            } => {
                assert_eq!(terminal.shell_id(), shell(7));
                assert_eq!((*columns, *rows), (160, 48));
                Ok(OperationResult::Resize(TerminalResize {
                    previous: TerminalDimensions {
                        columns: 80,
                        rows: 24,
                    },
                    dimensions: TerminalDimensions {
                        columns: 160,
                        rows: 48,
                    },
                }))
            }
            Operation::Recording { terminal } => {
                assert_eq!(terminal.shell_id(), shell(7));
                Ok(OperationResult::Recording(TerminalRecording {
                    id: terminal.shell_id(),
                    recording_id: Some("rec-id".into()),
                    path: Some(PathBuf::from("rec-id.jsonl")),
                    state: TerminalRecordingState::Active,
                }))
            }
            _ => unreachable!("unexpected operation"),
        },
    );
    let instance = server.instance().unwrap().clone();
    let target = QualifiedTerminalId::new(instance.instance_id().clone(), shell(7));
    let resized = request_resize(&instance, &target, 160, 48, Duration::from_secs(2)).unwrap();
    assert_eq!(resized.qualified_id, target);
    assert_eq!(resized.previous.columns, 80);
    assert_eq!(resized.previous.rows, 24);
    assert_eq!(resized.dimensions.columns, 160);
    assert_eq!(resized.dimensions.rows, 48);

    let recording = request_recording(&instance, &target, Duration::from_secs(2)).unwrap();
    assert_eq!(recording.qualified_id, target);
    assert_eq!(recording.recording_id.as_deref(), Some("rec-id"));
    assert_eq!(recording.path, Some(PathBuf::from("rec-id.jsonl")));
    assert_eq!(recording.state, TerminalRecordingState::Active);
    assert_eq!(
        request_transcript(&instance, &target, Duration::from_secs(2)).unwrap(),
        recording
    );

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldWireRequest {
        v: u16,
        instance_id: InstanceId,
        op: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        key: Option<serde_json::Value>,
    }
    for request in [
        WireRequest::resize(&target, 160, 48).unwrap(),
        WireRequest::recording(&target),
    ] {
        let value = serde_json::to_value(&request).unwrap();
        let object = value.as_object().unwrap();
        assert!(
            object.keys().all(|key| matches!(
                key.as_str(),
                "v" | "instance_id" | "op" | "id" | "text" | "key"
            )),
            "new wire request added a field an old server would reject: {object:?}"
        );
        let old: OldWireRequest = serde_json::from_value(value).unwrap();
        assert_eq!(old.v, PROTOCOL_VERSION);
        assert_eq!(&old.instance_id, instance.instance_id());
        let other = old.op.as_str();
        let old_error = WireError::new(
            WireErrorCode::UnknownOperation,
            format!("unknown operation {other:?}"),
        );
        assert_eq!(old_error.code, WireErrorCode::UnknownOperation);
        let _ = (old.id, old.text, old.key);
    }

    stop.store(true, Ordering::Release);
    responder.join().unwrap();
    server.shutdown();
}

#[test]
fn resize_and_recording_request_validation_and_errors_are_structured() {
    let (_base, root) = runtime_root("ipc-resize-recording-errors");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let deadline_for = || Instant::now() + Duration::from_secs(2);
    let qualified = format!("{}:0", instance.instance_id());
    for (body, expected) in [
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "resize",
                "id": qualified,
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "resize",
                "id": qualified,
                "text": "not-json",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "resize",
                "id": qualified,
                "text": "{\"columns\":0,\"rows\":24}",
            }),
            WireErrorCode::InvalidGeometry,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "resize",
                "id": qualified,
                "text": "{\"columns\":4096,\"rows\":513}",
            }),
            WireErrorCode::InvalidGeometry,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "resize",
                "text": "{\"columns\":80,\"rows\":24}",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "resize",
                "id": qualified,
                "text": "{\"columns\":80,\"rows\":24}",
                "key": "enter",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "recording",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "recording",
                "id": qualified,
                "text": "x",
            }),
            WireErrorCode::BadRequest,
        ),
    ] {
        let stream = raw_connect(&instance);
        raw_send_body(&stream, &serde_json::to_vec(&body).unwrap(), deadline_for());
        assert_eq!(raw_error(&stream, deadline_for()).code, expected, "{body}");
    }
    server.shutdown();
}

#[test]
fn server_stop_round_trip_and_old_wire_requests_get_unknown_operation() {
    let (_base, root) = runtime_root("ipc-server-stop");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let operations = Arc::new(AtomicUsize::new(0));
    let responder = fake_responder(
        dispatcher,
        Arc::clone(&stop),
        Arc::clone(&operations),
        |operation| match operation {
            Operation::Stop => Ok(OperationResult::Stop),
            _ => unreachable!("unexpected operation"),
        },
    );
    let instance = server.instance().unwrap().clone();
    let stopped = request_stop(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(stopped.instance_id, *instance.instance_id());

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldWireRequest {
        v: u16,
        instance_id: InstanceId,
        op: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        key: Option<serde_json::Value>,
    }
    let request = WireRequest::stop(instance.instance_id());
    let value = serde_json::to_value(&request).unwrap();
    let object = value.as_object().unwrap();
    assert!(
        object.keys().all(|key| matches!(
            key.as_str(),
            "v" | "instance_id" | "op" | "id" | "text" | "key"
        )),
        "stop wire request added a field an old server would reject: {object:?}"
    );
    let old: OldWireRequest = serde_json::from_value(value).unwrap();
    assert_eq!(old.v, PROTOCOL_VERSION);
    assert_eq!(&old.instance_id, instance.instance_id());
    let old_result = match old.op.as_str() {
        "list" | "capture" | "run" | "send" | "key" | "new" | "kill" => {
            panic!("unexpected old operation")
        }
        other => WireError::new(
            WireErrorCode::UnknownOperation,
            format!("unknown operation {other:?}"),
        ),
    };
    assert_eq!(old_result.code, WireErrorCode::UnknownOperation);
    let _ = (old.id, old.text, old.key);

    stop.store(true, Ordering::Release);
    responder.join().unwrap();
    server.shutdown();
}

#[test]
fn descriptors_keep_the_old_shape_and_mark_headless_additively() {
    let (_base, root) = runtime_root("ipc-headless-descriptor");
    let directory = allocate_instance_directory(&root).unwrap();
    let id = InstanceId::generate();
    let old_descriptor = build_descriptor(directory.path(), id.clone()).unwrap();
    assert!(!old_descriptor.headless);
    let old_json = serde_json::to_value(&old_descriptor).unwrap();
    assert!(
        old_json.get("headless").is_none(),
        "non-headless descriptor must keep the old wire shape: {old_json}"
    );
    // Old descriptors had no headless field and must still parse as TUI instances.
    let mut legacy = old_json.clone();
    legacy.as_object_mut().unwrap().remove("headless");
    let decoded: InstanceDescriptor = serde_json::from_value(legacy).unwrap();
    assert!(!decoded.headless);

    let headless_descriptor = build_descriptor_with_headless(directory.path(), id, true).unwrap();
    assert!(headless_descriptor.headless);
    let json = serde_json::to_value(&headless_descriptor).unwrap();
    assert_eq!(json["headless"], true);
    write_instance_descriptor(directory.path(), &headless_descriptor).unwrap();
    let read = read_instance_descriptor(directory.path()).unwrap();
    assert!(read.headless);
    drop(directory);
}

#[test]
fn stop_request_validation_rejects_terminal_and_input_fields() {
    let (_base, root) = runtime_root("ipc-stop-errors");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let deadline_for = || Instant::now() + Duration::from_secs(2);
    let qualified = format!("{}:0", instance.instance_id());
    for body in [
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "stop",
            "id": qualified,
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "stop",
            "text": "x",
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "stop",
            "key": "enter",
        }),
    ] {
        let stream = raw_connect(&instance);
        raw_send_body(&stream, &serde_json::to_vec(&body).unwrap(), deadline_for());
        assert_eq!(
            raw_error(&stream, deadline_for()).code,
            WireErrorCode::BadRequest,
            "{body}"
        );
    }
    server.shutdown();
}

#[test]
fn new_and_kill_request_validation_and_error_codes_are_structured() {
    let (_base, root) = runtime_root("ipc-new-kill-errors");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let deadline_for = || Instant::now() + Duration::from_secs(2);
    let qualified = format!("{}:0", instance.instance_id());
    for (body, expected) in [
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "new",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "new",
                "text": "not-json",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "new",
                "id": qualified,
                "text": "{}",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "kill",
            }),
            WireErrorCode::BadRequest,
        ),
        (
            serde_json::json!({
                "v": PROTOCOL_VERSION,
                "instance_id": instance.instance_id().to_string(),
                "op": "kill",
                "id": qualified,
                "text": "x",
            }),
            WireErrorCode::BadRequest,
        ),
    ] {
        let stream = raw_connect(&instance);
        raw_send_body(&stream, &serde_json::to_vec(&body).unwrap(), deadline_for());
        assert_eq!(raw_error(&stream, deadline_for()).code, expected, "{body}");
    }
    for (error, expected) in [
        (
            TerminalAccessError::InvalidName {
                name: "bad".into(),
                reason: "invalid".into(),
            },
            WireErrorCode::InvalidName,
        ),
        (
            TerminalAccessError::NameConflict {
                name: "taken".into(),
            },
            WireErrorCode::NameConflict,
        ),
        (
            TerminalAccessError::InvalidWorkingDirectory {
                path: PathBuf::from("missing"),
                reason: "not found".into(),
            },
            WireErrorCode::InvalidWorkingDirectory,
        ),
        (
            TerminalAccessError::InvalidGeometry {
                columns: 0,
                rows: 24,
                reason: "zero".into(),
            },
            WireErrorCode::InvalidGeometry,
        ),
        (
            TerminalAccessError::SpawnFailed {
                path: PathBuf::from("missing"),
                reason: "failed".into(),
            },
            WireErrorCode::SpawnFailed,
        ),
    ] {
        assert_eq!(protocol::access_error_to_wire(error).code, expected);
    }
    server.shutdown();
}

struct FakeAutoStartProcess {
    pid: u32,
    status: Option<String>,
    ignore_kill: bool,
    kill_called: Option<Arc<AtomicBool>>,
}

impl TestAutoStartProcess for FakeAutoStartProcess {
    fn id(&self) -> u32 {
        self.pid
    }

    fn try_wait(&mut self) -> io::Result<Option<String>> {
        Ok(self.status.clone())
    }

    fn kill(&mut self) -> io::Result<()> {
        if let Some(called) = &self.kill_called {
            called.store(true, Ordering::SeqCst);
        }
        if !self.ignore_kill {
            self.status = Some("exit status: killed".into());
        }
        Ok(())
    }
}

struct FakeAutoStartHub {
    spawns: AtomicUsize,
    next_terminal: AtomicU64,
    spawn_delay: Duration,
    stop: AtomicBool,
    servers: Mutex<Vec<TerminalServer>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl FakeAutoStartHub {
    fn new(spawn_delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            spawns: AtomicUsize::new(0),
            next_terminal: AtomicU64::new(0),
            spawn_delay,
            stop: AtomicBool::new(false),
            servers: Mutex::new(Vec::new()),
            threads: Mutex::new(Vec::new()),
        })
    }

    fn spawn_hook(self: &Arc<Self>) -> TestAutoStartSpawn {
        let hub = Arc::clone(self);
        TestAutoStartSpawn(Arc::new(move |root, _log| hub.spawn_server(root)))
    }

    fn spawn_server(self: &Arc<Self>, root: &Path) -> io::Result<Box<dyn TestAutoStartProcess>> {
        self.spawns.fetch_add(1, Ordering::SeqCst);
        if !self.spawn_delay.is_zero() {
            thread::sleep(self.spawn_delay);
        }
        let (server, dispatcher) = TerminalServer::start_headless_in(root)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let pid = server
            .instance()
            .expect("fake headless instance")
            .descriptor()
            .pid;
        self.servers.lock().unwrap().push(server);
        let hub = Arc::clone(self);
        let handle = thread::spawn(move || {
            while !hub.stop.load(Ordering::Acquire) {
                let Some(pending) = dispatcher.recv_timeout(Duration::from_millis(10)) else {
                    continue;
                };
                let result = match pending.operation() {
                    Operation::New { options } => {
                        let next = hub.next_terminal.fetch_add(1, Ordering::Relaxed);
                        let name = options
                            .name
                            .clone()
                            .unwrap_or_else(|| format!("shell-{next}"));
                        Ok(OperationResult::New(TerminalCreation {
                            id: shell(next),
                            name,
                        }))
                    }
                    Operation::List | Operation::ListStatus => {
                        Ok(OperationResult::List(Vec::new()))
                    }
                    Operation::Stop => Ok(OperationResult::Stop),
                    _ => Err(TerminalAccessError::UnknownTerminal { id: shell(0) }),
                };
                let _ = pending.respond(result);
            }
        });
        self.threads.lock().unwrap().push(handle);
        Ok(Box::new(FakeAutoStartProcess {
            pid,
            status: None,
            ignore_kill: false,
            kill_called: None,
        }))
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        let threads = std::mem::take(&mut *self.threads.lock().unwrap());
        for handle in threads {
            handle.join().unwrap();
        }
        let servers = std::mem::take(&mut *self.servers.lock().unwrap());
        for server in servers {
            server.shutdown();
        }
    }
}

fn auto_start_config(root: &Path, spawn: TestAutoStartSpawn, timeout: Duration) -> CliConfig {
    CliConfig {
        runtime_root: Some(root.to_path_buf()),
        auto_start_spawn: Some(spawn),
        auto_start_timeout: Some(timeout),
        auto_start_lock_timeout: Some(Duration::from_secs(3)),
        ..CliConfig::default()
    }
}

fn run_cli(config: &CliConfig, args: &[&str]) -> (i32, String, String) {
    let argv: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(&argv, config, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).expect("utf8 stdout"),
        String::from_utf8(err).expect("utf8 stderr"),
    )
}

#[test]
fn cli_new_cold_start_auto_starts_headless_server_and_keeps_receipt_clean() {
    let (_base, root) = runtime_root("ipc-autostart-cold");
    let hub = FakeAutoStartHub::new(Duration::ZERO);
    let config = auto_start_config(&root, hub.spawn_hook(), Duration::from_secs(3));
    // A leftover lock file from a crashed holder is inert; the OS lock, not
    // its contents, is what serializes auto-start. Previous logs append.
    fs::write(root.join("headless-autostart.lock"), b"999999\n").unwrap();
    fs::write(root.join("headless-server.log"), b"previous server log\n").unwrap();

    let (code, out, err) = run_cli(&config, &["new", "--name", "cold"]);
    let log_path = root.join("headless-server.log");
    assert_eq!(code, EXIT_OK, "stdout={out:?} stderr={err:?}");
    let line = out.trim_end();
    assert_eq!(line.lines().count(), 1, "{out:?}");
    let (qualified, name) = line.split_once('\t').expect("id<TAB>name");
    assert_eq!(name, "cold");
    let (instance_id, shell_id) = qualified.split_once(':').expect("qualified id");
    assert_eq!(shell_id, "0");
    assert!(err.contains("auto-started headless server"), "{err}");
    assert!(err.contains(instance_id), "{err}");
    assert!(err.contains(&log_path.display().to_string()), "{err}");
    assert!(!out.contains("auto-started"), "{out:?}");
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 1);

    let log = fs::read_to_string(&log_path).unwrap();
    assert!(log.starts_with("previous server log\n"), "{log:?}");
    assert!(log.contains("auto-starting headless server"), "{log:?}");
    let discovery = discover_instances_in(&root, Duration::from_secs(2)).unwrap();
    assert_eq!(discovery.live.len(), 1);
    assert_eq!(discovery.live[0].instance_id().as_str(), instance_id);
    assert!(discovery.live[0].is_headless());

    // A later cold-looking new reuses the running auto-started server.
    let (code, out, err) = run_cli(&config, &["new", "--name", "warm", "--json"]);
    assert_eq!(code, EXIT_OK, "stdout={out:?} stderr={err:?}");
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 1);
    assert!(!err.contains("auto-started"), "{err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["instance_id"], instance_id);
    assert_eq!(json["name"], "warm");
    assert_eq!(json["id"], format!("{instance_id}:1"));
    assert_eq!(json.as_object().unwrap().len(), 3);
    hub.shutdown();
}

#[test]
fn default_workspace_server_auto_starts_hidden_once_and_reuses_existing_instance() {
    let (_base, root) = runtime_root("ipc-default-autostart");
    let hub = FakeAutoStartHub::new(Duration::ZERO);
    let config = auto_start_config(&root, hub.spawn_hook(), Duration::from_secs(3));
    let mut err = Vec::new();
    let first = super::cli::ensure_default_workspace_server(&config, &mut err).unwrap();
    let err = String::from_utf8(err).unwrap();
    assert!(first.is_headless());
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 1);
    assert!(err.contains("auto-started headless server"), "{err}");
    assert!(err.contains(first.instance_id().as_str()), "{err}");
    assert!(root.join("headless-server.log").exists());

    let mut err = Vec::new();
    let second = super::cli::ensure_default_workspace_server(&config, &mut err).unwrap();
    let err = String::from_utf8(err).unwrap();
    assert_eq!(second.instance_id(), first.instance_id());
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 1);
    assert!(!err.contains("auto-started"), "{err}");
    hub.shutdown();
}

#[test]
fn cli_new_cold_start_json_receipt_keeps_auto_start_note_on_stderr_only() {
    let (_base, root) = runtime_root("ipc-autostart-cold-json");
    let hub = FakeAutoStartHub::new(Duration::ZERO);
    let config = auto_start_config(&root, hub.spawn_hook(), Duration::from_secs(3));
    let (code, out, err) = run_cli(&config, &["new", "--name", "json-cold", "--json"]);
    assert_eq!(code, EXIT_OK, "stdout={out:?} stderr={err:?}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    let instance_id = json["instance_id"].as_str().unwrap();
    assert_eq!(json["name"], "json-cold");
    assert_eq!(json["id"], format!("{instance_id}:0"));
    assert_eq!(json.as_object().unwrap().len(), 3);
    assert!(err.contains("auto-started headless server"), "{err}");
    assert!(err.contains(instance_id), "{err}");
    assert!(!out.contains("auto-started"), "{out:?}");
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 1);
    hub.shutdown();
}

#[test]
fn cli_new_no_auto_start_and_other_commands_never_spawn() {
    let (_base, root) = runtime_root("ipc-autostart-disabled");
    let hub = FakeAutoStartHub::new(Duration::ZERO);
    let config = auto_start_config(&root, hub.spawn_hook(), Duration::from_secs(1));
    let (code, out, err) = run_cli(&config, &["new", "--name", "orphan", "--no-auto-start"]);
    assert_eq!(code, EXIT_NO_INSTANCES, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("no running gevh instances"), "{err}");
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 0);
    assert!(!root.join("headless-server.log").exists());

    for args in [
        vec!["list"],
        vec!["capture", "missing"],
        vec!["run", "missing", "echo"],
        vec!["send", "missing", "echo"],
        vec!["key", "missing", "Enter"],
        vec!["kill", "missing"],
        vec!["server", "stop"],
    ] {
        let (code, _out, _err) = run_cli(&config, &args);
        assert_ne!(code, 0, "{args:?}");
        assert_eq!(hub.spawns.load(Ordering::SeqCst), 0, "{args:?}");
    }
    assert!(!root.join("headless-server.log").exists());
}

#[test]
fn cli_new_incomplete_discovery_never_spawns() {
    let (_base, root) = runtime_root("ipc-autostart-incomplete");
    let _stalled = stalled_probe_artifact(&root, "stalled");
    let hub = FakeAutoStartHub::new(Duration::ZERO);
    let mut config = auto_start_config(&root, hub.spawn_hook(), Duration::from_secs(1));
    config.discovery_timeout = Duration::from_millis(100);
    let (code, out, err) = run_cli(&config, &["new", "--name", "blocked"]);
    assert_eq!(code, EXIT_TIMEOUT, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(
        err.contains("incomplete") || err.contains("could not be confirmed"),
        "{err}"
    );
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 0);
    assert!(!root.join("headless-server.log").exists());
}

#[test]
fn cli_new_concurrent_cold_starts_share_one_auto_started_server() {
    let (_base, root) = runtime_root("ipc-autostart-race");
    let hub = FakeAutoStartHub::new(Duration::from_millis(120));
    let config = auto_start_config(&root, hub.spawn_hook(), Duration::from_secs(3));
    let config_one = config.clone();
    let config_two = config.clone();
    let handle_one = thread::spawn(move || run_cli(&config_one, &["new", "--name", "race-one"]));
    let handle_two = thread::spawn(move || run_cli(&config_two, &["new", "--name", "race-two"]));
    let results = [handle_one.join().unwrap(), handle_two.join().unwrap()];
    let mut instance_ids = Vec::new();
    let mut names = Vec::new();
    let mut shell_ids = Vec::new();
    let mut auto_start_notes = 0usize;
    for (code, out, err) in &results {
        assert_eq!(*code, EXIT_OK, "stdout={out:?} stderr={err:?}");
        assert_eq!(out.trim_end().lines().count(), 1, "{out:?}");
        let (qualified, name) = out.trim_end().split_once('\t').expect("id<TAB>name");
        let (instance_id, shell_id) = qualified.split_once(':').expect("qualified id");
        instance_ids.push(instance_id.to_owned());
        names.push(name.to_owned());
        shell_ids.push(shell_id.to_owned());
        auto_start_notes += err.matches("auto-started headless server").count();
    }
    assert_eq!(instance_ids[0], instance_ids[1]);
    names.sort();
    assert_eq!(names, ["race-one", "race-two"]);
    shell_ids.sort();
    assert_eq!(shell_ids, ["0", "1"]);
    assert_eq!(hub.spawns.load(Ordering::SeqCst), 1);
    assert_eq!(auto_start_notes, 1, "{results:?}");
    let discovery = discover_instances_in(&root, Duration::from_secs(2)).unwrap();
    assert_eq!(discovery.live.len(), 1);
    assert!(discovery.live[0].is_headless());
    assert_eq!(discovery.live[0].instance_id().as_str(), instance_ids[0]);
    hub.shutdown();
}

#[test]
fn cli_new_auto_start_spawn_failure_and_early_exit_are_structured() {
    let (_base, root) = runtime_root("ipc-autostart-spawn-fail");
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_hook = Arc::clone(&calls);
    let spawn = TestAutoStartSpawn(Arc::new(
        move |_, _| -> io::Result<Box<dyn TestAutoStartProcess>> {
            calls_hook.fetch_add(1, Ordering::SeqCst);
            Err(io::Error::other("simulated spawn failure"))
        },
    ));
    let config = auto_start_config(&root, spawn, Duration::from_secs(1));
    let log_path = root.join("headless-server.log");
    fs::write(&log_path, b"old server log\n").unwrap();
    let (code, out, err) = run_cli(&config, &["new", "--name", "spawnfail"]);
    assert_eq!(code, EXIT_REQUEST, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("spawn failed"), "{err}");
    assert!(err.contains("simulated spawn failure"), "{err}");
    assert!(err.contains(&log_path.display().to_string()), "{err}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let log = fs::read_to_string(&log_path).unwrap();
    assert!(log.starts_with("old server log\n"), "{log:?}");
    assert!(log.contains("spawn failed"), "{log:?}");
    assert!(discover_instances_in(&root, Duration::from_secs(1))
        .unwrap()
        .live
        .is_empty());

    let (_base2, root2) = runtime_root("ipc-autostart-early-exit");
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_hook = Arc::clone(&calls);
    let spawn = TestAutoStartSpawn(Arc::new(
        move |_, _| -> io::Result<Box<dyn TestAutoStartProcess>> {
            calls_hook.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeAutoStartProcess {
                pid: 424200,
                status: Some("exit status: 7".into()),
                ignore_kill: false,
                kill_called: None,
            }))
        },
    ));
    let config = auto_start_config(&root2, spawn, Duration::from_secs(1));
    let log_path = root2.join("headless-server.log");
    let (code, out, err) = run_cli(&config, &["new", "--name", "earlyexit"]);
    assert_eq!(code, EXIT_REQUEST, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("exited during startup"), "{err}");
    assert!(err.contains("exit status: 7"), "{err}");
    assert!(err.contains(&log_path.display().to_string()), "{err}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn cli_new_auto_start_timeout_is_structured_and_cleans_up_spawned_child() {
    let (_base, root) = runtime_root("ipc-autostart-timeout");
    let calls = Arc::new(AtomicUsize::new(0));
    let killed = Arc::new(AtomicBool::new(false));
    let calls_hook = Arc::clone(&calls);
    let killed_hook = Arc::clone(&killed);
    let spawn = TestAutoStartSpawn(Arc::new(
        move |_, _| -> io::Result<Box<dyn TestAutoStartProcess>> {
            calls_hook.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeAutoStartProcess {
                pid: 424242,
                status: None,
                ignore_kill: false,
                kill_called: Some(Arc::clone(&killed_hook)),
            }))
        },
    ));
    let config = auto_start_config(&root, spawn, Duration::from_millis(120));
    let log_path = root.join("headless-server.log");
    let (code, out, err) = run_cli(&config, &["new", "--name", "timeout"]);
    assert_eq!(code, EXIT_TIMEOUT, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("did not become ready"), "{err}");
    assert!(err.contains("terminated"), "{err}");
    assert!(err.contains("424242"), "{err}");
    assert!(err.contains(&log_path.display().to_string()), "{err}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(killed.load(Ordering::SeqCst));
    assert!(discover_instances_in(&root, Duration::from_secs(1))
        .unwrap()
        .live
        .is_empty());

    let (_base2, root2) = runtime_root("ipc-autostart-unresponsive");
    let killed = Arc::new(AtomicBool::new(false));
    let killed_hook = Arc::clone(&killed);
    let spawn = TestAutoStartSpawn(Arc::new(
        move |_, _| -> io::Result<Box<dyn TestAutoStartProcess>> {
            Ok(Box::new(FakeAutoStartProcess {
                pid: 424243,
                status: None,
                ignore_kill: true,
                kill_called: Some(Arc::clone(&killed_hook)),
            }))
        },
    ));
    let config = auto_start_config(&root2, spawn, Duration::from_millis(120));
    let log_path = root2.join("headless-server.log");
    let (code, out, err) = run_cli(&config, &["new", "--name", "unresponsive"]);
    assert_eq!(code, EXIT_TIMEOUT, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("still running"), "{err}");
    assert!(err.contains("424243"), "{err}");
    assert!(err.contains(&log_path.display().to_string()), "{err}");
    assert!(killed.load(Ordering::SeqCst));
}

#[test]
fn exit_status_fields_are_additive_and_old_shapes_still_decode() {
    use crate::{TerminalExit, TerminalSignal};

    let instance = InstanceId::generate();
    let exited = TerminalSummary {
        id: shell(3),
        title: "build".into(),
        status: TerminalStatus::Exited,
        dimensions: Some(TerminalDimensions {
            columns: 80,
            rows: 24,
        }),
        placement: TerminalPlacement::Detached,
        exit: Some(TerminalExit {
            code: 7,
            signal: Some(TerminalSignal {
                name: "SIGKILL".into(),
                number: Some(9),
            }),
            exited_at: "2026-01-02T03:04:05.678Z".into(),
        }),
    };

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldTerminalSummary {
        id: QualifiedTerminalId,
        title: String,
        status: String,
        dimensions: Option<serde_json::Value>,
        placement: serde_json::Value,
    }

    // Legacy list/capture responses keep their old shape so strict old clients
    // decode new-server responses unchanged.
    let response = WireResponse::result(
        &instance,
        &Operation::List,
        Ok(OperationResult::List(vec![exited.clone()])),
    );
    let body = protocol::serialize_response(&response, MAX_LIST_RESPONSE_BYTES).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let object = value["result"]["terminals"][0].as_object().unwrap();
    assert!(
        object.keys().all(|key| matches!(
            key.as_str(),
            "id" | "title" | "status" | "dimensions" | "placement"
        )),
        "legacy list response gained fields: {object:?}"
    );
    let old: OldTerminalSummary =
        serde_json::from_value(value["result"]["terminals"][0].clone()).unwrap();
    assert_eq!(old.title, "build");
    assert_eq!(old.id.shell_id(), shell(3));
    assert_eq!(old.status, "exited");
    assert!(old.dimensions.is_some());
    assert_eq!(old.placement["kind"], "detached");
    match decode_response(&body, &instance, &Operation::List).unwrap() {
        protocol::ResponseOutcome::List(list) => {
            assert!(list.terminals[0].summary.exit.is_none());
        }
        _ => panic!("expected list response"),
    }

    let capture = TerminalCapture {
        terminal: exited.clone(),
        cursor: TerminalCursor {
            column: 0,
            row: 0,
            visible: true,
        },
        alternate: false,
        rows: vec![TerminalScreenRow {
            text: "BUILD".into(),
            wrapped: false,
        }],
    };
    let response = WireResponse::result(
        &instance,
        &Operation::Capture {
            terminal: QualifiedTerminalId::new(instance.clone(), exited.id),
        },
        Ok(OperationResult::Capture(capture.clone())),
    );
    let body = protocol::serialize_response(&response, MAX_RESPONSE_FRAME_BYTES).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let object = value["result"]["capture"]["terminal"].as_object().unwrap();
    assert!(
        object.keys().all(|key| matches!(
            key.as_str(),
            "id" | "title" | "status" | "dimensions" | "placement"
        )),
        "legacy capture response gained fields: {object:?}"
    );
    let _: OldTerminalSummary =
        serde_json::from_value(value["result"]["capture"]["terminal"].clone()).unwrap();

    // The additive status operations carry the structured exit fields.
    let response = WireResponse::result(
        &instance,
        &Operation::ListStatus,
        Ok(OperationResult::List(vec![exited.clone()])),
    );
    let body = protocol::serialize_response(&response, MAX_LIST_RESPONSE_BYTES).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["result"]["kind"], "list_status");
    let terminal = &value["result"]["terminals"][0];
    assert_eq!(terminal["exit_code"], 137);
    assert_eq!(terminal["exit_signal"]["name"], "SIGKILL");
    assert_eq!(terminal["exit_signal"]["number"], 9);
    assert_eq!(terminal["exited_at"], "2026-01-02T03:04:05.678Z");
    match decode_response(&body, &instance, &Operation::ListStatus).unwrap() {
        protocol::ResponseOutcome::List(list) => {
            let exit = list.terminals[0]
                .summary
                .exit
                .as_ref()
                .expect("decoded structured exit");
            assert_eq!(exit.effective_code(), 137);
            assert_eq!(exit.signal.as_ref().unwrap().label(), "SIGKILL (9)");
            assert_eq!(exit.exited_at, "2026-01-02T03:04:05.678Z");
        }
        _ => panic!("expected list_status response"),
    }

    let running = summary(shell(4), "run");
    let response = WireResponse::result(
        &instance,
        &Operation::ListStatus,
        Ok(OperationResult::List(vec![running])),
    );
    let body = protocol::serialize_response(&response, MAX_LIST_RESPONSE_BYTES).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let terminal = value["result"]["terminals"][0].as_object().unwrap();
    assert!(terminal.get("exit_code").is_none(), "{terminal:?}");
    assert!(terminal.get("exit_signal").is_none(), "{terminal:?}");
    assert!(terminal.get("exited_at").is_none(), "{terminal:?}");

    let response = WireResponse::result(
        &instance,
        &Operation::CaptureStatus {
            terminal: QualifiedTerminalId::new(instance.clone(), exited.id),
        },
        Ok(OperationResult::Capture(capture)),
    );
    let body = protocol::serialize_response(&response, MAX_RESPONSE_FRAME_BYTES).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["result"]["kind"], "capture_status");
    assert_eq!(value["result"]["capture"]["terminal"]["exit_code"], 137);
    match decode_response(
        &body,
        &instance,
        &Operation::CaptureStatus {
            terminal: QualifiedTerminalId::new(instance.clone(), exited.id),
        },
    )
    .unwrap()
    {
        protocol::ResponseOutcome::Capture(capture) => {
            let exit = capture
                .capture
                .terminal
                .exit
                .as_ref()
                .expect("decoded structured exit");
            assert_eq!(exit.effective_code(), 137);
            assert_eq!(exit.signal.as_ref().unwrap().label(), "SIGKILL (9)");
            assert_eq!(exit.exited_at, "2026-01-02T03:04:05.678Z");
        }
        _ => panic!("expected capture_status response"),
    }

    // Old-server payloads lack the additive fields and decode with exit unknown.
    let legacy_list = serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.to_string(),
        "result": {
            "kind": "list",
            "terminals": [{
                "id": format!("{instance}:9"),
                "title": "legacy",
                "status": "exited",
                "dimensions": null,
                "placement": {"kind": "detached"}
            }]
        }
    });
    let legacy_body = serde_json::to_vec(&legacy_list).unwrap();
    match decode_response(&legacy_body, &instance, &Operation::List).unwrap() {
        protocol::ResponseOutcome::List(list) => {
            assert_eq!(list.terminals[0].summary.status, TerminalStatus::Exited);
            assert!(list.terminals[0].summary.exit.is_none());
        }
        _ => panic!("expected legacy list decode"),
    }
    let legacy_capture = serde_json::json!({
        "v": PROTOCOL_VERSION,
        "instance_id": instance.to_string(),
        "result": {
            "kind": "capture",
            "capture": {
                "terminal": {
                    "id": format!("{instance}:9"),
                    "title": "legacy",
                    "status": "exited",
                    "dimensions": null,
                    "placement": {"kind": "detached"}
                },
                "cursor": {"column": 0, "row": 0, "visible": true},
                "alternate": false,
                "rows": [{"text": "LEGACY", "wrapped": false}]
            }
        }
    });
    let legacy_body = serde_json::to_vec(&legacy_capture).unwrap();
    match decode_response(
        &legacy_body,
        &instance,
        &Operation::Capture {
            terminal: QualifiedTerminalId::new(instance.clone(), shell(9)),
        },
    )
    .unwrap()
    {
        protocol::ResponseOutcome::Capture(capture) => {
            assert_eq!(capture.capture.terminal.status, TerminalStatus::Exited);
            assert!(capture.capture.terminal.exit.is_none());
        }
        _ => panic!("expected legacy capture decode"),
    }
}

#[test]
fn status_requests_keep_old_request_shape_and_are_unknown_to_old_servers() {
    let instance = InstanceId::generate();
    let target = QualifiedTerminalId::new(instance.clone(), shell(2));
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldWireRequest {
        v: u16,
        instance_id: InstanceId,
        op: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        key: Option<serde_json::Value>,
    }
    for request in [
        WireRequest::list_status(&instance),
        WireRequest::capture_status(&target),
    ] {
        let value = serde_json::to_value(&request).unwrap();
        let object = value.as_object().unwrap();
        assert!(
            object.keys().all(|key| matches!(
                key.as_str(),
                "v" | "instance_id" | "op" | "id" | "text" | "key"
            )),
            "status request added a field an old server would reject: {object:?}"
        );
        let old: OldWireRequest = serde_json::from_value(value).unwrap();
        assert_eq!(old.v, PROTOCOL_VERSION);
        assert_eq!(&old.instance_id, &instance);
        let error = match old.op.as_str() {
            "list" | "capture" | "run" | "send" | "key" | "new" | "kill" | "stop" => {
                panic!("old operation used by status request")
            }
            other => WireError::new(
                WireErrorCode::UnknownOperation,
                format!("unknown operation {other:?}"),
            ),
        };
        assert_eq!(error.code, WireErrorCode::UnknownOperation);
        let _ = (old.id, old.text, old.key);
    }
}

#[test]
fn new_client_falls_back_to_old_server_list_and_capture_without_inventing_exit() {
    let (_base, root) = runtime_root("ipc-old-server-fallback");
    let directory = allocate_instance_directory(&root).unwrap();
    let instance_id = InstanceId::generate();
    let descriptor = build_descriptor(directory.path(), instance_id.clone()).unwrap();
    let (mut acceptor, _wake) = transport::bind(&descriptor.endpoint, 8).unwrap();
    write_instance_descriptor(directory.path(), &descriptor).unwrap();
    let instance = DiscoveredInstance::new(directory.path().to_path_buf(), descriptor);
    let target = QualifiedTerminalId::new(instance_id.clone(), shell(0));
    let target_text = target.to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let server_stop = Arc::clone(&stop);
    let server = thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..4 {
            let stream = loop {
                match acceptor.accept(&server_stop) {
                    Ok(Some(stream)) => break stream,
                    Ok(None) => {
                        if server_stop.load(Ordering::Acquire) {
                            return seen;
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("fake old server accept failed: {error}"),
                }
            };
            let deadline = Instant::now() + Duration::from_secs(2);
            let body = protocol::read_frame(stream.as_ref(), MAX_REQUEST_FRAME_BYTES, deadline)
                .expect("old server request frame");
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let op = request["op"].as_str().unwrap().to_owned();
            seen.push(op.clone());
            let response = match op.as_str() {
                "list_status" | "capture_status" => serde_json::json!({
                    "v": PROTOCOL_VERSION,
                    "instance_id": instance_id.to_string(),
                    "error": {
                        "code": "unknown_operation",
                        "message": format!("unknown operation {op:?}")
                    }
                }),
                "list" => serde_json::json!({
                    "v": PROTOCOL_VERSION,
                    "instance_id": instance_id.to_string(),
                    "result": {
                        "kind": "list",
                        "terminals": [{
                            "id": target_text,
                            "title": "legacy",
                            "status": "exited",
                            "dimensions": null,
                            "placement": {"kind": "detached"}
                        }]
                    }
                }),
                "capture" => serde_json::json!({
                    "v": PROTOCOL_VERSION,
                    "instance_id": instance_id.to_string(),
                    "result": {
                        "kind": "capture",
                        "capture": {
                            "terminal": {
                                "id": target_text,
                                "title": "legacy",
                                "status": "exited",
                                "dimensions": null,
                                "placement": {"kind": "detached"}
                            },
                            "cursor": {"column": 0, "row": 0, "visible": true},
                            "alternate": false,
                            "rows": [{"text": "LEGACY", "wrapped": false}]
                        }
                    }
                }),
                other => panic!("unexpected request op {other:?}"),
            };
            let body = serde_json::to_vec(&response).unwrap();
            protocol::write_frame(stream.as_ref(), &body, MAX_RESPONSE_FRAME_BYTES, deadline)
                .unwrap();
            stream.cancel();
        }
        seen
    });

    let list = request_list_status(&instance, Duration::from_secs(2)).unwrap();
    assert_eq!(list.terminals.len(), 1);
    assert_eq!(list.terminals[0].summary.status, TerminalStatus::Exited);
    assert!(list.terminals[0].summary.exit.is_none());

    let capture = request_capture_status(&instance, &target, Duration::from_secs(2)).unwrap();
    assert_eq!(capture.capture.terminal.status, TerminalStatus::Exited);
    assert!(capture.capture.terminal.exit.is_none());
    assert_eq!(capture.capture.rows[0].text, "LEGACY");

    let seen = server.join().unwrap();
    assert_eq!(seen, ["list_status", "list", "capture_status", "capture"]);
    stop.store(true, Ordering::Release);
}

fn register_raw_subscription(
    server: &TerminalServer,
    dispatcher: &ServerDispatcher,
    instance: &DiscoveredInstance,
) -> Arc<dyn LocalStream> {
    let stream = raw_connect(instance);
    raw_send_request(
        &stream,
        &WireRequest::subscribe(instance.instance_id()),
        Instant::now() + Duration::from_secs(2),
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(pending) = dispatcher.try_recv_subscription() {
            server.register_subscription(pending, Vec::new());
            return stream;
        }
        assert!(
            Instant::now() < deadline,
            "subscribe request did not reach subscription dispatcher"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn slow_subscriber_is_dropped_without_blocking_requests_or_other_subscribers() {
    let (_base, root) = runtime_root("ipc-slow-subscriber");
    let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();

    let slow = register_raw_subscription(&server, &dispatcher, &instance);
    let normal = register_raw_subscription(&server, &dispatcher, &instance);
    assert_eq!(server.active_subscriber_count(), 2);

    // Ordinary requests still complete promptly with a stuck subscriber attached.
    let request_instance = instance.clone();
    let request =
        thread::spawn(move || request_list(&request_instance, Duration::from_millis(800)));
    let request_start = Instant::now();
    loop {
        if let Some(pending) = dispatcher.try_recv() {
            let _ = pending.respond(Ok(OperationResult::List(vec![summary(
                shell(99),
                "served",
            )])));
            break;
        }
        assert!(
            request_start.elapsed() < Duration::from_millis(500),
            "ordinary request did not reach dispatcher while slow subscriber attached"
        );
        thread::sleep(Duration::from_millis(1));
    }
    let listed = request.join().unwrap().unwrap();
    assert_eq!(listed.terminals[0].summary.title, "served");
    assert!(
        request_start.elapsed() < Duration::from_millis(500),
        "ordinary request was delayed by slow subscriber: {:?}",
        request_start.elapsed()
    );

    let normal_events = Arc::new(AtomicUsize::new(0));
    let normal_events_reader = Arc::clone(&normal_events);
    let normal_reader = thread::spawn(move || {
        let mut created = 0usize;
        loop {
            let deadline = Instant::now() + Duration::from_secs(5);
            match protocol::read_frame(normal.as_ref(), MAX_RESPONSE_FRAME_BYTES, deadline) {
                Ok(body) => {
                    let event: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    if event["type"] == "terminal_created" {
                        created += 1;
                        normal_events_reader.store(created, Ordering::SeqCst);
                    }
                }
                Err(_) => break,
            }
        }
    });

    let title = "x".repeat(4096);
    let publish_start = Instant::now();
    for index in 0..120u64 {
        server.publish_terminal_event(protocol::TerminalEventPayload::Created {
            summary: summary(shell(index), &title),
        });
        thread::sleep(Duration::from_millis(1));
    }
    let publish_elapsed = publish_start.elapsed();
    assert!(
        publish_elapsed < Duration::from_secs(1),
        "publishing to a stuck subscriber blocked the app thread: {publish_elapsed:?}"
    );

    let deadline = Instant::now() + Duration::from_secs(4);
    while server.active_subscriber_count() > 1 {
        assert!(
            Instant::now() < deadline,
            "slow subscriber was never disconnected (active={})",
            server.active_subscriber_count()
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        server.active_subscriber_count(),
        1,
        "slow subscriber should be gone while normal subscriber remains"
    );

    let deadline = Instant::now() + Duration::from_secs(4);
    while normal_events.load(Ordering::SeqCst) < 120 {
        assert!(
            Instant::now() < deadline,
            "other subscriber missed events: {} of 120",
            normal_events.load(Ordering::SeqCst)
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(normal_events.load(Ordering::SeqCst), 120);
    drop(slow);
    server.shutdown();
    normal_reader.join().unwrap();
}

#[test]
fn subscribe_old_server_is_structured_unknown_operation_and_old_request_shape() {
    check_old_server_subscription("subscribe");
}

#[test]
fn screen_frames_old_server_is_structured_unknown_operation() {
    check_old_server_subscription("subscribe_frames");
}

#[test]
fn attach_old_server_is_structured_unknown_operation_before_any_resize() {
    check_old_server_subscription("attach");
}

fn check_old_server_subscription(operation: &'static str) {
    let (_base, root) = runtime_root("ipc-subscribe-old-server");
    let directory = allocate_instance_directory(&root).unwrap();
    let instance_id = InstanceId::generate();
    let descriptor = build_descriptor(directory.path(), instance_id.clone()).unwrap();
    let (mut acceptor, _wake) = transport::bind(&descriptor.endpoint, 8).unwrap();
    write_instance_descriptor(directory.path(), &descriptor).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let server_stop = Arc::clone(&stop);
    let server_instance = instance_id.clone();
    let server = thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..2 {
            let stream = loop {
                match acceptor.accept(&server_stop) {
                    Ok(Some(stream)) => break stream,
                    Ok(None) => {
                        if server_stop.load(Ordering::Acquire) {
                            return seen;
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("fake old server accept failed: {error}"),
                }
            };
            let deadline = Instant::now() + Duration::from_secs(2);
            let body = protocol::read_frame(stream.as_ref(), MAX_REQUEST_FRAME_BYTES, deadline)
                .expect("old server request frame");
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let op = request["op"].as_str().unwrap().to_owned();
            let is_probe = request["v"].as_u64() == Some(0);
            if op == operation {
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct OldWireRequest {
                    v: u16,
                    instance_id: InstanceId,
                    op: String,
                    #[serde(default)]
                    id: Option<String>,
                    #[serde(default)]
                    text: Option<String>,
                    #[serde(default)]
                    key: Option<serde_json::Value>,
                }
                let object = request.as_object().unwrap();
                assert!(
                    object.keys().all(|key| matches!(
                        key.as_str(),
                        "v" | "instance_id" | "op" | "id" | "text" | "key"
                    )),
                    "subscribe request added a field an old server would reject: {object:?}"
                );
                let old: OldWireRequest = serde_json::from_value(request.clone()).unwrap();
                assert_eq!(old.v, PROTOCOL_VERSION);
                assert_eq!(old.instance_id, server_instance);
                assert_eq!(old.op, operation);
                assert!(old.text.is_none() && old.key.is_none());
                match operation {
                    "subscribe_frames" | "attach" => {
                        assert_eq!(old.id, Some(format!("{server_instance}:0")));
                    }
                    _ => assert!(old.id.is_none()),
                }
            }
            seen.push(op.clone());
            let response = if is_probe {
                serde_json::json!({
                    "v": PROTOCOL_VERSION,
                    "instance_id": server_instance.to_string(),
                    "error": {
                        "code": "unsupported_version",
                        "message": "unsupported protocol version 0"
                    }
                })
            } else {
                assert_eq!(op, operation);
                serde_json::json!({
                    "v": PROTOCOL_VERSION,
                    "instance_id": server_instance.to_string(),
                    "error": {
                        "code": "unknown_operation",
                        "message": format!("unknown operation {operation:?}")
                    }
                })
            };
            let body = serde_json::to_vec(&response).unwrap();
            protocol::write_frame(stream.as_ref(), &body, MAX_RESPONSE_FRAME_BYTES, deadline)
                .unwrap();
            stream.cancel();
        }
        seen
    });

    let config = CliConfig {
        runtime_root: Some(root.clone()),
        ..CliConfig::default()
    };
    let target = format!("{instance_id}:0");
    let args: &[&str] = if operation == "subscribe_frames" {
        &["frames", &target]
    } else {
        &["events"]
    };
    let (code, out, err) = if operation == "attach" {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = super::run_attach_cli_with(&[target.into()], &config, &mut out, &mut err);
        assert_eq!(code, EXIT_REQUEST);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    } else {
        run_cli(&config, args)
    };
    assert_ne!(code, EXIT_OK, "old server must fail subscribe: {err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("unknown_operation"), "{err}");
    assert!(err.contains(operation), "{err}");
    let seen = server.join().unwrap();
    assert_eq!(seen, ["list", operation]);
    stop.store(true, Ordering::Release);
}

#[test]
fn subscribe_validation_rejects_terminal_and_input_fields() {
    let (_base, root) = runtime_root("ipc-subscribe-errors");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
    let instance = server.instance().unwrap().clone();
    let qualified = format!("{}:0", instance.instance_id());
    for body in [
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "subscribe",
            "id": qualified,
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "subscribe",
            "text": "x",
        }),
        serde_json::json!({
            "v": PROTOCOL_VERSION,
            "instance_id": instance.instance_id().to_string(),
            "op": "subscribe",
            "key": "enter",
        }),
    ] {
        let deadline = Instant::now() + Duration::from_secs(2);
        let stream = raw_connect(&instance);
        raw_send_body(&stream, &serde_json::to_vec(&body).unwrap(), deadline);
        assert_eq!(
            raw_error(&stream, deadline).code,
            WireErrorCode::BadRequest,
            "{body}"
        );
    }
    server.shutdown();
}

#[test]
fn event_frame_decode_passes_unknown_future_types_and_validates_identity() {
    let instance = InstanceId::generate();
    let body = serde_json::json!({
        "seq": 7,
        "ts": "2026-01-02T03:04:05.678Z",
        "instance_id": instance.to_string(),
        "type": "future_terminal_signal",
        "terminal_id": format!("{instance}:0"),
        "new_field": 42
    });
    let body = serde_json::to_vec(&body).unwrap();
    match protocol::decode_event_frame(&body, &instance).unwrap() {
        protocol::EventFrame::Event { event_type, body } => {
            assert_eq!(event_type, "future_terminal_signal");
            let decoded: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(decoded["new_field"], 42);
        }
        protocol::EventFrame::Error(error) => panic!("unexpected error frame: {error:?}"),
    }
    let other = InstanceId::generate();
    assert_eq!(
        match protocol::decode_event_frame(&body, &other) {
            Err(error) => error.code,
            Ok(_) => panic!("cross-instance event accepted"),
        },
        WireErrorCode::InstanceMismatch
    );
    let missing_seq = serde_json::to_vec(&serde_json::json!({
        "ts": "2026-01-02T03:04:05.678Z",
        "instance_id": instance.to_string(),
        "type": "subscribed",
        "terminals": []
    }))
    .unwrap();
    assert_eq!(
        match protocol::decode_event_frame(&missing_seq, &instance) {
            Err(error) => error.code,
            Ok(_) => panic!("event without seq accepted"),
        },
        WireErrorCode::BadRequest
    );
}
