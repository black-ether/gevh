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
    let changed = std::sync::Arc::make_mut(&mut session.activities[index]);
    changed.details[0].role = SharedStr::from("changed-role");
    changed.details[0].reference = Some(SharedStr::from("changed-reference"));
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

fn observation(line: usize, event: &str) -> Observation {
    Observation {
        line,
        ordinal: None,
        event: event.into(),
        observed_at: None,
        duration_ms: None,
        native: Default::default(),
    }
}

fn activity_row(offset: u64, id: &str, script: &str) -> Value {
    const T0: u64 = 1_767_225_600_000;
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "event_msg",
        "payload": {
            "type": "item_completed",
            "turn_id": "t1",
            "started_at_ms": T0 + 2_000 + offset,
            "completed_at_ms": T0 + 2_100 + offset,
            "item": {
                "type": "CommandExecution",
                "id": id,
                "command": ["pwsh", "-Command", script],
                "cwd": "C:/repo",
                "source": "unified_exec",
                "status": "completed",
                "exit_code": 0,
                "aggregated_output": "done",
                "durationMs": 100
            }
        }
    })
}

#[test]
fn activity_clone_shares_and_genuine_mutation_detaches_only_affected() {
    let mut session = load("codex", "codex.jsonl");
    let snapshot = session.clone();
    assert_eq!(session.activities.len(), snapshot.activities.len());
    for (original, copy) in session.activities.iter().zip(&snapshot.activities) {
        assert!(std::sync::Arc::ptr_eq(original, copy));
    }
    let before_state = snapshot_state(&snapshot);
    let first = 0usize;
    let second = 1usize;
    let old_first = session.activities[first].clone();
    let second_ptr = std::sync::Arc::as_ptr(&session.activities[second]);

    // Genuine mutation through copy-on-write detaches only the affected activity.
    session.activity_mut(first).gaps.push("changed".into());
    assert!(!std::sync::Arc::ptr_eq(
        &session.activities[first],
        &snapshot.activities[first]
    ));
    assert_eq!(
        std::sync::Arc::as_ptr(&session.activities[second]),
        second_ptr
    );
    assert_eq!(before_state, snapshot_state(&snapshot));
    assert!(snapshot.activities[first].gaps.is_empty());

    // Appending a new activity does not copy any existing activity payload.
    let existing_ptrs: Vec<_> = session
        .activities
        .iter()
        .map(std::sync::Arc::as_ptr)
        .collect();
    let len = session.activities.len();
    let _ = session.activity(
        Kind::User,
        None,
        "appended-activity".into(),
        observation(999_999, "message"),
    );
    assert_eq!(session.activities.len(), len + 1);
    for (index, pointer) in existing_ptrs.iter().enumerate() {
        assert_eq!(std::sync::Arc::as_ptr(&session.activities[index]), *pointer);
    }

    // Dropping retained snapshots releases the old allocation; no hidden cycle
    // or extra owner remains.
    assert_eq!(std::sync::Arc::strong_count(&old_first), 2);
    drop(snapshot);
    assert_eq!(std::sync::Arc::strong_count(&old_first), 1);
    drop(old_first);
}

#[test]
fn cloned_revision_projection_resolves_against_its_own_activities() {
    let mut session = load("codex", "codex.jsonl");
    let index = session
        .activities
        .iter()
        .position(|activity| !activity.details.is_empty())
        .expect("activity with detail");
    let id = session.activities[index].id.clone();
    let original_role = session.activities[index].details[0].role.clone();
    let snapshot = session.clone();
    let before_state = snapshot_state(&snapshot);
    let snapshot_activity = snapshot.access().activity(&id).unwrap();
    assert_eq!(snapshot_activity.details()[0].role, original_role);

    session.activity_mut(index).details[0].role = SharedStr::from("mutated-role");
    assert_eq!(before_state, snapshot_state(&snapshot));
    assert_eq!(
        snapshot.access().activity(&id).unwrap().details()[0]
            .role
            .as_str(),
        original_role.as_str()
    );
    assert_eq!(
        session.access().activity(&id).unwrap().details()[0]
            .role
            .as_str(),
        "mutated-role"
    );
}

#[test]
fn no_op_reconciliation_and_finalization_preserve_activity_allocations() {
    // Duplicate message identifiers make MessageMatch ambiguous without
    // clearing an absent completion; the historical activity stays shared.
    let dir = crate::temp::TestDir::new("activity-noop-message");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();
    let first_message = json!({
        "type": "response_item",
        "metadata": {"history_sequence": 1},
        "payload": {
            "type": "message", "role": "assistant", "phase": "commentary",
            "content": "first", "id": "duplicate-message"
        }
    });
    push_rows(&mut reader, &[first_message]);
    let before_message = reader.snapshot().clone();
    let before_state = snapshot_state(&before_message);
    let message_index = before_message
        .activities
        .iter()
        .position(|activity| activity.kind == Kind::Assistant)
        .expect("assistant message activity");
    let second_message = json!({
        "type": "response_item",
        "metadata": {"history_sequence": 2},
        "payload": {
            "type": "message", "role": "assistant", "phase": "commentary",
            "content": "second", "id": "duplicate-message"
        }
    });
    push_rows(&mut reader, &[second_message]);
    assert!(std::sync::Arc::ptr_eq(
        &reader.snapshot().activities[message_index],
        &before_message.activities[message_index]
    ));
    assert_eq!(before_state, snapshot_state(&before_message));

    // Late reconciliation over a command with no matching parent is a no-op;
    // this holds for both the indexed and exhaustive reconciliation loops.
    for eager in [false, true] {
        let dir = crate::temp::TestDir::new("activity-noop-reconcile");
        let path = dir.join("recording.jsonl");
        std::fs::write(&path, "").unwrap();
        let mut reader = Ingestor::new("codex", &path).unwrap();
        reader.set_eager_reconciliation(eager);
        let rows = [
            custom_call_row(
                1,
                "call-unrelated",
                "await eval(load('missing'))('unrelated');",
            ),
            custom_output_row(
                2,
                "call-unrelated",
                exec_output(vec![json!({"type":"input_text","text":"unrelated output"})]),
            ),
            activity_row(3, "native-first", "first command"),
        ];
        push_rows(&mut reader, &rows);
        let before = reader.snapshot().clone();
        let before_state = snapshot_state(&before);
        let command_index = before
            .activities
            .iter()
            .position(|activity| activity.kind == Kind::Command)
            .expect("command activity");
        push_rows(
            &mut reader,
            &[activity_row(4, "native-second", "second command")],
        );
        assert!(std::sync::Arc::ptr_eq(
            &reader.snapshot().activities[command_index],
            &before.activities[command_index]
        ));
        assert_eq!(before_state, snapshot_state(&before));
    }

    // Complete codex session finalization adds no gaps and detaches nothing.
    let mut codex = Session::default();
    let user_item = codex.item(1, "user", json!("hi"));
    let user = codex.activity(Kind::User, None, "user".into(), observation(1, "message"));
    user.details.push(user_item);
    let output = codex.item(2, "assistant", json!("answer"));
    let model = codex.activity(
        Kind::Model,
        None,
        "model".into(),
        observation(2, "request_end"),
    );
    let round = model.round.as_mut().unwrap();
    round.response_id = Some("r-complete".into());
    round.usage = Some(json!({"input_tokens": 10}));
    round.outputs.push(output);
    let tool_item = codex.item(
        3,
        "custom_tool_call",
        json!({"name":"exec","call_id":"call-complete"}),
    );
    let tool = codex.activity(
        Kind::Tool,
        None,
        "tool".into(),
        observation(3, "custom_tool_call"),
    );
    tool.details.push(tool_item);
    tool.records.push(observation(4, "custom_tool_call_output"));
    let before_finish = codex.clone();
    let before_state = snapshot_state(&before_finish);
    super::codex::State::default().finish(&mut codex);
    assert_eq!(codex.activities.len(), before_finish.activities.len());
    for (after, before) in codex.activities.iter().zip(&before_finish.activities) {
        assert!(std::sync::Arc::ptr_eq(after, before));
    }
    assert_eq!(before_state, snapshot_state(&before_finish));

    // Complete gev finalization adds no gaps and detaches nothing.
    let mut gev = Session::default();
    let user_item = gev.item(1, "user", json!("hi"));
    let user = gev.activity(Kind::User, None, "u".into(), observation(1, "message"));
    user.details.push(user_item);
    let _ = gev.activity(
        Kind::Model,
        None,
        "m".into(),
        observation(2, "request_start"),
    );
    let _ = gev.activity(Kind::Model, None, "m".into(), observation(3, "request_end"));
    let before = gev.clone();
    let before_state = snapshot_state(&before);
    super::gev::finish(&mut gev);
    assert_eq!(gev.activities.len(), before.activities.len());
    for (after, before_activity) in gev.activities.iter().zip(&before.activities) {
        assert!(std::sync::Arc::ptr_eq(after, before_activity));
    }
    assert_eq!(before_state, snapshot_state(&before));
}

#[test]
fn genuine_message_finalization_and_command_mutations_detach_only_affected() {
    // A completed message attaches to the existing message activity and
    // detaches only that activity.
    let dir = crate::temp::TestDir::new("activity-genuine-message");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();
    let message = json!({
        "type": "response_item",
        "metadata": {"history_sequence": 1},
        "payload": {
            "type": "message", "role": "assistant", "phase": "commentary",
            "content": "body", "id": "message-completion"
        }
    });
    push_rows(&mut reader, &[message]);
    let before = reader.snapshot().clone();
    let before_state = snapshot_state(&before);
    let message_index = before
        .activities
        .iter()
        .position(|activity| activity.kind == Kind::Assistant)
        .expect("assistant activity");
    let completed = json!({
        "type": "event_msg",
        "payload": {
            "type": "item_completed",
            "turn_id": "t1",
            "item": {
                "type": "AgentMessage", "id": "message-completion",
                "content": "body"
            }
        }
    });
    push_rows(&mut reader, &[completed]);
    let after = reader.snapshot();
    for (index, (new, old)) in after.activities.iter().zip(&before.activities).enumerate() {
        if index == message_index {
            assert!(!std::sync::Arc::ptr_eq(new, old));
        } else {
            assert!(std::sync::Arc::ptr_eq(new, old));
        }
    }
    assert!(after.activities[message_index].message_completion.is_some());
    assert!(before.activities[message_index]
        .message_completion
        .is_none());
    assert_eq!(before_state, snapshot_state(&before));

    // Codex finalization detaches only the incomplete model round.
    let dir = crate::temp::TestDir::new("activity-genuine-codex-finish");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();
    push_rows(
        &mut reader,
        &[user(1, "incomplete"), usage("r-incomplete", 10, 2)],
    );
    let before = reader.snapshot().clone();
    let before_state = snapshot_state(&before);
    let finished = reader.finish();
    assert_eq!(finished.activities.len(), before.activities.len());
    let detached: Vec<_> = finished
        .activities
        .iter()
        .zip(&before.activities)
        .enumerate()
        .filter_map(|(index, (new, old))| (!std::sync::Arc::ptr_eq(new, old)).then_some(index))
        .collect();
    assert_eq!(detached.len(), 1);
    assert_eq!(finished.activities[detached[0]].kind, Kind::Model);
    for (index, (new, old)) in finished
        .activities
        .iter()
        .zip(&before.activities)
        .enumerate()
    {
        if index != detached[0] {
            assert!(std::sync::Arc::ptr_eq(new, old));
        }
    }
    assert_eq!(before_state, snapshot_state(&before));

    // Gev finalization detaches only the activity missing a request event.
    let mut gev = Session::default();
    let _ = gev.activity(
        Kind::Model,
        None,
        "ok".into(),
        observation(1, "request_start"),
    );
    let _ = gev.activity(
        Kind::Model,
        None,
        "ok".into(),
        observation(2, "request_end"),
    );
    let _ = gev.activity(
        Kind::Model,
        None,
        "missing".into(),
        observation(3, "request_start"),
    );
    let before = gev.clone();
    let before_state = snapshot_state(&before);
    let ok_index = before
        .activities
        .iter()
        .position(|activity| activity.records.len() == 2)
        .unwrap();
    let missing_index = before
        .activities
        .iter()
        .position(|activity| activity.records.len() == 1)
        .unwrap();
    super::gev::finish(&mut gev);
    assert!(std::sync::Arc::ptr_eq(
        &gev.activities[ok_index],
        &before.activities[ok_index]
    ));
    assert!(!std::sync::Arc::ptr_eq(
        &gev.activities[missing_index],
        &before.activities[missing_index]
    ));
    assert_eq!(before_state, snapshot_state(&before));
    assert_eq!(
        gev.activities[missing_index].round.as_ref().unwrap().gaps,
        ["missing request_end"]
    );
}

#[test]
fn retained_snapshots_stay_stable_across_yielded_polls_turns_windows_compaction_and_late_evidence()
{
    let dir = crate::temp::TestDir::new("activity-retained-lifecycle");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut reader = Ingestor::new("codex", &path).unwrap();
    let chunk = json!({
        "chunk_id": "c1", "wall_time_seconds": 1.0, "session_id": 42,
        "original_token_count": 2, "output": "partial"
    })
    .to_string();
    let initial = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "long task"),
        custom_call_row(
            2,
            "call-long",
            "text(await tools.exec_command({cmd:\"long task\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "call-long",
            json!([
                {"type":"input_text","text":"Script completed\nWall time 1.250 seconds\nOutput:\n"},
                {"type":"input_text","text":chunk}
            ]),
        ),
    ];
    push_rows(&mut reader, &initial);
    let yielded = reader.snapshot().clone();
    let yielded_state = snapshot_state(&yielded);
    assert!(yielded
        .access()
        .executions()
        .next()
        .unwrap()
        .operations()
        .next()
        .unwrap()
        .command()
        .unwrap()
        .yielded());

    let poll_rows = [
        custom_call_row(
            4,
            "call-poll",
            "text(await tools.write_stdin({session_id:42,chars:\"\",max_output_tokens:100}));",
        ),
        custom_output_row(
            5,
            "call-poll",
            json!([
                {"type":"input_text","text":"Script completed\nWall time 0.250 seconds\nOutput:\n"},
                {"type":"input_text","text":json!({
                    "chunk_id":"p1","wall_time_seconds":0.2,"exit_code":0,"output":"poll done"
                }).to_string()}
            ]),
        ),
    ];
    push_rows(&mut reader, &poll_rows);
    for (index, (after, before)) in reader
        .snapshot()
        .activities
        .iter()
        .zip(&yielded.activities)
        .enumerate()
    {
        if !std::sync::Arc::ptr_eq(after, before) {
            assert_ne!(
                serde_json::to_vec(after.as_ref()).unwrap(),
                serde_json::to_vec(before.as_ref()).unwrap(),
                "unchanged activity {index} was detached"
            );
        }
    }
    assert_eq!(yielded_state, snapshot_state(&yielded));
    let polled = reader.snapshot().clone();
    let polled_state = snapshot_state(&polled);
    assert!(polled
        .access()
        .executions()
        .flat_map(|execution| execution.operations().collect::<Vec<_>>())
        .any(|operation| operation.poll().is_some()));

    // Late native command evidence reconciles without detaching historical
    // yielded/poll activities; only the new command activity is added.
    push_rows(
        &mut reader,
        &[owned_command_row(
            6,
            "native-late",
            "long task",
            "call-long",
            2050,
            2150,
        )],
    );
    let after_late = reader.snapshot();
    for (index, (after, before)) in after_late
        .activities
        .iter()
        .zip(&polled.activities)
        .enumerate()
    {
        if !std::sync::Arc::ptr_eq(after, before) {
            assert_ne!(
                serde_json::to_vec(after.as_ref()).unwrap(),
                serde_json::to_vec(before.as_ref()).unwrap(),
                "unchanged activity {index} was detached by late evidence"
            );
        }
    }
    assert!(after_late.activities.len() > polled.activities.len());
    assert_eq!(polled_state, snapshot_state(&polled));
    assert_eq!(yielded_state, snapshot_state(&yielded));

    // Turn transitions and compaction/window adoption only detach the
    // activities whose window fields genuinely change.
    let before_compaction = reader.snapshot().clone();
    let before_compaction_state = snapshot_state(&before_compaction);
    let compacted = json!({
        "timestamp": "2026-01-01T00:00:10.000Z",
        "type": "compacted",
        "payload": {
            "previous_window_id": "original",
            "window_id": "next",
            "replacement_history": [
                {"type":"message","role":"developer","content":"Summary"}
            ],
            "replacement_history_metadata": [{"history_sequence":10}]
        }
    });
    push_rows(
        &mut reader,
        &[
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}),
            compacted,
        ],
    );
    assert_eq!(before_compaction_state, snapshot_state(&before_compaction));
    let compacted_snapshot = reader.snapshot().clone();
    let compacted_state = snapshot_state(&compacted_snapshot);
    assert!(compacted_snapshot
        .activities
        .iter()
        .filter_map(|activity| activity.round.as_ref())
        .any(|round| round.window.as_deref() == Some("original")));

    // New rounds after compaction already carry the new window; a subsequent
    // compaction that visits them is a no-op for their allocations.
    push_rows(
        &mut reader,
        &[
            user(7, "after compaction"),
            assistant(8, 7, "r-after", "done"),
            usage("r-after", 4, 1),
        ],
    );
    let before_second_compaction = reader.snapshot().clone();
    let before_second_state = snapshot_state(&before_second_compaction);
    let second_compaction = json!({
        "timestamp": "2026-01-01T00:00:20.000Z",
        "type": "compacted",
        "payload": {
            "previous_window_id": "next",
            "window_id": "latest",
            "replacement_history": [
                {"type":"message","role":"developer","content":"Next summary"}
            ],
            "replacement_history_metadata": [{"history_sequence":11}]
        }
    });
    push_rows(&mut reader, &[second_compaction]);
    let after_second = reader.snapshot();
    for (after, before) in after_second
        .activities
        .iter()
        .zip(&before_second_compaction.activities)
    {
        assert!(std::sync::Arc::ptr_eq(after, before));
    }
    assert!(after_second.activities.len() > before_second_compaction.activities.len());
    assert_eq!(
        before_second_state,
        snapshot_state(&before_second_compaction)
    );

    // Finalization leaves all previously retained snapshots byte-stable.
    let finished = reader.finish();
    assert_eq!(compacted_state, snapshot_state(&compacted_snapshot));
    assert_eq!(
        before_second_state,
        snapshot_state(&before_second_compaction)
    );
    assert_eq!(yielded_state, snapshot_state(&yielded));
    assert_eq!(polled_state, snapshot_state(&polled));
    assert!(finished
        .activities
        .iter()
        .filter_map(|activity| activity.round.as_ref())
        .any(|round| round.window.as_deref() == Some("next")));
}
