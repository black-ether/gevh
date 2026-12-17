use super::*;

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
        let a = &mut s.activities[index];
        if self.ambiguous || a.message_completion.is_some() {
            self.ambiguous = true;
            a.message_completion = None;
        } else if let Some((turn, record)) = self.completion.take() {
            if turn.is_none() || a.turn.is_none() || turn == a.turn {
                a.message_completion = Some(Box::new(record));
            } else {
                self.ambiguous = true;
            }
        }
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
    o.phase = id(&p["phase"]);
    o.status = id(&p["status"]);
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
            s.activities[i].records.push(obs);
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
        let a = &mut s.activities[i];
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
    pub fn read(&mut self, s: &mut Session, n: usize, row: &Value) {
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
                        let scope = turn.clone().or_else(|| self.turn.clone());
                        unique(
                            s.activities
                                .iter()
                                .enumerate()
                                .filter(|(_, a)| {
                                    a.kind == Kind::Tool
                                        && a.turn == scope
                                        && a.records[0].line > self.compaction
                                        && !a.records.iter().any(|r| r.event.ends_with("_output"))
                                })
                                .map(|(j, _)| j),
                        )
                        .map(|v| v.map(|i| (i, Evidence::Inferred)))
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
                let a = s.activity(
                    kind,
                    id(&p["turn_id"]).or_else(|| self.turn.clone()),
                    key(&i["id"], n),
                    record,
                );
                a.details.extend(details);
                a.links.extend(parent);
                if let Some(thread) = child {
                    a.links.push(Link::UnresolvedThread(thread))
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
                    self.window = window;
                }
                let mut o = item(s, n, p);
                o.reference = seq.map(|v| format!("history:{v}"));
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
                                            .and_then(|id| s.content.get(id))
                                            == parts[0].get("text")
                                })
                        });
                        if let Some(i) = base {
                            self.base_instructions = None;
                            s.activities[i].records.push(obs(k));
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
                                    let pair =
                                        self.messages.entry((o.role.clone(), key)).or_default();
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
                            let a = &mut s.activities[i];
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
                    s.activities[i].details.push(o.clone());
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
                        s.activities[j]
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
                        s.activities[t]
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
                self.current = None;
                if let Some(old) = id(&p["previous_window_id"]) {
                    for a in s
                        .activities
                        .iter_mut()
                        .rev()
                        .take_while(|a| a.records[0].line > self.compaction)
                    {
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
    }
    pub fn finish(&mut self, s: &mut Session) {
        for a in &mut s.activities {
            if let Some(r) = &mut a.round {
                if r.response_id.is_none() && r.usage.is_none() {
                    r.gaps.push("unconfirmed response boundary".into())
                }
                if r.outputs.is_empty() {
                    r.gaps.push("response items unavailable".into())
                }
            }
            if a.kind == Kind::Tool {
                for result in [false, true] {
                    if !a
                        .records
                        .iter()
                        .any(|o| o.event.ends_with("_output") == result)
                    {
                        a.gaps.push(
                            if result {
                                "missing result"
                            } else {
                                "missing call"
                            }
                            .into(),
                        )
                    }
                }
            }
        }
    }
}
