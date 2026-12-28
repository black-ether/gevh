//! Bounded local IPC server with non-blocking dispatcher handoff.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::discovery::{
    allocate_instance_directory, build_descriptor, build_descriptor_with_headless,
    write_instance_descriptor, DiscoveredInstance, InstanceDescriptor,
};
use super::identity::InstanceId;
use super::protocol::{
    self, FrameError, Operation, OperationResult, WireError, WireErrorCode, WireResponse,
    MAX_CONCURRENT_CONNECTIONS, MAX_PENDING_REQUESTS, MAX_PENDING_RESPONSES,
    MAX_REQUEST_FRAME_BYTES, MAX_RESPONSE_FRAME_BYTES, MAX_TRANSPORT_WORKERS,
};
use super::transport::{self, Acceptor, AcceptorWake, LocalStream, PeerStatus};
use crate::temp::RuntimeDir;
use crate::TerminalAccessError;

pub const DEFAULT_CONNECTION_DEADLINE: Duration = Duration::from_secs(2);
const SHUTDOWN_JOIN_TIMEOUT: Duration = Duration::from_millis(500);
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(10);
const EXCESS_CONNECTION_DRAIN_TIMEOUT: Duration = Duration::from_millis(200);
const MAX_EXCESS_CONNECTION_QUEUE: usize = 8;
const REJECT_POLL_INTERVAL: Duration = Duration::from_millis(20);

// Test-only per-server count of live server threads and failure injection.
// Each server owns its own tracker so concurrent tests observe only their own
// server threads and injected startup failures.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct ServerThreadTracker {
    live: Arc<AtomicUsize>,
    fail_after_publish: Arc<AtomicBool>,
    excess_connections: Arc<AtomicUsize>,
    disconnected_waiters: Arc<AtomicUsize>,
}

#[cfg(test)]
impl ServerThreadTracker {
    pub(crate) fn new() -> Self {
        Self {
            live: Arc::new(AtomicUsize::new(0)),
            fail_after_publish: Arc::new(AtomicBool::new(false)),
            excess_connections: Arc::new(AtomicUsize::new(0)),
            disconnected_waiters: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn live(&self) -> usize {
        self.live.load(Ordering::Acquire)
    }

    pub(crate) fn excess_connections(&self) -> usize {
        self.excess_connections.load(Ordering::Acquire)
    }

    fn record_excess_connection(&self) {
        self.excess_connections.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn disconnected_waiters(&self) -> usize {
        self.disconnected_waiters.load(Ordering::Acquire)
    }

    fn record_disconnected_waiter(&self) {
        self.disconnected_waiters.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn fail_next_start_after_publish(&self) {
        self.fail_after_publish.store(true, Ordering::Release);
    }

    fn take_fail_after_publish(&self) -> bool {
        self.fail_after_publish.swap(false, Ordering::AcqRel)
    }
}

#[cfg(not(test))]
#[derive(Clone, Copy)]
struct ServerThreadTracker;

#[cfg(not(test))]
impl ServerThreadTracker {
    fn new() -> Self {
        Self
    }
}

struct ServerThreadGuard {
    #[cfg(test)]
    tracker: ServerThreadTracker,
}

impl ServerThreadGuard {
    fn start(tracker: ServerThreadTracker) -> Self {
        #[cfg(test)]
        {
            tracker.live.fetch_add(1, Ordering::AcqRel);
            Self { tracker }
        }
        #[cfg(not(test))]
        {
            let _ = tracker;
            Self {}
        }
    }
}

#[cfg(test)]
impl Drop for ServerThreadGuard {
    fn drop(&mut self) {
        self.tracker.live.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ServerLimits {
    pub max_connections: usize,
    pub max_workers: usize,
    pub max_pending_requests: usize,
    pub max_pending_responses: usize,
    pub connection_deadline: Duration,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self {
            max_connections: MAX_CONCURRENT_CONNECTIONS,
            max_workers: MAX_TRANSPORT_WORKERS,
            max_pending_requests: MAX_PENDING_REQUESTS,
            max_pending_responses: MAX_PENDING_RESPONSES,
            connection_deadline: DEFAULT_CONNECTION_DEADLINE,
        }
    }
}

impl ServerLimits {
    fn validate(&self) -> Result<(), ServerError> {
        if self.max_connections == 0 {
            return Err(ServerError::InvalidLimits(
                "max_connections must be non-zero",
            ));
        }
        if self.max_workers == 0 {
            return Err(ServerError::InvalidLimits("max_workers must be non-zero"));
        }
        if self.max_workers > self.max_connections {
            return Err(ServerError::InvalidLimits(
                "max_workers cannot exceed max_connections",
            ));
        }
        if self.max_pending_requests == 0 {
            return Err(ServerError::InvalidLimits(
                "max_pending_requests must be non-zero",
            ));
        }
        if self.max_pending_responses == 0 {
            return Err(ServerError::InvalidLimits(
                "max_pending_responses must be non-zero",
            ));
        }
        if self.connection_deadline.is_zero() {
            return Err(ServerError::InvalidLimits(
                "connection_deadline must be non-zero",
            ));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum ServerError {
    Io(io::Error),
    InvalidLimits(&'static str),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::InvalidLimits(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ServerError {}

impl From<io::Error> for ServerError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct TerminalServer {
    inner: Option<ServerInner>,
}

struct ServerInner {
    instance: DiscoveredInstance,
    runtime: Option<RuntimeDir>,
    stop: Arc<AtomicBool>,
    wake: AcceptorWake,
    listener: Option<JoinHandle<()>>,
    workers: Vec<JoinHandle<()>>,
    reject: Option<JoinHandle<()>>,
    context: Arc<ServerContext>,
}

pub struct ServerDispatcher {
    receiver: Receiver<QueuedOperation>,
}

pub struct PendingOperation {
    queued: QueuedOperation,
}

struct QueuedOperation {
    operation: Operation,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    reply: SyncSender<ResponseEnvelope>,
    response_slots: Arc<ResponseSlots>,
}

struct ResponseEnvelope {
    result: Result<OperationResult, TerminalAccessError>,
    _permit: ResponsePermit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RespondOutcome {
    Delivered,
    Cancelled,
    Expired,
    Busy,
    Disconnected,
}

struct ResponseSlots {
    max: usize,
    current: AtomicUsize,
}

impl ResponseSlots {
    fn new(max: usize) -> Self {
        Self {
            max,
            current: AtomicUsize::new(0),
        }
    }

    fn try_acquire(self: &Arc<Self>) -> Option<ResponsePermit> {
        let mut current = self.current.load(Ordering::Acquire);
        loop {
            if current >= self.max {
                return None;
            }
            match self.current.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(ResponsePermit(Arc::clone(self))),
                Err(actual) => current = actual,
            }
        }
    }
}

struct ResponsePermit(Arc<ResponseSlots>);

impl Drop for ResponsePermit {
    fn drop(&mut self) {
        self.0.current.fetch_sub(1, Ordering::AcqRel);
    }
}

struct ConnectionSlot(Arc<ServerContext>);

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.active_connections.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Connection {
    id: u64,
    stream: Arc<dyn LocalStream>,
    _slot: ConnectionSlot,
}

struct ConnectionQueue {
    connections: VecDeque<Connection>,
}

struct ServerContext {
    instance_id: InstanceId,
    limits: ServerLimits,
    stop: Arc<AtomicBool>,
    request_tx: SyncSender<QueuedOperation>,
    reject_tx: SyncSender<Arc<dyn LocalStream>>,
    response_slots: Arc<ResponseSlots>,
    queue: Mutex<ConnectionQueue>,
    ready: Condvar,
    active_streams: Mutex<HashMap<u64, Weak<dyn LocalStream>>>,
    active_connections: AtomicUsize,
    next_connection_id: AtomicU64,
    thread_tracker: ServerThreadTracker,
}

impl ServerContext {
    fn try_acquire_connection(self: &Arc<Self>) -> Option<ConnectionSlot> {
        let mut current = self.active_connections.load(Ordering::Acquire);
        loop {
            if current >= self.limits.max_connections {
                return None;
            }
            match self.active_connections.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(ConnectionSlot(Arc::clone(self))),
                Err(actual) => current = actual,
            }
        }
    }

    fn register_stream(self: &Arc<Self>, id: u64, stream: &Arc<dyn LocalStream>) {
        let mut streams = self
            .active_streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        streams.insert(id, Arc::downgrade(stream));
    }

    fn remove_stream(&self, id: u64) {
        let mut streams = self
            .active_streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        streams.remove(&id);
    }

    fn cancel_active_streams(&self) {
        let streams = {
            let streams = self
                .active_streams
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            streams
                .values()
                .filter_map(Weak::upgrade)
                .collect::<Vec<Arc<dyn LocalStream>>>()
        };
        for stream in streams {
            stream.cancel();
        }
    }

    fn enqueue(&self, connection: Connection) {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.stop.load(Ordering::Acquire) {
            drop(queue);
            connection.stream.cancel();
            return;
        }
        queue.connections.push_back(connection);
        self.ready.notify_one();
    }

    fn wake_workers(&self) {
        let _queue = self
            .queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.ready.notify_all();
    }

    fn close_queued(&self) {
        let connections = {
            let mut queue = self
                .queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            queue.connections.drain(..).collect::<Vec<_>>()
        };
        for connection in connections {
            connection.stream.cancel();
        }
    }
}

pub(crate) fn prepare_runtime_root(root: &Path) -> io::Result<()> {
    match fs::symlink_metadata(root) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = fs::DirBuilder::new();
                builder.recursive(true).mode(0o700);
                builder.create(root)?;
            }
            #[cfg(windows)]
            {
                crate::ipc::create_owned_directory_all(root)?;
            }
            #[cfg(not(any(unix, windows)))]
            {
                fs::create_dir_all(root)?;
            }
        }
        Err(error) => return Err(error),
    }
    transport::validate_runtime_root(root)
}

impl TerminalServer {
    pub fn start() -> Result<(Self, ServerDispatcher), ServerError> {
        let root = std::path::absolute(crate::temp::runtime_root())?;
        Self::start_in(&root)
    }

    pub fn start_headless() -> Result<(Self, ServerDispatcher), ServerError> {
        let root = std::path::absolute(crate::temp::runtime_root())?;
        Self::start_headless_in(&root)
    }

    pub(crate) fn start_in(root: &Path) -> Result<(Self, ServerDispatcher), ServerError> {
        Self::start_in_with_limits(root, ServerLimits::default())
    }

    pub(crate) fn start_headless_in(root: &Path) -> Result<(Self, ServerDispatcher), ServerError> {
        Self::start_in_internal(
            root,
            ServerLimits::default(),
            ServerThreadTracker::new(),
            true,
        )
    }

    pub(crate) fn start_in_with_limits(
        root: &Path,
        limits: ServerLimits,
    ) -> Result<(Self, ServerDispatcher), ServerError> {
        Self::start_in_internal(root, limits, ServerThreadTracker::new(), false)
    }

    #[cfg(test)]
    pub(crate) fn start_in_tracked(
        root: &Path,
        tracker: ServerThreadTracker,
    ) -> Result<(Self, ServerDispatcher), ServerError> {
        Self::start_in_internal(root, ServerLimits::default(), tracker, false)
    }

    fn start_in_internal(
        root: &Path,
        limits: ServerLimits,
        thread_tracker: ServerThreadTracker,
        headless: bool,
    ) -> Result<(Self, ServerDispatcher), ServerError> {
        limits.validate()?;
        let root = std::path::absolute(root)?;
        prepare_runtime_root(&root)?;
        let runtime = allocate_instance_directory(&root)?;
        let directory = runtime.path().to_path_buf();
        let instance_id = InstanceId::generate();
        let descriptor = if headless {
            build_descriptor_with_headless(&directory, instance_id.clone(), true)?
        } else {
            build_descriptor(&directory, instance_id.clone())?
        };
        let max_pipe_instances = limits
            .max_connections
            .saturating_add(MAX_EXCESS_CONNECTION_QUEUE)
            // Bounded server-side pipe handles that can coexist with the
            // listener: one accepted during replacement, one excess stream
            // being drained by the reject worker, and one listening instance.
            .saturating_add(3);
        let (acceptor, wake) = match transport::bind(&descriptor.endpoint, max_pipe_instances) {
            Ok(bound) => bound,
            Err(error) => {
                drop(runtime);
                return Err(ServerError::Io(error));
            }
        };
        if let Err(error) = write_instance_descriptor(&directory, &descriptor) {
            drop(acceptor);
            drop(runtime);
            return Err(ServerError::Io(error));
        }
        match super::discovery::read_instance_descriptor(&directory) {
            Ok(read) if read == descriptor => {}
            Ok(_) => {
                drop(acceptor);
                drop(runtime);
                return Err(ServerError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "descriptor verification failed after write",
                )));
            }
            Err(error) => {
                drop(acceptor);
                drop(runtime);
                return Err(ServerError::Io(error));
            }
        }
        #[cfg(test)]
        if thread_tracker.take_fail_after_publish() {
            drop(acceptor);
            drop(wake);
            drop(runtime);
            return Err(ServerError::Io(io::Error::other(
                "injected startup failure after publish",
            )));
        }

        let (request_tx, request_rx) = mpsc::sync_channel(limits.max_pending_requests);
        let (reject_tx, reject_rx) = mpsc::sync_channel(MAX_EXCESS_CONNECTION_QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let response_slots = Arc::new(ResponseSlots::new(limits.max_pending_responses));
        let context = Arc::new(ServerContext {
            instance_id: instance_id.clone(),
            limits,
            stop: Arc::clone(&stop),
            request_tx,
            reject_tx,
            response_slots,
            queue: Mutex::new(ConnectionQueue {
                connections: VecDeque::new(),
            }),
            ready: Condvar::new(),
            active_streams: Mutex::new(HashMap::new()),
            active_connections: AtomicUsize::new(0),
            next_connection_id: AtomicU64::new(1),
            thread_tracker,
        });
        let instance = DiscoveredInstance::new(directory.clone(), descriptor.clone());

        let mut workers = Vec::with_capacity(limits.max_workers);
        for index in 0..limits.max_workers {
            let worker_context = Arc::clone(&context);
            match thread::Builder::new()
                .name(format!("gevh-ipc-worker-{index}"))
                .spawn(move || worker_loop(worker_context))
            {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    stop.store(true, Ordering::Release);
                    context.cancel_active_streams();
                    context.close_queued();
                    context.wake_workers();
                    wake.wake();
                    let deadline = Instant::now() + SHUTDOWN_JOIN_TIMEOUT;
                    for handle in workers {
                        join_bounded(handle, deadline);
                    }
                    drop(acceptor);
                    drop(runtime);
                    return Err(ServerError::Io(error));
                }
            }
        }

        let reject_context = Arc::clone(&context);
        let reject = match thread::Builder::new()
            .name("gevh-ipc-reject".into())
            .spawn(move || reject_loop(reject_context, reject_rx))
        {
            Ok(handle) => handle,
            Err(error) => {
                stop.store(true, Ordering::Release);
                context.cancel_active_streams();
                context.close_queued();
                context.wake_workers();
                wake.wake();
                let deadline = Instant::now() + SHUTDOWN_JOIN_TIMEOUT;
                for handle in workers {
                    join_bounded(handle, deadline);
                }
                drop(acceptor);
                drop(runtime);
                return Err(ServerError::Io(error));
            }
        };

        let listener_context = Arc::clone(&context);
        let listener_stop = Arc::clone(&stop);
        let listener = match thread::Builder::new()
            .name("gevh-ipc-listener".into())
            .spawn(move || listener_loop(acceptor, listener_context, listener_stop))
        {
            Ok(handle) => handle,
            Err(error) => {
                stop.store(true, Ordering::Release);
                context.cancel_active_streams();
                context.close_queued();
                context.wake_workers();
                wake.wake();
                let deadline = Instant::now() + SHUTDOWN_JOIN_TIMEOUT;
                for handle in workers {
                    join_bounded(handle, deadline);
                }
                join_bounded(reject, deadline);
                drop(runtime);
                return Err(ServerError::Io(error));
            }
        };

        Ok((
            Self {
                inner: Some(ServerInner {
                    instance,
                    runtime: Some(runtime),
                    stop,
                    wake,
                    listener: Some(listener),
                    workers,
                    reject: Some(reject),
                    context,
                }),
            },
            ServerDispatcher {
                receiver: request_rx,
            },
        ))
    }

    pub fn instance_id(&self) -> Option<&InstanceId> {
        self.inner
            .as_ref()
            .map(|inner| inner.instance.instance_id())
    }

    pub fn instance(&self) -> Option<&DiscoveredInstance> {
        self.inner.as_ref().map(|inner| &inner.instance)
    }

    pub fn descriptor(&self) -> Option<&InstanceDescriptor> {
        self.inner.as_ref().map(|inner| inner.instance.descriptor())
    }

    #[cfg(test)]
    pub(crate) fn thread_tracker(&self) -> ServerThreadTracker {
        self.inner
            .as_ref()
            .expect("active server has a thread tracker")
            .context
            .thread_tracker
            .clone()
    }

    pub(crate) fn active_connection_count(&self) -> usize {
        self.inner.as_ref().map_or(0, |inner| {
            inner.context.active_connections.load(Ordering::Acquire)
        })
    }

    pub(crate) fn wait_for_active_connections(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.active_connection_count() == 0 {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        let Some(mut inner) = self.inner.take() else {
            return;
        };
        inner.stop.store(true, Ordering::Release);
        inner.context.cancel_active_streams();
        inner.context.close_queued();
        inner.context.wake_workers();
        inner.wake.wake();
        let join_deadline = Instant::now() + SHUTDOWN_JOIN_TIMEOUT;
        if let Some(listener) = inner.listener.take() {
            join_bounded(listener, join_deadline);
        }
        inner.context.cancel_active_streams();
        inner.context.close_queued();
        for worker in inner.workers.drain(..) {
            join_bounded(worker, join_deadline);
        }
        if let Some(reject) = inner.reject.take() {
            join_bounded(reject, join_deadline);
        }
        let runtime = inner.runtime.take();
        drop(inner);
        drop(runtime);
    }
}

impl Drop for TerminalServer {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

fn join_bounded(handle: JoinHandle<()>, deadline: Instant) -> bool {
    loop {
        if handle.is_finished() {
            let _ = handle.join();
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn listener_loop(mut acceptor: Acceptor, context: Arc<ServerContext>, stop: Arc<AtomicBool>) {
    let _thread_guard = ServerThreadGuard::start(context.thread_tracker.clone());
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        match acceptor.accept(&stop) {
            Ok(Some(stream)) => {
                if stop.load(Ordering::Acquire) {
                    stream.cancel();
                    break;
                }
                let Some(slot) = context.try_acquire_connection() else {
                    reject_excess_connection(&context, stream);
                    continue;
                };
                let id = context.next_connection_id.fetch_add(1, Ordering::Relaxed);
                context.register_stream(id, &stream);
                context.enqueue(Connection {
                    id,
                    stream,
                    _slot: slot,
                });
            }
            Ok(None) => break,
            Err(error) => {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let _ = &error;
                #[cfg(test)]
                eprintln!("IPC listener accept failed, stopping listener: {error:?}");
                // A failed accept cannot be retried without busy-spinning; the
                // server stops accepting and shutdown remains clean.
                break;
            }
        }
    }
}

fn worker_loop(context: Arc<ServerContext>) {
    let _thread_guard = ServerThreadGuard::start(context.thread_tracker.clone());
    loop {
        let connection = {
            let mut queue = context
                .queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            while queue.connections.is_empty() && !context.stop.load(Ordering::Acquire) {
                queue = context
                    .ready
                    .wait(queue)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if context.stop.load(Ordering::Acquire) || queue.connections.is_empty() {
                break;
            }
            queue.connections.pop_front()
        };
        let Some(connection) = connection else {
            break;
        };
        let id = connection.id;
        handle_connection(&context, connection);
        context.remove_stream(id);
    }
}

fn reject_excess_connection(context: &ServerContext, stream: Arc<dyn LocalStream>) {
    #[cfg(test)]
    context.thread_tracker.record_excess_connection();
    // Hand excess connections to one bounded rejection worker so the listener
    // never stalls draining a slow or silent client. When the bounded queue is
    // saturated, close the excess stream immediately.
    if let Err(TrySendError::Full(stream) | TrySendError::Disconnected(stream)) =
        context.reject_tx.try_send(stream)
    {
        stream.cancel();
    }
}

fn reject_loop(context: Arc<ServerContext>, receiver: Receiver<Arc<dyn LocalStream>>) {
    let _thread_guard = ServerThreadGuard::start(context.thread_tracker.clone());
    loop {
        if context.stop.load(Ordering::Acquire) {
            break;
        }
        let stream = match receiver.recv_timeout(REJECT_POLL_INTERVAL) {
            Ok(stream) => stream,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let id = context.next_connection_id.fetch_add(1, Ordering::Relaxed);
        context.register_stream(id, &stream);
        handle_excess_connection(&context, &stream);
        context.remove_stream(id);
    }
}

fn handle_excess_connection(context: &ServerContext, stream: &Arc<dyn LocalStream>) {
    let deadline = Instant::now()
        + context
            .limits
            .connection_deadline
            .min(EXCESS_CONNECTION_DRAIN_TIMEOUT);
    send_direct_error(
        context,
        stream,
        WireError::new(
            WireErrorCode::Busy,
            "server connection limit reached; retry when the instance is less busy",
        ),
        deadline,
    );
    // Drain at most one request frame so a well-behaved client finishes
    // writing before the connection closes and can read the busy response.
    let _ = protocol::read_frame(stream.as_ref(), MAX_REQUEST_FRAME_BYTES, deadline);
}

fn send_direct_error(
    context: &ServerContext,
    stream: &Arc<dyn LocalStream>,
    error: WireError,
    deadline: Instant,
) {
    if Instant::now() >= deadline {
        return;
    }
    let response = WireResponse::error(&context.instance_id, error);
    let Ok(bytes) = protocol::serialize_response(&response, MAX_RESPONSE_FRAME_BYTES) else {
        return;
    };
    let _ = protocol::write_frame(stream.as_ref(), &bytes, MAX_RESPONSE_FRAME_BYTES, deadline);
}

fn handle_connection(context: &Arc<ServerContext>, connection: Connection) {
    let stream = connection.stream;
    let deadline = Instant::now() + context.limits.connection_deadline;
    let body = match protocol::read_frame(stream.as_ref(), MAX_REQUEST_FRAME_BYTES, deadline) {
        Ok(body) => body,
        Err(FrameError::TooLarge { .. }) => {
            send_direct_error(
                context,
                &stream,
                WireError::new(
                    WireErrorCode::TooLarge,
                    "request frame exceeds the configured request bound",
                ),
                deadline,
            );
            return;
        }
        Err(FrameError::Empty) => {
            send_direct_error(
                context,
                &stream,
                WireError::new(WireErrorCode::BadRequest, "empty request frame"),
                deadline,
            );
            return;
        }
        Err(FrameError::Incomplete) => {
            send_direct_error(
                context,
                &stream,
                WireError::new(WireErrorCode::BadRequest, "incomplete request frame"),
                deadline,
            );
            return;
        }
        Err(FrameError::Closed | FrameError::Deadline | FrameError::Io(_)) => return,
    };
    match stream.peer_status() {
        PeerStatus::Open => {}
        PeerStatus::ExtraData => {
            send_direct_error(
                context,
                &stream,
                WireError::new(
                    WireErrorCode::BadRequest,
                    "unexpected trailing bytes after request frame",
                ),
                deadline,
            );
            return;
        }
        PeerStatus::Closed => return,
    }
    let wire_request = match protocol::decode_request(&body) {
        Ok(request) => request,
        Err(error) => {
            send_direct_error(context, &stream, error, deadline);
            return;
        }
    };
    let operation = match protocol::validate_request(wire_request, &context.instance_id) {
        Ok(operation) => operation,
        Err(error) => {
            send_direct_error(context, &stream, error, deadline);
            return;
        }
    };
    if context.stop.load(Ordering::Acquire) || Instant::now() >= deadline {
        return;
    }

    let (reply, reply_rx) = mpsc::sync_channel(1);
    let cancelled = Arc::new(AtomicBool::new(false));
    let queued = QueuedOperation {
        operation: operation.clone(),
        deadline,
        cancelled: Arc::clone(&cancelled),
        reply,
        response_slots: Arc::clone(&context.response_slots),
    };
    match context.request_tx.try_send(queued) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            send_direct_error(
                context,
                &stream,
                WireError::new(WireErrorCode::Busy, "pending operation queue is full"),
                deadline,
            );
            return;
        }
        Err(TrySendError::Disconnected(_)) => {
            send_direct_error(
                context,
                &stream,
                WireError::new(WireErrorCode::Busy, "operation dispatcher is unavailable"),
                deadline,
            );
            return;
        }
    }

    let mut last_peer_check = Instant::now();
    loop {
        let now = Instant::now();
        if now >= deadline || context.stop.load(Ordering::Acquire) {
            cancelled.store(true, Ordering::Release);
            return;
        }
        if now.duration_since(last_peer_check) >= WAIT_POLL_INTERVAL {
            last_peer_check = now;
            match stream.peer_status() {
                PeerStatus::Open => {}
                PeerStatus::Closed => {
                    cancelled.store(true, Ordering::Release);
                    #[cfg(test)]
                    context.thread_tracker.record_disconnected_waiter();
                    return;
                }
                PeerStatus::ExtraData => {
                    cancelled.store(true, Ordering::Release);
                    send_direct_error(
                        context,
                        &stream,
                        WireError::new(
                            WireErrorCode::BadRequest,
                            "unexpected trailing bytes after request frame",
                        ),
                        deadline,
                    );
                    return;
                }
            }
        }
        let wait = deadline
            .saturating_duration_since(now)
            .min(WAIT_POLL_INTERVAL)
            .max(Duration::from_millis(1));
        match reply_rx.recv_timeout(wait) {
            Ok(envelope) => {
                if context.stop.load(Ordering::Acquire) || Instant::now() >= deadline {
                    return;
                }
                let response =
                    WireResponse::result(&context.instance_id, &operation, envelope.result);
                let limit = protocol::response_limit(&operation);
                let bytes = match protocol::serialize_response(&response, limit) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        let fallback = WireResponse::error(&context.instance_id, error);
                        let Ok(bytes) =
                            protocol::serialize_response(&fallback, MAX_RESPONSE_FRAME_BYTES)
                        else {
                            return;
                        };
                        bytes
                    }
                };
                if context.stop.load(Ordering::Acquire) || Instant::now() >= deadline {
                    return;
                }
                match stream.peer_status() {
                    PeerStatus::Open => {}
                    PeerStatus::ExtraData => {
                        send_direct_error(
                            context,
                            &stream,
                            WireError::new(
                                WireErrorCode::BadRequest,
                                "unexpected trailing bytes after request frame",
                            ),
                            deadline,
                        );
                        return;
                    }
                    PeerStatus::Closed => return,
                }
                let _ = protocol::write_frame(
                    stream.as_ref(),
                    &bytes,
                    MAX_RESPONSE_FRAME_BYTES,
                    deadline,
                );
                return;
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl ServerDispatcher {
    pub fn try_recv(&self) -> Option<PendingOperation> {
        loop {
            match self.receiver.try_recv() {
                Ok(queued) => {
                    let pending = PendingOperation { queued };
                    if pending.is_expired() {
                        pending.queued.cancelled.store(true, Ordering::Release);
                        drop(pending);
                        continue;
                    }
                    return Some(pending);
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => return None,
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn recv_timeout(&self, timeout: Duration) -> Option<PendingOperation> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            match self.receiver.recv_timeout(deadline - now) {
                Ok(queued) => {
                    let pending = PendingOperation { queued };
                    if pending.is_expired() {
                        pending.queued.cancelled.store(true, Ordering::Release);
                        drop(pending);
                        continue;
                    }
                    return Some(pending);
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

impl PendingOperation {
    pub fn operation(&self) -> &Operation {
        &self.queued.operation
    }

    pub fn deadline(&self) -> Instant {
        self.queued.deadline
    }

    pub fn is_cancelled(&self) -> bool {
        self.queued.cancelled.load(Ordering::Acquire)
    }

    pub fn is_deadline_expired(&self) -> bool {
        Instant::now() >= self.queued.deadline
    }

    pub fn is_expired(&self) -> bool {
        self.is_cancelled() || self.is_deadline_expired()
    }

    pub fn respond(self, result: Result<OperationResult, TerminalAccessError>) -> RespondOutcome {
        if self.queued.cancelled.load(Ordering::Acquire) {
            return RespondOutcome::Cancelled;
        }
        if Instant::now() >= self.queued.deadline {
            self.queued.cancelled.store(true, Ordering::Release);
            return RespondOutcome::Expired;
        }
        let Some(permit) = self.queued.response_slots.try_acquire() else {
            return RespondOutcome::Busy;
        };
        let envelope = ResponseEnvelope {
            result,
            _permit: permit,
        };
        match self.queued.reply.try_send(envelope) {
            Ok(()) => RespondOutcome::Delivered,
            Err(TrySendError::Full(_)) => RespondOutcome::Busy,
            Err(TrySendError::Disconnected(_)) => RespondOutcome::Disconnected,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_response_slots_enforce_independent_bound_and_release() {
        let slots = Arc::new(ResponseSlots::new(1));
        let first = slots.try_acquire().expect("first response slot");
        assert!(
            slots.try_acquire().is_none(),
            "pending response bound must reject excess responses"
        );
        drop(first);
        let second = slots
            .try_acquire()
            .expect("slot released after response disposal");
        drop(second);
    }
}
