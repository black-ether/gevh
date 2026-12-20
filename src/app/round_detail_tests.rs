use super::test_support::*;
use super::*;
use crate::session::document::BlockKind;
use crate::session::semantic::Status;
use crate::session::{ApprovalState, OperationKind, QuestionState};
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn count_rendered(document: &crate::session::document::Document, needle: &str) -> usize {
    document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Section(title) | BlockKind::Metrics(title) | BlockKind::Text(title) => {
                Some(title.as_str())
            }
            BlockKind::Field { key, value, .. } => {
                (key.contains(needle) || value.contains(needle)).then_some(needle)
            }
            BlockKind::Message { parts, .. } => parts
                .iter()
                .find_map(|part| part.contains(needle).then_some(needle)),
            BlockKind::Command { script, .. } | BlockKind::Code { text: script, .. } => {
                script.contains(needle).then_some(needle)
            }
            BlockKind::Diff(diff) => diff.contains(needle).then_some(needle),
            BlockKind::Summary(parts) => parts
                .iter()
                .find_map(|part| part.text.contains(needle).then_some(needle)),
            BlockKind::ExecutionOutcome(parts) => parts
                .iter()
                .find_map(|part| part.text.contains(needle).then_some(needle)),
        })
        .filter(|text| text.contains(needle))
        .count()
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_round_wall_and_detail() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"));
    let _ = path;
    let rollout = std::env::var_os("GEVH_REFERENCE").unwrap();
    let session = crate::session::import("codex", Path::new(&rollout)).unwrap();
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 45);
    let distribution: Vec<usize> = access.turns().map(|turn| turn.rounds().count()).collect();
    assert_eq!(distribution, vec![21, 3, 11, 10]);
    let executions: Vec<_> = access.executions().collect();
    assert_eq!(executions.len(), 39);
    let mut owned_executions = 0usize;
    let mut command_operations = 0usize;
    let mut multi_command_invocations = 0usize;
    let mut poll_operations = 0usize;
    let mut poll_invocations = 0usize;
    let mut yielded = 0usize;
    let mut approvals = 0usize;
    let mut justified = 0usize;
    let mut questions = 0usize;
    let mut accepted_unanswered = 0usize;
    let mut sleeps = 0usize;
    let mut failed = 0usize;
    let mut final_answers = 0usize;
    let mut total_command_blocks = 0usize;
    let mut total_final_answer_sections = 0usize;
    for round in &rounds {
        let document = crate::session::document::round(&session, round);
        total_command_blocks += document
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Command { .. }))
            .count();
        total_final_answer_sections += document
            .blocks
            .iter()
            .filter(
                |block| matches!(&block.kind, BlockKind::Section(title) if title == "Final Answer"),
            )
            .count();
        owned_executions += round.executions().count();
        final_answers += round.final_answers().count();
        for execution in round.executions() {
            let operations: Vec<_> = execution.operations().collect();
            let commands = operations
                .iter()
                .filter_map(|operation| operation.command())
                .collect::<Vec<_>>();
            command_operations += commands.len();
            if commands.len() > 1 {
                multi_command_invocations += 1;
            }
            yielded += commands.iter().filter(|command| command.yielded()).count();
            failed += commands
                .iter()
                .filter(|command| command.status() == Status::Failed)
                .count();
            let polls = operations
                .iter()
                .filter_map(|operation| operation.poll())
                .collect::<Vec<_>>();
            poll_operations += polls.len();
            if !polls.is_empty() {
                poll_invocations += 1;
            }
            for operation in &operations {
                match operation.kind() {
                    OperationKind::Approval => {
                        approvals += 1;
                        let approval = operation.approval().unwrap();
                        assert_eq!(approval.state(), ApprovalState::Requested);
                        assert_eq!(approval.granted(), None);
                        if approval
                            .justification()
                            .is_some_and(|text| !text.trim().is_empty())
                        {
                            justified += 1;
                        }
                    }
                    OperationKind::Question => {
                        questions += 1;
                        let question = operation.question().unwrap();
                        if question.state() == QuestionState::Accepted
                            && question.accepted() == Some(true)
                            && !question.answered()
                            && question.answer().is_none()
                        {
                            accepted_unanswered += 1;
                        }
                    }
                    OperationKind::Sleep => sleeps += 1,
                    _ => (),
                }
            }
        }
    }
    assert_eq!(owned_executions, 39);
    assert_eq!(command_operations, 41);
    assert_eq!(total_command_blocks, 41);
    assert_eq!(multi_command_invocations, 4);
    assert_eq!(poll_operations, 5);
    assert_eq!(poll_invocations, 4);
    assert_eq!(yielded, 5);
    assert_eq!(approvals, 7);
    assert_eq!(justified, 7);
    assert_eq!(questions, 1);
    assert_eq!(accepted_unanswered, 1);
    assert_eq!(sleeps, 1);
    assert_eq!(failed, 1);
    assert_eq!(final_answers, 4);
    assert_eq!(total_final_answer_sections, 4);

    // Round 7 is the empty wake-up round and remains a legitimate brick.
    let round7 = &rounds[6];
    assert_eq!(round7.number(), 7);
    assert_eq!(round7.model().id(), round7.id());
    let document7 = crate::session::document::round(&session, round7);
    assert!(count_rendered(&document7, "Round 07") >= 1);

    // Every round from the shared hierarchy is exactly one Round wall brick.
    let round_ids: Vec<String> = rounds.iter().map(|round| round.id().to_owned()).collect();
    let _ = access;
    let mut app = App::from_session(session);
    assert_eq!(app.wall_ids().len(), 45);
    assert_eq!(app.wall_ids(), round_ids.as_slice());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.view().slots, 45);
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_compact_round_presentation() {
    let rollout = std::env::var_os("GEVH_REFERENCE").unwrap();
    let session = crate::session::import("codex", Path::new(&rollout)).unwrap();
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    let empty = std::collections::BTreeMap::new();
    let body = |number: usize| {
        let round = rounds
            .iter()
            .find(|round| round.number() == number)
            .unwrap_or_else(|| panic!("round {number}"));
        crate::session::round_content_with_expansion(&session, *round, &empty)
    };

    for round in &rounds {
        let document = crate::session::document::round(&session, round);
        for block in &document.blocks {
            match &block.kind {
                BlockKind::Section(title) => {
                    assert!(
                        !title.starts_with("Operation "),
                        "round {}: {title}",
                        round.number()
                    );
                }
                BlockKind::Metrics(text) => {
                    for forbidden in [
                        "Native role",
                        "Evidence ·",
                        "Coverage ·",
                        "Observed ·",
                        "Sampled through",
                        "Invocation ",
                    ] {
                        assert!(
                            !text.contains(forbidden),
                            "round {} metric leaked {forbidden:?}: {text}",
                            round.number()
                        );
                    }
                }
                BlockKind::Field { key, .. } => {
                    for forbidden in ["Native role", "Evidence", "Coverage", "Invocation"] {
                        assert!(
                            !key.contains(forbidden),
                            "round {} field leaked {forbidden:?}: {key}",
                            round.number()
                        );
                    }
                }
                _ => (),
            }
        }
    }

    let round1 = body(1);
    assert!(round1.starts_with("- Turn 01 · Round 01 · Response recorded\n- Duration · ≈"));
    assert!(round1.contains("\n- Tokens · "));
    assert!(
        round1.contains(" input · ")
            && round1.contains(" cached input · ")
            && round1.contains(" output\n")
    );
    assert!(round1.contains("\n## User\n"));
    assert!(round1.contains("\n## Progress\n"));
    assert!(round1.contains("\n## Execution · exec\n"));
    assert!(round1.contains("\n- Outcome · Exit 0 · Completed · "));
    assert!(!round1.contains("## Result"));
    assert!(!round1.contains("Previous Context"));
    assert!(!round1.contains("Original invocation"));
    let r1_round = rounds.iter().find(|round| round.number() == 1).unwrap();
    let document = crate::session::document::round(&session, r1_round);
    assert!(!document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title == "Result" || title.starts_with("Previous Context") || title.starts_with("Original invocation"))
    }));
    let metadata_copy = crate::session::round_document_activity(&session, *r1_round);
    for token in [
        "- Activity ID:",
        "- Response ID:",
        "- Tokens:",
        "- Model:",
        "Round coverage:",
        "Original invocation · raw",
    ] {
        assert!(
            metadata_copy.contains(token),
            "metadata copy missing {token}"
        );
    }
    let metadata_lines = crate::execution::round_metadata(&session, *r1_round)
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    for token in [
        "Metadata",
        "Response ID",
        "Tokens ·",
        "Coverage ·",
        "Raw record",
        "Activity ID",
        "Round input",
    ] {
        assert!(
            metadata_lines.contains(token),
            "metadata view missing {token}"
        );
    }

    let round16 = body(16);
    assert_eq!(round16.matches("\n## Command ").count(), 2);
    assert_eq!(
        round16
            .matches("\n- Outcome · Exit 0 · Completed · ")
            .count(),
        2
    );
    assert!(!round16.contains("Operation "));

    let round15 = body(15);
    assert_eq!(
        round15
            .matches("Approval · Requested · grant not recorded")
            .count(),
        1
    );
    assert_eq!(round15.matches("Justification").count(), 1);
    assert!(round15.contains("Permissions"));
    assert!(!round15.contains("## Approval"));

    let round11 = body(11);
    assert!(round11.contains("Yielded · session "));
    assert!(round11.contains("\n- Outcome · Exit 0 · Completed · "));

    let round13 = body(13);
    assert!(round13.contains("## Poll · Write stdin"));
    assert!(round13.contains("Poll status · Completed"));
    assert!(!round13.contains("Operation "));

    let round2 = body(2);
    assert!(round2.contains("## Question"));
    assert!(round2.contains("- Question · Accepted · accepted true · answered no"));
    assert_eq!(round2.matches("- `Option`:").count(), 2);

    let round31 = body(31);
    assert!(round31.contains("\n- Outcome · Exit 1 · Failed · "));
    assert!(!round31.contains("Operation "));

    let round7 = body(7);
    assert!(round7.starts_with(
        "- Turn 01 · Round 07 · Response unavailable\n- Duration · Unavailable\n- Tokens · "
    ));
    assert!(round7.contains("\n## Result · Inferred\n"), "{round7}");
    assert!(round7.contains("Sleep completed."), "{round7}");
    assert!(round7.contains("Response content unavailable"), "{round7}");
    assert!(!round7.contains("Previous Context"), "{round7}");
    assert!(!round7.contains("Steering"), "{round7}");

    let round21 = body(21);
    assert!(round21.contains("\n## Final Answer\n"));
    assert!(!round21.contains("## Tool Result"));

    let round6 = body(6);
    assert!(round6.contains("\n## Sleep\n"));
    assert!(round6.contains("\n- Requested · "));
    assert!(round6.contains("\n- Completed · "));

    let round37 = body(37);
    assert!(round37.contains("\n## Thinking\n"));
    assert!(!round37.contains("## Reasoning"));
    assert!(!round37.contains("Evidence ·"));
}

fn compact_result_session(output: &str) -> crate::session::Session {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let chunk = json!({
        "chunk_id": "chunk",
        "exit_code": 0,
        "output": output,
        "original_token_count": 1,
        "wall_time_seconds": 0.5
    });
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run the tool"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2},"payload":{"type":"custom_tool_call","name":"exec","call_id":"x","status":"completed","input":"text(await tools.exec_command({cmd:\"echo hello\"}))"}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"x","output":[
            {"type":"input_text","text":"Script completed\nWall time 0.5 seconds\nOutput:\n"},
            {"type":"input_text","text":chunk.to_string()}
        ]}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r","usage":{"input_tokens":10,"output_tokens":2,"cached_input_tokens":4}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    reader.finish()
}

#[test]
fn compact_round_presentation_collapses_long_results_and_keeps_evidence_accessible() {
    let long = (0..12)
        .map(|index| format!("long-result-row-{index:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let session = compact_result_session(&long);
    let round = session.access().rounds().next().unwrap();
    let document = crate::session::document::round(&session, &round);
    assert!(document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title == "Execution · exec")
    }));
    assert!(!document
        .blocks
        .iter()
        .any(|block| { matches!(&block.kind, BlockKind::Section(title) if title == "Result") }));
    assert!(!document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title.starts_with("Operation"))
    }));

    let empty = std::collections::BTreeMap::new();
    let default = crate::session::round_content_with_expansion(&session, round, &empty);
    assert!(
        default.starts_with("- #1 Turn 01 · Round 01 · "),
        "{default}"
    );
    assert!(
        default.contains("\n- 10 input · 4 cached input · 2 output · partial"),
        "{default}"
    );
    assert!(default.contains("echo hello"), "{default}");
    assert!(
        default.contains("- Outcome · Exit 0 · Completed · ≈500 ms"),
        "{default}"
    );
    assert!(!default.contains("long-result-row-00"));
    assert!(!default.contains("Native role"));
    assert!(!default.contains("Evidence ·"));
    assert!(!default.contains("Previous Context"));
    assert!(!default.contains("Original invocation"));

    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, PaneKind::Detail);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("Outcome · Exit 0 · Completed · ≈500 ms"),
        "{screen}"
    );
    assert!(!screen.contains("▸ Result"), "{screen}");
    assert!(!screen.contains("long-result-row-00"), "{screen}");

    let ordinary = app.detail_copy_markdown(detail).unwrap();
    assert_eq!(ordinary, default);
    assert!(!ordinary.contains("long-result-row-00"));
    assert!(!ordinary.contains("Session · "));

    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata_screen = body_text(&app, &terminal, detail);
    assert!(metadata_screen.contains("Metadata"), "{metadata_screen}");
    assert!(metadata_screen.contains("Activity ID"), "{metadata_screen}");
    assert!(metadata_screen.contains("Raw record"), "{metadata_screen}");
    let metadata_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(
        metadata_copy.contains("long-result-row-00"),
        "{metadata_copy}"
    );
    assert!(metadata_copy.contains("- Activity ID:"), "{metadata_copy}");
    assert!(metadata_copy.contains("## Evidence"), "{metadata_copy}");

    let short_session = compact_result_session("unique-short-result");
    let short_round = short_session.access().rounds().next().unwrap();
    let short = crate::session::round_content_with_expansion(&short_session, short_round, &empty);
    assert!(!short.contains("## Result"), "{short}");
    assert!(!short.contains("unique-short-result"), "{short}");
    let short_metadata = crate::session::round_document_activity(&short_session, short_round);
    assert!(
        short_metadata.contains("unique-short-result"),
        "{short_metadata}"
    );
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_round_scope_input_attribution_and_context_fallback() {
    let rollout = std::env::var_os("GEVH_REFERENCE").unwrap();
    let session = crate::session::import("codex", Path::new(&rollout)).unwrap();
    let access = session.access();
    let rounds: Vec<_> = access.rounds().collect();
    assert_eq!(rounds.len(), 45);
    assert_eq!(
        access
            .turns()
            .map(|turn| turn.rounds().count())
            .collect::<Vec<_>>(),
        vec![21, 3, 11, 10]
    );
    assert_eq!(access.executions().count(), 39);
    assert!(crate::session::document::supplementary_activities(&session).is_empty());

    let empty = std::collections::BTreeMap::new();
    for round in &rounds {
        let document = crate::session::document::round(&session, round);
        assert!(!document.blocks.iter().any(|block| {
            matches!(&block.kind, BlockKind::Section(title) if title.starts_with("Supplementary"))
        }));
    }

    // Round 7 remains a genuine usage-only inference with unavailable content,
    // and the sleep result is exposed as its inferred newly consumed input
    // through the shared resource relationship.
    let round7 = &rounds[6];
    let tokens7 = round7.usage().unwrap();
    assert_eq!(
        (tokens7.input, tokens7.cached_input, tokens7.output),
        (Some(30687), Some(30464), Some(1))
    );
    assert!(!round7.has_outputs());
    assert_eq!(round7.inputs().count(), 0);
    assert_eq!(round7.outputs().count(), 0);
    assert_eq!(round7.consumed_inputs().count(), 1);
    let inferred7 = round7.consumed_inputs().next().unwrap();
    assert_eq!(
        inferred7.attribution(),
        crate::session::ConsumptionAttribution::Inferred
    );
    assert_eq!(inferred7.evidence(), crate::session::Evidence::Inferred);
    assert_eq!(inferred7.role(), "function_call_output");
    assert!(inferred7.recorded_input_index().is_none());
    let sleep_execution = rounds[5].executions().next().expect("sleep execution");
    assert_eq!(inferred7.origin_execution_id(), Some(sleep_execution.id()));
    let consumers = sleep_execution.result_consumers();
    assert_eq!(consumers.len(), 1, "{consumers:?}");
    assert_eq!(consumers[0].round_id(), Some(round7.id()));
    assert_eq!(
        consumers[0].attribution(),
        crate::session::ConsumptionAttribution::Inferred
    );
    assert_eq!(
        sleep_execution
            .consuming_rounds()
            .map(|round| round.id())
            .collect::<Vec<_>>(),
        vec![round7.id()]
    );
    assert!(round7
        .gaps()
        .iter()
        .any(|gap| gap == "response items unavailable"));
    let body = |number: usize| {
        let round = rounds
            .iter()
            .find(|round| round.number() == number)
            .unwrap_or_else(|| panic!("round {number}"));
        crate::session::round_content_with_expansion(&session, *round, &empty)
    };
    let round7_body = body(7);
    assert!(round7_body.starts_with(
        "- Turn 01 · Round 07 · Response unavailable\n- Duration · Unavailable\n- Tokens · 30687 input · 30464 cached input · 1 output\n\n## Result · Inferred\n"
    ), "{round7_body}");
    assert!(round7_body.contains("Sleep completed."), "{round7_body}");
    assert!(
        round7_body.ends_with("- Response content unavailable\n"),
        "{round7_body}"
    );
    assert!(!round7_body.contains("## Steering"), "{round7_body}");
    assert!(!round7_body.contains("## Progress"), "{round7_body}");

    // The sleep execution belongs to Round 6, never Round 7 or Round 8.
    let sleep_operations = rounds[5]
        .executions()
        .flat_map(|execution| execution.operations().collect::<Vec<_>>())
        .filter(|operation| operation.kind() == OperationKind::Sleep)
        .count();
    assert_eq!(sleep_operations, 1);
    assert_eq!(rounds[6].executions().count(), 0);
    let round8_sleeps = rounds[7]
        .executions()
        .flat_map(|execution| execution.operations().collect::<Vec<_>>())
        .filter(|operation| operation.kind() == OperationKind::Sleep)
        .count();
    assert_eq!(round8_sleeps, 0);
    assert!(body(6).contains("## Sleep"), "{}", body(6));

    // Steering belongs to Round 8; the sleep result is retained context there,
    // not a fresh Round 8 input and not part of the default Round 8 document.
    let turns: Vec<_> = access.turns().collect();
    let steer8 = turns[0].steering().next().expect("first steering");
    assert_eq!(steer8.round_id(), Some(rounds[7].id()));
    let steer39 = turns[3].steering().next().expect("second steering");
    assert_eq!(steer39.round_id(), Some(rounds[38].id()));
    let document8 = crate::session::document::round(&session, &rounds[7]);
    assert!(!document8.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title.starts_with("Previous Context"))
    }));
    let round8_inputs: Vec<_> = rounds[7].consumed_inputs().collect();
    assert_eq!(round8_inputs.len(), 1);
    assert_eq!(round8_inputs[0].role(), "user");
    assert_eq!(
        round8_inputs[0].attribution(),
        crate::session::ConsumptionAttribution::Recorded
    );
    let round8_body = body(8);
    let after_header = round8_body.split_once("\n\n").unwrap().1;
    assert!(after_header.starts_with("## Steering\n"), "{round8_body}");
    assert!(!round8_body.contains("Sleep completed."), "{round8_body}");
    assert!(!round8_body.contains("## Result"), "{round8_body}");
    assert!(!round8_body.contains("Previous Context"), "{round8_body}");
    let context8 = access
        .markdown_context_round_content(rounds[7].id())
        .unwrap();
    assert!(context8.contains("Sleep completed."), "{context8}");
    assert!(context8.contains("steer"), "{context8}");

    // The equivalent steering boundary at Rounds 38/39 remains correct.
    let body38 = body(38);
    let body39 = body(39);
    assert!(!body38.contains("## Steering"), "{body38}");
    assert!(body39.contains("## Steering"), "{body39}");
    assert!(body39.contains("## Progress"), "{body39}");
    assert!(body(9).contains("## Execution · exec"), "{}", body(9));

    // Round 45 usage is unchanged, and Context content keeps empty-round
    // identity, usage and availability instead of returning only "(none)".
    let tokens45 = rounds[44].usage().unwrap();
    assert_eq!(
        (tokens45.input, tokens45.cached_input, tokens45.output),
        (Some(106916), Some(106368), Some(65))
    );
    assert!(body(45).contains("## Final Answer"), "{}", body(45));
    let context7 = access.markdown_context_round_content(round7.id()).unwrap();
    assert!(!context7.contains("(none)"), "{context7}");
    assert!(context7.contains("Round 07"), "{context7}");
    assert!(
        context7.contains("Tokens · 30687 input · 30464 cached input · 1 output"),
        "{context7}"
    );
    assert!(
        context7.contains("Response content unavailable"),
        "{context7}"
    );
    assert!(!context7.contains("Result · Inferred"), "{context7}");

    let summary = access.usage_summary();
    assert_eq!(summary.rounds_total, 45);
    assert_eq!(summary.rounds_with_usage, 45);
    assert!(!summary.partial);

    // One brick per round, with no separate steering brick.
    let round_ids: Vec<String> = rounds.iter().map(|round| round.id().to_owned()).collect();
    let app = App::from_session(session);
    assert_eq!(app.wall_ids().len(), 45);
    assert_eq!(app.wall_ids(), round_ids.as_slice());
}

#[test]
fn round_copy_and_metadata_follow_inference_boundaries() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run the command"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"custom_tool_call","response_id":"r1","call_id":"call-a","name":"exec","input":"text(await tools.exec_command({cmd:\"echo hello\"}));"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"custom_tool_call_output","call_id":"call-a","output":"UNIQUE-RESULT-VALUE"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"finished"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":20,"output_tokens":3}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let session = reader.finish();
    let rounds: Vec<_> = session.access().rounds().collect();
    assert_eq!(rounds.len(), 2);
    let empty = std::collections::BTreeMap::new();
    let copy1 = crate::session::round_content_with_expansion(&session, rounds[0], &empty);
    let copy2 = crate::session::round_content_with_expansion(&session, rounds[1], &empty);
    assert!(!copy1.contains("UNIQUE-RESULT-VALUE"), "{copy1}");
    assert!(!copy1.contains("## Result"), "{copy1}");
    assert!(!copy1.contains("Previous Context"), "{copy1}");
    assert!(!copy1.contains("Original invocation"), "{copy1}");
    assert_eq!(copy2.matches("UNIQUE-RESULT-VALUE").count(), 1, "{copy2}");
    let result_pos = copy2.find("## Result").unwrap();
    let final_pos = copy2.find("## Final Answer").unwrap();
    assert!(result_pos < final_pos, "{copy2}");
    assert!(!copy2.contains("run the command"), "{copy2}");
    assert!(!copy2.contains("echo hello"), "{copy2}");
    let metadata = crate::session::round_document_activity(&session, rounds[0]);
    assert!(metadata.contains("Original invocation · raw"), "{metadata}");
    assert!(metadata.contains("UNIQUE-RESULT-VALUE"), "{metadata}");
    assert!(metadata.contains("echo hello"), "{metadata}");

    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    let view = app.view_id(wall, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(180, 70)).unwrap();
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_copy_markdown(detail).unwrap(), copy1);
    app.win.views.get_mut(view).sel = Some(1);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_copy_markdown(detail).unwrap(), copy2);
    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(metadata_copy.contains("- Activity ID:"), "{metadata_copy}");
    assert!(
        metadata_copy.contains("UNIQUE-RESULT-VALUE"),
        "{metadata_copy}"
    );
}

#[test]
fn unavailable_response_round_copy_keeps_identity_usage_and_unavailable_state() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":9,"cached_input_tokens":3,"output_tokens":1}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let session = reader.finish();
    let rounds: Vec<_> = session.access().rounds().collect();
    assert_eq!(rounds.len(), 2);
    let empty = std::collections::BTreeMap::new();
    let body = crate::session::round_content_with_expansion(&session, rounds[1], &empty);
    assert!(
        body.starts_with("- #2 Turn 01 · Round 02 · Unavailable · Response unavailable"),
        "{body}"
    );
    assert!(
        body.contains("9 input · 3 cached input · 1 output · partial"),
        "{body}"
    );
    assert!(body.ends_with("- Response content unavailable\n"), "{body}");
    assert!(!body.contains("Previous Context"), "{body}");
    assert!(!body.contains("## Result"), "{body}");
    assert_eq!(rounds[1].consumed_inputs().count(), 0);
}
