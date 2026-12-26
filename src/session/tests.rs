use super::*;
use serde_json::json;

fn load(adapter: &str, file: &str) -> Session {
    import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
}

#[test]
fn stable_source_scoped_execution() {
    let a = load("gev", "gev/need/events.jsonl");
    let b = load("gev", "gev/need/events.jsonl");
    let direct = load("gev", "gev/direct/events.jsonl");
    assert_eq!(direct.activities.len(), 1);
    assert_eq!(direct.context(1).unwrap().inputs.len(), 2);
    assert_eq!(a.projection(None), b.projection(None));
    assert_ne!(a.activities[0].id, direct.activities[0].id);
    assert_eq!(a.turns.len(), 1);
    assert_eq!(a.activities.len(), 3);
    assert_eq!(a.activities[1].kind, Kind::Retrieval);
    assert!(matches!(&a.activities[1].links[0],Link::RequestedBy(id) if id==&a.activities[0].id));
    assert_eq!(a.activities[0].records[1].native["status"], 200);
    assert!(a.context(0).is_none());
    assert!(a.context(3).is_none());
}
#[test]
fn captured_retransmission_and_need() {
    let s = load("gev", "gev/need/events.jsonl");
    let first = s.context(1).unwrap();
    let second = s.context(2).unwrap();
    assert!(first.gaps.is_empty() && second.gaps.is_empty());
    assert!(first.usage.is_none());
    assert_eq!(
        second
            .inputs
            .iter()
            .map(|o| o.role.as_str())
            .collect::<Vec<_>>(),
        ["system", "user", "assistant", "user"]
    );
    for i in 0..2 {
        assert_eq!(first.inputs[i].content_id, second.inputs[i].content_id);
        assert_ne!(first.inputs[i].line, second.inputs[i].line);
    }
    assert_eq!(first.outputs[0].content_id, second.inputs[2].content_id);
    assert_eq!(
        s.activities[1].details[0].content_id,
        second.inputs[3].content_id
    );
    assert!(second
        .inputs
        .iter()
        .all(|o| o.evidence == Evidence::Recorded));
    assert_eq!(
        s.projection(Some(2)).unwrap()["context"]["outputs"][0]["content"],
        "fixture answer"
    );
}

#[test]
fn malformed_open_and_unresolved() {
    let s = load("gev", "broken.jsonl");
    assert_eq!(s.diagnostics.len(), 2);
    assert_eq!(s.activities.len(), 3);
    let r = s.context(1).unwrap();
    assert_eq!(r.inputs[0].evidence, Evidence::Unavailable);
    assert!(r.gaps.iter().any(|g| g == "missing request_end"));
    let other = s.context(2).unwrap();
    assert_eq!(other.usage.as_ref().unwrap()["prompt_tokens"], 4);
    assert!(other.gaps.iter().any(|g| g == "missing request_start"));
    assert_eq!(s.activities[2].gaps, ["unresolved request"]);
}

#[test]
fn rollout_calls_commands_and_rounds() {
    let s = load("codex", "codex.jsonl");
    assert!(s.diagnostics.is_empty());
    assert_eq!(s.turns.len(), 1);
    assert_eq!(s.activities.len(), 169);
    let tools: Vec<_> = s.execution().filter(|a| a.kind == Kind::Tool).collect();
    assert_eq!(tools.len(), 41);
    assert!(tools
        .iter()
        .all(|a| a.records.len() == 2 && a.gaps.is_empty()));
    assert_eq!(tools[0].records[0].line, 17);
    assert_eq!(tools[0].records[1].line, 24);
    assert!(s.execution().any(
        |a| a.kind == Kind::Command && a.records[0].native.get("exit_code") == Some(&json!(1))
    ));
    assert_eq!(
        s.execution()
            .filter_map(|a| a.round.as_ref()?.usage.as_ref())
            .count(),
        42
    );
    assert_eq!(
        s.context(42)
            .unwrap()
            .outputs
            .last()
            .unwrap()
            .phase
            .as_deref(),
        Some("final_answer")
    );
}

#[test]
fn bounded_history() {
    let s = load("codex", "codex.jsonl");
    let r = s.context(1).unwrap();
    assert_eq!(r.inputs.len(), 8);
    assert_eq!(r.inputs[0].evidence, Evidence::Unavailable);
    assert_eq!(r.inputs[6].evidence, Evidence::Inferred);
    assert_eq!(r.inputs[7].evidence, Evidence::Unavailable);
    assert_eq!(r.outputs[0].line, 16);
    assert_eq!(r.outputs[1].line, 17);
    let second = s.context(2).unwrap();
    assert_eq!(second.inputs.len(), 11);
    assert_eq!(second.inputs[10].line, 24);
    assert_eq!(second.inputs[9].content_id, r.outputs[1].content_id);
    assert_eq!(s.context(42).unwrap().inputs.len(), 119);
    assert!(!second.gaps.is_empty());
}

#[test]
fn replacement_child_usage_revision_and_open_tail() {
    let s = load("codex", "window.jsonl");
    assert!(matches!(&s.activities[1].links[0],Link::ReplacesWindow(w) if w=="original"));
    assert!(matches!(&s.activities[2].links[0],Link::UnresolvedThread(t) if t=="child"));
    let r = s.context(1).unwrap();
    assert_eq!(r.window.as_deref(), Some("next"));
    assert_eq!(r.inputs.len(), 1);
    assert_eq!(
        s.content_value(r.inputs[0].content_id.as_deref().unwrap())
            .unwrap()
            .as_str(),
        Some("summary")
    );
    assert_eq!(r.usage.as_ref().unwrap()["input_tokens"], 4);
    assert_eq!(s.activities[3].gaps, ["missing result"]);
    assert_eq!(s.activities[5].gaps, ["missing call"]);
    assert!(s.context(2).unwrap().usage.is_none());
    assert!(s.context(3).is_none());
}

#[test]
fn claude_logical_message_delta() {
    // One retained prefix item and two tail hashes. Only the first has a matching candidate.
    let mut s = Session::default();
    let base = [s.item(1, "system", json!("prefix"))];
    let mut inputs = base[..1].to_vec();
    let candidate = json!({"role":"user","content":"hello"});
    for hash in [
        "f4f7e767b9a1966921d93f1818bb0238c1633ed715f29a789b4e3a624ab16512",
        "0000000000000000000000000000000000000000000000000000000000000000",
    ] {
        let mut o = if digest(&serde_json::to_vec(&candidate).unwrap()) == hash {
            let mut verified = s.item(2, "user", candidate["content"].clone());
            verified.evidence = Evidence::HashVerified;
            verified
        } else {
            s.item(2, "unknown", Value::Null)
        };
        o.reference = Some(hash.into());
        inputs.push(o);
    }
    let a = s.activity(
        Kind::Model,
        None,
        "delta".into(),
        observe(2, &Value::Null, &Value::Null, "api-request"),
    );
    a.round.as_mut().unwrap().inputs = inputs;
    let view = s.projection(Some(1)).unwrap();
    let items = &view["context"]["inputs"];
    assert_eq!(items[1]["occurrence"]["evidence"], "HashVerified");
    assert_eq!(items[1]["content"], "hello");
    assert_eq!(items[2]["occurrence"]["evidence"], "Unavailable");
    assert!(items[2]["content"].is_null());
}

#[test]
fn byte_replay_matches_offline() {
    for (adapter, file) in [
        ("gev", "gev/direct/events.jsonl"),
        ("gev", "gev/need/events.jsonl"),
        ("gev", "gev/native/basic/events.jsonl"),
        ("gev", "gev/native/parallel/events.jsonl"),
        ("gev", "gev/native/files/events.jsonl"),
        ("gev", "broken.jsonl"),
        ("codex", "codex.jsonl"),
        ("codex", "window.jsonl"),
    ] {
        let path = Path::new("tests/fixtures").join(file);
        let mut reader = Ingestor::new(adapter, &path).unwrap();
        for b in std::fs::read(&path).unwrap() {
            reader.push(&[b]);
        }
        let got = reader.finish();
        let expected = import(adapter, &path).unwrap();
        assert_eq!(got.content, expected.content);
        assert_eq!(
            serde_json::to_value(got).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
}

#[test]
fn open_stream_waits_for_delimiter_or_finish() {
    let mut reader = Ingestor::new("gev", Path::new("tests/fixtures/broken.jsonl")).unwrap();
    for b in r#"{"kind":"request_start","request_id":"字"}"#.bytes() {
        reader.push(&[b]);
        assert!(reader.snapshot().activities.is_empty());
    }
    reader.push(b"\r\ninvalid\n{");
    reader.push(b"");
    let s = reader.snapshot();
    assert_eq!(s.activities[0].records[0].native["request_id"], "字");
    assert!(!s
        .context(1)
        .unwrap()
        .gaps
        .contains(&"missing request_end".into()));
    assert_eq!(s.diagnostics.len(), 1);
    assert_eq!(s.diagnostics[0].0, 2);
    let s = reader.finish();
    assert_eq!(s.diagnostics[1].0, 3);
    assert!(s
        .context(1)
        .unwrap()
        .gaps
        .contains(&"missing request_end".into()));
}

fn stream() -> Ingestor {
    Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap()
}
fn send(reader: &mut Ingestor, row: Value) {
    reader.push(format!("{row}\n").as_bytes())
}
fn fixture() -> Vec<Value> {
    include_str!("../../tests/fixtures/codex.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn prefix_ids_and_inferred_nesting() {
    let mut reader = stream();
    let mut ids = vec![];
    for (i, line) in include_bytes!("../../tests/fixtures/codex.jsonl")
        .split_inclusive(|b| *b == b'\n')
        .enumerate()
    {
        reader.push(line);
        let s = reader.snapshot();
        for key in &ids {
            assert!(s.activities.iter().any(|a| &a.id == key))
        }
        ids = s.execution().map(|a| a.id.clone()).collect();
        if i == 16 {
            assert_eq!(s.context(1).unwrap().outputs.len(), 2);
            assert!(s.context(1).unwrap().usage.is_none());
            assert_eq!(s.projection(None), reader.snapshot().projection(None));
        }
    }
    let s = reader.finish();
    let tool = s.execution().find(|a| a.kind == Kind::Tool).unwrap();
    let command = s.execution().find(|a| a.kind == Kind::Command).unwrap();
    let model = s.execution().find(|a| a.kind == Kind::Model).unwrap();
    assert_eq!(model.records.last().unwrap().native["response_id"], "id14");
    assert!(serde_json::to_string(&tool.links)
        .unwrap()
        .contains(&model.id));
    assert!(serde_json::to_string(&command.links)
        .unwrap()
        .contains(&tool.id));
    assert!(serde_json::to_string(&command.links)
        .unwrap()
        .contains("Inferred"));
}

#[test]
fn usage_first_cannot_claim_a_newly_sampled_user_group() {
    let rows = [
        json!({"type":"token_usage_record","payload":{"response_id":"old","usage":{"output_tokens":1}}}),
        json!({"type":"response_item","metadata":{"history_sequence":25},"payload":{"type":"message","role":"user","content":"next"}}),
        json!({"type":"response_item","metadata":{"history_sequence":26,"sampled_through_sequence":25},"payload":{"type":"reasoning","summary":["why"]}}),
        json!({"type":"response_item","metadata":{"history_sequence":27,"sampled_through_sequence":25},"payload":{"type":"message","role":"assistant","content":"checking"}}),
        json!({"type":"response_item","metadata":{"history_sequence":28,"sampled_through_sequence":25},"payload":{"type":"custom_tool_call","name":"exec","call_id":"c"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"new","usage":{"output_tokens":189}}}),
    ];
    let mut r = stream();
    let mut ids = Vec::new();
    let mut bytes = Vec::new();
    for row in rows {
        bytes.extend(format!("{row}\n").bytes());
        send(&mut r, row);
        let s = r.snapshot();
        assert!(s.context(1).unwrap().outputs.is_empty());
        assert!(s.activities.iter().map(|a| &a.id).take(ids.len()).eq(&ids));
        ids = s.execution().map(|a| a.id.clone()).collect();
    }
    let s = r.finish();
    let mut once = stream();
    once.push(&bytes);
    assert_eq!(s.projection(None), once.finish().projection(None));
    let new = s.context(2).unwrap();
    assert_eq!(new.response_id.as_deref(), Some("new"));
    assert_eq!(new.inputs[0].line, 2);
    assert_eq!(
        new.outputs.iter().map(|o| o.line).collect::<Vec<_>>(),
        [3, 4, 5]
    );
    assert!(new.outputs.iter().all(|o| o.evidence == Evidence::Inferred));
    for a in &s.activities[3..] {
        assert!(matches!(&a.links[0], Link::Parent{parent,..} if parent == &ids[2]));
    }
}

#[test]
fn late_outputs_respect_cutoffs_exact_ids_and_uncertain_user_sequences() {
    for (seq, bound, response, expected) in [
        (Some(8), Some(7), None, Some(1)),
        (Some(8), Some(8), None, Some(2)),
        (Some(8), Some(9), Some("old"), Some(1)),
        (None, Some(8), None, None),
        (Some(8), None, None, None),
    ] {
        let mut r = stream();
        send(
            &mut r,
            json!({"type":"token_usage_record","payload":{"response_id":"old","usage":{}}}),
        );
        for sequence in [seq, Some(9)] {
            send(
                &mut r,
                json!({"type":"response_item","metadata":{"history_sequence":sequence},"payload":{"type":"message","role":"user","content":"input"}}),
            );
        }
        send(
            &mut r,
            json!({"type":"response_item","metadata":{"sampled_through_sequence":bound},"payload":{"type":"message","role":"assistant","response_id":response,"content":"late"}}),
        );
        let s = r.finish();
        if let Some(round) = expected {
            let output = &s.context(round).unwrap().outputs[0];
            assert_eq!(output.line, 4);
            assert_eq!(output.evidence == Evidence::Recorded, response.is_some());
        } else {
            assert!(s.activities.last().unwrap().links.is_empty());
            assert_eq!(s.diagnostics[0].0, 4);
        }
    }
}

#[test]
fn earlier_usage_is_ineligible_when_a_fresh_usage_precedes_the_output() {
    let mut r = stream();
    for row in [
        json!({"type":"token_usage_record","payload":{"response_id":"old","usage":{}}}),
        json!({"type":"response_item","metadata":{"history_sequence":8},"payload":{"type":"message","role":"user","content":"next"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"fresh","usage":{}}}),
        json!({"type":"response_item","metadata":{"sampled_through_sequence":8},"payload":{"type":"message","role":"assistant","content":"first"}}),
        json!({"type":"response_item","metadata":{"history_sequence":10},"payload":{"type":"message","role":"user","content":"later"}}),
        json!({"type":"response_item","metadata":{"sampled_through_sequence":8},"payload":{"type":"message","role":"assistant","content":"sibling"}}),
    ] {
        send(&mut r, row);
    }
    let s = r.finish();
    assert!(s.context(1).unwrap().outputs.is_empty());
    assert_eq!(s.context(2).unwrap().outputs.len(), 2);
}

#[test]
fn early_usage_late_result_and_revision() {
    let rows = fixture();
    let mut reader = stream();
    for i in [0, 1, 17, 15, 16, 304] {
        send(&mut reader, rows[i].clone())
    }
    let s = reader.snapshot();
    assert_eq!(s.context(1).unwrap().outputs.len(), 2);
    assert!(s.context(2).is_none());
    let tool = s.execution().find(|a| a.kind == Kind::Tool).unwrap();
    assert!(tool.gaps.is_empty());
    let pinned = tool.id.clone();
    send(
        &mut reader,
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"other"}}),
    );
    send(&mut reader, rows[23].clone());
    send(
        &mut reader,
        json!({"type":"token_usage_record","payload":{"response_id":"id14","usage":{"input_tokens":9}}}),
    );
    let s = reader.finish();
    assert_eq!(s.activities.len(), 3);
    assert_eq!(
        s.execution()
            .find(|a| a.id == pinned)
            .unwrap()
            .records
            .len(),
        2
    );
    assert_eq!(
        s.context(1).unwrap().usage.as_ref().unwrap()["input_tokens"],
        9
    );
}

#[test]
fn old_window_cannot_take_new_output() {
    let mut reader = stream();
    send(
        &mut reader,
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"assistant","content":"old"}}),
    );
    send(
        &mut reader,
        json!({"type":"compacted","payload":{"previous_window_id":"old","window_id":"new","replacement_history":[]}}),
    );
    send(
        &mut reader,
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","content":"new"}}),
    );
    send(
        &mut reader,
        json!({"type":"token_usage_record","payload":{"response_id":"late","window_id":"old","usage":{"input_tokens":8}}}),
    );
    send(
        &mut reader,
        json!({"type":"response_item","metadata":{"window_id":"old","history_sequence":2},"payload":{"type":"message","role":"user","content":"late"}}),
    );
    send(
        &mut reader,
        json!({"type":"token_usage_record","payload":{"response_id":"fresh","window_id":"new","usage":{"input_tokens":2}}}),
    );
    let s = reader.finish();
    assert_eq!(
        s.context(2).unwrap().usage.as_ref().unwrap()["input_tokens"],
        2
    );
    assert!(s.context(3).is_none());
    assert!(!s.diagnostics.is_empty());
}

#[test]
fn recorded_parents_and_ambiguous_calls() {
    let mut reader = stream();
    for turn in ["a", "b"] {
        send(
            &mut reader,
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":turn}}),
        );
        send(
            &mut reader,
            json!({"type":"response_item","payload":{"type":"function_call","response_id":turn,"turn_id":turn,"call_id":"shared"}}),
        );
        send(
            &mut reader,
            json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":turn,"item":{"type":"CommandExecution","id":"cmd","call_id":"shared"}}}),
        );
    }
    send(
        &mut reader,
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"shared","output":"detached"}}),
    );
    let s = reader.finish();
    assert_eq!(
        s.records[0].native["unresolved"]["payload"]["output"],
        "detached"
    );
    assert_eq!(s.diagnostics[0].0, 7);
    for a in s.execution().filter(|a| a.kind != Kind::Model) {
        let [Link::Parent {
            parent,
            evidence: Evidence::Recorded,
        }] = a.links.as_slice()
        else {
            panic!()
        };
        let parent = s.resolve(parent).unwrap();
        assert_eq!(parent.turn, a.turn);
        assert_eq!(
            parent.kind,
            if a.kind == Kind::Tool {
                Kind::Model
            } else {
                Kind::Tool
            }
        );
    }
}

#[test]
fn ambiguous_usage_before_output_is_not_a_parent() {
    let mut reader = stream();
    for r in ["a", "b"] {
        send(
            &mut reader,
            json!({"type":"token_usage_record","payload":{"response_id":r,"usage":{"input_tokens":1}}}),
        );
    }
    send(
        &mut reader,
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":"unknown"}}),
    );
    let s = reader.finish();
    assert!(s.context(1).unwrap().outputs.is_empty());
    assert!(s.context(2).unwrap().outputs.is_empty());
    assert!(!s.diagnostics.is_empty());
}

#[test]
fn delayed_old_result_and_accounting_do_not_cross_compaction() {
    let mut reader = stream();
    let rows = fixture();
    for i in [0, 1, 16, 17] {
        send(&mut reader, rows[i].clone())
    }
    send(
        &mut reader,
        json!({"type":"compacted","payload":{"window_id":"next","previous_window_id":"old","replacement_history":[]}}),
    );
    send(&mut reader, rows[23].clone());
    send(
        &mut reader,
        json!({"type":"token_usage_record","payload":{"response_id":"id14","window_id":"old","usage":{"input_tokens":1}}}),
    );
    send(&mut reader, rows[25].clone());
    let s = reader.finish();
    assert_eq!(
        s.context(1).unwrap().usage.as_ref().unwrap()["input_tokens"],
        1
    );
    assert!(s.context(2).unwrap().inputs.is_empty());
    assert!(s
        .execution()
        .find(|a| a.kind == Kind::Tool)
        .unwrap()
        .gaps
        .is_empty());
}

#[test]
fn accounting_between_items_with_one_sampling_boundary() {
    let rows = fixture();
    let mut reader = stream();
    for i in [0, 1, 15, 17, 16, 23, 25, 26] {
        send(&mut reader, rows[i].clone())
    }
    let s = reader.finish();
    assert_eq!(s.context(1).unwrap().outputs.len(), 2);
    assert_eq!(s.context(2).unwrap().outputs[0].line, 7);
    assert!(s.context(3).is_none());
}

#[test]
fn late_usage_does_not_steal_the_next_provisional_round() {
    let rows = fixture();
    let mut reader = stream();
    for i in [0, 1, 15, 16, 17, 23, 25] {
        send(&mut reader, rows[i].clone())
    }
    let pinned = reader
        .snapshot()
        .execution()
        .filter(|a| a.kind == Kind::Model)
        .nth(1)
        .unwrap()
        .id
        .clone();
    send(
        &mut reader,
        json!({"type":"token_usage_record","payload":{"response_id":"id14","usage":{"input_tokens":1}}}),
    );
    send(&mut reader, rows[26].clone());
    let s = reader.finish();
    assert_eq!(
        s.context(1).unwrap().usage.as_ref().unwrap()["input_tokens"],
        1
    );
    assert_eq!(
        s.resolve(&pinned)
            .unwrap()
            .round
            .as_ref()
            .unwrap()
            .response_id
            .as_deref(),
        Some("id23")
    );
    assert!(s.context(3).is_none());
}

#[test]
fn stale_command_cannot_infer_a_new_window_parent() {
    let mut reader = stream();
    send(
        &mut reader,
        json!({"type":"compacted","payload":{"window_id":"new","previous_window_id":"old","replacement_history":[]}}),
    );
    send(
        &mut reader,
        json!({"type":"response_item","payload":{"type":"function_call","call_id":"new-call"}}),
    );
    send(
        &mut reader,
        json!({"type":"event_msg","payload":{"type":"item_completed","window_id":"old","item":{"type":"CommandExecution","id":"late"}}}),
    );
    let s = reader.finish();
    let cmd = s.execution().find(|a| a.kind == Kind::Command).unwrap();
    assert!(cmd.links.is_empty());
    assert_eq!(cmd.records[0].native["window_id"], "old");
    assert_eq!(s.diagnostics[0].0, 3);
}

fn metadata_row(kind: &str, session: &str, extra: Value) -> Value {
    let mut row = json!({
        "kind": kind,
        "session_id": session,
        "ts": "2026-12-16T00:00:00.000Z",
    });
    if let (Some(target), Some(extra)) = (row.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            target.insert(key.clone(), value.clone());
        }
    }
    row
}

#[test]
fn gev_title_metadata_states_and_activity_isolation() {
    let legacy = load("gev", "gev/direct/events.jsonl");
    assert_eq!(legacy.metadata.title, SessionTitle::Unavailable);
    assert!(!legacy.metadata.title.is_available());

    let mut reader =
        Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    send(
        &mut reader,
        metadata_row("session_start", "native-a", json!({"title": null})),
    );
    assert_eq!(reader.snapshot().metadata.title, SessionTitle::Cleared);
    assert!(reader.snapshot().metadata.title.is_available());

    send(
        &mut reader,
        metadata_row(
            "metadata_update",
            "native-a",
            json!({"title": "Initial title"}),
        ),
    );
    assert_eq!(
        reader.snapshot().metadata.title,
        SessionTitle::Established("Initial title".into())
    );
    send(
        &mut reader,
        metadata_row("turn_start", "native-a", json!({"turn_id": 1})),
    );
    send(
        &mut reader,
        metadata_row(
            "request_start",
            "native-a",
            json!({"request_id": 1, "turn_id": 1, "payload": "payloads/missing.json"}),
        ),
    );
    let before = reader.snapshot();
    assert_eq!(before.activities.len(), 1);
    assert_eq!(before.context(1).unwrap().inputs.len(), 1);
    assert_eq!(before.records.len(), 1, "only session_start is a record");
    let activity_id = before.activities[0].id.clone();

    send(
        &mut reader,
        metadata_row("metadata_update", "native-a", json!({"title": null})),
    );
    assert_eq!(reader.snapshot().metadata.title, SessionTitle::Cleared);
    send(
        &mut reader,
        metadata_row(
            "metadata_update",
            "native-a",
            json!({"title": "Regenerated title"}),
        ),
    );
    let after = reader.snapshot();
    assert_eq!(
        after.metadata.title,
        SessionTitle::Established("Regenerated title".into())
    );
    assert_eq!(after.activities.len(), 1);
    assert_eq!(after.execution().filter(|a| a.round.is_some()).count(), 1);
    assert_eq!(after.activities[0].id, activity_id);
    assert_eq!(after.records.len(), 1);
    assert_eq!(after.turns.len(), 1);
    assert_eq!(after.context(1).unwrap().inputs.len(), 1);
    assert!(after.diagnostics.is_empty());
    assert_eq!(after.session_id.as_deref(), Some("native-a"));
}

#[test]
fn gev_title_resolution_falls_back_to_first_question_and_normalizes_display_only() {
    let mut reader =
        Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    send(
        &mut reader,
        metadata_row("session_start", "native-fallback", json!({"title": null})),
    );
    send(
        &mut reader,
        metadata_row(
            "turn_start",
            "native-fallback",
            json!({"turn_id": 1, "question": "  First line\nsecond line  "}),
        ),
    );
    send(
        &mut reader,
        metadata_row(
            "turn_start",
            "native-fallback",
            json!({"turn_id": 2, "question": "Later question"}),
        ),
    );
    let snapshot = reader.snapshot();
    assert_eq!(snapshot.metadata.title, SessionTitle::Cleared);
    assert_eq!(
        snapshot.resolved_title(),
        SessionTitle::Established("  First line\nsecond line  ".into())
    );
    assert_eq!(
        snapshot.resolved_title().normalized_text().as_deref(),
        Some("First line second line")
    );

    send(
        &mut reader,
        metadata_row(
            "metadata_update",
            "native-fallback",
            json!({"title": "Explicit\nTitle"}),
        ),
    );
    let snapshot = reader.snapshot();
    assert_eq!(
        snapshot.resolved_title(),
        SessionTitle::Established("Explicit\nTitle".into())
    );
    assert_eq!(
        snapshot.resolved_title().normalized_text().as_deref(),
        Some("Explicit Title")
    );
    send(
        &mut reader,
        metadata_row("metadata_update", "native-fallback", json!({"title": null})),
    );
    assert_eq!(
        reader.snapshot().resolved_title(),
        SessionTitle::Established("  First line\nsecond line  ".into())
    );

    let dir = crate::temp::TestDir::new("title-fallback-payload");
    std::fs::create_dir_all(dir.join("payloads")).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        format!(
            "{}\n{}\n",
            metadata_row("session_start", "native-payload", json!({})),
            metadata_row(
                "request_start",
                "native-payload",
                json!({
                    "turn_id": 1,
                    "request_id": 1,
                    "payload": "payloads/first.json"
                })
            )
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("payloads").join("first.json"),
        json!({"messages":[
            {"role":"system","content":""},
            {"role":"user","content":"Payload question\nline two"}
        ]})
        .to_string(),
    )
    .unwrap();
    let imported = import("gev", &path).unwrap();
    assert_eq!(imported.metadata.title, SessionTitle::Unavailable);
    assert_eq!(
        imported.resolved_title(),
        SessionTitle::Established("Payload question\nline two".into())
    );
    assert_eq!(
        imported.resolved_title().normalized_text().as_deref(),
        Some("Payload question line two")
    );
}

#[test]
fn gev_session_start_initial_title_and_foreign_metadata_rejection() {
    let mut with_title =
        Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    send(
        &mut with_title,
        metadata_row(
            "session_start",
            "native-a",
            json!({"title": "Already titled"}),
        ),
    );
    assert_eq!(
        with_title.snapshot().metadata.title,
        SessionTitle::Established("Already titled".into())
    );

    send(
        &mut with_title,
        metadata_row("metadata_update", "native-b", json!({"title": "Foreign"})),
    );
    send(
        &mut with_title,
        metadata_row("turn_start", "native-b", json!({"turn_id": 1})),
    );
    let s = with_title.snapshot();
    assert_eq!(
        s.metadata.title,
        SessionTitle::Established("Already titled".into()),
        "foreign metadata must not change this session's title"
    );
    assert_eq!(s.session_id.as_deref(), Some("native-a"));
    assert!(s.activities.is_empty() && s.turns.is_empty());
    assert_eq!(
        s.diagnostics,
        [(2, "foreign session".into()), (3, "foreign session".into())]
    );
}

#[test]
fn gev_metadata_incremental_ingestion_matches_offline_import() {
    let rows = [
        metadata_row("session_start", "native-meta", json!({"title": null})),
        metadata_row(
            "metadata_update",
            "native-meta",
            json!({"title": "First talk"}),
        ),
        metadata_row("turn_start", "native-meta", json!({"turn_id": 1})),
        metadata_row("metadata_update", "native-meta", json!({"title": null})),
        metadata_row(
            "metadata_update",
            "native-meta",
            json!({"title": "Second talk"}),
        ),
        metadata_row("session_end", "native-meta", json!({})),
    ];
    let text: String = rows
        .iter()
        .map(|row| format!("{row}\n"))
        .collect::<Vec<_>>()
        .join("");
    let dir = crate::temp::TestDir::new("metadata");
    let path = dir.join("events.jsonl");
    std::fs::write(&path, &text).unwrap();

    let offline = import("gev", &path).unwrap();
    let mut incremental = Ingestor::new("gev", &path).unwrap();
    let mut seen = Vec::new();
    for line in text.split_inclusive('\n') {
        incremental.push(line.as_bytes());
        seen.push(incremental.snapshot().metadata.title.clone());
    }
    assert_eq!(
        seen,
        [
            SessionTitle::Cleared,
            SessionTitle::Established("First talk".into()),
            SessionTitle::Established("First talk".into()),
            SessionTitle::Cleared,
            SessionTitle::Established("Second talk".into()),
            SessionTitle::Established("Second talk".into()),
        ]
    );
    let incremental = incremental.finish();
    assert_eq!(incremental.metadata, offline.metadata);
    assert_eq!(
        serde_json::to_value(&incremental).unwrap(),
        serde_json::to_value(&offline).unwrap()
    );
    assert_eq!(
        offline.metadata.title,
        SessionTitle::Established("Second talk".into())
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn codex_native_identity_separates_thread_and_session() {
    // Current recordings carry both the thread id and the parent/session id.
    let mut current = stream();
    send(
        &mut current,
        json!({
            "type": "session_meta",
            "payload": {"id": "thread-a", "session_id": "shared-session"}
        }),
    );
    let s = current.snapshot();
    assert_eq!(s.thread_id.as_deref(), Some("thread-a"));
    assert_eq!(s.session_id.as_deref(), Some("shared-session"));
    assert_eq!(s.native_id(), Some("thread-a"));
    assert_eq!(
        s.projection(None).unwrap()["thread"],
        json!("thread-a"),
        "session and thread stay separate in projections"
    );
    assert_eq!(
        s.projection(None).unwrap()["session"],
        json!("shared-session")
    );

    // Existing usage correlation still checks both recorded identifiers.
    send(
        &mut current,
        json!({
            "type": "token_usage_record",
            "payload": {
                "session_id": "shared-session",
                "thread_id": "thread-a",
                "response_id": "r1",
                "usage": {"input_tokens": 1}
            }
        }),
    );
    assert!(current.snapshot().diagnostics.is_empty());
    send(
        &mut current,
        json!({
            "type": "token_usage_record",
            "payload": {
                "session_id": "shared-session",
                "thread_id": "thread-other",
                "response_id": "r2",
                "usage": {"input_tokens": 1}
            }
        }),
    );
    assert!(current
        .snapshot()
        .diagnostics
        .iter()
        .any(|(_, message)| message == "foreign usage record"));

    // Older recordings may omit one or both identifiers; nothing is invented.
    let mut legacy_thread = stream();
    send(
        &mut legacy_thread,
        json!({"type": "session_meta", "payload": {"id": "only-thread"}}),
    );
    let s = legacy_thread.snapshot();
    assert_eq!(s.thread_id.as_deref(), Some("only-thread"));
    assert_eq!(s.session_id, None);
    assert_eq!(s.native_id(), Some("only-thread"));

    let mut legacy_session = stream();
    send(
        &mut legacy_session,
        json!({"type": "session_meta", "payload": {"session_id": "only-session"}}),
    );
    let s = legacy_session.snapshot();
    assert_eq!(s.thread_id, None);
    assert_eq!(s.session_id.as_deref(), Some("only-session"));
    assert_eq!(s.native_id(), Some("only-session"));

    let mut empty = stream();
    send(&mut empty, json!({"type": "session_meta", "payload": {}}));
    let s = empty.snapshot();
    assert_eq!(s.thread_id, None);
    assert_eq!(s.session_id, None);
    assert_eq!(s.native_id(), None);
}

#[test]
fn native_id_abbreviation_uses_last_eight_unicode_scalars() {
    assert_eq!(short_session_id("0123456789abcdef"), "…89abcdef");
    assert_eq!(short_session_id("12345678"), "12345678");
    assert_eq!(short_session_id("abc"), "abc");
    assert_eq!(short_session_id("αβγδεζηθι"), "…βγδεζηθι");
    assert_eq!(short_session_id("αβγδεζηθ"), "αβγδεζηθ");
}

fn repository_json(
    name: &str,
    branch: Option<&str>,
    detached: bool,
    head: Option<&str>,
    state: &str,
) -> Value {
    json!({
        "working_dir": "/work",
        "root": format!("/work/{name}"),
        "name": name,
        "branch": branch,
        "detached": detached,
        "head": head,
        "file_status": {
            "state": state,
            "staged": state == "staged" || state == "staged_modified",
            "unstaged": state == "modified" || state == "staged_modified",
            "index": match state {
                "staged" | "staged_modified" => json!("M"),
                _ => Value::Null,
            },
            "worktree": match state {
                "modified" | "staged_modified" => json!("M"),
                _ => Value::Null,
            },
        },
    })
}

#[test]
fn repository_file_states_round_trip_recording_names_and_labels() {
    let states = [
        (RepositoryFileState::Clean, "clean", "Clean"),
        (RepositoryFileState::Modified, "modified", "Modified"),
        (RepositoryFileState::Staged, "staged", "Staged"),
        (
            RepositoryFileState::StagedModified,
            "staged_modified",
            "Staged+Modified",
        ),
        (RepositoryFileState::Untracked, "untracked", "Untracked"),
        (RepositoryFileState::Ignored, "ignored", "Ignored"),
        (
            RepositoryFileState::Unavailable,
            "unavailable",
            "Status unavailable",
        ),
    ];
    for (state, name, label) in states {
        assert_eq!(state.as_str(), name);
        assert_eq!(RepositoryFileState::from_recording(name), Some(state));
        assert_eq!(state.label(), label);
    }
    assert_eq!(RepositoryFileState::from_recording("unknown"), None);
}

#[test]
fn gev_repository_metadata_updates_clearing_and_activity_isolation() {
    let legacy = load("gev", "gev/direct/events.jsonl");
    assert_eq!(legacy.metadata.repository, SessionRepository::Unavailable);
    assert!(!legacy.metadata.repository.is_available());
    assert_eq!(legacy.metadata.repository.repository(), None);

    let mut reader =
        Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    send(
        &mut reader,
        metadata_row("session_start", "native-repo", json!({"repository": null})),
    );
    assert_eq!(
        reader.snapshot().metadata.repository,
        SessionRepository::Cleared
    );
    assert!(!reader.snapshot().metadata.repository.is_available());

    let head = "1111111111111111111111111111111111111111";
    let first = repository_json("repo-one", Some("main"), false, Some(head), "clean");
    send(
        &mut reader,
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": first}),
        ),
    );
    let snapshot = reader.snapshot();
    let present = snapshot
        .metadata
        .repository
        .repository()
        .expect("repository metadata");
    assert!(snapshot.metadata.repository.is_available());
    assert_eq!(present.working_dir.as_deref(), Some("/work"));
    assert_eq!(present.root.as_deref(), Some("/work/repo-one"));
    assert_eq!(present.name.as_deref(), Some("repo-one"));
    assert_eq!(present.branch.as_deref(), Some("main"));
    assert!(!present.detached);
    assert_eq!(present.head.as_deref(), Some(head));
    assert_eq!(present.short_head().as_deref(), Some("1111111"));
    assert_eq!(present.branch_label(), "main");
    assert_eq!(present.file_status.state, RepositoryFileState::Clean);
    assert!(!present.file_status.staged && !present.file_status.unstaged);
    assert_eq!(present.file_status.index, None);
    assert_eq!(present.file_status.worktree, None);
    assert_eq!(present.file_status.state.label(), "Clean");

    send(
        &mut reader,
        metadata_row("turn_start", "native-repo", json!({"turn_id": 1})),
    );
    send(
        &mut reader,
        metadata_row(
            "request_start",
            "native-repo",
            json!({"request_id": 1, "turn_id": 1, "payload": "payloads/missing.json"}),
        ),
    );
    let before = reader.snapshot();
    assert_eq!(before.activities.len(), 1);
    assert_eq!(before.execution().filter(|a| a.round.is_some()).count(), 1);
    assert_eq!(before.context(1).unwrap().inputs.len(), 1);
    assert_eq!(before.records.len(), 1, "only session_start is a record");
    let activity_id = before.activities[0].id.clone();

    let modified = repository_json("repo-two", Some("feature"), false, Some(head), "modified");
    send(
        &mut reader,
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": modified}),
        ),
    );
    let snapshot = reader.snapshot();
    let present = snapshot.metadata.repository.repository().unwrap();
    assert_eq!(present.name.as_deref(), Some("repo-two"));
    assert_eq!(present.branch_label(), "feature");
    assert_eq!(present.file_status.state, RepositoryFileState::Modified);
    assert_eq!(present.file_status.index, None);
    assert_eq!(present.file_status.worktree, Some('M'));
    assert_eq!(snapshot.metadata.title, SessionTitle::Unavailable);

    send(
        &mut reader,
        metadata_row(
            "metadata_update",
            "native-repo",
            json!({"title": "Title stays"}),
        ),
    );
    let snapshot = reader.snapshot();
    assert_eq!(
        snapshot.metadata.title,
        SessionTitle::Established("Title stays".into())
    );
    assert_eq!(
        snapshot
            .metadata
            .repository
            .repository()
            .unwrap()
            .name
            .as_deref(),
        Some("repo-two"),
        "title updates leave repository metadata untouched"
    );

    send(
        &mut reader,
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": null}),
        ),
    );
    let snapshot = reader.snapshot();
    assert_eq!(
        snapshot.metadata.repository,
        SessionRepository::Cleared,
        "explicit null clears repository metadata"
    );
    assert_eq!(
        snapshot.metadata.title,
        SessionTitle::Established("Title stays".into())
    );
    assert!(!snapshot.metadata.repository.is_available());

    send(
        &mut reader,
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": repository_json("repo-detached", None, true, None, "unavailable")}),
        ),
    );
    send(
        &mut reader,
        metadata_row("metadata_update", "native-repo", json!({"title": null})),
    );
    let after = reader.snapshot();
    let present = after.metadata.repository.repository().unwrap();
    assert_eq!(present.name.as_deref(), Some("repo-detached"));
    assert_eq!(present.branch_label(), "detached");
    assert_eq!(present.short_head(), None);
    assert_eq!(present.file_status.state, RepositoryFileState::Unavailable);
    assert_eq!(present.file_status.state.label(), "Status unavailable");
    assert_eq!(after.metadata.title, SessionTitle::Cleared);
    assert_eq!(after.activities.len(), 1);
    assert_eq!(after.execution().filter(|a| a.round.is_some()).count(), 1);
    assert_eq!(after.activities[0].id, activity_id);
    assert_eq!(after.records.len(), 1);
    assert_eq!(after.turns.len(), 1);
    assert_eq!(after.context(1).unwrap().inputs.len(), 1);
    assert!(after.diagnostics.is_empty());
    assert_eq!(after.session_id.as_deref(), Some("native-repo"));
}

#[test]
fn gev_session_start_repository_and_foreign_metadata_rejection() {
    let mut reader =
        Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    send(
        &mut reader,
        metadata_row(
            "session_start",
            "native-start",
            json!({
                "title": "Started",
                "repository": repository_json(
                    "repo-start",
                    Some("main"),
                    false,
                    Some("2222222222222222222222222222222222222222"),
                    "staged_modified",
                ),
            }),
        ),
    );
    let snapshot = reader.snapshot();
    assert_eq!(
        snapshot.metadata.title,
        SessionTitle::Established("Started".into())
    );
    let present = snapshot.metadata.repository.repository().unwrap();
    assert_eq!(present.name.as_deref(), Some("repo-start"));
    assert_eq!(
        present.file_status.state,
        RepositoryFileState::StagedModified
    );
    assert!(present.file_status.staged && present.file_status.unstaged);
    assert_eq!(present.file_status.index, Some('M'));
    assert_eq!(present.file_status.worktree, Some('M'));
    assert_eq!(present.file_status.state.label(), "Staged+Modified");

    send(
        &mut reader,
        metadata_row(
            "repository_update",
            "foreign-session",
            json!({"repository": repository_json("foreign", Some("dev"), false, None, "modified")}),
        ),
    );
    send(
        &mut reader,
        metadata_row(
            "metadata_update",
            "foreign-session",
            json!({"title": "Foreign"}),
        ),
    );
    let snapshot = reader.snapshot();
    assert_eq!(
        snapshot
            .metadata
            .repository
            .repository()
            .unwrap()
            .name
            .as_deref(),
        Some("repo-start"),
        "foreign repository metadata must not change this session"
    );
    assert_eq!(
        snapshot.metadata.title,
        SessionTitle::Established("Started".into())
    );
    assert_eq!(snapshot.session_id.as_deref(), Some("native-start"));
    assert_eq!(
        snapshot.diagnostics,
        [(2, "foreign session".into()), (3, "foreign session".into())]
    );
}

#[test]
fn gev_repository_incremental_ingestion_matches_offline_import() {
    let first = repository_json(
        "repo-a",
        Some("main"),
        false,
        Some("3333333333333333333333333333333333333333"),
        "clean",
    );
    let second = repository_json(
        "repo-b",
        Some("dev"),
        false,
        Some("4444444444444444444444444444444444444444"),
        "staged",
    );
    let third = repository_json(
        "repo-c",
        None,
        true,
        Some("5555555555555555555555555555555555555555"),
        "ignored",
    );
    let rows = [
        metadata_row(
            "session_start",
            "native-repo",
            json!({"title": null, "repository": first}),
        ),
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": second}),
        ),
        metadata_row("turn_start", "native-repo", json!({"turn_id": 1})),
        metadata_row(
            "metadata_update",
            "native-repo",
            json!({"title": "After repo"}),
        ),
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": null}),
        ),
        metadata_row(
            "repository_update",
            "native-repo",
            json!({"repository": third}),
        ),
        metadata_row("session_end", "native-repo", json!({})),
    ];
    let text: String = rows
        .iter()
        .map(|row| format!("{row}\n"))
        .collect::<Vec<_>>()
        .join("");
    let dir = crate::temp::TestDir::new("repository");
    let path = dir.join("events.jsonl");
    std::fs::write(&path, &text).unwrap();

    let offline = import("gev", &path).unwrap();
    let mut incremental = Ingestor::new("gev", &path).unwrap();
    let mut seen = Vec::new();
    for line in text.split_inclusive('\n') {
        incremental.push(line.as_bytes());
        seen.push(incremental.snapshot().metadata.repository.clone());
    }
    let expected_names = [
        Some("repo-a"),
        Some("repo-b"),
        Some("repo-b"),
        Some("repo-b"),
        None,
        Some("repo-c"),
        Some("repo-c"),
    ];
    assert_eq!(
        seen.iter()
            .map(|repository| { repository.repository().and_then(|r| r.name.as_deref()) })
            .collect::<Vec<_>>(),
        expected_names
    );
    assert_eq!(seen[4], SessionRepository::Cleared);
    let incremental = incremental.finish();
    assert_eq!(incremental.metadata, offline.metadata);
    assert_eq!(
        serde_json::to_value(&incremental).unwrap(),
        serde_json::to_value(&offline).unwrap()
    );
    let present = offline.metadata.repository.repository().unwrap();
    assert_eq!(present.name.as_deref(), Some("repo-c"));
    assert_eq!(present.branch_label(), "detached");
    assert_eq!(present.file_status.state, RepositoryFileState::Ignored);
    assert_eq!(
        offline.metadata.title,
        SessionTitle::Established("After repo".into())
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn codex_metadata_decodes_recorded_cwd_and_session_start_git() {
    let mut reader = stream();
    send(
        &mut reader,
        json!({
            "type": "session_meta",
            "payload": {
                "id": "thread-meta",
                "session_id": "session-meta",
                "cwd": "/work/alpha",
                "git": {
                    "branch": "feature/codex",
                    "commit_hash": "abcdef1234567890abcdef1234567890abcdef12"
                }
            }
        }),
    );
    let s = reader.snapshot();
    assert_eq!(s.metadata.working_dir.as_deref(), Some("/work/alpha"));
    let repository = s.metadata.repository.repository().expect("recorded git");
    assert_eq!(repository.branch.as_deref(), Some("feature/codex"));
    assert_eq!(
        repository.short_head().as_deref(),
        Some("abcdef1"),
        "commit id is kept in full and abbreviated only for display"
    );
    assert_eq!(
        repository.root, None,
        "Codex records no repository root; none is invented"
    );
    assert_eq!(repository.name, None, "no repository name is invented");
    assert!(!repository.detached, "detached state is not inferred");
    assert_eq!(
        repository.file_status,
        RepositoryFileStatus::default(),
        "Codex records no file status"
    );
    assert_eq!(
        s.metadata.title,
        SessionTitle::Unavailable,
        "the recording carries no title metadata"
    );

    // A later turn context updates the working directory only.
    send(
        &mut reader,
        json!({
            "type": "turn_context",
            "payload": {"turn_id": "t1", "cwd": "/work/beta"}
        }),
    );
    let s = reader.snapshot();
    assert_eq!(s.metadata.working_dir.as_deref(), Some("/work/beta"));
    assert_eq!(
        s.metadata.repository.repository().unwrap().head.as_deref(),
        Some("abcdef1234567890abcdef1234567890abcdef12"),
        "git facts stay as recorded at session creation"
    );
    // A turn context without a cwd leaves the recorded directory unchanged.
    send(
        &mut reader,
        json!({"type": "turn_context", "payload": {"turn_id": "t2"}}),
    );
    assert_eq!(
        reader.snapshot().metadata.working_dir.as_deref(),
        Some("/work/beta")
    );

    // Absent git stays unavailable; explicit null is recorded absence; empty
    // strings never become values.
    let mut without_git = stream();
    send(
        &mut without_git,
        json!({"type": "session_meta", "payload": {"id": "t"}}),
    );
    assert_eq!(
        without_git.snapshot().metadata.repository,
        SessionRepository::Unavailable
    );
    assert_eq!(without_git.snapshot().metadata.working_dir, None);

    let mut cleared_git = stream();
    send(
        &mut cleared_git,
        json!({"type": "session_meta", "payload": {"id": "t", "cwd": "", "git": null}}),
    );
    assert_eq!(
        cleared_git.snapshot().metadata.repository,
        SessionRepository::Cleared
    );
    assert_eq!(cleared_git.snapshot().metadata.working_dir, None);

    let mut empty_git = stream();
    send(
        &mut empty_git,
        json!({
            "type": "session_meta",
            "payload": {"id": "t", "git": {"branch": "", "repository_url": "https://example.invalid/r.git"}}
        }),
    );
    let repository = empty_git
        .snapshot()
        .metadata
        .repository
        .repository()
        .expect("a recorded git object stays present");
    assert_eq!(repository.branch, None);
    assert_eq!(repository.head, None);
    assert_eq!(repository.branch_label(), "unknown");
    assert_eq!(repository.name, None);
    assert_eq!(repository.root, None);
}

#[test]
fn codex_metadata_incremental_ingestion_matches_offline_import() {
    let rows = [
        json!({
            "type": "session_meta",
            "payload": {
                "id": "thread-meta",
                "session_id": "session-meta",
                "cwd": "/work/alpha",
                "git": {"branch": "main", "commit_hash": "1111111111111111111111111111111111111111"}
            }
        }),
        json!({"type": "turn_context", "payload": {"turn_id": "t1", "cwd": "/work/beta"}}),
        json!({"type": "event_msg", "payload": {"type": "task_started", "turn_id": "t1"}}),
        json!({"type": "event_msg", "payload": {"type": "task_complete", "turn_id": "t1"}}),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let dir = crate::temp::TestDir::new("codex-metadata");
    let path = dir.join("rollout-metadata.jsonl");
    std::fs::write(&path, &text).unwrap();

    let offline = import("codex", &path).unwrap();
    let mut incremental = Ingestor::new("codex", &path).unwrap();
    for line in text.split_inclusive('\n') {
        incremental.push(line.as_bytes());
    }
    let incremental = incremental.finish();
    assert_eq!(incremental.metadata, offline.metadata);
    assert_eq!(
        serde_json::to_value(&incremental).unwrap(),
        serde_json::to_value(&offline).unwrap()
    );
    assert_eq!(offline.metadata.working_dir.as_deref(), Some("/work/beta"));
    assert_eq!(
        offline
            .metadata
            .repository
            .repository()
            .unwrap()
            .branch
            .as_deref(),
        Some("main")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn malformed_or_unsupported_code_mode_escapes_do_not_supply_correlation_evidence() {
    const T0: u64 = 1_767_225_600_000;
    let cases = [
        (
            "call-unknown-escape",
            "text(await tools.exec_command({cmd:\"echo \\q\"}));",
            "echo q",
        ),
        (
            "call-invalid-hex",
            "text(await tools.exec_command({cmd:\"echo \\xZZ\"}));",
            "echo xZZ",
        ),
        (
            "call-malformed-template",
            "text(await tools.exec_command({cmd:`echo \\q`}));",
            "echo q",
        ),
    ];
    let mut reader = stream();
    for (index, (call_id, input, _)) in cases.iter().enumerate() {
        let offset = index + 1;
        send(
            &mut reader,
            json!({
                "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call",
                    "turn_id": "t1",
                    "name": "exec",
                    "call_id": call_id,
                    "input": input
                }
            }),
        );
    }
    for (index, (_, _, script)) in cases.iter().enumerate() {
        let offset = index + 10;
        send(
            &mut reader,
            json!({
                "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
                "type": "event_msg",
                "payload": {
                    "type": "item_completed",
                    "turn_id": "t1",
                    "started_at_ms": T0 + 1000 + index as u64 * 200,
                    "completed_at_ms": T0 + 1100 + index as u64 * 200,
                    "item": {
                        "type": "CommandExecution",
                        "id": format!("exec-malformed-{index}"),
                        "command": ["pwsh", "-Command", script],
                        "cwd": "C:/repo",
                        "source": "unified_exec",
                        "status": "completed",
                        "exit_code": 0,
                        "aggregated_output": "ok",
                        "durationMs": 100
                    }
                }
            }),
        );
    }
    let session = reader.finish();
    let commands: Vec<_> = session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Command)
        .collect();
    assert_eq!(commands.len(), cases.len());
    assert!(commands.iter().all(|command| {
        !command
            .links
            .iter()
            .any(|link| matches!(link, Link::Parent { .. }))
    }));
    let access = session.access();
    for (call_id, input, _) in cases {
        let execution = access
            .executions()
            .find(|execution| execution.call_id().as_deref() == Some(call_id))
            .expect("execution for malformed tool call");
        assert_eq!(
            execution
                .invocation()
                .and_then(|invocation| invocation.get("input"))
                .and_then(Value::as_str),
            Some(input)
        );
        assert_eq!(execution.commands().count(), 0);
        let operations: Vec<_> = execution.operations().collect();
        assert!(operations
            .iter()
            .any(|operation| operation.kind() == crate::session::OperationKind::Unsupported));
        assert!(operations
            .iter()
            .all(|operation| operation.command().is_none()));
    }
}

#[test]
fn escaped_code_mode_command_string_matches_exact_decoded_script() {
    const T0: u64 = 1_767_225_600_000;
    let script = "@'\nprint(\"one\")\nprint('two')\n'@ | python -";
    let input = "text(await tools.exec_command({cmd:\"@'\\nprint(\\\"one\\\")\\nprint('two')\\n'@ | python -\",\"max_output_tokens\":100}));";
    let mut reader = stream();
    send(
        &mut reader,
        json!({
            "timestamp": "2026-01-01T00:00:01.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "turn_id": "t1",
                "name": "exec",
                "call_id": "escaped",
                "input": input
            }
        }),
    );
    send(
        &mut reader,
        json!({
            "timestamp": "2026-01-01T00:00:02.000Z",
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "turn_id": "t1",
                "started_at_ms": T0 + 1050,
                "completed_at_ms": T0 + 1200,
                "item": {
                    "type": "CommandExecution",
                    "id": "exec-escaped",
                    "command": ["pwsh", "-Command", script],
                    "cwd": "C:/repo",
                    "source": "unified_exec",
                    "status": "completed",
                    "exit_code": 0,
                    "aggregated_output": "one",
                    "durationMs": 150
                }
            }
        }),
    );
    send(
        &mut reader,
        json!({
            "timestamp": "2026-01-01T00:00:03.000Z",
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "turn_id": "t1",
                "started_at_ms": T0 + 1100,
                "completed_at_ms": T0 + 1250,
                "item": {
                    "type": "CommandExecution",
                    "id": "exec-other",
                    "command": ["pwsh", "-Command", script.replace("two", "three")],
                    "cwd": "C:/repo",
                    "source": "unified_exec",
                    "status": "completed",
                    "exit_code": 0,
                    "aggregated_output": "three",
                    "durationMs": 150
                }
            }
        }),
    );
    let session = reader.finish();
    let tool = session
        .activities
        .iter()
        .find(|activity| activity.kind == Kind::Tool)
        .unwrap();
    let commands: Vec<_> = session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Command)
        .collect();
    assert_eq!(commands.len(), 2);
    let matching = &commands[0];
    let other = &commands[1];
    assert!(matching.links.iter().any(|link| matches!(
        link,
        Link::Parent { parent, evidence: Evidence::Inferred } if parent == &tool.id
    )));
    assert!(
        other.links.is_empty(),
        "non-exact decoded text must stay uncorrelated"
    );
    let access = session.access();
    let execution = access.execution(&tool.id).unwrap();
    assert_eq!(execution.commands().count(), 1);
    assert_eq!(execution.commands().next().unwrap().id(), matching.id);
}

#[test]
fn resolved_uses_projection_index_with_duplicate_and_missing_ids() {
    let mut session = load("codex", "greeting-codex.jsonl");
    assert!(!session.has_semantic_projection());
    let first_id = session.activities[0].id.clone();
    let duplicate_index = session.activities.len();
    let mut duplicate = session.activities[0].as_ref().clone();
    duplicate.gaps = vec!["duplicate activity".into()];
    session.activities.push(duplicate.into());

    // Cold resolution builds the canonical projection once without recursion.
    let resolved = session.resolved(&first_id).expect("first activity");
    assert!(std::ptr::eq(resolved, session.activities[0].as_ref()));
    assert!(!std::ptr::eq(
        resolved,
        session.activities[duplicate_index].as_ref()
    ));
    assert_eq!(
        session.semantic_projection().activity_index(&first_id),
        Some(0)
    );

    // Public resolve preserves its first-in-source-order duplicate behavior.
    let public = session.resolve(&first_id).expect("first activity");
    assert!(std::ptr::eq(public, resolved));
    assert!(session.resolved("missing-activity-id").is_none());
    assert!(session.resolve("missing-activity-id").is_none());
}

#[test]
fn document_and_markdown_lookup_paths_do_not_recurse_on_cold_sessions() {
    let document_session = load("codex", "greeting-codex.jsonl");
    assert!(!document_session.has_semantic_projection());
    let view = document_session
        .semantic_activity(&document_session.activities[0].id)
        .expect("semantic activity");
    assert!(!document_session.has_semantic_projection());
    let _ = crate::session::document::content(&document_session, &view);
    assert!(document_session.has_semantic_projection());

    let markdown_session = load("codex", "greeting-codex.jsonl");
    assert!(!markdown_session.has_semantic_projection());
    let id = markdown_session.activities[0].id.clone();
    assert!(markdown_session.markdown().activity(&id).is_some());
    assert!(markdown_session.has_semantic_projection());

    let execution_session = load("codex", "greeting-codex.jsonl");
    assert!(!execution_session.has_semantic_projection());
    let activity = execution_session.activities[0].clone();
    let _ = crate::execution::metadata(&execution_session, &activity);
    assert!(execution_session.has_semantic_projection());
}
