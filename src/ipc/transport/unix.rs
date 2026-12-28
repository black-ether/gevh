//! Unix domain socket transport implementation.

use std::fs::{self, File, Metadata, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{LocalStream, PeerStatus};
use crate::ipc::identity::InstanceId;

const SOCKET_FILE: &str = "terminal.sock";
const ACCEPT_POLL_TIMEOUT: Duration = Duration::from_millis(20);
const WAKE_CONNECT_TIMEOUT: Duration = Duration::from_millis(50);
const BACKLOG_RETRY_SLEEP: Duration = Duration::from_millis(2);

#[repr(C)]
#[derive(Clone, Copy)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod sys {
    use super::PollFd;

    pub(super) const AF_UNIX: i32 = 1;
    pub(super) const SOCK_STREAM: i32 = 1;
    pub(super) const F_GETFD: i32 = 1;
    pub(super) const F_SETFD: i32 = 2;
    pub(super) const FD_CLOEXEC: i32 = 1;
    pub(super) const POLLIN: i16 = 0x0001;
    pub(super) const POLLOUT: i16 = 0x0004;
    pub(super) const POLLERR: i16 = 0x0008;
    pub(super) const POLLHUP: i16 = 0x0010;
    pub(super) const POLLNVAL: i16 = 0x0020;
    pub(super) const MAX_SUN_PATH_BYTES: usize = 107;
    pub(super) const SOCKADDR_UN_LEN: usize = 110;
    pub(super) const MSG_PEEK: i32 = 0x2;
    pub(super) const MSG_DONTWAIT: i32 = 0x40;
    pub(super) const MSG_NOSIGNAL: i32 = 0x4000;
    pub(super) const EINTR: i32 = 4;
    pub(super) const EAGAIN: i32 = 11;
    pub(super) const EWOULDBLOCK: i32 = 11;
    pub(super) const EINPROGRESS: i32 = 115;
    pub(super) const EALREADY: i32 = 114;
    pub(super) const EISCONN: i32 = 106;

    extern "C" {
        pub(super) fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
        pub(super) fn connect(fd: i32, address: *const u8, length: u32) -> i32;
        pub(super) fn fcntl(fd: i32, command: i32, ...) -> i32;
        pub(super) fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
        pub(super) fn recv(fd: i32, buffer: *mut u8, length: usize, flags: i32) -> isize;
        pub(super) fn send(fd: i32, buffer: *const u8, length: usize, flags: i32) -> isize;
    }

    pub(super) fn suppress_sigpipe(_fd: i32) {}
}

#[cfg(target_os = "macos")]
mod sys {
    use super::PollFd;

    pub(super) const AF_UNIX: i32 = 1;
    pub(super) const SOCK_STREAM: i32 = 1;
    pub(super) const F_GETFD: i32 = 1;
    pub(super) const F_SETFD: i32 = 2;
    pub(super) const FD_CLOEXEC: i32 = 1;
    pub(super) const POLLIN: i16 = 0x0001;
    pub(super) const POLLOUT: i16 = 0x0004;
    pub(super) const POLLERR: i16 = 0x0008;
    pub(super) const POLLHUP: i16 = 0x0010;
    pub(super) const POLLNVAL: i16 = 0x0020;
    pub(super) const MAX_SUN_PATH_BYTES: usize = 103;
    pub(super) const SOCKADDR_UN_LEN: usize = 106;
    pub(super) const MSG_PEEK: i32 = 0x2;
    pub(super) const MSG_DONTWAIT: i32 = 0x80;
    pub(super) const MSG_NOSIGNAL: i32 = 0;
    pub(super) const EINTR: i32 = 4;
    pub(super) const EAGAIN: i32 = 35;
    pub(super) const EWOULDBLOCK: i32 = 35;
    pub(super) const EINPROGRESS: i32 = 36;
    pub(super) const EALREADY: i32 = 37;
    pub(super) const EISCONN: i32 = 56;
    pub(super) const ECONNREFUSED: i32 = 61;

    extern "C" {
        pub(super) fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
        pub(super) fn connect(fd: i32, address: *const u8, length: u32) -> i32;
        pub(super) fn fcntl(fd: i32, command: i32, ...) -> i32;
        pub(super) fn poll(fds: *mut PollFd, nfds: u32, timeout: i32) -> i32;
        pub(super) fn recv(fd: i32, buffer: *mut u8, length: usize, flags: i32) -> isize;
        pub(super) fn send(fd: i32, buffer: *const u8, length: usize, flags: i32) -> isize;
        fn setsockopt(fd: i32, level: i32, name: i32, value: *const u8, length: u32) -> i32;
    }

    pub(super) fn suppress_sigpipe(fd: i32) {
        // Darwin uses SO_NOSIGPIPE instead of MSG_NOSIGNAL.
        let enabled: i32 = 1;
        // SAFETY: enabled is a valid int for SO_NOSIGPIPE; failure is harmless
        // because Rust's runtime ignores SIGPIPE by default.
        unsafe {
            let _ = setsockopt(
                fd,
                0xffff,
                0x1022,
                &enabled as *const i32 as *const u8,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
compile_error!("Unix IPC transport supports Linux and macOS");

fn io_error(kind: io::ErrorKind, message: &str) -> io::Error {
    io::Error::new(kind, message)
}

fn deadline_timeout() -> io::Error {
    io_error(io::ErrorKind::TimedOut, "deadline exceeded")
}

#[cfg(any(target_os = "linux", target_os = "android"))]
const SHORT_SOCKET_BASE: &str = "/tmp";
#[cfg(target_os = "macos")]
const SHORT_SOCKET_BASE: &str = "/private/tmp";

fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and does not touch memory.
    unsafe { geteuid() }
}

extern "C" {
    fn geteuid() -> u32;
}

fn short_socket_root() -> PathBuf {
    Path::new(SHORT_SOCKET_BASE).join(format!("gevh-{}-ipc", current_uid()))
}

fn short_socket_directory(instance_id: &InstanceId) -> PathBuf {
    short_socket_root().join(instance_id.to_string())
}

fn short_endpoint(instance_id: &InstanceId) -> PathBuf {
    short_socket_directory(instance_id).join(SOCKET_FILE)
}

fn is_short_socket_path(path: &Path) -> bool {
    path.starts_with(short_socket_root())
}

fn endpoint_fits(path: &Path) -> bool {
    let Some(path) = path.to_str() else {
        return false;
    };
    !path.is_empty() && path.len() <= sys::MAX_SUN_PATH_BYTES && !path.as_bytes().contains(&0)
}

fn socket_address(endpoint: &str) -> io::Result<([u8; sys::SOCKADDR_UN_LEN], u32)> {
    let bytes = endpoint.as_bytes();
    if bytes.is_empty() || bytes.len() > sys::MAX_SUN_PATH_BYTES || bytes.contains(&0) {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "Unix socket path exceeds the platform address limit",
        ));
    }
    let mut address = [0u8; sys::SOCKADDR_UN_LEN];
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        address[..2].copy_from_slice(&(sys::AF_UNIX as u16).to_ne_bytes());
        address[2..2 + bytes.len()].copy_from_slice(bytes);
    }
    #[cfg(target_os = "macos")]
    {
        address[0] = (2 + bytes.len() + 1) as u8;
        address[1] = sys::AF_UNIX as u8;
        address[2..2 + bytes.len()].copy_from_slice(bytes);
    }
    let length = u32::try_from(2 + bytes.len() + 1)
        .map_err(|_| io_error(io::ErrorKind::InvalidInput, "Unix socket address overflow"))?;
    Ok((address, length))
}

#[cfg(test)]
pub(crate) fn socket_address_for_test(endpoint: &str) -> io::Result<(Vec<u8>, u32)> {
    socket_address(endpoint).map(|(address, length)| (address.to_vec(), length))
}

fn address_diagnostics(address: &[u8], length: u32, path_len: usize) -> String {
    #[cfg(target_os = "macos")]
    {
        format!(
            "path_len={path_len} sockaddr_len={length} sun_len={} sun_family={}",
            address[0], address[1]
        )
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        format!(
            "path_len={path_len} sockaddr_len={length} sun_family={}",
            u16::from_ne_bytes([address[0], address[1]])
        )
    }
}

fn annotate_error(stage: &str, endpoint: &str, detail: &str, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("Unix IPC {stage} endpoint={endpoint} {detail}: {error}"),
    )
}

#[cfg(target_os = "macos")]
fn backlog_refused(code: i32) -> bool {
    code == sys::ECONNREFUSED
}

#[cfg(not(target_os = "macos"))]
fn backlog_refused(_code: i32) -> bool {
    false
}

fn timeout_millis(remaining: Duration) -> i32 {
    let millis = remaining.as_nanos().div_ceil(1_000_000);
    if millis == 0 {
        1
    } else {
        millis.min(i32::MAX as u128) as i32
    }
}

fn poll_socket(fd: i32, events: i16, timeout_ms: i32) -> io::Result<i16> {
    let mut pfd = PollFd {
        fd,
        events,
        revents: 0,
    };
    // SAFETY: pfd points to one valid pollfd entry for the call.
    let result = unsafe { sys::poll(&mut pfd, 1, timeout_ms) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    if result == 0 {
        return Ok(0);
    }
    Ok(pfd.revents)
}

fn wait_socket(fd: i32, events: i16, deadline: Instant) -> io::Result<i16> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(deadline_timeout());
        }
        let remaining = deadline.saturating_duration_since(now);
        match poll_socket(fd, events, timeout_millis(remaining)) {
            Ok(0) => {
                if Instant::now() >= deadline {
                    return Err(deadline_timeout());
                }
            }
            Ok(revents) => return Ok(revents),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

struct UnixLocalStream {
    stream: UnixStream,
    endpoint: String,
    cancelled: AtomicBool,
}

impl UnixLocalStream {
    fn new(stream: UnixStream, endpoint: String) -> io::Result<Self> {
        // Keep the socket nonblocking and apply deadlines with poll() around
        // each read/write. Darwin returns EINVAL from the socket timeout setup
        // path (SO_RCVTIMEO/SO_SNDTIMEO), so socket-level timeouts are
        // deliberately not used here.
        if let Err(error) = stream.set_nonblocking(true) {
            return Err(annotate_error(
                "stream setup",
                &endpoint,
                "nonblocking=true poll-driven deadlines",
                error,
            ));
        }
        sys::suppress_sigpipe(stream.as_raw_fd());
        Ok(Self {
            stream,
            endpoint,
            cancelled: AtomicBool::new(false),
        })
    }

    fn check_active(&self, deadline: Instant) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(io_error(io::ErrorKind::ConnectionAborted, "cancelled"));
        }
        let _ = super::remaining(deadline)?;
        Ok(())
    }

    fn peer_can_receive(&self) -> bool {
        let fd = self.stream.as_raw_fd();
        let empty = [0u8; 0];
        let flags = sys::MSG_DONTWAIT | sys::MSG_NOSIGNAL;
        // SAFETY: a zero-length send reads no memory and emits no protocol bytes.
        let result = unsafe { sys::send(fd, empty.as_ptr(), 0, flags) };
        if result == 0 {
            return true;
        }
        let error = io::Error::last_os_error();
        !matches!(
            error.kind(),
            io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::NotConnected
        )
    }
}

impl LocalStream for UnixLocalStream {
    fn read(&self, buffer: &mut [u8], deadline: Instant) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            self.check_active(deadline)?;
            match (&self.stream).read(buffer) {
                Ok(read) => return Ok(read),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    wait_socket(self.stream.as_raw_fd(), sys::POLLIN, deadline).map_err(
                        |error| {
                            annotate_error(
                                "poll(POLLIN)",
                                &self.endpoint,
                                &format!("len={}", buffer.len()),
                                error,
                            )
                        },
                    )?;
                }
                Err(error) => {
                    return Err(annotate_error(
                        "read",
                        &self.endpoint,
                        &format!("len={}", buffer.len()),
                        error,
                    ))
                }
            }
        }
    }

    fn write(&self, buffer: &[u8], deadline: Instant) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            self.check_active(deadline)?;
            match (&self.stream).write(buffer) {
                Ok(written) => return Ok(written),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    wait_socket(self.stream.as_raw_fd(), sys::POLLOUT, deadline).map_err(
                        |error| {
                            annotate_error(
                                "poll(POLLOUT)",
                                &self.endpoint,
                                &format!("len={}", buffer.len()),
                                error,
                            )
                        },
                    )?;
                }
                Err(error) => {
                    return Err(annotate_error(
                        "write",
                        &self.endpoint,
                        &format!("len={}", buffer.len()),
                        error,
                    ))
                }
            }
        }
    }

    fn peer_status(&self) -> PeerStatus {
        if self.cancelled.load(Ordering::Acquire) {
            return PeerStatus::Closed;
        }
        let fd = self.stream.as_raw_fd();
        let mut byte = 0u8;
        // SAFETY: byte is one writable byte; MSG_PEEK leaves the stream intact.
        let read = unsafe { sys::recv(fd, &mut byte, 1, sys::MSG_PEEK | sys::MSG_DONTWAIT) };
        if read > 0 {
            return PeerStatus::ExtraData;
        }
        if read == 0 {
            // Darwin may report POLLHUP as soon as the peer half-closes its
            // write side. Decide from whether the peer can still receive
            // instead of treating HUP as a full close.
            return if self.peer_can_receive() {
                PeerStatus::Open
            } else {
                PeerStatus::Closed
            };
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => {
                if self.peer_can_receive() {
                    PeerStatus::Open
                } else {
                    PeerStatus::Closed
                }
            }
            io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::NotConnected => PeerStatus::Closed,
            _ => {
                if self.peer_can_receive() {
                    PeerStatus::Open
                } else {
                    PeerStatus::Closed
                }
            }
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

fn create_nonblocking_stream(endpoint: &str, address_info: &str) -> io::Result<UnixStream> {
    // SAFETY: socket has no pointer arguments and returns a new descriptor.
    let fd = unsafe { sys::socket(sys::AF_UNIX, sys::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(annotate_error(
            "socket",
            endpoint,
            address_info,
            io::Error::last_os_error(),
        ));
    }
    // SAFETY: fd is a newly created descriptor owned by this stream.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    // SAFETY: fcntl F_GETFD/F_SETFD take an integer flag.
    let flags = unsafe { sys::fcntl(fd, sys::F_GETFD) };
    if flags < 0 {
        return Err(annotate_error(
            "fcntl(F_GETFD)",
            endpoint,
            address_info,
            io::Error::last_os_error(),
        ));
    }
    // SAFETY: fcntl F_SETFD sets close-on-exec on this descriptor.
    if unsafe { sys::fcntl(fd, sys::F_SETFD, flags | sys::FD_CLOEXEC) } < 0 {
        return Err(annotate_error(
            "fcntl(F_SETFD)",
            endpoint,
            address_info,
            io::Error::last_os_error(),
        ));
    }
    stream
        .set_nonblocking(true)
        .map_err(|error| annotate_error("set_nonblocking(true)", endpoint, address_info, error))?;
    sys::suppress_sigpipe(fd);
    Ok(stream)
}

fn connect_stream(endpoint: &str, deadline: Instant) -> io::Result<UnixStream> {
    let (address, length) = socket_address(endpoint).map_err(|error| {
        annotate_error(
            "socket_address",
            endpoint,
            &format!("path_len={}", endpoint.len()),
            error,
        )
    })?;
    let address_info = address_diagnostics(&address, length, endpoint.len());
    let mut connect_errnos: Vec<i32> = Vec::new();
    loop {
        if Instant::now() >= deadline {
            return Err(annotate_error(
                "connect deadline",
                endpoint,
                &format!("{address_info} connect_errnos={connect_errnos:?}"),
                deadline_timeout(),
            ));
        }
        let stream = create_nonblocking_stream(endpoint, &address_info)?;
        let fd = stream.as_raw_fd();
        // SAFETY: address points to length bytes of initialized sockaddr_un.
        let result = unsafe { sys::connect(fd, address.as_ptr(), length) };
        if result == 0 {
            if Instant::now() >= deadline {
                return Err(annotate_error(
                    "connect completion deadline",
                    endpoint,
                    &format!("{address_info} connect_errnos={connect_errnos:?}"),
                    deadline_timeout(),
                ));
            }
            return Ok(stream);
        }
        let error = io::Error::last_os_error();
        let code = error.raw_os_error().unwrap_or(0);
        connect_errnos.push(code);
        let connect_detail = format!("{address_info} connect_errnos={connect_errnos:?}");
        if code == sys::EINTR {
            continue;
        }
        if code == sys::EINPROGRESS || code == sys::EALREADY {
            let revents = wait_socket(fd, sys::POLLOUT, deadline).map_err(|error| {
                annotate_error("poll(POLLOUT)", endpoint, &connect_detail, error)
            })?;
            if let Some(error) = stream
                .take_error()
                .map_err(|error| annotate_error("take_error", endpoint, &connect_detail, error))?
            {
                let error_code = error.raw_os_error().unwrap_or(0);
                connect_errnos.push(error_code);
                if backlog_refused(error_code) {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(annotate_error(
                            "connect backlog deadline",
                            endpoint,
                            &format!("{address_info} connect_errnos={connect_errnos:?}"),
                            deadline_timeout(),
                        ));
                    }
                    let sleep = deadline
                        .saturating_duration_since(now)
                        .min(BACKLOG_RETRY_SLEEP);
                    if !sleep.is_zero() {
                        thread::sleep(sleep);
                    }
                    continue;
                }
                return Err(annotate_error(
                    "take_error after connect",
                    endpoint,
                    &format!("{address_info} connect_errnos={connect_errnos:?}"),
                    error,
                ));
            }
            if revents & sys::POLLOUT == 0
                || revents & (sys::POLLERR | sys::POLLHUP | sys::POLLNVAL) != 0
            {
                return Err(annotate_error(
                    "connect poll readiness",
                    endpoint,
                    &format!("{connect_detail} revents={revents:#x}"),
                    io_error(
                        io::ErrorKind::ConnectionRefused,
                        "Unix socket connect did not complete",
                    ),
                ));
            }
            if Instant::now() >= deadline {
                return Err(annotate_error(
                    "connect completion deadline",
                    endpoint,
                    &connect_detail,
                    deadline_timeout(),
                ));
            }
            return Ok(stream);
        }
        if code == sys::EAGAIN || code == sys::EWOULDBLOCK || backlog_refused(code) {
            // Linux reports EAGAIN for a non-blocking pathname connect when
            // the listener backlog is full; Darwin reports ECONNREFUSED.
            // Retry on a fresh socket without blocking past the deadline.
            let now = Instant::now();
            if now >= deadline {
                return Err(annotate_error(
                    "connect backlog deadline",
                    endpoint,
                    &connect_detail,
                    deadline_timeout(),
                ));
            }
            let sleep = deadline
                .saturating_duration_since(now)
                .min(BACKLOG_RETRY_SLEEP);
            if !sleep.is_zero() {
                thread::sleep(sleep);
            }
            continue;
        }
        if code == sys::EISCONN {
            if Instant::now() >= deadline {
                return Err(annotate_error(
                    "connect already connected deadline",
                    endpoint,
                    &connect_detail,
                    deadline_timeout(),
                ));
            }
            return Ok(stream);
        }
        return Err(annotate_error("connect", endpoint, &connect_detail, error));
    }
}

fn ensure_short_socket_root() -> io::Result<()> {
    let root = short_socket_root();
    match fs::symlink_metadata(&root) {
        Ok(_) => validate_private_directory(&root),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            match builder.create(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            validate_private_directory(&root)
        }
        Err(error) => Err(error),
    }
}

fn ensure_short_socket_directory(directory: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(directory) {
        Ok(_) => {
            validate_private_directory(directory)?;
            Ok(false)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            match builder.create(directory) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            validate_private_directory(directory)?;
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

pub(crate) struct Acceptor {
    listener: UnixListener,
    endpoint: PathBuf,
    endpoint_text: String,
    short_directory: Option<PathBuf>,
}

pub(crate) struct AcceptorWake {
    endpoint: PathBuf,
}

pub(crate) fn bind(endpoint: &str, _max_instances: usize) -> io::Result<(Acceptor, AcceptorWake)> {
    let path = PathBuf::from(endpoint);
    if path.file_name().and_then(|name| name.to_str()) != Some(SOCKET_FILE) {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "unexpected Unix socket endpoint name",
        ));
    }
    let _ = socket_address(endpoint)?;
    let parent = path.parent().ok_or_else(|| {
        io_error(
            io::ErrorKind::InvalidInput,
            "Unix socket endpoint has no parent directory",
        )
    })?;
    let mut created_short_directory = false;
    let short_directory = if is_short_socket_path(&path) {
        ensure_short_socket_root()?;
        created_short_directory = ensure_short_socket_directory(parent)?;
        Some(parent.to_path_buf())
    } else {
        validate_private_directory(parent)?;
        None
    };
    let cleanup_created = |path: &Path, parent: Option<&Path>| {
        let _ = fs::remove_file(path);
        if created_short_directory {
            if let Some(parent) = parent {
                let _ = fs::remove_dir(parent);
            }
        }
    };
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            if created_short_directory {
                let _ = fs::remove_dir(parent);
            }
            return Err(error);
        }
    };
    if let Err(error) = fs::set_permissions(&path, Permissions::from_mode(0o600)) {
        cleanup_created(&path, short_directory.as_deref());
        return Err(error);
    }
    if let Err(error) = validate_socket_path(&path) {
        cleanup_created(&path, short_directory.as_deref());
        return Err(error);
    }
    if let Err(error) = listener.set_nonblocking(true) {
        cleanup_created(&path, short_directory.as_deref());
        return Err(error);
    }
    Ok((
        Acceptor {
            listener,
            endpoint: path.clone(),
            endpoint_text: endpoint.to_owned(),
            short_directory,
        },
        AcceptorWake { endpoint: path },
    ))
}

impl Acceptor {
    pub(crate) fn accept(&mut self, stop: &AtomicBool) -> io::Result<Option<Arc<dyn LocalStream>>> {
        loop {
            if stop.load(Ordering::Acquire) {
                return Ok(None);
            }
            match self.listener.accept() {
                Ok((stream, _address)) => {
                    if stop.load(Ordering::Acquire) {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        return Ok(None);
                    }
                    return Ok(Some(Arc::new(UnixLocalStream::new(
                        stream,
                        self.endpoint_text.clone(),
                    )?) as Arc<dyn LocalStream>));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    match poll_socket(
                        self.listener.as_raw_fd(),
                        sys::POLLIN,
                        ACCEPT_POLL_TIMEOUT.as_millis().min(i32::MAX as u128) as i32,
                    ) {
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl AcceptorWake {
    pub(crate) fn wake(&self) {
        if let Some(endpoint) = self.endpoint.to_str() {
            let deadline = Instant::now() + WAKE_CONNECT_TIMEOUT;
            let _ = connect(endpoint, deadline);
        }
    }
}

impl Drop for Acceptor {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.endpoint);
        if let Some(directory) = &self.short_directory {
            let _ = fs::remove_dir(directory);
        }
    }
}

pub(crate) fn connect(endpoint: &str, deadline: Instant) -> io::Result<Arc<dyn LocalStream>> {
    let stream = connect_stream(endpoint, deadline)?;
    Ok(Arc::new(UnixLocalStream::new(stream, endpoint.to_owned())?) as Arc<dyn LocalStream>)
}

pub(crate) fn endpoint_for(directory: &Path, instance_id: &InstanceId) -> io::Result<String> {
    let directory = std::path::absolute(directory)?;
    let candidate = directory.join(SOCKET_FILE);
    let endpoint = if endpoint_fits(&candidate) {
        candidate
    } else {
        short_endpoint(instance_id)
    };
    if !endpoint_fits(&endpoint) {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "Unix socket path exceeds the platform address limit",
        ));
    }
    endpoint
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| io_error(io::ErrorKind::InvalidInput, "socket path is not UTF-8"))
}

fn check_not_link(metadata: &Metadata, path: &Path) -> io::Result<()> {
    if metadata.file_type().is_symlink() {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            &format!("{} is a symbolic link", path.display()),
        ));
    }
    Ok(())
}

pub(crate) fn validate_runtime_root(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_not_link(&metadata, path)?;
    if !metadata.is_dir() {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "runtime root is not a directory",
        ));
    }
    if metadata.uid() != current_uid() {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "runtime root is not owned by the current user",
        ));
    }
    if metadata.mode() & 0o002 != 0 {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "runtime root is world-writable",
        ));
    }
    Ok(())
}

pub(crate) fn validate_private_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_not_link(&metadata, path)?;
    if !metadata.is_dir() {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "instance directory is not a directory",
        ));
    }
    if metadata.uid() != current_uid() {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "instance directory is not owned by the current user",
        ));
    }
    if metadata.mode() & 0o777 != 0o700 {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "instance directory permissions are not 0700",
        ));
    }
    Ok(())
}

pub(crate) fn validate_owned_regular_file(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_not_link(&metadata, path)?;
    if !metadata.is_file() {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    if metadata.uid() != current_uid() {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "file is not owned by the current user",
        ));
    }
    Ok(())
}

pub(crate) fn validate_private_file(
    path: &Path,
    _file: &File,
    metadata: &Metadata,
) -> io::Result<()> {
    check_not_link(metadata, path)?;
    if !metadata.is_file() {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "descriptor is not a regular file",
        ));
    }
    if metadata.uid() != current_uid() {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "descriptor is not owned by the current user",
        ));
    }
    if metadata.mode() & 0o777 != 0o600 {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "descriptor permissions are not 0600",
        ));
    }
    Ok(())
}

fn validate_socket_parent(path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io_error(
            io::ErrorKind::InvalidInput,
            "endpoint has no parent directory",
        )
    })?;
    validate_private_directory(parent)?;
    if is_short_socket_path(path) {
        validate_private_directory(&short_socket_root())?;
    }
    Ok(())
}

pub(crate) fn validate_socket_path(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_not_link(&metadata, path)?;
    if !metadata.file_type().is_socket() {
        return Err(io_error(
            io::ErrorKind::InvalidInput,
            "endpoint is not a Unix socket",
        ));
    }
    if metadata.uid() != current_uid() {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "socket is not owned by the current user",
        ));
    }
    if metadata.mode() & 0o777 != 0o600 {
        return Err(io_error(
            io::ErrorKind::PermissionDenied,
            "socket permissions are not 0600",
        ));
    }
    validate_socket_parent(path)?;
    Ok(())
}
