use super::super::playback::Playback;
use super::*;
use crate::session::{
    import, ApprovalState, Ingestor, OperationArguments, OperationIdentity, OperationKind,
    QuestionState, Session,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

fn load(adapter: &str, file: &str) -> Session {
    import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
}

fn codex_rows(rows: &[Value]) -> Session {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut bytes = String::new();
    for row in rows {
        bytes.push_str(&row.to_string());
        bytes.push('\n');
    }
    reader.push(bytes.as_bytes());
    reader.finish()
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

fn sleep_wakeup_rows() -> Vec<Value> {
    vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "start"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r1","content":"working"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"r1","call_id":"call-sleep","name":"sleep","arguments":"{\"duration_ms\":20000}"}}),
        usage("r1", 100, 20),
        json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"function_call_output","call_id":"call-sleep","output":"Wall time: 20.000 seconds\nSleep completed."}}),
        usage("r2", 1, 1),
        user(5, "steer next"),
        assistant(6, 5, "r3", "answer after steering"),
        usage("r3", 120, 10),
        assistant(7, 6, "r4", "answer after retained steering"),
        usage("r4", 130, 12),
    ]
}

fn content_text(message: &TurnMessage<'_>) -> String {
    message
        .content()
        .map(|value| value.to_string())
        .unwrap_or_default()
}

fn fingerprint(session: &Session) -> String {
    let access = session.access();
    let turns: Vec<_> = access
        .turns()
        .map(|turn| {
            (
                turn.id().to_owned(),
                turn.number(),
                turn.state(),
                turn.round_ids().map(str::to_owned).collect::<Vec<_>>(),
                turn.initial_request().map(|m| {
                    (
                        m.activity_id().map(str::to_owned),
                        m.round_id().map(str::to_owned),
                        m.line(),
                        m.evidence(),
                        content_text(&m),
                    )
                }),
                turn.steering()
                    .map(|m| {
                        (
                            m.activity_id().map(str::to_owned),
                            m.round_id().map(str::to_owned),
                            m.line(),
                            m.round_evidence(),
                            content_text(&m),
                        )
                    })
                    .collect::<Vec<_>>(),
                turn.executions()
                    .map(|e| e.id().to_owned())
                    .collect::<Vec<_>>(),
                turn.usage_summary(),
            )
        })
        .collect();
    let rounds: Vec<_> = access
        .rounds()
        .map(|round| {
            (
                round.id().to_owned(),
                round.number(),
                round.turn().map(str::to_owned),
                round
                    .executions()
                    .map(|execution| execution.id().to_owned())
                    .collect::<Vec<_>>(),
                round
                    .input_activities()
                    .map(|activity| activity.id().to_owned())
                    .collect::<Vec<_>>(),
                round
                    .output_activities()
                    .map(|activity| activity.id().to_owned())
                    .collect::<Vec<_>>(),
                round.has_outputs(),
                round.usage_summary(),
            )
        })
        .collect();
    let executions: Vec<_> = access
        .executions()
        .map(|execution| {
            (
                execution.id().to_owned(),
                execution.round_id().map(str::to_owned),
                execution.evidence(),
                execution
                    .commands_with_evidence()
                    .map(|(command, evidence)| (command.id().to_owned(), evidence))
                    .collect::<Vec<_>>(),
                execution.status(),
                operation_fingerprint(&execution),
            )
        })
        .collect();
    let unassociated: Vec<_> = access
        .unassociated_activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    let ambiguous: Vec<_> = access
        .ambiguous_activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    format!("{turns:?}|{rounds:?}|{executions:?}|{unassociated:?}|{ambiguous:?}")
}

fn unsupported_fields(args: &OperationArguments) -> Vec<(String, String)> {
    args.unsupported_fields()
        .map(|(key, raw)| (key.to_owned(), raw.to_owned()))
        .collect()
}

fn operation_fingerprint(execution: &ExecutionResource<'_>) -> String {
    let mut out = format!(
        "wrapper={:?};",
        execution.wrapper().map(|wrapper| (
            wrapper.status(),
            wrapper.duration(),
            wrapper.evidence(),
            wrapper.text().map(str::to_owned),
        ))
    );
    for operation in execution.operations() {
        out.push_str(&format!("{}:{:?};", operation.index(), operation.kind()));
        if let Some(command) = operation.command() {
            out.push_str(&format!(
                "command script={:?} recorded={:?} recovered={} cwd={:?} status={:?} exit={:?} duration={:?} yielded={} session={:?} process={:?} native={:?} args={:?} unsupported={:?} approval={:?} result={:?};",
                command.script(),
                command.recorded_script(),
                command.is_recovered_native(),
                command.cwd(),
                command.status(),
                command.exit_code(),
                command
                    .duration()
                    .map(|(duration, source)| (duration.as_nanos(), source)),
                command.yielded(),
                command.session_id(),
                command.process_id(),
                command.native().map(|activity| activity.id().to_owned()),
                command.arguments().raw(),
                unsupported_fields(command.arguments()),
                command.approval().map(|approval| (
                    approval.permissions().map(str::to_owned),
                    approval.justification().map(str::to_owned),
                    approval.state(),
                    approval.granted(),
                    approval.evidence(),
                    approval.decision_evidence(),
                )),
                command.result().map(|result| (
                    result.text(),
                    result.exit_code(),
                    result.session_id(),
                    result.output(),
                    result.wall_time_seconds(),
                    result.evidence(),
                )),
            ));
        }
        if let Some(poll) = operation.poll() {
            out.push_str(&format!(
                "poll kind={:?} session={:?} cell={:?} chars={:?} terminate={:?} referenced={:?} process={:?} args={:?} unsupported={:?} result={:?};",
                poll.kind(),
                poll.session_id(),
                poll.cell_id(),
                poll.chars(),
                poll.terminate(),
                poll.referenced_command().map(|activity| activity.id().to_owned()),
                poll.referenced_process_id(),
                poll.arguments().raw(),
                unsupported_fields(poll.arguments()),
                poll.result().map(|result| (
                    result.text(),
                    result.exit_code(),
                    result.session_id(),
                    result.output(),
                    result.wall_time_seconds(),
                    result.evidence(),
                )),
            ));
        }
        if let Some(question) = operation.question() {
            out.push_str(&format!(
                "question questions={:?} state={:?} accepted={:?} answer={:?} args={:?} unsupported={:?} result={:?};",
                question.questions(),
                question.state(),
                question.accepted(),
                question.answer(),
                question.arguments().raw(),
                unsupported_fields(question.arguments()),
                question
                    .result()
                    .map(|result| (result.text(), result.value(), result.evidence())),
            ));
        }
        if let Some(approval) = operation.approval() {
            out.push_str(&format!(
                "approval permissions={:?} justification={:?} state={:?} requested={} granted={:?} evidence={:?} decision={:?};",
                approval.permissions(),
                approval.justification(),
                approval.state(),
                approval.requested(),
                approval.granted(),
                approval.evidence(),
                approval.decision_evidence(),
            ));
        }
        if let Some(sleep) = operation.sleep() {
            out.push_str(&format!(
                "sleep duration_ms={:?} completed={:?} args={:?} unsupported={:?} result={:?};",
                sleep.duration_ms(),
                sleep.completed(),
                sleep.arguments().raw(),
                unsupported_fields(sleep.arguments()),
                sleep.result().map(|result| (
                    result.text(),
                    result.wall_time_seconds(),
                    result.evidence()
                )),
            ));
        }
        if let Some(write) = operation.write() {
            out.push_str(&format!(
                "write label={:?} path={:?} body={:?} args={:?} unsupported={:?} result={:?};",
                write.label(),
                write.path(),
                write.body(),
                write.arguments().raw(),
                unsupported_fields(write.arguments()),
                write
                    .result()
                    .map(|result| (result.text(), result.evidence())),
            ));
        }
        if let Some(generic) = operation.generic() {
            out.push_str(&format!(
                "generic name={:?} args={:?} value={:?} unsupported={:?} results={:?};",
                generic.name(),
                generic.raw_arguments(),
                generic.arguments().value(),
                unsupported_fields(generic.arguments()),
                generic
                    .results()
                    .iter()
                    .map(|result| (result.text(), result.value(), result.evidence(),))
                    .collect::<Vec<_>>(),
            ));
        }
        if let Some(unsupported) = operation.unsupported() {
            out.push_str(&format!(
                "unsupported raw={:?} reason={:?};",
                unsupported.raw(),
                unsupported.reason(),
            ));
        }
    }
    out.push_str(&format!(
        "unresolved={:?};",
        execution
            .unresolved_results()
            .iter()
            .map(|result| (
                result.text(),
                result.exit_code(),
                result.session_id(),
                result.output(),
                result.wall_time_seconds(),
                result.evidence(),
            ))
            .collect::<Vec<_>>()
    ));
    out
}

#[test]
fn greeting_has_one_turn_one_round_and_zero_executions() {
    let session = load("codex", "greeting-codex.jsonl");
    let access = session.access();
    assert_eq!(access.info().turn_count, 1);
    assert_eq!(access.info().round_count, 1);
    assert_eq!(access.info().execution_count, 0);

    let turns: Vec<_> = access.turns().collect();
    assert_eq!(turns.len(), 1);
    let turn = turns[0];
    assert_eq!(turn.id(), "turn-greet");
    assert_eq!(turn.number(), 1);
    assert_eq!(turn.state(), TurnState::Open);
    assert!(turn.is_open());
    assert!(turn.duration().is_none());
    assert_eq!(turn.observations().len(), 1);
    assert_eq!(turn.observations()[0].event, "task_started");

    let rounds: Vec<_> = turn.rounds().collect();
    assert_eq!(rounds.len(), 1);
    assert_eq!(rounds[0].id(), access.rounds().next().unwrap().id());
    assert_eq!(rounds[0].number(), 1);
    assert_eq!(rounds[0].parent_turn().unwrap().id(), turn.id());
    assert_eq!(rounds[0].turn(), Some("turn-greet"));
    assert_eq!(rounds[0].outputs().count(), 1);
    assert_eq!(rounds[0].executions().count(), 0);
    assert_eq!(rounds[0].output_activities().count(), 1);
    let output_activity = rounds[0].output_activities().next().unwrap();
    assert_eq!(output_activity.owner_round_id(), Some(rounds[0].id()));
    assert_eq!(
        access
            .activity(output_activity.id())
            .unwrap()
            .owner_round()
            .unwrap()
            .id(),
        rounds[0].id()
    );

    let initial = turn.initial_request().expect("actual user request");
    assert!(content_text(&initial).contains("hi"));
    assert!(!content_text(&initial).contains("AGENTS.md"));
    assert_eq!(initial.round_id(), Some(rounds[0].id()));
    assert_eq!(initial.round_evidence(), Evidence::Inferred);
    assert_eq!(turn.steering().count(), 0);
    assert_eq!(turn.executions().count(), 0);
    assert!(access.executions().next().is_none());
    assert!(access.unassociated_activities().next().is_none());
    assert!(access.ambiguous_activities().next().is_none());

    let summary = turn.usage().expect("one recorded usage");
    assert_eq!(summary.rounds_total, 1);
    assert_eq!(summary.rounds_with_usage, 1);
    assert_eq!(summary.rounds_missing_usage, 0);
    assert!(!summary.partial);
    assert!(summary.is_complete());
    assert_eq!(summary.input, Some(2500));
    assert_eq!(summary.output, Some(12));
    assert_eq!(summary.total, Some(2512));
}

#[test]
fn codex_multi_round_fixture_keeps_rounds_executions_and_usage_once() {
    let session = load("codex", "codex.jsonl");
    let access = session.access();
    let turns: Vec<_> = access.turns().collect();
    assert_eq!(turns.len(), 1);
    let turn = turns[0];
    assert_eq!(turn.state(), TurnState::Completed);
    assert_eq!(turn.rounds().count(), 42);
    assert_eq!(access.rounds().count(), 42);
    assert_eq!(access.executions().count(), 41);
    assert_eq!(turn.executions().count(), 41);
    assert!(access
        .executions()
        .all(|execution| execution.round_id().is_some()));
    assert!(access.executions().all(|execution| execution
        .commands()
        .all(|command| command.kind() == &Kind::Command)));

    let summary = turn.usage().unwrap();
    assert_eq!(summary.rounds_total, 42);
    assert_eq!(summary.rounds_with_usage, 42);
    assert_eq!(summary.rounds_missing_usage, 0);
    assert!(!summary.partial);
    let mut expected = Tokens::default();
    for round in access.rounds() {
        let tokens = round.usage().unwrap();
        expected.input = Some(expected.input.unwrap_or(0) + tokens.input.unwrap());
        expected.output = Some(expected.output.unwrap_or(0) + tokens.output.unwrap());
        expected.cached_input =
            Some(expected.cached_input.unwrap_or(0) + tokens.cached_input.unwrap());
        expected.cache_write =
            Some(expected.cache_write.unwrap_or(0) + tokens.cache_write.unwrap());
        expected.reasoning = Some(expected.reasoning.unwrap_or(0) + tokens.reasoning.unwrap());
        expected.total = Some(expected.total.unwrap_or(0) + tokens.total.unwrap());
    }
    assert_eq!(summary.tokens(), expected);
    assert_eq!(access.usage().unwrap(), summary);
    assert_eq!(access.usage_summary(), summary);
}

#[test]
fn gev_need_retrieval_is_an_execution_owned_by_its_request_round() {
    let session = load("gev", "gev/need/events.jsonl");
    let access = session.access();
    let turns: Vec<_> = access.turns().collect();
    assert_eq!(turns.len(), 1);
    let turn = turns[0];
    assert_eq!(turn.id(), "1");
    assert_eq!(turn.state(), TurnState::Completed);
    assert_eq!(turn.rounds().count(), 2);
    assert_eq!(
        turn.duration(),
        Some((Duration::from_millis(12), DurationSource::Recorded))
    );
    assert_eq!(turn.initial_request().unwrap().activity_id(), None);
    assert_eq!(
        turn.initial_request().unwrap().round_id(),
        Some(access.rounds().next().unwrap().id())
    );
    assert!(content_text(&turn.initial_request().unwrap()).contains("retrieve fixture"));
    assert_eq!(turn.steering().count(), 0);

    let executions: Vec<_> = access.executions().collect();
    assert_eq!(executions.len(), 1);
    let execution = executions[0];
    assert_eq!(execution.kind(), &Kind::Retrieval);
    assert_eq!(execution.invocation_id().as_deref(), Some("1"));
    assert_eq!(execution.retrieval_id().as_deref(), Some("1"));
    assert_eq!(execution.evidence(), Evidence::Recorded);
    assert_eq!(execution.invocation_evidence(), Evidence::Recorded);
    assert_eq!(execution.result_evidence(), Some(Evidence::Recorded));
    assert!(execution.result().is_some());
    assert_eq!(execution.commands().count(), 0);
    assert_eq!(execution.status(), Status::Unknown);
    let round1 = access.rounds().next().unwrap();
    let round2 = access.rounds().nth(1).unwrap();
    assert_eq!(execution.round_id(), Some(round1.id()));
    assert_eq!(round1.executions().count(), 1);
    assert_eq!(round2.executions().count(), 0);
    // Nothing is duplicated into the second round when the fetched result is
    // consumed as a later input.
    assert_eq!(execution.round().unwrap().id(), round1.id());
    assert_eq!(access.unassociated_activities().count(), 0);
    let summary = access.usage_summary();
    assert_eq!(summary.rounds_total, 2);
    assert_eq!(summary.rounds_with_usage, 0);
    assert_eq!(summary.rounds_missing_usage, 2);
    assert!(summary.partial);
    assert!(!summary.is_available());
    assert!(access.usage().is_none());
}

#[test]
fn multiple_turns_steering_interruption_failure_and_open_states() {
    let rows = [
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.000Z","payload":{"type":"task_started","turn_id":"turn-a"}}),
        user(1, "first request"),
        assistant(2, 1, "r1", "first partial"),
        user(3, "steer this"),
        assistant(4, 3, "r2", "first done"),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:02.000Z","payload":{"type":"turn_aborted","turn_id":"turn-a"}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:03.000Z","payload":{"type":"task_started","turn_id":"turn-b"}}),
        user(5, "second request"),
        assistant(6, 5, "r3", "second answer"),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"task_complete","turn_id":"turn-b","duration_ms":500}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:05.000Z","payload":{"type":"task_started","turn_id":"turn-c"}}),
        user(7, "third request"),
        assistant(8, 7, "r4", "third answer"),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:06.000Z","payload":{"type":"task_complete","turn_id":"turn-c","outcome":"failed"}}),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let turns: Vec<_> = access.turns().collect();
    assert_eq!(
        turns.iter().map(|turn| turn.id()).collect::<Vec<_>>(),
        ["turn-a", "turn-b", "turn-c"]
    );
    assert_eq!(
        turns.iter().map(|turn| turn.number()).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(turns[0].state(), TurnState::Interrupted);
    assert_eq!(turns[1].state(), TurnState::Completed);
    assert_eq!(turns[2].state(), TurnState::Failed);
    assert_eq!(
        turns[0].duration().map(|(d, _)| d),
        Some(Duration::from_secs(2))
    );
    assert_eq!(
        turns[1].duration(),
        Some((Duration::from_millis(500), DurationSource::Recorded))
    );
    assert_eq!(
        turns[2].duration().map(|(d, _)| d),
        Some(Duration::from_secs(1))
    );

    let a_rounds: Vec<_> = turns[0].rounds().collect();
    assert_eq!(a_rounds.len(), 2);
    assert_eq!(
        turns[0].initial_request().unwrap().round_id(),
        Some(a_rounds[0].id())
    );
    let steering: Vec<_> = turns[0].steering().collect();
    assert_eq!(steering.len(), 1);
    assert!(content_text(&steering[0]).contains("steer this"));
    assert_eq!(steering[0].round_id(), Some(a_rounds[1].id()));
    assert_eq!(steering[0].round_evidence(), Evidence::Inferred);
    assert_eq!(
        turns[1].initial_request().unwrap().round_id(),
        Some(turns[1].rounds().next().unwrap().id())
    );
    assert_eq!(turns[1].steering().count(), 0);
    assert_eq!(turns[2].state(), TurnState::Failed);

    // The previous answer sampled into the next round stays owned by the
    // producing round, while the new answer is owned by the next round.
    let first_outputs: Vec<_> = a_rounds[0].output_activities().collect();
    let second_outputs: Vec<_> = a_rounds[1].output_activities().collect();
    assert_eq!(first_outputs.len(), 1);
    assert_eq!(second_outputs.len(), 1);
    assert_ne!(first_outputs[0].id(), second_outputs[0].id());
    assert_eq!(first_outputs[0].owner_round_id(), Some(a_rounds[0].id()));
    assert_eq!(second_outputs[0].owner_round_id(), Some(a_rounds[1].id()));
    assert!(!a_rounds[1]
        .output_activities()
        .any(|activity| activity.id() == first_outputs[0].id()));
    assert!(a_rounds[1].inputs().any(|occurrence| {
        occurrence.content_id()
            == first_outputs[0]
                .details()
                .last()
                .and_then(|o| o.content_id.as_deref())
    }));
    assert!(a_rounds[1]
        .input_activities()
        .any(|activity| activity.id() == steering[0].activity_id().unwrap()));

    // A turn with no terminal event is open.
    let open = codex_rows(&[
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"open-turn"}}),
        user(1, "still working"),
        assistant(2, 1, "open-round", "waiting"),
    ]);
    let open_access = open.access();
    let open_turn = open_access.turn("open-turn").unwrap();
    assert_eq!(open_turn.state(), TurnState::Open);
    assert!(open_turn.duration().is_none());
    assert_eq!(
        open_turn.initial_request().unwrap().round_id(),
        Some(open_access.rounds().next().unwrap().id())
    );
}

fn exec_call(offset: u64, call: &str, script: &str) -> Value {
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "response_item",
        "payload": {
            "type": "custom_tool_call",
            "turn_id": "t1",
            "name": "exec",
            "call_id": call,
            "input": format!("await eval(load(''))(`{script}`)")
        }
    })
}

fn exec_result(offset: u64, call: &str, output: &str) -> Value {
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "response_item",
        "payload": {
            "type": "custom_tool_call_output",
            "turn_id": "t1",
            "call_id": call,
            "output": output
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn command_row(
    offset: u64,
    id: &str,
    script: &str,
    started: u64,
    completed: u64,
    status: &str,
    exit: i64,
    output: &str,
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
                "status": status,
                "exit_code": exit,
                "aggregated_output": output,
                "durationMs": completed - started
            }
        }
    })
}

#[test]
fn parallel_tool_calls_stay_independent_executions_in_order() {
    let rows = [
        user(1, "run both"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"parallel","call_id":"x","name":"alpha","arguments":"{}"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"parallel","call_id":"y","name":"beta","arguments":"{}"}}),
        usage("parallel", 3, 4),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let round = access.rounds().next().unwrap();
    let executions: Vec<_> = round.executions().collect();
    assert_eq!(executions.len(), 2);
    assert_eq!(executions[0].kind(), &Kind::Tool);
    assert_eq!(executions[1].kind(), &Kind::Tool);
    assert_ne!(executions[0].id(), executions[1].id());
    assert_eq!(executions[0].call_id().as_deref(), Some("x"));
    assert_eq!(executions[1].call_id().as_deref(), Some("y"));
    assert_eq!(
        executions.iter().map(|e| e.round_id()).collect::<Vec<_>>(),
        [Some(round.id()), Some(round.id())]
    );
    assert_eq!(access.executions().count(), 2);
    assert_eq!(
        access.execution(executions[1].id()).unwrap().id(),
        executions[1].id()
    );
    assert!(access.execution(&session.activities[0].id).is_none());
    assert_eq!(access.execution_at(1).unwrap().id(), executions[1].id());
}

#[test]
fn multiple_commands_within_one_invocation_remain_subordinate() {
    let rows = [
        exec_call(1, "call-a", "echo twice"),
        command_row(2, "exec-1", "echo twice", 1050, 1150, "completed", 0, "one"),
        command_row(3, "exec-2", "echo twice", 1060, 1160, "completed", 0, "two"),
        command_row(
            4,
            "exec-3",
            "diff unrelated",
            1250,
            1350,
            "completed",
            0,
            "x",
        ),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let execution = access.executions().next().unwrap();
    let commands: Vec<_> = execution.commands_with_evidence().collect();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].0.kind(), &Kind::Command);
    assert_eq!(commands[0].1, Evidence::Inferred);
    assert_eq!(commands[1].1, Evidence::Inferred);
    assert!(commands
        .iter()
        .all(|(command, _)| command.status() == Status::Completed));
    assert_eq!(execution.command_ids().count(), 2);
    assert_eq!(access.executions().count(), 1);
    let unlinked = access
        .activities()
        .filter(|activity| activity.kind() == &Kind::Command)
        .find(|activity| activity.id() != commands[0].0.id() && activity.id() != commands[1].0.id())
        .unwrap();
    assert!(!access
        .unassociated_activities()
        .any(|activity| activity.id() == unlinked.id()));
    assert!(access
        .turn("t1")
        .unwrap()
        .activities()
        .any(|activity| activity.id() == unlinked.id()));
    assert!(unlinked.owner_round_id().is_none());
    assert!(unlinked.owner_turn_id() == Some("t1"));
    assert!(access.ambiguous_activities().next().is_none());
    let turn = access.turn("t1").unwrap();
    assert_eq!(turn.round_count(), 1);
    assert_eq!(turn.execution_count(), 1);
    assert_eq!(turn.command_count(), 2);
}

#[test]
fn late_command_completions_stay_under_their_originating_invocation() {
    let rows = vec![
        exec_call(1, "call-a", "echo A"),
        exec_result(
            2,
            "call-a",
            "Script running with cell ID g1:2\nWall time 0.0 seconds\nOutput:\n",
        ),
        exec_call(5, "call-b", "echo B"),
        command_row(6, "exec-b", "echo B", 5050, 5200, "completed", 0, "B"),
        exec_result(7, "call-b", "B"),
        command_row(8, "exec-a", "echo A", 1050, 6000, "completed", 0, "A"),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let executions: Vec<_> = access.executions().collect();
    assert_eq!(executions.len(), 2);
    let a = executions
        .iter()
        .find(|e| e.call_id().as_deref() == Some("call-a"))
        .unwrap();
    let b = executions
        .iter()
        .find(|e| e.call_id().as_deref() == Some("call-b"))
        .unwrap();
    assert_eq!(a.commands().map(|c| c.id()).collect::<Vec<_>>().len(), 1);
    assert_eq!(b.commands().count(), 1);
    let a_command = a.commands().next().unwrap();
    assert_eq!(
        a_command.id(),
        session
            .activities
            .iter()
            .find(|activity| activity.kind == Kind::Command
                && activity.details.first().is_some_and(|o| session
                    .content
                    .get(o.content_id.as_deref().unwrap())
                    .is_some_and(|v| v["command"][2] == "echo A")))
            .unwrap()
            .id
    );
    let a_index = access.activity_ids().position(|id| id == a.id()).unwrap();
    let b_index = access.activity_ids().position(|id| id == b.id()).unwrap();
    assert!(
        a_index < b_index,
        "late command stays with its earlier invocation"
    );

    // Incremental snapshots keep both invocation identities and move the late
    // completion under A without reordering or duplicating the invocations.
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let ids: Vec<String> = executions
        .iter()
        .map(|execution| execution.id().to_owned())
        .collect();
    let mut seen: Vec<String> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        reader.push(format!("{row}\n").as_bytes());
        let snapshot = reader.snapshot();
        let snapshot_access = snapshot.access();
        for execution in snapshot_access.executions() {
            if !seen.iter().any(|id| id == execution.id()) {
                seen.push(execution.id().to_owned());
            }
        }
        for id in &seen {
            assert!(ids.iter().any(|expected| expected == id));
            assert!(snapshot_access.execution(id).is_some());
        }
        if index < 5 {
            assert_eq!(
                snapshot_access
                    .execution(&ids[0])
                    .unwrap()
                    .commands()
                    .count(),
                0
            );
        }
    }
    let live = reader.finish();
    assert_eq!(fingerprint(&live), fingerprint(&codex_rows(&rows)));
}

#[test]
fn consumed_tool_results_missing_responses_and_ambiguous_ownership() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "do work"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"function_call","response_id":"r1","call_id":"call","name":"read","arguments":"{\"path\":\"a\"}"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"function_call_output","call_id":"call","output":"tool result"}}),
        assistant(4, 3, "r2", "final"),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"usage-only","usage":{"input_tokens":5,"output_tokens":0,"cached_input_tokens":0,"cache_write_input_tokens":0,"reasoning_output_tokens":0,"total_tokens":5}}}),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let executions: Vec<_> = access.executions().collect();
    assert_eq!(executions.len(), 1);
    let execution = executions[0];
    assert_eq!(execution.call_id().as_deref(), Some("call"));
    assert!(execution
        .result()
        .unwrap()
        .as_str()
        .unwrap()
        .contains("tool result"));
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 3);
    assert_eq!(execution.round_id(), Some(rounds[0].id()));
    assert_eq!(rounds[0].executions().count(), 1);
    assert_eq!(rounds[1].executions().count(), 0);
    // The tool result is an input of the next round, not a new execution.
    assert!(rounds[1]
        .inputs()
        .any(|input| input.role() == "function_call_output"));
    assert_eq!(access.executions().count(), 1);

    let usage_only = rounds[2];
    assert_eq!(usage_only.id(), access.rounds().nth(2).unwrap().id());
    assert!(usage_only.has_usage());
    assert!(!usage_only.has_outputs());
    assert!(!usage_only.response_content_available());
    assert!(usage_only
        .gaps()
        .contains(&"response items unavailable".to_string()));
    assert_eq!(usage_only.outputs().count(), 0);
    let summary = usage_only.usage_summary();
    assert_eq!(summary.rounds_with_usage, 1);
    assert_eq!(summary.rounds_total, 1);
    assert!(!summary.partial);
    assert_eq!(summary.input, Some(5));

    let broken = load("gev", "broken.jsonl");
    let broken_access = broken.access();
    let retrieval = broken_access
        .executions()
        .find(|execution| execution.kind() == &Kind::Retrieval)
        .expect("unresolved retrieval remains an execution");
    assert!(retrieval.round_id().is_none());
    assert!(!broken_access
        .unassociated_activities()
        .any(|activity| activity.id() == retrieval.id()));
    let broken_retrieval = broken_access
        .activity(retrieval.id())
        .expect("retrieval activity");
    assert_eq!(broken_retrieval.owner_turn_id(), Some("1"));
    assert!(broken_retrieval.owner_round_id().is_none());
    assert!(broken_access
        .turn("1")
        .unwrap()
        .activities()
        .any(|activity| activity.id() == retrieval.id()));
    assert_eq!(retrieval.evidence(), Evidence::Unavailable);

    // Duplicate independent activities claiming one recorded input stay
    // unassociated and are explicitly marked ambiguous.
    let mut ambiguous = Session::default();
    let observation = |line| Observation {
        line,
        ordinal: None,
        event: "message".into(),
        observed_at: None,
        duration_ms: None,
        native: Default::default(),
    };
    let mut occurrence = ambiguous.item(1, "user", json!("duplicate"));
    occurrence.reference = Some("history:1".into());
    for key in ["a", "b"] {
        ambiguous
            .activity(Kind::User, None, key.into(), observation(1))
            .details
            .push(occurrence.clone());
    }
    let model = ambiguous.activity(Kind::Model, None, "round".into(), observation(2));
    model.round.as_mut().unwrap().inputs.push(occurrence);
    let ambiguous_access = ambiguous.access();
    assert_eq!(ambiguous_access.ambiguous_activities().count(), 2);
    assert_eq!(ambiguous_access.unassociated_activities().count(), 0);
    assert_eq!(
        ambiguous_access
            .rounds()
            .next()
            .unwrap()
            .input_activities()
            .count(),
        0
    );
    assert_eq!(
        ambiguous_access
            .rounds()
            .next()
            .unwrap()
            .output_activities()
            .count(),
        0
    );
}

#[test]
fn round_documents_exclude_supplementary_evidence_and_keep_it_in_one_collection() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "hello"),
        assistant(2, 1, "r1", "answer one"),
        usage("r1", 10, 2),
        json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"t1","item":{"type":"FileChange","status":"completed","id":"file-turn","changes":{"src/turn.rs":{"type":"update","unified_diff":"+turn"}},"stdout":"turn-owned-file"}}}),
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","status":"completed","id":"file-orphan","changes":{"src/orphan.rs":{"type":"update","unified_diff":"+orphan"}},"stdout":"orphan-file"}}}),
    ];
    let mut session = codex_rows(&rows);
    let round_id = session
        .activities
        .iter()
        .find(|activity| activity.round.is_some())
        .unwrap()
        .id
        .clone();
    let line = session.raw_records.keys().max().copied().unwrap_or(0) + 1;
    let detail = session.item(
        line,
        "file change",
        json!({
            "changes": {"src/ambiguous.rs": {"type": "update", "unified_diff": "+ambiguous"}},
            "stdout": "ambiguous-file"
        }),
    );
    session.activities.push(std::sync::Arc::new(Activity {
        id: "ambiguous-file".into(),
        turn: Some("other-turn".into()),
        kind: Kind::FileChange,
        records: vec![Observation {
            line,
            ordinal: None,
            event: "item_completed".into(),
            observed_at: None,
            duration_ms: None,
            native: Default::default(),
        }],
        message_completion: None,
        links: vec![Link::Parent {
            parent: round_id,
            evidence: Evidence::Recorded,
        }],
        details: vec![detail],
        gaps: vec![],
        round: None,
    }));

    let access = session.access();
    assert_eq!(access.rounds().count(), 1);
    assert_eq!(access.unassociated_activities().count(), 1);
    assert_eq!(access.ambiguous_activities().count(), 1);
    let turn = access.turn("t1").unwrap();
    assert_eq!(
        turn.standalone_activities()
            .filter(|activity| activity.kind() == &Kind::FileChange)
            .count(),
        1
    );
    let categories: Vec<&str> = crate::session::document::supplementary_activities(&session)
        .into_iter()
        .map(|(category, _)| category)
        .collect();
    assert_eq!(
        categories,
        ["Turn-owned standalone", "Unassociated", "Ambiguous"]
    );

    let round = access.rounds().next().unwrap();
    let empty = std::collections::BTreeMap::new();
    let compact = crate::session::round_content_with_expansion(&session, round, &empty);
    let full = crate::session::round_document_activity(&session, round);
    let document = crate::session::document::round(&session, &round);
    for text in [&compact, &full] {
        assert!(text.contains("answer one"), "{text}");
        for excluded in [
            "src/turn.rs",
            "turn-owned-file",
            "src/orphan.rs",
            "orphan-file",
            "src/ambiguous.rs",
            "ambiguous-file",
            "Supplementary",
        ] {
            assert!(
                !text.contains(excluded),
                "round copy leaked {excluded:?}\n{text}"
            );
        }
    }
    assert!(!document.blocks.iter().any(|block| {
        matches!(&block.kind, crate::session::document::BlockKind::Section(title) if title.starts_with("Supplementary"))
    }));

    let supplementary = crate::session::supplementary_document(&session);
    for expected in [
        "src/turn.rs",
        "src/orphan.rs",
        "src/ambiguous.rs",
        "Turn-owned standalone",
        "Unassociated",
        "Ambiguous",
    ] {
        assert!(
            supplementary.contains(expected),
            "supplementary missing {expected:?}\n{supplementary}"
        );
    }
    assert_eq!(supplementary.matches("src/turn.rs").count(), 1);
    assert_eq!(supplementary.matches("src/orphan.rs").count(), 1);
    assert_eq!(supplementary.matches("src/ambiguous.rs").count(), 1);

    // Chronological export remains complete and unaffected by round scope.
    let export = access.markdown_execution();
    for expected in ["src/turn.rs", "src/orphan.rs", "src/ambiguous.rs"] {
        assert!(export.contains(expected), "{export}");
    }
}

#[test]
fn usage_only_round_exposes_inferred_result_consumption_and_later_round_retains_context() {
    let session = codex_rows(&sleep_wakeup_rows());
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 4);
    // Recorded context membership is preserved unchanged.
    assert!(rounds[2]
        .inputs()
        .any(|input| input.role() == "function_call_output"));
    assert_eq!(rounds[1].inputs().count(), 0);
    assert_eq!(rounds[1].outputs().count(), 0);
    assert_eq!(rounds[1].usage().unwrap().input, Some(1));
    assert_eq!(rounds[0].executions().count(), 1);
    assert_eq!(rounds[2].executions().count(), 0);

    // The shared resource relationship exposes the usage-only round as the
    // inferred consuming inference of the sleep result.
    let sleep_execution = rounds[0].executions().next().unwrap();
    let consumers = sleep_execution.result_consumers();
    assert_eq!(consumers.len(), 1);
    assert_eq!(consumers[0].round_id(), Some(rounds[1].id()));
    assert_eq!(
        consumers[0].attribution(),
        crate::session::ConsumptionAttribution::Inferred
    );
    let consumed = rounds[1].consumed_inputs().next().unwrap();
    assert_eq!(
        consumed.attribution(),
        crate::session::ConsumptionAttribution::Inferred
    );
    assert_eq!(consumed.evidence(), Evidence::Inferred);
    assert_eq!(consumed.origin_execution_id(), Some(sleep_execution.id()));

    let empty = std::collections::BTreeMap::new();
    let round3 = rounds[2];
    let doc3 = crate::session::document::round(&session, &round3);
    assert!(!doc3.blocks.iter().any(|block| {
        matches!(&block.kind, crate::session::document::BlockKind::Section(title)
            if title.starts_with("Previous Context"))
    }));
    let compact3 = crate::session::round_content_with_expansion(&session, round3, &empty);
    assert!(compact3.contains("## Steering"), "{compact3}");
    assert!(compact3.contains("steer next"), "{compact3}");
    assert!(!compact3.contains("Sleep completed."), "{compact3}");
    assert!(!compact3.contains("## Result"), "{compact3}");
    assert!(!compact3.contains("Wall time: 20.000"), "{compact3}");
    assert!(!compact3.contains("Previous Context"), "{compact3}");
    assert_eq!(round3.consumed_inputs().count(), 1);
    assert_eq!(round3.consumed_inputs().next().unwrap().role(), "user");
    let context3 = access.markdown_context_round_content(round3.id()).unwrap();
    assert!(context3.contains("Sleep completed."), "{context3}");
    assert!(context3.contains("steer next"), "{context3}");

    // A later round retains steering in context without presenting it as fresh
    // input or repeating the sleep result in the ordinary document.
    let round4 = rounds[3];
    assert_eq!(round4.consumed_inputs().count(), 0);
    assert_eq!(round4.inputs().count(), 6);
    assert!(round4
        .inputs()
        .any(|occurrence| occurrence.role() == "function_call_output"));
    let compact4 = crate::session::round_content_with_expansion(&session, round4, &empty);
    assert!(!compact4.contains("steer next"), "{compact4}");
    assert!(!compact4.contains("Sleep completed."), "{compact4}");
    assert!(!compact4.contains("Previous Context"), "{compact4}");
    let context4 = access.markdown_context_round_content(round4.id()).unwrap();
    assert!(context4.contains("steer next"), "{context4}");
}

#[test]
fn unsampled_steering_is_supplementary_until_its_consuming_round_arrives() {
    let rows = sleep_wakeup_rows();
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &rows[..8] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let before = reader.snapshot().clone();
    let access = before.access();
    assert_eq!(access.rounds().count(), 2);
    let turn = access.turn("t1").unwrap();
    let steering = turn.steering().next().expect("unsampled steering");
    let steering_id = steering
        .activity_id()
        .expect("steering activity")
        .to_owned();
    assert_eq!(steering.round_id(), None);
    assert_eq!(
        access.activity(&steering_id).unwrap().owner_round_id(),
        None
    );
    let supplementary_before = crate::session::document::supplementary_activities(&before);
    assert_eq!(supplementary_before.len(), 1);
    assert_eq!(supplementary_before[0].0, "Turn-owned standalone");
    assert_eq!(supplementary_before[0].1.id(), steering_id);
    let doc_before = crate::session::supplementary_document(&before);
    assert!(doc_before.contains("steer next"), "{doc_before}");
    assert_eq!(doc_before.matches("steer next").count(), 1);
    let empty = std::collections::BTreeMap::new();
    for round in access.rounds() {
        let copy = crate::session::round_content_with_expansion(&before, round, &empty);
        assert!(!copy.contains("steer next"), "{copy}");
        assert!(!copy.contains("Supplementary"), "{copy}");
    }

    for row in &rows[8..10] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let after = reader.finish();
    let access = after.access();
    assert_eq!(access.rounds().count(), 3);
    let consuming = access.rounds().nth(2).unwrap();
    let steering = access
        .turn("t1")
        .unwrap()
        .steering()
        .next()
        .expect("steering message");
    assert_eq!(steering.round_id(), Some(consuming.id()));
    assert_eq!(
        access.activity(&steering_id).unwrap().owner_round_id(),
        Some(consuming.id())
    );
    assert!(crate::session::document::supplementary_activities(&after).is_empty());
    let consuming_copy = crate::session::round_content_with_expansion(&after, consuming, &empty);
    assert!(consuming_copy.contains("## Steering"), "{consuming_copy}");
    assert!(consuming_copy.contains("steer next"), "{consuming_copy}");
    for round in access.rounds().take(2) {
        let copy = crate::session::round_content_with_expansion(&after, round, &empty);
        assert!(!copy.contains("steer next"), "{copy}");
        assert!(!copy.contains("Supplementary"), "{copy}");
    }
}

#[test]
fn duplicate_accounting_and_partial_usage_are_explicit() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "question"),
        assistant(2, 1, "r1", "answer one"),
        usage("r1", 10, 2),
        usage("r1", 11, 3),
        assistant(3, 1, "r2", "answer two"),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 2);
    assert_eq!(rounds[0].usage().unwrap().input, Some(11));
    assert_eq!(rounds[0].usage().unwrap().output, Some(3));
    assert!(rounds[1].usage().is_none());
    let summary = access.usage_summary();
    assert_eq!(summary.rounds_total, 2);
    assert_eq!(summary.rounds_with_usage, 1);
    assert_eq!(summary.rounds_missing_usage, 1);
    assert!(summary.partial);
    assert!(summary.is_partial());
    assert!(!summary.is_complete());
    assert!(summary.is_available());
    assert_eq!(summary.input, Some(11));
    assert_eq!(summary.output, Some(3));
    assert_eq!(summary.total, Some(14));
    let turn = access.turns().next().unwrap();
    assert_eq!(turn.usage_summary(), summary);
    assert_eq!(turn.usage(), Some(summary));
    assert!(!turn.rounds().next().unwrap().usage_summary().partial_fields);

    let partial_rows = [
        user(1, "question"),
        assistant(2, 1, "p1", "answer"),
        json!({"type":"token_usage_record","payload":{"response_id":"p1","usage":{"input_tokens":7}}}),
    ];
    let partial = codex_rows(&partial_rows);
    let partial_access = partial.access();
    let summary = partial_access.usage_summary();
    assert_eq!(summary.rounds_total, 1);
    assert_eq!(summary.rounds_with_usage, 1);
    assert!(summary.partial);
    assert!(summary.partial_fields);
    assert_eq!(summary.input, Some(7));
    assert_eq!(summary.output, None);
    assert_eq!(summary.total, None);
}

#[test]
fn identities_stay_stable_across_incremental_ingestion_and_playback() {
    let path = Path::new("tests/fixtures/codex.jsonl");
    let bytes = std::fs::read(path).unwrap();
    let expected = import("codex", path).unwrap();
    let expected_fingerprint = fingerprint(&expected);
    let mut reader = Ingestor::new("codex", path).unwrap();
    let mut seen_turns = BTreeSet::new();
    let mut seen_rounds = BTreeSet::new();
    let mut seen_executions = BTreeSet::new();
    for chunk in bytes.chunks(97) {
        reader.push(chunk);
        let snapshot = reader.snapshot();
        let access = snapshot.access();
        for turn in access.turns() {
            seen_turns.insert(turn.id().to_owned());
        }
        for round in access.rounds() {
            seen_rounds.insert(round.id().to_owned());
        }
        for execution in access.executions() {
            seen_executions.insert(execution.id().to_owned());
        }
    }
    let live = reader.finish();
    assert_eq!(fingerprint(&live), expected_fingerprint);
    let access = expected.access();
    assert_eq!(seen_turns, access.turn_ids().map(str::to_owned).collect());
    assert_eq!(
        seen_rounds,
        access.rounds().map(|round| round.id().to_owned()).collect()
    );
    assert_eq!(
        seen_executions,
        access
            .executions()
            .map(|execution| execution.id().to_owned())
            .collect()
    );

    // Playback seeking backwards rebuilds the matching prefix hierarchy.
    let (mut playback, finished) = Playback::load("codex", path).unwrap();
    let mut finalized = Some(finished);
    let lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
    let total = lines.len();
    let positions: Vec<Option<Duration>> = (1..=total)
        .map(|line| playback.position(line).map(|(at, _)| at))
        .collect();
    let targets = [
        total / 4,
        total / 2,
        total,
        total / 3,
        1,
        total * 2 / 3,
        total / 4,
    ];
    for line in targets {
        let at = positions[line - 1].unwrap_or(Duration::ZERO);
        playback.seek(at, &mut finalized);
        let due = positions
            .iter()
            .filter(|position| position.is_some_and(|position| position <= at))
            .count();
        let mut prefix = Ingestor::new("codex", path).unwrap();
        let mut start = 0usize;
        for row in playback_positions(&bytes, due) {
            prefix.push(&bytes[start..row]);
            start = row;
        }
        let expected = if due == total {
            prefix.finish()
        } else {
            prefix.snapshot().clone()
        };
        let actual = playback.open().or(finalized.as_ref()).unwrap();
        assert_eq!(
            fingerprint(actual),
            fingerprint(&expected),
            "seek line {line}"
        );
    }
}

fn playback_positions(bytes: &[u8], due: usize) -> Vec<usize> {
    bytes
        .split_inclusive(|b| *b == b'\n')
        .scan(0usize, |offset, line| {
            *offset += line.len();
            Some(*offset)
        })
        .take(due)
        .collect()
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

fn function_call_row(offset: u64, call_id: &str, name: &str, arguments: Value) -> Value {
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "response_item",
        "payload": {
            "type": "function_call",
            "turn_id": "t1",
            "response_id": format!("response-{call_id}"),
            "name": name,
            "call_id": call_id,
            "arguments": arguments.to_string()
        }
    })
}

fn function_output_row(offset: u64, call_id: &str, output: Value) -> Value {
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "response_item",
        "payload": {
            "type": "function_call_output",
            "turn_id": "t1",
            "call_id": call_id,
            "output": output
        }
    })
}

fn direct_tool_session(name: &str, arguments: Value, output: Value) -> Session {
    let rows = vec![
        user(1, "exercise tool"),
        function_call_row(2, "direct-call", name, arguments),
        function_output_row(3, "direct-call", output),
        usage("response-direct-call", 1, 1),
    ];
    codex_rows(&rows)
}

#[test]
fn operations_extract_literals_helpers_and_preserve_unsupported_expressions() {
    let input = r#"store('', 'async (cmd) => tools.exec_command({cmd})');
store('cmd', 'echo one');
await eval(load(''))(`run ${load('cmd')}`);
store('cmd', 'echo two');
await eval(load(''))(`ask ${load('cmd')}`);
store('', 'async (cmd) => tools.write_stdin({session_id: 7, chars: cmd})');
await eval(load(''))(`echo should-not-be-a-command`);
text(await tools.exec_command({cmd:"echo \x41"}));
text(await tools.exec_command({cmd: dynamicValue}));
text(await tools.exec_command({cmd:`echo ${load('missing')}`}));
"#;
    let rows = vec![
        user(1, "run commands"),
        custom_call_row(2, "call-operations", input),
        custom_output_row(3, "call-operations", json!("done")),
        usage("response-call-operations", 1, 1),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-operations"))
        .expect("execution attached to round");
    let operations: Vec<_> = execution.operations().collect();
    let scripts: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.command())
        .filter_map(|command| command.parsed_script())
        .collect();
    assert_eq!(scripts, ["run echo one", "ask echo two", "echo A"]);
    let unsupported: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.unsupported())
        .collect();
    assert_eq!(unsupported.len(), 3);
    assert!(unsupported[0].raw().contains("should-not-be-a-command"));
    assert_eq!(
        unsupported[0].reason(),
        "redefined helper is not a recognized literal pattern"
    );
    assert!(unsupported[1].raw().contains("dynamicValue"));
    assert!(unsupported[2].raw().contains("missing"));
    assert_eq!(
        execution
            .invocation()
            .and_then(|invocation| invocation.get("input"))
            .and_then(Value::as_str),
        Some(input)
    );
    assert_eq!(execution.invocation_evidence(), Evidence::Recorded);
}

#[test]
fn operations_extract_write_helper_and_nested_generic_arguments() {
    let input = "await eval(load('write'))('src/a.rs', `one\\ntwo`);\ntext(await tools.custom_tool({value:42,label:\"x\"}));\ntext((await tools.exec_command({cmd:\"echo C\"})).output);";
    let rows = vec![
        user(1, "write and call"),
        custom_call_row(2, "call-write-generic", input),
        custom_output_row(3, "call-write-generic", json!("done")),
        usage("response-call-write-generic", 1, 1),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-write-generic"))
        .expect("write execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 3);
    let write = operations[0].write().expect("write helper operation");
    assert_eq!(write.label(), Some("src/a.rs"));
    assert_eq!(write.path(), Some("src/a.rs"));
    assert_eq!(write.body(), "one\ntwo");
    let generic = operations[1].generic().expect("nested generic operation");
    assert_eq!(generic.name(), Some("custom_tool"));
    assert_eq!(generic.arguments().u64("value"), Some(42));
    assert_eq!(generic.arguments().string("label"), Some("x"));
    assert!(generic.raw_arguments().unwrap().contains("value:42"));
    let command = operations[2].command().expect("output wrapper command");
    assert_eq!(command.parsed_script(), Some("echo C"));
    assert_eq!(execution.invocation_evidence(), Evidence::Recorded);
}

#[test]
fn operations_distinguish_question_acceptance_from_answers_and_keep_sleep_and_generic_details() {
    let arguments = json!({
        "questions": [{
            "title": "Apply the change?",
            "options": [
                "Yes",
                {"label": "No", "description": "Keep the current edits"}
            ]
        }]
    });
    let accepted = direct_tool_session(
        "request_user_input_async",
        arguments.clone(),
        json!("{\"accepted\":true}"),
    );
    let access = accepted.access();
    let execution = access.executions().next().expect("question execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    let question = operations[0].question().expect("question operation");
    assert_eq!(question.questions().len(), 1);
    assert_eq!(question.questions()[0].title, "Apply the change?");
    assert_eq!(question.questions()[0].options.len(), 2);
    assert_eq!(question.questions()[0].options[0].label, "Yes");
    assert_eq!(question.questions()[0].options[1].label, "No");
    assert_eq!(
        question.questions()[0].options[1].description.as_deref(),
        Some("Keep the current edits")
    );
    assert_eq!(question.state(), QuestionState::Accepted);
    assert_eq!(question.accepted(), Some(true));
    assert!(!question.answered());
    assert!(question.answer().is_none());
    assert_eq!(execution.status(), Status::Completed);

    let answered = direct_tool_session(
        "request_user_input",
        arguments,
        json!("{\"answer\":\"Yes\"}"),
    );
    let access = answered.access();
    let execution = access.executions().next().expect("answered execution");
    let operations: Vec<_> = execution.operations().collect();
    let question = operations[0].question().expect("answered question");
    assert_eq!(question.state(), QuestionState::Answered);
    assert_eq!(question.accepted(), None);
    assert!(question.answered());
    assert_eq!(question.answer(), Some(&json!("Yes")));

    let sleep = direct_tool_session(
        "sleep",
        json!({"duration_ms": 20000}),
        json!("Wall time: 20.0159 seconds\nSleep completed."),
    );
    let access = sleep.access();
    let execution = access.executions().next().expect("sleep execution");
    let operations: Vec<_> = execution.operations().collect();
    let sleep_op = operations[0].sleep().expect("sleep operation");
    assert_eq!(sleep_op.duration_ms(), Some(20_000));
    assert_eq!(sleep_op.completed(), Some(true));
    assert!(sleep_op
        .result()
        .unwrap()
        .text()
        .unwrap()
        .contains("Sleep completed."));
    assert_eq!(
        sleep_op.elapsed(),
        Some(Duration::try_from_secs_f64(20.0159).unwrap())
    );
    assert_eq!(
        sleep_op.result().unwrap().wall_time_seconds(),
        Some(20.0159)
    );
    assert_eq!(execution.status(), Status::Completed);

    let generic = direct_tool_session(
        "lookup",
        json!({"path": "a", "limit": 2}),
        json!("{\"items\":[1,2]}"),
    );
    let access = generic.access();
    let execution = access.executions().next().expect("generic execution");
    let operations: Vec<_> = execution.operations().collect();
    let generic_op = operations[0].generic().expect("generic operation");
    assert_eq!(generic_op.name(), Some("lookup"));
    assert_eq!(generic_op.arguments().string("path"), Some("a"));
    assert_eq!(generic_op.arguments().u64("limit"), Some(2));
    assert!(generic_op.raw_arguments().unwrap().contains("\"path\""));
    assert_eq!(generic_op.results().len(), 1);
    assert_eq!(generic_op.results()[0].value().unwrap()["items"][1], 2);
    assert_eq!(execution.status(), Status::Unknown);
}

#[test]
fn operations_keep_approval_requests_distinct_from_grants_and_decode_justifications() {
    let input = r#"text(await tools.exec_command({cmd:"git commit",sandbox_permissions:"require_escalated",justification:"Allow \"commit\" now"}));"#;
    let output = json!([
        {"type": "input_text", "text": "Script completed\nWall time 0.500 seconds\nOutput:\n"},
        {"type": "input_text", "text": json!({
            "chunk_id": "c1",
            "wall_time_seconds": 0.4,
            "exit_code": 0,
            "output": "ok"
        }).to_string()}
    ]);
    let rows = vec![
        user(1, "commit"),
        custom_call_row(2, "call-approval", input),
        custom_output_row(3, "call-approval", output),
        usage("response-call-approval", 1, 1),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-approval"))
        .expect("approval execution");
    assert_eq!(execution.approval_operations().count(), 1);
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    let approval = operations[0]
        .approval()
        .expect("approval request operation");
    assert_eq!(approval.permissions(), Some("require_escalated"));
    assert_eq!(approval.justification(), Some("Allow \"commit\" now"));
    assert_eq!(approval.state(), ApprovalState::Requested);
    assert_eq!(approval.granted(), None);
    assert!(approval.requested());
    let command = operations[1].command().expect("command under approval");
    assert_eq!(command.justification(), Some("Allow \"commit\" now"));
    assert_eq!(command.sandbox_permissions(), Some("require_escalated"));
    assert_eq!(command.result().unwrap().exit_code(), Some(0));
    assert_eq!(execution.wrapper_status(), Some(Status::Completed));
    assert_eq!(
        execution.wrapper_duration(),
        Some(Duration::from_millis(500))
    );
    assert_eq!(execution.status(), Status::Completed);
}

#[test]
fn operations_preserve_yielded_processes_until_poll_or_native_completion_arrives() {
    let rows = vec![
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
                {"type": "input_text", "text": "Script completed\nWall time 1.250 seconds\nOutput:\n"},
                {"type": "input_text", "text": json!({
                    "chunk_id": "c1",
                    "wall_time_seconds": 1.0,
                    "session_id": 42,
                    "original_token_count": 2,
                    "output": "partial"
                }).to_string()}
            ]),
        ),
        custom_call_row(
            4,
            "call-poll",
            "text(await tools.write_stdin({session_id:42,chars:\"\",max_output_tokens:100}));",
        ),
        custom_output_row(
            5,
            "call-poll",
            json!([
                {"type": "input_text", "text": "Script completed\nWall time 0.250 seconds\nOutput:\n"},
                {"type": "input_text", "text": json!({
                    "chunk_id": "p1",
                    "wall_time_seconds": 0.2,
                    "exit_code": 0,
                    "output": "poll done"
                }).to_string()}
            ]),
        ),
        json!({
            "timestamp": "2026-01-01T00:00:06.000Z",
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "turn_id": "t1",
                "started_at_ms": 1_767_225_602_000u64,
                "completed_at_ms": 1_767_225_607_000u64,
                "item": {
                    "type": "CommandExecution",
                    "id": "exec-long",
                    "process_id": 42,
                    "command": ["pwsh", "-Command", "long task"],
                    "cwd": "C:/repo",
                    "source": "unified_exec",
                    "status": "completed",
                    "exit_code": 0,
                    "aggregated_output": "done",
                    "durationMs": 5000
                }
            }
        }),
    ];
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &rows[..3] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let running = reader.snapshot();
    let access = running.access();
    assert_eq!(access.executions().count(), 1);
    let execution = access.executions().next().unwrap();
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    let command = operations[0].command().expect("yielded command");
    assert!(command.yielded());
    assert_eq!(command.session_id(), Some(42));
    assert_eq!(command.process_id().as_deref(), Some("42"));
    assert_eq!(command.status(), Status::Running);
    assert_eq!(command.exit_code(), None);
    assert!(command.native().is_none());
    assert_eq!(command.result().unwrap().output(), Some("partial"));
    assert_eq!(execution.wrapper_status(), Some(Status::Completed));
    assert_eq!(execution.status(), Status::Running);

    reader.push(format!("{}\n", rows[3]).as_bytes());
    reader.push(format!("{}\n", rows[4]).as_bytes());
    let polled = reader.snapshot();
    let access = polled.access();
    assert_eq!(access.executions().count(), 2);
    let executions: Vec<_> = access.executions().collect();
    let original = executions
        .iter()
        .find(|execution| execution.call_id().as_deref() == Some("call-long"))
        .unwrap();
    let poll_execution = executions
        .iter()
        .find(|execution| execution.call_id().as_deref() == Some("call-poll"))
        .unwrap();
    let original_ops: Vec<_> = original.operations().collect();
    let original_command = original_ops[0].command().unwrap();
    assert!(original_command.yielded());
    assert_eq!(original_command.status(), Status::Completed);
    assert_eq!(original_command.exit_code(), Some(0));
    assert_eq!(original_command.session_id(), Some(42));
    assert!(original_command.native().is_none());
    assert_eq!(original.status(), Status::Completed);
    let poll_ops: Vec<_> = poll_execution.operations().collect();
    assert_eq!(poll_ops.len(), 1);
    let poll = poll_ops[0].poll().expect("poll operation");
    assert_eq!(poll.session_id(), Some(42));
    assert!(poll.referenced_command().is_none());
    assert_eq!(poll.referenced_process_id().as_deref(), Some("42"));
    assert_eq!(poll.result().unwrap().exit_code(), Some(0));
    assert_eq!(poll_execution.command_count(), 0);
    assert_eq!(poll_execution.status(), Status::Completed);

    reader.push(format!("{}\n", rows[5]).as_bytes());
    let completed = reader.finish();
    let access = completed.access();
    assert_eq!(access.executions().count(), 2);
    assert_eq!(
        access
            .activities()
            .filter(|activity| activity.kind() == &Kind::Command)
            .count(),
        1
    );
    let original = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-long"))
        .unwrap();
    assert_eq!(original.commands().count(), 1);
    let native_id = original.commands().next().unwrap().id().to_owned();
    assert_eq!(original.status(), Status::Completed);
    let operations: Vec<_> = original.operations().collect();
    let command = operations[0].command().unwrap();
    assert!(command.yielded());
    assert_eq!(command.session_id(), Some(42));
    assert_eq!(command.status(), Status::Completed);
    assert_eq!(command.exit_code(), Some(0));
    assert_eq!(command.native_id(), Some("exec-long"));
    assert_eq!(command.native().unwrap().id(), native_id);
    assert_eq!(
        command.duration(),
        Some((Duration::from_millis(5000), DurationSource::Recorded))
    );
    let poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-poll"))
        .unwrap();
    let poll_ops: Vec<_> = poll_execution.operations().collect();
    assert_eq!(poll_ops.len(), 1);
    let poll = poll_ops[0].poll().unwrap();
    assert_eq!(
        poll.referenced_command()
            .map(|command| command.id().to_owned()),
        Some(native_id)
    );
    assert_eq!(fingerprint(&completed), fingerprint(&codex_rows(&rows)));
}

#[test]
fn operations_match_across_offline_incremental_and_backward_playback() {
    let rows = vec![
        custom_call_row(
            2,
            "call-equivalence",
            "text(await tools.exec_command({cmd:\"echo \\x41\",yield_time_ms:1000,sandbox_permissions:\"require_escalated\",justification:\"Allow \\\"check\\\"\"})); text(await tools.write_stdin({session_id:77,chars:\"\"}));",
        ),
        custom_output_row(
            3,
            "call-equivalence",
            json!([
                {"type": "input_text", "text": "Script completed\nWall time 1.0 seconds\nOutput:\n"},
                {"type": "input_text", "text": json!({"chunk_id":"c1","wall_time_seconds":1.0,"session_id":77,"output":"partial"}).to_string()},
                {"type": "input_text", "text": json!({"chunk_id":"p1","wall_time_seconds":0.1,"exit_code":0,"output":"done"}).to_string()}
            ]),
        ),
        function_call_row(
            4,
            "call-question",
            "request_user_input_async",
            json!({"questions":[{"title":"Proceed?","options":["Yes","No"]}]}),
        ),
        function_output_row(5, "call-question", json!("{\"accepted\":true}")),
        function_call_row(6, "call-sleep", "sleep", json!({"duration_ms":10})),
        function_output_row(7, "call-sleep", json!("Wall time: 0.010 seconds\nSleep completed.")),
        function_call_row(8, "call-generic", "lookup", json!({"path":"a"})),
        function_output_row(9, "call-generic", json!("{\"ok\":true}")),
        custom_call_row(
            10,
            "call-unsupported",
            "text(await tools.exec_command({cmd: dynamicValue}));",
        ),
        custom_output_row(11, "call-unsupported", json!("done")),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let dir = crate::temp::TestDir::new("operations-equivalence");
    let path = dir.join("rollout-operations.jsonl");
    std::fs::write(&path, &text).unwrap();

    let offline = import("codex", &path).unwrap();
    let offline_fingerprint = fingerprint(&offline);
    let mut incremental = Ingestor::new("codex", &path).unwrap();
    for chunk in text.as_bytes().chunks(53) {
        incremental.push(chunk);
    }
    let live = incremental.finish();
    assert_eq!(fingerprint(&live), offline_fingerprint);

    let (mut playback, finished) = Playback::load("codex", &path).unwrap();
    let mut finalized = Some(finished);
    let lines: Vec<&[u8]> = text
        .as_bytes()
        .split_inclusive(|byte| *byte == b'\n')
        .collect();
    let total = lines.len();
    let positions: Vec<Option<Duration>> = (1..=total)
        .map(|line| playback.position(line).map(|(at, _)| at))
        .collect();
    for line in [total, total / 3, 1, total * 2 / 3, total / 2, total] {
        let at = positions[line - 1].unwrap_or(Duration::ZERO);
        playback.seek(at, &mut finalized);
        let due = positions
            .iter()
            .filter(|position| position.is_some_and(|position| position <= at))
            .count();
        let mut prefix = Ingestor::new("codex", &path).unwrap();
        let mut start = 0usize;
        for row in playback_positions(text.as_bytes(), due) {
            prefix.push(&text.as_bytes()[start..row]);
            start = row;
        }
        let expected = if due == total {
            prefix.finish()
        } else {
            prefix.snapshot().clone()
        };
        let actual = playback.open().or(finalized.as_ref()).unwrap();
        assert_eq!(
            fingerprint(actual),
            fingerprint(&expected),
            "seek line {line}"
        );
    }
}

fn exec_output(parts: Vec<Value>) -> Value {
    let mut output = vec![json!({
        "type": "input_text",
        "text": "Script completed\nWall time 0.5 seconds\nOutput:\n"
    })];
    output.extend(parts);
    Value::Array(output)
}

fn input_text(text: impl Into<String>) -> Value {
    json!({"type": "input_text", "text": text.into()})
}

fn chunk_text(value: Value) -> Value {
    input_text(value.to_string())
}

fn exec_session(input: &str, output: Value) -> Session {
    let rows = vec![
        user(1, "run script"),
        custom_call_row(2, "call", input),
        custom_output_row(3, "call", output),
        usage("response-call", 1, 1),
    ];
    codex_rows(&rows)
}

fn executed_commands(session: &Session) -> Vec<String> {
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    execution
        .operations()
        .filter_map(|operation| operation.command().cloned())
        .filter_map(|command| command.parsed_script().map(str::to_owned))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn owned_command_row(
    offset: u64,
    id: &str,
    script: &str,
    cwd: &str,
    process_id: Option<u64>,
    parent_call_id: &str,
    started: u64,
    completed: u64,
    status: &str,
    exit: i64,
    output: &str,
) -> Value {
    const T0: u64 = 1_767_225_600_000;
    let mut item = json!({
        "type": "CommandExecution",
        "id": id,
        "command": ["pwsh", "-Command", script],
        "cwd": cwd,
        "source": "unified_exec",
        "status": status,
        "exit_code": exit,
        "aggregated_output": output,
        "durationMs": completed.saturating_sub(started),
        "parent_call_id": parent_call_id
    });
    if let Some(process_id) = process_id {
        item["process_id"] = json!(process_id);
    }
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "event_msg",
        "payload": {
            "type": "item_completed",
            "turn_id": "t1",
            "started_at_ms": T0 + started,
            "completed_at_ms": T0 + completed,
            "item": item
        }
    })
}

fn exec_native_session(input: &str, output: Value, commands: Vec<Value>) -> Session {
    let mut rows = vec![
        user(1, "run commands"),
        custom_call_row(2, "call", input),
        custom_output_row(3, "call", output),
    ];
    rows.extend(commands);
    rows.push(usage("response-native", 1, 1));
    codex_rows(&rows)
}

#[test]
fn operations_assign_results_only_to_emitting_operations() {
    let input = r#"await tools.exec_command({cmd:"first"}); text(await tools.exec_command({cmd:"second"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "c2",
        "wall_time_seconds": 0.2,
        "exit_code": 7,
        "output": "boom"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    let first = operations[0].command().expect("first command");
    let second = operations[1].command().expect("second command");
    assert_eq!(first.parsed_script(), Some("first"));
    assert!(first.result().is_none());
    assert_eq!(first.exit_code(), None);
    assert_ne!(first.status(), Status::Failed);
    assert_eq!(second.parsed_script(), Some("second"));
    assert_eq!(
        second.result().and_then(|result| result.exit_code()),
        Some(7)
    );
    assert_eq!(
        second.result().and_then(|result| result.output()),
        Some("boom")
    );
    assert_eq!(second.status(), Status::Failed);
    assert!(execution.unresolved_results().is_empty());

    let input = r#"text(await tools.exec_command({cmd: dynamicValue})); text(await tools.exec_command({cmd:"second"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "c-dynamic",
        "wall_time_seconds": 0.3,
        "exit_code": 3,
        "output": "dynamic"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    let second = operations[1].command().expect("supported command");
    assert_eq!(second.parsed_script(), Some("second"));
    assert!(second.result().is_none());
    assert_eq!(second.exit_code(), None);
    let unresolved = execution.unresolved_results();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].exit_code(), Some(3));
    assert_eq!(unresolved[0].output(), Some("dynamic"));
}

#[test]
fn operations_preserve_non_chunk_exec_results_for_question_sleep_write_and_generic() {
    let input = r#"text(await tools.request_user_input_async({questions:[{title:"Proceed?",options:["Yes","No"]}]}));
text(await tools.sleep({duration_ms:20000}));
text(await eval(load('write'))('src/a.rs', 'body'));
text(await tools.custom_tool({value:42}));"#;
    let output = exec_output(vec![
        input_text(r#"{"accepted":true}"#),
        input_text("Wall time: 20.0159 seconds\nSleep completed."),
        input_text("written"),
        input_text(r#"{"ok":true}"#),
    ]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 4);
    let question = operations[0].question().expect("question");
    assert_eq!(question.state(), QuestionState::Accepted);
    assert_eq!(question.accepted(), Some(true));
    assert!(question.result().is_some());
    let sleep = operations[1].sleep().expect("sleep");
    assert_eq!(sleep.completed(), Some(true));
    assert_eq!(
        sleep.elapsed(),
        Some(Duration::try_from_secs_f64(20.0159).unwrap())
    );
    assert!(sleep.result().is_some());
    let write = operations[2].write().expect("write");
    assert_eq!(write.label(), Some("src/a.rs"));
    assert_eq!(write.body(), "body");
    assert_eq!(
        write.result().and_then(|result| result.text()),
        Some("written")
    );
    let generic = operations[3].generic().expect("generic");
    assert_eq!(generic.name(), Some("custom_tool"));
    assert_eq!(generic.results().len(), 1);
    assert_eq!(
        generic.results()[0]
            .value()
            .and_then(|value| value.get("ok")),
        Some(&json!(true))
    );
    assert!(execution.unresolved_results().is_empty());
}

#[test]
fn operations_match_native_commands_using_compatible_evidence() {
    let input = r#"text(await tools.exec_command({cmd:"denied command",sandbox_permissions:"require_escalated",justification:"Need access"})); text(await tools.exec_command({cmd:"actually ran"}));"#;
    let native = owned_command_row(
        4,
        "native-second",
        "actually ran",
        "C:/repo",
        Some(77),
        "call",
        2050,
        2150,
        "completed",
        0,
        "ok",
    );
    let session = exec_native_session(input, json!([]), vec![native]);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    let commands: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.command())
        .collect();
    assert_eq!(commands.len(), 2);
    let denied = commands
        .iter()
        .find(|command| command.parsed_script() == Some("denied command"))
        .unwrap();
    let ran = commands
        .iter()
        .find(|command| command.parsed_script() == Some("actually ran"))
        .unwrap();
    assert!(denied.native().is_none());
    assert_eq!(denied.script(), Some("denied command"));
    assert_eq!(
        denied
            .approval()
            .and_then(|approval| approval.justification()),
        Some("Need access")
    );
    assert_eq!(ran.native_id(), Some("native-second"));
    assert_eq!(ran.recorded_script(), Some("actually ran"));
    assert_eq!(ran.script(), Some("actually ran"));
    assert!(ran.approval().is_none());
    assert_eq!(ran.status(), Status::Completed);
    assert_eq!(ran.native_exit_code(), Some(0));
    assert_eq!(ran.yielded_session_id(), None);
    assert!(!ran.yielded());
}

#[test]
fn operations_reject_contradictory_native_commands_and_preserve_ambiguity_chronology() {
    let input = r#"text(await tools.exec_command({cmd:"echo same",workdir:"C:/repo"}));"#;
    let conflicting = owned_command_row(
        4,
        "native-conflict",
        "echo same",
        "C:/other",
        None,
        "call",
        2050,
        2150,
        "completed",
        0,
        "wrong dir",
    );
    let session = exec_native_session(input, json!([]), vec![conflicting]);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    let commands: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.command())
        .collect();
    assert_eq!(commands.len(), 2);
    assert!(commands[0].native().is_none());
    assert_eq!(commands[0].parsed_script(), Some("echo same"));
    assert_eq!(commands[0].cwd(), Some("C:/repo"));
    assert_eq!(commands[1].parsed_script(), None);
    assert_eq!(commands[1].recorded_script(), Some("echo same"));
    assert_eq!(commands[1].cwd(), Some("C:/other"));
    assert_eq!(commands[1].native_id(), Some("native-conflict"));

    // Process identity contradiction rejects an otherwise script-matching row.
    let input = r#"text(await tools.exec_command({cmd:"echo proc"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "proc",
        "wall_time_seconds": 0.2,
        "session_id": 5,
        "output": "partial"
    }))]);
    let native = owned_command_row(
        4,
        "native-pid",
        "echo proc",
        "C:/repo",
        Some(9),
        "call",
        2050,
        2150,
        "completed",
        0,
        "done",
    );
    let session = exec_native_session(input, output, vec![native]);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let commands: Vec<_> = execution
        .operations()
        .filter_map(|operation| operation.command().cloned())
        .collect();
    assert_eq!(commands.len(), 2);
    assert!(commands[0].native().is_none());
    assert_eq!(commands[0].session_id(), Some(5));
    assert_eq!(commands[1].parsed_script(), None);
    assert_eq!(commands[1].native_id(), Some("native-pid"));

    // Two identical candidates remain ambiguous; unmatched natives keep chronology.
    let input = r#"text(await tools.exec_command({cmd:"echo same"}));"#;
    let rows = vec![
        owned_command_row(
            4,
            "native-a",
            "echo same",
            "C:/repo",
            None,
            "call",
            2050,
            2150,
            "completed",
            0,
            "a",
        ),
        owned_command_row(
            5,
            "native-b",
            "echo same",
            "C:/repo",
            None,
            "call",
            2060,
            2160,
            "completed",
            0,
            "b",
        ),
    ];
    let session = exec_native_session(input, json!([]), rows);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let commands: Vec<_> = execution
        .operations()
        .filter_map(|operation| operation.command().cloned())
        .collect();
    assert_eq!(commands.len(), 3);
    assert!(commands[0].native().is_none());
    assert_eq!(commands[0].parsed_script(), Some("echo same"));
    assert_eq!(commands[1].native_id(), Some("native-a"));
    assert_eq!(commands[2].native_id(), Some("native-b"));

    let input = r#"text(await tools.exec_command({cmd:"first parsed"})); text(await tools.exec_command({cmd:"second parsed"}));"#;
    let rows = vec![
        owned_command_row(
            4,
            "native-extra",
            "extra native",
            "C:/repo",
            Some(123),
            "call",
            2040,
            2050,
            "completed",
            0,
            "extra",
        ),
        owned_command_row(
            5,
            "native-second",
            "second parsed",
            "C:/repo",
            None,
            "call",
            2060,
            2160,
            "completed",
            0,
            "second",
        ),
    ];
    let session = exec_native_session(input, json!([]), rows);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let commands: Vec<_> = execution
        .operations()
        .filter_map(|operation| operation.command().cloned())
        .collect();
    assert_eq!(commands.len(), 3);
    assert!(commands[0].native().is_none());
    assert_eq!(commands[0].parsed_script(), Some("first parsed"));
    assert_eq!(commands[1].native_id(), Some("native-extra"));
    assert!(commands[1].is_recovered_native());
    assert!(!commands[1].yielded());
    assert_eq!(commands[1].yielded_session_id(), None);
    assert_eq!(commands[1].process_id().as_deref(), Some("123"));
    assert_eq!(commands[2].native_id(), Some("native-second"));
    assert_eq!(commands[2].parsed_script(), Some("second parsed"));
}

#[test]
fn operations_recognize_helpers_structurally_and_invalidate_redefinitions() {
    let input = r#"store('x', 'async (cmd) => tools.exec_command({cmd})');
await eval(load('x'))('echo one');
store('x', 'plain string');
await eval(load('x'))('echo two');"#;
    let session = exec_session(input, json!([]));
    assert_eq!(executed_commands(&session), ["echo one"]);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[1].unsupported().is_some());

    let input = r#"store('x', 'async (cmd) => tools.exec_command({cmd})');
await eval(load('x'))('echo before');
store(dynamicKey, 'plain string');
await eval(load('x'))('echo after dynamic key');"#;
    let session = exec_session(input, json!([]));
    assert_eq!(executed_commands(&session), ["echo before"]);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 3);
    assert!(operations[1].unsupported().is_some());
    assert!(operations[2].unsupported().is_some());

    let input = r#"store('x', 'async (cmd) => tools.exec_command({cmd})');
store('x');
await eval(load('x'))('echo after malformed store');"#;
    let session = exec_session(input, json!([]));
    assert!(executed_commands(&session).is_empty());
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[1].unsupported().is_some());

    let input = r#"store('note', 'exec_command is documented here');
await eval(load('note'))('echo hi');"#;
    let session = exec_session(input, json!([]));
    assert!(executed_commands(&session).is_empty());
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    assert!(operations[0].unsupported().is_some());

    let input = r#"store('fixed', 'async () => tools.exec_command({cmd:"fixed command"})');
await eval(load('fixed'))('echo displayed');
store('esc', 'async () => tools.exec_command({cmd:"fixed escalate",sandbox_permissions:"require_escalated",justification:"Fixed reason"})');
await eval(load('esc'))('echo other');
store('param', 'async (cmd, reason) => tools.exec_command({cmd: cmd, sandbox_permissions:"require_escalated", justification: reason, workdir:"C:/fixed"})');
await eval(load('param'))('echo param', 'Because');"#;
    let session = exec_session(input, json!([]));
    assert_eq!(
        executed_commands(&session),
        ["fixed command", "fixed escalate", "echo param"]
    );
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    let commands: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.command())
        .collect();
    assert_eq!(commands[2].cwd(), Some("C:/fixed"));
    let approvals: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.approval())
        .collect();
    assert_eq!(approvals.len(), 2);
    assert_eq!(approvals[0].permissions(), Some("require_escalated"));
    assert_eq!(approvals[0].justification(), Some("Fixed reason"));
    assert_eq!(approvals[1].permissions(), Some("require_escalated"));
    assert_eq!(approvals[1].justification(), Some("Because"));
    assert_eq!(approvals[0].state(), ApprovalState::Requested);

    let input = r#"store('opts', 'async (cmd, opts) => tools.exec_command({cmd, ...opts})');
await eval(load('opts'))('echo opts', {sandbox_permissions:"require_escalated", justification:"Opt reason"});"#;
    let session = exec_session(input, json!([]));
    assert_eq!(executed_commands(&session), ["echo opts"]);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    let approval = operations[0].approval().expect("forwarded approval");
    assert_eq!(approval.permissions(), Some("require_escalated"));
    assert_eq!(approval.justification(), Some("Opt reason"));
    let command = operations[1].command().expect("forwarded command");
    assert_eq!(command.sandbox_permissions(), Some("require_escalated"));

    let input = r#"store('transform', 'async (cmd) => tools.exec_command({cmd: cmd.trim()})');
await eval(load('transform'))('echo x');
store('conditional', 'async (cmd) => flag ? tools.exec_command({cmd}) : tools.exec_command({cmd:"other"})');
await eval(load('conditional'))('echo y');"#;
    let session = exec_session(input, json!([]));
    assert!(executed_commands(&session).is_empty());
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations
        .iter()
        .all(|operation| operation.unsupported().is_some()));

    let done = exec_output(vec![]);
    let rows = vec![
        user(1, "store helper"),
        custom_call_row(
            2,
            "call-store",
            "store('x', 'async (cmd) => tools.exec_command({cmd})');",
        ),
        custom_output_row(
            3,
            "call-store",
            json!([
                {"type": "input_text", "text": "Script failed\nWall time 0.2 seconds\nOutput:\n"}
            ]),
        ),
        custom_call_row(4, "call-use", "await eval(load('x'))('echo nope');"),
        custom_output_row(5, "call-use", done),
        usage("response-helper", 1, 1),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-use"))
        .expect("second execution");
    assert_eq!(execution.command_count(), 0);
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    assert!(operations[0].unsupported().is_some());
}

#[test]
fn operations_preserve_unsupported_argument_fields() {
    let input = r#"text(await tools.exec_command({cmd:"echo ok",sandbox_permissions: permissionsExpr, justification: reasonExpr, workdir: dirExpr, yield_time_ms: delayExpr}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "ok",
        "wall_time_seconds": 0.1,
        "exit_code": 0,
        "output": "ok"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    let command = operations[0].command().expect("command");
    assert_eq!(command.parsed_script(), Some("echo ok"));
    assert_eq!(command.cwd(), None);
    assert_eq!(command.yield_time_ms(), None);
    assert_eq!(command.max_output_tokens(), None);
    assert!(command.approval().is_none());
    let arguments = command.arguments();
    assert_eq!(
        arguments.unsupported_field("sandbox_permissions"),
        Some("permissionsExpr")
    );
    assert_eq!(
        arguments.unsupported_field("justification"),
        Some("reasonExpr")
    );
    assert_eq!(arguments.unsupported_field("workdir"), Some("dirExpr"));
    assert_eq!(
        arguments.unsupported_field("yield_time_ms"),
        Some("delayExpr")
    );
    assert_eq!(arguments.unsupported_field("max_output_tokens"), None);
    assert!(arguments.field("sandbox_permissions").is_none());
    assert!(arguments.contains("sandbox_permissions"));
    assert!(!arguments.contains("max_output_tokens"));
    assert!(arguments.has_unsupported_fields());

    let input = r#"text(await tools.exec_command({cmd:"echo esc", sandbox_permissions:"require_escalated", justification: reasonExpr}));"#;
    let session = exec_session(input, json!([]));
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    let approval = operations[0].approval().expect("approval");
    assert_eq!(approval.permissions(), Some("require_escalated"));
    assert_eq!(approval.justification(), None);
    let command = operations[1].command().expect("command");
    assert_eq!(
        command.arguments().unsupported_field("justification"),
        Some("reasonExpr")
    );

    let input = r#"text(await tools.custom_tool({value: dynValue}));"#;
    let session = exec_session(input, json!([]));
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let generic = execution
        .operations()
        .next()
        .and_then(|operation| operation.generic().cloned())
        .expect("generic");
    assert_eq!(
        generic.arguments().unsupported_field("value"),
        Some("dynValue")
    );
    assert!(generic.arguments().value().is_some());
}

#[test]
fn operations_recover_statements_after_unsupported_syntax_when_boundaries_are_reliable() {
    let input = r#"const value = compute();
text(await tools.exec_command({cmd:"echo later"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "later",
        "wall_time_seconds": 0.1,
        "exit_code": 0,
        "output": "later"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    assert!(operations[0]
        .unsupported()
        .unwrap()
        .raw()
        .contains("const value"));
    let command = operations[1].command().expect("recovered command");
    assert_eq!(command.parsed_script(), Some("echo later"));
    // The arbitrary RHS call has unknown emission behavior, so it blocks
    // positional assignment to the later command.
    assert!(command.result().is_none());
    assert_eq!(execution.unresolved_results().len(), 1);
    assert_eq!(execution.unresolved_results()[0].exit_code(), Some(0));

    let input = r#"const value = 42;
text(await tools.exec_command({cmd:"echo literal"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "literal",
        "wall_time_seconds": 0.1,
        "exit_code": 0,
        "output": "literal"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    let command = operations[1].command().expect("literal command");
    assert_eq!(command.parsed_script(), Some("echo literal"));
    assert_eq!(
        command.result().and_then(|result| result.exit_code()),
        Some(0)
    );
    assert!(execution.unresolved_results().is_empty());

    let input = r#"Promise.all([tools.wait({session_id:1})])
text(await tools.exec_command({cmd:"echo later"}))"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "later",
        "wall_time_seconds": 0.1,
        "exit_code": 0,
        "output": "later"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    assert_eq!(
        operations[1]
            .command()
            .and_then(|command| command.parsed_script()),
        Some("echo later")
    );
    assert!(operations[1]
        .command()
        .and_then(|command| command.result())
        .is_none());
    assert_eq!(execution.unresolved_results().len(), 1);

    let input = r#"if (flag) {
  text(await tools.exec_command({cmd:"conditional"}));
}
text(await tools.exec_command({cmd:"after"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "maybe",
        "wall_time_seconds": 0.1,
        "exit_code": 0,
        "output": "maybe conditional"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    let after = operations[1].command().expect("after command");
    assert_eq!(after.parsed_script(), Some("after"));
    assert!(after.result().is_none());
    assert_eq!(execution.unresolved_results().len(), 1);

    let input = "const broken = \"unterminated\ntext(await tools.exec_command({cmd:\"later\"}));";
    let session = exec_session(input, json!([]));
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    assert!(operations[0].unsupported().is_some());
    assert!(operations
        .iter()
        .all(|operation| operation.command().is_none()));

    let input = r#"if (flag) { doWork(); } text(await tools.exec_command({cmd:"same line"}));"#;
    let output = exec_output(vec![chunk_text(json!({
        "chunk_id": "same-line",
        "wall_time_seconds": 0.1,
        "exit_code": 0,
        "output": "ok"
    }))]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    let command = operations[1].command().expect("same-line command");
    assert_eq!(command.parsed_script(), Some("same line"));
    // The control block may emit internally even without a literal text(...)
    // token, so the unknown emission barrier remains.
    assert!(command.result().is_none());
    assert_eq!(execution.unresolved_results().len(), 1);
}

#[test]
fn operations_reject_malformed_strings_and_bound_deep_literals() {
    let input = "text(await tools.exec_command({cmd:\"echo one\ntwo\"}));";
    let session = exec_session(input, json!([]));
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    assert!(operations[0].unsupported().is_some());
    assert!(executed_commands(&session).is_empty());

    let input = r#"text(await tools.exec_command({cmd:"echo \xZZ"}));"#;
    let session = exec_session(input, json!([]));
    assert!(executed_commands(&session).is_empty());
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    assert!(operations[0].unsupported().is_some());

    let input = r#"text(await tools.exec_command({cmd:`echo \$`}));"#;
    let session = exec_session(input, json!([]));
    assert_eq!(executed_commands(&session), ["echo $"]);

    let depth = 5_000usize;
    let nested = format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
    let input = format!("text(await tools.custom_tool({{value: {nested}}}));");
    let session = exec_session(&input, json!([]));
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 1);
    let generic = operations[0].generic().expect("generic");
    assert!(generic
        .arguments()
        .unsupported_field("value")
        .is_some_and(|raw| raw.starts_with("[[[")));
}

#[test]
fn operations_adversarial_cases_match_across_prefixes() {
    let rows = [
        custom_call_row(
            2,
            "call-a",
            r#"await tools.exec_command({cmd:"first"}); text(await tools.exec_command({cmd:"second"}));"#,
        ),
        custom_output_row(
            3,
            "call-a",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c2",
                "wall_time_seconds": 0.2,
                "exit_code": 7,
                "output": "boom"
            }))]),
        ),
        custom_call_row(
            4,
            "call-b",
            r#"text(await tools.exec_command({cmd: dynamicValue})); text(await tools.exec_command({cmd:"second"}));"#,
        ),
        custom_output_row(
            5,
            "call-b",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c3",
                "wall_time_seconds": 0.3,
                "exit_code": 3,
                "output": "dynamic"
            }))]),
        ),
        custom_call_row(
            6,
            "call-c",
            r#"const value = compute();
text(await tools.exec_command({cmd:"later", workdir: dirExpr}));"#,
        ),
        custom_output_row(
            7,
            "call-c",
            exec_output(vec![input_text(r#"{"accepted":true}"#)]),
        ),
        custom_call_row(
            8,
            "call-d",
            r#"store('x', 'async (cmd) => tools.exec_command({cmd})');
await eval(load('x'))('echo one');
store('x', 'plain string');
await eval(load('x'))('echo two');"#,
        ),
        custom_output_row(9, "call-d", exec_output(vec![input_text("done")])),
        custom_call_row(
            10,
            "call-e",
            "await eval(load('missing'))('first');\ntext(await tools.exec_command({cmd:\"after barrier\"}));",
        ),
        custom_output_row(
            11,
            "call-e",
            exec_output(vec![
                input_text("UNKNOWN-OUTPUT"),
                chunk_text(json!({
                    "chunk_id": "later",
                    "wall_time_seconds": 0.1,
                    "exit_code": 0,
                    "output": "after barrier"
                })),
            ]),
        ),
        custom_call_row(
            12,
            "call-f",
            r#"await eval(load('missing'))('recovered');"#,
        ),
        custom_output_row(
            13,
            "call-f",
            exec_output(vec![input_text("55555")]),
        ),
        owned_command_row(
            14,
            "native-f",
            "recovered",
            "C:/repo",
            Some(55555),
            "call-f",
            12050,
            12150,
            "completed",
            0,
            "recovered done",
        ),
        custom_call_row(
            15,
            "call-g",
            r#"text(await tools.write_stdin({session_id:55555,chars:""}));"#,
        ),
        custom_output_row(
            16,
            "call-g",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "polled"
            }))]),
        ),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let dir = crate::temp::TestDir::new("operations-adversarial");
    let path = dir.join("rollout-adversarial.jsonl");
    std::fs::write(&path, &text).unwrap();

    let offline = import("codex", &path).unwrap();
    let offline_fingerprint = fingerprint(&offline);
    let mut incremental = Ingestor::new("codex", &path).unwrap();
    for chunk in text.as_bytes().chunks(53) {
        incremental.push(chunk);
    }
    let live = incremental.finish();
    assert_eq!(fingerprint(&live), offline_fingerprint);

    let (mut playback, finished) = Playback::load("codex", &path).unwrap();
    let mut finalized = Some(finished);
    let lines: Vec<&[u8]> = text
        .as_bytes()
        .split_inclusive(|byte| *byte == b'\n')
        .collect();
    let total = lines.len();
    let positions: Vec<Option<Duration>> = (1..=total)
        .map(|line| playback.position(line).map(|(at, _)| at))
        .collect();
    for line in [total, total / 2, 1, total / 3, total] {
        let at = positions[line - 1].unwrap_or(Duration::ZERO);
        playback.seek(at, &mut finalized);
        let due = positions
            .iter()
            .filter(|position| position.is_some_and(|position| position <= at))
            .count();
        let mut prefix = Ingestor::new("codex", &path).unwrap();
        let mut start = 0usize;
        for row in playback_positions(text.as_bytes(), due) {
            prefix.push(&text.as_bytes()[start..row]);
            start = row;
        }
        let expected = if due == total {
            prefix.finish()
        } else {
            prefix.snapshot().clone()
        };
        let actual = playback.open().or(finalized.as_ref()).unwrap();
        assert_eq!(
            fingerprint(actual),
            fingerprint(&expected),
            "seek line {line}"
        );
    }
}

fn exhaustive_provenance_for_test(session: &Session, id: &str) -> Vec<String> {
    let access = session.access();
    access
        .execution(id)
        .map(|execution| execution.recovered_command_provenance())
        .or_else(|| {
            access.executions().find_map(|execution| {
                let lines = execution.recovered_command_provenance_for(id);
                (!lines.is_empty()).then_some(lines)
            })
        })
        .unwrap_or_default()
}

fn assert_provenance_index_matches_exhaustive(session: &Session) -> Vec<(String, Vec<String>)> {
    let access = session.access();
    let _projection = session.semantic_projection();
    for execution in access.executions() {
        let id = execution.id();
        assert!(
            session
                .semantic_projection()
                .recovered_provenance
                .contains_key(id),
            "index missing explicit entry for execution {id}"
        );
    }
    let mut nonempty = Vec::new();
    for activity in &session.activities {
        let expected = exhaustive_provenance_for_test(session, &activity.id);
        let actual = session
            .semantic_projection()
            .recovered_provenance
            .get(&activity.id)
            .cloned()
            .unwrap_or_default();
        assert_eq!(actual, expected, "provenance mismatch for {}", activity.id);
        if !actual.is_empty() {
            nonempty.push((activity.id.clone(), actual));
        }
    }
    for key in session.semantic_projection().recovered_provenance.keys() {
        assert!(
            session
                .activities
                .iter()
                .any(|activity| &activity.id == key),
            "index contains unknown target {key}"
        );
    }
    assert!(exhaustive_provenance_for_test(session, "missing-provenance-id").is_empty());
    assert!(session
        .semantic_projection()
        .recovered_provenance
        .get("missing-provenance-id")
        .is_none_or(Vec::is_empty));
    let _ = access;
    nonempty
}

fn metadata_text_for_test(session: &Session, activity: &Activity) -> String {
    crate::execution::metadata(session, activity)
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn rename_activity_id(session: &mut Session, old: &str, new: &str) {
    for activity in session.activities.iter_mut() {
        let activity = std::sync::Arc::make_mut(activity);
        if activity.id == old {
            activity.id = new.to_owned();
        }
    }
    for activity in session.activities.iter_mut() {
        let activity = std::sync::Arc::make_mut(activity);
        for link in &mut activity.links {
            match link {
                Link::Parent { parent, .. } if parent == old => *parent = new.to_owned(),
                Link::RequestedBy(parent) if parent == old => *parent = new.to_owned(),
                _ => (),
            }
        }
    }
    session.invalidate_semantic_projection();
}

fn two_recovered_commands_session() -> Session {
    let input = r#"await eval(load('missing'))('first');
await eval(load('missing'))('second');"#;
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "start"),
        custom_call_row(2, "call-multi", input),
        custom_output_row(3, "call-multi", exec_output(vec![input_text("43545")])),
        owned_command_row(
            4,
            "native-a",
            "first",
            "C:/repo",
            Some(43545),
            "call-multi",
            2050,
            2150,
            "completed",
            0,
            "first done",
        ),
        owned_command_row(
            5,
            "native-b",
            "second",
            "C:/repo",
            Some(43546),
            "call-multi",
            2060,
            2160,
            "completed",
            0,
            "second done",
        ),
        usage("r1", 10, 2),
    ];
    codex_rows(&rows)
}

fn two_recovered_executions_session() -> Session {
    let rows = vec![
        user(1, "first"),
        custom_call_row(2, "call-one", r#"await eval(load('missing'))('one');"#),
        custom_output_row(3, "call-one", exec_output(vec![input_text("111")])),
        owned_command_row(
            4,
            "native-one",
            "one",
            "C:/repo",
            Some(111),
            "call-one",
            2050,
            2150,
            "completed",
            0,
            "one done",
        ),
        custom_call_row(5, "call-two", r#"await eval(load('missing'))('two');"#),
        custom_output_row(6, "call-two", exec_output(vec![input_text("222")])),
        owned_command_row(
            7,
            "native-two",
            "two",
            "C:/repo",
            Some(222),
            "call-two",
            2060,
            2160,
            "completed",
            0,
            "two done",
        ),
        usage("r1", 10, 2),
    ];
    codex_rows(&rows)
}

#[test]
fn recovered_provenance_index_matches_exhaustive_on_fixtures() {
    for (adapter, file) in [
        ("codex", "codex.jsonl"),
        ("codex", "greeting-codex.jsonl"),
        ("codex", "window.jsonl"),
        ("codex", "context-window.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
        ("gev", "gev/need/events.jsonl"),
    ] {
        let session = load(adapter, file);
        assert_provenance_index_matches_exhaustive(&session);
    }
    // Explicit turn boundaries retain each recovered command's provenance.
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "first turn"),
        custom_call_row(2, "call-turn-1", r#"await eval(load('missing'))('one');"#),
        custom_output_row(3, "call-turn-1", exec_output(vec![input_text("111")])),
        owned_command_row(
            4,
            "native-turn-1",
            "one",
            "C:/repo",
            Some(111),
            "call-turn-1",
            2050,
            2150,
            "completed",
            0,
            "one done",
        ),
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}),
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t2"}}),
        user(5, "second turn"),
        custom_call_row(6, "call-turn-2", r#"await eval(load('missing'))('two');"#),
        custom_output_row(7, "call-turn-2", exec_output(vec![input_text("222")])),
        owned_command_row(
            8,
            "native-turn-2",
            "two",
            "C:/repo",
            Some(222),
            "call-turn-2",
            2060,
            2160,
            "completed",
            0,
            "two done",
        ),
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t2"}}),
        usage("r1", 10, 2),
    ];
    let turns = codex_rows(&rows);
    let nonempty = assert_provenance_index_matches_exhaustive(&turns);
    assert_eq!(turns.access().turns().count(), 2);
    assert_eq!(
        nonempty
            .iter()
            .filter(|(_, lines)| {
                lines[0].starts_with("Recovered command · invocation-level evidence · Recorded")
            })
            .count(),
        4
    );
}

#[test]
fn recovered_provenance_index_has_explicit_empty_execution_entries() {
    let session = load("codex", "codex.jsonl");
    let projection = session.semantic_projection();
    let mut executions = 0usize;
    let mut empty_entries = 0usize;
    for execution in session.access().executions() {
        executions += 1;
        let id = execution.id();
        let entry = projection
            .recovered_provenance
            .get(id)
            .unwrap_or_else(|| panic!("missing explicit provenance entry for execution {id}"));
        assert_eq!(entry, &exhaustive_provenance_for_test(&session, id));
        if entry.is_empty() {
            empty_entries += 1;
        }
    }
    assert!(executions > 0, "fixture should contain executions");
    assert!(
        empty_entries > 0,
        "fixture should exercise explicit empty execution entries"
    );
}

#[test]
fn recovered_provenance_index_preserves_multiplicity_ambiguity_and_identity() {
    let mut session = two_recovered_commands_session();
    let access = session.access();
    let execution_id = access
        .executions()
        .next()
        .expect("execution")
        .id()
        .to_owned();
    let command_ids: Vec<String> = access
        .executions()
        .next()
        .expect("execution")
        .commands()
        .map(|command| command.id().to_owned())
        .collect();
    assert_eq!(command_ids.len(), 2);
    let before = assert_provenance_index_matches_exhaustive(&session);
    assert!(before.iter().any(|(id, lines)| {
        id == &execution_id
            && lines == &vec![
                "Recovered commands · invocation-level evidence · Recorded · expression ownership unresolved".to_owned(),
            ]
    }));
    for command_id in &command_ids {
        let projection = session.semantic_projection();
        assert_eq!(
            projection.recovered_provenance.get(command_id),
            Some(&vec![
                "Recovered command · invocation-level evidence · Recorded · expression ownership unresolved".to_owned()
            ])
        );
    }
    let execution_activity = session
        .activities
        .iter()
        .find(|activity| activity.id == execution_id)
        .unwrap();
    assert!(metadata_text_for_test(&session, execution_activity)
        .contains("Recovered commands · invocation-level evidence · Recorded · expression ownership unresolved"));

    // Mixing evidence from two recovered commands in one execution removes
    // the concrete evidence label instead of choosing one arbitrarily.
    let second_command_id = command_ids[1].clone();
    let _ = access;
    let second_command = session
        .activities
        .iter_mut()
        .map(std::sync::Arc::make_mut)
        .find(|activity| activity.id == second_command_id)
        .unwrap();
    for link in &mut second_command.links {
        if let Link::Parent { evidence, .. } = link {
            *evidence = Evidence::Inferred;
        }
    }
    session.invalidate_semantic_projection();
    let after = assert_provenance_index_matches_exhaustive(&session);
    assert!(after.iter().any(|(id, lines)| {
        id == &execution_id
            && lines
                == &vec![
                "Recovered commands · invocation-level evidence · expression ownership unresolved"
                    .to_owned(),
            ]
    }));
    let projection = session.semantic_projection();
    assert_eq!(
        projection.recovered_provenance.get(&command_ids[0]),
        Some(&vec![
            "Recovered command · invocation-level evidence · Recorded · expression ownership unresolved".to_owned()
        ])
    );
    assert_eq!(
        projection.recovered_provenance.get(&command_ids[1]),
        Some(&vec![
            "Recovered command · invocation-level evidence · Inferred · expression ownership unresolved".to_owned()
        ])
    );
}

#[test]
fn recovered_provenance_index_preserves_duplicate_native_and_invocation_ids() {
    // Duplicate native identifiers target the first matching execution in
    // execution order while retaining per-command multiplicity.
    let mut session = two_recovered_executions_session();
    let (first_execution, second_execution, first_command, second_command) = {
        let access = session.access();
        let executions: Vec<_> = access.executions().collect();
        let first_execution = executions
            .iter()
            .find(|execution| execution.call_id().as_deref() == Some("call-one"))
            .unwrap()
            .id()
            .to_owned();
        let second_execution = executions
            .iter()
            .find(|execution| execution.call_id().as_deref() == Some("call-two"))
            .unwrap()
            .id()
            .to_owned();
        let first_command = access
            .execution(&first_execution)
            .unwrap()
            .commands()
            .next()
            .unwrap()
            .id()
            .to_owned();
        let second_command = access
            .execution(&second_execution)
            .unwrap()
            .commands()
            .next()
            .unwrap()
            .id()
            .to_owned();
        (
            first_execution,
            second_execution,
            first_command,
            second_command,
        )
    };
    rename_activity_id(&mut session, &first_command, "duplicate-native");
    rename_activity_id(&mut session, &second_command, "duplicate-native");
    assert_provenance_index_matches_exhaustive(&session);
    let duplicate_native = session
        .semantic_projection()
        .recovered_provenance
        .get("duplicate-native")
        .cloned()
        .expect("duplicate native target");
    assert_eq!(duplicate_native.len(), 1);
    assert!(
        duplicate_native[0].starts_with("Recovered command · invocation-level evidence · Recorded")
    );

    // Duplicate invocation identifiers collapse resolution to the first
    // source-order activity with that identifier.
    rename_activity_id(&mut session, &second_execution, &first_execution);
    assert_provenance_index_matches_exhaustive(&session);
    let duplicate_invocation = session
        .semantic_projection()
        .recovered_provenance
        .get(&first_execution)
        .cloned()
        .expect("first invocation target");
    assert!(duplicate_invocation[0].starts_with("Recovered commands"));
    let first_activity = session
        .activities
        .iter()
        .find(|activity| activity.id == first_execution)
        .unwrap();
    assert!(metadata_text_for_test(&session, first_activity).contains(&duplicate_invocation[0]));
    // Missing references and identifiers resolve to no notice.
    assert!(exhaustive_provenance_for_test(&session, "absent-id").is_empty());
}

#[test]
fn recovered_provenance_index_handles_late_association_and_playback_prefix() {
    let mut rows = vec![
        user(1, "late"),
        custom_call_row(2, "call-late", r#"await eval(load('missing'))('late');"#),
        custom_output_row(3, "call-late", exec_output(vec![input_text("43545")])),
        usage("r1", 1, 1),
        owned_command_row(
            4,
            "native-late",
            "late",
            "C:/repo",
            Some(43545),
            "call-late",
            2050,
            2150,
            "completed",
            0,
            "done",
        ),
    ];
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &rows[..4] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let before = reader.snapshot().clone();
    let invocation_id = before.access().executions().next().unwrap().id().to_owned();
    assert_provenance_index_matches_exhaustive(&before);
    assert!(exhaustive_provenance_for_test(&before, &invocation_id).is_empty());
    reader.push(format!("{}\n", rows[4]).as_bytes());
    let live = reader.snapshot();
    assert_provenance_index_matches_exhaustive(live);
    assert!(!exhaustive_provenance_for_test(live, &invocation_id).is_empty());
    // The older snapshot revision keeps its own (empty) provenance index.
    assert!(exhaustive_provenance_for_test(&before, &invocation_id).is_empty());
    let finalized = reader.finish();
    assert_provenance_index_matches_exhaustive(&finalized);
    assert!(!finalized
        .semantic_projection()
        .recovered_provenance
        .get(&invocation_id)
        .is_none_or(Vec::is_empty));
    assert!(before
        .semantic_projection()
        .recovered_provenance
        .get(&invocation_id)
        .is_none_or(Vec::is_empty));

    // Playback prefixes before the late command row lack provenance; prefixes
    // that include it rebuild the indexed notice identically.
    let text: String = rows
        .iter_mut()
        .enumerate()
        .map(|(index, row)| {
            row["timestamp"] = json!(format!("2026-01-01T00:00:{index:02}.000Z"));
            format!("{row}\n")
        })
        .collect();
    let dir = crate::temp::TestDir::new("recovered-provenance-playback");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, &text).unwrap();
    let offline = import("codex", &path).unwrap();
    assert_provenance_index_matches_exhaustive(&offline);
    let (mut playback, finished) = Playback::load("codex", &path).unwrap();
    let mut finalized = Some(finished);
    let total = text.lines().count();
    let positions: Vec<Option<Duration>> = (1..=total)
        .map(|line| playback.position(line).map(|(at, _)| at))
        .collect();
    for (line, expect_provenance) in [(4usize, false), (total, true)] {
        let at = positions[line - 1].unwrap_or(Duration::ZERO);
        playback.seek(at, &mut finalized);
        let due = positions
            .iter()
            .filter(|position| position.is_some_and(|position| position <= at))
            .count();
        let mut prefix = Ingestor::new("codex", &path).unwrap();
        let mut start = 0usize;
        for row in playback_positions(text.as_bytes(), due) {
            prefix.push(&text.as_bytes()[start..row]);
            start = row;
        }
        let expected = if due == total {
            prefix.finish()
        } else {
            prefix.snapshot().clone()
        };
        let actual = playback.open().or(finalized.as_ref()).unwrap();
        assert_provenance_index_matches_exhaustive(actual);
        assert_provenance_index_matches_exhaustive(&expected);
        let actual_id = actual.access().executions().next().unwrap().id().to_owned();
        assert_eq!(
            !exhaustive_provenance_for_test(actual, &actual_id).is_empty(),
            expect_provenance,
            "playback line {line}"
        );
    }
}

#[test]
fn recovered_provenance_index_cold_init_concurrency_and_invalidation() {
    let session = two_recovered_commands_session();
    assert!(!session.has_semantic_projection());
    let invocation = session
        .activities
        .iter()
        .find(|activity| matches!(activity.kind, Kind::Tool))
        .unwrap();
    let metadata = metadata_text_for_test(&session, invocation);
    assert!(session.has_semantic_projection());
    assert!(metadata.contains("Recovered commands · invocation-level evidence · Recorded"));
    let expected = assert_provenance_index_matches_exhaustive(&session);
    assert!(!expected.is_empty());

    let cold = two_recovered_commands_session();
    assert!(!cold.has_semantic_projection());
    let barrier = std::sync::Barrier::new(4);
    let results: Vec<(usize, BTreeMap<String, Vec<String>>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let session = &cold;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    let projection = session.semantic_projection();
                    (
                        projection as *const _ as usize,
                        projection.recovered_provenance.clone(),
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    let pointer = results[0].0;
    for (thread_pointer, index) in &results {
        assert_eq!(*thread_pointer, pointer);
        assert_eq!(index, &results[0].1);
    }
    assert_provenance_index_matches_exhaustive(&cold);
}

#[test]
fn recovered_native_command_requires_corroborated_yielded_identity() {
    let input = r#"await eval(load('missing'))('run');"#;

    let session = exec_native_session(
        input,
        exec_output(vec![input_text("no session token")]),
        vec![owned_command_row(
            4,
            "native-false",
            "run",
            "C:/repo",
            Some(73469),
            "call",
            2050,
            2150,
            "failed",
            1,
            "failed",
        )],
    );
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let command = execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("recovered command");
    assert!(command.is_recovered_native());
    assert_eq!(command.native_id(), Some("native-false"));
    assert_eq!(command.process_id().as_deref(), Some("73469"));
    assert_eq!(command.yielded_session_id(), None);
    assert!(!command.yielded());
    assert_eq!(command.status(), Status::Failed);
    assert_eq!(command.exit_code(), Some(1));
    assert_eq!(execution.unresolved_results().len(), 1);

    let session = exec_native_session(
        input,
        exec_output(vec![input_text("43545")]),
        vec![owned_command_row(
            4,
            "native-token",
            "run",
            "C:/repo",
            Some(43545),
            "call",
            2050,
            2150,
            "completed",
            0,
            "done",
        )],
    );
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let command = execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("recovered command");
    assert!(command.is_recovered_native());
    assert_eq!(command.process_id().as_deref(), Some("43545"));
    assert_eq!(command.yielded_session_id(), Some(43545));
    assert!(command.yielded());
    assert!(command.result().is_none());
    assert_eq!(execution.unresolved_results().len(), 1);

    let session = exec_native_session(
        input,
        exec_output(vec![chunk_text(json!({
            "chunk_id": "c1",
            "wall_time_seconds": 0.1,
            "session_id": 97595,
            "output": ""
        }))]),
        vec![owned_command_row(
            4,
            "native-json",
            "run",
            "C:/repo",
            Some(97595),
            "call",
            2050,
            2150,
            "completed",
            0,
            "done",
        )],
    );
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let command = execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("recovered command");
    assert!(command.is_recovered_native());
    assert_eq!(command.process_id().as_deref(), Some("97595"));
    assert_eq!(command.yielded_session_id(), Some(97595));
    assert_eq!(
        command.result().and_then(|result| result.session_id()),
        Some(97595)
    );
    assert!(execution.unresolved_results().is_empty());

    let session = exec_native_session(
        input,
        exec_output(vec![input_text("99999")]),
        vec![owned_command_row(
            4,
            "native-mismatch",
            "run",
            "C:/repo",
            Some(123),
            "call",
            2050,
            2150,
            "completed",
            0,
            "done",
        )],
    );
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let command = execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("recovered command");
    assert_eq!(command.yielded_session_id(), None);
    assert_eq!(execution.unresolved_results().len(), 1);
    assert_eq!(execution.unresolved_results()[0].text(), Some("99999"));
    assert_provenance_index_matches_exhaustive(&session);
}

#[test]
fn polls_use_process_identity_without_false_yield_and_prefer_explicit_session_identity() {
    let rows = vec![
        user(1, "long process"),
        custom_call_row(
            2,
            "call-proc",
            r#"await eval(load('missing'))('long process');"#,
        ),
        custom_output_row(3, "call-proc", exec_output(vec![])),
        custom_call_row(
            4,
            "poll-proc",
            r#"text(await tools.write_stdin({session_id:45706,chars:""}));"#,
        ),
        custom_output_row(
            5,
            "poll-proc",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p1",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "done"
            }))]),
        ),
        owned_command_row(
            6,
            "native-proc",
            "long process",
            "C:/repo",
            Some(45706),
            "call-proc",
            2050,
            2150,
            "completed",
            0,
            "done",
        ),
        usage("response-proc", 1, 1),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let origin = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-proc"))
        .expect("originating execution");
    let command = origin
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("recovered command");
    assert_eq!(command.process_id().as_deref(), Some("45706"));
    assert_eq!(command.yielded_session_id(), None);
    assert!(!command.yielded());
    let poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-proc"))
        .expect("poll execution");
    let poll = poll_execution
        .operations()
        .find_map(|operation| operation.poll().cloned())
        .expect("poll");
    assert_eq!(poll.session_id(), Some(45706));
    assert_eq!(
        poll.referenced_execution()
            .map(|activity| activity.id().to_owned()),
        Some(origin.id().to_owned())
    );
    assert_eq!(
        poll.referenced_command()
            .map(|activity| activity.id().to_owned()),
        origin
            .commands()
            .next()
            .map(|activity| activity.id().to_owned())
    );
    assert_eq!(poll.referenced_process_id().as_deref(), Some("45706"));
    assert!(!poll.reference_ambiguous());
    assert_provenance_index_matches_exhaustive(&session);

    let rows = vec![
        user(1, "reuse identity"),
        custom_call_row(
            2,
            "call-recovered",
            r#"await eval(load('missing'))('recovered');"#,
        ),
        custom_output_row(3, "call-recovered", exec_output(vec![])),
        custom_call_row(
            4,
            "call-explicit",
            r#"text(await tools.exec_command({cmd:"explicit"}));"#,
        ),
        custom_output_row(
            5,
            "call-explicit",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "partial"
            }))]),
        ),
        custom_call_row(
            6,
            "poll-reuse",
            r#"text(await tools.write_stdin({session_id:42,chars:""}));"#,
        ),
        custom_output_row(
            7,
            "poll-reuse",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "finished"
            }))]),
        ),
        owned_command_row(
            8,
            "native-recovered",
            "recovered",
            "C:/repo",
            Some(42),
            "call-recovered",
            2050,
            2150,
            "completed",
            0,
            "recovered done",
        ),
        owned_command_row(
            9,
            "native-explicit",
            "explicit",
            "C:/repo",
            Some(42),
            "call-explicit",
            4050,
            4150,
            "completed",
            0,
            "explicit done",
        ),
        usage("response-reuse", 1, 1),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let recovered_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-recovered"))
        .expect("recovered execution");
    let recovered_command = recovered_execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("recovered command");
    assert_eq!(recovered_command.process_id().as_deref(), Some("42"));
    assert_eq!(recovered_command.yielded_session_id(), None);
    assert!(!recovered_command.yielded());
    let explicit_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-explicit"))
        .expect("explicit execution");
    let explicit_command = explicit_execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("explicit command");
    assert_eq!(explicit_command.process_id().as_deref(), Some("42"));
    assert_eq!(explicit_command.yielded_session_id(), Some(42));
    let poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-reuse"))
        .expect("poll execution");
    let poll = poll_execution
        .operations()
        .find_map(|operation| operation.poll().cloned())
        .expect("poll");
    assert_eq!(
        poll.referenced_execution()
            .map(|activity| activity.id().to_owned()),
        Some(explicit_execution.id().to_owned())
    );
    assert_eq!(
        poll.referenced_command()
            .map(|activity| activity.id().to_owned()),
        explicit_execution
            .commands()
            .next()
            .map(|activity| activity.id().to_owned())
    );
    assert!(!poll.reference_ambiguous());
    assert_provenance_index_matches_exhaustive(&session);
}

#[test]
fn unsupported_emission_barriers_preserve_result_evidence() {
    let input = r#"store('x', 'plain string');
await eval(load('x'))('first');
text(await tools.exec_command({cmd:"echo second"}));"#;
    let output = exec_output(vec![
        input_text("FIRST"),
        chunk_text(json!({
            "chunk_id": "c2",
            "wall_time_seconds": 0.2,
            "exit_code": 0,
            "output": "second"
        })),
    ]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    let command = operations[1].command().expect("second command");
    assert_eq!(command.parsed_script(), Some("echo second"));
    assert!(command.result().is_none());
    let unresolved = execution.unresolved_results();
    assert_eq!(unresolved.len(), 2);
    assert_eq!(unresolved[0].text(), Some("FIRST"));
    assert_eq!(unresolved[1].exit_code(), Some(0));
    assert_eq!(unresolved[1].output(), Some("second"));

    let input = r#"await eval(load('missing'))('maybe');
text(await tools.exec_command({cmd:"one"}));
text(await tools.exec_command({cmd:"two"}));"#;
    let output = exec_output(vec![input_text("A"), input_text("B"), input_text("C")]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 3);
    assert!(operations[0].unsupported().is_some());
    assert!(operations[1]
        .command()
        .and_then(|command| command.result())
        .is_none());
    assert!(operations[2]
        .command()
        .and_then(|command| command.result())
        .is_none());
    let unresolved: Vec<_> = execution
        .unresolved_results()
        .iter()
        .map(|result| result.text().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(unresolved, ["A", "B", "C"]);

    let input = r#"await eval(load('missing'))('opaque');
text(await tools.write_stdin({session_id:42,chars:""}));"#;
    let output = exec_output(vec![
        input_text("OPAQUE"),
        chunk_text(json!({
            "chunk_id": "p1",
            "wall_time_seconds": 0.1,
            "session_id": 42,
            "exit_code": 0,
            "output": "identified"
        })),
    ]);
    let session = exec_session(input, output);
    let access = session.access();
    let execution = access.executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 2);
    assert!(operations[0].unsupported().is_some());
    let poll = operations[1].poll().expect("poll");
    assert_eq!(poll.result().and_then(|result| result.exit_code()), Some(0));
    assert_eq!(
        poll.result().and_then(|result| result.output()),
        Some("identified")
    );
    assert_eq!(poll.status(), Status::Completed);
    let unresolved = execution.unresolved_results();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].text(), Some("OPAQUE"));
}

#[test]
fn multiple_unsupported_expressions_and_recovered_commands_keep_invocation_ownership() {
    let input = r#"await eval(load('missing'))('first');
await eval(load('missing'))('second');"#;
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "start"),
        custom_call_row(2, "call-multi", input),
        custom_output_row(3, "call-multi", exec_output(vec![input_text("43545")])),
        owned_command_row(
            4,
            "native-a",
            "first",
            "C:/repo",
            Some(43545),
            "call-multi",
            2050,
            2150,
            "completed",
            0,
            "first done",
        ),
        owned_command_row(
            5,
            "native-b",
            "second",
            "C:/repo",
            Some(43546),
            "call-multi",
            2060,
            2160,
            "completed",
            0,
            "second done",
        ),
        usage("r1", 10, 2),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 1);
    let execution = rounds[0].executions().next().expect("execution");
    let operations: Vec<_> = execution.operations().collect();
    assert_eq!(operations.len(), 4);
    assert!(operations[0].unsupported().is_some());
    assert!(operations[1].unsupported().is_some());
    let commands: Vec<_> = operations
        .iter()
        .filter_map(|operation| operation.command().cloned())
        .collect();
    assert_eq!(commands.len(), 2);
    for command in &commands {
        assert!(command.is_recovered_native());
        assert_eq!(command.invocation_evidence(), Evidence::Recorded);
    }
    assert_eq!(commands[0].process_id().as_deref(), Some("43545"));
    assert_eq!(commands[0].yielded_session_id(), Some(43545));
    assert_eq!(commands[1].process_id().as_deref(), Some("43546"));
    assert_eq!(commands[1].yielded_session_id(), None);
    assert_eq!(execution.unresolved_results().len(), 1);

    let body = round_body(&session, rounds[0]);
    assert_eq!(body.matches("## Codex expression").count(), 2, "{body}");
    assert_eq!(
        body.matches("## Recovered native command").count(),
        2,
        "{body}"
    );
    let last_unsupported = body
        .rfind("## Codex expression")
        .expect("unsupported section");
    let recovered = body
        .find("## Recovered native command")
        .expect("recovered section");
    assert!(last_unsupported < recovered, "{body}");
    assert!(!body.contains("expression ownership unresolved"), "{body}");
    assert!(body.contains("Process · 43545"), "{body}");
    assert!(body.contains("Yielded · session 43545"), "{body}");
    assert!(!body.contains("Yielded · session 43546"), "{body}");
    assert!(!body.contains("## Unresolved Result"), "{body}");
    assert!(!body.contains("redefined helper"), "{body}");
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(metadata.contains("redefined helper"), "{metadata}");
    assert!(metadata.contains("Unresolved result · raw"), "{metadata}");
    assert_eq!(
        metadata
            .matches("Recovered commands · invocation-level evidence · Recorded · expression ownership unresolved")
            .count(),
        1,
        "{metadata}"
    );
    let metadata_lines = crate::execution::round_metadata(&session, rounds[0])
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        metadata_lines.contains("Recovered commands · invocation-level evidence · Recorded · expression ownership unresolved"),
        "{metadata_lines}"
    );
}

#[test]
fn codex_expression_detail_folds_long_raw_and_keeps_commands_and_metadata() {
    let marker = "LONG_EXPRESSION_MARKER";
    let long_input = format!(
        "await eval(load('missing'))('{marker}{}');",
        "x".repeat(300)
    );
    let rows = vec![
        user(1, "run long expression"),
        custom_call_row(2, "call-long", &long_input),
        custom_output_row(
            3,
            "call-long",
            exec_output(vec![input_text("MEANINGFUL-UNRESOLVED-PAYLOAD")]),
        ),
        owned_command_row(
            4,
            "native-long",
            "echo recovered actual command",
            "C:/repo",
            Some(5001),
            "call-long",
            2050,
            2250,
            "failed",
            1,
            "native output",
        ),
        usage("response-long", 10, 2),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 1);
    let raw_expression = rounds[0]
        .executions()
        .next()
        .expect("execution")
        .operations()
        .find_map(|operation| operation.unsupported().map(|op| op.raw().to_owned()))
        .expect("unsupported expression");

    let body = round_body(&session, rounds[0]);
    assert!(body.contains("## Execution · exec"), "{body}");
    assert!(!body.contains(marker), "{body}");
    assert!(!body.contains("redefined helper"), "{body}");
    assert!(!body.contains("## Unresolved Result"), "{body}");
    assert!(!body.contains("MEANINGFUL-UNRESOLVED-PAYLOAD"), "{body}");
    assert!(body.contains("## Recovered native command"), "{body}");
    assert!(body.contains("echo recovered actual command"), "{body}");
    assert!(!body.contains("expression ownership unresolved"), "{body}");
    assert!(body.contains("Process · 5001"), "{body}");
    assert!(body.contains("Outcome · Exit 1 · Failed"), "{body}");
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(
        metadata.contains("Recovered command · invocation-level evidence · Recorded · expression ownership unresolved"),
        "{metadata}"
    );

    let document = crate::session::document::round(&session, &rounds[0]);
    let expression = document
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            crate::session::document::BlockKind::Section(title) if title == "Codex expression" => {
                Some((block.section_key.clone(), block.collapsed))
            }
            _ => None,
        })
        .expect("codex expression section");
    assert!(expression.1, "long expression is folded by default");
    let mut expansion = std::collections::BTreeMap::new();
    expansion.insert(expression.0, true);
    let expanded = crate::session::round_content_with_expansion(&session, rounds[0], &expansion);
    assert!(expanded.contains("## Codex expression"), "{expanded}");
    assert!(expanded.contains(&raw_expression), "{expanded}");
    assert!(
        expanded.contains("echo recovered actual command"),
        "{expanded}"
    );

    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(
        metadata.contains("redefined helper is not a recognized literal pattern"),
        "{metadata}"
    );
    assert!(metadata.contains(marker), "{metadata}");
    assert!(
        metadata.contains("MEANINGFUL-UNRESOLVED-PAYLOAD"),
        "{metadata}"
    );
    let metadata_screen = crate::execution::round_metadata(&session, rounds[0])
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        metadata_screen
            .contains("Codex expression · redefined helper is not a recognized literal pattern"),
        "{metadata_screen}"
    );
}

#[test]
fn codex_expression_detail_combines_recognized_expression_with_its_command() {
    let rows = vec![
        user(1, "run recognized"),
        custom_call_row(
            2,
            "call-recognized",
            r#"text(await tools.exec_command({cmd:"echo recognized"}));"#,
        ),
        custom_output_row(
            3,
            "call-recognized",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c1",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "recognized output"
            }))]),
        ),
        owned_command_row(
            4,
            "native-recognized",
            "echo recognized",
            "C:/repo",
            Some(6001),
            "call-recognized",
            2050,
            2150,
            "completed",
            0,
            "recognized output",
        ),
        usage("response-recognized", 10, 2),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    let execution = rounds[0].executions().next().expect("execution");
    let command = execution
        .operations()
        .find_map(|operation| operation.command().cloned())
        .expect("command");
    assert!(!command.is_recovered_native());
    assert!(command.native().is_some());

    let body = round_body(&session, rounds[0]);
    assert!(body.contains("## Execution · exec"), "{body}");
    assert!(body.contains("echo recognized"), "{body}");
    assert_eq!(body.matches("echo recognized").count(), 1, "{body}");
    assert!(!body.contains("text(await tools.exec_command"), "{body}");
    assert!(!body.contains("## Codex expression"), "{body}");
    assert!(!body.contains("## Recovered native command"), "{body}");
    assert!(!body.contains("## Command 1"), "{body}");
}

#[test]
fn codex_expression_without_recovered_command_remains_visible_without_notice() {
    let session = exec_session(
        "await eval(load('missing'))('no native command');",
        exec_output(vec![input_text("payload only")]),
    );
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    let body = round_body(&session, rounds[0]);
    assert!(body.contains("## Codex expression"), "{body}");
    assert!(
        body.contains("eval(load('missing'))('no native command')"),
        "{body}"
    );
    assert!(!body.contains("## Recovered native command"), "{body}");
    assert!(!body.contains("## Unresolved Result"), "{body}");
    assert!(!body.contains("payload available in Metadata"), "{body}");
    assert!(!body.contains("Not interpreted"), "{body}");
}

#[test]
fn process_lifecycles_handle_reused_ids_successive_polls_and_native_evidence() {
    let rows = vec![
        user(1, "two lifecycles"),
        custom_call_row(
            2,
            "call-1",
            "text(await tools.exec_command({cmd:\"first lifetime\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "call-1",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c1",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "one"
            }))]),
        ),
        custom_call_row(
            4,
            "poll-1",
            "text(await tools.write_stdin({session_id:42,chars:\"\"}));",
        ),
        custom_output_row(
            5,
            "poll-1",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p1",
                "wall_time_seconds": 0.1,
                "exit_code": 1,
                "output": "failed one"
            }))]),
        ),
        owned_command_row(
            6,
            "native-1",
            "first lifetime",
            "C:/repo",
            Some(42),
            "call-1",
            2050,
            2150,
            "failed",
            1,
            "failed one",
        ),
        custom_call_row(
            7,
            "call-2",
            "text(await tools.exec_command({cmd:\"second lifetime\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            8,
            "call-2",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c2",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "two"
            }))]),
        ),
        custom_call_row(
            9,
            "poll-2",
            "text(await tools.write_stdin({session_id:42,chars:\"\"}));",
        ),
        custom_output_row(
            10,
            "poll-2",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p2",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "done two"
            }))]),
        ),
        owned_command_row(
            11,
            "native-2",
            "second lifetime",
            "C:/repo",
            Some(42),
            "call-2",
            4050,
            4150,
            "completed",
            0,
            "done two",
        ),
    ];
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &rows[..8] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let second_running = reader.snapshot();
    let access = second_running.access();
    let second = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-2"))
        .expect("second lifecycle");
    let second_command = second
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .expect("second yielded command");
    assert_eq!(second_command.yielded_session_id(), Some(42));
    assert_eq!(second_command.status(), Status::Running);
    assert_eq!(second_command.exit_code(), None);
    assert_eq!(second.status(), Status::Running);

    for row in &rows[8..10] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let second_polled = reader.snapshot();
    let access = second_polled.access();
    let first = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-1"))
        .unwrap();
    let second = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-2"))
        .unwrap();
    let second_command = second
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .unwrap();
    assert_eq!(second_command.status(), Status::Completed);
    assert_eq!(second_command.exit_code(), Some(0));
    let second_poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-2"))
        .unwrap();
    let second_poll = second_poll_execution
        .operations()
        .find_map(|operation| operation.poll().cloned())
        .unwrap();
    assert_eq!(
        second_poll
            .referenced_execution()
            .map(|activity| activity.id().to_owned()),
        Some(second.id().to_owned())
    );
    assert!(second_poll.referenced_command().is_none());
    let first_poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-1"))
        .unwrap();
    let first_poll = first_poll_execution
        .operations()
        .find_map(|operation| operation.poll().cloned())
        .unwrap();
    assert_eq!(
        first_poll
            .referenced_command()
            .map(|activity| activity.id().to_owned()),
        first
            .commands()
            .next()
            .map(|command| command.id().to_owned())
    );
    assert_eq!(
        first_poll
            .referenced_execution()
            .map(|activity| activity.id().to_owned()),
        Some(first.id().to_owned())
    );

    reader.push(format!("{}\n", rows[10]).as_bytes());
    let finished = reader.finish();
    let access = finished.access();
    let first = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-1"))
        .unwrap();
    let second = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-2"))
        .unwrap();
    let first_command = first
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .unwrap();
    let second_command = second
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .unwrap();
    assert_eq!(first_command.native_id(), Some("native-1"));
    assert_eq!(first_command.exit_code(), Some(1));
    assert_eq!(first_command.status(), Status::Failed);
    assert_eq!(second_command.native_id(), Some("native-2"));
    assert_eq!(second_command.exit_code(), Some(0));
    assert_eq!(second_command.status(), Status::Completed);
    assert_eq!(
        first_command.duration(),
        Some((Duration::from_millis(100), DurationSource::Recorded))
    );
    assert_eq!(
        second_command.duration(),
        Some((Duration::from_millis(100), DurationSource::Recorded))
    );
    let second_poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-2"))
        .unwrap();
    let second_poll = second_poll_execution
        .operations()
        .find_map(|operation| operation.poll().cloned())
        .unwrap();
    assert_eq!(
        second_poll
            .referenced_command()
            .map(|activity| activity.id().to_owned()),
        second
            .commands()
            .next()
            .map(|command| command.id().to_owned())
    );
}

#[test]
fn duplicate_late_and_ambiguous_polls_preserve_completed_and_unresolved_state() {
    let rows = vec![
        user(1, "duplicate polls"),
        custom_call_row(
            2,
            "call-dup",
            "text(await tools.exec_command({cmd:\"dup task\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "call-dup",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "partial"
            }))]),
        ),
        custom_call_row(
            4,
            "poll-first",
            "text(await tools.write_stdin({session_id:42,chars:\"\"}));",
        ),
        custom_output_row(
            5,
            "poll-first",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p1",
                "wall_time_seconds": 0.1,
                "exit_code": 1,
                "output": "failed"
            }))]),
        ),
        custom_call_row(
            6,
            "poll-duplicate",
            "text(await tools.write_stdin({session_id:42,chars:\"\"}));",
        ),
        custom_output_row(
            7,
            "poll-duplicate",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p2",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "rewritten"
            }))]),
        ),
        custom_call_row(
            8,
            "poll-unknown",
            "text(await tools.write_stdin({session_id:77,chars:\"\"}));",
        ),
        custom_output_row(
            9,
            "poll-unknown",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p3",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "nothing"
            }))]),
        ),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let original = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-dup"))
        .unwrap();
    let command = original
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .unwrap();
    assert_eq!(command.status(), Status::Failed);
    assert_eq!(command.exit_code(), Some(1));
    let duplicate = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-duplicate"))
        .unwrap();
    let duplicate_poll = duplicate
        .operations()
        .next()
        .and_then(|operation| operation.poll().cloned())
        .unwrap();
    assert_eq!(
        duplicate_poll
            .referenced_execution()
            .map(|activity| activity.id().to_owned()),
        Some(original.id().to_owned())
    );
    let unknown = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-unknown"))
        .unwrap();
    let unknown_poll = unknown
        .operations()
        .next()
        .and_then(|operation| operation.poll().cloned())
        .unwrap();
    assert!(unknown_poll.referenced_execution().is_none());
    assert!(unknown_poll.referenced_command().is_none());
    assert!(!unknown_poll.reference_ambiguous());
    assert_eq!(unknown_poll.referenced_process_id().as_deref(), Some("77"));

    let ambiguous_rows = vec![
        user(1, "ambiguous poll"),
        custom_call_row(
            2,
            "call-a",
            "text(await tools.exec_command({cmd:\"alpha\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "call-a",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "ca",
                "wall_time_seconds": 0.1,
                "session_id": 99,
                "output": "a"
            }))]),
        ),
        custom_call_row(
            4,
            "call-b",
            "text(await tools.exec_command({cmd:\"beta\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            5,
            "call-b",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "cb",
                "wall_time_seconds": 0.1,
                "session_id": 99,
                "output": "b"
            }))]),
        ),
        custom_call_row(
            6,
            "poll-ambiguous",
            "text(await tools.write_stdin({session_id:99,chars:\"\"}));",
        ),
        custom_output_row(
            7,
            "poll-ambiguous",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "pa",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "guess"
            }))]),
        ),
    ];
    let session = codex_rows(&ambiguous_rows);
    let access = session.access();
    let poll_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("poll-ambiguous"))
        .unwrap();
    let poll = poll_execution
        .operations()
        .next()
        .and_then(|operation| operation.poll().cloned())
        .unwrap();
    assert!(poll.reference_ambiguous());
    assert!(poll.referenced_execution().is_none());
    assert!(poll.referenced_command().is_none());
    for call in ["call-a", "call-b"] {
        let execution = access
            .executions()
            .find(|execution| execution.call_id().as_deref() == Some(call))
            .unwrap();
        let command = execution
            .operations()
            .next()
            .and_then(|operation| operation.command().cloned())
            .unwrap();
        assert_eq!(command.status(), Status::Running);
        assert_eq!(command.exit_code(), None);
    }
}

#[test]
fn wait_cell_poll_references_the_originating_command_and_execution() {
    let rows = [
        user(1, "cell task"),
        custom_call_row(
            2,
            "cell-call",
            "text(await tools.exec_command({cmd:\"cell lifetime\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "cell-call",
            json!("Script running with cell ID g1:2\nWall time 0.0 seconds\nOutput:\n"),
        ),
        function_call_row(4, "cell-wait", "wait", json!({"cell_id":"g1:2"})),
        function_output_row(
            5,
            "cell-wait",
            json!(json!({
                "chunk_id": "w",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "cell done"
            })
            .to_string()),
        ),
        owned_command_row(
            6,
            "native-cell",
            "cell lifetime",
            "C:/repo",
            Some(42),
            "cell-call",
            2050,
            2250,
            "completed",
            0,
            "cell done",
        ),
    ];
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &rows[..3] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let running = reader.snapshot();
    let access = running.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("cell-call"))
        .expect("cell execution");
    let command = execution
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .unwrap();
    assert_eq!(command.status(), Status::Running);
    assert_eq!(command.yielded_session_id(), None);

    for row in &rows[3..5] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let waited = reader.snapshot();
    let access = waited.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("cell-call"))
        .unwrap();
    let command = execution
        .operations()
        .next()
        .and_then(|operation| operation.command().cloned())
        .unwrap();
    assert_eq!(command.status(), Status::Completed);
    assert_eq!(command.exit_code(), Some(0));
    let wait_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("cell-wait"))
        .unwrap();
    let poll = wait_execution
        .operations()
        .next()
        .and_then(|operation| operation.poll().cloned())
        .unwrap();
    assert_eq!(poll.cell_id(), Some("g1:2"));
    assert_eq!(
        poll.referenced_execution()
            .map(|activity| activity.id().to_owned()),
        Some(execution.id().to_owned())
    );
    assert!(poll.referenced_command().is_none());

    reader.push(format!("{}\n", rows[5]).as_bytes());
    let finished = reader.finish();
    let access = finished.access();
    let wait_execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("cell-wait"))
        .unwrap();
    let poll = wait_execution
        .operations()
        .next()
        .and_then(|operation| operation.poll().cloned())
        .unwrap();
    assert_eq!(
        poll.referenced_command()
            .map(|activity| activity.id().to_owned()),
        access
            .executions()
            .find(|execution| execution.call_id().as_deref() == Some("cell-call"))
            .unwrap()
            .commands()
            .next()
            .map(|command| command.id().to_owned())
    );
    assert_eq!(poll.referenced_process_id().as_deref(), Some("42"));
}

#[test]
fn turn_and_round_expose_standalone_activities_children_counts_and_final_answers() {
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-a"}}),
        user(1, "request"),
        assistant(2, 1, "r1", "first answer"),
        json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"turn-a","item":{"type":"FileChange","status":"completed","id":"file-1"}}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"turn-a","item":{"type":"Agent","agent_thread_id":"child-1"}}}),
        json!({"type":"compacted","payload":{"previous_window_id":"old","window_id":"new","replacement_history":[]}}),
        user(3, "unsampled steer"),
        json!({"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"turn-a"}}),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let turn = access.turn("turn-a").unwrap();
    assert_eq!(turn.state(), TurnState::Interrupted);
    assert_eq!(turn.steering().count(), 1);
    assert!(turn
        .steering()
        .next()
        .unwrap()
        .content()
        .map(|value| value.to_string())
        .unwrap_or_default()
        .contains("unsampled steer"));
    let kinds: Vec<Kind> = turn
        .activities()
        .map(|activity| activity.kind().clone())
        .collect();
    assert!(kinds.contains(&Kind::FileChange));
    assert!(kinds.contains(&Kind::Child));
    assert!(kinds.contains(&Kind::Compaction));
    assert!(kinds.contains(&Kind::User));
    assert!(access.unassociated_activities().next().is_none());
    for activity in turn.activities() {
        if matches!(
            activity.kind(),
            Kind::FileChange | Kind::Child | Kind::Compaction
        ) {
            assert_eq!(activity.owner_turn_id(), Some("turn-a"));
            assert!(activity.owner_round_id().is_none());
        }
    }
    let round = turn.rounds().next().unwrap();
    assert!(round.standalone_activities().next().is_none());
    let answer = round.final_answer().expect("round final answer");
    assert_eq!(round.final_answers().count(), 1);
    assert!(answer.activity().is_some());
    assert!(answer
        .content()
        .map(|value| value.to_string())
        .unwrap_or_default()
        .contains("first answer"));
    assert_eq!(turn.final_answer().unwrap().round_id(), round.id());
    assert_eq!(
        turn.counts(),
        TurnCounts {
            rounds: 1,
            executions: 0,
            commands: 0,
        }
    );
    let children: Vec<_> = round.children().collect();
    let lines: Vec<_> = children.iter().map(|child| child.line().unwrap()).collect();
    assert!(lines.windows(2).all(|window| window[0] <= window[1]));
    assert!(children
        .iter()
        .any(|child| matches!(child, RoundChild::Input(_))));
    assert!(children
        .iter()
        .any(|child| matches!(child, RoundChild::Output(_))));

    let mut synthesis = Session::default();
    let observation = |line| Observation {
        line,
        ordinal: None,
        event: "message".into(),
        observed_at: None,
        duration_ms: None,
        native: Default::default(),
    };
    let model = synthesis.activity(
        Kind::Model,
        Some("turn-a".into()),
        "round".into(),
        observation(1),
    );
    let model_id = model.id.clone();
    let linked = Activity {
        id: "linked-file".into(),
        turn: Some("turn-a".into()),
        kind: Kind::FileChange,
        records: vec![observation(2)],
        message_completion: None,
        links: vec![Link::Parent {
            parent: model_id.clone(),
            evidence: Evidence::Recorded,
        }],
        details: vec![],
        gaps: vec![],
        round: None,
    };
    let unlinked = Activity {
        id: "turn-only-file".into(),
        turn: Some("turn-a".into()),
        kind: Kind::FileChange,
        records: vec![observation(3)],
        message_completion: None,
        links: vec![],
        details: vec![],
        gaps: vec![],
        round: None,
    };
    synthesis.activities.push(std::sync::Arc::new(linked));
    synthesis.activities.push(std::sync::Arc::new(unlinked));
    let access = synthesis.access();
    let round = access.round(&model_id).unwrap();
    let standalone: Vec<_> = round
        .standalone_activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    assert_eq!(standalone, vec!["linked-file".to_owned()]);
    let activity = access.activity("turn-only-file").unwrap();
    assert_eq!(activity.owner_turn_id(), Some("turn-a"));
    assert!(activity.owner_round_id().is_none());
    assert!(access
        .turn("turn-a")
        .unwrap()
        .activities()
        .any(|activity| activity.id() == "turn-only-file"));
}

#[test]
fn execution_wall_excludes_ambiguous_and_unassociated_tool_evidence() {
    let mut session = Session::default();
    let observation = |line| Observation {
        line,
        ordinal: None,
        event: "message".into(),
        observed_at: None,
        duration_ms: None,
        native: Default::default(),
    };
    session.activity(
        Kind::Model,
        Some("turn-a".into()),
        "round-a".into(),
        observation(1),
    );
    let model_b = session
        .activity(
            Kind::Model,
            Some("turn-b".into()),
            "round-b".into(),
            observation(2),
        )
        .id
        .clone();
    let tool = |id: &str, turn: Option<&str>, parent: Option<&str>, line: usize| Activity {
        id: id.into(),
        turn: turn.map(str::to_owned),
        kind: Kind::Tool,
        records: vec![observation(line)],
        message_completion: None,
        links: parent
            .map(|parent| {
                vec![Link::Parent {
                    parent: parent.into(),
                    evidence: Evidence::Recorded,
                }]
            })
            .unwrap_or_default(),
        details: vec![],
        gaps: vec![],
        round: None,
    };
    session.activities.push(std::sync::Arc::new(tool(
        "bad-tool",
        Some("turn-a"),
        Some(&model_b),
        3,
    )));
    session.activities.push(std::sync::Arc::new(tool(
        "good-tool",
        Some("turn-b"),
        Some(&model_b),
        4,
    )));
    session
        .activities
        .push(std::sync::Arc::new(tool("orphan-tool", None, None, 5)));
    let access = session.access();
    assert_eq!(access.executions().count(), 3);
    assert!(access.ambiguous_activities().any(|a| a.id() == "bad-tool"));
    assert!(access
        .unassociated_activities()
        .any(|a| a.id() == "orphan-tool"));
    let projection = session.semantic_projection();
    assert_eq!(projection.execution_wall_count(), 1);
    let only = projection.execution_wall_activity(0).unwrap();
    assert_eq!(session.activities[only].id, "good-tool");
    assert_eq!(projection.execution_wall_slot_for_id("bad-tool"), None);
    assert_eq!(projection.execution_wall_slot_for_id("orphan-tool"), None);
    assert_eq!(projection.execution_wall_slot_for_id("good-tool"), Some(0));
    let supplementary = crate::session::document::supplementary_activities(&session);
    for id in ["bad-tool", "orphan-tool"] {
        assert!(supplementary
            .iter()
            .any(|(_, activity)| activity.id() == id));
    }
}

#[test]
fn contradictory_cross_turn_links_are_ambiguous_and_never_definitive() {
    let mut session = Session::default();
    let observation = |line| Observation {
        line,
        ordinal: None,
        event: "message".into(),
        observed_at: None,
        duration_ms: None,
        native: Default::default(),
    };
    let model_a = session
        .activity(
            Kind::Model,
            Some("turn-a".into()),
            "round-a".into(),
            observation(1),
        )
        .id
        .clone();
    let model_b = session
        .activity(
            Kind::Model,
            Some("turn-b".into()),
            "round-b".into(),
            observation(2),
        )
        .id
        .clone();
    let bad_assistant = Activity {
        id: "bad-assistant".into(),
        turn: Some("turn-a".into()),
        kind: Kind::Assistant,
        records: vec![observation(3)],
        message_completion: None,
        links: vec![Link::Parent {
            parent: model_b.clone(),
            evidence: Evidence::Recorded,
        }],
        details: vec![],
        gaps: vec![],
        round: None,
    };
    let bad_tool = Activity {
        id: "bad-tool".into(),
        turn: Some("turn-a".into()),
        kind: Kind::Tool,
        records: vec![observation(4)],
        message_completion: None,
        links: vec![Link::Parent {
            parent: model_b.clone(),
            evidence: Evidence::Recorded,
        }],
        details: vec![],
        gaps: vec![],
        round: None,
    };
    let good_tool = Activity {
        id: "good-tool".into(),
        turn: Some("turn-b".into()),
        kind: Kind::Tool,
        records: vec![observation(5)],
        message_completion: None,
        links: vec![Link::Parent {
            parent: model_b.clone(),
            evidence: Evidence::Recorded,
        }],
        details: vec![],
        gaps: vec![],
        round: None,
    };
    let bad_command = Activity {
        id: "bad-command".into(),
        turn: Some("turn-a".into()),
        kind: Kind::Command,
        records: vec![observation(6)],
        message_completion: None,
        links: vec![Link::Parent {
            parent: "good-tool".into(),
            evidence: Evidence::Recorded,
        }],
        details: vec![],
        gaps: vec![],
        round: None,
    };
    session.activities.push(std::sync::Arc::new(bad_assistant));
    session.activities.push(std::sync::Arc::new(bad_tool));
    session.activities.push(std::sync::Arc::new(good_tool));
    session.activities.push(std::sync::Arc::new(bad_command));
    let access = session.access();
    let ambiguous: BTreeSet<_> = access
        .ambiguous_activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    assert!(ambiguous.contains("bad-assistant"));
    assert!(ambiguous.contains("bad-tool"));
    assert!(ambiguous.contains("bad-command"));
    let unassociated: BTreeSet<_> = access
        .unassociated_activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    assert!(!unassociated.contains("bad-assistant"));
    assert!(!unassociated.contains("bad-tool"));
    assert!(!unassociated.contains("bad-command"));
    let turn_a: BTreeSet<_> = access
        .turn("turn-a")
        .unwrap()
        .activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    assert!(!turn_a.contains("bad-assistant"));
    assert!(!turn_a.contains("bad-tool"));
    assert!(!turn_a.contains("bad-command"));
    let turn_b: BTreeSet<_> = access
        .turn("turn-b")
        .unwrap()
        .activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    assert!(turn_b.contains("good-tool"));
    assert!(!turn_b.contains("bad-tool"));
    assert!(!turn_b.contains("bad-assistant"));
    let round_b = access.round(&model_b).unwrap();
    let executions: Vec<_> = round_b
        .executions()
        .map(|execution| execution.id().to_owned())
        .collect();
    assert_eq!(executions, vec!["good-tool".to_owned()]);
    assert!(round_b
        .output_activities()
        .all(|activity| activity.id() != "bad-assistant"));
    assert!(round_b
        .standalone_activities()
        .all(|activity| activity.id() != "bad-command"));
    for id in ["bad-assistant", "bad-tool", "bad-command"] {
        let activity = access.activity(id).unwrap();
        assert!(activity.owner_round_id().is_none());
        assert!(activity.owner_turn_id().is_none());
    }
    let round_a = access.round(&model_a).unwrap();
    assert!(round_a.executions().next().is_none());
}

#[test]
fn cross_turn_initial_request_fallback_never_borrows_another_turns_user_input() {
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-a"}}),
        user(1, "turn A request"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"function_call","turn_id":"turn-b","response_id":"rb","call_id":"call-b","name":"alpha","arguments":"{}"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"turn-b","response_id":"rb","usage":{"input_tokens":3,"output_tokens":1}}}),
        json!({"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"turn-a"}}),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let turn_a = access.turn("turn-a").unwrap();
    assert!(turn_a.initial_request().is_some());
    let turn_b = access.turn("turn-b").unwrap();
    assert!(
        turn_b.initial_request().is_none(),
        "turn B must not borrow turn A's user message"
    );
    let input_activities: Vec<_> = turn_b
        .rounds()
        .next()
        .unwrap()
        .input_activities()
        .map(|activity| activity.id().to_owned())
        .collect();
    assert!(input_activities.is_empty());
}

#[test]
fn late_context_and_contradictory_turn_status_do_not_reopen_completed_turns() {
    let late = codex_rows(&[
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.000Z","payload":{"type":"task_started","turn_id":"turn-a"}}),
        user(1, "done"),
        assistant(2, 1, "r1", "answer"),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"task_complete","turn_id":"turn-a","duration_ms":500}}),
        json!({"type":"turn_context","timestamp":"2026-01-01T00:00:10.000Z","payload":{"turn_id":"turn-a"}}),
    ]);
    let access = late.access();
    let turn = access.turn("turn-a").unwrap();
    assert_eq!(turn.state(), TurnState::Completed);
    assert_eq!(turn.completed_at_ms(), Some(1_767_225_604_000));
    assert_eq!(
        turn.duration(),
        Some((Duration::from_millis(500), DurationSource::Recorded))
    );

    let contradictory = codex_rows(&[
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.000Z","payload":{"type":"task_started","turn_id":"turn-r"}}),
        user(1, "contradiction"),
        assistant(2, 1, "r2", "answer"),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"task_complete","turn_id":"turn-r","status":"running"}}),
    ]);
    let access = contradictory.access();
    let turn = access.turn("turn-r").unwrap();
    assert_eq!(turn.state(), TurnState::Completed);
    assert!(!turn.is_open());
    assert!(turn.completed_at_ms().is_some());

    let conflicting = codex_rows(&[
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.000Z","payload":{"type":"task_started","turn_id":"turn-x"}}),
        user(1, "conflict"),
        assistant(2, 1, "rx", "answer"),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:04.000Z","payload":{"type":"task_complete","turn_id":"turn-x"}}),
        json!({"type":"event_msg","timestamp":"2026-01-01T00:00:05.000Z","payload":{"type":"turn_aborted","turn_id":"turn-x"}}),
    ]);
    let access = conflicting.access();
    assert_eq!(
        access.turn("turn-x").unwrap().state(),
        TurnState::Interrupted
    );
}

#[test]
fn execution_status_distinguishes_unreached_commands_and_aggregates_all_operations() {
    let unreached = exec_session(
        r#"text(await tools.exec_command({cmd:"reached"})); text(await tools.exec_command({cmd:"unreached"}));"#,
        exec_output(vec![chunk_text(json!({
            "chunk_id": "one",
            "wall_time_seconds": 0.1,
            "exit_code": 0,
            "output": "ok"
        }))]),
    );
    let access = unreached.access();
    let execution = access.executions().next().unwrap();
    let operations: Vec<_> = execution.operations().collect();
    let first = operations[0].command().unwrap();
    let second = operations[1].command().unwrap();
    assert!(first.has_execution_evidence());
    assert!(!first.is_parsed_only());
    assert!(!second.has_execution_evidence());
    assert!(second.is_parsed_only());
    assert_eq!(second.status(), Status::Unknown);
    assert_ne!(second.status(), Status::Running);
    assert!(!operations[1].has_execution_evidence());
    assert!(operations[1].is_parsed_only());

    let mixed_sleep = exec_session(
        r#"text(await tools.sleep({duration_ms:10})); text(await tools.sleep({duration_ms:10}));"#,
        exec_output(vec![
            input_text("Wall time: 0.010 seconds\nSleep completed."),
            input_text("Wall time: 0.010 seconds\nSleep failed."),
        ]),
    );
    let access = mixed_sleep.access();
    let execution = access.executions().next().unwrap();
    assert_eq!(execution.status(), Status::Failed);

    let mixed_command_poll = exec_session(
        r#"text(await tools.exec_command({cmd:"cmd"})); text(await tools.write_stdin({session_id:5,chars:""}));"#,
        exec_output(vec![
            chunk_text(json!({
                "chunk_id": "cmd",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "ok"
            })),
            chunk_text(json!({
                "chunk_id": "poll",
                "wall_time_seconds": 0.1,
                "exit_code": 2,
                "output": "failed poll"
            })),
        ]),
    );
    let access = mixed_command_poll.access();
    let execution = access.executions().next().unwrap();
    assert_eq!(execution.status(), Status::Failed);
}

#[test]
fn operations_expose_evidence_based_identity_and_source_lines() {
    let rows = vec![
        user(1, "identity"),
        custom_call_row(
            2,
            "call-id",
            "text(await tools.exec_command({cmd:\"echo identity\"}));",
        ),
        custom_output_row(
            3,
            "call-id",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "id",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "ok"
            }))]),
        ),
        owned_command_row(
            4,
            "native-id",
            "echo identity",
            "C:/repo",
            None,
            "call-id",
            2050,
            2150,
            "completed",
            0,
            "ok",
        ),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let execution = access
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-id"))
        .unwrap();
    let operation = execution.operations().next().unwrap();
    assert_eq!(operation.source_line(), Some(2));
    assert_eq!(operation.invocation_id(), execution.id());
    let native_id = operation.native_activity_id().expect("native identity");
    assert_eq!(
        operation.identity(),
        OperationIdentity::NativeActivity {
            activity_id: native_id
        }
    );
    assert!(operation.has_execution_evidence());

    let parsed = exec_session(
        r#"text(await tools.exec_command({cmd:"echo parsed"}));"#,
        json!([]),
    );
    let access = parsed.access();
    let execution = access.executions().next().unwrap();
    let operation = execution.operations().next().unwrap();
    assert_eq!(operation.source_line(), Some(2));
    assert!(operation.native_activity_id().is_none());
    assert_eq!(
        operation.identity(),
        OperationIdentity::InvocationOperation {
            invocation_id: execution.id(),
            index: 0
        }
    );
    assert!(operation.native_activity_id().is_none());
}

#[test]
fn lifecycle_and_hierarchy_changes_match_incremental_and_backward_prefixes() {
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "combined lifecycle"),
        custom_call_row(
            2,
            "call-a",
            "text(await tools.exec_command({cmd:\"first\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "call-a",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "a",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "one"
            }))]),
        ),
        custom_call_row(
            4,
            "poll-a",
            "text(await tools.write_stdin({session_id:42,chars:\"\"}));",
        ),
        custom_output_row(
            5,
            "poll-a",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "pa",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "done"
            }))]),
        ),
        custom_call_row(
            6,
            "call-b",
            "text(await tools.exec_command({cmd:\"second\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            7,
            "call-b",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "b",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "two"
            }))]),
        ),
        json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"t1","item":{"type":"FileChange","status":"completed","id":"file"}}}),
        assistant(8, 7, "r1", "final"),
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}),
    ];
    let rows: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .map(|(index, mut row)| {
            row["timestamp"] = json!(format!("2026-01-01T00:00:{index:02}.000Z"));
            row
        })
        .collect();
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let dir = crate::temp::TestDir::new("lifecycle-hierarchy-equivalence");
    let path = dir.join("rollout-lifecycle.jsonl");
    std::fs::write(&path, &text).unwrap();

    let offline = import("codex", &path).unwrap();
    let offline_fingerprint = fingerprint(&offline);
    let mut incremental = Ingestor::new("codex", &path).unwrap();
    for chunk in text.as_bytes().chunks(53) {
        incremental.push(chunk);
    }
    let live = incremental.finish();
    assert_eq!(fingerprint(&live), offline_fingerprint);

    let (mut playback, finished) = Playback::load("codex", &path).unwrap();
    let mut finalized = Some(finished);
    let lines: Vec<&[u8]> = text
        .as_bytes()
        .split_inclusive(|byte| *byte == b'\n')
        .collect();
    let total = lines.len();
    let positions: Vec<Option<Duration>> = (1..=total)
        .map(|line| playback.position(line).map(|(at, _)| at))
        .collect();
    for line in [total, total / 2, 1, total * 2 / 3, total] {
        let at = positions[line - 1].unwrap_or(Duration::ZERO);
        playback.seek(at, &mut finalized);
        let due = positions
            .iter()
            .filter(|position| position.is_some_and(|position| position <= at))
            .count();
        let mut prefix = Ingestor::new("codex", &path).unwrap();
        let mut start = 0usize;
        for row in playback_positions(text.as_bytes(), due) {
            prefix.push(&text.as_bytes()[start..row]);
            start = row;
        }
        let expected = if due == total {
            prefix.finish()
        } else {
            prefix.snapshot().clone()
        };
        let actual = playback.open().or(finalized.as_ref()).unwrap();
        assert_eq!(
            fingerprint(actual),
            fingerprint(&expected),
            "seek line {line}"
        );
    }
}

#[test]
fn semantic_projection_is_shared_invalidated_and_session_local() {
    // Late completion invalidates the projection of the mutable ingestor
    // snapshot, while an earlier cloned snapshot keeps its own revision.
    let late_rows = vec![
        user(1, "late completion"),
        custom_call_row(
            2,
            "call-late",
            "text(await tools.exec_command({cmd:\"late\",yield_time_ms:1000}));",
        ),
        custom_output_row(
            3,
            "call-late",
            json!([
                {"type": "input_text", "text": "Script completed\nWall time 1.000 seconds\nOutput:\n"},
                {"type": "input_text", "text": json!({
                    "chunk_id": "late-chunk",
                    "wall_time_seconds": 1.0,
                    "session_id": 4242,
                    "output": "partial"
                }).to_string()}
            ]),
        ),
    ];
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &late_rows {
        reader.push(format!("{row}\n").as_bytes());
    }
    let first_snapshot = reader.snapshot().clone();
    let first_execution = first_snapshot.access().executions().next().unwrap();
    assert_eq!(first_execution.status(), Status::Running);
    let first_pointer = first_snapshot.semantic_projection() as *const _;
    for _ in 0..8 {
        let execution = first_snapshot.access().executions().next().unwrap();
        assert_eq!(execution.status(), Status::Running);
        assert_eq!(execution.operation_count(), 1);
        assert_eq!(execution.command_count(), 0);
    }
    assert!(std::ptr::eq(
        first_snapshot.semantic_projection(),
        first_snapshot.semantic_projection()
    ));
    assert_eq!(
        first_snapshot.semantic_projection() as *const _,
        first_pointer
    );
    assert_eq!(
        fingerprint(&first_snapshot),
        fingerprint(&reader.snapshot().access().session().clone())
    );

    // Mutate the same ingestor session revision; the next semantic access
    // must rebuild rather than serve the cached Running relationship.
    reader.push(
        format!(
            "{}\n",
            owned_command_row(
                4,
                "exec-late",
                "late",
                "C:/repo",
                Some(4242),
                "call-late",
                0,
                500,
                "completed",
                0,
                "done",
            )
        )
        .as_bytes(),
    );
    let live = reader.snapshot().access().executions().next().unwrap();
    assert_eq!(live.status(), Status::Completed);
    assert_eq!(live.command_count(), 1);
    // The earlier snapshot revision is isolated from the mutation.
    assert_eq!(
        first_snapshot
            .access()
            .executions()
            .next()
            .unwrap()
            .status(),
        Status::Running
    );
    assert_eq!(
        first_snapshot
            .access()
            .executions()
            .next()
            .unwrap()
            .command_count(),
        0
    );

    // Independent sessions constructed concurrently never share projection
    // state, even when they use the same ingestor path.
    let build = |count: usize, prefix: &'static str| {
        std::thread::spawn(move || {
            let mut rows = vec![user(1, prefix)];
            for index in 0..count {
                let call = format!("call-{prefix}-{index}");
                let script = format!("echo {prefix}-{index}");
                rows.push(custom_call_row(
                    (index * 2 + 2) as u64,
                    &call,
                    &format!("text(await tools.exec_command({{cmd:\"{script}\"}}));"),
                ));
                rows.push(custom_output_row(
                    (index * 2 + 3) as u64,
                    &call,
                    exec_output(vec![input_text(
                        json!({
                            "chunk_id": format!("{prefix}-{index}"),
                            "exit_code": 0,
                            "output": script
                        })
                        .to_string(),
                    )]),
                ));
                rows.push(command_row(
                    (index * 2 + 4) as u64,
                    &format!("native-{prefix}-{index}"),
                    &script,
                    1_000 + index as u64 * 10,
                    1_010 + index as u64 * 10,
                    "completed",
                    0,
                    "done",
                ));
            }
            let session = codex_rows(&rows);
            let expected = fingerprint(&session);
            let mut seen_status = None;
            for _ in 0..32 {
                let access = session.access();
                assert_eq!(access.executions().count(), count);
                for execution in access.executions() {
                    seen_status = Some(execution.status());
                    let operations: Vec<_> = execution.operations().collect();
                    assert_eq!(operations.len(), 1);
                    assert!(operations[0]
                        .command()
                        .unwrap()
                        .script()
                        .unwrap()
                        .starts_with(&format!("echo {prefix}-")));
                }
                assert_eq!(fingerprint(&session), expected);
            }
            (
                count,
                seen_status,
                session.semantic_projection() as *const _ as usize,
            )
        })
    };
    let a = build(2, "left");
    let b = build(3, "right");
    let (a_count, a_status, a_pointer) = a.join().unwrap();
    let (b_count, b_status, b_pointer) = b.join().unwrap();
    assert_eq!(a_count, 2);
    assert_eq!(b_count, 3);
    assert_eq!(a_status, Some(Status::Completed));
    assert_eq!(b_status, Some(Status::Completed));
    // Addresses can be compared only while both sessions are alive; compare
    // identities through their independent observed counts instead.
    let _ = (a_pointer, b_pointer);
}

fn round_body(session: &Session, round: RoundResource<'_>) -> String {
    let empty = std::collections::BTreeMap::new();
    crate::session::round_content_with_expansion(session, round, &empty)
}

#[test]
fn round_detail_orders_new_inputs_then_outputs_and_next_round_consumes_result() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "run it"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo hello\"}))"}}),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"RESULT-ONLY-NEXT-ROUND"}}),
        assistant(4, 3, "r2", "finished"),
        usage("r2", 20, 3),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 2);
    let first = round_body(&session, rounds[0]);
    let user_pos = first.find("## User").expect("user input");
    let exec_pos = first.find("## Execution · exec").expect("execution");
    assert!(user_pos < exec_pos, "{first}");
    assert!(first.contains("echo hello"), "{first}");
    assert!(!first.contains("RESULT-ONLY-NEXT-ROUND"), "{first}");
    assert!(!first.contains("Previous Context"), "{first}");
    assert_eq!(rounds[0].consumed_inputs().count(), 1);
    let input = rounds[0].consumed_inputs().next().unwrap();
    assert_eq!(input.role(), "user");
    assert_eq!(input.attribution(), ConsumptionAttribution::Recorded);

    let execution = rounds[0].executions().next().expect("execution");
    let consumers = execution.result_consumers();
    assert_eq!(consumers.len(), 1);
    assert_eq!(consumers[0].round_id(), Some(rounds[1].id()));
    assert_eq!(consumers[0].attribution(), ConsumptionAttribution::Recorded);

    let second = round_body(&session, rounds[1]);
    let result_pos = second.find("## Result").expect("result input");
    let final_pos = second.find("## Final Answer").expect("final answer");
    assert!(result_pos < final_pos, "{second}");
    assert!(second.contains("RESULT-ONLY-NEXT-ROUND"), "{second}");
    assert!(!second.contains("run it"), "{second}");
    assert!(!second.contains("echo hello"), "{second}");
    assert_eq!(rounds[1].consumed_inputs().count(), 1);
    let consumed = rounds[1].consumed_inputs().next().unwrap();
    assert_eq!(consumed.role(), "custom_tool_call_output");
    assert_eq!(consumed.attribution(), ConsumptionAttribution::Recorded);
    assert_eq!(consumed.origin_execution_id(), Some(execution.id()));

    // Metadata/evidence controls keep the original invocation and raw result.
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(metadata.contains("Original invocation · raw"), "{metadata}");
    assert!(metadata.contains("echo hello"), "{metadata}");
    assert!(metadata.contains("RESULT-ONLY-NEXT-ROUND"), "{metadata}");
}

#[test]
fn multiple_execution_results_are_consumed_by_one_round_without_duplication() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "run both"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo one\"}))"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-b","name":"exec","input":"text(await tools.exec_command({cmd:\"echo two\"}))"}}),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"ALPHA-RESULT"}}),
        json!({"type":"response_item","metadata":{"history_sequence":5},"payload":{"type":"custom_tool_call_output","call_id":"call-b","output":"BETA-RESULT"}}),
        assistant(6, 5, "r2", "both done"),
        usage("r2", 20, 3),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 2);
    let first = round_body(&session, rounds[0]);
    assert!(first.contains("echo one"), "{first}");
    assert!(first.contains("echo two"), "{first}");
    assert!(!first.contains("ALPHA-RESULT"), "{first}");
    assert!(!first.contains("BETA-RESULT"), "{first}");
    assert_eq!(rounds[0].executions().count(), 2);

    let second = round_body(&session, rounds[1]);
    assert_eq!(second.matches("## Result").count(), 2, "{second}");
    assert!(second.contains("ALPHA-RESULT"), "{second}");
    assert!(second.contains("BETA-RESULT"), "{second}");
    assert!(!second.contains("echo one"), "{second}");
    assert!(!second.contains("echo two"), "{second}");
    assert_eq!(rounds[1].consumed_inputs().count(), 2);
    let origins: Vec<_> = rounds[1]
        .consumed_inputs()
        .map(|input| {
            input
                .origin_execution_id()
                .expect("origin execution")
                .to_owned()
        })
        .collect();
    assert_eq!(origins.len(), 2);
    assert_ne!(origins[0], origins[1]);
    for execution in rounds[0].executions() {
        let consumers = execution.result_consumers();
        assert_eq!(consumers.len(), 1);
        assert_eq!(consumers[0].round_id(), Some(rounds[1].id()));
        assert_eq!(consumers[0].attribution(), ConsumptionAttribution::Recorded);
    }
}

#[test]
fn delayed_result_is_not_consumed_by_the_immediately_following_round() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "start"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo delayed\"}))"}}),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r2","content":"waiting"}}),
        usage("r2", 11, 3),
        json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"DELAYED-RESULT"}}),
        assistant(5, 4, "r3", "after delayed"),
        usage("r3", 12, 4),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 3);
    for round in rounds.iter().take(2) {
        let body = round_body(&session, *round);
        assert!(!body.contains("DELAYED-RESULT"), "{body}");
    }
    assert!(!rounds[1]
        .consumed_inputs()
        .any(|input| input.role().ends_with("_output")));
    let third = round_body(&session, rounds[2]);
    assert!(third.contains("## Result"), "{third}");
    assert!(third.contains("DELAYED-RESULT"), "{third}");
    let consumed: Vec<_> = rounds[2].consumed_inputs().collect();
    assert_eq!(consumed.len(), 1);
    assert_eq!(consumed[0].role(), "custom_tool_call_output");
    assert_eq!(consumed[0].attribution(), ConsumptionAttribution::Recorded);
    let execution = rounds[0].executions().next().unwrap();
    let consumers = execution.result_consumers();
    assert_eq!(consumers.len(), 1);
    assert_eq!(consumers[0].round_id(), Some(rounds[2].id()));
}

#[test]
fn yielded_command_and_poll_keep_actions_compact_and_place_results_in_consumers() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "start async"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-yield","name":"exec","input":"text(await tools.exec_command({cmd:\"long task\",yield_time_ms:1000}));"}}),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"call-yield","output":[
            {"type":"input_text","text":"Script completed\nWall time 0.5 seconds\nOutput:\n"},
            {"type":"input_text","text":json!({"chunk_id":"y1","wall_time_seconds":0.4,"session_id":42,"output":"YIELDED-PAYLOAD"}).to_string()}
        ]}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"custom_tool_call","response_id":"r2","call_id":"call-poll","name":"exec","input":"text(await tools.write_stdin({session_id:42,chars:\"\"}));"}}),
        usage("r2", 11, 3),
        json!({"type":"response_item","metadata":{"history_sequence":5},"payload":{"type":"custom_tool_call_output","call_id":"call-poll","output":[
            {"type":"input_text","text":"Script completed\nWall time 0.25 seconds\nOutput:\n"},
            {"type":"input_text","text":json!({"chunk_id":"p1","wall_time_seconds":0.2,"exit_code":0,"output":"POLL-PAYLOAD"}).to_string()}
        ]}}),
        assistant(6, 5, "r3", "poll complete"),
        usage("r3", 12, 4),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 3);
    let first = round_body(&session, rounds[0]);
    assert!(first.contains("Yielded · session 42"), "{first}");
    assert!(!first.contains("YIELDED-PAYLOAD"), "{first}");
    let expand_result = |round: RoundResource<'_>| {
        let document = crate::session::document::round(&session, &round);
        let key = document
            .blocks
            .iter()
            .find_map(|block| match &block.kind {
                crate::session::document::BlockKind::Section(title) if title == "Result" => {
                    Some((block.section_key.clone(), block.collapsed))
                }
                _ => None,
            })
            .expect("result input section");
        assert!(key.1, "lengthy chunk result is collapsed by default");
        let mut expansion = std::collections::BTreeMap::new();
        expansion.insert(key.0, true);
        crate::session::round_content_with_expansion(&session, round, &expansion)
    };
    let second = expand_result(rounds[1]);
    assert!(second.contains("## Result"), "{second}");
    assert!(second.contains("YIELDED-PAYLOAD"), "{second}");
    assert!(second.contains("Poll · Write stdin"), "{second}");
    assert!(second.contains("Poll status · Completed"), "{second}");
    assert!(!second.contains("POLL-PAYLOAD"), "{second}");
    let third = expand_result(rounds[2]);
    assert!(third.contains("## Result"), "{third}");
    assert!(third.contains("POLL-PAYLOAD"), "{third}");
    assert!(!third.contains("YIELDED-PAYLOAD"), "{third}");
}

#[test]
fn result_without_a_consuming_inference_stays_in_metadata_not_the_round_action() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "run orphan"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo orphan\"}));"}}),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"ORPHAN-RESULT-PAYLOAD"}}),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 1);
    let execution = rounds[0].executions().next().unwrap();
    assert!(execution.result_consumers().is_empty());
    assert!(!execution.result_consumption_ambiguous());
    assert!(execution.result().is_some());
    let body = round_body(&session, rounds[0]);
    assert!(body.contains("## Execution · exec"), "{body}");
    assert!(!body.contains("ORPHAN-RESULT-PAYLOAD"), "{body}");
    assert!(!body.contains("## Result"), "{body}");
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(metadata.contains("ORPHAN-RESULT-PAYLOAD"), "{metadata}");
    assert!(metadata.contains("Original invocation · raw"), "{metadata}");
}

#[test]
fn ambiguous_consumption_preserves_uncertainty_without_assigning_a_round() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "start"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo ambiguous\"}));"}}),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":2},"payload":{"type":"message","role":"assistant","phase":"commentary","response_id":"r2","content":"intermediate"}}),
        usage("r2", 11, 3),
        json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"AMBIGUOUS-RESULT"}}),
        usage("r3", 1, 1),
        assistant(5, 4, "r4", "later"),
        usage("r4", 12, 4),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 4);
    let execution = rounds[0].executions().next().unwrap();
    let consumers = execution.result_consumers();
    assert_eq!(consumers.len(), 1, "{consumers:?}");
    assert!(consumers[0].round().is_none());
    assert_eq!(
        consumers[0].attribution(),
        ConsumptionAttribution::Ambiguous
    );
    assert!(execution.result_consumption_ambiguous());
    for round in &rounds {
        let body = round_body(&session, *round);
        assert!(!body.contains("AMBIGUOUS-RESULT"), "{body}");
    }
    let first = round_body(&session, rounds[0]);
    assert!(first.contains("consumption ambiguous"), "{first}");
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(metadata.contains("AMBIGUOUS-RESULT"), "{metadata}");
}

#[test]
fn newly_introduced_harness_input_is_kept_but_initial_harness_metadata_is_not() {
    let rows = [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"developer","content":"INITIAL-ROUTINE-INSTRUCTIONS"}}),
        user(2, "question"),
        assistant(3, 2, "r1", "answer one"),
        usage("r1", 10, 2),
        json!({"type":"response_item","metadata":{"history_sequence":4},"payload":{"type":"message","role":"developer","content":"NEW-HARNESS-INPUT"}}),
        assistant(5, 4, "r2", "answer two"),
        usage("r2", 11, 3),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 2);
    let first = round_body(&session, rounds[0]);
    assert!(!first.contains("INITIAL-ROUTINE-INSTRUCTIONS"), "{first}");
    assert!(!first.contains("Instructions"), "{first}");
    let second = crate::session::document::round(&session, &rounds[1]);
    assert!(!second.blocks.iter().any(|block| match &block.kind {
        crate::session::document::BlockKind::Section(title) =>
            title.contains("INITIAL-ROUTINE-INSTRUCTIONS"),
        _ => false,
    }));
    assert!(second.blocks.iter().any(|block| match &block.kind {
        crate::session::document::BlockKind::Section(title) =>
            title.starts_with("Instructions · developer"),
        _ => false,
    }));
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(
        metadata.contains("INITIAL-ROUTINE-INSTRUCTIONS"),
        "{metadata}"
    );
    let metadata2 = crate::session::round_document_activity(&session, rounds[1]);
    assert!(metadata2.contains("NEW-HARNESS-INPUT"), "{metadata2}");
}

#[test]
fn gev_direct_and_need_round_detail_keep_native_structure_and_retained_history() {
    let direct = load("gev", "gev/direct/events.jsonl");
    let direct_access = direct.access();
    let direct_round = direct_access.rounds().next().expect("direct round");
    let direct_body = round_body(&direct, direct_round);
    assert!(direct_body.contains("## User"), "{direct_body}");
    assert!(direct_body.contains("sample question"), "{direct_body}");
    assert!(direct_body.contains("## Response"), "{direct_body}");
    assert!(direct_body.contains("fixture answer"), "{direct_body}");
    assert!(
        !direct_body.contains("Instructions · system"),
        "{direct_body}"
    );
    let direct_inputs: Vec<_> = direct_round.consumed_inputs().collect();
    assert_eq!(direct_inputs.len(), 2);
    assert_eq!(direct_inputs[0].role(), "system");
    assert_eq!(direct_inputs[1].role(), "user");
    let direct_context = direct_access
        .markdown_context_round_content(direct_round.id())
        .unwrap();
    assert!(direct_context.contains("(empty)"), "{direct_context}");

    let need = load("gev", "gev/need/events.jsonl");
    let need_access = need.access();
    let rounds: Vec<_> = need_access.rounds().collect();
    assert_eq!(rounds.len(), 2);
    let first = round_body(&need, rounds[0]);
    assert!(first.contains("Question: retrieve fixture"), "{first}");
    assert!(first.contains("NEED: lines 2-2"), "{first}");
    let second = round_body(&need, rounds[1]);
    assert!(second.contains("## User"), "{second}");
    assert!(second.contains("[gev fetched: lines 2–2]"), "{second}");
    assert!(second.contains("fixture answer"), "{second}");
    assert!(!second.contains("Question: retrieve fixture"), "{second}");
    assert!(!second.contains("NEED: lines 2-2"), "{second}");
    assert_eq!(rounds[1].consumed_inputs().count(), 1);
    assert_eq!(rounds[1].consumed_inputs().next().unwrap().role(), "user");
    let retrieval = need_access
        .executions()
        .find(|execution| execution.kind() == &Kind::Retrieval)
        .expect("need retrieval");
    assert!(retrieval.result_consumers().is_empty());
    let metadata = crate::session::round_document_activity(&need, rounds[0]);
    assert!(metadata.contains("fixture data"), "{metadata}");
    let context2 = need_access
        .markdown_context_round_content(rounds[1].id())
        .unwrap();
    assert!(context2.contains("retrieve fixture"), "{context2}");
    assert!(context2.contains("NEED: lines 2-2"), "{context2}");
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_hierarchy_coverage() {
    let path = std::path::PathBuf::from(std::env::var_os("GEVH_REFERENCE").unwrap());
    let session = import("codex", &path).unwrap();
    let access = session.access();
    let turns: Vec<_> = access.turns().collect();
    let rounds: Vec<_> = access.rounds().collect();
    let executions: Vec<_> = access.executions().collect();
    let commands = access
        .activities()
        .filter(|activity| activity.kind() == &Kind::Command)
        .count();
    let owned_commands = executions
        .iter()
        .map(|execution| execution.commands().count())
        .sum::<usize>();
    let unassociated: Vec<_> = access.unassociated_activities().collect();
    let ambiguous: Vec<_> = access.ambiguous_activities().collect();
    println!(
        "turns={} rounds={} executions={} commands={} owned_commands={} unassociated={} ambiguous={} owned_rounds={}",
        turns.len(),
        rounds.len(),
        executions.len(),
        commands,
        owned_commands,
        unassociated.len(),
        ambiguous.len(),
        executions.iter().filter(|execution| execution.round_id().is_some()).count(),
    );
    for activity in &unassociated {
        println!(
            "unassociated kind={:?} status={:?} links={} gaps={:?}",
            activity.kind(),
            activity.status(),
            serde_json::to_string(activity.links()).unwrap(),
            activity.gaps()
        );
    }
    for turn in &turns {
        println!(
            "turn={} state={:?} rounds={} executions={} initial={} steering={} usage={:?}",
            turn.id(),
            turn.state(),
            turn.rounds().count(),
            turn.executions().count(),
            turn.initial_request().is_some(),
            turn.steering().count(),
            turn.usage_summary(),
        );
    }
    assert_eq!(turns.len(), 4);
    assert_eq!(rounds.len(), 45);
    assert_eq!(executions.len(), 39);
    assert_eq!(commands, 41);
    assert_eq!(owned_commands, 41);
    assert!(unassociated.is_empty());
    assert_eq!(access.info().turn_count, 4);
    assert_eq!(access.info().execution_count, 39);
    for (command_line, invocation_line) in [(71, 69), (78, 76), (132, 130), (326, 324), (362, 360)]
    {
        let command = session
            .activities
            .iter()
            .find(|activity| {
                activity.kind == Kind::Command && activity.records[0].line == command_line
            })
            .unwrap_or_else(|| panic!("command at line {command_line}"));
        let parent = command
            .links
            .iter()
            .find_map(|link| match link {
                Link::Parent { parent, .. } => Some(parent.as_str()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("command at line {command_line} has no parent"));
        let tool = session.resolve(parent).unwrap();
        assert_eq!(tool.kind, Kind::Tool);
        assert_eq!(tool.records[0].line, invocation_line);
    }

    let mut command_operations = 0usize;
    let mut multi_command_invocations = 0usize;
    let mut poll_operations = 0usize;
    let mut poll_invocations = 0usize;
    let mut yielded_commands = 0usize;
    let mut approval_requests = 0usize;
    let mut justified_approvals = 0usize;
    let mut questions = 0usize;
    let mut sleep_operations = 0usize;
    let mut failed_commands = 0usize;
    let mut unsupported_operations = 0usize;
    let mut final_answers = 0usize;
    let mut yielded_session_evidence = 0usize;
    let mut referenced_poll_executions = 0usize;
    for turn in &turns {
        assert!(turn.final_answer().is_some(), "turn final answer");
        assert_eq!(turn.counts().rounds, turn.rounds().count());
        assert_eq!(turn.counts().executions, turn.executions().count());
        assert_eq!(
            turn.counts().commands,
            turn.executions()
                .map(|execution| execution.command_count())
                .sum::<usize>()
        );
        final_answers += turn.final_answers().count();
    }
    for round in &rounds {
        let lines: Vec<usize> = round.children().filter_map(|child| child.line()).collect();
        assert!(lines.windows(2).all(|window| window[0] <= window[1]));
    }
    for execution in &executions {
        let operations: Vec<_> = execution.operations().collect();
        let commands: Vec<_> = operations
            .iter()
            .filter_map(|operation| operation.command())
            .collect();
        let polls: Vec<_> = operations
            .iter()
            .filter_map(|operation| operation.poll())
            .collect();
        command_operations += commands.len();
        poll_operations += polls.len();
        if commands.len() > 1 {
            multi_command_invocations += 1;
        }
        if !polls.is_empty() {
            poll_invocations += 1;
        }
        for poll in &polls {
            assert!(poll.session_id().is_some());
            assert!(poll.referenced_process_id().is_some());
            assert!(poll.referenced_execution().is_some());
            assert!(!poll.reference_ambiguous());
            referenced_poll_executions += 1;
        }
        for command in &commands {
            assert!(command.native().is_some());
            assert!(command.script().is_some());
            if command.yielded() {
                yielded_commands += 1;
                assert!(command.yielded_session_id().is_some());
                yielded_session_evidence += 1;
                assert_eq!(
                    command.session_id(),
                    command.process_id().and_then(|pid| pid.parse().ok())
                );
                assert!(matches!(
                    command.status(),
                    Status::Completed | Status::Failed
                ));
            } else {
                assert_eq!(command.yielded_session_id(), None);
            }
            if command.status() == Status::Failed {
                failed_commands += 1;
                assert!(command.exit_code().is_some_and(|code| code != 0));
            } else {
                assert_eq!(command.exit_code(), Some(0));
            }
        }
        for operation in &operations {
            match operation.kind() {
                OperationKind::Approval => {
                    approval_requests += 1;
                    let approval = operation.approval().unwrap();
                    assert_eq!(approval.state(), ApprovalState::Requested);
                    assert_eq!(approval.granted(), None);
                    assert_eq!(approval.permissions(), Some("require_escalated"));
                    if approval
                        .justification()
                        .is_some_and(|justification| !justification.trim().is_empty())
                    {
                        justified_approvals += 1;
                    }
                }
                OperationKind::Question => {
                    questions += 1;
                    let question = operation.question().unwrap();
                    assert_eq!(question.questions().len(), 1);
                    assert!(!question.questions()[0].title.is_empty());
                    assert_eq!(question.questions()[0].options.len(), 2);
                    assert_eq!(question.state(), QuestionState::Accepted);
                    assert_eq!(question.accepted(), Some(true));
                    assert!(!question.answered());
                    assert!(question.answer().is_none());
                    assert_eq!(execution.status(), Status::Completed);
                }
                OperationKind::Sleep => {
                    sleep_operations += 1;
                    let sleep = operation.sleep().unwrap();
                    assert_eq!(sleep.duration_ms(), Some(20_000));
                    assert_eq!(sleep.completed(), Some(true));
                    assert_eq!(execution.status(), Status::Completed);
                }
                OperationKind::Unsupported => unsupported_operations += 1,
                _ => (),
            }
        }
    }
    assert_eq!(command_operations, 41);
    assert_eq!(multi_command_invocations, 4);
    assert_eq!(poll_operations, 5);
    assert_eq!(poll_invocations, 4);
    assert_eq!(yielded_commands, 5);
    assert_eq!(approval_requests, 7);
    assert_eq!(justified_approvals, 7);
    assert_eq!(questions, 1);
    assert_eq!(sleep_operations, 1);
    assert_eq!(failed_commands, 1);
    assert_eq!(unsupported_operations, 0);
    assert_eq!(final_answers, 4);
    assert_eq!(yielded_session_evidence, 5);
    assert_eq!(referenced_poll_executions, 5);
}
