use super::*;
use std::io::BufRead;

// Accept only a plain filename inside this capture's payloads directory.
fn payload(path: &Path, name: &str) -> Option<Vec<u8>> {
    let file = name.strip_prefix("payloads/")?;
    if file.starts_with('.')
        || !file
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return None;
    }
    let root = path.parent()?.canonicalize().ok()?;
    let target = root.join(name).canonicalize().ok()?;
    if target.parent()? != root.join("payloads") || !target.is_file() {
        return None;
    }
    std::fs::read(target).ok()
}

fn reference(p: &Value) -> Option<&str> {
    let field = match p["kind"].as_str()? {
        "request_end" => "response",
        "request_start" | "retrieval" => "payload",
        _ => return None,
    };
    p[field].as_str()
}

pub(super) fn sidecar(path: &Path, p: &Value) -> Option<Vec<u8>> {
    payload(path, reference(p)?)
}

// A live writer may still be publishing this payload. Validate the exact
// bytes that will be reduced, without reopening the sidecar.
pub(super) fn pending(row: &Value, bytes: Option<&[u8]>) -> bool {
    reference(row).is_some()
        && bytes.is_none_or(|bytes| {
            row["sha256"]
                .as_str()
                .is_some_and(|hash| digest(bytes) != hash)
                || (row["kind"] != "retrieval" && serde_json::from_slice::<Value>(bytes).is_err())
        })
}

pub(crate) fn title_metadata(value: &Value) -> Option<SessionTitle> {
    match value {
        Value::String(title) if !title.is_empty() => Some(SessionTitle::Established(title.clone())),
        Value::String(_) | Value::Null => Some(SessionTitle::Cleared),
        _ => None,
    }
}

fn non_empty(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// First non-empty user question recorded by a GEV turn_start event.
pub(crate) fn user_question(row: &Value) -> Option<&str> {
    if row["kind"].as_str() != Some("turn_start") {
        return None;
    }
    row.get("question")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
}

/// Text of a recorded user message content value, without modifying it.
pub(crate) fn user_message_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Array(parts) => {
            let mut text = String::new();
            for part in parts {
                let part = part
                    .as_str()
                    .or_else(|| part.get("text").and_then(Value::as_str))
                    .or_else(|| part.get("content").and_then(Value::as_str));
                let Some(part) = part.filter(|part| !part.trim().is_empty()) else {
                    continue;
                };
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(part);
            }
            (!text.trim().is_empty()).then_some(text)
        }
        _ => None,
    }
}

fn set_title_fallback(s: &mut Session, text: &str) {
    if s.title_fallback.is_none() && !text.trim().is_empty() {
        s.title_fallback = Some(text.to_owned());
    }
}

fn first_request_user_message(path: &Path, row: &Value) -> Option<String> {
    let bytes = sidecar(path, row)?;
    let body = serde_json::from_slice::<Value>(&bytes).ok()?;
    let messages = body["messages"].as_array()?;
    for message in messages {
        if message["role"].as_str() != Some("user") {
            continue;
        }
        if let Some(text) = user_message_text(&message["content"]) {
            return Some(text);
        }
    }
    None
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|window| window == needle)
}

/// First non-empty user message in request payloads for recordings with no
/// recorded question or explicit title. Only the event stream and accepted
/// request sidecars are read; a request sidecar is opened only when needed.
pub(crate) fn first_request_user_message_in(
    path: &Path,
    expected_session: Option<&str>,
) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            break;
        }
        let trimmed = match line.strip_suffix(b"\n") {
            Some(line) => line,
            None => &line,
        };
        let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
        if !contains_bytes(trimmed, b"\"request_start\"") {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(trimmed) else {
            continue;
        };
        if value["kind"].as_str() != Some("request_start") {
            continue;
        }
        if let (Some(expected), Some(session)) = (
            expected_session,
            value["session_id"].as_str().filter(|id| !id.is_empty()),
        ) {
            if expected != session {
                continue;
            }
        }
        if let Some(text) = first_request_user_message(path, &value) {
            return Some(text);
        }
    }
    None
}

fn porcelain_char(value: Option<&Value>) -> Option<char> {
    let text = value?.as_str()?;
    let mut chars = text.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

fn file_status(value: Option<&Value>) -> RepositoryFileStatus {
    let Some(object) = value.and_then(Value::as_object) else {
        return RepositoryFileStatus::default();
    };
    let state = object
        .get("state")
        .and_then(Value::as_str)
        .and_then(RepositoryFileState::from_recording)
        .unwrap_or_default();
    let flag = |key| object.get(key).and_then(Value::as_bool).unwrap_or(false);
    RepositoryFileStatus {
        state,
        staged: flag("staged"),
        unstaged: flag("unstaged"),
        index: porcelain_char(object.get("index")),
        worktree: porcelain_char(object.get("worktree")),
    }
}

/// Decode one recorded repository value. `null` is explicit unavailability or
/// leaving a repository; an object must carry the required root and name.
fn repository_metadata(value: &Value) -> Option<SessionRepository> {
    match value {
        Value::Null => Some(SessionRepository::Cleared),
        Value::Object(object) => {
            let root = non_empty(object.get("root"))?;
            let name = non_empty(object.get("name"))?;
            Some(SessionRepository::Present(Repository {
                working_dir: non_empty(object.get("working_dir")),
                root: Some(root),
                name: Some(name),
                branch: non_empty(object.get("branch")),
                detached: object
                    .get("detached")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                head: non_empty(object.get("head")),
                file_status: file_status(object.get("file_status")),
            }))
        }
        _ => None,
    }
}

fn is_native_request(p: &Value, body: &Value) -> bool {
    p["protocol"].is_string()
        || body["native"].is_object()
        || body["narration"]["version"].as_u64() == Some(1)
        || p["tool_calls"].is_array()
        || p["finish_reason"].is_string()
}

fn native_string(v: &Value) -> Option<String> {
    match v {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn insert_native_fields(obs: &mut Observation, p: &Value, fields: &[&str]) {
    for field in fields {
        if !p[*field].is_null() {
            obs.native.insert((*field).into(), p[*field].clone());
        }
    }
}

fn activity_index(s: &Session, id: &str) -> Option<usize> {
    s.activities.iter().position(|activity| activity.id == id)
}

fn content_has_id(s: &Session, activity: &Activity, key: &str, value: &str) -> bool {
    activity.details.iter().any(|occurrence| {
        let Some(content) = occurrence
            .content_id
            .as_deref()
            .and_then(|id| s.content_value(id))
        else {
            return false;
        };
        content.get(key).and_then(native_string).as_deref() == Some(value)
    })
}

fn activity_has_id(s: &Session, activity: &Activity, key: &str, value: &str) -> bool {
    activity
        .records
        .iter()
        .any(|record| record.native.get(key).and_then(native_string).as_deref() == Some(value))
        || content_has_id(s, activity, key, value)
}

fn unique_activity(
    s: &Session,
    kind: Kind,
    turn: Option<&str>,
    ids: &[(&str, Option<&str>)],
) -> Option<usize> {
    let mut found = None;
    for (index, activity) in s.activities.iter().enumerate() {
        if activity.kind != kind {
            continue;
        }
        if let (Some(turn), Some(activity_turn)) = (turn, activity.turn.as_deref()) {
            if turn != activity_turn {
                continue;
            }
        }
        let matches = ids.iter().any(|(key, value)| {
            value.is_some_and(|value| activity_has_id(s, activity, key, value))
        });
        if !matches {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(index);
    }
    found
}

fn find_tool(
    s: &Session,
    turn: Option<&str>,
    provider_call_id: Option<&str>,
    invocation_id: Option<&str>,
    execution_id: Option<&str>,
) -> Option<usize> {
    unique_activity(
        s,
        Kind::Tool,
        turn,
        &[
            ("provider_call_id", provider_call_id),
            ("call_id", provider_call_id),
            ("invocation_id", invocation_id),
            ("execution_id", execution_id),
        ],
    )
}

fn find_command(
    s: &Session,
    turn: Option<&str>,
    invocation_id: Option<&str>,
    execution_id: Option<&str>,
) -> Option<usize> {
    unique_activity(
        s,
        Kind::Command,
        turn,
        &[
            ("execution_id", execution_id),
            ("invocation_id", invocation_id),
        ],
    )
}

fn tool_key(provider_call_id: Option<&str>, invocation_id: Option<&str>, line: usize) -> String {
    if let Some(id) = provider_call_id {
        key(&Value::String(id.to_owned()), line)
    } else if let Some(id) = invocation_id {
        key(&Value::String(id.to_owned()), line)
    } else {
        key(&Value::Null, line)
    }
}

fn execution_key(p: &Value, line: usize) -> String {
    if !p["execution_id"].is_null() {
        key(&p["execution_id"], line)
    } else if !p["invocation_id"].is_null() {
        key(&p["invocation_id"], line)
    } else {
        key(&Value::Null, line)
    }
}

fn set_parent_link(activity: &mut Activity, parent: String, evidence: Evidence) {
    if activity
        .links
        .iter()
        .any(|link| matches!(link, Link::Parent { parent: p, .. } if p == &parent))
    {
        return;
    }
    activity
        .links
        .retain(|link| !matches!(link, Link::Parent { .. }));
    activity.links.push(Link::Parent { parent, evidence });
}

type NativeModelInfo = (usize, String, Option<String>, Option<String>);
type NativeActivityInfo = (
    usize,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn reconcile_native_links(s: &mut Session) {
    let models: Vec<NativeModelInfo> = s
        .activities
        .iter()
        .enumerate()
        .filter(|(_, activity)| activity.kind == Kind::Model)
        .map(|(index, activity)| {
            let request = activity
                .records
                .iter()
                .rev()
                .find_map(|record| record.native.get("request_id").and_then(native_string));
            (index, activity.id.clone(), activity.turn.clone(), request)
        })
        .collect();
    let tools: Vec<NativeActivityInfo> = s
        .activities
        .iter()
        .enumerate()
        .filter(|(_, activity)| activity.kind == Kind::Tool)
        .map(|(index, activity)| {
            let last = |key: &str| {
                activity
                    .records
                    .iter()
                    .rev()
                    .find_map(|record| record.native.get(key).and_then(native_string))
            };
            (
                index,
                activity.id.clone(),
                activity.turn.clone(),
                last("request_id"),
                last("execution_id"),
            )
        })
        .collect();
    let commands: Vec<NativeActivityInfo> = s
        .activities
        .iter()
        .enumerate()
        .filter(|(_, activity)| activity.kind == Kind::Command)
        .map(|(index, activity)| {
            let last = |key: &str| {
                activity
                    .records
                    .iter()
                    .rev()
                    .find_map(|record| record.native.get(key).and_then(native_string))
            };
            (
                index,
                activity.id.clone(),
                activity.turn.clone(),
                last("invocation_id"),
                last("execution_id"),
            )
        })
        .collect();
    let mut updates: Vec<(usize, String)> = Vec::new();
    for &(tool_index, ref _id, ref tool_turn, ref request_id, _) in &tools {
        let Some(request_id) = request_id.as_deref() else {
            continue;
        };
        let matches: Vec<&(usize, String, Option<String>, Option<String>)> = models
            .iter()
            .filter(|(_, _, model_turn, model_request)| {
                model_request.as_deref() == Some(request_id)
                    && !super::group::turn_conflict(tool_turn.as_deref(), model_turn.as_deref())
            })
            .collect();
        if matches.len() == 1 {
            updates.push((tool_index, matches[0].1.clone()));
        }
    }
    for &(command_index, ref _id, ref command_turn, ref invocation_id, ref execution_id) in
        &commands
    {
        let matches: Vec<&NativeActivityInfo> = tools
            .iter()
            .filter(|(_, _, tool_turn, _, tool_execution)| {
                if super::group::turn_conflict(command_turn.as_deref(), tool_turn.as_deref()) {
                    return false;
                }
                if let (Some(command_exec), Some(tool_exec)) =
                    (execution_id.as_deref(), tool_execution.as_deref())
                {
                    return command_exec == tool_exec;
                }
                false
            })
            .collect();
        let mut matches = matches;
        if matches.is_empty() {
            if let Some(invocation_id) = invocation_id.as_deref() {
                matches = tools
                    .iter()
                    .filter(|(tool_index, _, tool_turn, _, _)| {
                        !super::group::turn_conflict(command_turn.as_deref(), tool_turn.as_deref())
                            && activity_has_id(
                                s,
                                &s.activities[*tool_index],
                                "invocation_id",
                                invocation_id,
                            )
                    })
                    .collect();
            }
        }
        if matches.len() == 1 {
            updates.push((command_index, matches[0].1.clone()));
        }
    }
    for (index, parent) in updates {
        set_parent_link(s.activity_mut(index), parent, Evidence::Recorded);
    }
}

fn update_command_detail(
    s: &mut Session,
    index: usize,
    line_hint: usize,
    update: impl FnOnce(&mut serde_json::Map<String, Value>),
) {
    let existing = {
        let activity = &s.activities[index];
        activity
            .details
            .iter()
            .rposition(|occurrence| occurrence.role == "command")
            .map(|position| {
                let occurrence = &activity.details[position];
                let map = occurrence
                    .content_id
                    .as_deref()
                    .and_then(|id| s.content_value(id))
                    .and_then(Value::as_object)
                    .cloned();
                (occurrence.line, map)
            })
    };
    let (line, mut map) = match existing {
        Some((line, map)) => (line, map.unwrap_or_default()),
        None => (line_hint, serde_json::Map::new()),
    };
    update(&mut map);
    let occurrence = s.item(line, "command", Value::Object(map));
    let activity = s.activity_mut(index);
    if let Some(position) = activity
        .details
        .iter()
        .rposition(|occurrence| occurrence.role == "command")
    {
        activity.details[position] = occurrence;
    } else {
        activity.details.push(occurrence);
    }
}

fn set_tool_result(s: &mut Session, index: usize, occurrence: Occurrence) {
    let activity = s.activity_mut(index);
    if let Some(position) = activity
        .details
        .iter()
        .position(|existing| existing.role == "tool_output")
    {
        let existing = &activity.details[position];
        let delivered = existing
            .reference
            .as_deref()
            .is_some_and(|reference| reference.starts_with("call:"));
        if delivered && existing.content_id == occurrence.content_id {
            return;
        }
        activity.details[position] = occurrence;
    } else {
        activity.details.push(occurrence);
    }
}

fn tool_execution_id(s: &Session, index: usize) -> Option<String> {
    s.activities[index]
        .records
        .iter()
        .rev()
        .find_map(|record| record.native.get("execution_id").and_then(native_string))
}

fn tool_invocation_id(s: &Session, index: usize) -> Option<String> {
    s.activities[index]
        .records
        .iter()
        .rev()
        .find_map(|record| record.native.get("invocation_id").and_then(native_string))
}

fn update_command_output_for_tool(s: &mut Session, tool_index: usize, text: &str, line: usize) {
    let execution = tool_execution_id(s, tool_index);
    let invocation = tool_invocation_id(s, tool_index);
    let command = find_command(s, None, invocation.as_deref(), execution.as_deref());
    if let Some(command) = command {
        update_command_detail(s, command, line, |map| {
            map.insert("output".into(), Value::String(text.to_owned()));
        });
    }
}

pub(super) fn response_calls<'a>(event: &'a Value, body: &'a Value) -> &'a [Value] {
    let recorded = body["native"]["tool_calls"]
        .as_array()
        .filter(|calls| !calls.is_empty());
    let event_calls = event["tool_calls"].as_array();
    recorded.or(event_calls).map(Vec::as_slice).unwrap_or(&[])
}

fn native_request(
    s: &mut Session,
    bytes: Option<Vec<u8>>,
    n: usize,
    p: &Value,
    scope: (&str, &Option<String>),
    mut obs: Observation,
    end: bool,
) {
    let (request, turn) = scope;
    let field = if end { "response" } else { "payload" };
    obs.native.insert(field.into(), p[field].clone());
    insert_native_fields(
        &mut obs,
        p,
        &[
            "protocol",
            "finish_reason",
            "tool_calls",
            "model",
            "provider",
        ],
    );
    let parsed = bytes.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let valid = parsed.as_ref().is_some_and(Value::is_object);
    let body = parsed.unwrap_or_default();
    if end {
        let narration = super::narration::Capture::read(&body, n).map(|mut capture| {
            capture.partial |= p["partial"] == true
                || matches!(p["outcome"].as_str(), Some("error" | "failed" | "cancelled" | "canceled" | "interrupted"));
            capture
        });
        let finish_reason = body["native"]["finish_reason"]
            .as_str()
            .or_else(|| p["finish_reason"].as_str());
        let mut outputs = Vec::new();
        if valid {
            if let Some(reasoning) = body["reasoning"].as_str().filter(|text| !text.is_empty()) {
                outputs.push(s.item(n, "reasoning", Value::String(reasoning.to_owned())));
            }
            if let Some(capture) = &narration {
                for role in ["commentary", "assistant"] {
                    let content: String = capture
                        .segments
                        .iter()
                        .filter(|segment| segment.role == role)
                        .filter_map(|segment| segment.text.as_deref())
                        .collect();
                    if !content.is_empty() {
                        let mut occurrence = s.item(n, "assistant", Value::String(content));
                        occurrence.phase = (role == "commentary").then(|| SharedStr::from(role));
                        outputs.push(occurrence);
                    }
                }
            } else if let Some(content) = body["content"].as_str().filter(|text| !text.is_empty()) {
                let mut occurrence = s.item(n, "assistant", Value::String(content.to_owned()));
                occurrence.phase = match finish_reason {
                    Some("stop") => Some(SharedStr::from("final_answer")),
                    Some("tool_calls") => Some(SharedStr::from("commentary")),
                    _ => None,
                };
                outputs.push(occurrence);
            }
            if body["partial"].as_bool() == Some(true) {
                obs.native.insert("partial".into(), Value::Bool(true));
            }
        } else {
            outputs.push(s.item(n, "assistant", Value::Null));
        }
        let model_id = s.activity_id(&Kind::Model, turn, request);
        {
            let round = s
                .activity(Kind::Model, turn.clone(), request.to_owned(), obs)
                .round
                .as_mut()
                .unwrap();
            if !valid {
                round
                    .gaps
                    .push(format!("missing, malformed or mismatched {field}"));
            }
            if p["redacted"] == true {
                round.gaps.push("redacted payload".into());
            }
            round.outputs = outputs;
            round.narration = narration;
            if p["usage"].is_object() {
                round.usage = Some(p["usage"].clone());
            }
        }
        for (position, call) in response_calls(p, &body).iter().enumerate() {
            let provider_call_id = call["provider_call_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
            let name = call["name"].as_str().filter(|name| !name.is_empty());
            let arguments = match call.get("arguments") {
                Some(Value::Null) | None => Value::Null,
                Some(value) => value.clone(),
            };
            let ordinal = call["ordinal"].as_u64().unwrap_or(position as u64);
            let provider_index = call["provider_index"].as_u64().unwrap_or(ordinal);
            let mut record = observe(n, p, p, "request_end");
            record.duration_ms = None;
            record.native.remove("time_to_first_token_ms");
            insert_native_fields(
                &mut record,
                p,
                &["request_id", "turn_id", "status", "outcome"],
            );
            record.native.insert("ordinal".into(), Value::from(ordinal));
            record
                .native
                .insert("provider_index".into(), Value::from(provider_index));
            if let Some(id) = &provider_call_id {
                record
                    .native
                    .insert("provider_call_id".into(), Value::String(id.clone()));
            }
            if let Some(name) = name {
                record
                    .native
                    .insert("name".into(), Value::String(name.to_owned()));
            }
            let existing = find_tool(s, turn.as_deref(), provider_call_id.as_deref(), None, None);
            let index = if let Some(index) = existing {
                s.activity_mut(index).records.push(record);
                index
            } else {
                let tool_key = tool_key(provider_call_id.as_deref(), None, n);
                let tool_id = s.activity_id(&Kind::Tool, turn, &tool_key);
                s.activity(Kind::Tool, turn.clone(), tool_key, record);
                activity_index(s, &tool_id).expect("native tool activity inserted")
            };
            let detail = s.item(
                n,
                "tool_call",
                serde_json::json!({
                    "name": name,
                    "arguments": arguments,
                    "provider_call_id": provider_call_id,
                    "ordinal": ordinal,
                    "provider_index": provider_index,
                }),
            );
            let activity = s.activity_mut(index);
            if let Some(position) = activity
                .details
                .iter()
                .position(|existing| existing.role == "tool_call")
            {
                activity.details[position] = detail;
            } else {
                activity.details.push(detail);
            }
            set_parent_link(s.activity_mut(index), model_id.clone(), Evidence::Recorded);
        }
    } else {
        let mut inputs = Vec::new();
        if let Some(messages) = body["messages"].as_array() {
            for message in messages {
                let role = message["role"].as_str().unwrap_or("unknown");
                if role == "user" {
                    if let Some(text) = user_message_text(&message["content"]) {
                        set_title_fallback(s, &text);
                    }
                }
                match role {
                    "tool" => {
                        let call_id = message["tool_call_id"]
                            .as_str()
                            .filter(|id| !id.is_empty())
                            .map(str::to_owned);
                        let mut occurrence = s.item(n, "tool_output", message["content"].clone());
                        occurrence.reference = call_id
                            .as_deref()
                            .map(|id| SharedStr::from(format!("call:{id}")));
                        if let Some(id) = call_id.as_deref() {
                            if let Some(tool) = find_tool(s, turn.as_deref(), Some(id), None, None)
                            {
                                set_tool_result(s, tool, occurrence.clone());
                                if let Some(content) = message["content"].as_str() {
                                    update_command_output_for_tool(s, tool, content, n);
                                }
                            }
                        }
                        inputs.push(occurrence);
                    }
                    "assistant" if message["content"].as_str().is_some_and(str::is_empty) => {
                        // Tool-call-only or reasoning-only assistant history carries no message text.
                    }
                    _ => {
                        inputs.push(s.item(n, role, message["content"].clone()));
                    }
                }
            }
        } else {
            inputs.push(s.item(n, "unknown", Value::Null));
        }
        let round = s
            .activity(Kind::Model, turn.clone(), request.to_owned(), obs)
            .round
            .as_mut()
            .unwrap();
        if !valid || body["messages"].as_array().is_none() {
            round
                .gaps
                .push(format!("missing, malformed or mismatched {field}"));
        }
        if inputs.iter().any(|item| item.content_id.is_none()) {
            round
                .gaps
                .push(format!("missing, malformed or mismatched {field}"));
        }
        if p["redacted"] == true {
            round.gaps.push("redacted payload".into());
        }
        round.inputs = inputs;
    }
    reconcile_native_links(s);
}

fn native_invocation(
    s: &mut Session,
    n: usize,
    p: &Value,
    mut obs: Observation,
    turn: &Option<String>,
) {
    let provider_call_id = p["provider_call_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let invocation_id = native_string(&p["invocation_id"]);
    let execution_id = native_string(&p["execution_id"]);
    insert_native_fields(
        &mut obs,
        p,
        &[
            "provider_call_id",
            "invocation_id",
            "execution_id",
            "dispatch_id",
            "request_id",
            "ordinal",
            "provider_index",
        ],
    );
    if let Some(id) = &provider_call_id {
        obs.native
            .insert("call_id".into(), Value::String(id.clone()));
    }
    let existing = find_tool(
        s,
        turn.as_deref(),
        provider_call_id.as_deref(),
        invocation_id.as_deref(),
        execution_id.as_deref(),
    );
    let index = if let Some(index) = existing {
        s.activity_mut(index).records.push(obs);
        index
    } else {
        let tool_key = tool_key(provider_call_id.as_deref(), invocation_id.as_deref(), n);
        let tool_id = s.activity_id(&Kind::Tool, turn, &tool_key);
        s.activity(Kind::Tool, turn.clone(), tool_key, obs);
        activity_index(s, &tool_id).expect("native invocation activity inserted")
    };
    if !s.activities[index]
        .details
        .iter()
        .any(|occurrence| occurrence.role == "tool_call")
    {
        let detail = s.item(
            n,
            "tool_call",
            serde_json::json!({
                "name": Value::Null,
                "arguments": Value::Null,
                "provider_call_id": provider_call_id,
                "invocation_id": invocation_id,
            }),
        );
        s.activity_mut(index).details.push(detail);
    }
    reconcile_native_links(s);
}

fn native_result(
    s: &mut Session,
    n: usize,
    p: &Value,
    mut obs: Observation,
    turn: &Option<String>,
) {
    let provider_call_id = p["provider_call_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let invocation_id = native_string(&p["invocation_id"]);
    let execution_id = native_string(&p["execution_id"]);
    insert_native_fields(
        &mut obs,
        p,
        &[
            "provider_call_id",
            "invocation_id",
            "execution_id",
            "request_id",
            "ordinal",
            "provider_index",
            "status",
            "error_kind",
            "artifact_status",
        ],
    );
    if let Some(id) = &provider_call_id {
        obs.native
            .insert("call_id".into(), Value::String(id.clone()));
    }
    let existing = find_tool(
        s,
        turn.as_deref(),
        provider_call_id.as_deref(),
        invocation_id.as_deref(),
        execution_id.as_deref(),
    );
    let index = if let Some(index) = existing {
        s.activity_mut(index).records.push(obs);
        index
    } else {
        let tool_key = tool_key(provider_call_id.as_deref(), invocation_id.as_deref(), n);
        let tool_id = s.activity_id(&Kind::Tool, turn, &tool_key);
        s.activity(Kind::Tool, turn.clone(), tool_key, obs);
        activity_index(s, &tool_id).expect("native result activity inserted")
    };
    let _ = index;
    reconcile_native_links(s);
}

fn execution_start(
    s: &mut Session,
    n: usize,
    p: &Value,
    mut obs: Observation,
    turn: &Option<String>,
) {
    let invocation_id = native_string(&p["invocation_id"]);
    let execution_id = native_string(&p["execution_id"]);
    let activity_turn = turn.clone().or_else(|| native_string(&p["origin_turn"]));
    insert_native_fields(
        &mut obs,
        p,
        &[
            "execution_id",
            "invocation_id",
            "dispatch_id",
            "origin_request",
            "origin_turn",
            "process_started",
            "timeout_s",
            "timeout_clamped",
        ],
    );
    let key = execution_key(p, n);
    let id = s.activity_id(&Kind::Command, &activity_turn, &key);
    s.activity(Kind::Command, activity_turn, key, obs);
    let index = activity_index(s, &id).expect("execution start activity inserted");
    update_command_detail(s, index, n, |map| {
        for field in [
            "command",
            "cwd",
            "dialect",
            "executable",
            "timeout_s",
            "timeout_clamped",
        ] {
            if !p[field].is_null() {
                map.insert(field.into(), p[field].clone());
            }
        }
    });
    let _ = (invocation_id, execution_id);
    reconcile_native_links(s);
}

fn execution_end(
    s: &mut Session,
    n: usize,
    p: &Value,
    mut obs: Observation,
    turn: &Option<String>,
) {
    let activity_turn = turn.clone().or_else(|| native_string(&p["origin_turn"]));
    insert_native_fields(
        &mut obs,
        p,
        &[
            "execution_id",
            "invocation_id",
            "dispatch_id",
            "origin_request",
            "origin_turn",
            "outcome",
            "exit_code",
            "signal",
            "detail",
            "cleanup",
            "cleanup_reason",
            "capture_status",
            "artifact_status",
            "omitted_bytes",
            "omitted_lines",
            "artifact",
        ],
    );
    let key = execution_key(p, n);
    let id = s.activity_id(&Kind::Command, &activity_turn, &key);
    s.activity(Kind::Command, activity_turn.clone(), key, obs);
    let index = activity_index(s, &id).expect("execution end activity inserted");
    if let Some(observation) = p["observation"].as_str() {
        update_command_detail(s, index, n, |map| {
            map.insert("output".into(), Value::String(observation.to_owned()));
        });
    }
    reconcile_native_links(s);
    if let Some(observation) = p["observation"].as_str() {
        let execution_id = native_string(&p["execution_id"]);
        let invocation_id = native_string(&p["invocation_id"]);
        if let Some(tool) = find_tool(
            s,
            activity_turn.as_deref(),
            None,
            invocation_id.as_deref(),
            execution_id.as_deref(),
        ) {
            let occurrence = s.item(n, "tool_output", Value::String(observation.to_owned()));
            set_tool_result(s, tool, occurrence);
        }
    }
}

fn execution_attempt(
    s: &mut Session,
    n: usize,
    p: &Value,
    mut obs: Observation,
    turn: &Option<String>,
) {
    let activity_turn = turn.clone().or_else(|| native_string(&p["origin_turn"]));
    insert_native_fields(
        &mut obs,
        p,
        &[
            "execution_id",
            "invocation_id",
            "dispatch_id",
            "origin_request",
            "origin_turn",
            "disposition",
            "reason",
            "executed",
        ],
    );
    let key = execution_key(p, n);
    let id = s.activity_id(&Kind::Command, &activity_turn, &key);
    s.activity(Kind::Command, activity_turn, key, obs);
    let index = activity_index(s, &id).expect("execution attempt activity inserted");
    update_command_detail(s, index, n, |map| {
        for field in ["disposition", "reason"] {
            if !p[field].is_null() {
                map.insert(field.into(), p[field].clone());
            }
        }
    });
    reconcile_native_links(s);
}

fn file_changes(s: &mut Session, n: usize, p: &Value, mut obs: Observation, turn: &Option<String>) {
    insert_native_fields(&mut obs, p, &["batch_id", "turn_id", "request_id", "files"]);
    let key = if !p["batch_id"].is_null() {
        key(&p["batch_id"], n)
    } else {
        key(&Value::Null, n)
    };
    let id = s.activity_id(&Kind::FileChange, turn, &key);
    let detail = s.item(
        n,
        "file_change",
        serde_json::json!({
            "files": p["files"],
            "batch_id": p["batch_id"],
            "request_id": p["request_id"],
        }),
    );
    let activity = s.activity(Kind::FileChange, turn.clone(), key, obs);
    if let Some(position) = activity
        .details
        .iter()
        .position(|existing| existing.role == "file_change")
    {
        activity.details[position] = detail;
    } else {
        activity.details.push(detail);
    }
    let _ = id;
    reconcile_native_links(s);
}

pub(super) fn read(s: &mut Session, bytes: Option<Vec<u8>>, n: usize, p: &Value) {
    let event = p["kind"].as_str().unwrap_or_default();
    if let Some(session) = id(&p["session_id"]) {
        if s.session_id.get_or_insert(session.clone()) != &session {
            s.diagnostics.push((n, "foreign session".into()));
            return;
        }
    }
    let turn = id(&p["turn_id"]);
    let mut obs = observe(n, p, p, event);
    let request = key(&p["request_id"], n);
    match event {
        "session_start" => {
            if let Some(title) = p.get("title").and_then(title_metadata) {
                s.metadata.title = title;
            }
            if let Some(repository) = p.get("repository").and_then(repository_metadata) {
                s.metadata.repository = repository;
            }
            s.records.push(obs);
        }
        "metadata_update" => {
            // Metadata is not activity: it changes only the shared title and
            // never contributes an observation, brick, context entry or round.
            if let Some(title) = p.get("title").and_then(title_metadata) {
                s.metadata.title = title;
            }
        }
        "repository_update" => {
            // Repository metadata is not activity either: it only updates the
            // shared metadata and never contributes an observation, brick,
            // context entry or model round.
            if let Some(repository) = p.get("repository").and_then(repository_metadata) {
                s.metadata.repository = repository;
            }
        }
        "session_end" => s.records.push(obs),
        "turn_start" | "turn_end" => {
            if event == "turn_start" {
                if let Some(question) = user_question(p) {
                    set_title_fallback(s, question);
                }
            }
            if event == "turn_end" {
                // Only the recorder's turn-end identity can promote ordered
                // assistant text to a final answer, including during replay.
                let answer_request = &p["answer_request_id"];
                if id(answer_request).is_some() {
                    insert_native_fields(&mut obs, p, &["answer_request_id"]);
                    let model = s.activity_id(&Kind::Model, &turn, &key(answer_request, n));
                    if let Some(index) = activity_index(s, &model) {
                        if let Some(round) = s.activity_mut(index).round.as_mut() {
                            for output in &mut round.outputs {
                                if output.role == "assistant"
                                    && (round.narration.is_none()
                                        || output.phase.is_none())
                                {
                                    output.phase = Some(SharedStr::from("final_answer"));
                                }
                            }
                        }
                    }
                }
            }
            if let Some(t) = turn {
                s.turns.entry(t).or_default().push(obs)
            } else {
                s.diagnostics.push((n, "missing turn".into()))
            }
        }
        "request_start" | "request_end" | "retrieval" => {
            if event == "retrieval" {
                let field = "payload";
                obs.native.insert(field.into(), p[field].clone());
                let bytes =
                    bytes.filter(|b| p["sha256"].as_str().is_none_or(|hash| digest(b) == hash));
                obs.native.insert("need".into(), p["need"].clone());
                let item = s.item(
                    n,
                    "result",
                    bytes.and_then(|b| String::from_utf8(b).ok()).into(),
                );
                let parent = s.activity_id(&Kind::Model, &turn, &request);
                let a = s.activity(Kind::Retrieval, turn, key(&p["retrieval_id"], n), obs);
                if p["request_id"].is_null() {
                    a.gaps.push("missing request link".into())
                } else {
                    a.links.push(Link::RequestedBy(parent))
                }
                a.details.push(item);
                return;
            }
            let end = event == "request_end";
            let field = if end { "response" } else { "payload" };
            let native = p["protocol"].is_string()
                || bytes
                    .as_deref()
                    .and_then(|b| serde_json::from_slice::<Value>(b).ok())
                    .is_some_and(|body| is_native_request(p, &body))
                || is_native_request(p, &Value::Null);
            if native {
                native_request(s, bytes, n, p, (&request, &turn), obs, end);
                return;
            }
            obs.native.insert(field.into(), p[field].clone());
            let bytes = bytes.filter(|b| p["sha256"].as_str().is_none_or(|hash| digest(b) == hash));
            let body = bytes
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .unwrap_or_default();
            let items = if end {
                obs.native.insert("partial".into(), body["partial"].clone());
                vec![s.item(n, "assistant", body["content"].clone())]
            } else if let Some(messages) = body["messages"].as_array() {
                for message in messages {
                    if message["role"].as_str() == Some("user") {
                        if let Some(text) = user_message_text(&message["content"]) {
                            set_title_fallback(s, &text);
                            break;
                        }
                    }
                }
                messages
                    .iter()
                    .map(|m| {
                        s.item(
                            n,
                            m["role"].as_str().unwrap_or("unknown"),
                            m["content"].clone(),
                        )
                    })
                    .collect()
            } else {
                vec![s.item(n, "unknown", Value::Null)]
            };
            let r = s
                .activity(Kind::Model, turn, request, obs)
                .round
                .as_mut()
                .unwrap();
            if items.iter().any(|i| i.content_id.is_none()) {
                r.gaps
                    .push(format!("missing, malformed or mismatched {field}"))
            }
            if p["redacted"] == true {
                r.gaps.push("redacted payload".into())
            }
            if end {
                r.outputs = items;
                if p["usage"].is_object() {
                    r.usage = Some(p["usage"].clone())
                }
            } else {
                r.inputs = items
            }
        }
        "native_invocation" => native_invocation(s, n, p, obs, &turn),
        "native_result" => native_result(s, n, p, obs, &turn),
        "execution_start" => execution_start(s, n, p, obs, &turn),
        "execution_end" => execution_end(s, n, p, obs, &turn),
        "execution_attempt" => execution_attempt(s, n, p, obs, &turn),
        "file_changes" => file_changes(s, n, p, obs, &turn),
        "native_batch" | "turn_amend" => {}
        _ => s.diagnostics.push((n, format!("unknown {event}"))),
    }
}

pub fn finish(s: &mut Session) {
    reconcile_native_links(s);
    let models: Vec<_> = s
        .execution()
        .filter(|a| a.round.is_some())
        .map(|a| a.id.clone())
        .collect();
    let mut updates: Vec<(usize, bool, Vec<&'static str>, Vec<&'static str>)> = Vec::new();
    for (idx, a) in s.activities.iter().enumerate() {
        let unresolved = a
            .links
            .iter()
            .any(|l| matches!(l,Link::RequestedBy(id) if !models.contains(id)));
        let mut round_gaps: Vec<&'static str> = Vec::new();
        let mut native_gaps: Vec<&'static str> = Vec::new();
        if a.round.is_some() {
            for event in ["request_start", "request_end"] {
                if !a.records.iter().any(|o| o.event == event) {
                    round_gaps.push(if event == "request_start" {
                        "missing request_start"
                    } else {
                        "missing request_end"
                    });
                }
            }
        }
        if a.kind == Kind::Tool {
            let has_call = a
                .details
                .iter()
                .any(|occurrence| occurrence.role == "tool_call");
            let has_result = a
                .details
                .iter()
                .any(|occurrence| occurrence.role.ends_with("_output"))
                || a.records
                    .iter()
                    .any(|record| record.event == "native_result");
            if !has_call {
                native_gaps.push("missing call");
            }
            if !has_result {
                native_gaps.push("missing result");
            }
        }
        if a.kind == Kind::Command
            && a.records
                .iter()
                .any(|record| record.event == "execution_start")
            && !a.records.iter().any(|record| {
                matches!(record.event.as_str(), "execution_end" | "execution_attempt")
            })
        {
            native_gaps.push("missing execution_end");
        }
        if unresolved || !round_gaps.is_empty() || !native_gaps.is_empty() {
            updates.push((idx, unresolved, round_gaps, native_gaps));
        }
    }
    for (idx, unresolved, round_gaps, native_gaps) in updates {
        let a = s.activity_mut(idx);
        if unresolved {
            a.gaps.push("unresolved request".into());
        }
        for gap in native_gaps {
            a.gaps.push(gap.into());
        }
        if let Some(r) = &mut a.round {
            for gap in round_gaps {
                r.gaps.push(gap.into());
            }
        }
    }
}

pub(crate) fn recordings(
    root: &Path,
    seen: &std::collections::HashSet<PathBuf>,
) -> io::Result<Vec<PathBuf>> {
    if !root.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("invalid pane root"));
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let file = entry.path().join("events.jsonl");
        if seen.contains(&file) {
            continue;
        }
        match file.symlink_metadata() {
            Ok(m) if m.is_file() && m.len() == 0 => continue,
            Ok(m)
                if m.is_file()
                    && file.canonicalize()?.parent().and_then(Path::parent)
                        == Some(root.canonicalize()?.as_path()) =>
            {
                found.push(file);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            _ => return Err(io::Error::other("invalid gev recording")),
        }
    }
    // `read_dir` order is filesystem-dependent (for example APFS differs from
    // ext4/ntfs); sort so duplicate-identity discovery keeps a deterministic
    // path across platforms.
    found.sort();
    Ok(found)
}

pub(crate) fn ended(session: &Session) -> bool {
    session.records.last().is_some_and(|o| {
        o.event == "session_end"
            && session
                .raw_records
                .last_key_value()
                .is_some_and(|(&line, _)| line == o.line)
    })
}
