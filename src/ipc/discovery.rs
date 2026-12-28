//! Per-instance runtime descriptors and bounded live-instance discovery.

#[cfg(not(windows))]
use std::fs::OpenOptions;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::identity::InstanceId;
use super::protocol::{
    self, FrameError, MAX_DESCRIPTOR_BYTES, MAX_DISCOVERY_ENTRIES, MAX_PROBE_RESPONSE_BYTES,
    MAX_REQUEST_FRAME_BYTES, PROTOCOL_VERSION,
};
use super::transport;
use crate::app_data;
use crate::pty::recording::{file_stamp, plain_path_stamp};
use crate::temp::{self, RuntimeDir};

pub const DESCRIPTOR_FORMAT: &str = "gevh-terminal-ipc-descriptor-v1";
const DESCRIPTOR_FILE: &str = "descriptor.json";
const DESCRIPTOR_TEMP_FILE: &str = "descriptor.tmp";
const SOCKET_FILE: &str = "terminal.sock";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceDescriptor {
    pub format: String,
    pub protocol_version: u16,
    pub instance_id: InstanceId,
    pub pid: u32,
    pub endpoint: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub headless: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredInstance {
    directory: PathBuf,
    descriptor: InstanceDescriptor,
}

impl DiscoveredInstance {
    pub(crate) fn new(directory: PathBuf, descriptor: InstanceDescriptor) -> Self {
        Self {
            directory,
            descriptor,
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn descriptor(&self) -> &InstanceDescriptor {
        &self.descriptor
    }

    pub fn instance_id(&self) -> &InstanceId {
        &self.descriptor.instance_id
    }

    pub fn endpoint(&self) -> &str {
        &self.descriptor.endpoint
    }

    pub fn is_headless(&self) -> bool {
        self.descriptor.headless
    }

    pub(crate) fn validate(&self) -> io::Result<()> {
        let current = read_instance_descriptor(&self.directory)?;
        if current != self.descriptor {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "instance descriptor changed after discovery",
            ));
        }
        Ok(())
    }
}

/// Why discovery ended before every runtime artifact candidate was verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryIncomplete {
    /// The shared aggregate discovery deadline expired. `unchecked` counts
    /// candidate artifacts whose probe did not complete (including the one
    /// that consumed the remaining budget).
    Deadline { unchecked: usize },
    /// Candidate endpoints could not be verified because a transport operation
    /// failed (connection reset/closed or endpoint temporarily unavailable).
    /// These are never counted as stale or missing.
    Unavailable { count: usize },
}

impl std::fmt::Display for DiscoveryIncomplete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Deadline { unchecked } => write!(
                f,
                "discovery deadline exceeded with {unchecked} endpoint(s) unchecked"
            ),
            Self::Unavailable { count } => write!(
                f,
                "transport unavailable while probing {count} candidate endpoint(s)"
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiscoveryOutcome {
    pub live: Vec<DiscoveredInstance>,
    pub stale: usize,
    pub skipped: usize,
    /// Candidate endpoints whose transport failed without confirming absence.
    pub unavailable: usize,
    /// Present when discovery stopped before verifying every candidate while
    /// retaining any instances verified before the deadline.
    pub incomplete: Option<DiscoveryIncomplete>,
}

#[derive(Debug)]
pub enum DiscoveryError {
    Io(io::Error),
    InvalidRuntimeRoot(String),
    TooManyEntries { max: usize },
    Deadline,
}

impl std::fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::InvalidRuntimeRoot(message) => f.write_str(message),
            Self::TooManyEntries { max } => {
                write!(f, "runtime directory contains more than {max} entries")
            }
            Self::Deadline => f.write_str("discovery deadline exceeded"),
        }
    }
}

impl std::error::Error for DiscoveryError {}

impl From<io::Error> for DiscoveryError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn marker_path(directory: &Path) -> PathBuf {
    directory.join(temp::ARTIFACT_MARKER)
}

fn lock_path(directory: &Path) -> PathBuf {
    directory.join(temp::ARTIFACT_LOCK)
}

fn descriptor_path(directory: &Path) -> PathBuf {
    directory.join(DESCRIPTOR_FILE)
}

fn validate_artifact_directory(directory: &Path) -> io::Result<()> {
    transport::validate_private_directory(directory)?;
    let marker = marker_path(directory);
    transport::validate_owned_regular_file(&marker)?;
    let marker_file = File::open(&marker)?;
    let marker_metadata = marker_file.metadata()?;
    if marker_metadata.len() == 0 || marker_metadata.len() > 1024 {
        return Err(invalid_data("runtime artifact marker size is invalid"));
    }
    let mut marker_bytes = Vec::new();
    marker_bytes
        .try_reserve_exact(marker_metadata.len() as usize)
        .map_err(|_| io::Error::other("cannot reserve marker buffer"))?;
    marker_file.take(1025).read_to_end(&mut marker_bytes)?;
    let contents = String::from_utf8(marker_bytes)
        .map_err(|_| invalid_data("runtime artifact marker is not UTF-8"))?;
    if contents != temp::artifact_marker_contents(app_data::TMP_RUNTIME) {
        return Err(invalid_data("runtime artifact marker does not match"));
    }
    transport::validate_owned_regular_file(&lock_path(directory))?;
    Ok(())
}

pub(crate) fn read_instance_descriptor(directory: &Path) -> io::Result<InstanceDescriptor> {
    validate_artifact_directory(directory)?;
    let path = descriptor_path(directory);
    let pre_stamp = plain_path_stamp(&path)?;
    let file = File::open(&path)?;
    let metadata = file.metadata()?;
    if metadata.len() == 0 || metadata.len() > MAX_DESCRIPTOR_BYTES as u64 {
        return Err(invalid_data("descriptor size is outside bounds"));
    }
    transport::validate_private_file(&path, &file, &metadata)?;
    let handle_stamp = file_stamp(&file)?;
    if handle_stamp.identity != pre_stamp.identity {
        return Err(invalid_data("descriptor was replaced while opening"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(metadata.len() as usize)
        .map_err(|_| io::Error::other("cannot reserve descriptor buffer"))?;
    file.take(MAX_DESCRIPTOR_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > MAX_DESCRIPTOR_BYTES {
        return Err(invalid_data("descriptor size is outside bounds"));
    }
    let descriptor: InstanceDescriptor =
        serde_json::from_slice(&bytes).map_err(|error| invalid_data(error.to_string()))?;
    if descriptor.format != DESCRIPTOR_FORMAT {
        return Err(invalid_data("descriptor format is unsupported"));
    }
    if descriptor.protocol_version != PROTOCOL_VERSION {
        return Err(invalid_data("descriptor protocol version is unsupported"));
    }
    if descriptor.pid == 0 {
        return Err(invalid_data("descriptor process id is invalid"));
    }
    let expected = transport::endpoint_for(directory, &descriptor.instance_id)?;
    if descriptor.endpoint != expected {
        return Err(invalid_data(
            "descriptor endpoint does not match its runtime directory",
        ));
    }
    Ok(descriptor)
}

pub(crate) fn write_instance_descriptor(
    directory: &Path,
    descriptor: &InstanceDescriptor,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(descriptor)
        .map_err(|error| io::Error::other(format!("cannot serialize descriptor: {error}")))?;
    if bytes.is_empty() || bytes.len() > MAX_DESCRIPTOR_BYTES {
        return Err(invalid_data("serialized descriptor exceeds its size bound"));
    }
    let temporary = directory.join(DESCRIPTOR_TEMP_FILE);
    let final_path = descriptor_path(directory);
    let result = (|| {
        #[cfg(windows)]
        let mut file = crate::ipc::create_owned_file_new(&temporary, false, true)?;
        #[cfg(not(windows))]
        let mut file = {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let file = options.open(&temporary)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            file
        };
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &final_path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub(crate) fn allocate_instance_directory(root: &Path) -> io::Result<RuntimeDir> {
    RuntimeDir::try_new_in(root, "ipc")
}

pub(crate) fn build_descriptor(
    directory: &Path,
    instance_id: InstanceId,
) -> io::Result<InstanceDescriptor> {
    build_descriptor_with_headless(directory, instance_id, false)
}

pub(crate) fn build_descriptor_with_headless(
    directory: &Path,
    instance_id: InstanceId,
    headless: bool,
) -> io::Result<InstanceDescriptor> {
    let endpoint = transport::endpoint_for(directory, &instance_id)?;
    Ok(InstanceDescriptor {
        format: DESCRIPTOR_FORMAT.to_owned(),
        protocol_version: PROTOCOL_VERSION,
        instance_id,
        pid: std::process::id(),
        endpoint,
        headless,
    })
}

pub(crate) fn validate_descriptor_socket(descriptor: &InstanceDescriptor) -> io::Result<()> {
    #[cfg(unix)]
    {
        if !descriptor.endpoint.ends_with(SOCKET_FILE) {
            return Err(invalid_data("unexpected Unix endpoint"));
        }
        transport::validate_socket_path(Path::new(&descriptor.endpoint))?;
    }
    #[cfg(windows)]
    {
        let _ = (descriptor, SOCKET_FILE);
    }
    Ok(())
}

pub fn discover_instances(probe_timeout: Duration) -> Result<DiscoveryOutcome, DiscoveryError> {
    let root = std::path::absolute(crate::temp::runtime_root())?;
    discover_instances_in(&root, probe_timeout)
}

fn ensure_before(deadline: Instant) -> Result<(), DiscoveryError> {
    if Instant::now() >= deadline {
        Err(DiscoveryError::Deadline)
    } else {
        Ok(())
    }
}

enum ProbeOutcome {
    Live,
    Stale,
    Unavailable,
}

fn endpoint_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

fn probe_descriptor(
    descriptor: &InstanceDescriptor,
    deadline: Instant,
) -> Result<ProbeOutcome, DiscoveryError> {
    ensure_before(deadline)?;
    let stream = match transport::connect(&descriptor.endpoint, deadline) {
        Ok(stream) => stream,
        Err(error) => {
            if Instant::now() >= deadline
                || matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                )
            {
                return Err(DiscoveryError::Deadline);
            }
            let missing = endpoint_missing(&error);
            if !missing {
                #[cfg(test)]
                eprintln!(
                    "IPC discovery probe connect failed for {}: {error:?}",
                    descriptor.endpoint
                );
            }
            return Ok(if missing {
                ProbeOutcome::Stale
            } else {
                ProbeOutcome::Unavailable
            });
        }
    };
    let request = protocol::WireRequest::discovery_probe(&descriptor.instance_id);
    let body = match protocol::encode_request(&request) {
        Ok(body) => body,
        Err(_) => {
            stream.cancel();
            return Ok(ProbeOutcome::Stale);
        }
    };
    if let Err(error) =
        protocol::write_frame(stream.as_ref(), &body, MAX_REQUEST_FRAME_BYTES, deadline)
    {
        stream.cancel();
        if Instant::now() >= deadline || matches!(error, FrameError::Deadline) {
            return Err(DiscoveryError::Deadline);
        }
        if matches!(error, FrameError::Io(ref io_error) if matches!(io_error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))
        {
            return Err(DiscoveryError::Deadline);
        }
        if !matches!(error, FrameError::TooLarge { .. } | FrameError::Empty) {
            #[cfg(test)]
            eprintln!(
                "IPC discovery probe write failed for {}: {error:?}",
                descriptor.endpoint
            );
        }
        return Ok(match error {
            FrameError::TooLarge { .. } | FrameError::Empty => ProbeOutcome::Stale,
            _ => ProbeOutcome::Unavailable,
        });
    }
    let body = match protocol::read_frame(stream.as_ref(), MAX_PROBE_RESPONSE_BYTES, deadline) {
        Ok(body) => body,
        Err(error) => {
            stream.cancel();
            if Instant::now() >= deadline || matches!(error, FrameError::Deadline) {
                return Err(DiscoveryError::Deadline);
            }
            if matches!(error, FrameError::Io(ref io_error) if matches!(io_error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))
            {
                return Err(DiscoveryError::Deadline);
            }
            if !matches!(error, FrameError::TooLarge { .. } | FrameError::Empty) {
                #[cfg(test)]
                eprintln!(
                    "IPC discovery probe read failed for {}: {error:?}",
                    descriptor.endpoint
                );
            }
            return Ok(match error {
                FrameError::TooLarge { .. } | FrameError::Empty => ProbeOutcome::Stale,
                _ => ProbeOutcome::Unavailable,
            });
        }
    };
    stream.cancel();
    let compatible = protocol::validate_probe_response(&body, &descriptor.instance_id).is_ok();
    ensure_before(deadline)?;
    Ok(if compatible {
        ProbeOutcome::Live
    } else {
        ProbeOutcome::Stale
    })
}

pub fn discover_instances_in(
    root: &Path,
    probe_timeout: Duration,
) -> Result<DiscoveryOutcome, DiscoveryError> {
    let root = std::path::absolute(root)?;
    if probe_timeout.is_zero() {
        return Err(DiscoveryError::Deadline);
    }
    let deadline = Instant::now()
        .checked_add(probe_timeout)
        .ok_or(DiscoveryError::Deadline)?;
    match transport::validate_runtime_root(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(DiscoveryOutcome {
                live: Vec::new(),
                stale: 0,
                skipped: 0,
                unavailable: 0,
                incomplete: None,
            })
        }
        Err(error) => {
            return Err(DiscoveryError::InvalidRuntimeRoot(format!(
                "invalid runtime root {}: {error}",
                root.display()
            )))
        }
    }
    ensure_before(deadline)?;
    let mut paths = Vec::new();
    for entry in fs::read_dir(&root)? {
        if Instant::now() >= deadline {
            return Ok(incomplete_outcome(
                DiscoveryOutcome {
                    live: Vec::new(),
                    stale: 0,
                    skipped: 0,
                    unavailable: 0,
                    incomplete: None,
                },
                paths.len(),
            ));
        }
        let entry = entry?;
        paths.push(entry.path());
        if paths.len() > MAX_DISCOVERY_ENTRIES {
            return Err(DiscoveryError::TooManyEntries {
                max: MAX_DISCOVERY_ENTRIES,
            });
        }
    }
    if Instant::now() >= deadline {
        return Ok(incomplete_outcome(
            DiscoveryOutcome {
                live: Vec::new(),
                stale: 0,
                skipped: 0,
                unavailable: 0,
                incomplete: None,
            },
            paths.len(),
        ));
    }
    paths.sort();
    let total = paths.len();
    let mut outcome = DiscoveryOutcome {
        live: Vec::new(),
        stale: 0,
        skipped: 0,
        unavailable: 0,
        incomplete: None,
    };
    for (index, path) in paths.into_iter().enumerate() {
        let remaining = total - index;
        if Instant::now() >= deadline {
            return Ok(incomplete_outcome(outcome, remaining));
        }
        let descriptor = match read_instance_descriptor(&path) {
            Ok(descriptor) => descriptor,
            Err(_) => {
                if Instant::now() >= deadline {
                    return Ok(incomplete_outcome(outcome, remaining));
                }
                outcome.skipped += 1;
                continue;
            }
        };
        if Instant::now() >= deadline {
            return Ok(incomplete_outcome(outcome, remaining));
        }
        if validate_descriptor_socket(&descriptor).is_err() {
            if Instant::now() >= deadline {
                return Ok(incomplete_outcome(outcome, remaining));
            }
            outcome.stale += 1;
            continue;
        }
        if Instant::now() >= deadline {
            return Ok(incomplete_outcome(outcome, remaining));
        }
        match probe_descriptor(&descriptor, deadline) {
            Ok(ProbeOutcome::Live) => {
                outcome.live.push(DiscoveredInstance {
                    directory: path,
                    descriptor,
                });
            }
            Ok(ProbeOutcome::Stale) => {
                if Instant::now() >= deadline {
                    return Ok(incomplete_outcome(outcome, remaining));
                }
                outcome.stale += 1;
            }
            Ok(ProbeOutcome::Unavailable) => {
                if Instant::now() >= deadline {
                    outcome.unavailable += 1;
                    return Ok(incomplete_outcome(outcome, remaining));
                }
                outcome.unavailable += 1;
            }
            Err(DiscoveryError::Deadline) => {
                return Ok(incomplete_outcome(outcome, remaining));
            }
            Err(error) => return Err(error),
        }
    }
    if outcome.unavailable > 0 {
        outcome.incomplete = Some(DiscoveryIncomplete::Unavailable {
            count: outcome.unavailable,
        });
    }
    Ok(outcome)
}

fn incomplete_outcome(mut outcome: DiscoveryOutcome, unchecked: usize) -> DiscoveryOutcome {
    outcome.incomplete = Some(DiscoveryIncomplete::Deadline { unchecked });
    outcome
}
