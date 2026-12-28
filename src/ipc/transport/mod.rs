//! Narrow local-only stream transport boundary.
//!
//! Unix uses `std::os::unix::net` domain sockets and Windows uses named pipes
//! through the existing `windows-sys` dependency. The server, client, framing
//! and tests share only the bounded stream/acceptor surface below.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::identity::InstanceId;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(all(test, unix))]
pub(crate) use platform::socket_address_for_test as test_socket_address;
#[cfg(windows)]
use windows as platform;
#[cfg(not(any(unix, windows)))]
compile_error!("local IPC transport requires Unix domain sockets or Windows named pipes");

pub(super) use platform::{Acceptor, AcceptorWake};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeerStatus {
    /// The peer can still receive a response (including read-side half-close).
    Open,
    /// The peer connection is fully closed/reset and cannot receive a response.
    Closed,
    /// Unexpected trailing data is available after the complete request frame.
    ExtraData,
}

/// Supports one reader and one writer at the same time, plus cancellation
/// from either side. A direction has a single owner during a transfer.
pub(crate) trait LocalStream: Send + Sync {
    fn read(&self, buffer: &mut [u8], deadline: Instant) -> io::Result<usize>;
    fn write(&self, buffer: &[u8], deadline: Instant) -> io::Result<usize>;
    fn peer_status(&self) -> PeerStatus;
    fn cancel(&self);
}

pub(super) fn bind(endpoint: &str, max_instances: usize) -> io::Result<(Acceptor, AcceptorWake)> {
    platform::bind(endpoint, max_instances)
}

pub(super) fn connect(endpoint: &str, deadline: Instant) -> io::Result<Arc<dyn LocalStream>> {
    platform::connect(endpoint, deadline)
}

pub(super) fn endpoint_for(directory: &Path, instance_id: &InstanceId) -> io::Result<String> {
    platform::endpoint_for(directory, instance_id)
}

pub(super) fn validate_runtime_root(path: &Path) -> io::Result<()> {
    platform::validate_runtime_root(path)
}

pub(super) fn validate_private_directory(path: &Path) -> io::Result<()> {
    platform::validate_private_directory(path)
}

pub(super) fn validate_owned_regular_file(path: &Path) -> io::Result<()> {
    platform::validate_owned_regular_file(path)
}

pub(super) fn validate_private_file(
    path: &Path,
    file: &std::fs::File,
    metadata: &std::fs::Metadata,
) -> io::Result<()> {
    platform::validate_private_file(path, file, metadata)
}

#[cfg(windows)]
pub(crate) use platform::{
    create_owned_directory, create_owned_directory_all, create_owned_file_new,
};

#[cfg(unix)]
pub(super) fn validate_socket_path(path: &Path) -> io::Result<()> {
    platform::validate_socket_path(path)
}

#[allow(dead_code)]
pub(super) fn remaining(deadline: Instant) -> io::Result<Duration> {
    let now = Instant::now();
    if now >= deadline {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "deadline exceeded"));
    }
    Ok(deadline.saturating_duration_since(now))
}
