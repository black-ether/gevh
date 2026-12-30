//! Read-only catalog of standalone Gev recordings for the CLI.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const EVENTS: &str = "events.jsonl";

#[derive(Deserialize, Default)]
struct SavedSummary {
    session_id: Option<String>,
    title: Option<String>,
    #[serde(alias = "started_at")]
    created: Option<String>,
    turns: Option<u64>,
    rounds: Option<u64>,
    tool_calls: Option<u64>,
}

#[derive(Deserialize, Default)]
struct EventHeader {
    session_id: Option<String>,
    ts: Option<String>,
}

#[derive(Serialize)]
struct Entry {
    id: String,
    path: PathBuf,
    title: Option<String>,
    started_at: Option<String>,
    turns: Option<u64>,
    rounds: Option<u64>,
    tool_calls: Option<u64>,
}

fn sessions_root(override_root: Option<&Path>) -> io::Result<PathBuf> {
    if let Some(root) = override_root {
        return std::path::absolute(root);
    }
    if let Ok(root) = std::env::var("GEV_AI_LOG_DIR") {
        let root = root.trim();
        if !root.is_empty() {
            return std::path::absolute(root);
        }
    }
    let home = crate::app_data::resolve_home(|name| std::env::var_os(name))
        .or_else(std::env::home_dir)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "could not resolve ~/.gev/sessions")
        })?;
    std::path::absolute(home.join(".gev").join("sessions"))
}

fn saved_summary(dir: &Path, filename: &str) -> Option<SavedSummary> {
    let path = dir.join(filename);
    if !path.is_file() {
        return None;
    }
    let reader = BufReader::new(File::open(path).ok()?);
    serde_json::from_reader(reader).ok()
}

fn event_header(dir: &Path) -> Option<EventHeader> {
    let mut reader = BufReader::new(File::open(dir.join(EVENTS)).ok()?);
    let mut first = Vec::new();
    reader.read_until(b'\n', &mut first).ok()?;
    serde_json::from_slice(&first).ok()
}

fn timestamp(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw, &Rfc3339).ok()
}

fn directory_stamp(name: &str) -> Option<(String, &str)> {
    // Gev names session directories YYYYMMDD-HHMMSS-<id> in UTC.
    let (date, rest) = name.split_once('-')?;
    let (clock, id) = rest.split_once('-')?;
    if date.len() != 8
        || clock.len() != 6
        || id.is_empty()
        || !date
            .bytes()
            .chain(clock.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let raw = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &date[..4],
        &date[4..6],
        &date[6..],
        &clock[..2],
        &clock[2..4],
        &clock[4..]
    );
    timestamp(&raw)?;
    Some((raw, id))
}

fn recorded_tool_calls(dir: &Path) -> Option<u64> {
    let session = crate::session::import("gev", &dir.join(EVENTS)).ok()?;
    if session.raw_records.is_empty() {
        return None;
    }
    let count = session
        .activities
        .iter()
        .filter(|activity| matches!(activity.kind, super::Kind::Tool | super::Kind::Retrieval))
        .count();
    u64::try_from(count).ok()
}

fn read_entry(path: PathBuf) -> Entry {
    let meta = saved_summary(&path, "meta.json").unwrap_or_default();
    let state = saved_summary(&path, "state.json").unwrap_or_default();
    let id = meta
        .session_id
        .filter(|id| !id.is_empty())
        .or_else(|| state.session_id.filter(|id| !id.is_empty()));
    let created = [meta.created, state.created]
        .into_iter()
        .flatten()
        .find(|raw| timestamp(raw).is_some());
    let header = if id.is_none() || created.is_none() {
        event_header(&path).unwrap_or_default()
    } else {
        EventHeader::default()
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let (stamp, name_id) =
        directory_stamp(&name).map_or((None, name.as_ref()), |(stamp, id)| (Some(stamp), id));
    let tool_calls = meta
        .tool_calls
        .or(state.tool_calls)
        .or_else(|| recorded_tool_calls(&path));
    Entry {
        id: id
            .or_else(|| header.session_id.filter(|id| !id.is_empty()))
            .unwrap_or_else(|| name_id.to_owned()),
        path,
        title: meta.title,
        started_at: created
            .or_else(|| header.ts.filter(|raw| timestamp(raw).is_some()))
            .or(stamp),
        turns: meta.turns.or(state.turns),
        rounds: meta.rounds.or(state.rounds),
        // History can be compacted, and last_turn_summary is per turn, so
        // fall back to executions recorded in the event stream.
        tool_calls,
    }
}

fn entries(root: &Path) -> io::Result<Vec<Entry>> {
    let dirs = match fs::read_dir(root) {
        Ok(dirs) => dirs,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "could not read Gev sessions root {}: {error}",
                    root.display()
                ),
            ));
        }
    };
    let mut entries = Vec::new();
    for dir in dirs {
        let dir = dir?;
        let path = dir.path();
        if dir.file_type()?.is_dir() && path.join(EVENTS).is_file() {
            entries.push(read_entry(path));
        }
    }
    Ok(entries)
}

/// Write one NDJSON object per recording, most recently started first.
pub fn write_list(
    mut output: impl Write,
    override_root: Option<&Path>,
    limit: Option<usize>,
) -> io::Result<()> {
    let mut entries = entries(&sessions_root(override_root)?)?;
    entries.sort_by_cached_key(|entry| {
        (
            std::cmp::Reverse(entry.started_at.as_deref().and_then(timestamp)),
            entry.id.clone(),
            entry.path.clone(),
        )
    });
    for entry in entries.into_iter().take(limit.unwrap_or(usize::MAX)) {
        serde_json::to_writer(&mut output, &entry)?;
        output.write_all(b"\n")?;
    }
    Ok(())
}

/// Resolve an existing path or a prefix of a session ID or directory name to its event file.
pub fn export_input(input: &Path, override_root: Option<&Path>) -> io::Result<PathBuf> {
    match input.metadata() {
        Ok(metadata) if metadata.is_dir() => {
            let file = input.join(EVENTS);
            if !file.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "gev session directory {} has no events.jsonl file",
                        input.display()
                    ),
                ));
            }
            return Ok(file);
        }
        Ok(_) => return Ok(input.to_owned()),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
            if !matches!(input.components().next(), Some(Component::Normal(name)) if name == input.as_os_str())
            {
                return Err(error);
            }
        }
    }
    let root = sessions_root(override_root)?;
    let Some(prefix) = input.to_str() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a UTF-8 Gev session prefix",
        ));
    };
    let mut matching: Vec<_> = entries(&root)?
        .into_iter()
        .filter(|entry| {
            entry.id.starts_with(prefix)
                || entry
                    .path
                    .file_name()
                    .is_some_and(|name| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
        })
        .collect();
    match matching.as_mut_slice() {
        [entry] => Ok(entry.path.join(EVENTS)),
        [] => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "no Gev session matches prefix '{prefix}' in {}",
                root.display()
            ),
        )),
        many => {
            many.sort_unstable_by(|a, b| a.id.cmp(&b.id).then_with(|| a.path.cmp(&b.path)));
            let matches = many
                .iter()
                .map(|entry| {
                    let name = entry.path.file_name().unwrap_or_default();
                    format!("{} ({})", entry.id, name.to_string_lossy())
                })
                .collect::<Vec<_>>();
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Gev session prefix '{prefix}' is ambiguous, matches {}",
                    matches.join(", ")
                ),
            ))
        }
    }
}

const CODEX_TITLE_LIMIT: usize = 80;
const CODEX_SCAN_LINES: usize = 8192;

#[derive(Serialize)]
struct CodexEntry {
    id: String,
    path: PathBuf,
    title: Option<String>,
    started_at: Option<String>,
    cwd: Option<String>,
    #[serde(skip)]
    aliases: Vec<String>,
}

fn codex_sessions_root(override_root: Option<&Path>) -> io::Result<PathBuf> {
    if let Some(root) = override_root {
        return std::path::absolute(root);
    }
    if let Ok(root) = std::env::var("CODEX_HOME") {
        let root = root.trim();
        if !root.is_empty() {
            return std::path::absolute(PathBuf::from(root).join("sessions"));
        }
    }
    let home = crate::app_data::resolve_home(|name| std::env::var_os(name))
        .or_else(std::env::home_dir)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "could not resolve ~/.codex/sessions",
            )
        })?;
    std::path::absolute(home.join(".codex").join("sessions"))
}

fn codex_rollout_name(name: &str) -> bool {
    name.starts_with("rollout-") && name.ends_with(".jsonl")
}

fn collect_codex_rollouts(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    budget: &mut usize,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        if *budget == 0 {
            return Err(io::Error::other("codex sessions scan limit exceeded"));
        }
        *budget -= 1;
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_codex_rollouts(root, &path, out, budget)?;
        } else if file_type.is_file() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !codex_rollout_name(name) {
                continue;
            }
            if entry.metadata().map(|meta| meta.len()).unwrap_or(0) == 0 {
                continue;
            }
            if path.starts_with(root) {
                out.push(path);
            }
        }
    }
    Ok(())
}

fn codex_rollout_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let metadata = match root.metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "could not read Codex sessions root {}: {error}",
                    root.display()
                ),
            ));
        }
    };
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Codex sessions root is not a directory: {}", root.display()),
        ));
    }
    let mut files = Vec::new();
    let mut budget = 16384usize;
    collect_codex_rollouts(root, root, &mut files, &mut budget).map_err(|error| {
        if error.to_string() == "codex sessions scan limit exceeded" {
            error
        } else {
            io::Error::new(
                error.kind(),
                format!(
                    "could not read Codex sessions root {}: {error}",
                    root.display()
                ),
            )
        }
    })?;
    files.sort();
    files.dedup();
    Ok(files)
}

fn codex_title(text: &str) -> Option<String> {
    let first_line = text.lines().next().unwrap_or(text);
    let normalized = crate::session::single_line_title(first_line);
    if normalized.is_empty() {
        return None;
    }
    let count = normalized.chars().count();
    if count <= CODEX_TITLE_LIMIT {
        return Some(normalized);
    }
    let mut short: String = normalized
        .chars()
        .take(CODEX_TITLE_LIMIT.saturating_sub(1))
        .collect();
    short.push('…');
    Some(short)
}

fn codex_uuid(name: &str) -> Option<String> {
    const HYPHENS: [usize; 4] = [8, 13, 18, 23];
    let bytes = name.as_bytes();
    if bytes.len() < 36 {
        return None;
    }
    for start in 0..=bytes.len() - 36 {
        let segment = &bytes[start..start + 36];
        if !(0..36).all(|i| {
            if HYPHENS.contains(&i) {
                segment[i] == b'-'
            } else {
                segment[i].is_ascii_hexdigit()
            }
        }) {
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

fn read_codex_entry(path: PathBuf) -> CodexEntry {
    let mut id = None;
    let mut session_id = None;
    let mut started_at = None;
    let mut fallback_started = None;
    let mut cwd = None;
    let mut title = None;
    let mut fallback_title = None;
    let mut saw_turn_context = false;
    if let Ok(file) = File::open(&path) {
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        let mut count = 0;
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line).ok().unwrap_or(0) == 0 {
                break;
            }
            count += 1;
            let trimmed = line.strip_suffix(b"\n").unwrap_or(&line);
            let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
            let Ok(row) = serde_json::from_slice::<serde_json::Value>(trimmed) else {
                if count >= CODEX_SCAN_LINES {
                    break;
                }
                continue;
            };
            let row_timestamp = row["timestamp"]
                .as_str()
                .or_else(|| row["ts"].as_str())
                .filter(|raw| timestamp(raw).is_some());
            if started_at.is_none() {
                if let Some(ts) = row_timestamp {
                    if fallback_started.is_none() {
                        fallback_started = Some(ts.to_owned());
                    }
                }
            }
            let payload = &row["payload"];
            match row["type"].as_str().unwrap_or("") {
                "session_meta" => {
                    if let Some(value) = payload["id"].as_str().filter(|value| !value.is_empty()) {
                        id.get_or_insert_with(|| value.to_owned());
                    }
                    if let Some(value) = payload["session_id"]
                        .as_str()
                        .filter(|value| !value.is_empty())
                    {
                        session_id.get_or_insert_with(|| value.to_owned());
                    }
                    if let Some(value) = payload["timestamp"]
                        .as_str()
                        .filter(|raw| timestamp(raw).is_some())
                    {
                        started_at.get_or_insert_with(|| value.to_owned());
                    }
                    if let Some(value) = row_timestamp {
                        started_at.get_or_insert_with(|| value.to_owned());
                    }
                    if cwd.is_none() {
                        cwd = payload["cwd"]
                            .as_str()
                            .filter(|text| !text.is_empty())
                            .map(str::to_owned);
                    }
                }
                "turn_context" => {
                    saw_turn_context = true;
                    if cwd.is_none() {
                        cwd = payload["cwd"]
                            .as_str()
                            .filter(|text| !text.is_empty())
                            .map(str::to_owned);
                    }
                }
                "response_item" => {
                    if payload["type"].as_str() == Some("message")
                        && payload["role"].as_str() == Some("user")
                    {
                        if let Some(text) = super::gev::user_message_text(&payload["content"]) {
                            let text = text.trim();
                            if !text.is_empty() && title.is_none() {
                                if !super::semantic::is_injected_text(text) {
                                    title = codex_title(text);
                                } else if fallback_title.is_none() {
                                    fallback_title = codex_title(text);
                                }
                            }
                        }
                    }
                }
                "compacted" if title.is_none() => {
                    for item in payload["replacement_history"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        if item["type"].as_str() == Some("message")
                            && item["role"].as_str() == Some("user")
                        {
                            if let Some(text) = super::gev::user_message_text(&item["content"]) {
                                let text = text.trim();
                                if !text.is_empty() && title.is_none() {
                                    if !super::semantic::is_injected_text(text) {
                                        title = codex_title(text);
                                    } else if fallback_title.is_none() {
                                        fallback_title = codex_title(text);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            if title.is_some() && (cwd.is_some() || saw_turn_context || count >= 256) {
                break;
            }
            if count >= CODEX_SCAN_LINES {
                break;
            }
        }
    }
    if title.is_none() {
        title = fallback_title;
    }
    if started_at.is_none() {
        started_at = fallback_started;
    }
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    let filename = filename.as_str();
    let fallback_id = codex_uuid(filename).unwrap_or_else(|| filename.to_owned());
    let mut aliases = Vec::new();
    for value in [&id, &session_id] {
        if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
            if !aliases.iter().any(|existing| existing == value) {
                aliases.push(value.to_owned());
            }
        }
    }
    CodexEntry {
        id: id.or(session_id).unwrap_or(fallback_id),
        path,
        title,
        started_at,
        cwd,
        aliases,
    }
}

fn codex_entries(root: &Path) -> io::Result<Vec<CodexEntry>> {
    let files = codex_rollout_files(root)?;
    Ok(files.into_iter().map(read_codex_entry).collect())
}

/// Write one NDJSON object per Codex rollout, most recently started first.
pub fn write_codex_list(
    mut output: impl Write,
    override_root: Option<&Path>,
    limit: Option<usize>,
) -> io::Result<()> {
    let mut entries = codex_entries(&codex_sessions_root(override_root)?)?;
    entries.sort_by_cached_key(|entry| {
        (
            std::cmp::Reverse(entry.started_at.as_deref().and_then(timestamp)),
            entry.id.clone(),
            entry.path.clone(),
        )
    });
    for entry in entries.into_iter().take(limit.unwrap_or(usize::MAX)) {
        serde_json::to_writer(&mut output, &entry)?;
        output.write_all(b"\n")?;
    }
    Ok(())
}

/// Resolve an existing Codex rollout path or a session-id/rollout-filename prefix.
pub fn codex_export_input(input: &Path, override_root: Option<&Path>) -> io::Result<PathBuf> {
    match input.metadata() {
        Ok(metadata) if metadata.is_file() => return Ok(input.to_owned()),
        Ok(_) => return Ok(input.to_owned()),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
            if !matches!(input.components().next(), Some(Component::Normal(name)) if name == input.as_os_str())
            {
                return Err(error);
            }
        }
    }
    let root = codex_sessions_root(override_root)?;
    let Some(prefix) = input.to_str() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a UTF-8 Codex session prefix",
        ));
    };
    let mut matching: Vec<_> = codex_entries(&root)?
        .into_iter()
        .filter(|entry| {
            entry.id.starts_with(prefix)
                || entry.aliases.iter().any(|alias| alias.starts_with(prefix))
                || entry
                    .path
                    .file_name()
                    .is_some_and(|name| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
        })
        .collect();
    match matching.as_mut_slice() {
        [entry] => Ok(entry.path.clone()),
        [] => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "no Codex session matches prefix '{prefix}' in {}",
                root.display()
            ),
        )),
        many => {
            many.sort_unstable_by(|a, b| a.id.cmp(&b.id).then_with(|| a.path.cmp(&b.path)));
            let matches = many
                .iter()
                .map(|entry| {
                    let name = entry.path.file_name().unwrap_or_default();
                    format!("{} ({})", entry.id, name.to_string_lossy())
                })
                .collect::<Vec<_>>();
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Codex session prefix '{prefix}' is ambiguous, matches {}",
                    matches.join(", ")
                ),
            ))
        }
    }
}
