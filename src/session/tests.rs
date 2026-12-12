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
    assert_eq!(s.activities.len(), 147);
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
    assert!(matches!(&s.activities[0].links[0],Link::ReplacesWindow(w) if w=="original"));
    assert!(matches!(&s.activities[1].links[0],Link::UnresolvedThread(t) if t=="child"));
    let r = s.context(1).unwrap();
    assert_eq!(r.window.as_deref(), Some("next"));
    assert_eq!(r.inputs.len(), 1);
    assert_eq!(
        s.content[r.inputs[0].content_id.as_ref().unwrap()],
        "summary"
    );
    assert_eq!(r.usage.as_ref().unwrap()["input_tokens"], 4);
    assert_eq!(s.activities[2].gaps, ["missing result"]);
    assert_eq!(s.activities[4].gaps, ["missing call"]);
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
