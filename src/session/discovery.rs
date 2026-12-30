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
        // History can be compacted, and last_turn_summary is per turn.
        tool_calls: meta.tool_calls.or(state.tool_calls),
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
