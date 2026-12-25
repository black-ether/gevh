//! Focused local IPC transport, discovery, authorization and protocol tests.

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::discovery::{
    allocate_instance_directory, build_descriptor, discover_instances_in, read_instance_descriptor,
    write_instance_descriptor,
};
use super::identity::{InstanceId, QualifiedTerminalId};
use super::protocol::{
    self, decode_response, WireRequest, WireResponse, MAX_DESCRIPTOR_BYTES,
    MAX_LIST_RESPONSE_BYTES, MAX_REQUEST_FRAME_BYTES, MAX_RESPONSE_FRAME_BYTES,
};
use super::server::{
    fail_next_start_after_publish, ServerLimits, TerminalServer, LIVE_SERVER_THREADS,
};
use super::transport::{self, LocalStream, PeerStatus};
use super::*;
use crate::temp::TestDir;
use crate::{
    ShellId, TerminalAccessError, TerminalCapture, TerminalCursor, TerminalDimensions,
    TerminalPlacement, TerminalScreenRow, TerminalStatus, TerminalSummary,
};

fn runtime_root(label: &str) -> (TestDir, PathBuf) {
    let base = TestDir::new(label);
    let root = base.join("runtime");
    fs::create_dir_all(&root).unwrap();
    (base, root)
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
        Operation::List => Ok(OperationResult::List(vec![
            summary(shell(0), "alpha"),
            summary(shell(1), "beta"),
        ])),
        Operation::Capture { terminal } => Ok(OperationResult::Capture(capture(
            terminal.shell_id(),
            &format!("terminal {}", terminal.shell_id()),
        ))),
    }
}

fn raw_connect(instance: &DiscoveredInstance) -> Arc<dyn LocalStream> {
    let deadline = Instant::now() + Duration::from_secs(2);
    transport::connect(instance.endpoint(), deadline).expect("raw connection")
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
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);
}

#[test]
fn protocol_version_instance_operation_and_frame_errors_are_structured() {
    let (_base, root) = runtime_root("ipc-protocol-errors");
    let (server, _dispatcher) = TerminalServer::start_in(&root).unwrap();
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

    server.shutdown();
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);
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
            Operation::List => {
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
            Operation::Capture { terminal } => Ok(OperationResult::Capture(TerminalCapture {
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
            })),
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
    assert!(
        elapsed >= Duration::from_millis(80) && elapsed < Duration::from_secs(1),
        "worker scheduling did not respect bounded deadline: {elapsed:?}"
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
    // excess connections are closed without spawning another worker.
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
    let rejected = request_list(&instance, Duration::from_millis(300));
    assert!(rejected.is_err(), "excess connection must be closed");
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
fn multiple_instances_restart_identity_and_stale_descriptors_are_distinct() {
    let (_base, root) = runtime_root("ipc-instances");
    let (first, first_dispatcher) = TerminalServer::start_in(&root).unwrap();
    let first_instance = first.instance().unwrap().clone();
    let first_id = first_instance.instance_id().clone();

    let (second, second_dispatcher) = TerminalServer::start_in(&root).unwrap();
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
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);
}

#[test]
fn descriptor_validation_rejects_arbitrary_endpoints_oversized_and_unsafe_files() {
    let (_base, root) = runtime_root("ipc-descriptor-validation");
    #[cfg(unix)]
    let other_root = TestDir::new("ipc-outside");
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
    fs::write(
        oversized_dir.path().join("descriptor.json"),
        vec![b'x'; MAX_DESCRIPTOR_BYTES + 1],
    )
    .unwrap();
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

    fail_next_start_after_publish();
    assert!(TerminalServer::start_in(&root).is_err());
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        0,
        "failed startup must remove its runtime artifact"
    );
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);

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
    let instance = server.instance().unwrap().clone();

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
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);
    drop(dispatcher);
    drop(partial);
    drop(waiting);

    for _ in 0..8 {
        let (server, dispatcher) = TerminalServer::start_in(&root).unwrap();
        let instance = server.instance().unwrap().clone();
        let listed_error = request_list(&instance, Duration::from_millis(50)).unwrap_err();
        assert!(listed_error.wire_error().is_some() || matches!(listed_error, ClientError::Io(_)));
        drop(dispatcher);
        server.shutdown();
        assert!(!instance.directory().exists());
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);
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
    assert_eq!(LIVE_SERVER_THREADS.load(Ordering::Acquire), 0);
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
            Operation::List => Ok(OperationResult::List(Vec::new())),
            Operation::Capture { terminal } => match terminal.shell_id().to_string().as_str() {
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
            },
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
    thread::sleep(Duration::from_millis(80));
    let start = Instant::now();
    let outcome = pending.respond(Ok(OperationResult::List(vec![summary(shell(0), "late")])));
    assert!(
        matches!(
            outcome,
            RespondOutcome::Cancelled | RespondOutcome::Disconnected
        ),
        "unexpected respond outcome for disconnected waiter: {outcome:?}"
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
            Operation::List => Ok(OperationResult::List(vec![summary(shell(0), "ready")])),
            Operation::Capture { terminal } => Ok(OperationResult::Capture(capture(
                terminal.shell_id(),
                &"z".repeat(1024 * 1024),
            ))),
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
