use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct State {
    turn: Option<String>,
    window: Option<String>,
    history: Vec<(Option<u64>, Occurrence)>,
    // Index into append-only activities. A usage-first round can still accept output.
    current: Option<usize>,
    compaction: usize,
    base_instructions: Option<usize>,
    messages: std::collections::BTreeMap<(String, String), MessageMatch>,
    commands: Vec<usize>,
    reconcile_dirty: bool,
    // Derived per-tool/command evidence is valid until its append-only
    // records/details lengths change; referenced content entries are immutable.
    cached_tools: Vec<Option<CachedTool>>,
    cached_commands: Vec<Option<CachedCommand>>,
    #[cfg(test)]
    eager: bool,
}

#[derive(Default)]
struct MessageMatch {
    activity: Option<usize>,
    completion: Option<(Option<String>, Observation)>,
    ambiguous: bool,
}

impl MessageMatch {
    // Either side can arrive first. Reused IDs cannot prove ownership.
    fn reconcile(&mut self, s: &mut Session) {
        let Some(index) = self.activity else { return };
        if self.ambiguous || s.activities[index].message_completion.is_some() {
            let clear = s.activities[index].message_completion.is_some();
            self.ambiguous = true;
            if clear {
                s.activity_mut(index).message_completion = None;
            }
        } else if let Some((turn, record)) = self.completion.take() {
            if turn.is_none()
                || s.activities[index].turn.is_none()
                || turn == s.activities[index].turn
            {
                s.activity_mut(index).message_completion = Some(Box::new(record));
            } else {
                self.ambiguous = true;
            }
        }
    }
}

fn apply_command_parent(s: &mut Session, index: usize, chosen: Option<(String, Evidence)>) {
    let unchanged = {
        let command = &s.activities[index];
        let mut parents = command
            .links
            .iter()
            .enumerate()
            .filter_map(|(pos, link)| match link {
                Link::Parent { parent, evidence } => Some((pos, parent.as_str(), *evidence)),
                _ => None,
            });
        match (parents.next(), parents.next(), chosen.as_ref()) {
            (None, None, None) => true,
            (Some((pos, parent, evidence)), None, Some((want, want_evidence))) => {
                pos + 1 == command.links.len()
                    && parent == want.as_str()
                    && evidence == *want_evidence
            }
            _ => false,
        }
    };
    if unchanged {
        return;
    }
    let command = s.activity_mut(index);
    command
        .links
        .retain(|link| !matches!(link, Link::Parent { .. }));
    if let Some((parent, evidence)) = chosen {
        command.links.push(Link::Parent { parent, evidence });
    }
}

fn completed_item(n: usize, row: &Value, p: &Value, i: &Value, t: &str) -> Observation {
    let mut record = observe(n, row, i, t);
    for field in ["started_at_ms", "completed_at_ms"] {
        if let Some(value) = p[field].as_u64() {
            record.native.insert(field.into(), value.into());
        }
    }
    record.duration_ms = record
        .duration_ms
        .or_else(|| i["durationMs"].as_u64())
        .or_else(|| p["duration_ms"].as_u64());
    record
}

fn item(s: &mut Session, n: usize, p: &Value) -> Occurrence {
    let kind = p["type"].as_str().unwrap_or("unknown");
    let role = p["role"].as_str().unwrap_or(kind);
    let value = match kind {
        "message" | "agent_message" => p["content"].clone(),
        "reasoning" if p["summary"].as_array().is_some_and(|v| !v.is_empty()) => {
            p["summary"].clone()
        }
        "reasoning" => p["content"].clone(),
        "function_call" | "custom_tool_call" => {
            serde_json::json!({"name":p["name"],"arguments":p["arguments"],"input":p["input"],"call_id":p["call_id"]})
        }
        "function_call_output" | "custom_tool_call_output" => p["output"].clone(),
        _ => Value::Null,
    };
    let mut o = s.item(n, role, value);
    o.phase = id(&p["phase"]).map(SharedStr::from);
    o.status = id(&p["status"]).map(SharedStr::from);
    o
}

fn non_empty(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Decode the recorded `session_meta.git` value. Codex records the branch and
/// commit hash (and sometimes a repository URL) at session creation; it never
/// records a repository root, name or file status, so those stay unset rather
/// than being inferred or queried from Git. `null` is explicit absence.
fn repository_metadata(value: &Value) -> Option<SessionRepository> {
    match value {
        Value::Null => Some(SessionRepository::Cleared),
        Value::Object(object) => Some(SessionRepository::Present(Repository {
            branch: non_empty(object.get("branch")),
            head: non_empty(object.get("commit_hash")),
            ..Repository::default()
        })),
        _ => None,
    }
}

fn unresolved(s: &mut Session, mut obs: Observation, row: &Value, why: &str) {
    s.diagnostics.push((obs.line, why.into()));
    obs.native.insert("unresolved".into(), row.clone());
    s.records.push(obs);
}

// Missing turn IDs are wildcards only for a unique native match.
fn time_ms(raw: &str) -> Option<u64> {
    if let Ok(ms) = raw.parse::<i64>() {
        return u64::try_from(ms).ok();
    }
    let ts =
        time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339).ok()?;
    u64::try_from(ts.unix_timestamp_nanos() / 1_000_000).ok()
}

fn observation_ms(r: &Observation) -> Option<u64> {
    r.observed_at.as_deref().and_then(time_ms)
}

fn activity_time_ms(a: &Activity) -> Option<u64> {
    a.records.iter().filter_map(observation_ms).min()
}

fn command_start_ms(a: &Activity) -> Option<u64> {
    a.records
        .iter()
        .find_map(|r| r.native.get("started_at_ms").and_then(Value::as_u64))
}

fn occurrence_value<'a>(s: &'a Session, o: &'a Occurrence) -> Option<&'a Value> {
    o.content_id.as_deref().and_then(|id| s.content_value(id))
}

#[cfg(test)]
fn value_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => out.push(s.clone()),
        Value::Array(items) => {
            for item in items {
                value_strings(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                out.push(text.to_owned());
            } else if let Some(text) = map.get("output").and_then(Value::as_str) {
                out.push(text.to_owned());
            } else if let Some(text) = map.get("content").and_then(Value::as_str) {
                out.push(text.to_owned());
            }
        }
        _ => (),
    }
}

#[cfg(test)]
fn occurrence_texts(s: &Session, o: &Occurrence) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(value) = occurrence_value(s, o) {
        value_strings(value, &mut out);
    }
    out
}

#[cfg(test)]
fn result_texts(s: &Session, a: &Activity) -> Vec<String> {
    let mut out = Vec::new();
    for o in a.details.iter().filter(|o| o.role.ends_with("_output")) {
        value_strings(occurrence_value(s, o).unwrap_or(&Value::Null), &mut out);
    }
    out
}

fn running_cell_id(text: &str) -> Option<String> {
    let marker = "Script running with cell ID ";
    let rest = &text[text.find(marker)? + marker.len()..];
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    (end > 0).then(|| rest[..end].to_owned())
}

fn is_wait_tool(s: &Session, a: &Activity) -> bool {
    a.details
        .iter()
        .filter(|o| matches!(o.role.as_str(), "function_call" | "custom_tool_call"))
        .filter_map(|o| occurrence_value(s, o))
        .any(|v| v["name"].as_str() == Some("wait"))
}

fn wait_cell_id(s: &Session, a: &Activity) -> Option<String> {
    for o in a
        .details
        .iter()
        .filter(|o| matches!(o.role.as_str(), "function_call" | "custom_tool_call"))
    {
        let v = occurrence_value(s, o)?;
        if v["name"].as_str() != Some("wait") {
            continue;
        }
        let args = &v["arguments"];
        let parsed = args
            .as_str()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        let object = parsed.as_ref().unwrap_or(args);
        if let Some(cell) = object.get("cell_id").and_then(id) {
            return Some(cell);
        }
    }
    None
}

fn occurrence_time_ms(a: &Activity, o: &Occurrence) -> Option<u64> {
    a.records
        .iter()
        .find(|r| r.line == o.line)
        .and_then(observation_ms)
        .or_else(|| {
            a.records
                .iter()
                .rev()
                .filter(|r| r.event.ends_with("_output"))
                .find_map(observation_ms)
        })
}

#[cfg(test)]
fn terminal_times(s: &Session, tools: &[usize]) -> BTreeMap<usize, u64> {
    let mut owners: BTreeMap<String, usize> = BTreeMap::new();
    for &idx in tools {
        let a = &s.activities[idx];
        if is_wait_tool(s, a) {
            continue;
        }
        for text in result_texts(s, a) {
            if let Some(cell) = running_cell_id(&text) {
                owners.entry(cell).or_insert(idx);
            }
        }
    }
    let mut terminal: BTreeMap<usize, u64> = BTreeMap::new();
    let mut end = |idx: usize, ts: u64| {
        terminal
            .entry(idx)
            .and_modify(|current| *current = (*current).min(ts))
            .or_insert(ts);
    };
    for &idx in tools {
        let a = &s.activities[idx];
        let wait_cell = is_wait_tool(s, a).then(|| wait_cell_id(s, a)).flatten();
        for o in a.details.iter().filter(|o| o.role.ends_with("_output")) {
            let texts = occurrence_texts(s, o);
            let running = texts.iter().any(|text| running_cell_id(text).is_some());
            let Some(ts) = occurrence_time_ms(a, o) else {
                continue;
            };
            if let Some(cell) = &wait_cell {
                if !running {
                    if let Some(&owner) = owners.get(cell) {
                        end(owner, ts);
                    }
                }
            } else if !running {
                end(idx, ts);
            }
        }
    }
    terminal
}

#[cfg(test)]
fn argument_command_matches(v: &Value, script: &str) -> bool {
    let same = |value: &Value| match value {
        Value::String(s) => s == script,
        Value::Array(items) => items.iter().any(|item| item.as_str() == Some(script)),
        _ => false,
    };
    ["cmd", "command", "script", "code"]
        .into_iter()
        .any(|key| v.get(key).is_some_and(|value| same(value)))
}

pub(crate) fn decode_js_string(raw: &str) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    if !raw.contains('\\') {
        return Some(Cow::Borrowed(raw));
    }
    let mut decoded = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }
        let escape = chars.next()?;
        match escape {
            'n' => decoded.push('\n'),
            'r' => decoded.push('\r'),
            't' => decoded.push('\t'),
            'b' => decoded.push('\u{0008}'),
            'f' => decoded.push('\u{000c}'),
            'v' => decoded.push('\u{000b}'),
            '0' => {
                if chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return None;
                }
                decoded.push('\0');
            }
            '1'..='9' => return None,
            '\\' => decoded.push('\\'),
            '\'' => decoded.push('\''),
            '"' => decoded.push('"'),
            '`' => decoded.push('`'),
            '/' => decoded.push('/'),
            '$' => decoded.push('$'),
            '\n' => (),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            'x' => {
                let mut digits = String::new();
                for _ in 0..2 {
                    let digit = chars.next()?;
                    if !digit.is_ascii_hexdigit() {
                        return None;
                    }
                    digits.push(digit);
                }
                if let Ok(value) = u32::from_str_radix(&digits, 16) {
                    decoded.push(char::from_u32(value)?);
                }
            }
            'u' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    let mut digits = String::new();
                    while let Some(&ch) = chars.peek() {
                        if ch == '}' {
                            break;
                        }
                        if !ch.is_ascii_hexdigit() || digits.len() >= 6 {
                            return None;
                        }
                        digits.push(chars.next().unwrap());
                    }
                    if chars.next() != Some('}') || digits.is_empty() {
                        return None;
                    }
                    let value = u32::from_str_radix(&digits, 16).ok()?;
                    decoded.push(char::from_u32(value)?);
                } else {
                    let mut digits = String::new();
                    for _ in 0..4 {
                        let digit = chars.next()?;
                        if !digit.is_ascii_hexdigit() {
                            return None;
                        }
                        digits.push(digit);
                    }
                    let value = u32::from_str_radix(&digits, 16).ok()?;
                    if (0xD800..=0xDBFF).contains(&value) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let mut low = String::new();
                        for _ in 0..4 {
                            let digit = chars.next()?;
                            if !digit.is_ascii_hexdigit() {
                                return None;
                            }
                            low.push(digit);
                        }
                        let low = u32::from_str_radix(&low, 16).ok()?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return None;
                        }
                        let scalar = 0x10000 + ((value - 0xD800) << 10) + (low - 0xDC00);
                        decoded.push(char::from_u32(scalar)?);
                    } else {
                        decoded.push(char::from_u32(value)?);
                    }
                }
            }
            _ => return None,
        }
    }
    Some(Cow::Owned(decoded))
}

fn quoted_literals(input: &str) -> Vec<std::borrow::Cow<'_, str>> {
    let mut literals = Vec::new();
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let quote = bytes[index];
        if !matches!(quote, b'`' | b'\'' | b'"') {
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        let mut escaped = false;
        let mut closed = None;
        while end < bytes.len() {
            let byte = bytes[end];
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if matches!(byte, b'\n' | b'\r') && quote != b'`' {
                break;
            } else if byte == quote {
                closed = Some(end);
                break;
            }
            end += 1;
        }
        if let Some(end) = closed {
            if let Ok(literal) = std::str::from_utf8(&bytes[start..end]) {
                if let Some(decoded) = decode_js_string(literal) {
                    literals.push(decoded);
                }
            }
            index = end + 1;
        } else {
            break;
        }
    }
    literals
}

fn template_matches(template: &str, script: &str) -> bool {
    if !template.contains("${") {
        return false;
    }
    let mut literals = Vec::new();
    let mut cursor = 0;
    while let Some(open) = template[cursor..].find("${") {
        let open = cursor + open;
        literals.push(&template[cursor..open]);
        let Some(close) = template[open + 2..].find('}') else {
            return false;
        };
        cursor = open + 2 + close + 1;
    }
    literals.push(&template[cursor..]);
    if literals.iter().map(|part| part.len()).sum::<usize>() < 8 {
        return false;
    }
    let Some(prefix) = literals.first() else {
        return false;
    };
    let Some(suffix) = literals.last() else {
        return false;
    };
    if !script.starts_with(prefix) || !script.ends_with(suffix) {
        return false;
    }
    let mut at = prefix.len();
    let limit = script.len().saturating_sub(suffix.len());
    for part in &literals[1..literals.len().saturating_sub(1)] {
        let Some(found) = script[at..limit].find(part) else {
            return false;
        };
        at += found + part.len();
    }
    at < limit
}

fn script_variants(script: &str) -> Vec<&str> {
    let mut variants = vec![script];
    for (open, close) in [("@'\n", "\n'@"), ("@'\r\n", "\r\n'@")] {
        if let Some(start) = script.find(open) {
            let body = start + open.len();
            if let Some(end) = script[body..].find(close) {
                let inner = &script[body..body + end];
                variants.push(inner);
                variants.push(inner.trim_end_matches(['\r', '\n']));
            }
        }
    }
    variants
}

#[cfg(test)]
fn tool_input_matches_script(input: &str, script: &str) -> bool {
    if input == script {
        return true;
    }
    let variants = script_variants(script);
    let stripped: Vec<&str> = variants
        .iter()
        .map(|variant| variant.trim_end_matches(['\r', '\n']))
        .collect();
    for literal in quoted_literals(input) {
        let literal = literal.trim_end_matches(['\r', '\n']);
        for candidate in &stripped {
            if !candidate.is_empty()
                && (literal == *candidate
                    || template_matches(literal, candidate)
                    || (literal.len() >= 16 && candidate.contains(literal)))
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
fn tool_call_matches_script(s: &Session, a: &Activity, script: &str) -> bool {
    if script.is_empty() {
        return false;
    }
    for o in a
        .details
        .iter()
        .filter(|o| matches!(o.role.as_str(), "function_call" | "custom_tool_call"))
    {
        let Some(v) = occurrence_value(s, o) else {
            continue;
        };
        if let Some(args) = v.get("arguments") {
            if let Some(raw) = args.as_str() {
                if raw == script {
                    return true;
                }
                if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                    if argument_command_matches(&parsed, script) {
                        return true;
                    }
                }
            } else if argument_command_matches(args, script) {
                return true;
            }
        }
        if let Some(input) = v.get("input").and_then(Value::as_str) {
            if tool_input_matches_script(input, script) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
fn text_matches_output(text: &str, output: &str) -> bool {
    if text == output {
        return true;
    }
    let Ok(parsed) = serde_json::from_str::<Value>(text.trim()) else {
        return false;
    };
    value_matches_output(&parsed, output)
}

#[cfg(test)]
fn value_matches_output(value: &Value, output: &str) -> bool {
    match value {
        Value::String(text) => text_matches_output(text, output),
        Value::Array(items) => items.iter().any(|item| value_matches_output(item, output)),
        Value::Object(map) => {
            if map.get("output").and_then(Value::as_str) == Some(output) {
                return true;
            }
            map.get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| text_matches_output(text, output))
        }
        _ => false,
    }
}

#[cfg(test)]
fn result_contains_output(s: &Session, a: &Activity, output: &str) -> bool {
    if output.is_empty() {
        return false;
    }
    a.details
        .iter()
        .filter(|o| o.role.ends_with("_output"))
        .filter_map(|o| occurrence_value(s, o))
        .any(|value| value_matches_output(value, output))
}

fn collect_session_ids(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if !trimmed.is_empty()
                && trimmed.len() <= 20
                && trimmed.chars().all(|c| c.is_ascii_digit())
            {
                out.insert(trimmed.to_owned());
            }
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    collect_session_ids(&parsed, out);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_session_ids(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(session) = map.get("session_id").and_then(id) {
                out.insert(session);
            }
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                collect_session_ids(&Value::String(text.to_owned()), out);
            }
        }
        _ => (),
    }
}

fn tool_session_ids(s: &Session, a: &Activity) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for o in a.details.iter().filter(|o| o.role.ends_with("_output")) {
        if let Some(value) = occurrence_value(s, o) {
            collect_session_ids(value, &mut out);
        }
    }
    out
}

struct CachedString {
    text: String,
    hash: u64,
}

impl CachedString {
    fn new(text: String) -> Self {
        let hash = value_hash(&text);
        Self { text, hash }
    }
}

struct CachedOutputDetail {
    running_cells: Vec<String>,
    ts: Option<u64>,
}

struct CachedTool {
    details_len: usize,
    records_len: usize,
    line: usize,
    call_ms: Option<u64>,
    wait: bool,
    wait_cell: Option<String>,
    session_ids: Vec<String>,
    output_details: Vec<CachedOutputDetail>,
    output_strings: Vec<CachedString>,
    argument_input_strings: Vec<CachedString>,
    literals: Vec<CachedString>,
    templates: Vec<usize>,
    first_output_line: Option<usize>,
}

struct CachedCommand {
    records_len: usize,
    details_len: usize,
    line: usize,
    start: Option<u64>,
    window: Option<String>,
    process: Option<String>,
    output: Option<CachedString>,
    script: Option<CachedString>,
    script_variants: Vec<CachedString>,
}

struct PreparedTool<'a> {
    idx: usize,
    line: usize,
    call_ms: Option<u64>,
    terminal: Option<u64>,
    turn: Option<&'a str>,
    wait: bool,
    wait_cell: Option<&'a str>,
    output_details: &'a [CachedOutputDetail],
    first_output_line: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommandReconciliation {
    ProcessRecorded,
    Full,
}

fn value_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn visit_value_strings<'v, F: FnMut(&str)>(value: &'v Value, f: &mut F) {
    match value {
        Value::String(s) => f(s),
        Value::Array(items) => {
            for item in items {
                visit_value_strings(item, f);
            }
        }
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                f(text);
            } else if let Some(text) = map.get("output").and_then(Value::as_str) {
                f(text);
            } else if let Some(text) = map.get("content").and_then(Value::as_str) {
                f(text);
            }
        }
        _ => (),
    }
}

fn visit_argument_scripts<F: FnMut(&str)>(value: &Value, f: &mut F) {
    for key in ["cmd", "command", "script", "code"] {
        if let Some(value) = value.get(key) {
            match value {
                Value::String(s) => f(s),
                Value::Array(items) => {
                    for item in items {
                        if let Some(s) = item.as_str() {
                            f(s);
                        }
                    }
                }
                _ => (),
            }
        }
    }
}

fn visit_output_candidates<F: FnMut(&str)>(value: &Value, f: &mut F) {
    match value {
        Value::String(text) => visit_output_text_candidates(text, f),
        Value::Array(items) => {
            for item in items {
                visit_output_candidates(item, f);
            }
        }
        Value::Object(map) => {
            if let Some(text) = map.get("output").and_then(Value::as_str) {
                f(text);
            }
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                visit_output_text_candidates(text, f);
            }
        }
        _ => (),
    }
}

fn visit_output_text_candidates<F: FnMut(&str)>(text: &str, f: &mut F) {
    f(text);
    if let Ok(parsed) = serde_json::from_str::<Value>(text.trim()) {
        visit_output_candidates(&parsed, f);
    }
}

fn trim_cow<'a>(cow: std::borrow::Cow<'a, str>) -> std::borrow::Cow<'a, str> {
    match cow {
        std::borrow::Cow::Borrowed(s) => {
            std::borrow::Cow::Borrowed(s.trim_end_matches(['\r', '\n']))
        }
        std::borrow::Cow::Owned(mut s) => {
            let len = s.trim_end_matches(['\r', '\n']).len();
            s.truncate(len);
            std::borrow::Cow::Owned(s)
        }
    }
}

fn terminal_end(terminal: &mut BTreeMap<usize, u64>, pos: usize, ts: u64) {
    terminal
        .entry(pos)
        .and_modify(|current| *current = (*current).min(ts))
        .or_insert(ts);
}

// Tool activities are append-only and content entries are immutable, so this
// derived evidence can be reused across reconciliation passes until the
// activity's records or details length changes.
fn prepare_tool_cache(s: &Session, idx: usize) -> CachedTool {
    let activity = &s.activities[idx];
    let wait = is_wait_tool(s, activity);
    let wait_cell = if wait {
        wait_cell_id(s, activity)
    } else {
        None
    };
    let call_ms = activity
        .records
        .iter()
        .filter(|r| matches!(r.event.as_str(), "function_call" | "custom_tool_call"))
        .filter_map(observation_ms)
        .min()
        .or_else(|| activity_time_ms(activity));
    let line = activity
        .records
        .iter()
        .map(|r| r.line)
        .min()
        .unwrap_or(usize::MAX);
    let first_output_line = activity
        .records
        .iter()
        .filter(|r| r.event.ends_with("_output"))
        .map(|r| r.line)
        .min();
    let session_ids: Vec<String> = if wait {
        Vec::new()
    } else {
        tool_session_ids(s, activity).into_iter().collect()
    };
    let mut output_details = Vec::new();
    let mut output_strings = Vec::new();
    for o in activity
        .details
        .iter()
        .filter(|o| o.role.ends_with("_output"))
    {
        let mut running_cells = Vec::new();
        if let Some(value) = occurrence_value(s, o) {
            visit_value_strings(value, &mut |text| {
                if let Some(cell) = running_cell_id(text) {
                    running_cells.push(cell);
                }
            });
        }
        let ts = occurrence_time_ms(activity, o);
        output_details.push(CachedOutputDetail { running_cells, ts });
        if !wait {
            if let Some(value) = occurrence_value(s, o) {
                visit_output_candidates(value, &mut |text| {
                    output_strings.push(text.to_owned());
                });
            }
        }
    }
    output_strings.sort();
    output_strings.dedup();
    let mut argument_input_strings = Vec::new();
    let mut literals = Vec::new();
    if !wait {
        for o in activity.details.iter().filter(|o| {
            matches!(o.role.as_str(), "function_call" | "custom_tool_call")
        }) {
            let Some(value) = occurrence_value(s, o) else {
                continue;
            };
            if let Some(args) = value.get("arguments") {
                if let Some(raw) = args.as_str() {
                    argument_input_strings.push(raw.to_owned());
                    if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                        visit_argument_scripts(&parsed, &mut |script| {
                            argument_input_strings.push(script.to_owned());
                        });
                    }
                } else {
                    visit_argument_scripts(args, &mut |script| {
                        argument_input_strings.push(script.to_owned());
                    });
                }
            }
            if let Some(input) = value.get("input").and_then(Value::as_str) {
                argument_input_strings.push(input.to_owned());
                for literal in quoted_literals(input) {
                    let literal = trim_cow(literal);
                    literals.push(literal.into_owned());
                }
            }
        }
    }
    argument_input_strings.sort();
    argument_input_strings.dedup();
    literals.sort();
    literals.dedup();
    let output_strings = output_strings
        .into_iter()
        .map(CachedString::new)
        .collect();
    let argument_input_strings = argument_input_strings
        .into_iter()
        .map(CachedString::new)
        .collect();
    let literals: Vec<CachedString> = literals.into_iter().map(CachedString::new).collect();
    let templates = literals
        .iter()
        .enumerate()
        .filter(|(_, literal)| literal.text.contains("${"))
        .map(|(index, _)| index)
        .collect();
    CachedTool {
        details_len: activity.details.len(),
        records_len: activity.records.len(),
        line,
        call_ms,
        wait,
        wait_cell,
        session_ids,
        output_details,
        output_strings,
        argument_input_strings,
        literals,
        templates,
        first_output_line,
    }
}

// Same append-only invalidation contract as tool evidence. Links are not
// cached because recorded links gate reconciliation and inferred links change.
fn prepare_command_cache(s: &Session, index: usize) -> CachedCommand {
    let activity = &s.activities[index];
    let start = command_start_ms(activity);
    let window = activity
        .records
        .iter()
        .find_map(|r| r.native.get("window_id").and_then(id));
    let process = activity
        .records
        .iter()
        .rev()
        .find_map(|r| r.native.get("process_id").and_then(id));
    let output = activity
        .details
        .last()
        .and_then(|o| occurrence_value(s, o))
        .and_then(|v| v["output"].as_str())
        .filter(|output| !output.is_empty())
        .map(|output| CachedString::new(output.to_owned()));
    let script = activity
        .details
        .last()
        .and_then(|o| occurrence_value(s, o))
        .and_then(super::semantic::command_script)
        .map(|script| CachedString::new(script.to_owned()));
    let mut prepared_variants = Vec::new();
    if let Some(script) = &script {
        let variants = script_variants(script.text.as_str());
        let mut stripped: Vec<&str> = Vec::with_capacity(variants.len());
        for variant in variants {
            let candidate = variant.trim_end_matches(['\r', '\n']);
            if !candidate.is_empty() && !stripped.contains(&candidate) {
                stripped.push(candidate);
            }
        }
        prepared_variants = stripped
            .into_iter()
            .map(|candidate| CachedString::new(candidate.to_owned()))
            .collect();
    }
    CachedCommand {
        records_len: activity.records.len(),
        details_len: activity.details.len(),
        line: activity.records[0].line,
        start,
        window,
        process,
        output,
        script,
        script_variants: prepared_variants,
    }
}

#[cfg(test)]
struct ToolCandidate {
    idx: usize,
    id: String,
    line: usize,
    call_ms: Option<u64>,
    terminal: Option<u64>,
    turn: Option<String>,
    wait: bool,
    session_ids: BTreeSet<String>,
}

fn unique(mut candidates: impl Iterator<Item = usize>) -> Result<Option<usize>, ()> {
    let first = candidates.next();
    if candidates.next().is_some() {
        Err(())
    } else {
        Ok(first)
    }
}

fn lookup(
    s: &Session,
    kind: Kind,
    turn: &Option<String>,
    field: &str,
    value: &str,
) -> Result<Option<usize>, ()> {
    unique(
        s.activities
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.kind == kind
                    && (turn.is_none() || a.turn.is_none() || &a.turn == turn)
                    && a.records
                        .iter()
                        .any(|o| o.native.get(field).and_then(id).as_deref() == Some(value))
            })
            .map(|(i, _)| i),
    )
}

impl State {
    #[cfg(test)]
    fn command_script_value<'a>(&self, s: &'a Session, a: &'a Activity) -> Option<&'a str> {
        let value = a.details.last().and_then(|o| occurrence_value(s, o))?;
        super::semantic::command_script(value)
    }

    fn reconcile_commands(&mut self, s: &mut Session) {
        self.reconcile_commands_mode(s, CommandReconciliation::Full);
    }

    fn reconcile_recorded_process(&mut self, s: &mut Session) {
        self.reconcile_commands_mode(s, CommandReconciliation::ProcessRecorded);
    }

    fn reconcile_commands_mode(&mut self, s: &mut Session, mode: CommandReconciliation) {
        if self.commands.is_empty() {
            return;
        }
        let full = mode == CommandReconciliation::Full;
        let tool_indices: Vec<usize> = s
            .activities
            .iter()
            .enumerate()
            .filter(|(_, a)| a.kind == Kind::Tool)
            .map(|(index, _)| index)
            .collect();
        if tool_indices.is_empty() {
            return;
        }
        if self.cached_tools.len() < s.activities.len() {
            self.cached_tools
                .resize_with(s.activities.len(), || None);
        }
        if self.cached_commands.len() < s.activities.len() {
            self.cached_commands
                .resize_with(s.activities.len(), || None);
        }
        for &idx in &tool_indices {
            let activity = &s.activities[idx];
            let stale = self.cached_tools[idx].as_ref().is_none_or(|cached| {
                cached.details_len != activity.details.len()
                    || cached.records_len != activity.records.len()
            });
            if stale {
                self.cached_tools[idx] = Some(prepare_tool_cache(s, idx));
            } else {
            }
        }
        for &idx in &self.commands {
            let activity = &s.activities[idx];
            let stale = self.cached_commands[idx].as_ref().is_none_or(|cached| {
                cached.details_len != activity.details.len()
                    || cached.records_len != activity.records.len()
            });
            if stale {
                self.cached_commands[idx] = Some(prepare_command_cache(s, idx));
            }
        }
        let cache = &self.cached_tools;
        let command_cache = &self.cached_commands;
        let mut updates: Vec<(usize, Option<(usize, Evidence)>)> = Vec::new();
        {
            use std::collections::HashMap;
            let mut tools: Vec<PreparedTool<'_>> = Vec::with_capacity(tool_indices.len());
            let mut process_index: HashMap<&str, Vec<usize>> = HashMap::new();
            let mut output_index: HashMap<u64, Vec<(usize, &str)>> = HashMap::new();
            let mut input_exact_index: HashMap<u64, Vec<(usize, &str)>> = HashMap::new();
            let mut literal_exact_index: HashMap<u64, Vec<(usize, &str)>> = HashMap::new();
            let mut script_long_literals: HashMap<[u8; 8], Vec<(&str, usize)>> = HashMap::new();
            let mut long_prefixes = [0u64; 1024];
            let mut script_templates: Vec<(&str, usize)> = Vec::new();
            let mut turn_index: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
            let mut owners: BTreeMap<String, usize> = BTreeMap::new();
            for &idx in &tool_indices {
                let cached = cache[idx].as_ref().expect("prepared tool cache");
                let activity = &s.activities[idx];
                let pos = tools.len();
                let turn = activity.turn.as_deref();
                if !cached.wait {
                    for session in &cached.session_ids {
                        process_index.entry(session.as_str()).or_default().push(pos);
                    }
                    if full {
                        turn_index.entry(turn).or_default().push(pos);
                        for detail in &cached.output_details {
                            for cell in &detail.running_cells {
                                owners.entry(cell.clone()).or_insert(pos);
                            }
                        }
                        for text in &cached.output_strings {
                            output_index
                                .entry(text.hash)
                                .or_default()
                                .push((pos, text.text.as_str()));
                        }
                        for text in &cached.argument_input_strings {
                            input_exact_index
                                .entry(text.hash)
                                .or_default()
                                .push((pos, text.text.as_str()));
                        }
                        for literal in &cached.literals {
                            let text = literal.text.as_str();
                            literal_exact_index
                                .entry(literal.hash)
                                .or_default()
                                .push((pos, text));
                            if text.len() >= 16 {
                                let bytes = text.as_bytes();
                                let mut key = [0u8; 8];
                                key.copy_from_slice(&bytes[..8]);
                                script_long_literals.entry(key).or_default().push((text, pos));
                                let prefix = ((bytes[0] as usize) << 8) | bytes[1] as usize;
                                long_prefixes[prefix >> 6] |= 1u64 << (prefix & 63);
                            }
                        }
                        for &template_index in &cached.templates {
                            let text = cached.literals[template_index].text.as_str();
                            script_templates.push((text, pos));
                        }
                    }
                }
                tools.push(PreparedTool {
                    idx,
                    line: cached.line,
                    call_ms: cached.call_ms,
                    terminal: None,
                    turn,
                    wait: cached.wait,
                    wait_cell: cached.wait_cell.as_deref(),
                    output_details: &cached.output_details,
                    first_output_line: cached.first_output_line,
                });
            }
            if full {
                let mut terminal: BTreeMap<usize, u64> = BTreeMap::new();
                for pos in 0..tools.len() {
                    let wait_cell = tools[pos].wait_cell;
                    for detail in tools[pos].output_details {
                        let running = !detail.running_cells.is_empty();
                        let Some(ts) = detail.ts else {
                            continue;
                        };
                        if let Some(cell) = wait_cell {
                            if !running {
                                if let Some(&owner) = owners.get(cell) {
                                    terminal_end(&mut terminal, owner, ts);
                                }
                            }
                        } else if !running {
                            terminal_end(&mut terminal, pos, ts);
                        }
                    }
                }
                for (pos, tool) in tools.iter_mut().enumerate() {
                    tool.terminal = terminal.get(&pos).copied();
                }
            }
            for &index in &self.commands {
                let command = &s.activities[index];
                if command.links.iter().any(|link| {
                    matches!(
                        link,
                        Link::Parent {
                            evidence: Evidence::Recorded,
                            ..
                        }
                    )
                }) {
                    continue;
                }
                let prepared_command = command_cache[index]
                    .as_ref()
                    .expect("prepared command cache");
                let Some(start) = prepared_command.start else {
                    if full {
                        updates.push((index, None));
                    }
                    continue;
                };
                let historical = prepared_command
                    .window
                    .as_deref()
                    .is_some_and(|w| self.window.as_deref().is_some_and(|current| current != w));
                if historical {
                    if full {
                        updates.push((index, None));
                    }
                    continue;
                }
                let compatible = |tool: &PreparedTool<'_>| -> bool {
                    !tool.wait
                        && tool.line > self.compaction
                        && tool.turn.is_none_or(|turn| {
                            command.turn.as_deref().is_none_or(|c| c == turn)
                        })
                        && tool.call_ms.is_some_and(|call| call <= start)
                };
                let active = |tool: &PreparedTool<'_>| {
                    tool.call_ms.is_some_and(|call| call <= start)
                        && tool.terminal.is_none_or(|end| end >= start)
                };
                let mut chosen: Option<(usize, Evidence)> = None;
                if let Some(process) = prepared_command.process.as_deref() {
                    if let Some(candidates) = process_index.get(process) {
                        let mut matches = Vec::new();
                        for &pos in candidates {
                            let tool = &tools[pos];
                            if compatible(tool) {
                                matches.push(pos);
                            }
                        }
                        if matches.len() == 1 {
                            chosen = Some((tools[matches[0]].idx, Evidence::Recorded));
                        }
                    }
                }
                if full && chosen.is_none() {
                    if let Some(output) = &prepared_command.output {
                        let mut matches = Vec::new();
                        if let Some(candidates) = output_index.get(&output.hash) {
                            for &(pos, text) in candidates {
                                if text != output.text || !compatible(&tools[pos]) {
                                    continue;
                                }
                                matches.push(pos);
                            }
                        }
                        let candidates: Vec<usize> = if matches.len() <= 1 {
                            matches
                        } else {
                            matches
                                .into_iter()
                                .filter(|&pos| active(&tools[pos]))
                                .collect()
                        };
                        if candidates.len() == 1 {
                            chosen = Some((tools[candidates[0]].idx, Evidence::Inferred));
                        }
                    }
                }
                let script_present = prepared_command.script.is_some();
                if full && chosen.is_none() {
                    if let Some(script) = &prepared_command.script {
                        if !script.text.is_empty() {
                            let mut candidate_positions: Vec<usize> = Vec::new();
                            if let Some(candidates) = input_exact_index.get(&script.hash) {
                                for &(pos, text) in candidates {
                                    if text == script.text {
                                        candidate_positions.push(pos);
                                    }
                                }
                            }
                            for variant in &prepared_command.script_variants {
                                if let Some(candidates) = literal_exact_index.get(&variant.hash) {
                                    for &(pos, text) in candidates {
                                        if text == variant.text {
                                            candidate_positions.push(pos);
                                        }
                                    }
                                }
                            }
                            for variant in &prepared_command.script_variants {
                                let candidate = variant.text.as_str();
                                for (template, pos) in &script_templates {
                                    if template_matches(template, candidate) {
                                        candidate_positions.push(*pos);
                                    }
                                }
                                if candidate.len() >= 16 {
                                    let bytes = candidate.as_bytes();
                                    for start in 0..=bytes.len() - 8 {
                                        let prefix =
                                            ((bytes[start] as usize) << 8) | bytes[start + 1] as usize;
                                        if long_prefixes[prefix >> 6] & (1u64 << (prefix & 63))
                                            == 0
                                        {
                                            continue;
                                        }
                                        let mut key = [0u8; 8];
                                        key.copy_from_slice(&bytes[start..start + 8]);
                                        if let Some(entries) = script_long_literals.get(&key) {
                                            for (literal, pos) in entries {
                                                if bytes[start..].starts_with(literal.as_bytes()) {
                                                    candidate_positions.push(*pos);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !candidate_positions.is_empty() {
                                candidate_positions.sort_unstable();
                                candidate_positions.dedup();
                            }
                            let mut matches = Vec::new();
                            for pos in candidate_positions {
                                let tool = &tools[pos];
                                if compatible(tool) {
                                    matches.push(pos);
                                }
                            }
                            let candidates: Vec<usize> = if matches.len() <= 1 {
                                matches
                            } else {
                                matches
                                    .into_iter()
                                    .filter(|&pos| active(&tools[pos]))
                                    .collect()
                            };
                            if candidates.len() == 1 {
                                chosen = Some((tools[candidates[0]].idx, Evidence::Inferred));
                            }
                        }
                    }
                }
                if full && chosen.is_none() && !script_present {
                    let scope = command.turn.as_deref().or(self.turn.as_deref());
                    let command_line = prepared_command.line;
                    let mut matches = Vec::new();
                    if let Some(candidates) = turn_index.get(&scope) {
                        for &pos in candidates {
                            let tool = &tools[pos];
                            if tool.line <= command_line
                                && tool.line > self.compaction
                                && tool
                                    .first_output_line
                                    .is_none_or(|line| line > command_line)
                            {
                                matches.push(pos);
                            }
                        }
                    }
                    if matches.len() == 1 {
                        chosen = Some((tools[matches[0]].idx, Evidence::Inferred));
                    }
                }
                if full || chosen.is_some() {
                    updates.push((index, chosen));
                }
            }
        }
        for (index, chosen) in updates {
            let chosen = chosen
                .map(|(parent_idx, evidence)| (s.activities[parent_idx].id.clone(), evidence));
            apply_command_parent(s, index, chosen);
        }
    }

    #[cfg(test)]
    fn reconcile_commands_exhaustive(&mut self, s: &mut Session) {
        if self.commands.is_empty() {
            return;
        }
        let tool_indices: Vec<usize> = s
            .activities
            .iter()
            .enumerate()
            .filter(|(_, a)| a.kind == Kind::Tool)
            .map(|(index, _)| index)
            .collect();
        if tool_indices.is_empty() {
            return;
        }
        let terminal = terminal_times(s, &tool_indices);
        let tools: Vec<ToolCandidate> = tool_indices
            .iter()
            .filter_map(|&idx| {
                let activity = &s.activities[idx];
                let wait = is_wait_tool(s, activity);
                let call_ms = activity
                    .records
                    .iter()
                    .filter(|r| matches!(r.event.as_str(), "function_call" | "custom_tool_call"))
                    .filter_map(observation_ms)
                    .min()
                    .or_else(|| activity_time_ms(activity));
                Some(ToolCandidate {
                    idx,
                    id: activity.id.clone(),
                    line: activity
                        .records
                        .iter()
                        .map(|r| r.line)
                        .min()
                        .unwrap_or(usize::MAX),
                    call_ms,
                    terminal: terminal.get(&idx).copied(),
                    turn: activity.turn.clone(),
                    wait,
                    session_ids: tool_session_ids(s, activity),
                })
            })
            .collect();
        let mut updates: Vec<(usize, Option<(String, Evidence)>)> = Vec::new();
        for &index in &self.commands {
            let command = &s.activities[index];
            if command.links.iter().any(|link| {
                matches!(
                    link,
                    Link::Parent {
                        evidence: Evidence::Recorded,
                        ..
                    }
                )
            }) {
                continue;
            }
            let Some(start) = command_start_ms(command) else {
                updates.push((index, None));
                continue;
            };
            let window = command
                .records
                .iter()
                .find_map(|r| r.native.get("window_id").and_then(id));
            let historical = window
                .as_deref()
                .is_some_and(|w| self.window.as_deref().is_some_and(|current| current != w));
            if historical {
                updates.push((index, None));
                continue;
            }
            let compatible: Vec<&ToolCandidate> = tools
                .iter()
                .filter(|tool| {
                    !tool.wait
                        && tool.line > self.compaction
                        && tool
                            .turn
                            .as_deref()
                            .is_none_or(|turn| command.turn.as_deref().is_none_or(|c| c == turn))
                        && tool.call_ms.is_some_and(|call| call <= start)
                })
                .collect();
            let active = |tool: &ToolCandidate| {
                tool.call_ms.is_some_and(|call| call <= start)
                    && tool.terminal.is_none_or(|end| end >= start)
            };
            let mut chosen: Option<(String, Evidence)> = None;
            if let Some(process) = command
                .records
                .iter()
                .rev()
                .find_map(|r| r.native.get("process_id").and_then(id))
            {
                let matches: Vec<_> = compatible
                    .iter()
                    .copied()
                    .filter(|tool| {
                        tool.session_ids.contains(&process)
                    })
                    .collect();
                if matches.len() == 1 {
                    chosen = Some((matches[0].id.clone(), Evidence::Recorded));
                }
            }
            if chosen.is_none() {
                if let Some(output) = command
                    .details
                    .last()
                    .and_then(|o| occurrence_value(s, o))
                    .and_then(|v| v["output"].as_str())
                    .filter(|output| !output.is_empty())
                {
                    let matches: Vec<_> = compatible
                        .iter()
                        .copied()
                        .filter(|tool| {
                            result_contains_output(s, &s.activities[tool.idx], output)
                        })
                        .collect();
                    let candidates = if matches.len() <= 1 {
                        matches
                    } else {
                        matches.into_iter().filter(|tool| active(tool)).collect()
                    };
                    if candidates.len() == 1 {
                        chosen = Some((candidates[0].id.clone(), Evidence::Inferred));
                    }
                }
            }
            let script = self.command_script_value(s, command).map(str::to_owned);
            if chosen.is_none() {
                if let Some(script) = script.as_deref() {
                    let matches: Vec<_> = compatible
                        .iter()
                        .copied()
                        .filter(|tool| {
                            tool_call_matches_script(s, &s.activities[tool.idx], script)
                        })
                        .collect();
                    let candidates: Vec<_> = if matches.len() <= 1 {
                        matches
                    } else {
                        matches.into_iter().filter(|tool| active(tool)).collect()
                    };
                    if candidates.len() == 1 {
                        chosen = Some((candidates[0].id.clone(), Evidence::Inferred));
                    }
                }
            }
            if chosen.is_none() && script.is_none() {
                let scope = command.turn.clone().or_else(|| self.turn.clone());
                let command_line = command.records[0].line;
                let matches: Vec<_> = tools
                    .iter()
                    .filter(|tool| {
                        !tool.wait
                            && tool.line <= command_line
                            && tool.turn == scope
                            && tool.line > self.compaction
                            && !s.activities[tool.idx].records.iter().any(|record| {
                                record.event.ends_with("_output") && record.line <= command_line
                            })
                    })
                    .collect();
                if matches.len() == 1 {
                    chosen = Some((matches[0].id.clone(), Evidence::Inferred));
                }
            }
            updates.push((index, chosen));
        }
        for (index, chosen) in updates {
            apply_command_parent(s, index, chosen);
        }
    }

    // A late output may precede every intervening user item in sampled history.
    // Missing sequence evidence cannot establish which side it belongs to.
    fn sampled_user_since(&self, line: usize, bound: Option<u64>) -> Option<bool> {
        let mut sampled = Some(false);
        for (seq, item) in self.history.iter().rev().take_while(|(_, o)| o.line > line) {
            if item.role == "user" {
                match seq.zip(bound) {
                    Some((seq, cutoff)) if seq <= cutoff => return Some(true),
                    Some(_) => (),
                    None => sampled = None,
                }
            }
        }
        sampled
    }

    fn round(
        &mut self,
        s: &mut Session,
        row: &Value,
        mut obs: Observation,
        output: Option<Occurrence>,
    ) -> Option<usize> {
        let n = obs.line;
        let usage = output.is_none();
        let p = &row["payload"];
        let meta = &row["metadata"];
        let turn = id(&p["turn_id"]).or_else(|| id(&meta["turn_id"]));
        let window = id(&p["window_id"]).or_else(|| id(&meta["window_id"]));
        let response = id(&p["response_id"]).or_else(|| id(&meta["response_id"]));
        let bound = meta["sampled_through_sequence"].as_u64();
        let mut target = None;
        if let Some(key) = &response {
            obs.native.insert("response_id".into(), key.clone().into());
            match lookup(s, Kind::Model, &turn, "response_id", key) {
                Ok(found) => target = found,
                Err(()) => {
                    unresolved(s, obs, row, "ambiguous response");
                    return None;
                }
            }
        }
        if let Some(i) = target {
            let r = s.activities[i].round.as_ref().unwrap();
            if window.is_some() && r.window.is_some() && window != r.window {
                unresolved(s, obs, row, "conflicting response window");
                return None;
            }
        } else {
            if window.is_some() && self.window.is_some() && window != self.window {
                unresolved(s, obs, row, "unresolved window");
                return None;
            }
            if self.window.is_none() {
                if window.is_some() {
                    self.reconcile_dirty = true;
                }
                self.window = window.clone()
            }
            let compatible = |a: &Activity| {
                let Some(r) = &a.round else { return false };
                a.records[0].line > self.compaction
                    && (turn.is_none() || a.turn.is_none() || turn == a.turn)
                    && (bound.is_none()
                        || r.sampled_through.is_none()
                        || bound == r.sampled_through)
                    && (response.is_none() || r.response_id.is_none())
            };
            if usage {
                // Only an unaccounted output is eligible for a new response boundary.
                match unique(
                    s.activities
                        .iter()
                        .enumerate()
                        .filter(|(_, a)| {
                            compatible(a)
                                && !a.records.iter().any(|o| o.event == "token_usage_record")
                        })
                        .map(|(i, _)| i),
                ) {
                    Ok(found) => target = found,
                    Err(()) => {
                        unresolved(s, obs, row, "ambiguous output for usage");
                        return None;
                    }
                }
            } else if let Some(i) = self.current.filter(|&i| compatible(&s.activities[i])) {
                let r = s.activities[i].round.as_ref().unwrap();
                if r.outputs.is_empty() {
                    let crossed = |a: &Activity| self.sampled_user_since(a.records[0].line, bound);
                    let competing = || {
                        s.execution().any(|a| {
                            a.id != s.activities[i].id
                                && compatible(a)
                                && a.round.as_ref().unwrap().outputs.is_empty()
                                && crossed(a) != Some(true)
                        })
                    };
                    match crossed(&s.activities[i]) {
                        Some(true) => (), // Anchor a new provisional round on this output.
                        Some(false) if !competing() => target = Some(i),
                        _ => {
                            unresolved(s, obs, row, "ambiguous usage for output");
                            return None;
                        }
                    }
                } else if r.sampled_through == bound {
                    target = Some(i)
                }
            }
        }
        let i = if let Some(i) = target {
            s.activity_mut(i).records.push(obs);
            i
        } else {
            let i = s.activities.len();
            let a = s.activity(
                Kind::Model,
                turn.clone().or_else(|| self.turn.clone()),
                format!("line:{n}"),
                obs,
            );
            let r = a.round.as_mut().unwrap();
            r.window = window.or_else(|| self.window.clone());
            r.gaps
                .push("partial history only, outbound envelope unavailable".into());
            i
        };
        let a = s.activity_mut(i);
        if a.turn.is_none() {
            a.turn = turn
        }
        let r = a.round.as_mut().unwrap();
        let explicit = response.is_some();
        if explicit {
            r.response_id = response
        }
        if usage {
            if p["usage"].is_object() {
                r.usage = Some(p["usage"].clone())
            }
            // Siblings can follow accounting when they share a sampling cutoff.
            if target.is_none() && (self.turn.is_none() || self.turn == a.turn) {
                self.current = Some(i);
            } else if self.current == Some(i)
                && !r.outputs.is_empty()
                && r.sampled_through.is_none()
            {
                self.current = None;
            }
        } else if let Some(mut o) = output {
            if r.outputs.is_empty() {
                r.sampled_through = bound;
                if a.records[0].line <= self.compaction {
                    r.gaps.push("prior history unavailable".into());
                } else if let Some(bound) = bound {
                    for (seq, item) in &self.history {
                        if seq.is_some_and(|v| v <= bound) {
                            let mut input = item.clone();
                            if input.content_id.is_some() {
                                input.evidence = Evidence::Inferred
                            }
                            r.inputs.push(input)
                        }
                    }
                    if self.history.iter().any(|(seq, _)| seq.is_none()) {
                        r.gaps.push("items without sequence excluded".into())
                    }
                } else {
                    r.gaps.push("sample boundary unavailable".into())
                }
            }
            if o.content_id.is_some() && !explicit {
                o.evidence = Evidence::Inferred
            }
            r.outputs.push(o);
            if target.is_none() && (self.turn.is_none() || self.turn == a.turn) {
                self.current = Some(i)
            }
        }
        Some(i)
    }
    pub fn read(&mut self, s: &mut Session, n: usize, row: &Value, policy: IngestionPolicy) {
        let p = &row["payload"];
        let k = p["type"].as_str().unwrap_or("");
        let obs = |event: &str| observe(n, row, p, event);
        if !p.is_object() {
            s.diagnostics
                .push((n, "missing or malformed payload".into()));
            // Even an unreadable replacement invalidates earlier history.
            if row["type"] != "compacted" {
                return;
            }
        }
        if row["type"] == "token_usage_record"
            && ((s.session_id.is_some()
                && p["session_id"].is_string()
                && s.session_id != id(&p["session_id"]))
                || (s.thread_id.is_some()
                    && p["thread_id"].is_string()
                    && s.thread_id != id(&p["thread_id"])))
        {
            s.diagnostics.push((n, "foreign usage record".into()));
            return;
        }
        match row["type"].as_str().unwrap_or("") {
            "session_meta" => {
                // The thread id is the native recording identity; the session
                // id is preserved separately (shared by parent/child threads).
                // Activity keys keep both fields, so correlation stays stable.
                s.session_id = id(&p["session_id"]);
                s.thread_id = id(&p["id"]);
                // The working directory and Git identity are recorded at
                // session creation; later turn contexts may update the cwd.
                if let Some(cwd) = non_empty(p.get("cwd")) {
                    s.metadata.working_dir = Some(cwd);
                }
                if let Some(repository) = p.get("git").and_then(repository_metadata) {
                    s.metadata.repository = repository;
                }
                s.records.push(obs("session_meta"));
                let base = &p["base_instructions"];
                if let Some(text) = base.as_str().or_else(|| base["text"].as_str()) {
                    if !text.is_empty() {
                        let o = s.item(n, "base instructions", text.into());
                        self.base_instructions = Some(s.activities.len());
                        s.activity(
                            Kind::Instruction,
                            None,
                            key(&Value::Null, n),
                            obs("session_meta"),
                        )
                        .details
                        .push(o);
                    }
                }
            }
            "turn_context" | "event_msg"
                if row["type"] == "turn_context"
                    || matches!(k, "task_started" | "task_complete" | "turn_aborted") =>
            {
                let event = if row["type"] == "turn_context" {
                    // Each turn context may record the cwd used for that turn.
                    if let Some(cwd) = non_empty(p.get("cwd")) {
                        s.metadata.working_dir = Some(cwd);
                    }
                    "turn_context"
                } else {
                    k
                };
                let end = matches!(event, "task_complete" | "turn_aborted");
                let turn = id(&p["turn_id"]);
                let previous_turn = self.turn.clone();
                let closes_current = end && (turn.is_none() || turn == self.turn);
                if closes_current || (!end && turn != self.turn) {
                    self.current = None
                }
                if let Some(t) = &turn {
                    s.turns.entry(t.clone()).or_default().push(obs(event))
                } else {
                    s.diagnostics.push((n, "missing turn".into()))
                }
                if closes_current {
                    self.turn = None
                } else if !end {
                    self.turn = turn
                }
                if self.turn != previous_turn {
                    self.reconcile_dirty = true;
                }
            }
            "event_msg" if k == "item_completed" => {
                let i = &p["item"];
                let t = i["type"].as_str().unwrap_or("");
                if matches!(t, "UserMessage" | "AgentMessage") {
                    if let Some(key) = id(&i["id"]) {
                        let role = if t == "UserMessage" {
                            "user"
                        } else {
                            "assistant"
                        };
                        let pair = self.messages.entry((role.into(), key)).or_default();
                        pair.ambiguous |= pair.completion.is_some();
                        pair.completion =
                            Some((id(&p["turn_id"]), completed_item(n, row, p, i, t)));
                        pair.reconcile(s);
                    }
                    return;
                }
                let child = id(&i["agent_thread_id"]);
                let kind = match t {
                    "CommandExecution" => Kind::Command,
                    "FileChange" => Kind::FileChange,
                    _ if child.is_some() => Kind::Child,
                    "Reasoning" => return,
                    _ => {
                        s.diagnostics
                            .push((n, format!("unknown completed item {t}")));
                        return;
                    }
                };
                let mut record = completed_item(n, row, p, i, t);
                let turn = id(&p["turn_id"]);
                let mut parent = None;
                if kind == Kind::Command {
                    for field in ["id", "process_id", "source"] {
                        if !i[field].is_null() {
                            record.native.insert(field.into(), i[field].clone());
                        }
                    }
                    let window = id(&p["window_id"])
                        .or_else(|| id(&i["window_id"]))
                        .or_else(|| id(&row["metadata"]["window_id"]));
                    if let Some(w) = &window {
                        record.native.insert("window_id".into(), w.clone().into());
                    }
                    let historical =
                        window.is_some() && self.window.is_some() && window != self.window;
                    let explicit = [
                        &i["parent_call_id"],
                        &i["parent_tool_call_id"],
                        &p["parent_tool_call_id"],
                        &i["call_id"],
                        &p["call_id"],
                        &p["parent_call_id"],
                    ]
                    .into_iter()
                    .find_map(id);
                    let candidate = if let Some(key) = explicit {
                        record
                            .native
                            .insert("parent_call_id".into(), key.clone().into());
                        lookup(s, Kind::Tool, &turn, "call_id", &key)
                            .and_then(|v| {
                                v.filter(|&j| {
                                    !historical
                                        || s.activities[j].records[0].line <= self.compaction
                                })
                                .ok_or(())
                            })
                            .map(|i| Some((i, Evidence::Recorded)))
                    } else if historical {
                        Err(())
                    } else {
                        Ok(None)
                    };
                    match candidate {
                        Ok(Some((j, evidence))) => {
                            parent = Some(Link::Parent {
                                parent: s.activities[j].id.clone(),
                                evidence,
                            })
                        }
                        Err(()) => s.diagnostics.push((n, "unresolved command parent".into())),
                        _ => (),
                    }
                }

                let details = match kind {
                    Kind::Command => Some(s.item(n, "command", serde_json::json!({
                        "command": i["command"], "cwd": i["cwd"], "output": i["aggregated_output"],
                        "parsed_cmd": i["parsed_cmd"]
                    }))),
                    Kind::FileChange => Some(s.item(n, "file change", serde_json::json!({
                        "changes": i["changes"], "stdout": i["stdout"], "stderr": i["stderr"]
                    }))),
                    _ => None,
                };
                let is_command = kind == Kind::Command;
                let activity_turn = id(&p["turn_id"]).or_else(|| self.turn.clone());
                let activity_key = key(&i["id"], n);
                let activity_id = s.activity_id(&kind, &activity_turn, &activity_key);
                let a = s.activity(kind, activity_turn, activity_key, record);
                a.details.extend(details);
                a.links.extend(parent);
                if let Some(thread) = child {
                    a.links.push(Link::UnresolvedThread(thread))
                }
                if is_command {
                    self.reconcile_dirty = true;
                    if let Some(index) = s.activities.iter().position(|a| a.id == activity_id) {
                        if !self.commands.contains(&index) {
                            self.commands.push(index);
                        }
                    }
                }
            }
            "response_item" => {
                let meta = &row["metadata"];
                let seq = meta["history_sequence"].as_u64();
                let call = matches!(k, "custom_tool_call" | "function_call");
                let result = matches!(k, "custom_tool_call_output" | "function_call_output");
                let turn = id(&p["turn_id"]).or_else(|| id(&meta["turn_id"]));
                let window = id(&p["window_id"]).or_else(|| id(&meta["window_id"]));
                let mut historical =
                    window.is_some() && self.window.is_some() && window != self.window;
                if self.window.is_none() && self.compaction == 0 {
                    if window.is_some() {
                        self.reconcile_dirty = true;
                    }
                    self.window = window;
                }
                let mut o = item(s, n, p);
                o.reference = seq.map(|v| SharedStr::from(format!("history:{v}")));
                let mut message = None;
                if !historical && k == "message" {
                    let kind = match o.role.as_str() {
                        "system" | "developer" => Some(Kind::Instruction),
                        "user" => Some(Kind::User),
                        "assistant" => Some(Kind::Assistant),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        let base = self.base_instructions.filter(|&i| {
                            o.role == "developer"
                                && p["content"].as_array().is_some_and(|parts| {
                                    parts.len() == 1
                                        && s.activities[i].details[0]
                                            .content_id
                                            .as_ref()
                                            .and_then(|id| s.content_value(id))
                                            == parts[0].get("text")
                                })
                        });
                        if let Some(i) = base {
                            self.base_instructions = None;
                            s.activity_mut(i).records.push(obs(k));
                        } else {
                            let message_turn = turn
                                .clone()
                                .or_else(|| {
                                    id(&p["internal_chat_message_metadata_passthrough"]["turn_id"])
                                })
                                .or_else(|| self.turn.clone());
                            let index = s.activities.len();
                            message = Some(index);
                            s.activity(kind, message_turn, key(&Value::Null, n), obs(k))
                                .details
                                .push(o.clone());
                            if matches!(o.role.as_str(), "assistant" | "user") {
                                if let Some(key) = id(&p["id"]) {
                                    let pair = self
                                        .messages
                                        .entry((o.role.as_str().to_owned(), key))
                                        .or_default();
                                    pair.ambiguous |= pair.activity.is_some();
                                    pair.activity.get_or_insert(index);
                                    pair.reconcile(s);
                                }
                            }
                        }
                    }
                }
                let mut tool = None;
                if call || result {
                    let scope = if call {
                        turn.clone().or_else(|| self.turn.clone())
                    } else {
                        turn.clone()
                    };
                    let found = id(&p["call_id"])
                        .map(|key| lookup(s, Kind::Tool, &scope, "call_id", &key))
                        .unwrap_or(Ok(None));
                    let i = match found {
                        Err(()) => {
                            unresolved(s, obs(k), row, "ambiguous call");
                            return;
                        }
                        Ok(Some(i)) => {
                            let a = s.activity_mut(i);
                            historical |= a.records[0].line <= self.compaction;
                            a.records.push(obs(k));
                            i
                        }
                        Ok(None) if historical => {
                            unresolved(s, obs(k), row, "unknown prior call");
                            return;
                        }
                        Ok(None) => {
                            let i = s.activities.len();
                            s.activity(
                                Kind::Tool,
                                scope.or_else(|| self.turn.clone()),
                                key(&p["call_id"], n),
                                obs(k),
                            );
                            i
                        }
                    };
                    s.activity_mut(i).details.push(o.clone());
                    self.reconcile_dirty = true;
                    tool = Some(i);
                }
                if call || k == "reasoning" || (k == "message" && p["role"] == "assistant") {
                    let Some(i) = self.round(s, row, obs(k), Some(o.clone())) else {
                        return;
                    };
                    historical |= s.activities[i].records[0].line <= self.compaction;
                    if let Some(j) = message {
                        let parent = s.activities[i].id.clone();
                        let evidence = s.activities[i]
                            .round
                            .as_ref()
                            .unwrap()
                            .outputs
                            .last()
                            .map_or(Evidence::Unavailable, |output| output.evidence);
                        s.activity_mut(j)
                            .links
                            .push(Link::Parent { parent, evidence });
                    }
                    if let Some(t) = tool {
                        let evidence = if id(&p["response_id"])
                            .or_else(|| id(&meta["response_id"]))
                            .is_some()
                        {
                            Evidence::Recorded
                        } else {
                            Evidence::Inferred
                        };
                        let parent = s.activities[i].id.clone();
                        s.activity_mut(t)
                            .links
                            .push(Link::Parent { parent, evidence });
                    }
                } else if historical && !result {
                    unresolved(s, obs(k), row, "prior window item");
                    return;
                } else if !result
                    && !matches!(
                        k,
                        "message" | "configuration_update" | "additional_tools" | "agent_message"
                    )
                {
                    s.diagnostics
                        .push((n, format!("unknown response item {k}")))
                }
                if !historical {
                    if result
                        && self.current.is_some_and(|i| {
                            s.activities[i].round.as_ref().unwrap().usage.is_some()
                        })
                    {
                        self.current = None
                    }
                    self.history.push((seq, o))
                }
            }
            "token_usage_record" => {
                self.round(s, row, obs("token_usage_record"), None);
            }
            "compacted" => {
                self.reconcile_dirty = true;
                self.current = None;
                if let Some(old) = id(&p["previous_window_id"]) {
                    let updates: Vec<usize> = s
                        .activities
                        .iter()
                        .enumerate()
                        .rev()
                        .take_while(|(_, a)| a.records[0].line > self.compaction)
                        .filter_map(|(idx, a)| {
                            a.round
                                .as_ref()
                                .and_then(|r| r.window.is_none().then_some(idx))
                        })
                        .collect();
                    for idx in updates {
                        let a = s.activity_mut(idx);
                        if let Some(r) = &mut a.round {
                            r.window.get_or_insert_with(|| old.clone());
                        }
                    }
                }
                self.compaction = n;
                self.history.clear();
                self.window = id(&p["window_id"]);
                if let Some(items) = p["replacement_history"].as_array() {
                    for (j, v) in items.iter().enumerate() {
                        let seq = p["replacement_history_metadata"][j]["history_sequence"].as_u64();
                        self.history.push((seq, item(s, n, v)))
                    }
                } else {
                    s.diagnostics
                        .push((n, "replacement history unavailable".into()))
                }
                let a = s.activity(
                    Kind::Compaction,
                    self.turn.clone(),
                    key(&p["window_id"], n),
                    obs("compacted"),
                );
                if let Some(old) = id(&p["previous_window_id"]) {
                    a.links.push(Link::ReplacesWindow(old))
                }
            }
            "world_state" => (),
            "event_msg" if matches!(k, "token_count" | "thread_settings_applied") => (),
            other => s.diagnostics.push((n, format!("unknown {other}/{k}"))),
        }
        #[cfg(test)]
        if self.eager {
            self.reconcile_dirty = false;
            if !self.commands.is_empty() {
                self.reconcile_commands_exhaustive(s);
            }
            return;
        }
        let reconcile = self.reconcile_dirty;
        self.reconcile_dirty = false;
        if reconcile && !self.commands.is_empty() {
            match policy {
                IngestionPolicy::Incremental => self.reconcile_commands(s),
                IngestionPolicy::CompleteRecording => self.reconcile_recorded_process(s),
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn set_eager_reconciliation(&mut self, eager: bool) {
        self.eager = eager;
    }
    pub fn finish(&mut self, s: &mut Session) {
        if !self.commands.is_empty() {
            #[cfg(test)]
            let eager = self.eager;
            #[cfg(test)]
            if eager {
                self.reconcile_commands_exhaustive(s);
            }
            #[cfg(test)]
            if !eager {
                self.reconcile_commands(s);
            }
            #[cfg(not(test))]
            self.reconcile_commands(s);
        }
        let mut updates: Vec<(usize, Vec<&'static str>, Vec<&'static str>)> = Vec::new();
        for (idx, a) in s.activities.iter().enumerate() {
            let mut round_gaps: Vec<&'static str> = Vec::new();
            let mut activity_gaps: Vec<&'static str> = Vec::new();
            if let Some(r) = &a.round {
                if r.response_id.is_none() && r.usage.is_none() {
                    round_gaps.push("unconfirmed response boundary");
                }
                if r.outputs.is_empty() {
                    round_gaps.push("response items unavailable");
                }
            }
            if a.kind == Kind::Tool {
                for result in [false, true] {
                    if !a
                        .records
                        .iter()
                        .any(|o| o.event.ends_with("_output") == result)
                    {
                        activity_gaps.push(if result {
                            "missing result"
                        } else {
                            "missing call"
                        });
                    }
                }
            }
            if !round_gaps.is_empty() || !activity_gaps.is_empty() {
                updates.push((idx, round_gaps, activity_gaps));
            }
        }
        for (idx, round_gaps, activity_gaps) in updates {
            let a = s.activity_mut(idx);
            if let Some(r) = &mut a.round {
                for gap in round_gaps {
                    r.gaps.push(gap.into());
                }
            }
            for gap in activity_gaps {
                a.gaps.push(gap.into());
            }
        }
    }
}
