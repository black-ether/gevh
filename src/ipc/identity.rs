//! Opaque per-process instance identity and qualified external terminal IDs.
//!
//! `ShellId` stays the workspace-local terminal authority. External callers
//! address a terminal by the pair `(instance_id, ShellId)`, so terminals from
//! simultaneous or restarted processes can never alias.

use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::ShellId;

pub const INSTANCE_ID_LEN: usize = 32;
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);

/// Unique opaque identity for one server lifetime.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstanceId(String);

impl InstanceId {
    pub fn generate() -> Self {
        use std::hash::{BuildHasher, Hasher};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let counter = NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let random = |label: &[u8]| {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write(label);
            hasher.write_u64(nanos as u64);
            hasher.write_u64((nanos >> 64) as u64);
            hasher.write_u32(pid);
            hasher.write_u64(counter);
            hasher.finish()
        };

        let mut hasher = Sha256::new();
        hasher.update(b"gevh-terminal-instance-v1");
        hasher.update(pid.to_be_bytes());
        hasher.update(counter.to_be_bytes());
        hasher.update(nanos.to_be_bytes());
        hasher.update(random(b"a").to_be_bytes());
        hasher.update(random(b"b").to_be_bytes());
        let digest = hasher.finalize();
        let mut text = String::with_capacity(INSTANCE_ID_LEN);
        for byte in &digest[..INSTANCE_ID_LEN / 2] {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
        }
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn parse(text: &str) -> Option<Self> {
        (text.len() == INSTANCE_ID_LEN
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
        .then(|| Self(text.to_owned()))
    }
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for InstanceId {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or("invalid instance identifier")
    }
}

impl serde::Serialize for InstanceId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for InstanceId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("invalid instance identifier"))
    }
}

/// Authoritative external terminal identity: instance lifetime plus `ShellId`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QualifiedTerminalId {
    instance_id: InstanceId,
    shell_id: ShellId,
}

impl QualifiedTerminalId {
    pub fn new(instance_id: InstanceId, shell_id: ShellId) -> Self {
        Self {
            instance_id,
            shell_id,
        }
    }

    pub fn instance_id(&self) -> &InstanceId {
        &self.instance_id
    }

    pub fn shell_id(&self) -> ShellId {
        self.shell_id
    }

    pub fn parse_expected(text: &str, expected: &InstanceId) -> Result<Self, QualifiedIdError> {
        let parsed = Self::parse(text)?;
        if &parsed.instance_id != expected {
            return Err(QualifiedIdError::InstanceMismatch);
        }
        Ok(parsed)
    }

    pub fn parse(text: &str) -> Result<Self, QualifiedIdError> {
        let (instance, shell) = text.split_once(':').ok_or(QualifiedIdError::Malformed)?;
        if shell.contains(':') {
            return Err(QualifiedIdError::Malformed);
        }
        let instance_id = InstanceId::parse(instance).ok_or(QualifiedIdError::Malformed)?;
        let shell_id = ShellId::parse_decimal(shell).ok_or(QualifiedIdError::Malformed)?;
        Ok(Self {
            instance_id,
            shell_id,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualifiedIdError {
    Malformed,
    InstanceMismatch,
}

impl fmt::Display for QualifiedIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("malformed qualified terminal identifier"),
            Self::InstanceMismatch => {
                f.write_str("terminal identifier belongs to another instance")
            }
        }
    }
}

impl std::error::Error for QualifiedIdError {}

/// Minimum accepted abbreviation of an [`InstanceId`] in a qualified
/// terminal reference. Full canonical identifiers remain accepted unchanged.
pub const MIN_INSTANCE_PREFIX_LEN: usize = 8;

/// A qualified terminal identifier as typed by a caller: either the full
/// canonical `(instance_id, shell_id)` pair or a unique instance-id prefix.
/// Resolution happens only against verified live discovery; this type never
/// replaces the canonical [`QualifiedTerminalId`] on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalReference {
    instance_prefix: String,
    shell_id: ShellId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalReferenceError {
    /// Not `<hex-prefix>:<canonical-shell-id>`.
    Malformed,
    /// The instance prefix is shorter than eight hex characters or longer than
    /// a full instance id.
    InvalidPrefixLength,
}

impl fmt::Display for TerminalReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("malformed qualified terminal identifier"),
            Self::InvalidPrefixLength => {
                write!(
                    f,
                    "instance id prefix must be between {MIN_INSTANCE_PREFIX_LEN} and {INSTANCE_ID_LEN} hex characters"
                )
            }
        }
    }
}

impl std::error::Error for TerminalReferenceError {}

impl TerminalReference {
    pub fn parse(text: &str) -> Result<Self, TerminalReferenceError> {
        let (instance, shell) = text
            .split_once(':')
            .ok_or(TerminalReferenceError::Malformed)?;
        if shell.contains(':') {
            return Err(TerminalReferenceError::Malformed);
        }
        if !(MIN_INSTANCE_PREFIX_LEN..=INSTANCE_ID_LEN).contains(&instance.len()) {
            return Err(TerminalReferenceError::InvalidPrefixLength);
        }
        if !instance
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(TerminalReferenceError::Malformed);
        }
        let shell_id = ShellId::parse_decimal(shell).ok_or(TerminalReferenceError::Malformed)?;
        Ok(Self {
            instance_prefix: instance.to_owned(),
            shell_id,
        })
    }

    pub fn instance_prefix(&self) -> &str {
        &self.instance_prefix
    }

    pub fn shell_id(&self) -> ShellId {
        self.shell_id
    }

    /// Whether this reference already carries the complete canonical instance
    /// id rather than an abbreviation.
    pub fn is_full_instance_id(&self) -> bool {
        self.instance_prefix.len() == INSTANCE_ID_LEN
    }

    pub fn resolve(&self, instance_id: &InstanceId) -> QualifiedTerminalId {
        QualifiedTerminalId::new(instance_id.clone(), self.shell_id)
    }
}

impl fmt::Display for TerminalReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.instance_prefix, self.shell_id)
    }
}

impl FromStr for TerminalReference {
    type Err = TerminalReferenceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for QualifiedTerminalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.instance_id, self.shell_id)
    }
}

impl FromStr for QualifiedTerminalId {
    type Err = QualifiedIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl serde::Serialize for QualifiedTerminalId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> serde::Deserialize<'de> for QualifiedTerminalId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}
