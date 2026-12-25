//! Unix domain socket transport implementation.

use std::fs::{self, File, Metadata, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{LocalStream, PeerStatus};
use crate::ipc::identity::InstanceId;

const SOCKET_FILE: &str = "terminal.sock";

fn io_error(kind: io::ErrorKind, message: &str) -> io::Error {
    io::Error::new(kind, message)
}

fn deadline_timeout() -> io::Error {
    io_error(io::ErrorKind::TimedOut, "deadline exceeded")
}

struct UnixLocalStream {
    stream: UnixStream,
    cancelled: AtomicBool,
}

impl UnixLocalStream {
    fn new(stream: UnixStream) -> io::Result<Self> {
        // Bounds are applied per operation from the caller's absolute deadline.
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok(Self {
            stream,
            cancelled: AtomicBool::new(false),
        })
    }

    fn timeout_for(&self, deadline: Instant) -> io::Result<Duration> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(io_error(io::ErrorKind::ConnectionAborted, "cancelled"));
        }
        let remaining = super::remaining(deadline)?;
        Ok(remaining.max(Duration::from_micros(1)))
    }
}

impl LocalStream for UnixLocalStream {
    fn read(&self, buffer: &mut [u8], deadline: Instant) -> io::Result<usize> {
        let timeout = self.timeout_for(deadline)?;
        self.stream.set_read_timeout(Some(timeout))?;
        match (&self.stream).read(buffer) {
            Ok(read) => Ok(read),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Err(deadline_timeout())
            }
            Err(error) => Err(error),
        }
    }

    fn write(&self, buffer: &[u8], deadline: Instant) -> io::Result<usize> {
        let timeout = self.timeout_for(deadline)?;
        self.stream.set_write_timeout(Some(timeout))?;
        match (&self.stream).write(buffer) {
            Ok(written) => Ok(written),
            Err(error) => Err(error),
        }
    }

    fn peer_status(&self) -> PeerStatus {
        if self.cancelled.load(Ordering::Acquire) {
            return PeerStatus::Closed;
        }
        let _ = self.stream.set_read_timeout(None);
        if self.stream.set_nonblocking(true).is_err() {
            return PeerStatus::Open;
        }
        let mut byte = [0u8; 1];
        let status = match (&self.stream).read(&mut byte) {
            Ok(0) => PeerStatus::Closed,
            Ok(_) => PeerStatus::ExtraData,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                PeerStatus::Open
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::UnexpectedEof
                ) =>
            {
                PeerStatus::Closed
            }
            Err(_) => PeerStatus::Open,
        };
        let _ = self.stream.set_nonblocking(false);
        status
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

pub(crate) struct Acceptor {
    listener: UnixListener,
    endpoint: PathBuf,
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
    let listener = UnixListener::bind(&path)?;
    if let Err(error) = fs::set_permissions(&path, Permissions::from_mode(0o600)) {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    if let Err(error) = super::validate_socket_path(&path) {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok((
        Acceptor {
            listener,
            endpoint: path.clone(),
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
                    return Ok(Some(
                        Arc::new(UnixLocalStream::new(stream)?) as Arc<dyn LocalStream>
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl AcceptorWake {
    pub(crate) fn wake(&self) {
        let _ = UnixStream::connect(&self.endpoint);
    }
}

impl Drop for Acceptor {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.endpoint);
    }
}

pub(crate) fn connect(endpoint: &str, _deadline: Instant) -> io::Result<Arc<dyn LocalStream>> {
    let stream = UnixStream::connect(endpoint)?;
    Ok(Arc::new(UnixLocalStream::new(stream)?) as Arc<dyn LocalStream>)
}

pub(crate) fn endpoint_for(directory: &Path, _instance_id: &InstanceId) -> io::Result<String> {
    let directory = std::path::absolute(directory)?;
    let endpoint = directory.join(SOCKET_FILE);
    endpoint
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| io_error(io::ErrorKind::InvalidInput, "socket path is not UTF-8"))
}

fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and does not touch memory.
    unsafe { geteuid() }
}

extern "C" {
    fn geteuid() -> u32;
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
    Ok(())
}
