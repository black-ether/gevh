//! Harness-aware historical session catalog.
//!
//! Built on demand for one harness at a time: retained workspace sessions plus
//! lightweight metadata from discoverable recordings. Scans never import
//! conversation history and never touch live monitoring baselines.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::codex_watch;
use super::workspace::{canonical_recording_path, SessionId, SessionRecord, Workspace};

const MAX_GEV_ROOTS: usize = 256;
const MAX_GEV_ENTRIES: usize = 8192;

thread_local! {
    static CATALOG_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn catalog_loads() -> usize {
    CATALOG_LOADS.with(|loads| loads.get())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Harness {
    Codex,
    Gev,
}

impl Harness {
    pub const ALL: [Harness; 2] = [Harness::Gev, Harness::Codex];

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Gev => "gev",
        }
    }

    pub fn adapter(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Gev => "gev",
        }
    }

    pub fn matches_name(self, harness: &str) -> bool {
        harness.eq_ignore_ascii_case(self.adapter())
    }

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Gev => 0,
            Self::Codex => 1,
        }
    }
}

/// Where a catalog title came from. Codex index titles stay distinct from
/// title metadata recorded inside a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatalogTitleSource {
    #[default]
    None,
    CodexIndex,
    RecordingMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogEntry {
    pub(crate) harness: Harness,
    /// Complete native identity, retained for filtering and actions.
    pub(crate) native_id: String,
    pub(crate) title: crate::session::SessionTitle,
    pub(crate) title_source: CatalogTitleSource,
    pub(crate) date: String,
    /// Total model rounds represented by this catalog row, or `None` while
    /// the lightweight Codex count is still unavailable.
    pub(crate) rounds: Option<usize>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) session: Option<SessionId>,
}

impl CatalogEntry {
    /// First eight characters of the native identity, for catalog rows only.
    pub(crate) fn short_id(&self) -> String {
        if self.native_id.is_empty() {
            "-".into()
        } else {
            self.native_id.chars().take(8).collect()
        }
    }

    pub(crate) fn display_title(&self) -> String {
        self.title
            .normalized_text()
            .unwrap_or_else(|| "Untitled".into())
    }

    pub(crate) fn matches_filter(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.native_id.to_ascii_lowercase().contains(needle)
            || self.display_title().to_ascii_lowercase().contains(needle)
            || self.date.to_ascii_lowercase().contains(needle)
    }
}

/// Apply the Codex title index to an entry only when the recording carried no
/// title metadata of its own, keeping the two sources distinct.
fn indexed_title(entry: &mut CatalogEntry, index: &BTreeMap<String, String>) {
    if entry.harness == Harness::Codex && entry.title_source == CatalogTitleSource::None {
        if let Some(title) = index.get(&entry.native_id) {
            entry.title = crate::session::SessionTitle::Established(title.clone());
            entry.title_source = CatalogTitleSource::CodexIndex;
        }
    }
}

/// Load one harness catalog from retained workspace records and on-disk
/// metadata only. Called only when Discover opens, a harness tab is selected
/// for the first time, or the user explicitly refreshes.
pub(crate) fn load(ws: &Workspace, harness: Harness) -> (Vec<CatalogEntry>, Option<String>) {
    #[cfg(test)]
    CATALOG_LOADS.with(|loads| loads.set(loads.get() + 1));

    let codex_index = if harness == Harness::Codex {
        ws.codex_catalog_root().map(codex_index).unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let mut entries = Vec::new();
    for entry in ws.history_session_entries() {
        if !harness.matches_name(&entry.harness) {
            continue;
        }
        let Some(record) = ws.get(entry.id) else {
            continue;
        };
        let mut catalog = retained_entry(record, harness);
        indexed_title(&mut catalog, &codex_index);
        if entries.iter().any(|existing: &CatalogEntry| {
            existing.session == catalog.session
                || (!catalog.native_id.is_empty() && existing.native_id == catalog.native_id)
        }) {
            continue;
        }
        entries.push(catalog);
    }

    let mut error = None;
    match harness {
        Harness::Codex => load_codex(ws, &codex_index, &mut entries, &mut error),
        Harness::Gev => load_gev(ws, &mut entries, &mut error),
    }

    entries.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then_with(|| a.native_id.cmp(&b.native_id))
            .then_with(|| a.path.cmp(&b.path))
    });
    (entries, error)
}

fn retained_entry(record: &SessionRecord, harness: Harness) -> CatalogEntry {
    let title = record.title();
    let title_source = if title.is_available() {
        CatalogTitleSource::RecordingMetadata
    } else {
        CatalogTitleSource::None
    };
    let native_id = record
        .native_id()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| format!("#{}", record.id()));
    let rounds = record
        .snapshot()
        .and_then(|snapshot| snapshot.semantic_round_count_if_built());
    CatalogEntry {
        harness,
        native_id,
        title,
        title_source,
        date: retained_date(record),
        rounds,
        path: record.recording_path().map(canonical_recording_path),
        session: Some(record.id()),
    }
}

fn path_date(path: &Path) -> Option<String> {
    let filename = path.file_name()?.to_str()?;
    let parent = path.parent()?;
    let day = parent.file_name()?.to_str()?;
    let month = parent.parent()?.file_name()?.to_str()?;
    let year = parent.parent()?.parent()?.file_name()?.to_str()?;
    if year.len() == 4
        && month.len() == 2
        && day.len() == 2
        && year.bytes().all(|b| b.is_ascii_digit())
        && month.bytes().all(|b| b.is_ascii_digit())
        && day.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(format!("{year}-{month}-{day}"));
    }
    let stamp = filename.strip_prefix("rollout-").unwrap_or(filename);
    let bytes = stamp.as_bytes();
    if bytes.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return Some(stamp[..10].to_owned());
    }
    None
}

fn iso_date(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        Some(text[..10].to_owned())
    } else {
        None
    }
}

fn retained_date(record: &SessionRecord) -> String {
    if let Some(path) = record.recording_path() {
        if let Some(date) = path_date(path) {
            return date;
        }
    }
    if let Some(snapshot) = record.snapshot() {
        if let Some(date) = snapshot
            .records
            .iter()
            .filter_map(|record| record.observed_at.as_deref())
            .find_map(iso_date)
        {
            return date;
        }
        if let Some(date) = snapshot
            .turns
            .values()
            .flatten()
            .filter_map(|record| record.observed_at.as_deref())
            .find_map(iso_date)
        {
            return date;
        }
    }
    "Unknown".into()
}

/// Codex title index next to the trusted sessions root, reusing the bounded
/// reader from Codex discovery.
fn codex_index(sessions_root: &Path) -> BTreeMap<String, String> {
    codex_watch::index_titles(sessions_root)
}

fn is_uuid(id: &str) -> bool {
    const HYPHENS: [usize; 4] = [8, 13, 18, 23];
    let bytes = id.as_bytes();
    bytes.len() == 36
        && (0..36).all(|i| {
            if HYPHENS.contains(&i) {
                bytes[i] == b'-'
            } else {
                bytes[i].is_ascii_hexdigit()
            }
        })
}

fn add_entry(
    entries: &mut Vec<CatalogEntry>,
    paths: &mut std::collections::BTreeSet<PathBuf>,
    ids: &mut std::collections::BTreeSet<String>,
    sessions: &mut std::collections::BTreeSet<SessionId>,
    entry: CatalogEntry,
) -> bool {
    if let Some(session) = entry.session {
        if !sessions.insert(session) {
            return false;
        }
    }
    if let Some(path) = &entry.path {
        if !paths.insert(path.clone()) {
            return false;
        }
    }
    if !entry.native_id.is_empty() && !ids.insert(entry.native_id.clone()) {
        return false;
    }
    entries.push(entry);
    true
}

fn load_codex(
    ws: &Workspace,
    index: &BTreeMap<String, String>,
    entries: &mut Vec<CatalogEntry>,
    error: &mut Option<String>,
) {
    let mut paths: std::collections::BTreeSet<PathBuf> = entries
        .iter()
        .filter_map(|entry| entry.path.clone())
        .collect();
    let mut ids: std::collections::BTreeSet<String> = entries
        .iter()
        .filter(|entry| !entry.native_id.is_empty())
        .map(|entry| entry.native_id.clone())
        .collect();
    let mut sessions: std::collections::BTreeSet<SessionId> =
        entries.iter().filter_map(|entry| entry.session).collect();
    let Some(root) = ws.codex_catalog_root() else {
        if entries.is_empty() {
            *error = Some("No Codex recordings directory configured".into());
        }
        return;
    };
    let found = match codex_watch::catalog(root) {
        Ok(found) => found,
        Err(err) => {
            *error = Some(err.to_string());
            return;
        }
    };
    for found_entry in found {
        let path = found_entry.path.clone();
        if ws.is_removed_recording_key(&path) || paths.contains(&path) {
            continue;
        }
        let native_id = found_entry.identity;
        if !native_id.is_empty() && ids.contains(&native_id) {
            continue;
        }
        if let Some(session) = ws.session_for_native_id("codex", &native_id) {
            if let Some(record) = ws.get(session) {
                let mut retained = retained_entry(record, Harness::Codex);
                indexed_title(&mut retained, index);
                add_entry(entries, &mut paths, &mut ids, &mut sessions, retained);
            }
            continue;
        }
        if let Some(session) = ws.session_for_recording_key(&path) {
            if let Some(record) = ws.get(session) {
                let mut retained = retained_entry(record, Harness::Codex);
                indexed_title(&mut retained, index);
                add_entry(entries, &mut paths, &mut ids, &mut sessions, retained);
            }
            continue;
        }
        let (title, title_source) = if is_uuid(&native_id) {
            match index.get(&native_id) {
                Some(title) => (
                    crate::session::SessionTitle::Established(title.clone()),
                    CatalogTitleSource::CodexIndex,
                ),
                None => (
                    crate::session::SessionTitle::Unavailable,
                    CatalogTitleSource::None,
                ),
            }
        } else {
            (
                crate::session::SessionTitle::Unavailable,
                CatalogTitleSource::None,
            )
        };
        let rounds = None;
        add_entry(
            entries,
            &mut paths,
            &mut ids,
            &mut sessions,
            CatalogEntry {
                harness: Harness::Codex,
                native_id,
                title,
                title_source,
                date: found_entry.date,
                rounds,
                path: Some(path),
                session: None,
            },
        );
    }
}

fn load_gev(ws: &Workspace, entries: &mut Vec<CatalogEntry>, error: &mut Option<String>) {
    let mut seen_paths: std::collections::BTreeSet<PathBuf> = entries
        .iter()
        .filter_map(|entry| entry.path.clone())
        .collect();
    let mut seen_ids: std::collections::BTreeSet<String> = entries
        .iter()
        .filter(|entry| !entry.native_id.is_empty())
        .map(|entry| entry.native_id.clone())
        .collect();
    let mut seen_sessions: std::collections::BTreeSet<SessionId> =
        entries.iter().filter_map(|entry| entry.session).collect();
    let roots = ws.gev_catalog_roots();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots.iter().take(MAX_GEV_ROOTS) {
        match crate::session::gev::recordings(root, &seen) {
            Ok(found) => {
                for path in found {
                    if paths.len() >= MAX_GEV_ENTRIES {
                        *error = Some("gev recordings scan limit exceeded".into());
                        break;
                    }
                    let key = canonical_recording_path(&path);
                    if seen.insert(key) {
                        paths.push(path);
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                if error.is_none() {
                    *error = Some(err.to_string());
                }
            }
        }
    }
    for path in paths {
        let canonical = canonical_recording_path(&path);
        if ws.is_removed_recording_key(&canonical) || seen_paths.contains(&canonical) {
            continue;
        }
        let metadata = gev_metadata(&path);
        let native_id = metadata
            .as_ref()
            .and_then(|meta| meta.session_id.clone())
            .filter(|id| !id.is_empty())
            .or_else(|| {
                path.parent()
                    .and_then(|dir| dir.file_name())
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        if !native_id.is_empty() && seen_ids.contains(&native_id) {
            continue;
        }
        if let Some(session) = ws.session_for_native_id("gev", &native_id) {
            if let Some(record) = ws.get(session) {
                add_entry(
                    entries,
                    &mut seen_paths,
                    &mut seen_ids,
                    &mut seen_sessions,
                    retained_entry(record, Harness::Gev),
                );
            }
            continue;
        }
        if let Some(session) = ws.session_for_recording_key(&canonical) {
            if let Some(record) = ws.get(session) {
                add_entry(
                    entries,
                    &mut seen_paths,
                    &mut seen_ids,
                    &mut seen_sessions,
                    retained_entry(record, Harness::Gev),
                );
            }
            continue;
        }
        let (title, title_source, date, rounds) = metadata.map_or_else(
            || {
                (
                    crate::session::SessionTitle::Unavailable,
                    CatalogTitleSource::None,
                    "Unknown".to_owned(),
                    None,
                )
            },
            |meta| {
                let source = if meta.title.is_available() {
                    CatalogTitleSource::RecordingMetadata
                } else {
                    CatalogTitleSource::None
                };
                (
                    meta.title,
                    source,
                    meta.date.unwrap_or_else(|| "Unknown".into()),
                    Some(meta.rounds),
                )
            },
        );
        add_entry(
            entries,
            &mut seen_paths,
            &mut seen_ids,
            &mut seen_sessions,
            CatalogEntry {
                harness: Harness::Gev,
                native_id,
                title,
                title_source,
                date,
                rounds,
                path: Some(canonical),
                session: None,
            },
        );
    }
}

struct GevMetadata {
    session_id: Option<String>,
    title: crate::session::SessionTitle,
    date: Option<String>,
    rounds: usize,
}

/// Existing full-import round counting used off the UI thread for Codex rows
/// whose lightweight metadata cannot supply a round total.
pub(crate) fn recording_round_count(adapter: &str, path: &Path) -> Option<usize> {
    crate::session::import(adapter, path)
        .ok()
        .map(|session| session.access().info().round_count)
}

/// Cheap file identity for invalidating cached background counts when the
/// recording changes. Size plus modification time catches appends, rewrites
/// and replacement files without reading content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RecordingFingerprint {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

pub(crate) fn recording_fingerprint(path: &Path) -> Option<RecordingFingerprint> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(RecordingFingerprint {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CachedRounds {
    Ready(Option<usize>),
    Pending,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CountState {
    Pending,
    Ready(Option<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedCount {
    fingerprint: RecordingFingerprint,
    state: CountState,
}

/// Completed background round counts keyed by canonical recording path and
/// invalidated whenever the recording's lightweight fingerprint changes.
#[derive(Default)]
pub(crate) struct CountCache {
    entries: BTreeMap<PathBuf, CachedCount>,
}

impl CountCache {
    pub(crate) fn lookup(&mut self, key: &Path, fingerprint: RecordingFingerprint) -> CachedRounds {
        let Some(entry) = self.entries.get(key).copied() else {
            return CachedRounds::Missing;
        };
        if entry.fingerprint != fingerprint {
            self.entries.remove(key);
            return CachedRounds::Missing;
        }
        match entry.state {
            CountState::Pending => CachedRounds::Pending,
            CountState::Ready(rounds) => CachedRounds::Ready(rounds),
        }
    }

    pub(crate) fn mark_pending(&mut self, key: PathBuf, fingerprint: RecordingFingerprint) {
        self.entries.insert(
            key,
            CachedCount {
                fingerprint,
                state: CountState::Pending,
            },
        );
    }

    pub(crate) fn complete(
        &mut self,
        key: &Path,
        fingerprint: RecordingFingerprint,
        rounds: Option<usize>,
    ) -> bool {
        let Some(entry) = self.entries.get_mut(key) else {
            return false;
        };
        if entry.fingerprint != fingerprint || entry.state != CountState::Pending {
            return false;
        }
        entry.state = CountState::Ready(rounds);
        true
    }

    pub(crate) fn discard_pending(
        &mut self,
        key: &Path,
        fingerprint: RecordingFingerprint,
    ) -> bool {
        let matches = self.entries.get(key).is_some_and(|entry| {
            entry.fingerprint == fingerprint && entry.state == CountState::Pending
        });
        if matches {
            self.entries.remove(key);
        }
        matches
    }

    pub(crate) fn forget(&mut self, key: &Path) {
        self.entries.remove(key);
    }
}

fn json_id(value: Option<&serde_json::Value>) -> Option<String> {
    match value? {
        serde_json::Value::String(text) if !text.is_empty() => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Metadata-only read of one gev recording: authoritative session id, date,
/// latest recorded title, or the first recorded user question/message as a
/// display fallback. Scans event rows without invoking full ingestion or
/// semantic projection. Request payloads are read only when no explicit title
/// or recorded user question exists, and response payloads are never read.
fn gev_metadata(path: &Path) -> Option<GevMetadata> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut metadata = GevMetadata {
        session_id: None,
        title: crate::session::SessionTitle::Unavailable,
        date: None,
        rounds: 0,
    };
    let mut fallback: Option<String> = None;
    let mut header_parsed = false;
    let mut round_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut line_number = 0usize;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            break;
        }
        line_number += 1;
        let trimmed = match line.strip_suffix(b"\n") {
            Some(line) => line,
            None => &line,
        };
        let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
        if trimmed.is_empty() {
            continue;
        }
        let interesting = !header_parsed
            || contains_bytes(trimmed, b"\"session_start\"")
            || contains_bytes(trimmed, b"\"metadata_update\"")
            || contains_bytes(trimmed, b"\"turn_start\"")
            || contains_bytes(trimmed, b"\"request_start\"")
            || contains_bytes(trimmed, b"\"request_end\"");
        if !interesting {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(trimmed) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }
        header_parsed = true;
        if let Some(session) = value["session_id"].as_str().filter(|id| !id.is_empty()) {
            match &metadata.session_id {
                Some(existing) if existing != session => continue,
                None => metadata.session_id = Some(session.to_owned()),
                _ => {}
            }
        }
        if metadata.date.is_none() {
            metadata.date = value["ts"].as_str().and_then(iso_date);
        }
        let kind = value["kind"].as_str().unwrap_or("");
        if matches!(kind, "request_start" | "request_end") {
            let key = match json_id(value.get("request_id")) {
                Some(request) => format!("{:?}:{request}", json_id(value.get("turn_id"))),
                None => format!("line:{line_number}"),
            };
            round_keys.insert(key);
        }
        match kind {
            "session_start" | "metadata_update" => {
                if let Some(title) = value
                    .get("title")
                    .and_then(crate::session::gev::title_metadata)
                {
                    metadata.title = title;
                }
            }
            "turn_start" if fallback.is_none() => {
                fallback = crate::session::gev::user_question(&value).map(str::to_owned);
            }
            _ => {}
        }
    }
    let has_explicit_title = matches!(
        &metadata.title,
        crate::session::SessionTitle::Established(title) if !title.trim().is_empty()
    );
    if !has_explicit_title && fallback.is_none() {
        fallback = crate::session::gev::first_request_user_message_in(
            path,
            metadata.session_id.as_deref(),
        );
    }
    metadata.title = metadata.title.resolved(fallback.as_deref());
    metadata.rounds = round_keys.len();
    Some(metadata)
}

/// Supported gev logging locations without an unrestricted filesystem search:
/// active shell roots, retained recording roots, `GEV_AI_LOG_DIR`, the
/// configured `ai.toml` `log_dir`, standalone and managed recordings under
/// `<home>/.gev/sessions`, and legacy gevh temporary launch roots.
pub(crate) fn known_gev_roots(ws: &Workspace) -> Vec<PathBuf> {
    #[cfg(not(test))]
    let home = crate::pty::resolve_home(|key| std::env::var_os(key));
    #[cfg(test)]
    let home =
        Some(crate::temp::tests_root().join(format!("discovery-home-{}", std::process::id())));
    let env_log_dir = non_empty_env("GEV_AI_LOG_DIR").map(PathBuf::from);
    let config_dir = non_empty_env("GEV_CONFIG_DIR").map(PathBuf::from);
    known_gev_roots_with(
        ws,
        home.as_deref(),
        env_log_dir.as_deref(),
        config_dir.as_deref(),
        &std::env::temp_dir(),
    )
}

pub(crate) fn known_gev_roots_with(
    ws: &Workspace,
    home: Option<&Path>,
    env_log_dir: Option<&Path>,
    config_dir_override: Option<&Path>,
    temp: &Path,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for tab in ws.shells.values() {
        if let Some(root) = &tab.recording_root {
            roots.push(root.clone());
        }
    }
    roots.extend(ws.recording_roots());
    if let Some(root) = env_log_dir.filter(|path| !path.as_os_str().is_empty()) {
        roots.push(root.to_path_buf());
    }
    let config_dir = config_dir_override
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| home.and_then(|home| crate::pty::config_dir_for_home(home).ok()));
    if let Some(root) = gev_config_log_dir_in(config_dir.as_deref()) {
        roots.push(root);
    }
    if let Some(home) = home {
        if let Ok(sessions) = crate::pty::sessions_root_for_home(home) {
            let managed = sessions.join("managed");
            roots.push(sessions);
            roots.push(managed.clone());
            roots.extend(managed_launch_roots(&managed, MAX_GEV_ROOTS));
        }
    }
    roots.extend(temp_launch_roots(temp, MAX_GEV_ROOTS));
    dedup_roots(roots)
}

pub(crate) fn dedup_roots(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    for root in roots {
        let key = canonical_recording_path(&root);
        if seen.insert(key) {
            result.push(root);
        }
    }
    result
}

fn temp_launch_roots(temp: &Path, limit: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.take(limit.saturating_mul(16)) {
        let Ok(entry) = entry else { continue };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with("gevh-") {
            roots.push(entry.path());
        }
    }
    roots.sort();
    roots.truncate(limit);
    roots
}

fn managed_launch_roots(managed: &Path, limit: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(managed) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.take(limit.saturating_mul(16)) {
        let Ok(entry) = entry else { continue };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if name.to_str().is_none() {
            continue;
        }
        roots.push(entry.path());
    }
    roots.sort();
    roots.truncate(limit);
    roots
}

fn non_empty_env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn gev_config_log_dir_in(config_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = config_dir?;
    let text = std::fs::read_to_string(dir.join("ai.toml")).ok()?;
    parse_log_dir(&text)
}

fn parse_log_dir(text: &str) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("log_dir") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim();
        let value = if let Some(inner) = value.strip_prefix('"') {
            inner.split('"').next().unwrap_or_default()
        } else if let Some(inner) = value.strip_prefix('\'') {
            inner.split('\'').next().unwrap_or_default()
        } else {
            value.split('#').next().unwrap_or_default().trim()
        };
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_launch_roots_use_only_gevh_prefix_and_bound_the_list() {
        let base = crate::temp::TestDir::new("catalog-roots");
        std::fs::create_dir_all(base.join("gevh-one")).unwrap();
        std::fs::create_dir_all(base.join("gevh-two")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        std::fs::write(base.join("gevh-file"), "x").unwrap();
        let roots = temp_launch_roots(&base, 1);
        assert_eq!(roots.len(), 1);
        assert!(roots[0].ends_with("gevh-one"));
        let roots = temp_launch_roots(&base, 8);
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().all(|root| root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("gevh-"))));
        let _ = std::fs::remove_dir_all(base);
    }

    fn write_recording(root: &Path, dir: &str, session_id: &str, ts: &str) -> PathBuf {
        let folder = root.join(dir);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("events.jsonl");
        std::fs::write(
            &path,
            format!(
                "{{\"kind\":\"session_start\",\"session_id\":\"{session_id}\",\"ts\":\"{ts}\"}}\n"
            ),
        )
        .unwrap();
        path
    }

    #[test]
    fn managed_launch_roots_include_every_launch_directory_and_respect_bounds() {
        let base = crate::temp::TestDir::new("catalog-managed-roots");
        let managed = base.join("managed");
        std::fs::create_dir_all(managed.join("launch-b")).unwrap();
        std::fs::create_dir_all(managed.join("launch-a")).unwrap();
        std::fs::write(managed.join("not-a-launch"), "x").unwrap();
        let roots = managed_launch_roots(&managed, 1);
        assert_eq!(roots.len(), 1);
        assert!(roots[0].ends_with("launch-a"));
        let roots = managed_launch_roots(&managed, 8);
        assert_eq!(roots.len(), 2);
        assert!(roots
            .iter()
            .all(|root| root.parent() == Some(managed.as_path())));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn persistent_managed_legacy_and_configured_roots_discover_without_duplicates() {
        let base = crate::temp::TestDir::new("catalog-persistent");
        let home = base.join("home");
        let sessions = home.join(".gev").join("sessions");
        let managed = sessions.join("managed");
        let launch = managed.join("gevh-launch-1");
        let standalone = write_recording(
            &sessions,
            "20261218-100000-standalone",
            "standalone1111",
            "2026-12-18T10:00:00.000Z",
        );
        let managed_path = write_recording(
            &launch,
            "20261218-110000-managed",
            "managed2222",
            "2026-12-18T11:00:00.000Z",
        );
        // Same native identity in another directory deduplicates.
        write_recording(
            &sessions,
            "20261218-120000-duplicate",
            "standalone1111",
            "2026-12-18T12:00:00.000Z",
        );
        // Empty recordings stay filtered.
        let empty = sessions.join("20261218-130000-empty");
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(empty.join("events.jsonl"), "").unwrap();
        let temp = base.join("temp");
        let legacy = write_recording(
            &temp.join("gevh-legacy-1"),
            "20261218-140000-legacy",
            "legacy3333",
            "2026-12-18T14:00:00.000Z",
        );
        let configured_root = base.join("configured-logs");
        let configured = write_recording(
            &configured_root,
            "20261218-150000-configured",
            "configured4444",
            "2026-12-18T15:00:00.000Z",
        );
        let config_dir = base.join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(
            config_dir.join("ai.toml"),
            format!("log_dir = \"{}\"\n", configured_root.display()),
        )
        .unwrap();

        let mut ws = Workspace::new();
        let roots = known_gev_roots_with(&ws, Some(&home), Some(&launch), Some(&config_dir), &temp);
        let launch_key = canonical_recording_path(&launch);
        assert_eq!(
            roots
                .iter()
                .filter(|root| canonical_recording_path(root) == launch_key)
                .count(),
            1,
            "an active/environment launch root is deduplicated against managed enumeration"
        );
        assert!(roots.iter().any(|root| root == &sessions));
        assert!(roots.iter().any(|root| root == &managed));
        assert!(roots.iter().any(|root| root == &launch));
        ws.configure_gev_recordings(roots);
        let (entries, error) = load(&ws, Harness::Gev);
        assert_eq!(error, None);
        let ids: std::collections::BTreeSet<&str> = entries
            .iter()
            .map(|entry| entry.native_id.as_str())
            .collect();
        assert_eq!(
            ids,
            std::collections::BTreeSet::from([
                "standalone1111",
                "managed2222",
                "legacy3333",
                "configured4444",
            ])
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.native_id == "standalone1111")
                .count(),
            1
        );
        let standalone_key = canonical_recording_path(&standalone);
        let managed_key = canonical_recording_path(&managed_path);
        let legacy_key = canonical_recording_path(&legacy);
        let configured_key = canonical_recording_path(&configured);
        for expected in [&standalone_key, &managed_key, &legacy_key, &configured_key] {
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.path.as_deref() == Some(expected.as_path())),
                "missing discovered recording {}",
                expected.display()
            );
        }
        assert!(!entries.iter().any(|entry| {
            entry
                .path
                .as_deref()
                .is_some_and(|path| path.starts_with(&empty))
        }));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn ai_toml_log_dir_parser_ignores_comments_and_quotes() {
        assert_eq!(
            parse_log_dir("# log_dir = \"/ignored\"\nlog_dir = \"/tmp/gev-logs\"\n"),
            Some(PathBuf::from("/tmp/gev-logs"))
        );
        assert_eq!(
            parse_log_dir("log_dir = 'custom logs' # comment\n"),
            Some(PathBuf::from("custom logs"))
        );
        assert_eq!(parse_log_dir("log_dir = \"\"\n"), None);
        assert_eq!(parse_log_dir("other = 1\n"), None);
    }
}
