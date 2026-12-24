//! Observation intervals for sampled rounds. Never request bounds or playback time.
use super::{Activity, Duration, Evidence, Kind, Serialize, Session, Value};
use crate::session::{id, Round};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
pub struct ObservationRef<'a> {
    pub line: usize,
    pub timestamp: Option<&'a Value>,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Accounting,
    FirstProjectedOutput,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
pub enum TimingGap {
    NoSample,
    NoFreshInput,
    UncertainHistory,
    AmbiguousOwnership,
    MissingEndpoint,
    InvalidClock,
    Reversed,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Interval<'a> {
    pub endpoint: Endpoint,
    pub observation: Option<ObservationRef<'a>>,
    pub elapsed: Result<Duration, TimingGap>,
    pub evidence: Evidence,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
pub enum TimingWarning {
    AccountingDelay(Duration),
    AccountingBeforeOutput,
    UncertainOutputClock,
    CompetingWork,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ResponseTiming<'a> {
    pub sampled_through: Option<u64>,
    pub input: Option<ObservationRef<'a>>,
    pub accounting: Interval<'a>,
    pub first_output: Interval<'a>,
    pub last_output: Option<ObservationRef<'a>>,
    pub warning: Option<TimingWarning>,
}

impl ResponseTiming<'_> {
    /// Only a fallback for a model without an activity duration.
    pub fn heatmap_eligible(&self) -> bool {
        self.accounting.elapsed.is_ok() && self.warning.is_none()
    }
}

use TimingGap::*;

#[derive(Clone, Copy)]
struct Stamp {
    time: OffsetDateTime,
    epoch_ms: bool,
}

impl<'a> ObservationRef<'a> {
    fn new(s: &'a Session, line: usize) -> Self {
        let row = s.raw_record_value(line).unwrap_or(&Value::Null);
        let value = if row["timestamp"].is_null() {
            &row["ts"]
        } else {
            &row["timestamp"]
        };
        Self {
            line,
            timestamp: (!value.is_null()).then_some(value),
        }
    }

    fn stamp(self) -> Result<Stamp, TimingGap> {
        let value = self.timestamp.ok_or(InvalidClock)?;
        if let Some(ms) = value
            .as_i64()
            .or_else(|| value.as_str()?.parse::<i64>().ok())
        {
            let time = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
                .map_err(|_| InvalidClock)?;
            return Ok(Stamp {
                time,
                epoch_ms: true,
            });
        }
        let time = OffsetDateTime::parse(value.as_str().ok_or(InvalidClock)?, &Rfc3339)
            .map_err(|_| InvalidClock)?;
        Ok(Stamp {
            time,
            epoch_ms: false,
        })
    }
}

impl Stamp {
    fn since(self, start: Self) -> Result<Duration, TimingGap> {
        if self.epoch_ms != start.epoch_ms {
            return Err(InvalidClock);
        }
        (self.time - start.time).try_into().map_err(|_| Reversed)
    }
}

/// Recheck the reducer's join on this snapshot. A second result or call
/// invalidates an earlier provisional pair. No accounting row is an endpoint.
pub(super) fn tool_interval(s: &Session, a: &Activity) -> Option<Duration> {
    let [call, result] = a.records.as_slice() else {
        return None;
    };
    let key = call.native.get("call_id")?;
    if id(key).is_none()
        || result.native.get("call_id") != Some(key)
        || result.event.strip_suffix("_output") != Some(&call.event)
        || call.line >= result.line
    {
        return None;
    }
    let start = s.raw_record_value(call.line)?;
    let end = s.raw_record_value(result.line)?;
    if end["payload"]["output"].is_null() {
        return None;
    }
    for row in [start, end] {
        let p = &row["payload"];
        if p["partial"] == true
            || ["status", "outcome"].iter().any(|&k| {
                !p[k].is_null()
                    && !matches!(
                        super::outcome(&p[k]),
                        Some(
                            super::Status::Completed
                                | super::Status::Failed
                                | super::Status::Cancelled
                        )
                    )
            })
        {
            return None;
        }
    }
    let mut scoped_result = false;
    for (field, expected) in [
        ("turn_id", &a.turn),
        ("session_id", &s.session_id),
        ("thread_id", &s.thread_id),
    ] {
        let mut known = expected.clone();
        for (row, is_result) in [(start, false), (end, true)] {
            let p = &row["payload"];
            for source in [
                row,
                p,
                &row["metadata"],
                &p["internal_chat_message_metadata_passthrough"],
            ] {
                if !source[field].is_null() {
                    let value = id(&source[field])?;
                    if known.as_ref().is_some_and(|v| *v != value) {
                        return None;
                    }
                    known = Some(value);
                    scoped_result |= field == "turn_id" && is_result;
                }
            }
        }
    }
    // A late, explicitly scoped result may cross a turn boundary. An
    // unscoped result must still have just one possible invocation.
    if s.records
        .iter()
        .any(|o| o.event == "session_meta" && o.line > call.line && o.line < result.line)
        || (!scoped_result
            && (s.turns.values().flatten().any(|o| {
                o.line > call.line
                    && o.line < result.line
                    && matches!(
                        o.event.as_str(),
                        "task_started" | "task_complete" | "turn_aborted" | "turn_context"
                    )
            }) || s.execution().any(|other| {
                other.kind == Kind::Tool
                    && other.id != a.id
                    && other
                        .records
                        .iter()
                        .any(|o| o.native.get("call_id") == Some(key))
            })))
    {
        return None;
    }
    let first = ObservationRef::new(s, call.line).stamp().ok()?;
    ObservationRef::new(s, result.line)
        .stamp()
        .ok()?
        .since(first)
        .ok()
}

fn compatible(s: &Session, a: &Activity, r: &Round, row: &Value) -> bool {
    let p = &row["payload"];
    let meta = &row["metadata"];
    let agrees = |key: &str, expected: &Option<String>| {
        let mut known = expected.clone();
        for source in [p, meta, &p["internal_chat_message_metadata_passthrough"]] {
            if let Some(value) = id(&source[key]) {
                if known.as_ref().is_some_and(|expected| expected != &value) {
                    return false;
                }
                known = Some(value);
            }
        }
        true
    };
    agrees("session_id", &s.session_id)
        && agrees("thread_id", &s.thread_id)
        && agrees("turn_id", &a.turn)
        && agrees("window_id", &r.window)
}

fn matched_result(s: &Session, a: &Activity, line: usize, window_start: usize) -> bool {
    // The reducer has already joined calls by scoped ID. Recheck uniqueness on
    // the current snapshot, including duplicate calls/results arriving later.
    s.execution().any(|tool| {
        let [call, result] = tool.records.as_slice() else {
            return false;
        };
        tool.kind == Kind::Tool
            && result.line == line
            && call.line > window_start
            && call.native.get("call_id").and_then(id).is_some()
            && result.event.strip_suffix("_output") == Some(&call.event)
            && (tool.turn.is_none() || a.turn.is_none() || tool.turn == a.turn)
    })
}

fn sampled_input(s: &Session, a: &Activity, r: &Round) -> Result<usize, TimingGap> {
    let cutoff = r.sampled_through.ok_or(NoSample)?;
    let first = r.outputs.first().ok_or(NoSample)?.line;
    let window_start = s
        .execution()
        .filter(|x| x.kind == Kind::Compaction)
        .flat_map(|x| &x.records)
        .map(|o| o.line)
        .filter(|&n| n < first)
        .max()
        .unwrap_or(0);
    if a.records[0].line <= window_start {
        return Err(UncertainHistory);
    }
    // Prior sampled prefixes are context. An intervening user beyond an older
    // cutoff can still be fresh even when observed before that older output.
    let prior = s
        .execution()
        .filter_map(|x| x.round.as_ref())
        .filter(|old| {
            old.outputs
                .first()
                .is_some_and(|o| o.line > window_start && o.line < first)
        })
        .filter_map(|old| old.sampled_through)
        .max()
        .unwrap_or(0);
    let mut latest = None;
    let mut previous_stamp = None;
    let mut sequence = None;
    for input in &r.inputs {
        // Replacement copies supply context, never a new input observation.
        if input.line <= window_start {
            continue;
        }
        let row = s.raw_record_value(input.line).ok_or(UncertainHistory)?;
        let seq = row["metadata"]["history_sequence"]
            .as_u64()
            .ok_or(UncertainHistory)?;
        if seq > cutoff
            || sequence.is_some_and(|prev| seq <= prev || (latest.is_some() && seq - prev > 1))
        {
            return Err(UncertainHistory);
        }
        sequence = Some(seq);
        if seq <= prior {
            continue;
        }
        let p = &row["payload"];
        match p["type"].as_str() {
            Some("function_call" | "custom_tool_call" | "reasoning") => continue,
            Some("message") if p["role"] == "assistant" => continue,
            Some("message") if matches!(input.role.as_str(), "user" | "system" | "developer") => (),
            Some("configuration_update" | "additional_tools") => (),
            Some("function_call_output" | "custom_tool_call_output") => {
                if !matched_result(s, a, input.line, window_start) {
                    return Err(AmbiguousOwnership);
                }
            }
            _ => return Err(UncertainHistory),
        }
        if let Ok(stamp) = ObservationRef::new(s, input.line).stamp() {
            if let Some(prev) = previous_stamp {
                stamp.since(prev)?;
            }
            previous_stamp = Some(stamp);
        }
        latest = Some(input.line);
    }
    let line = latest.ok_or(NoFreshInput)?;
    if !compatible(s, a, r, &s.raw_records[&line]) {
        return Err(AmbiguousOwnership);
    }
    if sequence != Some(cutoff) {
        return Err(UncertainHistory);
    }
    if a.turn
        .as_ref()
        .and_then(|t| s.turns.get(t))
        .is_some_and(|events| {
            events
                .iter()
                .any(|o| o.event == "task_started" && line < o.line && o.line < first)
        })
    {
        return Err(NoFreshInput);
    }
    // Unknown or unresolved newer history cannot safely be skipped. A known
    // sequence beyond the sample, on the other hand, is explicitly excluded.
    if s.raw_records.range(line + 1..first).any(|(&n, row)| {
        row["type"] == "response_item"
            && row["metadata"]["history_sequence"]
                .as_u64()
                .is_none_or(|seq| seq <= cutoff)
            && !r.inputs.iter().any(|o| o.line == n)
    }) {
        return Err(UncertainHistory);
    }
    Ok(line)
}

pub(super) fn project<'a>(
    s: &'a Session,
    a: &'a Activity,
    r: &Round,
) -> Option<ResponseTiming<'a>> {
    if !s.source.starts_with("codex:") {
        return None;
    }
    let reference = |line| ObservationRef::new(s, line);
    let first = r.outputs.first().map(|o| reference(o.line));
    let last = r.outputs.last().map(|o| reference(o.line));
    let mut usage = a.records.iter().filter(|o| o.event == "token_usage_record");
    let accounting = usage.next().map(|o| reference(o.line));
    let duplicate = usage.next().is_some();
    let disputed = accounting.is_none()
        && s.records.iter().any(|o| {
            o.event == "token_usage_record"
                && first.is_some_and(|f| o.line > f.line)
                && compatible(s, a, r, &s.raw_records[&o.line])
        });
    let input = sampled_input(s, a, r);
    let start = input.and_then(|line| {
        for o in &a.records {
            let row = s.raw_record_value(o.line).ok_or(UncertainHistory)?;
            let bound = row["metadata"]["sampled_through_sequence"].as_u64();
            if !compatible(s, a, r, row)
                || [&row["payload"], &row["metadata"]]
                    .iter()
                    .filter_map(|v| id(&v["response_id"]))
                    .any(|key| Some(&key) != r.response_id.as_ref())
                || ((o.event != "token_usage_record" || bound.is_some())
                    && bound != r.sampled_through)
            {
                return Err(AmbiguousOwnership);
            }
        }
        reference(line).stamp()
    });
    let interval = |endpoint, observation: Option<ObservationRef<'a>>| {
        let elapsed = start.and_then(|start| {
            if endpoint == Endpoint::Accounting && (duplicate || disputed) {
                return Err(AmbiguousOwnership);
            }
            let end = observation.ok_or(MissingEndpoint)?;
            if end.line <= input? {
                return Err(Reversed);
            }
            end.stamp()?.since(start)
        });
        Interval {
            endpoint,
            observation,
            elapsed,
            evidence: if elapsed.is_ok() {
                Evidence::Inferred
            } else {
                Evidence::Unavailable
            },
        }
    };
    let mut accounting = interval(Endpoint::Accounting, accounting);
    let first_output = interval(Endpoint::FirstProjectedOutput, first);
    let warning = match (accounting.elapsed, accounting.observation, input, start) {
        (Ok(total), Some(end), Ok(line), Ok(stamp)) => {
            match qualify(s, a, r, (line, stamp), (end.line, total)) {
                Ok(warning) => warning,
                Err(gap) => {
                    accounting.elapsed = Err(gap);
                    accounting.evidence = Evidence::Unavailable;
                    None
                }
            }
        }
        _ => None,
    };

    Some(ResponseTiming {
        sampled_through: r.sampled_through,
        input: input.ok().map(reference),
        accounting,
        first_output,
        last_output: last,
        warning,
    })
}

fn qualify(
    s: &Session,
    a: &Activity,
    r: &Round,
    (line, start): (usize, Stamp),
    (end, total): (usize, Duration),
) -> Result<Option<TimingWarning>, TimingGap> {
    // Walk in source order. A missing output clock need not discard an
    // independent input-to-accounting measurement.
    use TimingWarning::*;
    let mut prior = Duration::ZERO;
    let mut missing = false;
    for o in &r.outputs {
        let Ok(stamp) = ObservationRef::new(s, o.line).stamp() else {
            missing = true;
            continue;
        };
        let delta = stamp.since(start)?;
        if delta < prior || (o.line < end && delta > total) || (o.line > end && delta < total) {
            return Err(Reversed);
        }
        prior = delta;
    }
    // Provisional display heuristic, not a validity boundary.
    Ok(if r.outputs.last().is_some_and(|o| o.line > end) {
        Some(AccountingBeforeOutput)
    } else if missing {
        Some(UncertainOutputClock)
    } else if total - prior > Duration::from_secs(1) {
        Some(AccountingDelay(total - prior))
    } else if s.execution().any(|other| {
        other.round.is_some()
            && other.id != a.id
            && other.records.iter().any(|o| o.line > line && o.line < end)
    }) {
        Some(CompetingWork)
    } else {
        None
    })
}

#[cfg(test)]
mod tests;
