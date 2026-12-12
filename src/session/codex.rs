use super::*;

#[derive(Default)]
pub struct State {
    turn: Option<String>,
    window: Option<String>,
    history: Vec<(Option<u64>, Occurrence)>,
    pending: Vec<Occurrence>,
    bound: Option<u64>,
}

fn item(s: &mut Session, n: usize, p: &Value) -> Occurrence {
    let kind = p["type"].as_str().unwrap_or("unknown");
    let role = p["role"].as_str().unwrap_or(kind);
    let value = match kind {
        "message" | "agent_message" => p["content"].clone(),
        "reasoning" if p["summary"].as_array().is_some_and(|v| !v.is_empty()) => {
            p["summary"].clone()
        }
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

impl State {
    fn response(&mut self, s: &mut Session, obs: Observation, p: &Value) {
        let n = obs.line;
        let turn = id(&p["turn_id"]).or_else(|| self.turn.clone());
        let a = s.activity(Kind::Model, turn, key(&p["response_id"], n), obs);
        let r = a.round.as_mut().unwrap();
        if p["usage"].is_object() {
            r.usage = Some(p["usage"].clone())
        }
        // A repeated response updates accounting without consuming later output.
        if a.records.len() > 1 {
            return;
        }
        r.window = self.window.clone();
        r.gaps
            .push("partial history only, outbound envelope unavailable".into());
        if p["response_id"].is_null() {
            r.gaps.push("unconfirmed response boundary".into())
        }
        // Exclude output and tool results beyond the observed sampling cutoff.
        if let Some(bound) = self.bound.take() {
            r.sampled_through = Some(bound);
            if self.history.iter().any(|(seq, _)| seq.is_none()) {
                r.gaps.push("items without sequence excluded".into())
            }
            for (seq, o) in &self.history {
                if seq.is_some_and(|v| v <= bound) {
                    let mut input = o.clone();
                    if input.content_id.is_some() {
                        input.evidence = Evidence::Inferred
                    }
                    r.inputs.push(input)
                }
            }
        } else {
            r.gaps.push("sample boundary unavailable".into())
        }
        r.outputs = std::mem::take(&mut self.pending);
        if r.outputs.is_empty() {
            r.gaps.push("response items unavailable".into())
        }
    }

    fn flush(&mut self, s: &mut Session) {
        if let Some(first) = self.pending.first() {
            self.response(
                s,
                observe(first.line, &Value::Null, &Value::Null, "unmatched output"),
                &Value::Null,
            )
        }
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
                s.session_id = id(&p["session_id"]);
                s.thread_id = id(&p["id"]);
                s.records.push(obs("session_meta"));
            }
            "turn_context" | "event_msg"
                if row["type"] == "turn_context"
                    || matches!(k, "task_started" | "task_complete" | "turn_aborted") =>
            {
                let event = if row["type"] == "turn_context" {
                    "turn_context"
                } else {
                    k
                };
                let end = matches!(event, "task_complete" | "turn_aborted");
                let turn = id(&p["turn_id"]);
                if end || turn != self.turn {
                    self.flush(s)
                }
                if let Some(t) = &turn {
                    s.turns.entry(t.clone()).or_default().push(obs(event))
                } else {
                    s.diagnostics.push((n, "missing turn".into()))
                }
                self.turn = if end { None } else { turn };
            }
            "event_msg" if k == "item_completed" => {
                let i = &p["item"];
                let t = i["type"].as_str().unwrap_or("");
                let child = id(&i["agent_thread_id"]);
                let kind = match t {
                    "CommandExecution" => Kind::Command,
                    "FileChange" => Kind::FileChange,
                    _ if child.is_some() => Kind::Child,
                    "Reasoning" | "UserMessage" | "AgentMessage" => return,
                    _ => {
                        s.diagnostics
                            .push((n, format!("unknown completed item {t}")));
                        return;
                    }
                };
                let mut record = observe(n, row, i, t);
                for field in ["started_at_ms", "completed_at_ms"] {
                    if let Some(value) = p[field].as_u64() {
                        record.native.insert(field.into(), value.into());
                    }
                }
                let a = s.activity(
                    kind,
                    id(&p["turn_id"]).or_else(|| self.turn.clone()),
                    key(&i["id"], n),
                    record,
                );
                if let Some(thread) = child {
                    a.links.push(Link::UnresolvedThread(thread))
                }
            }
            "response_item" => {
                let mut o = item(s, n, p);
                let meta = &row["metadata"];
                let seq = meta["history_sequence"].as_u64();
                let call = matches!(k, "custom_tool_call" | "function_call");
                let result = matches!(k, "custom_tool_call_output" | "function_call_output");
                if call || result {
                    let a =
                        s.activity(Kind::Tool, self.turn.clone(), key(&p["call_id"], n), obs(k));
                    a.details.push(o.clone());
                }
                if call || k == "reasoning" || (k == "message" && p["role"] == "assistant") {
                    let bound = meta["sampled_through_sequence"].as_u64();
                    if !self.pending.is_empty() && bound != self.bound {
                        self.flush(s)
                    }
                    self.bound = bound;
                    let mut output = o.clone();
                    if output.content_id.is_some() {
                        output.evidence = Evidence::Inferred
                    }
                    self.pending.push(output);
                } else if !result
                    && !matches!(
                        k,
                        "message" | "configuration_update" | "additional_tools" | "agent_message"
                    )
                {
                    s.diagnostics
                        .push((n, format!("unknown response item {k}")))
                }
                o.reference = seq.map(|v| format!("history:{v}"));
                self.history.push((seq, o))
            }
            "token_usage_record" => self.response(s, obs("token_usage_record"), p),
            "compacted" => {
                self.flush(s);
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
        self.flush(s);
        for a in &mut s.activities {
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
