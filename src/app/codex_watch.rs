//! Bounded, throttled discovery of Codex rollout recordings.
//!
//! The scan only enumerates the date-based `sessions/YYYY/MM/DD` hierarchy,
//! never opens recording contents and never follows filesystem links. The
//! first successful scan baselines existing rollout sizes without importing
//! them; later scans report newly created files and files that grew (resumed
//! sessions). Empty files, compressed `.jsonl.zst` files and unrelated names
//! are ignored.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Minimum interval between discovery passes. A pass enumerates the date
/// hierarchy's directories only (metadata, no content reads), so it stays
/// throttled well below the live reader poll interval.
pub(crate) const SCAN_INTERVAL: Duration = Duration::from_millis(1000);
/// Hard entry budget for one discovery pass across the whole tree.
const MAX_ENTRIES: usize = 8192;
/// Recoverable registration failure cooldown.
const RETRY_COOLDOWN: Duration = Duration::from_millis(500);

/// Resolve the Codex sessions directory from explicit inputs. An explicit
/// `CODEX_HOME` relocates the whole Codex home; otherwise the platform home's
/// `.codex/sessions` is used.
pub(crate) fn sessions_dir(codex_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(codex_home) = codex_home.filter(|path| !path.as_os_str().is_empty()) {
        return Some(codex_home.join("sessions"));
    }
    home.filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".codex").join("sessions"))
}

fn non_empty_var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

pub(crate) fn platform_home() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = non_empty_var("USERPROFILE") {
            return Some(PathBuf::from(profile));
        }
        let drive = non_empty_var("HOMEDRIVE")?;
        let path = non_empty_var("HOMEPATH")?;
        let mut home = PathBuf::from(drive);
        home.push(path);
        Some(home)
    }
    #[cfg(not(windows))]
    {
        non_empty_var("HOME").map(PathBuf::from)
    }
}

/// Resolve the sessions directory from the process environment.
pub fn codex_sessions_dir() -> Option<PathBuf> {
    let codex_home = non_empty_var("CODEX_HOME").map(PathBuf::from);
    sessions_dir(codex_home.as_deref(), platform_home().as_deref())
}

/// One recording candidate: a new file or an existing file that grew.
pub(crate) struct CodexCandidate {
    pub(crate) path: PathBuf,
    pub(crate) len: u64,
}

pub(crate) struct Watch {
    root: PathBuf,
    baseline: BTreeMap<PathBuf, u64>,
    initialized: bool,
    next_scan: Instant,
    retry: BTreeMap<PathBuf, Instant>,
    error: Option<String>,
}

impl Watch {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            baseline: BTreeMap::new(),
            initialized: false,
            next_scan: Instant::now(),
            retry: BTreeMap::new(),
            error: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn scan_due(&self, now: Instant) -> bool {
        now >= self.next_scan
    }

    /// Run one throttled scan. The first successful pass baselines existing
    /// recordings and returns no candidates.
    pub(crate) fn scan(&mut self, now: Instant) -> Vec<CodexCandidate> {
        if now < self.next_scan {
            return Vec::new();
        }
        self.next_scan = now + SCAN_INTERVAL;
        let found = match discover(&self.root) {
            Ok(found) => found,
            Err(error) => {
                self.error = Some(error.to_string());
                return Vec::new();
            }
        };
        self.error = None;
        if !self.initialized {
            self.baseline = found.into_iter().collect();
            self.initialized = true;
            return Vec::new();
        }
        let mut present = BTreeSet::new();
        let mut candidates = Vec::new();
        for (path, len) in found {
            present.insert(path.clone());
            match self.baseline.get(&path).copied() {
                None => {
                    if len > 0 {
                        candidates.push(CodexCandidate {
                            path: path.clone(),
                            len,
                        });
                    }
                }
                Some(previous) if len > previous => candidates.push(CodexCandidate {
                    path: path.clone(),
                    len,
                }),
                Some(previous) if len < previous => {
                    self.baseline.insert(path, len);
                }
                Some(_) => {}
            }
        }
        // Files removed between scans stop being tracked; a later file at the
        // same path is new again (subject to removal suppression upstream).
        self.baseline.retain(|path, _| present.contains(path));
        self.retry.retain(|path, _| present.contains(path));
        candidates
    }

    pub(crate) fn retry_ready(&self, path: &Path, now: Instant) -> bool {
        self.retry.get(path).is_none_or(|at| now >= *at)
    }

    pub(crate) fn failed(&mut self, path: &Path, now: Instant) {
        self.retry.insert(path.to_path_buf(), now + RETRY_COOLDOWN);
    }

    pub(crate) fn mark_seen(&mut self, path: &Path, len: u64) {
        self.baseline.insert(path.to_path_buf(), len);
        self.retry.remove(path);
    }
}

/// Title-index read bounds: the index is small but never read unbounded.
const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_INDEX_LINES: usize = 8192;

/// Latest Codex thread titles from the `session_index.jsonl` next to the
/// trusted sessions root. Missing or malformed rows are ignored; the read is
/// bounded by file size and line count. Titles come only from the index and
/// are kept distinct from recorded session metadata.
pub(crate) fn index_titles(sessions_root: &Path) -> BTreeMap<String, String> {
    let Some(parent) = sessions_root.parent() else {
        return BTreeMap::new();
    };
    let index = parent.join("session_index.jsonl");
    let Ok(file) = std::fs::File::open(index) else {
        return BTreeMap::new();
    };
    let reader = BufReader::new(file.take(MAX_INDEX_BYTES));
    let mut titles = BTreeMap::new();
    for line in reader.lines().take(MAX_INDEX_LINES) {
        let Ok(line) = line else {
            break;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let Some(id) = value["id"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(name) = value["thread_name"]
            .as_str()
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        titles.insert(id.to_owned(), name.to_owned());
    }
    titles
}

/// One eligible recording in the on-demand catalog. Catalog construction is
/// metadata-only: it never opens a recording and never affects the live
/// watcher's baseline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordingEntry {
    pub(crate) path: PathBuf,
    /// Calendar date from the `YYYY/MM/DD` hierarchy (or filename fallback).
    pub(crate) date: String,
    /// Recorded thread identity when the filename carries a UUID, otherwise
    /// the recording filename.
    pub(crate) identity: String,
    pub(crate) filename: String,
    pub(crate) len: u64,
}

/// Lightweight on-demand catalog of eligible recordings under the trusted
/// sessions root. Uses the same bounded enumeration and link/root checks as
/// live discovery but does not update or read the watcher state.
pub(crate) fn catalog(root: &Path) -> io::Result<Vec<RecordingEntry>> {
    let found = discover(root)?;
    let mut entries: Vec<RecordingEntry> = found
        .into_iter()
        .map(|(path, len)| recording_entry(path, len))
        .collect();
    // Newest date first; ties stay deterministic by identity and path.
    entries.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then_with(|| a.identity.cmp(&b.identity))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(entries)
}

fn recording_entry(path: PathBuf, len: u64) -> RecordingEntry {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    let date = recording_date(&path, &filename);
    let identity = uuid_in(&filename).unwrap_or_else(|| filename.clone());
    RecordingEntry {
        path,
        date,
        identity,
        filename,
        len,
    }
}

fn all_digits(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn recording_date(path: &Path, filename: &str) -> String {
    let calendar = (|| {
        let day = path.parent()?.file_name()?.to_str()?;
        let month = path.parent()?.parent()?.file_name()?.to_str()?;
        let year = path.parent()?.parent()?.parent()?.file_name()?.to_str()?;
        (all_digits(day, 2) && all_digits(month, 2) && all_digits(year, 4))
            .then(|| format!("{year}-{month}-{day}"))
    })();
    if let Some(date) = calendar {
        return date;
    }
    // Filename fallback for non-standard layouts: rollout-YYYY-MM-DD...
    let stamp = filename.strip_prefix("rollout-").unwrap_or(filename);
    if stamp.as_bytes().get(4) == Some(&b'-')
        && stamp.as_bytes().get(7) == Some(&b'-')
        && stamp.len() >= 10
        && stamp.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        && stamp.as_bytes()[5..7].iter().all(u8::is_ascii_digit)
        && stamp.as_bytes()[8..10].iter().all(u8::is_ascii_digit)
    {
        return stamp[..10].to_owned();
    }
    "Unknown".into()
}

/// Find a canonical 8-4-4-4-12 UUID substring without a regex dependency.
fn uuid_in(name: &str) -> Option<String> {
    const HYPHENS: [usize; 4] = [8, 13, 18, 23];
    let bytes = name.as_bytes();
    if bytes.len() < 36 {
        return None;
    }
    for start in 0..=bytes.len() - 36 {
        let segment = &bytes[start..start + 36];
        let shaped = (0..36).all(|i| {
            if HYPHENS.contains(&i) {
                segment[i] == b'-'
            } else {
                segment[i].is_ascii_hexdigit()
            }
        });
        if !shaped {
            continue;
        }
        let clean_before = start == 0 || !bytes[start - 1].is_ascii_hexdigit();
        let clean_after = start + 36 == bytes.len() || !bytes[start + 36].is_ascii_hexdigit();
        if clean_before && clean_after {
            return Some(String::from_utf8_lossy(segment).into_owned());
        }
    }
    None
}

fn date_dir(entry: &std::fs::DirEntry, digits: usize) -> bool {
    let Ok(file_type) = entry.file_type() else {
        return false;
    };
    if !file_type.is_dir() || file_type.is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if entry
            .metadata()
            .is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        {
            return false;
        }
    }
    let name = entry.file_name();
    let Some(name) = name.to_str() else {
        return false;
    };
    name.len() == digits && name.bytes().all(|byte| byte.is_ascii_digit())
}

fn plain_file_len(entry: &std::fs::DirEntry) -> Option<u64> {
    let file_type = entry.file_type().ok()?;
    if !file_type.is_file() || file_type.is_symlink() {
        return None;
    }
    let metadata = entry.metadata().ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    Some(metadata.len())
}

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn rollout_name(name: &str) -> bool {
    name.starts_with("rollout-") && name.ends_with(".jsonl")
}

fn entries(dir: &Path, budget: &mut usize) -> io::Result<Vec<std::fs::DirEntry>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        if *budget == 0 {
            return Err(io::Error::other("codex sessions scan limit exceeded"));
        }
        *budget -= 1;
        found.push(entry?);
    }
    Ok(found)
}

/// Enumerate regular `rollout-*.jsonl` files under `root/YYYY/MM/DD`.
/// Links are skipped and every path must stay inside the canonical root.
fn discover(root: &Path) -> io::Result<Vec<(PathBuf, u64)>> {
    let metadata = match root.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::other("invalid codex sessions root"));
    }
    let canonical_root = root.canonicalize()?;
    let mut budget = MAX_ENTRIES;
    let mut found = Vec::new();
    for year in entries(&canonical_root, &mut budget)? {
        if !date_dir(&year, 4) {
            continue;
        }
        for month in entries(&year.path(), &mut budget)? {
            if !date_dir(&month, 2) {
                continue;
            }
            for day in entries(&month.path(), &mut budget)? {
                if !date_dir(&day, 2) {
                    continue;
                }
                for file in entries(&day.path(), &mut budget)? {
                    let name = file.file_name();
                    let Some(name) = name.to_str() else {
                        continue;
                    };
                    if !rollout_name(name) {
                        continue;
                    }
                    let Some(len) = plain_file_len(&file) else {
                        continue;
                    };
                    if len == 0 {
                        continue;
                    }
                    // Every path component was a plain directory/file and links
                    // were rejected, so this path stays inside the canonical
                    // root without resolving anything per entry.
                    found.push((file.path(), len));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.dedup_by(|a, b| a.0 == b.0);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_dir_prefers_codex_home_and_falls_back_to_home() {
        let home = Path::new("user-home");
        let codex = Path::new("custom-codex");
        assert_eq!(
            sessions_dir(Some(codex), Some(home)),
            Some(codex.join("sessions"))
        );
        assert_eq!(
            sessions_dir(None, Some(home)),
            Some(home.join(".codex").join("sessions"))
        );
        assert_eq!(
            sessions_dir(Some(Path::new("")), Some(home)),
            Some(home.join(".codex").join("sessions")),
            "an empty CODEX_HOME falls back to the platform home"
        );
        assert_eq!(sessions_dir(None, None), None);
        assert_eq!(sessions_dir(Some(Path::new("")), None), None);
    }
}
