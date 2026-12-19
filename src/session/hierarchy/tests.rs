use super::super::playback::Playback;
use super::*;
use crate::session::{import, Ingestor, Session};
use serde_json::json;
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
    assert!(access
        .unassociated_activities()
        .any(|activity| activity.id() == unlinked.id()));
    assert!(access.ambiguous_activities().next().is_none());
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
    assert!(broken_access
        .unassociated_activities()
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
    assert_eq!(ambiguous_access.unassociated_activities().count(), 3);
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
}
