use super::*;
use serde_json::json;
use std::path::Path;

fn load(adapter: &str, file: &str) -> Session {
    import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
}

fn all_occurrences(session: &Session) -> Vec<&Occurrence> {
    let mut rows = Vec::new();
    for activity in &session.activities {
        rows.extend(activity.details.iter());
        if let Some(round) = &activity.round {
            rows.extend(round.inputs.iter());
            rows.extend(round.outputs.iter());
        }
    }
    rows
}

fn occurrences_bytes(session: &Session) -> Vec<u8> {
    let mut out = Vec::new();
    for occurrence in all_occurrences(session) {
        let bytes = serde_json::to_vec(occurrence).unwrap();
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out
}

#[derive(PartialEq, Eq, Debug)]
struct SnapshotState {
    session: Vec<u8>,
    content: Vec<u8>,
    raw_records: Vec<u8>,
    occurrences: Vec<u8>,
    projection: Vec<u8>,
    projection_round: Option<Vec<u8>>,
    evidence: String,
    transcript: String,
}

fn snapshot_state(session: &Session) -> SnapshotState {
    let rounds = session.access().rounds().count();
    SnapshotState {
        session: serde_json::to_vec(session).unwrap(),
        content: serde_json::to_vec(&session.content).unwrap(),
        raw_records: serde_json::to_vec(&session.raw_records).unwrap(),
        occurrences: occurrences_bytes(session),
        projection: serde_json::to_vec(&session.projection(None)).unwrap(),
        projection_round: rounds
            .checked_sub(1)
            .map(|_| serde_json::to_vec(&session.projection(Some(rounds))).unwrap()),
        evidence: session.markdown().execution(),
        transcript: session.markdown().transcript(),
    }
}

fn assert_shared_str_fields(source: &Occurrence, copy: &Occurrence) {
    assert!(source.role.ptr_eq(&copy.role));
    match (&source.content_id, &copy.content_id) {
        (Some(a), Some(b)) => assert!(a.ptr_eq(b)),
        (None, None) => {}
        other => panic!("content_id mismatch: {other:?}"),
    }
    match (&source.phase, &copy.phase) {
        (Some(a), Some(b)) => assert!(a.ptr_eq(b)),
        (None, None) => {}
        other => panic!("phase mismatch: {other:?}"),
    }
    match (&source.status, &copy.status) {
        (Some(a), Some(b)) => assert!(a.ptr_eq(b)),
        (None, None) => {}
        other => panic!("status mismatch: {other:?}"),
    }
    match (&source.reference, &copy.reference) {
        (Some(a), Some(b)) => assert!(a.ptr_eq(b)),
        (None, None) => {}
        other => panic!("reference mismatch: {other:?}"),
    }
}

#[test]
fn shared_str_preserves_descriptor_semantics_and_optional_distinctions() {
    let samples = ["", "user", "字é🙂", "tool_output", "assistant"];
    let mut shared = samples
        .iter()
        .map(|value| SharedStr::from(*value))
        .collect::<Vec<_>>();
    let mut strings = samples
        .iter()
        .map(|value| (*value).to_owned())
        .collect::<Vec<_>>();
    for (value, expected) in shared.iter().zip(&strings) {
        assert_eq!(value.as_str(), expected.as_str());
        assert_eq!(value, expected);
        assert_eq!(format!("{value:?}"), format!("{expected:?}"));
        assert_eq!(format!("{value}"), expected.as_str());
        assert_eq!(
            serde_json::to_string(value).unwrap(),
            serde_json::to_string(expected).unwrap()
        );
        use std::hash::{Hash, Hasher};
        let mut a = std::collections::hash_map::DefaultHasher::new();
        let mut b = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut a);
        expected.hash(&mut b);
        assert_eq!(a.finish(), b.finish());
    }
    shared.sort();
    strings.sort();
    assert_eq!(
        shared.iter().map(SharedStr::as_str).collect::<Vec<_>>(),
        strings.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_ne!(None::<SharedStr>, Some(SharedStr::from("")));

    // Copying shares the immutable allocation; independently constructed
    // strings (including duplicates) are not globally interned.
    let user = SharedStr::from("user");
    let copy = user.clone();
    assert!(user.ptr_eq(&copy));
    let another = SharedStr::from("user");
    assert!(!user.ptr_eq(&another));
    assert_eq!(user, another);
}

#[test]
fn snapshot_clone_shares_payloads_strings_and_stays_independent() {
    let mut session = load("codex", "codex.jsonl");
    let snapshot = session.clone();

    assert_eq!(session.content.len(), snapshot.content.len());
    for (id, value) in &session.content {
        let copied = snapshot.content.get(id).unwrap();
        assert!(
            std::sync::Arc::ptr_eq(value, copied),
            "content payload {id} was not shared"
        );
    }
    assert_eq!(session.raw_records.len(), snapshot.raw_records.len());
    for (line, value) in &session.raw_records {
        let copied = snapshot.raw_records.get(line).unwrap();
        assert!(
            std::sync::Arc::ptr_eq(value, copied),
            "raw record {line} was not shared"
        );
    }
    let original_occurrences = all_occurrences(&session);
    let copied_occurrences = all_occurrences(&snapshot);
    assert_eq!(original_occurrences.len(), copied_occurrences.len());
    for (source, copy) in original_occurrences.iter().zip(&copied_occurrences) {
        assert_eq!(source.line, copy.line);
        assert_eq!(source.evidence, copy.evidence);
        assert_shared_str_fields(source, copy);
    }

    // Retained occurrence copies reuse the source descriptor allocations.
    let source = original_occurrences[0];
    let copy = source.clone();
    assert_shared_str_fields(source, &copy);
    assert_eq!(source.line, copy.line);

    // Mutating an original payload through copy-on-write cannot be observed by
    // the published clone.
    let (content_id, content_before) = session
        .content
        .iter()
        .next()
        .map(|(id, value)| (id.clone(), value.as_ref().clone()))
        .expect("content");
    let snapshot_content = snapshot.content.get(&content_id).unwrap();
    *std::sync::Arc::make_mut(session.content.get_mut(&content_id).unwrap()) =
        json!({"mutated": true});
    assert_eq!(
        snapshot.content_value(&content_id),
        Some(&content_before),
        "snapshot observed a later content mutation"
    );
    assert!(std::sync::Arc::ptr_eq(
        snapshot_content,
        snapshot.content.get(&content_id).unwrap()
    ));
    assert!(!std::sync::Arc::ptr_eq(
        session.content.get(&content_id).unwrap(),
        snapshot.content.get(&content_id).unwrap()
    ));

    let (line, raw_before) = session
        .raw_records
        .iter()
        .next()
        .map(|(line, value)| (*line, value.as_ref().clone()))
        .expect("raw record");
    let snapshot_raw = snapshot.raw_records.get(&line).unwrap();
    *std::sync::Arc::make_mut(session.raw_records.get_mut(&line).unwrap()) =
        json!({"mutated": true});
    assert_eq!(snapshot.raw_record_value(line), Some(&raw_before));
    assert!(std::sync::Arc::ptr_eq(
        snapshot_raw,
        snapshot.raw_records.get(&line).unwrap()
    ));
    assert!(!std::sync::Arc::ptr_eq(
        session.raw_records.get(&line).unwrap(),
        snapshot.raw_records.get(&line).unwrap()
    ));

    // Replacing a raw record also leaves the retained snapshot untouched.
    let replacement = json!({"replacement": true});
    session
        .raw_records
        .insert(line, std::sync::Arc::new(replacement));
    assert_eq!(snapshot.raw_record_value(line), Some(&raw_before));

    // Changing an occurrence descriptor in the original does not change the
    // retained snapshot occurrence or its shared strings.
    let index = snapshot
        .activities
        .iter()
        .position(|activity| !activity.details.is_empty())
        .expect("activity with detail");
    let old_reference = snapshot.activities[index].details[0].reference.clone();
    session.activities[index].details[0].role = SharedStr::from("changed-role");
    session.activities[index].details[0].reference = Some(SharedStr::from("changed-reference"));
    assert_ne!(
        snapshot.activities[index].details[0].role.as_str(),
        "changed-role"
    );
    assert_eq!(
        snapshot.activities[index].details[0].reference,
        old_reference
    );
}

fn user(seq: u64, text: &str) -> Value {
    json!({
        "type": "response_item",
        "metadata": {"history_sequence": seq},
        "payload": {"type": "message", "role": "user", "content": text}
    })
}

fn assistant(seq: u64, sampled: u64, response: &str, text: &str) -> Value {
    json!({
        "type": "response_item",
        "metadata": {"history_sequence": seq, "sampled_through_sequence": sampled},
        "payload": {
            "type": "message", "role": "assistant", "phase": "final_answer",
            "response_id": response, "content": text
        }
    })
}

fn usage(response: &str, input: u64, output: u64) -> Value {
    json!({
        "type": "token_usage_record",
        "payload": {
            "response_id": response,
            "usage": {
                "input_tokens": input,
                "cached_input_tokens": 0,
                "cache_write_input_tokens": 0,
                "output_tokens": output,
                "reasoning_output_tokens": 0,
                "total_tokens": input + output
            }
        }
    })
}

fn custom_call_row(offset: u64, call_id: &str, input: &str) -> Value {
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
    })
}

fn custom_output_row(offset: u64, call_id: &str, output: Value) -> Value {
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "response_item",
        "payload": {
            "type": "custom_tool_call_output",
            "turn_id": "t1",
            "call_id": call_id,
            "output": output
        }
    })
}

fn exec_output(parts: Vec<Value>) -> Value {
    let mut output = vec![json!({
        "type": "input_text",
        "text": "Script completed\nWall time 0.5 seconds\nOutput:\n"
    })];
    output.extend(parts);
    Value::Array(output)
}

#[allow(clippy::too_many_arguments)]
fn owned_command_row(
    offset: u64,
    id: &str,
    script: &str,
    parent_call_id: &str,
    started: u64,
    completed: u64,
) -> Value {
    const T0: u64 = 1_767_225_600_000;
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "event_msg",
        "payload": {
            "type": "item_completed",
            "turn_id": "t1",
            "started_at_ms": T0 + started,
            "completed_at_ms": T0 + completed,
            "item": {
                "type": "CommandExecution",
                "id": id,
                "command": ["pwsh", "-Command", script],
                "cwd": "C:/repo",
                "source": "unified_exec",
                "status": "completed",
                "exit_code": 0,
                "aggregated_output": "done",
                "durationMs": completed.saturating_sub(started),
                "parent_call_id": parent_call_id
            }
        }
    })
}

fn push_rows(reader: &mut Ingestor, rows: &[Value]) {
    for row in rows {
        reader.push(format!("{row}\n").as_bytes());
    }
}

#[test]
fn retained_snapshot_is_isolated_across_incremental_ingestion_and_finish() {
    let dir = crate::temp::TestDir::new("shared-snapshot-isolation");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();

    // Ordinary appends with Unicode and a duplicate payload. Retain this
    // published snapshot before late evidence, reconciliation, compaction and
    // finalization arrive.
    let base_rows = vec![
        user(1, "shared 字"),
        assistant(2, 1, "r1", "shared 字"),
        custom_call_row(3, "call-late", "await eval(load('missing'))('late');"),
        custom_output_row(
            4,
            "call-late",
            exec_output(vec![json!({"type":"input_text","text":"43545"})]),
        ),
        usage("r1", 10, 2),
    ];
    push_rows(&mut reader, &base_rows);
    let content_before = reader.snapshot().content.clone();
    let duplicate_id = {
        let rows = all_occurrences(reader.snapshot());
        let first = rows
            .iter()
            .find(|o| o.content_id.is_some())
            .unwrap()
            .content_id
            .as_deref()
            .unwrap()
            .to_owned();
        assert!(rows
            .iter()
            .any(|o| { o.content_id.as_deref() == Some(first.as_str()) && o.role != "user" }));
        first
    };
    let shared_before = reader
        .snapshot()
        .content
        .get(&duplicate_id)
        .unwrap()
        .clone();
    let before_late = reader.snapshot().clone();
    let before_late_state = snapshot_state(&before_late);

    // Late evidence and command reconciliation.
    let late_row = owned_command_row(5, "native-late", "late", "call-late", 2050, 2150);
    push_rows(&mut reader, &[late_row]);
    let execution_id = reader
        .snapshot()
        .access()
        .executions()
        .next()
        .unwrap()
        .id()
        .to_owned();
    assert!(
        !reader
            .snapshot()
            .semantic_projection()
            .recovered_provenance
            .get(&execution_id)
            .is_none_or(Vec::is_empty),
        "late evidence should reconcile into provenance"
    );
    assert_eq!(before_late_state, snapshot_state(&before_late));
    assert_eq!(
        before_late_state.content,
        serde_json::to_vec(&before_late.content).unwrap()
    );

    // Duplicate content does not replace the existing immutable payload.
    let duplicate_rows = vec![
        user(6, "shared 字"),
        user(7, ""),
        user(8, "字é🙂"),
        json!({
            "type": "response_item",
            "metadata": {"history_sequence": 9},
            "payload": {"type": "message", "role": "user", "content": null}
        }),
    ];
    push_rows(&mut reader, &duplicate_rows);
    assert!(std::sync::Arc::ptr_eq(
        &shared_before,
        reader.snapshot().content.get(&duplicate_id).unwrap()
    ));
    assert!(reader
        .snapshot()
        .content
        .values()
        .any(|value| value.as_str() == Some("")));
    assert!(reader
        .snapshot()
        .content
        .values()
        .any(|value| value.as_str() == Some("字é🙂")));
    assert!(all_occurrences(reader.snapshot())
        .iter()
        .any(|o| o.content_id.is_none()));
    for (id, value) in &content_before {
        assert!(std::sync::Arc::ptr_eq(
            value,
            reader.snapshot().content.get(id).unwrap()
        ));
    }
    assert_eq!(before_late_state, snapshot_state(&before_late));

    let before_compaction = reader.snapshot().clone();
    let before_compaction_state = snapshot_state(&before_compaction);

    // Compaction replaces history and updates model-round window fields.
    let compacted = json!({
        "timestamp": "2026-01-01T00:00:10.000Z",
        "type": "compacted",
        "payload": {
            "previous_window_id": "original",
            "window_id": "next",
            "replacement_history": [
                {"type": "message", "role": "developer", "content": "Summary of earlier work"},
                {"type": "message", "role": "user", "content": ""}
            ],
            "replacement_history_metadata": [
                {"history_sequence": 10},
                {"history_sequence": 11}
            ]
        }
    });
    push_rows(&mut reader, &[compacted]);
    assert_eq!(before_compaction_state, snapshot_state(&before_compaction));
    assert_eq!(before_late_state, snapshot_state(&before_late));

    let after_compaction = reader.snapshot().clone();
    let after_compaction_state = snapshot_state(&after_compaction);
    let finished = reader.finish();
    assert_eq!(before_late_state, snapshot_state(&before_late));
    assert_eq!(before_compaction_state, snapshot_state(&before_compaction));
    assert_eq!(after_compaction_state, snapshot_state(&after_compaction));

    // Finalization retains the late command and replacement window evidence.
    assert!(!finished
        .semantic_projection()
        .recovered_provenance
        .get(&execution_id)
        .is_none_or(Vec::is_empty));
    assert!(finished
        .activities
        .iter()
        .filter_map(|activity| activity.round.as_ref())
        .any(|round| round.window.as_deref() == Some("original")));
    assert!(all_occurrences(&finished)
        .iter()
        .any(|o| o.content_id.is_some() && o.reference.is_none()));
    assert!(all_occurrences(&finished)
        .iter()
        .any(|o| o.content_id.is_none()));
    assert!(finished
        .content_value(
            &finished
                .content
                .iter()
                .find_map(|(id, value)| {
                    (value.as_str() == Some("Summary of earlier work")).then(|| id.clone())
                })
                .expect("replacement summary content")
        )
        .is_some());
}

#[test]
fn codex_retained_history_reuses_occurrence_string_allocations() {
    let dir = crate::temp::TestDir::new("shared-history-reuse");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();
    let rows = vec![
        user(1, "retained 字"),
        assistant(2, 1, "r1", "first answer"),
        usage("r1", 10, 2),
        user(3, "next"),
        assistant(4, 3, "r2", "second answer"),
        usage("r2", 10, 2),
    ];
    push_rows(&mut reader, &rows);
    let session = reader.finish();
    let original = session
        .activities
        .iter()
        .find(|activity| activity.kind == Kind::User && !activity.details.is_empty())
        .map(|activity| &activity.details[0])
        .expect("original user occurrence");
    let retained = session
        .activities
        .iter()
        .filter_map(|activity| activity.round.as_ref())
        .flat_map(|round| round.inputs.iter())
        .find(|occurrence| {
            occurrence.line == original.line
                && occurrence.content_id.as_ref() == original.content_id.as_ref()
        })
        .expect("retained occurrence copy");
    assert_shared_str_fields(original, retained);

    // The assistant final-answer occurrence also carries phase and reference
    // distinctions, and its retained copy reuses those allocations too.
    let assistant = session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Assistant && !activity.details.is_empty())
        .map(|activity| &activity.details[0])
        .find(|occurrence| occurrence.phase.is_some())
        .expect("assistant occurrence with phase");
    let retained_assistant = session
        .activities
        .iter()
        .filter_map(|activity| activity.round.as_ref())
        .flat_map(|round| round.inputs.iter())
        .find(|occurrence| {
            occurrence.line == assistant.line
                && occurrence.content_id.as_ref() == assistant.content_id.as_ref()
        });
    if let Some(copy) = retained_assistant {
        assert_shared_str_fields(assistant, copy);
    }

    // Independently ingested occurrences with the same role text do not share
    // a global allocation; sharing comes from copying existing occurrences.
    let user_roles: Vec<_> = session
        .activities
        .iter()
        .flat_map(|activity| activity.details.iter())
        .filter(|occurrence| occurrence.role == "user")
        .collect();
    assert!(user_roles.len() >= 2);
    assert!(!user_roles[0].role.ptr_eq(&user_roles[1].role));
}
