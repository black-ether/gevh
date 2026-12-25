use super::test_support::*;
use super::workspace::Lifecycle;
use super::*;
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use crate::session::document::{self, BlockKind};
use crate::session::{semantic::Status as SemanticStatus, Ingestor, OperationKind, Session};
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

fn load(adapter: &str, file: &str) -> Session {
    crate::session::import(adapter, &Path::new("tests/fixtures").join(file)).unwrap()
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

fn stamp(ms: u64) -> String {
    format!("2026-01-01T00:00:{:02}.{:03}Z", ms / 1000, ms % 1000)
}

fn event(ms: u64, payload: Value) -> Value {
    json!({"timestamp": stamp(ms), "type": "event_msg", "payload": payload})
}

fn user(seq: u64, text: &str) -> Value {
    json!({
        "type": "response_item",
        "metadata": {"history_sequence": seq},
        "payload": {"type": "message", "role": "user", "content": text}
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
        "metadata": {"history_sequence": offset + 1, "sampled_through_sequence": offset},
        "payload": {
            "type": "custom_tool_call",
            "turn_id": "t1",
            "name": "exec",
            "call_id": call_id,
            "response_id": "r1",
            "input": input
        }
    })
}

fn custom_output_row(offset: u64, call_id: &str, output: Value) -> Value {
    json!({
        "timestamp": format!("2026-01-01T00:00:{offset:02}.000Z"),
        "type": "response_item",
        "metadata": {"history_sequence": offset + 1},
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
        "metadata": {"history_sequence": offset + 1, "sampled_through_sequence": offset},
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
        "metadata": {"history_sequence": offset + 1},
        "payload": {
            "type": "function_call_output",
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

fn chunk_text(value: Value) -> Value {
    json!({"type": "input_text", "text": value.to_string()})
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

fn execution_content(session: &Session, id: &str) -> String {
    let execution = session.access().execution(id).expect("execution");
    crate::session::execution_content_with_settings(
        session,
        execution,
        &DetailSettings::default(),
        &std::collections::BTreeMap::new(),
    )
}

fn split_detail(app: &mut App) -> crate::bsp::PaneId {
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, PaneKind::Detail);
    detail
}

fn detail_pane(app: &App) -> crate::bsp::PaneId {
    app.win
        .layout
        .panes(Rect::default())
        .into_iter()
        .find(|pane| app.kind_in(pane.id) == PaneKind::Detail)
        .map(|pane| pane.id)
        .expect("a Detail pane")
}

fn wait_until(app: &mut App, mut ready: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !ready(app) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn multi_execution_rows() -> Vec<Value> {
    vec![
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "run both"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"function_call","turn_id":"t1","response_id":"parallel","call_id":"call-alpha","name":"alpha","arguments":"{\\\"path\\\":\\\"a\\\"}"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"function_call","turn_id":"t1","response_id":"parallel","call_id":"call-beta","name":"beta","arguments":"{\\\"path\\\":\\\"b\\\"}"}}),
        function_output_row(4, "call-alpha", json!("alpha result")),
        function_output_row(5, "call-beta", json!("beta result")),
        usage("parallel", 3, 4),
    ]
}

fn multi_command_session() -> Session {
    let input = r#"text(await tools.exec_command({cmd:"echo one"})); text(await tools.exec_command({cmd:"echo two"}));"#;
    let output = exec_output(vec![
        chunk_text(json!({
            "chunk_id": "c1",
            "wall_time_seconds": 0.1,
            "exit_code": 0,
            "output": "OUTPUT-COMMAND-ONE"
        })),
        chunk_text(json!({
            "chunk_id": "c2",
            "wall_time_seconds": 0.2,
            "exit_code": 1,
            "output": "OUTPUT-COMMAND-TWO"
        })),
    ]);
    codex_rows(&[
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "run commands"),
        custom_call_row(2, "call-multi", input),
        custom_output_row(3, "call-multi", output),
        usage("response-call-multi", 10, 2),
    ])
}

fn yielded_poll_rows() -> Vec<Value> {
    vec![
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "long process"),
        custom_call_row(
            2,
            "call-long",
            r#"text(await tools.exec_command({cmd:"long task", yield_time_ms:1000}));"#,
        ),
        custom_output_row(
            3,
            "call-long",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c1",
                "wall_time_seconds": 0.1,
                "session_id": 42,
                "output": "partial"
            }))]),
        ),
        custom_call_row(
            4,
            "call-poll",
            r#"text(await tools.write_stdin({session_id:42,chars:"more"}));"#,
        ),
        custom_output_row(
            5,
            "call-poll",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "p1",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "finished"
            }))]),
        ),
        owned_command_row(
            6,
            "native-long",
            "long task",
            "C:/repo",
            Some(42),
            "call-long",
            2050,
            2150,
            "completed",
            0,
            "done",
        ),
        usage("response-long", 1, 1),
    ]
}

#[test]
fn execution_wall_and_detail_present_commands_outputs_and_non_shell_tools() {
    let session = multi_command_session();
    let access = session.access();
    let execution = access.executions().next().unwrap();
    assert_eq!(
        execution
            .operations()
            .filter(|operation| operation.kind() == OperationKind::Command)
            .count(),
        2
    );
    let content = execution_content(&session, execution.id());
    assert!(content.contains(execution.id()), "{content}");
    assert!(content.contains("Turn 01 · t1"), "{content}");
    assert!(content.contains("Round 01"), "{content}");
    assert!(content.contains("Tool exec"), "{content}");
    assert!(content.contains("Invocation call-multi"), "{content}");
    assert!(content.contains("Completed"), "{content}");
    assert_eq!(content.matches("## Command").count(), 2, "{content}");
    assert_eq!(content.matches("echo one").count(), 1, "{content}");
    assert_eq!(content.matches("echo two").count(), 1, "{content}");
    assert_eq!(
        content.matches("OUTPUT-COMMAND-ONE").count(),
        1,
        "{content}"
    );
    assert_eq!(
        content.matches("OUTPUT-COMMAND-TWO").count(),
        1,
        "{content}"
    );
    assert!(content.contains("Exit code"), "{content}");
    assert!(content.contains("Command status · Failed"), "{content}");
    assert!(content.contains("Failed"), "{content}");
    assert!(content.contains("Recorded"), "{content}");

    let mut app = App::from_session(session.clone());
    let detail = split_detail(&mut app);
    let view = app.view_id(0, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    let mut terminal = Terminal::new(TestBackend::new(170, 64)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).mode, WallMode::Execution);
    assert_eq!(app.win.views.get(view).slots, 1);
    assert_eq!(
        app.slot_id_in(view, WallMode::Execution, 0).id,
        DetailId::Execution(execution.id().to_owned())
    );
    let (_, only_tile) = tile(&app, 0, 0);
    let selection = app.session_colors.execution_selection();
    let buffer = terminal.backend().buffer();
    assert!(
        (only_tile.y..only_tile.bottom())
            .any(|y| { (only_tile.x..only_tile.right()).any(|x| buffer[(x, y)].bg == selection) }),
        "selected Execution brick must be green"
    );
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Execution · exec"), "{screen}");
    assert!(screen.contains("Execution ID"), "{screen}");
    assert!(screen.contains("echo one"), "{screen}");
    assert!(screen.contains("OUTPUT-COMMAND-ONE"), "{screen}");
    assert!(!app.hits.detail_surfaces.is_empty());
    assert_eq!(
        app.detail_copy_markdown(detail).unwrap(),
        execution_content(&session, execution.id())
    );

    // Multiple Executions in one Round remain separate bricks and details.
    let parallel = codex_rows(&multi_execution_rows());
    let executions: Vec<_> = parallel.access().executions().collect();
    assert_eq!(executions.len(), 2);
    assert_eq!(executions[0].round_id(), executions[1].round_id());
    assert_ne!(executions[0].id(), executions[1].id());
    let mut multi = App::from_session(parallel.clone());
    let _ = split_detail(&mut multi);
    let multi_view = multi.view_id(0, None).unwrap();
    multi.switch_wall_mode_in(multi_view, WallMode::Execution);
    let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
    frame(&mut multi, &mut terminal);
    assert_eq!(multi.win.views.get(multi_view).slots, 2);
    let alpha = executions
        .iter()
        .find(|execution| execution.call_id().as_deref() == Some("call-alpha"))
        .unwrap();
    let alpha_slot = multi
        .slot_in_wall(
            &DetailTarget::new(
                multi.ws.default_id(),
                DetailId::Execution(alpha.id().to_owned()),
            ),
            WallMode::Execution,
        )
        .unwrap();
    let alpha_content = execution_content(&parallel, alpha.id());
    assert!(alpha_content.contains("Generic tool"), "{alpha_content}");
    assert!(alpha_content.contains("Tool"), "{alpha_content}");
    assert!(alpha_content.contains("alpha"), "{alpha_content}");
    assert!(alpha_content.contains("alpha result"), "{alpha_content}");
    assert!(!alpha_content.contains("## Command"), "{alpha_content}");
    assert!(!alpha_content.contains("$ "), "{alpha_content}");
    multi.win.views.get_mut(multi_view).sel = Some(alpha_slot);
    frame(&mut multi, &mut terminal);
    let alpha_screen = body_text(&multi, &terminal, detail_pane(&multi));
    assert!(alpha_screen.contains("alpha result"), "{alpha_screen}");

    // Non-shell tools use their own tool presentation rather than a shell command.
    let tool = codex_rows(&[
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "lookup"),
        function_call_row(2, "call-lookup", "lookup", json!({"path":"README.md"})),
        function_output_row(3, "call-lookup", json!("{\"items\":[1,2],\"found\":true}")),
        usage("response-call-lookup", 1, 1),
    ]);
    let lookup = tool.access().executions().next().unwrap();
    let defined = lookup
        .operations()
        .find_map(|operation| {
            operation
                .generic()
                .map(|generic| generic.name().map(str::to_owned))
        })
        .flatten();
    assert_eq!(defined.as_deref(), Some("lookup"));
    let lookup_detail = execution_content(&tool, lookup.id());
    assert!(lookup_detail.contains("Generic tool"), "{lookup_detail}");
    assert!(lookup_detail.contains("lookup"), "{lookup_detail}");
    assert!(lookup_detail.contains("README.md"), "{lookup_detail}");
    assert!(lookup_detail.contains("found"), "{lookup_detail}");
    assert!(!lookup_detail.contains("Command script"), "{lookup_detail}");
    assert!(!lookup_detail.contains("Shell"), "{lookup_detail}");
}

#[test]
fn execution_detail_covers_yields_polls_failed_incomplete_active_and_recovered_commands() {
    let rows = yielded_poll_rows();
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in &rows[..4] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let partial = reader.snapshot();
    let running = partial
        .access()
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-long"))
        .expect("running execution");
    assert_eq!(running.status(), SemanticStatus::Running);
    let running_content = execution_content(partial, running.id());
    assert!(running_content.contains("Yielded"), "{running_content}");
    assert!(running_content.contains("Session 42"), "{running_content}");
    assert!(running_content.contains("Running"), "{running_content}");
    assert!(running_content.contains("partial"), "{running_content}");

    let complete = codex_rows(&rows);
    let access = complete.access();
    let executions: Vec<_> = access.executions().collect();
    assert_eq!(executions.len(), 2);
    let original = executions
        .iter()
        .find(|execution| execution.call_id().as_deref() == Some("call-long"))
        .unwrap();
    let poll = executions
        .iter()
        .find(|execution| execution.call_id().as_deref() == Some("call-poll"))
        .unwrap();
    let original_content = execution_content(&complete, original.id());
    assert!(original_content.contains("Yielded"), "{original_content}");
    assert!(
        original_content.contains("Session 42"),
        "{original_content}"
    );
    assert!(
        original_content.contains("Command status · Completed"),
        "{original_content}"
    );
    assert!(original_content.contains("partial"), "{original_content}");
    assert_eq!(
        original_content.matches("partial").count(),
        1,
        "{original_content}"
    );
    assert!(original_content.contains("done"), "{original_content}");
    let poll_content = execution_content(&complete, poll.id());
    assert!(poll_content.contains("## Poll"), "{poll_content}");
    assert!(poll_content.contains("Poll kind"), "{poll_content}");
    assert!(poll_content.contains("Write stdin"), "{poll_content}");
    assert!(poll_content.contains("more"), "{poll_content}");
    assert!(poll_content.contains("finished"), "{poll_content}");
    assert!(poll_content.contains("Completed"), "{poll_content}");
    assert_eq!(complete.semantic_projection().execution_wall_count(), 2);
    assert_eq!(
        complete
            .access()
            .activities()
            .filter(|activity| activity.kind() == &crate::session::Kind::Command)
            .count(),
        1,
        "native commands stay subordinate to the Execution brick"
    );

    // A non-zero command exit produces a failed Execution.
    let failed_session = multi_command_session();
    let failed_execution = failed_session.access().executions().next().unwrap();
    assert_eq!(failed_execution.status(), SemanticStatus::Failed);
    let failed_content = execution_content(&failed_session, failed_execution.id());
    assert!(failed_content.contains("Exit code"), "{failed_content}");
    assert!(
        failed_content.contains("Command status · Failed"),
        "{failed_content}"
    );
    assert!(failed_content.contains("Failed"), "{failed_content}");

    // Recovered native command retains its distinct provenance and output once.
    let recovered = codex_rows(&[
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "recover"),
        custom_call_row(
            2,
            "call-recovered",
            r#"await eval(load('missing'))('recover');"#,
        ),
        custom_output_row(3, "call-recovered", exec_output(vec![])),
        owned_command_row(
            4,
            "native-recovered",
            "echo recovered actual",
            "C:/repo",
            Some(42),
            "call-recovered",
            2050,
            2150,
            "failed",
            1,
            "RECOVERED-NATIVE-OUTPUT",
        ),
        usage("response-recovered", 1, 1),
    ]);
    let recovered_execution = recovered
        .access()
        .executions()
        .find(|execution| execution.call_id().as_deref() == Some("call-recovered"))
        .unwrap();
    let recovered_content = execution_content(&recovered, recovered_execution.id());
    assert!(
        recovered_content.contains("Recovered command"),
        "{recovered_content}"
    );
    assert!(
        recovered_content.contains("Recovered native command"),
        "{recovered_content}"
    );
    assert!(
        recovered_content.contains("echo recovered actual"),
        "{recovered_content}"
    );
    assert_eq!(
        recovered_content.matches("RECOVERED-NATIVE-OUTPUT").count(),
        1,
        "{recovered_content}"
    );
    assert!(recovered_content.contains("Failed"), "{recovered_content}");
    let metadata = recovered_execution.markdown();
    assert!(metadata.contains("Recovered command"), "{metadata}");
    assert!(metadata.contains("Evidence"), "{metadata}");
    assert_eq!(recovered.semantic_projection().execution_wall_count(), 1);

    // Equivalent native/result representations are shown once in the body.
    let same = codex_rows(&[
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "same output"),
        custom_call_row(
            2,
            "call-same",
            r#"text(await tools.exec_command({cmd:"echo same"}));"#,
        ),
        custom_output_row(
            3,
            "call-same",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "same-chunk",
                "wall_time_seconds": 0.1,
                "exit_code": 0,
                "output": "SAME-OUTPUT-VALUE"
            }))]),
        ),
        owned_command_row(
            4,
            "native-same",
            "echo same",
            "C:/repo",
            Some(42),
            "call-same",
            2050,
            2150,
            "completed",
            0,
            "SAME-OUTPUT-VALUE",
        ),
        usage("response-same", 1, 1),
    ]);
    let same_execution = same.access().executions().next().unwrap();
    let same_content = execution_content(&same, same_execution.id());
    assert_eq!(
        same_content.matches("SAME-OUTPUT-VALUE").count(),
        1,
        "{same_content}"
    );
    assert!(same_content.contains("echo same"), "{same_content}");

    // Explicit incomplete evidence stays incomplete.
    let incomplete = codex_rows(&[
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "partial"),
        custom_call_row(
            2,
            "call-incomplete",
            r#"text(await tools.exec_command({cmd:"partial"}));"#,
        ),
        custom_output_row(3, "call-incomplete", exec_output(vec![])),
        owned_command_row(
            4,
            "native-incomplete",
            "partial",
            "C:/repo",
            Some(42),
            "call-incomplete",
            2050,
            2150,
            "incomplete",
            0,
            "PARTIAL-COMMAND-OUTPUT",
        ),
        usage("response-call-incomplete", 1, 1),
    ]);
    let incomplete_execution = incomplete.access().executions().next().unwrap();
    assert_eq!(incomplete_execution.status(), SemanticStatus::Incomplete);
    let incomplete_content = execution_content(&incomplete, incomplete_execution.id());
    assert!(
        incomplete_content.contains("Incomplete"),
        "{incomplete_content}"
    );
    assert!(
        incomplete_content.contains("PARTIAL-COMMAND-OUTPUT"),
        "{incomplete_content}"
    );
}

#[test]
fn execution_wall_excludes_ambiguous_unassociated_evidence_and_preserves_supplementary_access() {
    let rows = vec![
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        user(1, "hello"),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"answer one"}}),
        usage("r1", 10, 2),
        json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"t1","item":{"type":"FileChange","status":"completed","id":"file-turn","changes":{"src/turn.rs":{"type":"update","unified_diff":"+turn"}},"stdout":"turn-owned-file"}}}),
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","status":"completed","id":"orphan-file","changes":{"src/orphan.rs":{"type":"update","unified_diff":"+orphan"}},"stdout":"ORPHAN-UNASSOCIATED"}}}),
    ];
    let session = codex_rows(&rows);
    let access = session.access();
    assert_eq!(access.executions().count(), 0);
    assert_eq!(access.unassociated_activities().count(), 1);
    let supplementary = document::supplementary_activities(&session);
    assert!(supplementary
        .iter()
        .any(|(category, _)| *category == "Unassociated"));
    let supplementary_copy = crate::session::supplementary_document(&session);
    assert!(
        supplementary_copy.contains("src/orphan.rs"),
        "{supplementary_copy}"
    );
    assert!(
        supplementary_copy.contains("ORPHAN-UNASSOCIATED"),
        "{supplementary_copy}"
    );
    let mut app = App::from_session(session);
    let view = app.view_id(0, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).slots, 0);
    let wall = body_text(&app, &terminal, 0);
    assert!(wall.contains("No executions identified"), "{wall}");

    // Empty Execution walls distinguish no executions from unavailable sessions.
    for (adapter, fixture) in [
        ("codex", "greeting-codex.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
    ] {
        let session = load(adapter, fixture);
        let mut app = App::from_session(session);
        let detail = split_detail(&mut app);
        let view = app.view_id(0, None).unwrap();
        app.switch_wall_mode_in(view, WallMode::Execution);
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        frame(&mut app, &mut terminal);
        assert_eq!(app.win.views.get(view).slots, 0, "{fixture}");
        assert_eq!(app.win.views.get(view).sel, None, "{fixture}");
        let wall_screen = body_text(&app, &terminal, 0);
        assert!(
            wall_screen.contains("No executions identified"),
            "{fixture}: {wall_screen}"
        );
        let screen = body_text(&app, &terminal, detail);
        assert!(!screen.contains("Execution ·"), "{fixture}: {screen}");
    }
}

#[test]
fn execution_modes_keep_selection_pin_follow_mapping_and_multiple_views() {
    let mut app = App::from_session(multi_execution_rows_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(160, 44)).unwrap();
    frame(&mut app, &mut terminal);
    app.switch_wall_mode_in(view, WallMode::Execution);
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).slots, 2);
    let first_target = app.detail_id(detail).unwrap();
    assert!(matches!(first_target.id, DetailId::Execution(_)));

    app.toggle_detail_pin(detail);
    app.win.views.get_mut(view).sel = Some(1);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_id(detail), Some(first_target.clone()));
    assert!(body_text(&app, &terminal, detail).contains("alpha result"));

    // Pinning survives switching away from Execution and still resolves its target.
    app.switch_wall_mode_in(view, WallMode::Context);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_id(detail), Some(first_target.clone()));
    app.switch_wall_mode_in(view, WallMode::Execution);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).sel, Some(1));
    app.toggle_detail_pin(detail);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Execution(
            app.slot_id_in(view, WallMode::Execution, 1)
                .id
                .clone()
                .into_execution()
                .unwrap()
        ))
    );

    // Live follows the newest semantic Execution while wall selection stays independent.
    app.toggle_live(detail);
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    let newest = app.slot_id_in(view, WallMode::Execution, 1);
    assert_eq!(app.detail_id(detail), Some(newest));
    assert_eq!(app.win.views.get(view).sel, Some(0));
    app.toggle_live(detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).sel, Some(0));

    // Two Session views of one session keep independent Execution state.
    let mut multi = App::from_session(multi_execution_rows_session());
    let (left, right) = two_panes(&mut multi, PaneKind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(150, 30)).unwrap();
    frame(&mut multi, &mut terminal);
    let left_view = multi.view_id(left, None).unwrap();
    let right_view = multi.view_id(right, None).unwrap();
    multi.switch_wall_mode_in(left_view, WallMode::Execution);
    multi.switch_wall_mode_in(right_view, WallMode::Execution);
    frame(&mut multi, &mut terminal);
    {
        let left_state = multi
            .win
            .views
            .get_mut(left_view)
            .state_mut(WallMode::Execution);
        left_state.size = Size::Compact;
        left_state.sel = Some(0);
        left_state.follow = false;
        left_state.scroll = 0;
        let right_state = multi
            .win
            .views
            .get_mut(right_view)
            .state_mut(WallMode::Execution);
        right_state.size = Size::Large;
        right_state.sel = Some(1);
        right_state.follow = true;
    }
    frame(&mut multi, &mut terminal);
    assert_eq!(multi.win.views.get(left_view).sel, Some(0));
    assert_eq!(multi.win.views.get(right_view).sel, Some(1));
    assert_eq!(
        multi
            .win
            .views
            .get(left_view)
            .state(WallMode::Execution)
            .size,
        Size::Compact
    );
    assert_eq!(
        multi
            .win
            .views
            .get(right_view)
            .state(WallMode::Execution)
            .size,
        Size::Large
    );
    multi.switch_wall_mode_in(left_view, WallMode::Round);
    frame(&mut multi, &mut terminal);
    assert_eq!(multi.win.views.get(right_view).mode, WallMode::Execution);
    assert_eq!(multi.win.views.get(right_view).sel, Some(1));

    // Round -> Execution selects the round's first Execution; Execution -> Round
    // restores the owning Round identity.
    let mut mapped = App::from_session(multi_execution_rows_session());
    let _ = split_detail(&mut mapped);
    let mapped_view = mapped.view_id(0, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut mapped, &mut terminal);
    let round_target = mapped.slot_id_in(mapped_view, WallMode::Round, 0);
    mapped.win.views.get_mut(mapped_view).sel = Some(0);
    mapped.switch_wall_mode_in(mapped_view, WallMode::Execution);
    assert_eq!(mapped.win.views.get(mapped_view).mode, WallMode::Execution);
    let execution_target = mapped.slot_id_in(
        mapped_view,
        WallMode::Execution,
        mapped.win.views.get(mapped_view).sel.unwrap(),
    );
    mapped.switch_wall_mode_in(mapped_view, WallMode::Round);
    assert_eq!(
        mapped.slot_id_in(
            mapped_view,
            WallMode::Round,
            mapped.win.views.get(mapped_view).sel.unwrap()
        ),
        round_target
    );
    mapped.switch_wall_mode_in(mapped_view, WallMode::Execution);
    assert_eq!(
        mapped.slot_id_in(
            mapped_view,
            WallMode::Execution,
            mapped.win.views.get(mapped_view).sel.unwrap()
        ),
        execution_target
    );
}

fn multi_execution_rows_session() -> Session {
    codex_rows(&[
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "run both"),
        function_call_row(2, "call-alpha", "alpha", json!({"path":"a"})),
        function_call_row(3, "call-beta", "beta", json!({"path":"b"})),
        function_output_row(4, "call-alpha", json!("alpha result")),
        function_output_row(5, "call-beta", json!("beta result")),
        usage("response-call-alpha", 2, 3),
    ])
}

trait DetailIdExecutionExt {
    fn into_execution(self) -> Option<String>;
}

impl DetailIdExecutionExt for DetailId {
    fn into_execution(self) -> Option<String> {
        match self {
            DetailId::Execution(id) => Some(id),
            _ => None,
        }
    }
}

#[test]
fn execution_wall_receives_live_revisions_and_keeps_identity() {
    let dir = crate::temp::TestDir::new("execution-live");
    let path = dir.join("rollout-execution-live.jsonl");
    let first: String = [
        event(0, json!({"type":"task_started","turn_id":"live-1"})),
        user(1, "live request one"),
        function_call_row(2, "call-live-1", "alpha", json!({"path":"one"})),
        function_output_row(3, "call-live-1", json!("live result one")),
        usage("response-call-live-1", 10, 2),
    ]
    .iter()
    .map(|row| format!("{row}\n"))
    .collect();
    std::fs::write(&path, first.as_bytes()).unwrap();
    let mut app = App::new();
    app.set_gev_monitoring(false);
    app.set_codex_monitoring(false);
    let id = match app.register_monitored("codex", path.clone()) {
        workspace::RegisterOutcome::Registered { id, .. } => id,
        _ => panic!("live registration failed"),
    };
    wait_until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.access().executions().count() == 1)
    });
    let detail = split_detail(&mut app);
    let view = app
        .win
        .views
        .ids()
        .find(|&view| app.win.views.get(view).session == Some(id))
        .unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    app.win.views.get_mut(view).sel = Some(0);
    app.toggle_live(detail);
    let mut terminal = Terminal::new(TestBackend::new(130, 32)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).slots, 1);
    let first_id = app.slot_id_in(view, WallMode::Execution, 0).id;
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(first_id.clone())
    );

    let second: String = [
        event(600, json!({"type":"task_started","turn_id":"live-2"})),
        user(2, "live request two"),
        function_call_row(3, "call-live-2", "beta", json!({"path":"two"})),
        function_output_row(4, "call-live-2", json!("live result two")),
        usage("response-call-live-2", 20, 4),
    ]
    .iter()
    .map(|row| format!("{row}\n"))
    .collect();
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(second.as_bytes())
        .unwrap();
    wait_until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.access().executions().count() == 2)
    });
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).slots, 2);
    assert_eq!(
        app.slot_id_in(
            view,
            WallMode::Execution,
            app.win.views.get(view).sel.unwrap()
        )
        .id,
        first_id,
        "existing Execution identity survives a live revision"
    );
    let newest = app.slot_id_in(view, WallMode::Execution, 1).id;
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(newest),
        "Live Execution Detail follows the newest execution"
    );
    assert_eq!(
        app.ws.get(id).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("live result two"), "{screen}");
}

#[test]
fn execution_detail_playback_reveals_gate_output_without_future_leaks() {
    let dir = crate::temp::TestDir::new("execution-playback");
    let path = dir.join("rollout-execution-playback.jsonl");
    let marker =
        "FUTURE-EXECUTION-OUTPUT-1234567890-ABCDEFGHIJKLMNOPQRSTUVWXYZ-abcdefghijklmnopqrstuvwxyz";
    let rows = [
        event(0, json!({"type":"task_started","turn_id":"t-exec"})),
        user(1, "reveal execution"),
        json!({
            "timestamp": stamp(500),
            "type": "response_item",
            "metadata": {"history_sequence": 2, "sampled_through_sequence": 1},
            "payload": {
                "type": "custom_tool_call", "turn_id": "t-exec", "response_id": "r1",
                "call_id": "call-reveal", "name": "exec",
                "input": "text(await tools.exec_command({cmd:\"reveal\"}));"
            }
        }),
        json!({
            "timestamp": stamp(5950),
            "type": "response_item",
            "metadata": {"history_sequence": 3},
            "payload": {
                "type": "custom_tool_call_output", "turn_id": "t-exec",
                "call_id": "call-reveal",
                "output": exec_output(vec![chunk_text(json!({
                    "chunk_id": "c1", "wall_time_seconds": 0.1,
                    "exit_code": 0, "output": marker
                }))])
            }
        }),
        usage("response-reveal", 5, 2),
        event(12000, json!({"type":"task_complete","turn_id":"t-exec"})),
    ];
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    std::fs::write(&path, text.as_bytes()).unwrap();
    let mut app = App::load_recording("codex", &path).unwrap();
    app.open_prompt_workspace();
    app.win.reveal_rate = 20;
    let wall = app.view_id(0, None).unwrap();
    let detail = detail_pane(&app);
    app.switch_wall_mode_in(wall, WallMode::Execution);
    let mut terminal = Terminal::new(TestBackend::new(220, 48)).unwrap();
    let mut frame = |app: &mut App| {
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal.backend().to_string()
    };
    frame(&mut app);
    let (_, live) = app.hits.live_buttons[0];
    click(&mut app, live);
    frame(&mut app);
    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    app.advance_playback(t + Duration::from_millis(1000));
    let before = frame(&mut app);
    assert!(before.contains("Execution"), "{before}");
    assert!(!before.contains("FUTURE"), "future output leaked: {before}");

    app.advance_playback(t + Duration::from_millis(6000));
    let partial = frame(&mut app);
    assert!(partial.contains("FUT"), "partial output missing: {partial}");
    assert!(
        !partial.contains(marker),
        "future output fully leaked: {partial}"
    );
    app.advance_playback(t + Duration::from_millis(14000));
    let full = frame(&mut app);
    assert!(full.contains(marker), "{full}");
    app.seek(Duration::from_millis(1000));
    let earlier = frame(&mut app);
    assert!(
        !earlier.contains("FUTURE"),
        "backward seek leaked: {earlier}"
    );
    let _ = detail;
}

#[test]
fn execution_detail_handles_large_outputs_search_copy_export_and_codex_gev() {
    let long = (0..30)
        .map(|index| format!("long-execution-row-{index:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let rows = vec![
        event(0, json!({"type":"task_started","turn_id":"t1"})),
        user(1, "large tool result"),
        custom_call_row(
            2,
            "call-large",
            r#"text(await tools.exec_command({cmd:"echo SEARCH-EXECUTION-MARKER"}));"#,
        ),
        custom_output_row(
            3,
            "call-large",
            exec_output(vec![chunk_text(json!({
                "chunk_id": "c1",
                "wall_time_seconds": 0.2,
                "exit_code": 0,
                "output": long
            }))]),
        ),
        usage("response-large", 5, 2),
    ];
    let session = codex_rows(&rows);
    let execution = session.access().executions().next().unwrap();
    let default_content = execution_content(&session, execution.id());
    assert!(
        default_content.contains("SEARCH-EXECUTION-MARKER"),
        "{default_content}"
    );
    assert!(
        !default_content.contains("long-execution-row-00"),
        "{default_content}"
    );
    assert!(
        !default_content.contains("long-execution-row-29"),
        "{default_content}"
    );
    let document = document::execution(&session, &execution);
    assert!(document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title == "Result") && block.collapsed
    }));
    let result_key = document
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            BlockKind::Section(title) if title == "Result" => Some(block.section_key.clone()),
            _ => None,
        })
        .expect("collapsed Result section");
    let mut expansion = std::collections::BTreeMap::new();
    expansion.insert(result_key, true);
    let expanded = crate::session::execution_content_with_settings(
        &session,
        execution,
        &DetailSettings::default(),
        &expansion,
    );
    assert!(expanded.contains("long-execution-row-00"), "{expanded}");
    assert!(expanded.contains("long-execution-row-29"), "{expanded}");

    let metadata = execution.markdown();
    assert!(metadata.contains("long-execution-row-00"), "{metadata}");
    assert!(metadata.contains("long-execution-row-29"), "{metadata}");
    assert!(metadata.contains("Execution ID"), "{metadata}");

    let mut app = App::from_session(session.clone());
    let detail = split_detail(&mut app);
    let view = app.view_id(0, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("SEARCH-EXECUTION-MARKER"), "{screen}");
    assert!(!screen.contains("long-execution-row-00"), "{screen}");

    let copy = app.detail_copy_markdown(detail).unwrap();
    assert_eq!(copy, default_content);
    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata_screen = body_text(&app, &terminal, detail);
    assert!(metadata_screen.contains("Metadata"), "{metadata_screen}");
    assert!(
        metadata_screen.contains("Execution ID"),
        "{metadata_screen}"
    );
    let metadata_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(
        metadata_copy.contains("long-execution-row-00"),
        "{metadata_copy}"
    );
    assert!(metadata_copy.contains("Execution ID"), "{metadata_copy}");

    // Search remains leaf-oriented and navigates to the owning Round/document.
    app.detail_view_mut(detail).viewport.metadata = false;
    app.win.layout.set_focus(0);
    assert!(app.open_session_search());
    app.handle_paste("SEARCH-EXECUTION-MARKER");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 2);
    assert!(!app.session_search.as_ref().unwrap().results.is_empty());
    frame(&mut app, &mut terminal);
    let session_id = app.view_session(view);
    assert!(app.win.views.ids().any(|id| {
        let view = app.win.views.get(id);
        view.session == Some(session_id) && view.mode == WallMode::Round
    }));

    // Existing exports remain available and include the execution content.
    let transcript = session.markdown().transcript();
    assert!(
        transcript.contains("SEARCH-EXECUTION-MARKER"),
        "{transcript}"
    );
    let evidence = session.markdown().execution();
    assert!(evidence.contains("SEARCH-EXECUTION-MARKER"), "{evidence}");

    // Codex and gev fixtures both expose semantic Execution walls and Detail.
    for (adapter, file) in [
        ("codex", "codex.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
        ("gev", "gev/need/events.jsonl"),
    ] {
        let session = load(adapter, file);
        let executions: Vec<_> = session.access().executions().collect();
        assert!(
            !executions.is_empty() || file == "gev/direct/events.jsonl",
            "{adapter}:{file}"
        );
        let mut app = App::from_session(session.clone());
        let _ = split_detail(&mut app);
        let view = app.view_id(0, None).unwrap();
        app.switch_wall_mode_in(view, WallMode::Execution);
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        frame(&mut app, &mut terminal);
        let expected = session.semantic_projection().execution_wall_count();
        assert_eq!(app.win.views.get(view).slots, expected, "{adapter}:{file}");
        let mut detail_content = String::new();
        for execution in &executions {
            detail_content.push_str(&execution_content(&session, execution.id()));
        }
        if !executions.is_empty() {
            assert!(
                detail_content.contains("Execution ID"),
                "{adapter}:{file}: {detail_content}"
            );
            assert!(
                detail_content.contains("Evidence"),
                "{adapter}:{file}: {detail_content}"
            );
        }
        if file == "gev/need/events.jsonl" {
            assert!(
                detail_content.contains("NEED: lines 2-2"),
                "{adapter}:{file}: {detail_content}"
            );
            assert!(
                detail_content.contains("fixture data"),
                "{adapter}:{file}: {detail_content}"
            );
        }
    }
}

#[test]
fn execution_wall_with_frozen_45_171_535_recordings_matches_existing_projection() {
    for (label, file) in [
        ("45", "C:/Users/ncode/.gev/tmp/q4-p4/45-round.jsonl"),
        ("171", "C:/Users/ncode/.gev/tmp/q4-p4/171-round.jsonl"),
        ("535", "C:/Users/ncode/.gev/tmp/q4-p4/large-11mb.jsonl"),
    ] {
        let path = Path::new(file);
        if !path.exists() {
            continue;
        }
        let session = crate::session::import("codex", path).unwrap();
        let access = session.access();
        let executions = access.executions().count();
        let expected_wall = session.semantic_projection().execution_wall_count();
        assert_eq!(expected_wall, executions, "{label}");
        let mut app = App::from_session(session.clone());
        let view = app.view_id(0, None).unwrap();
        app.switch_wall_mode_in(view, WallMode::Execution);
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        frame(&mut app, &mut terminal);
        assert_eq!(app.win.views.get(view).slots, executions, "{label}");
        let first = app.slot_id_in(view, WallMode::Execution, 0);
        let first_execution = access.executions().next().unwrap();
        assert_eq!(
            first.id,
            DetailId::Execution(first_execution.id().to_owned()),
            "{label}"
        );
        let content = execution_content(&session, first_execution.id());
        assert!(content.contains("Execution ID"), "{label}: {content}");
    }
}

#[test]
fn execution_detail_settings_disclosure_and_search_and_selection_work() {
    let session = multi_command_session();
    let execution = session.access().executions().next().unwrap();
    let mut settings = DetailSettings::default();
    settings.set_section(SectionKind::ToolResult, SectionState::Hide);
    let hidden = crate::session::execution_content_with_settings(
        &session,
        execution,
        &settings,
        &std::collections::BTreeMap::new(),
    );
    assert!(hidden.contains("echo one"), "{hidden}");
    assert!(!hidden.contains("OUTPUT-COMMAND-ONE"), "{hidden}");

    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let view = app.view_id(0, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    let mut terminal = Terminal::new(TestBackend::new(160, 44)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Execution · exec"), "{screen}");
    assert!(screen.contains("OUTPUT-COMMAND-ONE"), "{screen}");
    app.detail_settings
        .set_section(SectionKind::ToolResult, SectionState::Hide);
    frame(&mut app, &mut terminal);
    let hidden_screen = body_text(&app, &terminal, detail);
    assert!(
        !hidden_screen.contains("OUTPUT-COMMAND-ONE"),
        "{hidden_screen}"
    );
    assert!(hidden_screen.contains("echo one"), "{hidden_screen}");
    app.detail_settings
        .set_section(SectionKind::ToolResult, SectionState::Open);
    app.detail_settings
        .set_section(SectionKind::Execution, SectionState::Hide);
    frame(&mut app, &mut terminal);
    let hidden_execution = body_text(&app, &terminal, detail);
    assert!(!hidden_execution.contains("echo one"), "{hidden_execution}");
    assert!(
        !hidden_execution.contains("OUTPUT-COMMAND-ONE"),
        "{hidden_execution}"
    );
    assert!(!app.hits.detail_surfaces.is_empty());
    assert!(app
        .detail_document_key(detail, false, 80, app.detail_id(detail))
        .is_some());
    assert!(app.detail_copy_available(detail));
}
