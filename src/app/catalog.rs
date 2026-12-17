//! Harness-aware historical session catalog.
//!
//! Built on demand for one harness at a time: retained workspace sessions plus
//! lightweight metadata from discoverable recordings. Scans never import
//! conversation history and never touch live monitoring baselines.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use super::codex_watch;
use super::workspace::{canonical_recording_path, SessionId, SessionRecord, Workspace};

const MAX_GEV_ROOTS: usize = 256;
const MAX_GEV_ENTRIES: usize = 8192;
const MAX_METADATA_BYTES: u64 = 64 * 1024;
const MAX_METADATA_LINES: usize = 128;
const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_INDEX_LINES: usize = 8192;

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
    pub const ALL: [Harness; 2] = [Harness::Codex, Harness::Gev];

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
            Self::Codex => 0,
            Self::Gev => 1,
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

    pub(crate) fn display_title(&self) -> &str {
        self.title.text().unwrap_or("Untitled")
    }

    pub(crate) fn matches_filter(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.native_id.to_ascii_lowercase().contains(needle)
            || self.display_title().to_ascii_lowercase().contains(needle)
            || self.date.to_ascii_lowercase().contains(needle)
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
        if harness == Harness::Codex && catalog.title_source == CatalogTitleSource::None {
            if let Some(title) = codex_index.get(&catalog.native_id) {
                catalog.title = crate::session::SessionTitle::Established(title.clone());
                catalog.title_source = CatalogTitleSource::CodexIndex;
            }
        }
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
    CatalogEntry {
        harness,
        native_id,
        title,
        title_source,
        date: retained_date(record),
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

/// Codex title index next to the trusted sessions root. Missing or malformed
/// rows are ignored; the read is bounded by file size and line count.
fn codex_index(sessions_root: &Path) -> BTreeMap<String, String> {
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
                add_entry(
                    entries,
                    &mut paths,
                    &mut ids,
                    &mut sessions,
                    retained_entry(record, Harness::Codex),
                );
            }
            continue;
        }
        if let Some(session) = ws.session_for_recording_key(&path) {
            if let Some(record) = ws.get(session) {
                add_entry(
                    entries,
                    &mut paths,
                    &mut ids,
                    &mut sessions,
                    retained_entry(record, Harness::Codex),
                );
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
        let (title, title_source, date) = metadata.map_or_else(
            || {
                (
                    crate::session::SessionTitle::Unavailable,
                    CatalogTitleSource::None,
                    "Unknown".to_owned(),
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
}

/// Bounded prefix read of one gev recording for its authoritative session id,
/// title metadata and date. Never reads payload sidecars or the whole file.
fn gev_metadata(path: &Path) -> Option<GevMetadata> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file.take(MAX_METADATA_BYTES));
    let mut metadata = GevMetadata {
        session_id: None,
        title: crate::session::SessionTitle::Unavailable,
        date: None,
    };
    let mut line = String::new();
    for _ in 0..MAX_METADATA_LINES {
        line.clear();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            break;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim_end()) else {
            continue;
        };
        if metadata.date.is_none() {
            metadata.date = value["ts"].as_str().and_then(iso_date);
        }
        if metadata.session_id.is_none() {
            metadata.session_id = value["session_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
        }
        let kind = value["kind"].as_str().unwrap_or("");
        if matches!(kind, "session_start" | "metadata_update") {
            match value.get("title") {
                Some(serde_json::Value::String(title)) if !title.is_empty() => {
                    metadata.title = crate::session::SessionTitle::Established(title.clone());
                }
                Some(serde_json::Value::Null) => {
                    metadata.title = crate::session::SessionTitle::Cleared;
                }
                _ => {}
            }
        }
        if metadata.session_id.is_some() && metadata.title.is_available() && metadata.date.is_some()
        {
            break;
        }
    }
    Some(metadata)
}

/// Supported gev logging locations without an unrestricted filesystem search:
/// active shell roots, retained recording roots, `GEV_AI_LOG_DIR`, the
/// configured `ai.toml` `log_dir`, and gevh's own temporary launch roots.
pub(crate) fn known_gev_roots(ws: &Workspace) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for tab in ws.shells.values() {
        if let Some(root) = &tab.recording_root {
            roots.push(root.clone());
        }
    }
    roots.extend(ws.recording_roots());
    if let Some(root) = std::env::var_os("GEV_AI_LOG_DIR").filter(|v| !v.is_empty()) {
        roots.push(PathBuf::from(root));
    }
    if let Some(root) = gev_config_log_dir() {
        roots.push(root);
    }
    roots.extend(temp_launch_roots(&std::env::temp_dir(), MAX_GEV_ROOTS));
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

fn non_empty_env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn gev_config_dir() -> Option<PathBuf> {
    if let Some(dir) = non_empty_env("GEV_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    codex_watch::platform_home().map(|home| home.join(".config").join("gev"))
}

fn gev_config_log_dir() -> Option<PathBuf> {
    let dir = gev_config_dir()?;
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
        let base = std::env::temp_dir().join(format!(
            "gevh-catalog-roots-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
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
