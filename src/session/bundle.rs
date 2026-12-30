//! Standalone gev transcript and its linked recording evidence.

mod stats;
mod tools;

use super::markdown::{inline_code, observed, write_fenced};
use super::model::digest;
use super::semantic::{Content, Role, Text};
use super::{gev, parse_recorded_timestamp, Kind, Observation, RoundResource, Session};
use serde::Serialize;
use serde_json::{json, Value};
use stats::{context_summary, round_window, seconds, window, TurnStats, Usage};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, UtcOffset};
use tools::{retrieval_query, round_calls, CallEvidence, CallIndex};

const COMMAND_CHARS: usize = 60;
const RESULT_LINES: usize = 3;
const RESULT_CHARS: usize = 600;

/// Files with bundle-relative paths and final bytes, ready for a destination.
#[derive(Default)]
pub struct Bundle {
    files: Vec<(String, Vec<u8>)>,
}

impl Bundle {
    pub fn files(&self) -> &[(String, Vec<u8>)] {
        &self.files
    }

    pub fn write_new(&self, destination: &Path) -> io::Result<PathBuf> {
        let root = std::path::absolute(destination)?;
        fs::create_dir(&root).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Cannot create {}: {error}", root.display()),
            )
        })?;

        let mut directories = Vec::new();
        let mut files = Vec::new();
        let result = (|| {
            for (path, bytes) in &self.files {
                let target = root.join(path);
                if let Some(parent) = target.parent().filter(|&parent| parent != root) {
                    if !directories.iter().any(|directory| directory == parent) {
                        fs::create_dir(parent)?;
                        directories.push(parent.to_owned());
                    }
                }
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                files.push(target);
                file.write_all(bytes)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            for path in files {
                let _ = fs::remove_file(path);
            }
            for path in directories {
                let _ = fs::remove_dir(path);
            }
            let _ = fs::remove_dir(&root);
            return Err(error);
        }
        Ok(root)
    }
}

#[derive(Serialize)]
struct Item {
    id: String,
    kind: &'static str,
    path: String,
    bytes: usize,
    lines: usize,
    sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
}

type SourceIds = Option<BTreeMap<&'static str, Vec<Value>>>;

#[derive(Serialize)]
struct RoundIndex {
    address: String,
    source_ids: SourceIds,
    system: Option<String>,
}

#[derive(Default)]
struct Export {
    bundle: Bundle,
    items: Vec<Item>,
    systems: HashMap<String, String>,
    rounds: Vec<RoundIndex>,
    calls: Vec<CallIndex>,
}

impl Export {
    fn spill(
        &mut self,
        path: String,
        kind: &'static str,
        bytes: Vec<u8>,
        exit_code: Option<i64>,
        duration_ms: Option<u64>,
    ) {
        self.items.push(Item {
            id: path
                .rsplit('/')
                .next()
                .unwrap_or(&path)
                .rsplit_once('.')
                .map_or(path.as_str(), |(stem, _)| stem)
                .into(),
            kind,
            bytes: bytes.len(),
            lines: line_count(&bytes),
            sha256: digest(&bytes),
            path: path.clone(),
            exit_code,
            duration_ms,
        });
        self.bundle.files.push((path, bytes));
    }

    fn system(&mut self, request: Option<&Value>) -> String {
        let messages = request
            .and_then(|request| request["messages"].as_array())
            .map(|messages| {
                messages
                    .iter()
                    .filter(|message| {
                        matches!(message["role"].as_str(), Some("system" | "developer"))
                    })
                    .map(|message| (&message["role"], &message["content"]))
                    .collect::<Vec<_>>()
            });
        let tools = request
            .and_then(|request| request.get("tools"))
            .filter(|tools| !tools.is_null() && !tools.as_array().is_some_and(Vec::is_empty));
        let hash = digest(&serde_json::to_vec(&(&messages, tools)).expect("JSON system payload"));
        if let Some(path) = self.systems.get(&hash) {
            return path.clone();
        }
        let version = self.systems.len() + 1;
        let path = if version == 1 {
            "system.md".into()
        } else {
            format!("system-v{version}.md")
        };
        self.systems.insert(hash, path.clone());
        self.spill(
            path.clone(),
            "system",
            system_document(messages, tools).into_bytes(),
            None,
            None,
        );
        path
    }
}

fn line_count(bytes: &[u8]) -> usize {
    let newlines = bytes
        .iter()
        .enumerate()
        .filter(|&(index, &byte)| {
            byte == b'\n' || (byte == b'\r' && bytes.get(index + 1) != Some(&b'\n'))
        })
        .count();
    newlines
        + usize::from(
            bytes
                .last()
                .is_some_and(|byte| !matches!(byte, b'\r' | b'\n')),
        )
}

fn text_content(text: &Text<'_>) -> Option<String> {
    text.parts
        .as_ref()
        .map(|parts| parts.join("\n"))
        .filter(|text| !text.is_empty())
}

fn source_ids<'a>(
    session: &Session,
    records: impl IntoIterator<Item = &'a Observation>,
) -> SourceIds {
    let mut ids: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for record in records {
        let row = session
            .raw_record_value(record.line)
            .unwrap_or(&Value::Null);
        for key in [
            "record_seq",
            "event_seq",
            "seq",
            "event_id",
            "turn_id",
            "request_id",
            "response_id",
            "tool_call_id",
            "call_id",
            "provider_call_id",
            "invocation_id",
            "execution_id",
            "dispatch_id",
            "retrieval_id",
            "origin_turn",
            "origin_request",
        ] {
            let value = record.native.get(key).or_else(|| row.get(key));
            if let Some(value) = value.filter(|value| {
                value.as_str().is_some_and(|id| !id.is_empty()) || value.is_number()
            }) {
                let values = ids.entry(key).or_default();
                if !values.contains(value) {
                    values.push(value.clone());
                }
            }
        }
    }
    (!ids.is_empty()).then_some(ids)
}

fn sidecar(session: &Session, recording: &Path, record: &Observation) -> Option<Value> {
    let row = session.raw_record_value(record.line)?;
    let bytes = gev::sidecar(recording, row)?;
    if row["sha256"]
        .as_str()
        .is_some_and(|hash| digest(&bytes) != hash)
    {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn system_document(messages: Option<Vec<(&Value, &Value)>>, tools: Option<&Value>) -> String {
    let mut document = String::from("# System prompt\n\n");
    let Some(messages) = messages else {
        document.push_str("System prompt unavailable.\n");
        return document;
    };
    let mut has_system = false;
    for (role, content) in messages {
        let body = match content {
            Value::String(text) => Cow::Borrowed(text.as_str()),
            Value::Null => continue,
            Value::Array(parts) if parts.is_empty() => continue,
            value => Cow::Owned(serde_json::to_string_pretty(value).expect("JSON value")),
        };
        if !body.is_empty() {
            has_system = true;
            if role == "developer" {
                document.push_str("## Developer instructions\n\n");
            }
            write_fenced(&mut document, &body, "text");
        }
    }
    if !has_system {
        document.push_str("System prompt is empty.\n\n");
    }
    document.push_str("## Tools\n\n");
    if let Some(tools) = tools {
        write_fenced(
            &mut document,
            &serde_json::to_string_pretty(tools).expect("JSON value"),
            "json",
        );
    } else {
        document.push_str("No tools recorded.\n");
    }
    document
}

fn link(path: &str) -> String {
    let label = path.rsplit('/').next().unwrap_or(path);
    let (address, _) = label.rsplit_once('.').unwrap_or((label, ""));
    format!("[{address}]({path})")
}

fn timestamp(record: &Observation) -> Option<OffsetDateTime> {
    parse_recorded_timestamp(record.observed_at.as_deref()?)
}

fn elapsed(start: OffsetDateTime, end: OffsetDateTime) -> Option<u128> {
    u128::try_from((end - start).whole_milliseconds()).ok()
}

fn request_records<'a>(
    round: RoundResource<'a>,
    event: &'static str,
) -> impl Iterator<Item = &'a Observation> {
    round
        .model()
        .records()
        .iter()
        .filter(move |record| record.event == event)
}

fn plural(count: usize, singular: &str) -> String {
    format!("{count} {singular}{}", if count == 1 { "" } else { "s" })
}

/// Render one imported gev recording. The recording path locates its sidecars.
pub fn render(session: &Session, recording: &Path) -> Bundle {
    let access = session.access();
    let mut export = Export::default();
    let mut body = String::new();
    let mut usage = Usage::default();
    let mut peak = None;
    let mut previous_system = None;
    let start_row = session
        .records
        .iter()
        .find(|record| record.event == "session_start")
        .and_then(|record| session.raw_record_value(record.line));
    let end_row = session
        .records
        .iter()
        .rev()
        .find(|record| record.event == "session_end")
        .and_then(|record| session.raw_record_value(record.line));
    let mut turns: BTreeMap<usize, Vec<RoundResource<'_>>> = BTreeMap::new();
    let turn_count = access.turns().count();
    for round in access.rounds() {
        turns
            .entry(
                round
                    .parent_turn()
                    .map_or(turn_count + 1, |turn| turn.number()),
            )
            .or_default()
            .push(round);
    }

    for (turn, rounds) in &turns {
        let mut stats = TurnStats::default();
        let mut turn_usage = Usage::default();
        let parent = rounds[0].parent_turn();
        let turn_start = parent
            .and_then(|turn| {
                turn.records()
                    .iter()
                    .find(|record| record.event == "turn_start")
            })
            .and_then(|record| session.raw_record_value(record.line));
        let mut context_window = turn_start
            .and_then(window)
            .or_else(|| start_row.and_then(window));
        for (index, &round) in rounds.iter().enumerate() {
            let number = index + 1;
            let address = format!("t{turn}-r{number}");
            writeln!(body, "## Turn {turn} · Round {number}\n").unwrap();
            let Content::Model(model) = round.model().content() else {
                unreachable!("round model")
            };
            if index == 0 {
                let user = turn_start
                    .and_then(gev::user_question)
                    .map(str::to_owned)
                    .or_else(|| {
                        model
                            .inputs
                            .iter()
                            .rev()
                            .filter(|message| message.role == Role::User)
                            .find_map(|message| text_content(&message.body))
                    });
                if let Some(user) = user {
                    writeln!(body, "\u{f007} **User:** {user}\n").unwrap();
                }
            }
            let request = request_records(round, "request_start")
                .last()
                .and_then(|record| sidecar(session, recording, record));
            let system = request
                .as_ref()
                .filter(|request| request["messages"].is_array())
                .map(|request| export.system(Some(request)));
            if let Some(path) = &system {
                if previous_system
                    .as_ref()
                    .is_some_and(|previous| previous != path)
                {
                    writeln!(body, "{}\n", link(path)).unwrap();
                }
                previous_system = system.clone();
            }
            export.rounds.push(RoundIndex {
                address: address.clone(),
                source_ids: source_ids(session, round.model().records()),
                system,
            });

            let executions: Vec<_> = round.executions().collect();
            let mut answers = Vec::new();
            for message in model.outputs {
                if let Some(text) = text_content(&message.body) {
                    match message.role {
                        Role::Commentary => writeln!(body, "\u{f4be} **Agent:** {text}\n").unwrap(),
                        Role::Assistant
                            if executions
                                .iter()
                                .any(|call| retrieval_query(*call) == Some(text.as_str())) => {}
                        Role::Assistant if !executions.is_empty() => {
                            writeln!(body, "\u{f4be} **Agent:** {text}\n").unwrap()
                        }
                        Role::Assistant | Role::FinalAnswer => answers.push(text),
                        _ => {}
                    }
                }
            }
            let response_end = request_records(round, "request_end").last();
            let response = response_end.and_then(|record| sidecar(session, recording, record));
            let mut thinking = model
                .reasoning
                .iter()
                .filter_map(text_content)
                .collect::<Vec<_>>()
                .join("\n\n");
            if thinking.is_empty() {
                // Classic gev responses carried reasoning in the same payload
                // as the answer, before it was projected as its own occurrence.
                if let Some(text) = response
                    .as_ref()
                    .and_then(|response| response["reasoning"].as_str())
                {
                    thinking.push_str(text);
                }
            }
            if !thinking.is_empty() {
                let path = format!("narration/{address}-thinking.md");
                writeln!(body, "**Thinking:** {}\n", link(&path)).unwrap();
                export.spill(path, "thinking", thinking.into_bytes(), None, None);
            }

            let command_ends = executions.iter().flat_map(|call| call.commands()).chain(
                round
                    .standalone_activities()
                    .filter(|activity| activity.kind() == &Kind::Command),
            );
            let end = request_records(round, "request_end")
                .filter_map(timestamp)
                .chain(
                    command_ends
                        .flat_map(|command| command.records())
                        .filter(|record| record.event == "execution_end")
                        .filter_map(timestamp),
                )
                .max();
            let start = request_records(round, "request_start").find_map(timestamp);
            let round_elapsed = start.zip(end).and_then(|(start, end)| elapsed(start, end));
            let calls = round_calls(session, response_end, response.as_ref(), executions);
            export.tools(&mut body, session, recording, Some(&address), calls);
            for answer in answers {
                writeln!(body, "{answer}\n").unwrap();
            }

            let round_usage = round.usage_value().map(Usage::recorded).unwrap_or_default();
            context_window = round_window(round).or(context_window);
            if let Some(input) = round_usage.input {
                if peak.is_none_or(|(previous, known_window): (u64, Option<u64>)| {
                    input > previous || (input == previous && known_window.is_none())
                }) {
                    peak = Some((input, context_window));
                }
            }
            turn_usage.add(&round_usage);
            writeln!(
                body,
                "{}\n",
                stats.line(&round_usage, context_window, index == 0, round_elapsed)
            )
            .unwrap();
        }
        if let Some(turn_end) = parent
            .and_then(|turn| {
                turn.records()
                    .iter()
                    .rev()
                    .find(|record| record.event == "turn_end")
            })
            .and_then(|record| session.raw_record_value(record.line))
        {
            turn_usage.prefer(Usage::recorded(&turn_end["usage"]));
        }
        usage.add(&turn_usage);
    }

    let unassociated: Vec<_> = access
        .executions()
        .filter(|call| call.round_id().is_none())
        .collect();
    if !unassociated.is_empty() {
        body.push_str("## Unassociated tool calls\n\n");
        export.tools(
            &mut body,
            session,
            recording,
            None,
            unassociated
                .into_iter()
                .map(CallEvidence::Execution)
                .collect(),
        );
    }
    if export.systems.is_empty() {
        export.system(None);
    }
    if let Some(row) = end_row {
        usage.prefer(Usage::recorded(&row["usage"]));
    }
    let title = session.resolved_title();
    let id = session.native_id();
    let span = session.recorded_span();
    let session_bound = |event: &str| {
        session
            .records
            .iter()
            .find(|record| record.event == event)
            .and_then(timestamp)
    };
    let (started, duration) = session_bound("session_start")
        .or_else(|| span.map(|span| span.start))
        .map_or(("?".into(), "?".into()), |start| {
            let cst = UtcOffset::from_hms(8, 0, 0).expect("CST offset");
            (
                observed(start.to_offset(cst), true),
                session_bound("session_end")
                    .or_else(|| span.and_then(|span| span.end))
                    .and_then(|end| elapsed(start, end))
                    .map_or("?".into(), seconds),
            )
        });
    let request_field = |field: &str| {
        start_row
            .and_then(|row| row[field].as_str())
            .or_else(|| {
                session
                    .activities
                    .iter()
                    .flat_map(|activity| &activity.records)
                    .filter(|record| record.event == "request_start")
                    .find_map(|record| session.raw_record_value(record.line)?[field].as_str())
            })
            .unwrap_or("?")
    };
    let mut transcript = format!(
        "# {}\n\ngev · Session {} · Started {started} CST · Duration {duration}\n\n{} | {} · {} · {} · {}",
        title.text().unwrap_or("Session").lines().collect::<Vec<_>>().join(" "),
        id.map_or("?".into(), inline_code), request_field("provider"), request_field("model"),
        plural(turn_count + usize::from(turns.contains_key(&(turn_count + 1))), "turn"), plural(export.rounds.len(), "round"), plural(export.calls.len(), "tool call"),
    );
    let usage_line = usage.summary();
    if !usage_line.is_empty() {
        write!(transcript, "\\\n{usage_line}").unwrap();
    }
    if let Some((input, window)) = peak {
        write!(transcript, "\\\n{}", context_summary(input, window)).unwrap();
    }
    transcript.push_str("\n\n[system](system.md) · [manifest](manifest.json)\n");
    if !body.is_empty() {
        transcript.push('\n');
        transcript.push_str(body.trim_end_matches('\n'));
        transcript.push('\n');
    }
    let manifest = json!({
        "schema": "transcript-bundle/0", "harness": "gev", "session": id, "title": title.text(),
        "inline_limits": { "command_chars": COMMAND_CHARS, "command_lines": 1, "result_chars": RESULT_CHARS, "result_lines": RESULT_LINES },
        "items": export.items, "rounds": export.rounds, "calls": export.calls,
    });
    let mut manifest = serde_json::to_vec_pretty(&manifest).expect("JSON manifest");
    manifest.push(b'\n');
    export
        .bundle
        .files
        .push(("transcript.md".into(), transcript.into_bytes()));
    export.bundle.files.push(("manifest.json".into(), manifest));
    export.bundle
}
