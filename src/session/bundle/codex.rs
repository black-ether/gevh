//! Codex-specific evidence extraction for transcript bundles and NDJSON.

use super::super::markdown::write_fenced;
use super::capture::Unavailable;
use crate::session::gev::user_message_text;
use crate::session::semantic::is_injected_text;
use crate::session::{parse_recorded_timestamp, ExecutionResource, Kind, RoundResource, Session};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use time::OffsetDateTime;

pub(super) struct SystemParts {
    pub messages: Vec<(String, String)>,
    pub tools: Option<Value>,
}

pub(super) struct RoundReasoning {
    pub text: Option<String>,
    pub lines: Vec<usize>,
    pub unavailable: Vec<Unavailable>,
}

pub(super) struct CompactionEntry {
    pub line: usize,
    pub window: Option<String>,
    pub previous: Option<String>,
    pub summary: Option<String>,
}

fn id(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn part_text(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text),
        Value::Object(map) => map
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .or_else(|| {
                map.get("content")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
            }),
        _ => None,
    }
}

pub(super) fn text_content(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Array(parts) => {
            let mut out = Vec::new();
            for part in parts {
                if let Some(text) = part_text(part) {
                    out.push(text.to_owned());
                }
            }
            (!out.is_empty()).then(|| out.join("\n"))
        }
        Value::Object(_) => part_text(value).map(str::to_owned),
        _ => None,
    }
}

pub(super) fn result_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let mut out = Vec::new();
            for part in parts {
                if let Some(text) = part_text(part) {
                    out.push(text.to_owned());
                } else if !part.is_null() {
                    out.push(serde_json::to_string_pretty(part).expect("JSON result part"));
                }
            }
            (!out.is_empty()).then(|| out.join("\n"))
        }
        other => Some(
            part_text(other)
                .map(str::to_owned)
                .unwrap_or_else(|| serde_json::to_string_pretty(other).expect("JSON result")),
        ),
    }
}

pub(super) fn first_user_message(session: &Session) -> Option<String> {
    let mut fallback = None;
    for row in session.raw_records.values() {
        if row["type"].as_str() == Some("response_item") {
            let payload = &row["payload"];
            if payload["type"].as_str() == Some("message")
                && payload["role"].as_str() == Some("user")
            {
                let Some(text) = text_content(&payload["content"]) else {
                    continue;
                };
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                if !is_injected_text(text) {
                    return Some(text.to_owned());
                }
                fallback.get_or_insert_with(|| text.to_owned());
            }
        } else if row["type"].as_str() == Some("compacted") {
            for item in row["payload"]["replacement_history"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if item["type"].as_str() == Some("message") && item["role"].as_str() == Some("user")
                {
                    let Some(text) = text_content(&item["content"]) else {
                        continue;
                    };
                    let text = text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    if !is_injected_text(text) {
                        return Some(text.to_owned());
                    }
                    fallback.get_or_insert_with(|| text.to_owned());
                }
            }
        }
    }
    fallback
}

pub(super) fn title(session: &Session) -> Option<String> {
    let text = first_user_message(session)?;
    let first_line = text.lines().next().unwrap_or(text.as_str());
    let normalized = crate::session::single_line_title(first_line);
    if normalized.is_empty() {
        return None;
    }
    const TITLE_CHARS: usize = 80;
    if normalized.chars().count() <= TITLE_CHARS {
        return Some(normalized);
    }
    let mut short: String = normalized
        .chars()
        .take(TITLE_CHARS.saturating_sub(1))
        .collect();
    short.push('…');
    Some(short)
}

fn session_meta(session: &Session) -> Option<&Value> {
    session
        .raw_records
        .values()
        .map(|row| row.as_ref())
        .find(|row| row["type"].as_str() == Some("session_meta"))
}

pub(super) fn provider(session: &Session) -> Option<String> {
    session_meta(session)
        .and_then(|meta| meta["payload"]["model_provider"].as_str())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(super) fn model(session: &Session) -> Option<String> {
    for row in session.raw_records.values() {
        let payload = &row["payload"];
        if row["type"].as_str() == Some("turn_context")
            || payload["type"].as_str() == Some("message")
            || payload["type"].as_str() == Some("reasoning")
        {
            if let Some(model) = payload["model"].as_str().filter(|model| !model.is_empty()) {
                return Some(model.to_owned());
            }
        }
    }
    session
        .activities
        .iter()
        .rev()
        .find_map(|activity| {
            activity
                .records
                .iter()
                .rev()
                .find_map(|record| record.native.get("model")?.as_str())
        })
        .map(str::to_owned)
}

pub(super) fn round_user(session: &Session, round: RoundResource<'_>) -> Option<(String, usize)> {
    let mut fallback = None;
    let inputs: Vec<_> = round.inputs().collect();
    for input in inputs.into_iter().rev() {
        if input.role() != "user" {
            continue;
        }
        let Some(content) = input.content() else {
            continue;
        };
        let Some(text) = user_message_text(content).or_else(|| text_content(content)) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        if !is_injected_text(&text) {
            return Some((text, input.line()));
        }
        fallback.get_or_insert((text, input.line()));
    }
    if fallback.is_some() {
        return fallback;
    }
    let turn = round.turn();
    for activity in session.activities.iter() {
        if activity.kind != Kind::User || activity.turn.as_deref() != turn {
            continue;
        }
        for detail in activity.details.iter().rev() {
            let Some(content) = session.content_value(detail.content_id.as_deref()?) else {
                continue;
            };
            if let Some(text) = user_message_text(content).or_else(|| text_content(content)) {
                if !text.trim().is_empty() && !is_injected_text(&text) {
                    return Some((text, detail.line));
                }
            }
        }
    }
    None
}

pub(super) fn round_reasoning(session: &Session, round: RoundResource<'_>) -> RoundReasoning {
    let mut parts = Vec::new();
    let mut lines = Vec::new();
    let mut unavailable = Vec::new();
    for occurrence in round.outputs() {
        if occurrence.role() != "reasoning" {
            continue;
        }
        if let Some(text) = occurrence.content().and_then(text_content) {
            if !text.is_empty() {
                parts.push(text);
                lines.push(occurrence.line());
                continue;
            }
        }
        let encrypted = session
            .raw_record_value(occurrence.line())
            .and_then(|row| {
                row["payload"]["encrypted_content"]
                    .as_str()
                    .or_else(|| row["encrypted_content"].as_str())
            })
            .is_some_and(|value| !value.is_empty());
        unavailable.push(if encrypted {
            Unavailable::Encrypted
        } else {
            Unavailable::Missing
        });
    }
    RoundReasoning {
        text: (!parts.is_empty()).then(|| parts.join("\n\n")),
        lines,
        unavailable,
    }
}

fn is_empty_json(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

fn merge_tools(target: &mut Option<Value>, value: &Value) {
    if is_empty_json(value) {
        return;
    }
    match target {
        None => *target = Some(value.clone()),
        Some(Value::Array(existing)) if value.is_array() => {
            if let Some(items) = value.as_array() {
                existing.extend(items.iter().cloned());
            }
        }
        Some(existing) => {
            let previous = std::mem::replace(existing, Value::Null);
            *existing = Value::Array(vec![previous, value.clone()]);
        }
    }
}

fn collect_tool_value(payload: &Value) -> Option<&Value> {
    if payload["type"].as_str() != Some("additional_tools") {
        return None;
    }
    payload.get("tools")
}

pub(super) fn system_parts(session: &Session, round: RoundResource<'_>) -> SystemParts {
    let base = session_meta(session).and_then(|meta| {
        let base = &meta["payload"]["base_instructions"];
        base.as_str()
            .or_else(|| base["text"].as_str())
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    });
    let mut messages = Vec::new();
    let mut tools = None;
    let mut seen_lines = BTreeSet::new();
    let mut added_input_system = false;
    if let Some(base) = base {
        messages.push(("system".to_owned(), base));
    }
    for input in round.inputs() {
        let role = input.role();
        if role != "system" && role != "developer" {
            continue;
        }
        let line = input.line();
        let row = session.raw_record_value(line);
        if let Some(content) = input.content().and_then(text_content) {
            if !content.is_empty() {
                if !messages.iter().any(|(_, existing)| existing == &content) {
                    messages.push((role.to_owned(), content));
                    added_input_system = true;
                }
                continue;
            }
        }
        if let Some(row) = row {
            if let Some(content) = row["payload"]["content"].as_str() {
                if !content.is_empty() && !messages.iter().any(|(_, existing)| existing == content)
                {
                    messages.push((role.to_owned(), content.to_owned()));
                    added_input_system = true;
                }
            }
            if seen_lines.insert(line) {
                if let Some(value) = collect_tool_value(&row["payload"]) {
                    merge_tools(&mut tools, value);
                    added_input_system = true;
                } else if row["type"].as_str() == Some("compacted") {
                    for item in row["payload"]["replacement_history"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        if let Some(value) = collect_tool_value(item) {
                            merge_tools(&mut tools, value);
                            added_input_system = true;
                        }
                    }
                }
            }
        }
    }
    if !added_input_system {
        let max_line = round
            .model()
            .records()
            .iter()
            .map(|record| record.line)
            .max()
            .unwrap_or(usize::MAX);
        for (&line, row) in session.raw_records.range(..=max_line) {
            if row["type"].as_str() == Some("response_item") {
                let payload = &row["payload"];
                if payload["type"].as_str() == Some("message")
                    && matches!(payload["role"].as_str(), Some("system" | "developer"))
                {
                    if let Some(content) = text_content(&payload["content"]) {
                        if !content.is_empty()
                            && !messages.iter().any(|(_, existing)| existing == &content)
                        {
                            let role = payload["role"].as_str().unwrap_or("system");
                            messages.push((role.to_owned(), content));
                        }
                    }
                }
                if seen_lines.insert(line) {
                    if let Some(value) = collect_tool_value(payload) {
                        merge_tools(&mut tools, value);
                    }
                }
            }
        }
    }
    SystemParts { messages, tools }
}

pub(super) fn system_document(parts: &SystemParts) -> String {
    let mut document = String::from("# System prompt\n\n");
    let mut has_system = false;
    for (role, body) in &parts.messages {
        if body.is_empty() {
            continue;
        }
        has_system = true;
        if role == "developer" {
            document.push_str("## Developer instructions\n\n");
        }
        write_fenced(&mut document, body, "text");
    }
    if !has_system {
        document.push_str("System prompt is empty.\n\n");
    }
    document.push_str("## Tools\n\n");
    if let Some(tools) = &parts.tools {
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

pub(super) fn compactions(session: &Session) -> Vec<CompactionEntry> {
    session
        .raw_records
        .iter()
        .filter_map(|(&line, row)| {
            (row["type"].as_str() == Some("compacted")).then(|| {
                let payload = &row["payload"];
                let summary = [
                    &payload["message"],
                    &payload["summary"],
                    &payload["replacement_summary"],
                ]
                .into_iter()
                .find_map(|value| {
                    value
                        .as_str()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                });
                CompactionEntry {
                    line,
                    window: id(&payload["window_id"]),
                    previous: id(&payload["previous_window_id"]),
                    summary,
                }
            })
        })
        .collect()
}

pub(super) fn unknown_record_counts(session: &Session) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let mut count = |kind: String| {
        *counts.entry(kind).or_insert(0) += 1;
    };
    for row in session.raw_records.values() {
        let record_type = row["type"].as_str().unwrap_or("");
        let payload = &row["payload"];
        match record_type {
            "session_meta" | "turn_context" | "token_usage_record" | "compacted"
            | "world_state" => {}
            "response_item" => {
                let kind = payload["type"].as_str().unwrap_or("");
                if !matches!(
                    kind,
                    "message"
                        | "reasoning"
                        | "function_call"
                        | "custom_tool_call"
                        | "function_call_output"
                        | "custom_tool_call_output"
                        | "additional_tools"
                        | "configuration_update"
                        | "agent_message"
                ) {
                    count(if kind.is_empty() {
                        "response_item".into()
                    } else {
                        format!("response_item/{kind}")
                    });
                }
            }
            "event_msg" => {
                let kind = payload["type"].as_str().unwrap_or("");
                if !matches!(
                    kind,
                    "task_started"
                        | "task_complete"
                        | "turn_aborted"
                        | "item_completed"
                        | "token_count"
                        | "thread_settings_applied"
                ) {
                    count(if kind.is_empty() {
                        "event_msg".into()
                    } else {
                        format!("event_msg/{kind}")
                    });
                } else if kind == "item_completed" {
                    let item = &payload["item"];
                    let item_type = item["type"].as_str().unwrap_or("");
                    let child = id(&item["agent_thread_id"]).is_some();
                    if !child
                        && !matches!(
                            item_type,
                            "UserMessage"
                                | "AgentMessage"
                                | "CommandExecution"
                                | "FileChange"
                                | "Reasoning"
                        )
                    {
                        count(if item_type.is_empty() {
                            "item_completed".into()
                        } else {
                            format!("item_completed/{item_type}")
                        });
                    }
                }
            }
            other => count(if other.is_empty() {
                "<missing type>".into()
            } else {
                other.to_owned()
            }),
        }
    }
    counts
}

pub(super) fn manifest_unknown_notes(session: &Session) -> Value {
    let counts = unknown_record_counts(session);
    let total: usize = counts.values().sum();
    json!({
        "item": "Unknown record types",
        "reason": "unknown",
        "count": total,
        "types": counts,
    })
}

fn row_window(row: &Value) -> Option<u64> {
    let payload = &row["payload"];
    let values = [
        &row["context_window"],
        &row["context_window_tokens"],
        &row["effective"]["context_window"],
        &payload["context_window"],
        &payload["context_window_tokens"],
        &payload["model_context_window"],
        &payload["effective"]["context_window"],
        &payload["effective"]["context_window_tokens"],
    ];
    values.into_iter().find_map(|value| {
        value
            .as_u64()
            .or_else(|| value.as_i64().and_then(|v| u64::try_from(v).ok()))
            .filter(|&tokens| tokens > 0)
    })
}

pub(super) fn start_window(session: &Session) -> Option<u64> {
    session.raw_records.values().find_map(|row| row_window(row))
}

pub(super) fn round_window(session: &Session, round: RoundResource<'_>) -> Option<u64> {
    let mut max_line = round
        .model()
        .records()
        .iter()
        .map(|record| record.line)
        .max()?;
    for execution in round.executions() {
        for record in execution.records() {
            max_line = max_line.max(record.line);
        }
        for command in execution.commands() {
            for record in command.records() {
                max_line = max_line.max(record.line);
            }
        }
    }
    session
        .raw_records
        .range(..=max_line)
        .rev()
        .find_map(|(_, row)| row_window(row))
}

fn record_timestamp(session: &Session, line: usize) -> Option<OffsetDateTime> {
    let row = session.raw_record_value(line)?;
    row["timestamp"]
        .as_str()
        .or_else(|| row["ts"].as_str())
        .and_then(|raw| parse_recorded_timestamp(raw))
}

pub(super) fn round_elapsed(
    session: &Session,
    round: RoundResource<'_>,
    minimum_timestamps: usize,
) -> Option<u128> {
    let mut times = Vec::new();
    let mut add_record = |record: &crate::session::Observation| {
        if let Some(time) = record
            .observed_at
            .as_deref()
            .and_then(|raw| parse_recorded_timestamp(raw))
            .or_else(|| record_timestamp(session, record.line))
        {
            times.push(time);
        }
    };
    for record in round.model().records() {
        add_record(record);
    }
    for execution in round.executions() {
        for record in execution.records() {
            add_record(record);
        }
        for command in execution.commands() {
            for record in command.records() {
                add_record(record);
            }
        }
    }
    if times.len() < minimum_timestamps {
        return None;
    }
    let start = times.iter().min().copied()?;
    let end = times.iter().max().copied()?;
    u128::try_from((end - start).whole_milliseconds()).ok()
}

pub(super) fn execution_result_text(execution: ExecutionResource<'_>) -> Option<String> {
    execution.result().and_then(result_text)
}

pub(super) fn execution_failed(execution: ExecutionResource<'_>) -> bool {
    if execution.records().iter().any(|record| {
        matches!(
            record.native.get("status").and_then(Value::as_str),
            Some("failed" | "error" | "timeout" | "timed_out")
        ) || matches!(
            record.native.get("outcome").and_then(Value::as_str),
            Some("failed" | "error" | "timeout" | "timed_out")
        ) || record
            .native
            .get("exit_code")
            .and_then(Value::as_i64)
            .is_some_and(|code| code != 0)
    }) {
        return true;
    }
    if execution_result_text(execution).is_some_and(|text| text.starts_with("Script failed")) {
        return true;
    }
    execution.status() == crate::session::semantic::Status::Failed
        || execution
            .commands()
            .any(|command| command.status() == crate::session::semantic::Status::Failed)
}

pub(super) fn execution_call_id(execution: ExecutionResource<'_>) -> Option<String> {
    execution.call_id().or_else(|| {
        execution.records().iter().rev().find_map(|record| {
            record
                .native
                .get("call_id")
                .and_then(id)
                .or_else(|| record.native.get("provider_call_id").and_then(id))
        })
    })
}
