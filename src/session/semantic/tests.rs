use super::*;
use crate::session::{import, Ingestor, Link};
use serde_json::json;
use std::path::Path;

fn stream() -> Ingestor {
    Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap()
}

fn push(reader: &mut Ingestor, row: Value) {
    reader.push(format!("{row}\n").as_bytes());
}

fn response(reader: &mut Ingestor, payload: Value) {
    push(reader, json!({"type":"response_item","payload":payload}));
}

fn completed(reader: &mut Ingestor, item: Value) {
    push(
        reader,
        json!({"type":"event_msg","payload":{"type":"item_completed","item":item}}),
    );
}

#[test]
fn message_completion_only_times_the_matching_message_in_either_order() {
    let mut r = stream();
    let message = json!({"type":"message","role":"assistant","id":"m","phase":"commentary","content":"hello","turn_id":"a"});
    let end = json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"a","item":{"type":"AgentMessage","id":"m"},"started_at_ms":12,"completed_at_ms":144}});
    response(&mut r, message.clone());
    let id = r.snapshot().activities[0].id.clone();
    let before = r.snapshot().projection(None);
    assert_eq!(
        r.snapshot().semantic_activity(&id).unwrap().duration(),
        None
    );
    push(&mut r, end.clone());
    assert_eq!(before, r.snapshot().projection(None));
    let expected = Some((Duration::from_millis(132), DurationSource::Timestamps));
    assert_eq!(
        r.snapshot().semantic_activity(&id).unwrap().duration(),
        expected
    );
    assert!(r
        .snapshot()
        .semantic()
        .filter(|v| matches!(v.content, Content::Model(_)))
        .all(|v| v.duration().is_none()));
    let mut early = stream();
    push(&mut early, end.clone());
    response(&mut early, message.clone());
    assert_eq!(
        early.finish().semantic().next().unwrap().duration(),
        expected
    );
    for (key, value) in [("turn_id", "b"), ("id", "other"), ("role", "user")] {
        let mut wrong = stream();
        let mut other = message.clone();
        other[key] = value.into();
        response(&mut wrong, other);
        push(&mut wrong, end.clone());
        assert!(wrong.finish().semantic().all(|v| v.duration().is_none()));
    }
    response(&mut r, message);
    assert!(r.finish().semantic().all(|v| v.duration().is_none()));
}

#[test]
fn explicit_request_pair_excludes_other_requests_and_turn_time() {
    let mut r = Ingestor::new("gev", Path::new("tests/fixtures/broken.jsonl")).unwrap();
    push(
        &mut r,
        json!({"kind":"request_start","turn_id":1,"request_id":1,"ts":"2026-01-01T00:00:00Z"}),
    );
    push(
        &mut r,
        json!({"kind":"request_end","turn_id":1,"request_id":2,"ts":"2026-01-01T00:00:01Z"}),
    );
    assert!(r.snapshot().semantic().all(|v| v.duration().is_none()));
    push(
        &mut r,
        json!({"kind":"request_end","turn_id":1,"request_id":1,"ts":"2026-01-01T00:00:02Z"}),
    );
    assert_eq!(
        r.finish().semantic().next().unwrap().duration(),
        Some((Duration::from_secs(2), DurationSource::Timestamps))
    );
}

#[test]
fn explicit_file_bounds_and_recorded_zero() {
    let mut r = stream();
    for (id, start, end, ms) in [
        ("a", 5, 9, None),
        ("b", 12, 3, None),
        ("c", 1, 4, Some(0)),
        ("d", 2, 2, None),
    ] {
        push(
            &mut r,
            json!({"type":"event_msg","payload":{"type":"item_completed","started_at_ms":start,"completed_at_ms":end,"item":{"type":"FileChange","id":id,"duration_ms":ms}}}),
        );
    }
    let s = r.finish();
    assert_eq!(
        s.semantic().map(|v| v.duration()).collect::<Vec<_>>(),
        [
            Some((Duration::from_millis(4), DurationSource::Timestamps)),
            None,
            Some((Duration::ZERO, DurationSource::Recorded)),
            Some((Duration::ZERO, DurationSource::Timestamps))
        ]
    );
}

#[test]
fn fixture_activities_keep_identity_evidence_and_independent_outcomes() {
    let s = import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let before = (
        s.projection(None),
        s.projection(Some(1)),
        s.content.clone(),
        s.raw_records.clone(),
    );
    let mut counts = [0; 6];
    assert_eq!(s.semantic().count(), 169);
    for (a, view) in s.execution().zip(s.semantic()) {
        assert_eq!(view.id, a.id);
        let index = match view.content {
            Content::Message(m) => {
                assert_eq!(m.body.content_id, a.details[0].content_id.as_deref());
                assert!(m.body.parts.is_some());
                0
            }
            Content::Model(m) => {
                assert!(m.inputs.is_empty());
                assert!(m.usage.unwrap().input.is_some());
                assert_eq!(view.status, Status::Unknown);
                1
            }
            Content::Tool(t) => {
                assert_eq!(t.name, Some(view.label));
                assert_eq!(t.calls.len(), 1);
                assert_eq!(t.results.len(), 1);
                2
            }
            Content::Shell(c) => {
                assert!(c.command.is_none() && c.output.is_none());
                if view.status == Status::Failed {
                    assert_eq!(c.exit_code, Some(1));
                    let Link::Parent { parent, .. } = &a.links[0] else {
                        panic!()
                    };
                    assert_eq!(s.semantic_activity(parent).unwrap().status, Status::Unknown);
                    counts[5] += 1;
                }
                3
            }
            Content::Files(f) => {
                assert!(f.changes.is_none());
                4
            }
            _ => panic!(),
        };
        counts[index] += 1;
    }
    assert_eq!(counts, [22, 42, 41, 58, 6, 2]);
    assert_eq!(
        before,
        (
            s.projection(None),
            s.projection(Some(1)),
            s.content,
            s.raw_records
        )
    );
}

#[test]
fn recorded_messages_and_generic_activities_across_fixtures() {
    for path in ["gev/direct/events.jsonl", "gev/need/events.jsonl"] {
        let s = import("gev", &Path::new("tests/fixtures").join(path)).unwrap();
        for view in s.semantic() {
            match view.content {
                Content::Model(m) => {
                    assert!(m.usage.is_none());
                    assert_eq!(m.inputs[0].role, Role::System);
                    assert_eq!(m.inputs[0].body.parts.as_ref().unwrap(), &[""]);
                    assert_eq!(m.inputs[1].role, Role::User);
                    assert_eq!(m.outputs[0].role, Role::Assistant);
                    assert_eq!(m.outputs[0].body.evidence, Evidence::Recorded);
                    assert_eq!(view.status, Status::Completed);
                    assert!(view.timing.first_token.is_some());
                }
                Content::Generic(Generic::Retrieval { query, result }) => {
                    assert_eq!(query, Some("NEED: lines 2-2"));
                    assert!(result.unwrap().parts.unwrap()[0].contains("fixture data"));
                    assert_eq!(view.timing.duration, Some(Duration::ZERO));
                }
                _ => panic!(),
            }
        }
    }
    let s = import("codex", Path::new("tests/fixtures/window.jsonl")).unwrap();
    let rows: Vec<_> = s.semantic().collect();
    assert!(matches!(
        rows[1].content,
        Content::Generic(Generic::Compaction {
            previous_window: Some("original"),
            window: Some("next")
        })
    ));
    assert!(matches!(
        rows[2].content,
        Content::Generic(Generic::Child {
            thread: Some("child")
        })
    ));
    assert_eq!(rows[3].status, Status::Incomplete);
    let orphan = rows.iter().find(|v| v.label == "Tool").unwrap();
    let Content::Tool(t) = &orphan.content else {
        panic!()
    };
    assert!(t.name.is_none() && t.calls.is_empty() && t.results.len() == 1);
    assert_eq!(orphan.status, Status::Incomplete);
    let s = import("gev", Path::new("tests/fixtures/broken.jsonl")).unwrap();
    assert_eq!(s.semantic().next().unwrap().status, Status::Incomplete);
    let Content::Model(m) = s.semantic().nth(1).unwrap().content else {
        panic!()
    };
    let u = m.usage.unwrap();
    assert_eq!(u.input, Some(4));
    assert!(u.total.is_none() && u.cached_input.is_none());
}

#[test]
fn messages_and_reasoning_preserve_parts_and_gaps() {
    let mut r = stream();
    push(
        &mut r,
        json!({"type":"session_meta","payload":{"base_instructions":{"text":"base"}}}),
    );
    for (role, phase, content) in [
        ("developer", None, json!("instructions")),
        (
            "user",
            None,
            json!([{"type":"input_text","text":"a"},{"type":"input_text","text":"b"}]),
        ),
        ("assistant", Some("commentary"), json!({"text":"note"})),
        (
            "assistant",
            Some("final_answer"),
            json!([{"type":"output_text","text":"answer"}]),
        ),
    ] {
        response(
            &mut r,
            json!({"type":"message","role":role,"phase":phase,"content":content,"response_id":"r"}),
        );
    }
    response(
        &mut r,
        json!({"type":"reasoning","response_id":"r","summary":[{"type":"summary_text","text":"visible"}]}),
    );
    response(
        &mut r,
        json!({"type":"reasoning","response_id":"r","summary":[],"encrypted_content":"opaque"}),
    );
    let s = r.finish();
    let messages: Vec<_> = s
        .semantic()
        .filter_map(|v| match v.content {
            Content::Message(m) => Some((m.role, m.body.parts.unwrap())),
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        [
            (Role::BaseInstructions, vec!["base"]),
            (Role::Developer, vec!["instructions"]),
            (Role::User, vec!["a", "b"]),
            (Role::Commentary, vec!["note"]),
            (Role::FinalAnswer, vec!["answer"])
        ]
    );
    let model = s
        .semantic()
        .find(|v| matches!(v.content, Content::Model(_)))
        .unwrap();
    assert!(!serde_json::to_string(&model).unwrap().contains("opaque"));
    let Content::Model(m) = model.content else {
        panic!()
    };
    assert_eq!(m.reasoning[0].parts.as_ref().unwrap(), &["visible"]);
    assert!(m.reasoning[1].parts.is_none());
    assert_eq!(m.outputs[0].role, Role::Commentary);
    assert_eq!(m.outputs[1].role, Role::FinalAnswer);
}

#[test]
fn incremental_results_and_revised_usage_reproject_by_id() {
    let mut r = stream();
    response(
        &mut r,
        json!({"type":"custom_tool_call","name":"exec","input":"run()","status":"completed","response_id":"r","call_id":"c"}),
    );
    let tool_id = r.snapshot().activities[0].id.clone();
    let round_id = r.snapshot().activities[1].id.clone();
    let view = r.snapshot().semantic_activity(&tool_id).unwrap();
    assert_eq!(view.status, Status::Unknown);
    let Content::Tool(t) = view.content else {
        panic!()
    };
    assert!(t.results.is_empty());
    assert_eq!(t.calls[0].script(), Some("run()"));
    let Content::Model(m) = r.snapshot().semantic_activity(&round_id).unwrap().content else {
        panic!()
    };
    assert!(m.usage.is_none());
    for input in [1, 9] {
        push(
            &mut r,
            json!({"type":"token_usage_record","payload":{"response_id":"r","usage":{"prompt_tokens":input,"completion_tokens":2,"cached_tokens":0,"reasoning_tokens":1}}}),
        );
        let view = r.snapshot().semantic_activity(&round_id).unwrap();
        assert_eq!(view.status, Status::Unknown);
        let Content::Model(m) = view.content else {
            panic!()
        };
        let u = m.usage.unwrap();
        assert_eq!(
            (u.input, u.output, u.cached_input, u.reasoning),
            (Some(input), Some(2), Some(0), Some(1))
        );
        assert!(u.total.is_none());
    }
    response(
        &mut r,
        json!({"type":"custom_tool_call_output","call_id":"c","output":[
            {"type":"input_text","text":"Script completed\nWall time 1.5 seconds\nOutput:\n"},
            {"type":"input_text","text":"note"},
            {"type":"input_text","text":r#"{"output":"running","session_id":7,"wall_time_seconds":0.02,"chunk_id":"a","original_token_count":2}"#},
            {"type":"input_text","text":r#"{"output":"failed\n","exit_code":1,"chunk_id":"x","wall_time_seconds":1.2,"original_token_count":14}"#}
        ]}),
    );
    let after = r.snapshot().semantic_activity(&tool_id).unwrap();
    assert_eq!(after.status, Status::Unknown);
    let Content::Tool(t) = after.content else {
        panic!()
    };
    assert_eq!(t.calls[0].status, Some("completed"));
    let wrapper = t.results[0].wrapper.as_ref().unwrap();
    assert_eq!(wrapper.evidence, Evidence::Inferred);
    assert_eq!(wrapper.status, Status::Completed);
    assert_eq!(wrapper.duration, Duration::from_millis(1500));
    assert!(wrapper.text.ends_with("Output:\n"));
    let [Part::Text(note), Part::Command(first), Part::Command(last)] =
        t.results[0].parts.as_deref().unwrap()
    else {
        panic!()
    };
    assert_eq!(note, "note");
    assert_eq!(first.duration(), Some(Duration::from_millis(20)));
    assert_eq!((first.session_id, first.exit_code), (Some(7), None));
    assert_eq!(last.exit_code, Some(1));
    assert_eq!(last.evidence, Evidence::Inferred);
    assert_eq!(last.duration(), Some(Duration::from_millis(1200)));
    assert_eq!(last.original_token_count, Some(14));
    assert_eq!(last.output, "failed\n");
    let s = r.finish();
    assert_eq!(
        s.semantic_activity(&tool_id).unwrap().status,
        Status::Unknown
    );
    assert_eq!(s.semantic_activity(&round_id).unwrap().id, round_id);
}

#[test]
fn late_call_and_partial_result_keep_their_original_id() {
    let mut r = stream();
    response(
        &mut r,
        json!({"type":"function_call_output","call_id":"x","partial":true,
        "output":{"text":"a","extra":42}}),
    );
    let id = r.snapshot().activities[0].id.clone();
    response(
        &mut r,
        json!({"type":"function_call","name":"late","call_id":"x","status":"completed",
        "arguments":{"command":["ls","a b"]}}),
    );
    let s = r.finish();
    let v = s.semantic_activity(&id).unwrap();
    assert_eq!(v.label, "late");
    assert_eq!(v.status, Status::Incomplete);
    let Content::Tool(t) = v.content else {
        panic!()
    };
    assert_eq!(t.calls[0].command(), Some(Command::Argv(vec!["ls", "a b"])));
    let [Part::Other(data)] = t.results[0].parts.as_deref().unwrap() else {
        panic!()
    };
    assert!(data.field("extra").is_some());
    assert!(s.semantic_activity("missing").is_none());
}

#[test]
fn recorded_boundaries_are_independent_of_outcome_and_final_coverage() {
    let mut r = stream();
    push(
        &mut r,
        json!({"type":"token_usage_record","payload":{"response_id":"empty","usage":{}}}),
    );
    let id = r.snapshot().activities[0].id.clone();
    let open = r.snapshot().semantic_activity(&id).unwrap();
    assert!(matches!(open.content, Content::Model(m) if m.response_recorded && !m.missing_outputs));
    push(
        &mut r,
        json!({"type":"token_usage_record","payload":{"response_id":"error","outcome":"failed","usage":{}}}),
    );
    let s = r.finish();
    for (view, status) in s.semantic().zip([Status::Unknown, Status::Failed]) {
        assert_eq!(view.status, status);
        assert!(
            matches!(view.content,Content::Model(m) if m.response_recorded && m.missing_outputs)
        );
        assert_eq!(view.timing.started_at_ms, None);
        assert_eq!(view.timing.duration, None);
    }
    let mut r = stream();
    response(
        &mut r,
        json!({"type":"message","role":"assistant","status":"completed","content":"ok"}),
    );
    let s = r.finish();
    let view = s.semantic().nth(1).unwrap();
    assert_eq!(view.status, Status::Incomplete);
    assert!(matches!(view.content,Content::Model(m) if !m.response_recorded && !m.missing_outputs));
}

#[test]
fn command_shaped_json_requires_correlated_exec_provenance() {
    let chunk = json!({"chunk_id":"x","output":"literal","exit_code":1,"original_token_count":3,"wall_time_seconds":0.2});
    let mut r = stream();
    for (id, name) in [("a", "search"), ("b", "exec")] {
        response(
            &mut r,
            json!({"type":"custom_tool_call","name":name,"call_id":id}),
        );
    }
    for id in ["a", "missing", "b"] {
        response(
            &mut r,
            json!({"type":"custom_tool_call_output","call_id":id,"output":[
                {"type":"input_text","text":chunk.to_string()},
                {"type":"input_text","text":"{\"exit_code\":1,\"output\":\"literal\"}"},
                {"output":"literal","chunk_id":"maybe","extra":true}
            ]}),
        );
    }
    let s = r.finish();
    for v in s.semantic() {
        let Content::Tool(t) = v.content else {
            continue;
        };
        let parts = t.results[0].parts.as_ref().unwrap();
        assert_eq!(matches!(parts[0], Part::Command(_)), t.name == Some("exec"));
        assert!(matches!(parts[1], Part::Other(_)));
        assert!(matches!(&parts[2],Part::Other(data) if data.field("extra").is_some()));
    }
}

#[test]
fn late_exec_call_qualifies_its_result_without_overwriting_the_outcome() {
    let mut r = stream();
    let chunk = json!({"chunk_id":"x","output":"literal","exit_code":0,"original_token_count":3,"wall_time_seconds":0.2});
    response(
        &mut r,
        json!({"type":"custom_tool_call_output","call_id":"x","status":"failed","output":[
            {"type":"input_text","text":"Script failed\nWall time 0.5 seconds\nOutput:\n"},
            {"type":"input_text","text":chunk.to_string()}
        ]}),
    );
    let id = r.snapshot().activities[0].id.clone();
    let Content::Tool(t) = r.snapshot().semantic_activity(&id).unwrap().content else {
        panic!()
    };
    assert!(t.results[0].wrapper.is_none());
    assert!(matches!(
        t.results[0].parts.as_deref(),
        Some([Part::Text(_), Part::Other(_)])
    ));
    response(
        &mut r,
        json!({"type":"custom_tool_call","call_id":"x","status":"completed","name":"exec"}),
    );
    let s = r.finish();
    let v = s.semantic_activity(&id).unwrap();
    assert_eq!(v.status, Status::Failed);
    assert_eq!(
        v.duration(),
        Some((Duration::from_millis(500), DurationSource::InferredWrapper))
    );
    let Content::Tool(t) = v.content else {
        panic!()
    };
    assert_eq!(t.results[0].line, 1);
    assert_eq!(t.calls[0].status, Some("completed"));
    assert_eq!(
        t.results[0].wrapper.as_ref().unwrap().status,
        Status::Failed
    );
    assert!(
        matches!(t.results[0].parts.as_deref(),Some([Part::Command(c)]) if c.exit_code==Some(0))
    );
}

#[test]
fn arbitrary_tool_inputs_have_one_contract() {
    let mut r = stream();
    let args = json!({"cmd":"a\nb","workdir":"root","file_path":"x","other":[1,true,null]});
    for (i, v) in [
        args.clone(),
        json!(args.to_string()),
        json!("malformed {"),
        Value::Null,
    ]
    .into_iter()
    .enumerate()
    {
        response(
            &mut r,
            json!({"type":"function_call","call_id":i,"name":"unknown","arguments":v}),
        );
    }
    let s = r.finish();
    let tools: Vec<_> = s
        .semantic()
        .filter_map(|v| match v.content {
            Content::Tool(t) => Some(t),
            _ => None,
        })
        .collect();
    for t in &tools[..2] {
        let c = &t.calls[0];
        assert_eq!(c.command(), Some(Command::Line("a\nb")));
        assert_eq!(c.path(), Some("x"));
        assert_eq!(c.cwd(), Some("root"));
        assert_eq!(serde_json::to_value(&c.arguments).unwrap(), args);
    }
    assert_eq!(
        tools[2].calls[0].arguments.as_ref().unwrap().text(),
        Some("malformed {")
    );
    assert!(tools[3].calls[0].arguments.is_none());
}

#[test]
fn shell_and_file_variants_keep_native_boundaries() {
    let mut r = stream();
    completed(
        &mut r,
        json!({"type":"CommandExecution","id":"a","command":["pwsh.exe","-NoProfile","-Command","a\nb"],
        "parsed_cmd":[{"path":"x"},{"path":"y"}],"cwd":"dir","duration":{"secs":1,"nanos":700},"exit_code":3,"status":"completed",
        "aggregated_output":[{"type":"text","text":"hello"},{"output":"more","exit_code":0}]}),
    );
    completed(
        &mut r,
        json!({"type":"CommandExecution","id":"b","command":"ls","duration_ms":0,"status":"cancelled","exit_code":1,"aggregated_output":""}),
    );
    completed(
        &mut r,
        json!({"type":"CommandExecution","id":"c","command":["git","-c","x"],"duration":{"secs":1,"nanos":1000000000},"aggregated_output":r#"{"exit_code":1,"output":"literal"}"#}),
    );
    completed(
        &mut r,
        json!({"type":"FileChange","id":"d","changes":{"a":{"type":"add","content":"new"},"b":{"type":"update","unified_diff":"+new","move_path":"c"}}}),
    );
    completed(
        &mut r,
        json!({"type":"FileChange","id":"e","changes":{"x":{"type":"delete","diff":"-old"}},"stdout":"","stderr":"error","status":"failed"}),
    );
    let s = r.finish();
    let v: Vec<_> = s.semantic().collect();
    assert_eq!(v[0].status, Status::Failed);
    assert_eq!(v[0].timing.duration, Some(Duration::new(1, 700)));
    let Content::Shell(c) = &v[0].content else {
        panic!()
    };
    assert_eq!(
        (c.shell, c.script, c.cwd),
        (Some("pwsh.exe"), Some("a\nb"), Some("dir"))
    );
    assert_eq!(c.paths, ["x", "y"]);
    assert!(matches!(
        c.output.as_deref(),
        Some([Part::Text(_), Part::Other(_)])
    ));
    assert_eq!(v[1].status, Status::Cancelled);
    assert_eq!(v[1].timing.duration, Some(Duration::ZERO));
    let Content::Shell(c) = &v[1].content else {
        panic!()
    };
    assert!(matches!(c.command, Some(Command::Line("ls"))));
    assert!(matches!(c.output.as_deref(), Some([Part::Text(t)]) if t.is_empty()));
    let Content::Shell(c) = &v[2].content else {
        panic!()
    };
    assert!(c.script.is_none() && v[2].timing.duration.is_none());
    assert_eq!(v[2].status, Status::Unknown);
    assert!(matches!(c.output.as_deref(),Some([Part::Text(t)]) if t.contains("literal")));
    let Content::Files(f) = &v[3].content else {
        panic!()
    };
    let changes = f.changes.as_ref().unwrap();
    assert_eq!(changes[0].operation, Some(Operation::Add));
    assert_eq!(changes[0].content, Some("new"));
    assert_eq!(
        (changes[1].path, changes[1].destination, changes[1].diff),
        ("b", Some("c"), Some("+new"))
    );
    let Content::Files(f) = &v[4].content else {
        panic!()
    };
    assert_eq!(f.changes.as_ref().unwrap()[0].diff, Some("-old"));
    assert_eq!(f.stderr, Some("error"));
    assert_eq!(v[4].status, Status::Failed);
}
