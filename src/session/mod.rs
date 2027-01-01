mod access;
pub mod bundle;
mod codex;
#[cfg(test)]
mod codex_tests;
#[cfg(test)]
mod content_tests;
pub mod discovery;
pub(crate) mod document;
pub(crate) mod flow;
pub(crate) mod gev;
pub(crate) mod group;
pub(crate) mod hierarchy;
pub(crate) mod live;
mod markdown;
mod model;
pub(crate) mod narration;
#[cfg(test)]
mod native_tests;
mod operations;
pub(crate) mod playback;
pub(crate) mod projection;
pub mod semantic;
#[cfg(test)]
mod shared_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transcript_tests;
pub use access::*;
pub(crate) use group::{owns_input, wall_projection, ActionGroup, InferenceGroup, WallProjection};
pub use hierarchy::{
    ExecutionResource, FinalAnswer, ResultConsumption, RoundChild, TurnCounts, TurnMessage,
    TurnOutcome, TurnResource, TurnState, UsageSummary,
};
pub use markdown::*;
#[allow(unused_imports)]
pub(crate) use markdown::{
    action_activity, action_content_with_expansion, action_content_with_settings,
    activity_content_with_expansion, activity_content_with_settings,
    execution_content_with_settings, grouped_activity, grouped_content,
    grouped_content_with_expansion, grouped_content_with_settings, round_content_with_expansion,
    round_content_with_settings, round_document_activity, session_content_with_settings,
    supplementary_content_with_expansion, supplementary_content_with_settings,
    supplementary_document, transcript_with_settings, turn_content_with_settings,
};
pub use model::*;
pub use operations::{
    ApprovalOperation, ApprovalState, CommandOperation, ExecutionOperation, ExecutionWrapper,
    GenericOperation, OperationArguments, OperationDetail, OperationIdentity, OperationKind,
    OperationResult, PollKind, PollOperation, Question, QuestionOperation, QuestionOption,
    QuestionState, SleepOperation, UnsupportedOperation, WriteOperation,
};
use serde_json::Value;
use std::sync::Arc;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

fn id(v: &Value) -> Option<String> {
    match v {
        Value::String(x) if !x.is_empty() => Some(x.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn key(v: &Value, line: usize) -> String {
    id(v).map_or_else(|| format!("line:{line}"), |x| format!("native:{x}"))
}
fn observe(line: usize, row: &Value, p: &Value, event: &str) -> Observation {
    Observation {
        line,
        ordinal: row["ordinal"].as_u64(),
        event: event.into(),
        observed_at: id(&row["timestamp"]).or_else(|| id(&row["ts"])),
        duration_ms: p["duration_ms"].as_u64(),
        native: [
            "status",
            "duration",
            "started_at_ms",
            "completed_at_ms",
            "outcome",
            "exit_code",
            "phase",
            "partial",
            "model",
            "effort",
            "reasoning_effort",
            "name",
            "call_id",
            "request_id",
            "retrieval_id",
            "response_id",
            "turn_id",
            "cli_version",
            "gev_version",
            "window_id",
            "compaction_response_id",
            "time_to_first_token_ms",
            "reason",
            "redacted",
            "sha256",
        ]
        .into_iter()
        .filter(|k| !p[*k].is_null())
        .map(|k| (k.to_owned(), p[k].clone()))
        .collect(),
    }
}
/// Earliest and latest recorded observations in a session. Values come only
/// from recorded timestamps; filesystem metadata is never consulted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RecordedSpan {
    pub start: time::OffsetDateTime,
    /// Only present when at least two recorded timestamps exist.
    pub end: Option<time::OffsetDateTime>,
}

pub(crate) fn parse_recorded_timestamp(raw: &str) -> Option<time::OffsetDateTime> {
    use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};
    if let Ok(ms) = raw.parse::<i64>() {
        return OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
            .ok()
            .map(|time| time.to_offset(UtcOffset::UTC));
    }
    OffsetDateTime::parse(raw, &Rfc3339)
        .ok()
        .map(|time| time.to_offset(UtcOffset::UTC))
}

impl Session {
    /// Recorded session span from all observed timestamps in the snapshot.
    pub(crate) fn recorded_span(&self) -> Option<RecordedSpan> {
        let mut times: std::collections::BTreeMap<usize, time::OffsetDateTime> =
            std::collections::BTreeMap::new();
        for observation in self
            .records
            .iter()
            .chain(self.turns.values().flatten())
            .chain(self.activities.iter().flat_map(|activity| {
                activity
                    .records
                    .iter()
                    .chain(activity.message_completion.iter().map(|o| &**o))
            }))
        {
            if let Some(time) = observation
                .observed_at
                .as_deref()
                .and_then(parse_recorded_timestamp)
            {
                times.insert(observation.line, time);
            }
        }
        // Include recorded rows that do not become activities (for example
        // token-count notices) while keeping one timestamp per record line.
        for (&line, row) in &self.raw_records {
            for key in ["timestamp", "ts"] {
                let Some(value) = row.get(key) else {
                    continue;
                };
                let time = match value {
                    Value::String(raw) => parse_recorded_timestamp(raw),
                    Value::Number(number) => number
                        .as_i64()
                        .and_then(|ms| parse_recorded_timestamp(&ms.to_string())),
                    _ => None,
                };
                if let Some(time) = time {
                    times.insert(line, time);
                    break;
                }
            }
        }
        let mut iter = times.values();
        let start = *iter.next()?;
        let mut min = start;
        let mut max = start;
        let count = times.len();
        for time in iter {
            min = min.min(*time);
            max = max.max(*time);
        }
        Some(RecordedSpan {
            start: min,
            end: (count >= 2).then_some(max),
        })
    }
}

/// Convert a recorded timestamp to the system local time consistently.
pub(crate) fn recorded_local_time(t: time::OffsetDateTime) -> time::OffsetDateTime {
    let offset = time::UtcOffset::local_offset_at(t).unwrap_or(time::UtcOffset::UTC);
    t.to_offset(offset)
}

/// Recorded start formatted `YY/MM/DD/HH/MM` in local time.
pub(crate) fn recorded_start_label(t: time::OffsetDateTime) -> String {
    let local = recorded_local_time(t);
    format!(
        "{:02}/{:02}/{:02}/{:02}/{:02}",
        local.year().rem_euclid(100),
        u8::from(local.month()),
        local.day(),
        local.hour(),
        local.minute()
    )
}

/// Recorded span in decimal minutes with one decimal place, when both
/// endpoints were recorded.
pub(crate) fn recorded_duration_label(span: RecordedSpan) -> Option<String> {
    let end = span.end?;
    let minutes = (end - span.start).as_seconds_f64() / 60.0;
    Some(format!("{minutes:.1} min"))
}

/// Snapshot-correctness contract of an ingestion stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum IngestionPolicy {
    /// Every push leaves a semantically complete intermediate snapshot for
    /// live readers and playback prefix reconstruction. This is the default.
    #[default]
    Incremental,
    /// The whole input is consumed before `finish` publishes the only
    /// snapshot, so inferred command reconciliation runs once at finalization.
    CompleteRecording,
}

/// A single append-only JSONL stream. Only finish treats EOF as permanent.
pub struct Ingestor {
    session: Session,
    path: PathBuf,
    codex: Option<codex::State>,
    sidecars: Option<playback::Sidecars>,
    bundle_payloads: Option<bundle::Payloads>,
    tail: Vec<u8>,
    line: usize,
    policy: IngestionPolicy,
}

impl Ingestor {
    /// The existing source path scopes IDs and locates gev sidecars.
    /// New streams are incremental so every `snapshot` is semantically complete.
    pub fn new(adapter: &str, path: &Path) -> io::Result<Self> {
        Self::with_policy(adapter, path.canonicalize()?, IngestionPolicy::Incremental)
    }

    pub(crate) fn new_complete(adapter: &str, path: &Path) -> io::Result<Self> {
        Self::with_policy(
            adapter,
            path.canonicalize()?,
            IngestionPolicy::CompleteRecording,
        )
    }

    fn at_path(adapter: &str, path: PathBuf) -> io::Result<Self> {
        Self::with_policy(adapter, path, IngestionPolicy::Incremental)
    }

    fn with_policy(adapter: &str, path: PathBuf, policy: IngestionPolicy) -> io::Result<Self> {
        let codex = match adapter {
            "codex" => Some(codex::State::default()),
            "gev" => None,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown adapter",
                ))
            }
        };
        Ok(Self {
            session: Session {
                source: format!("{}:{}", adapter, path.display()),
                ..Default::default()
            },
            path,
            codex,
            sidecars: None,
            bundle_payloads: None,
            tail: vec![],
            line: 0,
            policy,
        })
    }

    pub(crate) fn set_policy(&mut self, policy: IngestionPolicy) {
        assert!(
            self.line == 0 && self.tail.is_empty(),
            "ingestion policy must be selected before records are consumed"
        );
        self.policy = policy;
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.feed(bytes, false);
    }

    // Leave an unavailable record in the existing tail until its sidecar is ready.
    fn feed(&mut self, bytes: &[u8], defer: bool) -> usize {
        let mut consumed = 0;
        for chunk in bytes.split_inclusive(|b| *b == b'\n') {
            if let Some(line) = chunk.strip_suffix(b"\n") {
                self.tail.extend_from_slice(line);
                if !self.record(defer) {
                    return consumed + line.len();
                }
            } else {
                self.tail.extend_from_slice(chunk);
            }
            consumed += chunk.len();
        }
        consumed
    }

    fn record(&mut self, defer: bool) -> bool {
        let n = self.line + 1;
        let s = &mut self.session;
        match serde_json::from_slice::<Value>(&self.tail) {
            Ok(row) if row.is_object() => {
                match &mut self.codex {
                    None => {
                        let payload = match &self.sidecars {
                            Some(cache) => cache.get(&n).cloned(),
                            None => gev::sidecar(&self.path, &row),
                        };
                        if defer && gev::pending(&row, payload.as_deref()) {
                            return false;
                        }
                        let payload = if let Some(capture) = &mut self.bundle_payloads {
                            capture.verify(n, &row, payload)
                        } else {
                            payload
                        };
                        gev::read(s, payload, n, &row);
                    }
                    Some(state) => state.read(s, n, &row, self.policy),
                }
                if row["type"] != "world_state" {
                    s.raw_records.insert(n, Arc::new(row));
                }
            }
            _ => s.diagnostics.push((n, "malformed record".into())),
        }
        self.tail.clear();
        self.line = n;
        self.session.invalidate_semantic_projection();
        true
    }

    pub fn snapshot(&self) -> &Session {
        assert_eq!(
            self.policy,
            IngestionPolicy::Incremental,
            "complete recorded ingestion does not publish intermediate snapshots; call finish()"
        );
        &self.session
    }

    #[cfg(test)]
    pub(crate) fn set_eager_reconciliation(&mut self, eager: bool) {
        if let Some(state) = &mut self.codex {
            state.set_eager_reconciliation(eager);
        }
    }

    fn finish_tail(&mut self) {
        if !self.tail.is_empty() {
            self.record(false);
        }
    }

    pub fn finish(mut self) -> Session {
        self.finish_tail();
        if let Some(mut state) = self.codex {
            state.finish(&mut self.session)
        } else {
            gev::finish(&mut self.session)
        }
        self.session.invalidate_semantic_projection();
        self.session
    }
}

pub fn import(adapter: &str, path: &Path) -> io::Result<Session> {
    let mut reader = Ingestor::new_complete(adapter, path)?;
    read_recording(&mut reader, path)?;
    Ok(reader.finish())
}

fn read_recording(reader: &mut Ingestor, path: &Path) -> io::Result<()> {
    let mut file = File::open(path)?;
    let mut buf = [0; 16384];
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => reader.push(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}
