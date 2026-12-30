//! Standalone gev transcript and its linked recording evidence.

mod capture;
mod ndjson;
mod saved;
mod slice;
mod stats;
mod tools;

use super::markdown::{inline_code, observed, write_fenced};
use super::model::digest;
use super::semantic::{Content, Role, Text};
use super::{
    gev, parse_recorded_timestamp, read_recording, Ingestor, Kind, Observation, RoundResource,
    Session, TurnState,
};
pub(super) use capture::Payloads;
use capture::{FidelityNote, Unavailable};
use saved::SavedSession;
use serde::Serialize;
use serde_json::{json, Value};
use slice::Errors;
pub use slice::{Only, Slice};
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fidelity_notes: Vec<FidelityNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer_source: Option<&'static str>,
}

#[derive(Default)]
struct Export {
    bundled: bool,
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
    collect_ids(records.into_iter().map(|record| {
        (
            Some(record),
            session
                .raw_record_value(record.line)
                .unwrap_or(&Value::Null),
        )
    }))
}

fn line_source_ids(session: &Session, lines: impl IntoIterator<Item = usize>) -> SourceIds {
    collect_ids(
        lines
            .into_iter()
            .filter_map(|line| Some((None, session.raw_record_value(line)?))),
    )
}

fn collect_ids<'a>(
    rows: impl IntoIterator<Item = (Option<&'a Observation>, &'a Value)>,
) -> SourceIds {
    let mut ids: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (record, row) in rows {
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
            let value = record
                .and_then(|record| record.native.get(key))
                .or_else(|| row.get(key));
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
    let address = address
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    let mut destination = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            destination.push(char::from(byte));
        } else {
            write!(destination, "%{byte:02X}").unwrap();
        }
    }
    format!("[{address}]({destination})")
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

/// Import one gev recording, verifying its sidecars before semantic reduction.
pub fn read(recording: &Path) -> io::Result<Bundle> {
    read_bundle(recording, &Slice::default())
}

pub fn read_bundle(recording: &Path, slice: &Slice) -> io::Result<Bundle> {
    let (session, saved, payloads) = read_verified(recording)?;
    Ok(render_markdown(&session, &saved, &payloads, slice, true)?.into_bundle())
}

pub fn read_markdown(recording: &Path, slice: &Slice) -> io::Result<String> {
    let (session, saved, payloads) = read_verified(recording)?;
    Ok(render_markdown(&session, &saved, &payloads, slice, false)?.transcript)
}

pub fn read_ndjson(recording: &Path, slice: &Slice) -> io::Result<String> {
    let (session, saved, payloads) = read_verified(recording)?;
    ndjson::render(&session, &saved, &payloads, slice)
}

fn read_verified(recording: &Path) -> io::Result<(Session, SavedSession, Payloads)> {
    let recording = recording.canonicalize()?;
    let mut reader = Ingestor::new_complete("gev", &recording)?;
    reader.bundle_payloads = Some(Payloads::default());
    read_recording(&mut reader, &recording)?;
    reader.finish_tail();
    let payloads = reader
        .bundle_payloads
        .take()
        .expect("bundle payload capture");
    let session = reader.finish();
    let saved = SavedSession::read(&session, &recording);
    Ok((session, saved, payloads))
}

/// Render from an imported gev snapshot. Reapply its captured events with
/// verified sidecars so unavailable evidence cannot enter the bundle model.
pub fn render(session: &Session, recording: &Path) -> Bundle {
    let recording = std::path::absolute(recording).unwrap_or_else(|_| recording.to_owned());
    let saved = SavedSession::read(session, &recording);
    let mut payloads = Payloads::default();
    if session.raw_records.is_empty() {
        return render_full(session, &saved, &payloads);
    }
    let mut verified = Session {
        source: session.source.clone(),
        ..Session::default()
    };
    for (&line, row) in &session.raw_records {
        let bytes = payloads.verify(line, row, gev::sidecar(&recording, row));
        gev::read(&mut verified, bytes, line, row);
    }
    verified.raw_records.clone_from(&session.raw_records);
    gev::finish(&mut verified);
    render_full(&verified, &saved, &payloads)
}

fn render_full(session: &Session, saved: &SavedSession, payloads: &Payloads) -> Bundle {
    render_markdown(session, saved, payloads, &Slice::default(), true)
        .expect("an unfiltered export has no addresses to validate")
        .into_bundle()
}

struct Markdown {
    transcript: String,
    evidence: Bundle,
    manifest: Vec<u8>,
}

impl Markdown {
    fn into_bundle(mut self) -> Bundle {
        self.evidence
            .files
            .push(("transcript.md".into(), self.transcript.into_bytes()));
        self.evidence
            .files
            .push(("manifest.json".into(), self.manifest));
        self.evidence
    }
}

fn final_round(round: RoundResource<'_>, response: Option<&Value>) -> bool {
    if response.is_some_and(|payload| payload["partial"] == true) {
        return false;
    }
    let end = request_records(round, "request_end").last();
    let outcome = end.and_then(|end| end.native.get("outcome")?.as_str());
    if matches!(
        outcome,
        Some("error" | "failed" | "cancelled" | "canceled" | "interrupted")
    ) {
        return false;
    }
    let finish_reason = end
        .and_then(|end| end.native.get("finish_reason")?.as_str())
        .or_else(|| response.and_then(|payload| payload["native"]["finish_reason"].as_str()));
    if finish_reason == Some("tool_calls") || round.executions().next().is_some() {
        return false;
    }
    match round.parent_turn().map(|turn| turn.state()) {
        Some(TurnState::Completed) => true,
        Some(TurnState::Failed | TurnState::Interrupted) => false,
        _ => {
            finish_reason == Some("stop")
                || (finish_reason.is_none() && outcome == Some("completed"))
        }
    }
}

fn group_rounds(session: &Session) -> (usize, BTreeMap<usize, Vec<RoundResource<'_>>>) {
    let access = session.access();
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
    (turn_count, turns)
}

fn saved_answer_round<'a>(
    turns: &BTreeMap<usize, Vec<RoundResource<'a>>>,
    saved: &SavedSession,
    payloads: &Payloads,
) -> Option<&'a str> {
    // last_answer survives later errors. Resolve one terminal round in the
    // saved snapshot rather than backfilling each gap in the recording.
    saved.last_answer.as_ref().and_then(|_| {
        turns
            .values()
            .rev()
            .filter_map(|rounds| rounds.last())
            .find(|&&round| {
                let response = request_records(round, "request_end")
                    .last()
                    .and_then(|end| payloads.responses.get(&end.line));
                !saved
                    .turns
                    .zip(round.turn().and_then(|turn| turn.parse::<u64>().ok()))
                    .is_some_and(|(saved, recorded)| recorded > saved)
                    && final_round(round, response)
            })
            .map(RoundResource::id)
    })
}

struct Passage {
    text: String,
    lines: Vec<usize>,
}

impl Passage {
    fn new(text: String, line: usize) -> Self {
        Self {
            text,
            lines: vec![line],
        }
    }
}

#[derive(Default)]
struct RoundText {
    user: Option<Passage>,
    agent: Vec<Passage>,
    answers: Vec<Passage>,
    thinking: Option<Passage>,
    answer_source: Option<&'static str>,
}

struct RoundEvidence<'a> {
    request: Option<&'a Value>,
    response: Option<&'a Value>,
    end: Option<&'a Observation>,
    fidelity_notes: Vec<FidelityNote>,
    response_redacted: bool,
}

impl<'a> RoundEvidence<'a> {
    fn read(round: RoundResource<'a>, payloads: &'a Payloads) -> Self {
        let start = request_records(round, "request_start").last();
        let end = request_records(round, "request_end").last();
        let request = start.and_then(|record| payloads.requests.get(&record.line));
        let response = end.and_then(|record| payloads.responses.get(&record.line));
        let mut fidelity_notes = Vec::new();
        for (item, record) in [("Request payload", start), ("Response payload", end)] {
            let reason = record.map_or(Some(Unavailable::Missing), |record| {
                payloads.unavailable.get(&record.line).copied()
            });
            if let Some(reason) = reason {
                fidelity_notes.push(FidelityNote::new(item, reason));
            }
        }
        Self {
            request,
            response,
            end,
            fidelity_notes,
            response_redacted: end.and_then(|end| payloads.unavailable.get(&end.line))
                == Some(&Unavailable::Redacted),
        }
    }
}

fn turn_start(round: RoundResource<'_>) -> Option<&Observation> {
    round
        .parent_turn()?
        .records()
        .iter()
        .find(|record| record.event == "turn_start")
}

fn round_text(
    session: &Session,
    round: RoundResource<'_>,
    index: usize,
    last: bool,
    saved_answer_round: Option<&str>,
    saved: &SavedSession,
    evidence: &mut RoundEvidence<'_>,
) -> RoundText {
    let Content::Model(model) = round.model().content() else {
        unreachable!("round model")
    };
    let mut result = RoundText::default();
    if index == 0 {
        result.user = turn_start(round)
            .and_then(|record| {
                let question = gev::user_question(session.raw_record_value(record.line)?)?;
                Some(Passage::new(question.to_owned(), record.line))
            })
            .or_else(|| {
                model
                    .inputs
                    .iter()
                    .rev()
                    .filter(|message| message.role == Role::User)
                    .find_map(|message| {
                        Some(Passage::new(
                            text_content(&message.body)?,
                            message.body.line,
                        ))
                    })
            });
    }
    let executions: Vec<_> = round.executions().collect();
    for message in model.outputs {
        if let Some(text) = text_content(&message.body) {
            match message.role {
                Role::Commentary => result.agent.push(Passage::new(text, message.body.line)),
                Role::Assistant
                    if executions
                        .iter()
                        .any(|call| retrieval_query(*call) == Some(text.as_str())) => {}
                Role::Assistant if !executions.is_empty() => {
                    result.agent.push(Passage::new(text, message.body.line));
                }
                Role::Assistant | Role::FinalAnswer => {
                    result.answers.push(Passage::new(text, message.body.line))
                }
                _ => {}
            }
        }
    }
    if result.answers.is_empty() && last && final_round(round, evidence.response) {
        if evidence.response.is_some() {
            evidence.fidelity_notes.push(FidelityNote::new(
                "Final answer from response",
                Unavailable::NoContent,
            ));
        }
        if saved_answer_round == Some(round.id()) && !evidence.response_redacted {
            if let Some(answer) = &saved.last_answer {
                result.answers.push(Passage {
                    text: answer.clone(),
                    lines: Vec::new(),
                });
                result.answer_source = Some("state.json:last_answer");
            }
        }
    }
    let (parts, lines): (Vec<_>, Vec<_>) = model
        .reasoning
        .iter()
        .filter_map(|value| Some((text_content(value)?, value.line)))
        .unzip();
    let text = parts.join("\n\n");
    result.thinking = if text.is_empty() {
        // Classic responses record reasoning alongside the answer.
        evidence.response.and_then(|response| {
            let text = response["reasoning"]
                .as_str()
                .filter(|text| !text.is_empty())?;
            Some(Passage::new(text.to_owned(), evidence.end?.line))
        })
    } else {
        Some(Passage { text, lines })
    };
    result
}

fn render_markdown(
    session: &Session,
    saved: &SavedSession,
    payloads: &Payloads,
    slice: &Slice,
    bundled: bool,
) -> io::Result<Markdown> {
    let access = session.access();
    let mut export = Export {
        bundled,
        ..Export::default()
    };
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
    let (turn_count, turns) = group_rounds(session);
    slice.validate(&turns, turn_count)?;
    let saved_answer_round = saved_answer_round(&turns, saved, payloads);
    let errors = if slice.is_active() && slice.whole_round() {
        Errors::read(session, &turns)
    } else {
        Errors::default()
    };
    let mut exported_turns = 0;

    for (turn, rounds) in &turns {
        let mut stats = TurnStats::default();
        let mut turn_usage = Usage::default();
        let parent = rounds[0].parent_turn();
        let mut context_window = turn_start(rounds[0])
            .and_then(|record| session.raw_record_value(record.line))
            .and_then(window)
            .or_else(|| start_row.and_then(window));
        let mut emitted_turn = false;
        for (index, &round) in rounds.iter().enumerate() {
            let number = index + 1;
            let round_usage = round.usage_value().map(Usage::recorded).unwrap_or_default();
            context_window = round_window(round).or(context_window);
            if !slice.includes(*turn, number) {
                stats.line(&round_usage, context_window, index == 0, None);
                continue;
            }
            let mut evidence = RoundEvidence::read(round, payloads);
            let executions: Vec<_> = round.executions().collect();
            let calls = if slice.tools() {
                round_calls(session, evidence.end, evidence.response, executions.clone())
            } else {
                Vec::new()
            };
            let round_errors = errors.get(*turn, number);
            if slice.only == Some(Only::Failures)
                && round_errors.is_empty()
                && !calls.iter().any(CallEvidence::failed)
            {
                stats.line(&round_usage, context_window, index == 0, None);
                continue;
            }
            emitted_turn = true;
            let address = format!("t{turn}-r{number}");
            writeln!(body, "## Turn {turn} · Round {number}\n").unwrap();
            let text = if slice.narration() {
                round_text(
                    session,
                    round,
                    index,
                    number == rounds.len(),
                    saved_answer_round,
                    saved,
                    &mut evidence,
                )
            } else {
                RoundText::default()
            };
            if let Some(user) = text.user {
                writeln!(body, "\u{f007} **User:** {}\n", user.text).unwrap();
            }
            let system = evidence
                .request
                .filter(|_| bundled)
                .filter(|request| request["messages"].is_array())
                .map(|request| export.system(Some(request)));
            if let Some(path) = &system {
                if slice.whole_round()
                    && previous_system
                        .as_ref()
                        .is_some_and(|previous| previous != path)
                {
                    writeln!(body, "{}\n", link(path)).unwrap();
                }
                previous_system = system.clone();
            }
            for passage in text.agent {
                writeln!(body, "\u{f4be} **Agent:** {}\n", passage.text).unwrap();
            }
            if slice.whole_round() {
                for note in &evidence.fidelity_notes {
                    note.write(&mut body, "");
                }
                for error in round_errors {
                    error.write(&mut body);
                }
            }
            export.rounds.push(RoundIndex {
                address: address.clone(),
                source_ids: source_ids(session, round.model().records()),
                system,
                fidelity_notes: if slice.whole_round() {
                    evidence.fidelity_notes
                } else {
                    Vec::new()
                },
                answer_source: text.answer_source,
            });
            if let Some(thinking) = text.thinking {
                if bundled {
                    let path = format!("narration/{address}-thinking.md");
                    writeln!(body, "**Thinking:** {}\n", link(&path)).unwrap();
                    export.spill(path, "thinking", thinking.text.into_bytes(), None, None);
                } else {
                    let section = format!("{address}-thinking");
                    writeln!(
                        body,
                        "**Thinking:** [{section}](#{section})\n\n#### {section}\n\n{}\n",
                        thinking.text
                    )
                    .unwrap();
                }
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
            export.tools(&mut body, session, saved, payloads, Some(&address), calls);
            for answer in text.answers {
                writeln!(body, "{}\n", answer.text).unwrap();
            }

            if let Some(input) = round_usage.input {
                if peak.is_none_or(|(previous, known_window): (u64, Option<u64>)| {
                    input > previous || (input == previous && known_window.is_none())
                }) {
                    peak = Some((input, context_window));
                }
            }
            turn_usage.add(&round_usage);
            if slice.whole_round() {
                writeln!(
                    body,
                    "{}\n",
                    stats.line(&round_usage, context_window, index == 0, round_elapsed)
                )
                .unwrap();
            }
        }
        exported_turns += usize::from(emitted_turn);
        if let Some(turn_end) = parent
            .filter(|_| !slice.is_active())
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
    if slice.tools() && slice.unassociated() && !unassociated.is_empty() {
        body.push_str("## Unassociated tool calls\n\n");
        export.tools(
            &mut body,
            session,
            saved,
            payloads,
            None,
            unassociated
                .into_iter()
                .map(CallEvidence::Execution)
                .collect(),
        );
    }
    if bundled && !slice.is_active() {
        saved.write_context(&mut export, &mut body);
    }
    if bundled && export.systems.is_empty() {
        export.system(None);
    }
    if let Some(row) = end_row.filter(|_| !slice.is_active()) {
        usage.prefer(Usage::recorded(&row["usage"]));
    }
    let resolved_title = session.resolved_title();
    let title = session
        .metadata
        .title
        .text()
        .or(saved.title.as_deref())
        .or(resolved_title.text());
    let id = session.native_id().or(saved.id.as_deref());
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
        "# {}",
        title
            .unwrap_or("Session")
            .lines()
            .collect::<Vec<_>>()
            .join(" ")
    );
    if slice.whole_round() {
        let turns = if slice.is_active() {
            exported_turns
        } else {
            turn_count + usize::from(turns.contains_key(&(turn_count + 1)))
        };
        write!(
            transcript,
            "\n\ngev · Session {} · Started {started} CST · Duration {duration}\n\n{} | {} · {} · {} · {}",
            id.map_or("?".into(), inline_code), request_field("provider"), request_field("model"),
            plural(turns, "turn"), plural(export.rounds.len(), "round"), plural(export.calls.len(), "tool call"),
        ).unwrap();
    }
    let usage_line = usage.summary();
    if slice.whole_round() && !usage_line.is_empty() {
        write!(transcript, "\\\n{usage_line}").unwrap();
    }
    if let Some((input, window)) = peak.filter(|_| slice.whole_round()) {
        write!(transcript, "\\\n{}", context_summary(input, window)).unwrap();
    }
    if bundled {
        transcript.push_str("\n\n[system](system.md) · [manifest](manifest.json)\n");
    } else {
        transcript.push('\n');
    }
    if !body.is_empty() {
        transcript.push('\n');
        transcript.push_str(body.trim_end_matches('\n'));
        transcript.push('\n');
    }
    if !bundled {
        return Ok(Markdown {
            transcript,
            evidence: Bundle::default(),
            manifest: Vec::new(),
        });
    }
    let mut manifest = json!({
        "schema": "transcript-bundle/0", "harness": "gev", "session": id, "title": title,
        "inline_limits": { "command_chars": COMMAND_CHARS, "command_lines": 1, "result_chars": RESULT_CHARS, "result_lines": RESULT_LINES },
        "items": export.items, "rounds": export.rounds, "calls": export.calls,
    });
    if slice.is_active() {
        manifest["selection"] = slice.manifest();
    }
    let mut manifest = serde_json::to_vec_pretty(&manifest).expect("JSON manifest");
    manifest.push(b'\n');
    Ok(Markdown {
        transcript,
        evidence: export.bundle,
        manifest,
    })
}
