use super::*;
use crate::session::ExecutionOperation;
use serde_json::Value;
use std::fmt::Write as _;
use std::path::Path;

fn operation_fingerprint(op: &ExecutionOperation<'_>) -> String {
    let kind = op.kind();
    let mut out = format!(
        "op(idx={},kind={kind:?},inv={:?},src={:?},native={:?},evidence={},parsed_only={},inv_evidence={:?})",
        op.index(),
        op.invocation_id(),
        op.source_line(),
        op.native_activity_id(),
        op.has_execution_evidence(),
        op.is_parsed_only(),
        op.invocation_evidence(),
    );
    match kind {
        OperationKind::Command => {
            if let Some(command) = op.command() {
                let _ = write!(
                    out,
                    " command(id={:?},native_id={:?},script={:?},parsed_script={:?},recorded_script={:?},cwd={:?},args={:?},max_output={:?},yield_ms={:?},approval={:?},justification={:?},sandbox={:?},result={:?},yielded={},session={:?},yielded_session={:?},has_evidence={},parsed_only={},pid={:?},status={:?},exit={:?},native_exit={:?},duration={:?},native_duration={:?},result_evidence={:?},invocation_evidence={:?},evidence={:?})",
                    command.id(),
                    command.native_id(),
                    command.script(),
                    command.parsed_script(),
                    command.recorded_script(),
                    command.cwd(),
                    command.arguments(),
                    command.max_output_tokens(),
                    command.yield_time_ms(),
                    command.approval(),
                    command.justification(),
                    command.sandbox_permissions(),
                    command.result(),
                    command.yielded(),
                    command.session_id(),
                    command.yielded_session_id(),
                    command.has_execution_evidence(),
                    command.is_parsed_only(),
                    command.process_id(),
                    command.status(),
                    command.exit_code(),
                    command.native_exit_code(),
                    command.duration(),
                    command.native_duration(),
                    command.result_evidence(),
                    command.invocation_evidence(),
                    command.evidence(),
                );
            }
        }
        OperationKind::Poll => {
            if let Some(poll) = op.poll() {
                let _ = write!(
                    out,
                    " poll(kind={:?},session={:?},cell={:?},chars={:?},terminate={:?},args={:?},result={:?},referenced_command={:?},referenced_execution={:?},referenced_execution_id={:?},originating_execution={:?},referenced_pid={:?},pid={:?},referenced_session={:?},referenced_cell={:?},ambiguous={},has_evidence={},status={:?},invocation_evidence={:?},evidence={:?})",
                    poll.kind(),
                    poll.session_id(),
                    poll.cell_id(),
                    poll.chars(),
                    poll.terminate(),
                    poll.arguments(),
                    poll.result(),
                    poll.referenced_command().map(|activity| activity.id().to_owned()),
                    poll.referenced_execution().map(|activity| activity.id().to_owned()),
                    poll.referenced_execution_id(),
                    poll.originating_execution().map(|activity| activity.id().to_owned()),
                    poll.referenced_process_id(),
                    poll.process_id(),
                    poll.referenced_session_id(),
                    poll.referenced_cell_id(),
                    poll.reference_ambiguous(),
                    poll.has_execution_evidence(),
                    poll.status(),
                    poll.invocation_evidence(),
                    poll.evidence(),
                );
            }
        }
        OperationKind::Question => {
            if let Some(question) = op.question() {
                let _ = write!(out, " question={question:?}");
            }
        }
        OperationKind::Approval => {
            if let Some(approval) = op.approval() {
                let _ = write!(
                    out,
                    " approval={approval:?},state={:?},requested={},granted={:?},evidence={:?},decision_evidence={:?}",
                    approval.state(),
                    approval.requested(),
                    approval.granted(),
                    approval.evidence(),
                    approval.decision_evidence()
                );
            }
        }
        OperationKind::Sleep => {
            if let Some(sleep) = op.sleep() {
                let _ = write!(out, " sleep={sleep:?}");
            }
        }
        OperationKind::Write => {
            if let Some(write) = op.write() {
                let _ = write!(out, " write={write:?}");
            }
        }
        OperationKind::Generic => {
            if let Some(generic) = op.generic() {
                let _ = write!(
                    out,
                    " generic(name={:?},raw_args={:?},args={:?},results={:?},inv_evidence={:?},evidence={:?})",
                    generic.name(),
                    generic.raw_arguments(),
                    generic.arguments(),
                    generic.results(),
                    generic.invocation_evidence(),
                    generic.evidence(),
                );
            }
        }
        OperationKind::Unsupported => {
            if let Some(unsupported) = op.unsupported() {
                let _ = write!(out, " unsupported={unsupported:?}");
            }
        }
    }
    out
}

fn fingerprint(session: &Session) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "session={}",
        serde_json::to_string(session).expect("serialize session")
    )
    .unwrap();
    writeln!(
        out,
        "content={}",
        serde_json::to_string(&session.content).expect("serialize content")
    )
    .unwrap();
    for (index, activity) in session.activities.iter().enumerate() {
        writeln!(
            out,
            "completion[{index}]={}",
            serde_json::to_string(&activity.message_completion).unwrap()
        )
        .unwrap();
    }

    let projection = projection::build(session);
    writeln!(out, "ownership={:?}", projection.ownership).unwrap();
    let execution_order: Vec<(&str, usize)> = projection
        .execution_order
        .iter()
        .map(|&index| (session.activities[index].id.as_str(), index))
        .collect();
    writeln!(out, "execution_order={execution_order:?}").unwrap();
    writeln!(out, "activity_by_id={:?}", projection.activity_by_id).unwrap();
    for turn in &projection.turns {
        let rounds: Vec<&str> = turn
            .rounds
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let executions: Vec<&str> = turn
            .executions
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let activities: Vec<&str> = turn
            .activities
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let final_answers: Vec<(usize, usize, Option<&str>)> = turn
            .final_answers
            .iter()
            .map(|(round, answer)| {
                (
                    *round,
                    answer.output_index,
                    answer
                        .activity_index
                        .map(|index| session.activities[index].id.as_str()),
                )
            })
            .collect();
        let messages: Vec<String> = turn
            .messages
            .iter()
            .map(|message| {
                let activity = message
                    .activity_index
                    .map(|index| session.activities[index].id.as_str());
                let round = message
                    .round_activity_index
                    .map(|index| session.activities[index].id.as_str());
                format!(
                    "message(occ={:?},activity={activity:?},round={round:?},evidence={:?})",
                    message.occurrence, message.round_evidence
                )
            })
            .collect();
        writeln!(
            out,
            "turn(id={:?},number={},state={:?},rounds={rounds:?},executions={executions:?},activities={activities:?},counts={:?},final_answers={final_answers:?},messages={messages:?},usage={:?},started={:?},completed={:?},duration={:?})",
            turn.id,
            turn.number,
            turn.state,
            turn.counts,
            turn.usage,
            turn.started_at_ms,
            turn.completed_at_ms,
            turn.duration,
        )
        .unwrap();
    }
    writeln!(out, "turn_by_id={:?}", projection.turn_by_id).unwrap();
    for (index, round) in projection.rounds.iter().enumerate() {
        let activity = &session.activities[round.activity_index];
        let executions: Vec<&str> = round
            .executions
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let owned_all: Vec<&str> = round
            .owned_all
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let owned_input: Vec<&str> = round
            .owned_input
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let owned_output: Vec<&str> = round
            .owned_output
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        let standalone: Vec<&str> = round
            .standalone
            .iter()
            .map(|&index| session.activities[index].id.as_str())
            .collect();
        writeln!(
            out,
            "round[{index}](activity={:?},number={},executions={executions:?},owned_all={owned_all:?},owned_input={owned_input:?},owned_output={owned_output:?},standalone={standalone:?},final_answers={:?},usage={:?},consumed_inputs={:?})",
            activity.id,
            round.number,
            round.final_answers,
            round.usage,
            round.consumed_inputs,
        )
        .unwrap();
    }
    writeln!(out, "round_by_activity={:?}", projection.round_by_activity).unwrap();
    writeln!(out, "associations={:?}", projection.associations).unwrap();
    writeln!(out, "round_links={:?}", projection.round_links).unwrap();
    let unassociated: Vec<&str> = projection
        .unassociated
        .iter()
        .map(|&index| session.activities[index].id.as_str())
        .collect();
    let ambiguous: Vec<&str> = projection
        .ambiguous
        .iter()
        .map(|&index| session.activities[index].id.as_str())
        .collect();
    writeln!(out, "unassociated={unassociated:?}").unwrap();
    writeln!(out, "ambiguous={ambiguous:?}").unwrap();
    for (execution_index, commands) in &projection.commands_by_execution {
        let execution = session.activities[*execution_index].id.as_str();
        let commands: Vec<(&str, Evidence)> = commands
            .iter()
            .map(|&(index, evidence)| (session.activities[index].id.as_str(), evidence))
            .collect();
        writeln!(out, "commands_by_execution[{execution:?}]={commands:?}").unwrap();
    }
    writeln!(
        out,
        "result_consumptions={:?}",
        projection.result_consumptions
    )
    .unwrap();
    for (index, execution) in projection.executions.iter().enumerate() {
        writeln!(
            out,
            "projected_execution[{index}](activity={:?},status={:?},unsupported={:?})",
            session.activities[execution.activity_index].id,
            execution.status(),
            execution.unsupported_reasons(),
        )
        .unwrap();
    }
    writeln!(
        out,
        "execution_by_activity={:?}",
        projection.execution_by_activity
    )
    .unwrap();
    writeln!(out, "usage={:?}", projection.usage).unwrap();

    let access = session.access();
    for execution in access.executions() {
        let operations: Vec<String> = execution
            .operations()
            .map(|operation| operation_fingerprint(&operation))
            .collect();
        let unresolved: Vec<String> = execution
            .unresolved_results()
            .iter()
            .map(|result| format!("{result:?}"))
            .collect();
        writeln!(
            out,
            "execution(id={:?},kind={:?},turn={:?},invocation_id={:?},call_id={:?},retrieval_id={:?},invocation={:?},arguments={:?},result={:?},status={:?},outcome={:?},wrapper={:?},wrapper_status={:?},wrapper_duration={:?},round={:?},round_evidence={:?},operations={operations:?},unresolved={unresolved:?})",
            execution.id(),
            execution.kind(),
            execution.turn(),
            execution.invocation_id(),
            execution.call_id(),
            execution.retrieval_id(),
            execution.invocation(),
            execution.arguments(),
            execution.result(),
            execution.status(),
            execution.outcome(),
            execution.wrapper(),
            execution.wrapper_status(),
            execution.wrapper_duration(),
            execution.round_id(),
            execution.round_evidence(),
        )
        .unwrap();
    }
    out
}

fn section_digest(out: &mut String, name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(bytes);
    let mut hex = String::with_capacity(hash.len() * 2);
    for byte in hash {
        let _ = write!(hex, "{byte:02x}");
    }
    writeln!(out, "{name}={}:{hex}", bytes.len()).unwrap();
}

fn full_fingerprint(session: &Session) -> String {
    let mut out = String::new();
    section_digest(&mut out, "base", fingerprint(session).as_bytes());
    section_digest(
        &mut out,
        "raw_records",
        &serde_json::to_vec(&session.raw_records).expect("serialize raw records"),
    );
    section_digest(
        &mut out,
        "wall",
        format!("{:?}", wall_projection(session)).as_bytes(),
    );
    let context = crate::context::Context::new(session);
    let mut context_state = String::new();
    writeln!(
        context_state,
        "count={} references={:?}",
        context.count, context.references
    )
    .unwrap();
    for (index, row) in context.rows.iter().enumerate() {
        writeln!(
            context_state,
            "row[{index}](id={:?},start={},dot={})",
            row.id, row.start, row.dot
        )
        .unwrap();
        for slot in row.start..=row.dot {
            if let Some(input) = context.input(session, slot) {
                writeln!(
                    context_state,
                    "input[{slot}](number={},index={},model={:?},line={},role={:?},origin={:?},prior={:?})",
                    input.number,
                    input.index,
                    input.model.id,
                    input.item.line,
                    input.item.role,
                    input.origin,
                    input.prior,
                )
                .unwrap();
            } else {
                writeln!(context_state, "dot[{slot}]").unwrap();
            }
        }
    }
    section_digest(&mut out, "context", context_state.as_bytes());
    let access = session.access();
    section_digest(
        &mut out,
        "transcript",
        session.markdown().transcript().as_bytes(),
    );
    section_digest(
        &mut out,
        "execution_document",
        access.markdown_execution().as_bytes(),
    );
    let rounds: Vec<&str> = access.rounds().map(|round| round.id()).collect();
    let samples: Vec<&str> = if rounds.len() <= 3 {
        rounds
    } else {
        vec![
            rounds[0],
            rounds[rounds.len() / 2],
            rounds[rounds.len() - 1],
        ]
    };
    let mut round_documents = String::new();
    for id in samples {
        writeln!(
            round_documents,
            "round[{id}]={}",
            access.markdown_context_round(id).unwrap_or_default()
        )
        .unwrap();
    }
    section_digest(&mut out, "round_detail_samples", round_documents.as_bytes());
    out
}

fn fixture_paths() -> Vec<(&'static str, &'static str)> {
    vec![
        ("codex", "tests/fixtures/codex.jsonl"),
        ("greeting-codex", "tests/fixtures/greeting-codex.jsonl"),
        ("gev-direct", "tests/fixtures/gev/direct/events.jsonl"),
        ("gev-need", "tests/fixtures/gev/need/events.jsonl"),
        ("context-window", "tests/fixtures/context-window.jsonl"),
        ("window", "tests/fixtures/window.jsonl"),
    ]
}

fn import_fixture(name: &str, path: &str) -> Session {
    let adapter = if name.starts_with("gev") { "gev" } else { "codex" };
    import(adapter, Path::new(path)).unwrap_or_else(|error| panic!("import {path}: {error}"))
}

fn write_fingerprints(out_dir: &Path, reference_dir: &Path) {
    std::fs::create_dir_all(out_dir).unwrap();
    for (name, path) in fixture_paths() {
        let session = import_fixture(name, path);
        std::fs::write(
            out_dir.join(format!("fixture-{name}.txt")),
            fingerprint(&session),
        )
        .unwrap();
    }
    let files = [
        ("reference-45-round", "reference-45-round.jsonl"),
        ("session-946aaba0d8bc", "session-946aaba0d8bc.jsonl"),
        ("prefix-25", "prefix-25.jsonl"),
        ("prefix-50", "prefix-50.jsonl"),
        ("prefix-75", "prefix-75.jsonl"),
        ("prefix-100", "prefix-100.jsonl"),
    ];
    for (name, file) in files {
        let path = reference_dir.join(file);
        let session = import("codex", &path).unwrap();
        std::fs::write(out_dir.join(format!("{name}.txt")), fingerprint(&session)).unwrap();
    }
    for (name, file) in [
        ("unfinished-45", "reference-45-round.jsonl"),
        ("unfinished-171", "session-946aaba0d8bc.jsonl"),
    ] {
        let path = reference_dir.join(file);
        let bytes = std::fs::read(&path).unwrap();
        let mut reader = Ingestor::new("codex", &path).unwrap();
        reader.push(&bytes);
        std::fs::write(
            out_dir.join(format!("{name}.txt")),
            fingerprint(reader.snapshot()),
        )
        .unwrap();
    }
    for (name, lines) in [("unfinished-25", 321), ("unfinished-50", 642), ("unfinished-75", 962)] {
        let path = reference_dir.join("session-946aaba0d8bc.jsonl");
        let bytes = std::fs::read(&path).unwrap();
        let mut reader = Ingestor::new("codex", &path).unwrap();
        for line in bytes.split_inclusive(|&b| b == b'\n').take(lines) {
            reader.push(line);
        }
        std::fs::write(
            out_dir.join(format!("{name}.txt")),
            fingerprint(reader.snapshot()),
        )
        .unwrap();
    }
}

#[test]
#[ignore = "requires GEVH_Q4P2_FINGERPRINT_OUT and GEVH_Q4P2_REFERENCE_DIR"]
fn q4p2_fingerprint_probe() {
    let out_dir = std::env::var_os("GEVH_Q4P2_FINGERPRINT_OUT")
        .expect("GEVH_Q4P2_FINGERPRINT_OUT");
    let reference_dir = std::env::var_os("GEVH_Q4P2_REFERENCE_DIR")
        .expect("GEVH_Q4P2_REFERENCE_DIR");
    write_fingerprints(Path::new(&out_dir), Path::new(&reference_dir));
}

#[test]
#[ignore = "requires GEVH_Q4P6_FINGERPRINT_OUT and GEVH_Q4P6_REFERENCE_DIR"]
fn q4p6_fingerprint_probe() {
    let out_dir = PathBuf::from(
        std::env::var_os("GEVH_Q4P6_FINGERPRINT_OUT").expect("GEVH_Q4P6_FINGERPRINT_OUT"),
    );
    let reference_dir = PathBuf::from(
        std::env::var_os("GEVH_Q4P6_REFERENCE_DIR").expect("GEVH_Q4P6_REFERENCE_DIR"),
    );
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, path) in fixture_paths() {
        let adapter = if name.starts_with("gev") {
            "gev"
        } else {
            "codex"
        };
        let session = import(adapter, Path::new(path)).unwrap();
        std::fs::write(
            out_dir.join(format!("fixture-{name}.txt")),
            full_fingerprint(&session),
        )
        .unwrap();
    }
    for (name, file) in [
        ("reference-45-round", "reference-45-round.jsonl"),
        ("session-946aaba0d8bc", "session-946aaba0d8bc.jsonl"),
        ("reference-large-5afd", "reference-large-5afd.jsonl"),
        ("prefix-25", "prefix-25.jsonl"),
        ("prefix-50", "prefix-50.jsonl"),
        ("prefix-75", "prefix-75.jsonl"),
        ("prefix-100", "prefix-100.jsonl"),
    ] {
        let path = reference_dir.join(file);
        let session = import("codex", &path).unwrap();
        std::fs::write(
            out_dir.join(format!("{name}.txt")),
            full_fingerprint(&session),
        )
        .unwrap();
    }
    if let Some(prefix_dir) = std::env::var_os("GEVH_Q4P6_PREFIX_535_DIR") {
        let prefix_dir = PathBuf::from(prefix_dir);
        for percent in [10, 25, 50, 75] {
            let path = prefix_dir.join(format!("large-{percent}.jsonl"));
            let session = import("codex", &path).unwrap();
            std::fs::write(
                out_dir.join(format!("large-prefix-{percent}.txt")),
                full_fingerprint(&session),
            )
            .unwrap();
        }
    }
}

fn comparison_stream(eager: bool) -> Ingestor {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    reader.set_eager_reconciliation(eager);
    reader
}

fn assert_snapshot_matches(eager: &Ingestor, optimized: &Ingestor, context: &str) {
    let eager_fp = fingerprint(eager.snapshot());
    let optimized_fp = fingerprint(optimized.snapshot());
    assert!(
        eager_fp == optimized_fp,
        "eager/optimized snapshot mismatch at {context}"
    );
}

fn assert_rows_match(rows: &[Value], label: &str, partial: bool) {
    let mut eager = comparison_stream(true);
    let mut optimized = comparison_stream(false);
    for (index, row) in rows.iter().enumerate() {
        let line = format!("{row}\n");
        if partial {
            for chunk in line.as_bytes().chunks(5) {
                eager.push(chunk);
                optimized.push(chunk);
                assert_snapshot_matches(&eager, &optimized, &format!("{label} row {index} partial"));
            }
        } else {
            eager.push(line.as_bytes());
            optimized.push(line.as_bytes());
        }
        assert_snapshot_matches(&eager, &optimized, &format!("{label} row {index}"));
    }
    let eager_session = eager.finish();
    let optimized_session = optimized.finish();
    let eager_fp = fingerprint(&eager_session);
    let optimized_fp = fingerprint(&optimized_session);
    assert!(
        eager_fp == optimized_fp,
        "eager/optimized finalized mismatch at {label}"
    );
}

fn fixture_rows(file: &str) -> Vec<Value> {
    let path = Path::new("tests/fixtures").join(file);
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn eager_and_optimized_match_on_fixture_record_prefixes() {
    for file in [
        "codex.jsonl",
        "greeting-codex.jsonl",
        "window.jsonl",
        "context-window.jsonl",
    ] {
        assert_rows_match(&fixture_rows(file), file, false);
    }
}

const T0: u64 = 1_767_225_600_000;

fn timestamp(offset: u64) -> String {
    (T0 + offset).to_string()
}

fn tool_call(call_id: &str, args: &str, offset: u64, turn: Option<&str>) -> Value {
    let mut payload = serde_json::json!({
        "type": "function_call",
        "name": "exec",
        "call_id": call_id,
        "arguments": args,
    });
    if let Some(turn) = turn {
        payload["turn_id"] = serde_json::json!(turn);
    }
    serde_json::json!({
        "type": "response_item",
        "timestamp": timestamp(offset),
        "metadata": {},
        "payload": payload,
    })
}

fn tool_output(call_id: &str, output: &str, offset: u64) -> Value {
    serde_json::json!({
        "type": "response_item",
        "timestamp": timestamp(offset),
        "metadata": {},
        "payload": {
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
        },
    })
}

fn tool_output_with_turn(call_id: &str, output: &str, offset: u64, turn: &str) -> Value {
    serde_json::json!({
        "type": "response_item",
        "timestamp": timestamp(offset),
        "metadata": {},
        "payload": {
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
            "turn_id": turn,
        },
    })
}

fn completion_row(
    id: &str,
    started: u64,
    command: Option<&str>,
    output: &str,
    turn: Option<&str>,
    window: Option<&str>,
) -> Value {
    let mut payload = serde_json::json!({
        "type": "item_completed",
        "started_at_ms": T0 + started,
        "completed_at_ms": T0 + started + 50,
        "item": {
            "type": "CommandExecution",
            "id": id,
            "command": command,
            "cwd": "C:/repo",
            "aggregated_output": output,
            "status": "completed",
            "exit_code": 0,
        }
    });
    if let Some(turn) = turn {
        payload["turn_id"] = serde_json::json!(turn);
    }
    if let Some(window) = window {
        payload["window_id"] = serde_json::json!(window);
    }
    serde_json::json!({
        "type": "event_msg",
        "timestamp": timestamp(started + 50),
        "payload": payload,
    })
}

fn unrelated_rows() -> Vec<Value> {
    vec![
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 1}}},
        }),
        serde_json::json!({
            "type": "world_state",
            "payload": {"anything": true},
        }),
        serde_json::json!({
            "type": "response_item",
            "metadata": {"history_sequence": 90},
            "payload": {"type": "message", "role": "user", "content": "unrelated message"},
        }),
        serde_json::json!({
            "type": "response_item",
            "metadata": {"history_sequence": 91},
            "payload": {"type": "reasoning", "summary": ["unrelated reasoning"]},
        }),
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "thread_settings_applied", "settings": {}},
        }),
    ]
}

fn lifecycle_rows() -> Vec<Value> {
    let mut rows = vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        completion_row("cmd-late", 100, Some("not-alpha"), "result-late", Some("t1"), None),
    ];
    rows.extend(unrelated_rows());
    rows.extend([
        tool_output("call-a", "result-late", 200),
        completion_row("cmd-beta", 1000, Some("beta"), "", Some("t1"), None),
        tool_call("call-c", r#"{"cmd":"gamma"}"#, 1500, Some("t1")),
        completion_row("cmd-ambig", 2000, Some("gamma"), "", Some("t1"), None),
        tool_call("call-d", r#"{"cmd":"gamma"}"#, 1600, Some("t1")),
        tool_call("call-b", r#"{"cmd":"beta"}"#, 900, Some("t1")),
        tool_call("call-r", r#"{"cmd":"delta"}"#, 3000, Some("t1")),
        tool_output("call-r", "Script running with cell ID cell-1", 3100),
        tool_call("call-s", r#"{"cmd":"delta"}"#, 3010, Some("t1")),
        completion_row("cmd-delta", 3500, Some("delta"), "", Some("t1"), None),
        serde_json::json!({
            "type": "response_item",
            "timestamp": timestamp(3020),
            "metadata": {},
            "payload": {
                "type": "function_call",
                "name": "wait",
                "call_id": "call-w",
                "arguments": "{\"cell_id\":\"cell-1\"}",
                "turn_id": "t1",
            },
        }),
        tool_output("call-w", "finished", 3200),
    ]);
    rows.extend(unrelated_rows());
    rows
}

#[test]
fn eager_and_optimized_match_for_command_lifecycle_evidence() {
    assert_rows_match(&lifecycle_rows(), "lifecycle", false);
    assert_rows_match(&lifecycle_rows(), "lifecycle-partial", true);
}

fn turn_fallback_rows() -> Vec<Value> {
    vec![
        tool_call("call-none", r#"{"cmd":"unused"}"#, 0, None),
        completion_row("cmd-none", 100, None, "", None, None),
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "task_started", "turn_id": "turn-x"},
        }),
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "task_started", "turn_id": "turn-x"},
        }),
        tool_call("call-turn", r#"{"cmd":"unused"}"#, 200, Some("turn-x")),
        completion_row("cmd-turn", 300, None, "", None, None),
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "task_complete", "turn_id": "turn-x"},
        }),
        serde_json::json!({
            "type": "response_item",
            "metadata": {"history_sequence": 10},
            "payload": {"type": "message", "role": "user", "content": "between turns"},
        }),
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "task_started", "turn_id": "turn-y"},
        }),
    ]
}

#[test]
fn eager_and_optimized_match_for_turn_fallback_and_unrelated_records() {
    assert_rows_match(&turn_fallback_rows(), "turn-fallback", false);
}

fn compaction_rows() -> Vec<Value> {
    let mut window_call = tool_call("call-old", r#"{"cmd":"eps"}"#, 4000, None);
    window_call["metadata"]["window_id"] = serde_json::json!("w1");
    let mut rows = vec![
        window_call,
        completion_row("cmd-old", 4100, Some("eps"), "", None, Some("w1")),
    ];
    rows.extend(unrelated_rows());
    rows.extend([
        serde_json::json!({
            "type": "compacted",
            "payload": {
                "previous_window_id": "w1",
                "window_id": "w2",
                "replacement_history": [],
            },
        }),
    ]);
    let mut new_call = tool_call("call-new", r#"{"cmd":"zeta"}"#, 4200, None);
    new_call["metadata"]["window_id"] = serde_json::json!("w2");
    rows.extend([
        new_call,
        completion_row("cmd-new", 4300, Some("zeta"), "", None, Some("w2")),
        completion_row("cmd-stale", 4400, Some("eps"), "", None, Some("w1")),
        completion_row("cmd-old", 4500, Some("eps"), "late replacement", None, Some("w1")),
    ]);
    rows
}

#[test]
fn eager_and_optimized_match_across_compaction_and_window_changes() {
    assert_rows_match(&compaction_rows(), "compaction", false);
    assert_rows_match(&compaction_rows(), "compaction-partial", true);
}

fn push_pair(eager: &mut Ingestor, gated: &mut Ingestor, row: &Value, context: &str) {
    let line = format!("{row}\n");
    eager.push(line.as_bytes());
    gated.push(line.as_bytes());
    assert_snapshot_matches(eager, gated, context);
}

fn command_parent(session: &Session) -> Option<(String, Evidence)> {
    session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Command)
        .flat_map(|activity| activity.links.iter())
        .find_map(|link| match link {
            Link::Parent { parent, evidence } => Some((parent.clone(), *evidence)),
            _ => None,
        })
}

fn command_parents(session: &Session) -> Vec<Option<(String, Evidence)>> {
    session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Command)
        .map(|activity| {
            activity.links.iter().find_map(|link| match link {
                Link::Parent { parent, evidence } => Some((parent.clone(), *evidence)),
                _ => None,
            })
        })
        .collect()
}

fn tool_activity_id(session: &Session) -> String {
    session
        .activities
        .iter()
        .find(|activity| activity.kind == Kind::Tool)
        .unwrap()
        .id
        .clone()
}

fn tool_activity_ids(session: &Session) -> Vec<String> {
    session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Tool)
        .map(|activity| activity.id.clone())
        .collect()
}

#[test]
fn usage_window_adoption_revokes_inferred_command_parent() {
    let rows = vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        completion_row("cmd-alpha", 100, Some("alpha"), "", Some("t1"), Some("w1")),
        serde_json::json!({
            "type": "token_usage_record",
            "timestamp": timestamp(150),
            "payload": {"window_id": "w2", "usage": {"input_tokens": 1}},
        }),
        serde_json::json!({
            "type": "event_msg",
            "timestamp": timestamp(200),
            "payload": {
                "type": "token_count",
                "info": {"last_token_usage": {"input_tokens": 1}},
            },
        }),
    ];
    let mut eager = comparison_stream(true);
    let mut gated = comparison_stream(false);
    push_pair(&mut eager, &mut gated, &rows[0], "usage-window row 0");
    assert_eq!(command_parent(eager.snapshot()), None);
    assert_eq!(command_parent(gated.snapshot()), None);

    push_pair(&mut eager, &mut gated, &rows[1], "usage-window row 1");
    let expected = Some((tool_activity_id(eager.snapshot()), Evidence::Inferred));
    assert_eq!(command_parent(eager.snapshot()), expected);
    assert_eq!(command_parent(gated.snapshot()), expected);

    push_pair(&mut eager, &mut gated, &rows[2], "usage-window row 2");
    assert_eq!(command_parent(eager.snapshot()), None);
    assert_eq!(command_parent(gated.snapshot()), None);

    push_pair(&mut eager, &mut gated, &rows[3], "usage-window row 3");
    assert_eq!(command_parent(eager.snapshot()), None);
    assert_eq!(command_parent(gated.snapshot()), None);

    let eager_session = eager.finish();
    let gated_session = gated.finish();
    assert!(
        fingerprint(&eager_session) == fingerprint(&gated_session),
        "eager/gated finalized mismatch at usage-window finalization"
    );
    assert_eq!(command_parent(&eager_session), None);
    assert_eq!(command_parent(&gated_session), None);
}

#[test]
fn round_window_adoption_after_compaction_revokes_inferred_command_parent() {
    let rows = vec![
        serde_json::json!({
            "type": "compacted",
            "timestamp": timestamp(0),
            "payload": {"previous_window_id": "w0", "replacement_history": []},
        }),
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 100, Some("t1")),
        completion_row("cmd-alpha", 200, Some("alpha"), "", Some("t1"), Some("w1")),
        serde_json::json!({
            "type": "token_usage_record",
            "timestamp": timestamp(250),
            "payload": {"window_id": "w2", "usage": {"input_tokens": 1}},
        }),
    ];
    let mut eager = comparison_stream(true);
    let mut gated = comparison_stream(false);
    for (index, row) in rows.iter().enumerate() {
        push_pair(
            &mut eager,
            &mut gated,
            row,
            &format!("compaction-window row {index}"),
        );
        if index < 2 {
            assert_eq!(command_parent(eager.snapshot()), None);
            assert_eq!(command_parent(gated.snapshot()), None);
        } else if index == 2 {
            let expected = Some((tool_activity_id(eager.snapshot()), Evidence::Inferred));
            assert_eq!(command_parent(eager.snapshot()), expected);
            assert_eq!(command_parent(gated.snapshot()), expected);
        } else {
            assert_eq!(command_parent(eager.snapshot()), None);
            assert_eq!(command_parent(gated.snapshot()), None);
        }
    }
    let eager_session = eager.finish();
    let gated_session = gated.finish();
    assert!(
        fingerprint(&eager_session) == fingerprint(&gated_session),
        "eager/gated finalized mismatch at compaction-window finalization"
    );
    assert_eq!(command_parent(&eager_session), None);
    assert_eq!(command_parent(&gated_session), None);
}

fn custom_tool_call(call_id: &str, input: &str, offset: u64, turn: Option<&str>) -> Value {
    let mut payload = serde_json::json!({
        "type": "custom_tool_call",
        "name": "exec",
        "call_id": call_id,
        "input": input,
    });
    if let Some(turn) = turn {
        payload["turn_id"] = serde_json::json!(turn);
    }
    serde_json::json!({
        "type": "response_item",
        "timestamp": timestamp(offset),
        "metadata": {},
        "payload": payload,
    })
}

fn completion_row_with_process(
    id: &str,
    started: u64,
    command: Option<&str>,
    output: &str,
    turn: Option<&str>,
    window: Option<&str>,
    process: Option<&str>,
) -> Value {
    let mut row = completion_row(id, started, command, output, turn, window);
    if let Some(process) = process {
        row["payload"]["item"]["process_id"] = serde_json::json!(process);
    }
    row
}

fn indexed_script_rows() -> Vec<Value> {
    let mut rows = vec![
        tool_call("call-raw", "echo raw", 0, Some("t1")),
        completion_row("cmd-raw", 100, Some("echo raw"), "", Some("t1"), None),
        custom_tool_call("call-js", "await eval(`echo alpha\\n`)", 200, Some("t1")),
        completion_row("cmd-js", 300, Some("echo alpha\n"), "", Some("t1"), None),
        custom_tool_call("call-tmpl", "eval(`echo ${name} done`)", 400, Some("t1")),
        completion_row("cmd-tmpl", 500, Some("echo beta done"), "", Some("t1"), None),
        custom_tool_call("call-long", "eval(`0123456789abcdef`)", 600, Some("t1")),
        completion_row(
            "cmd-long",
            700,
            Some("run 0123456789abcdef now"),
            "",
            Some("t1"),
            None,
        ),
        custom_tool_call("call-wrap", "eval(`hello inner`)", 800, Some("t1")),
        completion_row(
            "cmd-wrap",
            900,
            Some("@'\nhello inner\n'@"),
            "",
            Some("t1"),
            None,
        ),
        tool_call(
            "call-argv",
            r#"{"command":["bash","-c","echo argv"]}"#,
            1000,
            Some("t1"),
        ),
        completion_row("cmd-argv", 1100, Some("echo argv"), "", Some("t1"), None),
        custom_tool_call("call-unsup", "await eval(`\\u{ZZ}`)", 1200, Some("t1")),
        completion_row(
            "cmd-unsup",
            1300,
            Some("script-not-present"),
            "",
            Some("t1"),
            None,
        ),
        tool_call("call-out1", r#"{"cmd":"other1"}"#, 2000, Some("t1")),
        tool_output("call-out1", r#"{"text":"nested-output-match"}"#, 2050),
        completion_row(
            "cmd-out1",
            2100,
            Some("unrelated-one"),
            "nested-output-match",
            Some("t1"),
            None,
        ),
        tool_call("call-out2", r#"{"cmd":"other2"}"#, 2200, Some("t1")),
        tool_output(
            "call-out2",
            r#"["ignored",{"output":"array-output-match"}]"#,
            2300,
        ),
        completion_row(
            "cmd-out2",
            2400,
            Some("unrelated-two"),
            "array-output-match",
            Some("t1"),
            None,
        ),
    ];
    rows.extend(unrelated_rows());
    rows
}

#[test]
fn eager_and_optimized_match_for_indexed_script_and_output_evidence() {
    assert_rows_match(&indexed_script_rows(), "indexed-script-output", false);
    assert_rows_match(&indexed_script_rows(), "indexed-script-output-partial", true);
}

fn repeated_identity_rows() -> Vec<Value> {
    let mut rows = vec![
        custom_tool_call("call-dup-a", "eval(`echo dup`)", 4000, Some("t1")),
        custom_tool_call("call-dup-b", "eval(`echo dup`)", 4100, Some("t1")),
        completion_row("cmd-dup", 4200, Some("echo dup"), "", Some("t1"), None),
        tool_call("call-active-early", r#"{"cmd":"early"}"#, 3000, Some("t1")),
        tool_call("call-active-late", r#"{"cmd":"late"}"#, 3050, Some("t1")),
        tool_output("call-active-early", "active-output", 3100),
        completion_row(
            "cmd-active",
            3200,
            Some("active-script"),
            "active-output",
            Some("t1"),
            None,
        ),
        tool_output("call-active-late", "active-output", 3300),
        tool_output(
            "call-proc-a",
            r#"{"session_id":"9001"}"#,
            5050,
        ),
        tool_call("call-proc-a", r#"{"cmd":"one"}"#, 5000, Some("t1")),
        tool_call("call-proc-b", r#"{"cmd":"two"}"#, 5100, Some("t1")),
        tool_output("call-proc-b", "9001", 5150),
        completion_row_with_process(
            "cmd-proc-ambig",
            5200,
            Some("pcmd"),
            "",
            Some("t1"),
            None,
            Some("9001"),
        ),
        tool_call("call-proc-c", r#"{"cmd":"three"}"#, 5300, Some("t1")),
        tool_output(
            "call-proc-c",
            r#"{"session_id":"9002"}"#,
            5350,
        ),
        completion_row_with_process(
            "cmd-proc-unique",
            5400,
            Some("qcmd"),
            "",
            Some("t1"),
            None,
            Some("9002"),
        ),
        completion_row_with_process(
            "cmd-proc-missing",
            5500,
            Some("zcmd"),
            "",
            Some("t1"),
            None,
            Some("9999"),
        ),
        custom_tool_call("call-replace", "eval(`replace-script`)", 5900, Some("t1")),
        tool_output(
            "call-replace",
            r#"{"session_id":"7777"}"#,
            5950,
        ),
        completion_row(
            "cmd-replace",
            6000,
            Some("replace-script"),
            "",
            Some("t1"),
            None,
        ),
        completion_row_with_process(
            "cmd-replace",
            6100,
            Some("new-script"),
            "",
            Some("t1"),
            None,
            Some("7777"),
        ),
        tool_call("call-tie", "tie-script", 7000, Some("t1")),
        completion_row("cmd-tie", 7000, Some("tie-script"), "", Some("t1"), None),
        tool_call(
            "call-shared-a",
            r#"{"cmd":"shared-a"}"#,
            8000,
            Some("t1"),
        ),
        tool_call(
            "call-shared-b",
            r#"{"cmd":"shared-b"}"#,
            8100,
            Some("t1"),
        ),
        completion_row(
            "cmd-shared-ambig",
            8200,
            Some("shared-script"),
            "shared-output",
            Some("t1"),
            None,
        ),
        tool_output("call-shared-a", "shared-output", 8300),
        tool_output("call-shared-b", "shared-output", 8400),
        tool_call("call-shared-c", r#"{"cmd":"shared-c"}"#, 9000, Some("t1")),
        tool_output("call-shared-c", "shared-output", 9050),
        completion_row(
            "cmd-shared-unique",
            9100,
            Some("shared-script-two"),
            "shared-output",
            Some("t1"),
            None,
        ),
    ];
    rows.extend(unrelated_rows());
    rows
}

#[test]
fn eager_and_optimized_match_for_repeated_and_conflicting_candidates() {
    assert_rows_match(&repeated_identity_rows(), "repeated-identities", false);
    assert_rows_match(&repeated_identity_rows(), "repeated-identities-partial", true);
}

#[test]
fn eager_and_optimized_match_for_trailing_partial_line_finalization() {
    let mut eager = comparison_stream(true);
    let mut optimized = comparison_stream(false);
    let rows = lifecycle_rows();
    for row in &rows {
        let line = format!("{row}\n");
        eager.push(line.as_bytes());
        optimized.push(line.as_bytes());
    }
    let trailing = format!("{}", rows[0]);
    let (head, tail) = trailing.split_at(trailing.len() / 2);
    eager.push(head.as_bytes());
    optimized.push(head.as_bytes());
    assert_snapshot_matches(&eager, &optimized, "before partial line completion");
    eager.push(tail.as_bytes());
    optimized.push(tail.as_bytes());
    assert_snapshot_matches(&eager, &optimized, "after partial line completion");
    let eager_fp = fingerprint(&eager.finish());
    let optimized_fp = fingerprint(&optimized.finish());
    assert!(eager_fp == optimized_fp, "partial line finalization mismatch");
}

fn completed_explicit_parent_row(
    id: &str,
    started: u64,
    command: &str,
    output: &str,
    turn: &str,
    process: &str,
    parent_call_id: &str,
) -> Value {
    let mut row = completion_row_with_process(
        id,
        started,
        Some(command),
        output,
        Some(turn),
        None,
        Some(process),
    );
    row["payload"]["item"]["parent_call_id"] = serde_json::json!(parent_call_id);
    row
}

fn e1_window_adoption_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        tool_output("call-a", r#"{"session_id":"9001"}"#, 50),
        completion_row_with_process(
            "cmd-alpha",
            100,
            Some("alpha"),
            "",
            Some("t1"),
            Some("w1"),
            Some("9001"),
        ),
        serde_json::json!({
            "type": "token_usage_record",
            "timestamp": timestamp(150),
            "payload": {"window_id": "w2", "usage": {"input_tokens": 1}},
        }),
    ]
}

fn e1_compaction_window_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        tool_output("call-a", r#"{"session_id":"9001"}"#, 50),
        completion_row_with_process(
            "cmd-alpha",
            100,
            Some("alpha"),
            "",
            Some("t1"),
            Some("w1"),
            Some("9001"),
        ),
        serde_json::json!({
            "type": "compacted",
            "timestamp": timestamp(150),
            "payload": {
                "previous_window_id": "w1",
                "window_id": "w2",
                "replacement_history": [],
            },
        }),
    ]
}

fn e1_late_ambiguous_process_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        tool_output("call-a", r#"{"session_id":"9001"}"#, 50),
        completion_row_with_process(
            "cmd-alpha",
            100,
            Some("alpha"),
            "",
            Some("t1"),
            None,
            Some("9001"),
        ),
        tool_call("call-b", r#"{"cmd":"beta"}"#, 90, Some("t1")),
        tool_output("call-b", r#"{"session_id":"9001"}"#, 120),
    ]
}

fn inferred_then_recorded_then_ambiguous_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        completion_row_with_process(
            "cmd-alpha",
            100,
            Some("alpha"),
            "",
            Some("t1"),
            None,
            Some("9001"),
        ),
        tool_output("call-a", r#"{"session_id":"9001"}"#, 150),
        tool_call("call-b", r#"{"cmd":"beta"}"#, 90, Some("t1")),
        tool_output("call-b", r#"{"session_id":"9001"}"#, 200),
    ]
}

fn late_process_unique_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        completion_row_with_process(
            "cmd-late",
            100,
            Some("unmatched-script"),
            "",
            Some("t1"),
            None,
            Some("9001"),
        ),
        tool_output("call-a", r#"{"session_id":"9001"}"#, 150),
    ]
}

fn explicit_recorded_parent_precedence_rows() -> Vec<Value> {
    vec![
        tool_call("call-explicit", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        tool_call("call-process", r#"{"cmd":"beta"}"#, 10, Some("t1")),
        tool_output("call-process", r#"{"session_id":"9001"}"#, 50),
        completed_explicit_parent_row(
            "cmd-explicit",
            100,
            "unmatched-script",
            "",
            "t1",
            "9001",
            "call-explicit",
        ),
    ]
}

fn reused_call_id_rows() -> Vec<Value> {
    vec![
        tool_call("call-reused", r#"{"cmd":"one"}"#, 0, Some("t1")),
        tool_output_with_turn("call-reused", r#"{"session_id":"9001"}"#, 50, "t1"),
        tool_call("call-reused", r#"{"cmd":"two"}"#, 60, Some("t2")),
        tool_output_with_turn("call-reused", r#"{"session_id":"9002"}"#, 70, "t2"),
        completion_row_with_process(
            "cmd-reused",
            100,
            Some("unmatched-script"),
            "",
            Some("t2"),
            None,
            Some("9002"),
        ),
    ]
}

fn multiple_commands_same_tool_rows() -> Vec<Value> {
    vec![
        tool_call("call-shared", r#"{"cmd":"one"}"#, 0, Some("t1")),
        tool_output("call-shared", r#"{"session_id":"9001"}"#, 50),
        completion_row_with_process(
            "cmd-first",
            100,
            Some("script-one"),
            "",
            Some("t1"),
            None,
            Some("9001"),
        ),
        completion_row_with_process(
            "cmd-second",
            200,
            Some("script-two"),
            "",
            Some("t1"),
            None,
            Some("9001"),
        ),
    ]
}

fn finalized_ingestion_pair(rows: &[Value]) -> (Session, Session) {
    let mut incremental = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut hybrid = deferred_reader();
    for row in rows {
        let line = format!("{row}\n");
        incremental.push(line.as_bytes());
        hybrid.push(line.as_bytes());
    }
    (incremental.finish(), hybrid.finish())
}

fn deferred_reader() -> Ingestor {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    reader.set_policy(IngestionPolicy::CompleteRecording);
    reader
}

fn assert_deferred_matches_incremental(rows: &[Value], label: &str, partial: bool) {
    let mut incremental = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut deferred = deferred_reader();
    for (index, row) in rows.iter().enumerate() {
        let line = format!("{row}\n");
        if partial {
            for chunk in line.as_bytes().chunks(5) {
                incremental.push(chunk);
                deferred.push(chunk);
            }
        } else {
            incremental.push(line.as_bytes());
            deferred.push(line.as_bytes());
        }
        if index == 0 {
            let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = deferred.snapshot();
            }));
            assert!(
                guarded.is_err(),
                "complete ingestion exposed an intermediate snapshot at {label}"
            );
        }
    }
    let incremental = incremental.finish();
    let deferred = deferred.finish();
    assert_eq!(
        full_fingerprint(&incremental),
        full_fingerprint(&deferred),
        "deferred/incremental mismatch at {label}"
    );
}

#[test]
fn deferred_and_incremental_match_on_fixtures() {
    for file in [
        "codex.jsonl",
        "greeting-codex.jsonl",
        "window.jsonl",
        "context-window.jsonl",
    ] {
        let rows = fixture_rows(file);
        assert_deferred_matches_incremental(&rows, file, false);
    }
}

#[test]
fn deferred_and_incremental_match_repeated_identities_and_scripts() {
    assert_deferred_matches_incremental(&repeated_identity_rows(), "repeated-identities", false);
    assert_deferred_matches_incremental(&indexed_script_rows(), "indexed-scripts", false);
}

#[test]
fn deferred_and_incremental_match_late_results_and_turn_transitions() {
    assert_deferred_matches_incremental(&lifecycle_rows(), "late-results", false);
    assert_deferred_matches_incremental(&turn_fallback_rows(), "turn-fallback", false);
    let rows = usage_window_rows();
    assert_deferred_matches_incremental(&rows, "usage-window", false);
    let rows = round_window_rows();
    assert_deferred_matches_incremental(&rows, "compaction-window", false);
}

#[test]
fn deferred_and_incremental_match_compaction_and_partial_records() {
    let rows = compaction_rows();
    assert_deferred_matches_incremental(&rows, "compaction", false);
    assert_deferred_matches_incremental(&rows, "compaction-partial", true);
}

#[test]
fn deferred_ingestion_finalizes_trailing_partial_line() {
    let rows = lifecycle_rows();
    let mut incremental = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut deferred = deferred_reader();
    for row in &rows {
        let line = format!("{row}\n");
        incremental.push(line.as_bytes());
        deferred.push(line.as_bytes());
    }
    let trailing = format!("{}", rows[0]);
    let (head, tail) = trailing.split_at(trailing.len() / 2);
    incremental.push(head.as_bytes());
    deferred.push(head.as_bytes());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = deferred.snapshot();
    }))
    .is_err());
    incremental.push(tail.as_bytes());
    deferred.push(tail.as_bytes());
    let incremental = incremental.finish();
    let deferred = deferred.finish();
    assert_eq!(
        full_fingerprint(&incremental),
        full_fingerprint(&deferred),
        "trailing partial line finalization mismatch"
    );
}

#[test]
fn hybrid_e1_window_adoption_retains_process_recorded_parent() {
    let rows = e1_window_adoption_rows();
    assert_deferred_matches_incremental(&rows, "e1-window-adoption", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tool = tool_activity_id(&incremental);
    let expected = Some((tool, Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_e1_compaction_window_retains_process_recorded_parent() {
    let rows = e1_compaction_window_rows();
    assert_deferred_matches_incremental(&rows, "e1-compaction-window", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tool = tool_activity_id(&incremental);
    let expected = Some((tool, Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_e1_late_ambiguity_retains_process_recorded_parent() {
    let rows = e1_late_ambiguous_process_rows();
    assert_deferred_matches_incremental(&rows, "e1-late-ambiguity", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tool = tool_activity_id(&incremental);
    let expected = Some((tool, Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_inferred_upgrades_to_recorded_then_survives_ambiguity() {
    let rows = inferred_then_recorded_then_ambiguous_rows();
    let mut incremental =
        Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut hybrid = deferred_reader();
    for (index, row) in rows.iter().enumerate() {
        let line = format!("{row}\n");
        incremental.push(line.as_bytes());
        hybrid.push(line.as_bytes());
        if index == 0 {
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = hybrid.snapshot();
            }))
            .is_err());
        }
        if index == 1 {
            let tool = tool_activity_id(incremental.snapshot());
            assert_eq!(
                command_parent(incremental.snapshot()),
                Some((tool, Evidence::Inferred))
            );
        }
        if index == 2 {
            let tool = tool_activity_id(incremental.snapshot());
            assert_eq!(
                command_parent(incremental.snapshot()),
                Some((tool, Evidence::Recorded))
            );
        }
        if index == 4 {
            let tool = tool_activity_id(incremental.snapshot());
            let expected = Some((tool, Evidence::Recorded));
            assert_eq!(command_parent(incremental.snapshot()), expected);
        }
    }
    let incremental = incremental.finish();
    let hybrid = hybrid.finish();
    let tool = tool_activity_id(&incremental);
    let expected = Some((tool, Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_late_process_evidence_becomes_unique_recorded() {
    let rows = late_process_unique_rows();
    assert_deferred_matches_incremental(&rows, "late-process-unique", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tool = tool_activity_id(&incremental);
    let expected = Some((tool, Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_explicit_recorded_parent_takes_precedence() {
    let rows = explicit_recorded_parent_precedence_rows();
    assert_deferred_matches_incremental(&rows, "explicit-recorded-precedence", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tools = tool_activity_ids(&incremental);
    let expected = Some((tools[0].clone(), Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_reused_call_ids_match_incremental_process_identity() {
    let rows = reused_call_id_rows();
    assert_deferred_matches_incremental(&rows, "reused-call-id", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tools = tool_activity_ids(&incremental);
    assert_eq!(tools.len(), 2);
    let expected = Some((tools[1].clone(), Evidence::Recorded));
    assert_eq!(command_parent(&incremental), expected);
    assert_eq!(command_parent(&hybrid), expected);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

#[test]
fn hybrid_multiple_commands_match_same_process_tool() {
    let rows = multiple_commands_same_tool_rows();
    assert_deferred_matches_incremental(&rows, "multiple-commands-same-tool", false);
    let (incremental, hybrid) = finalized_ingestion_pair(&rows);
    let tool = tool_activity_id(&incremental);
    let expected = Some((tool, Evidence::Recorded));
    let incremental_parents = command_parents(&incremental);
    let hybrid_parents = command_parents(&hybrid);
    assert_eq!(incremental_parents.len(), 2);
    assert_eq!(incremental_parents, vec![expected.clone(), expected.clone()]);
    assert_eq!(hybrid_parents, incremental_parents);
    assert_eq!(full_fingerprint(&incremental), full_fingerprint(&hybrid));
}

fn usage_window_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        completion_row("cmd-alpha", 100, Some("alpha"), "", Some("t1"), Some("w1")),
        serde_json::json!({
            "type": "token_usage_record",
            "timestamp": timestamp(150),
            "payload": {"window_id": "w2", "usage": {"input_tokens": 1}},
        }),
        serde_json::json!({
            "type": "event_msg",
            "timestamp": timestamp(200),
            "payload": {
                "type": "token_count",
                "info": {"last_token_usage": {"input_tokens": 1}},
            },
        }),
    ]
}

fn round_window_rows() -> Vec<Value> {
    vec![
        serde_json::json!({
            "type": "compacted",
            "timestamp": timestamp(0),
            "payload": {"previous_window_id": "w0", "replacement_history": []},
        }),
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 100, Some("t1")),
        completion_row("cmd-alpha", 200, Some("alpha"), "", Some("t1"), Some("w1")),
        serde_json::json!({
            "type": "token_usage_record",
            "timestamp": timestamp(250),
            "payload": {"window_id": "w2", "usage": {"input_tokens": 1}},
        }),
    ]
}

fn late_result_link_rows() -> Vec<Value> {
    vec![
        tool_call("call-a", r#"{"cmd":"one"}"#, 0, Some("t1")),
        tool_call("call-b", r#"{"cmd":"two"}"#, 10, Some("t1")),
        completion_row(
            "cmd-late",
            100,
            Some("unmatched-script"),
            "shared-late",
            Some("t1"),
            None,
        ),
        tool_output("call-a", "shared-late", 200),
        tool_output("call-b", "shared-late", 210),
    ]
}

#[test]
fn default_incremental_snapshots_track_late_result_associations() {
    let rows = late_result_link_rows();
    let mut live = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut deferred = deferred_reader();
    for row in &rows[..3] {
        let line = format!("{row}\n");
        live.push(line.as_bytes());
        deferred.push(line.as_bytes());
    }
    assert_eq!(command_parent(live.snapshot()), None);
    let first_tool = tool_activity_id(live.snapshot());

    live.push(format!("{}\n", rows[3]).as_bytes());
    deferred.push(format!("{}\n", rows[3]).as_bytes());
    assert_eq!(
        command_parent(live.snapshot()),
        Some((first_tool, Evidence::Inferred)),
        "late result must attach an intermediate inferred parent"
    );

    live.push(format!("{}\n", rows[4]).as_bytes());
    deferred.push(format!("{}\n", rows[4]).as_bytes());
    assert_eq!(
        command_parent(live.snapshot()),
        None,
        "competing late result must revoke the intermediate inferred parent"
    );

    let live = live.finish();
    let deferred = deferred.finish();
    assert_eq!(full_fingerprint(&live), full_fingerprint(&deferred));
}

#[test]
fn default_ingestion_policy_is_incremental_with_command_links() {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let rows = vec![
        tool_call("call-a", r#"{"cmd":"alpha"}"#, 0, Some("t1")),
        completion_row("cmd-alpha", 100, Some("alpha"), "", Some("t1"), None),
    ];
    for row in &rows {
        reader.push(format!("{row}\n").as_bytes());
    }
    assert_eq!(
        command_parent(reader.snapshot()),
        Some((tool_activity_id(reader.snapshot()), Evidence::Inferred))
    );
}

#[test]
#[ignore = "requires GEVH_Q4P6_REFERENCE_DIR; deferred/incremental reference equivalence"]
fn q4p6_deferred_matches_incremental_on_references() {
    let reference_dir = PathBuf::from(
        std::env::var_os("GEVH_Q4P6_REFERENCE_DIR").expect("GEVH_Q4P6_REFERENCE_DIR"),
    );
    let mut files: Vec<PathBuf> = [
        "reference-45-round.jsonl",
        "session-946aaba0d8bc.jsonl",
        "reference-large-5afd.jsonl",
        "prefix-25.jsonl",
        "prefix-50.jsonl",
        "prefix-75.jsonl",
        "prefix-100.jsonl",
    ]
    .into_iter()
    .map(|file| reference_dir.join(file))
    .collect();
    if let Some(prefix_dir) = std::env::var_os("GEVH_Q4P6_PREFIX_535_DIR") {
        let prefix_dir = PathBuf::from(prefix_dir);
        for percent in [10, 25, 50, 75] {
            files.push(prefix_dir.join(format!("large-{percent}.jsonl")));
        }
    }
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        let mut incremental = Ingestor::new("codex", &path).unwrap();
        incremental.push(&bytes);
        let incremental = incremental.finish();
        let mut deferred = Ingestor::new_complete("codex", &path).unwrap();
        deferred.push(&bytes);
        let deferred = deferred.finish();
        assert_eq!(
            full_fingerprint(&incremental),
            full_fingerprint(&deferred),
            "deferred/incremental mismatch at {}",
            path.display()
        );
    }
}

#[test]
#[ignore = "requires GEVH_Q4P2_REFERENCE_DIR; representative eager/optimized reference checkpoints"]
fn q4p2_eager_matches_optimized_on_reference_checkpoints() {
    let reference_dir = std::path::PathBuf::from(
        std::env::var_os("GEVH_Q4P2_REFERENCE_DIR").expect("GEVH_Q4P2_REFERENCE_DIR"),
    );
    let mut checked = 0usize;
    for file in ["reference-45-round.jsonl", "session-946aaba0d8bc.jsonl"] {
        let path = reference_dir.join(file);
        let bytes = std::fs::read(&path).unwrap();
        let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
        let mut eager = Ingestor::new("codex", &path).unwrap();
        let mut optimized = Ingestor::new("codex", &path).unwrap();
        eager.set_eager_reconciliation(true);
        optimized.set_eager_reconciliation(false);
        for (index, line) in lines.iter().enumerate() {
            eager.push(line);
            optimized.push(line);
            if (index + 1) % 200 == 0 || index + 1 == lines.len() {
                assert_snapshot_matches(
                    &eager,
                    &optimized,
                    &format!("{file} prefix {}", index + 1),
                );
                checked += 1;
            }
        }
        let eager_fp = fingerprint(&eager.finish());
        let optimized_fp = fingerprint(&optimized.finish());
        assert!(eager_fp == optimized_fp, "{file} finalized mismatch");
        checked += 1;
    }
    println!("checked {checked} reference snapshots");
}
