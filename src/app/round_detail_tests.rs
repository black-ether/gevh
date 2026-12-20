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
    assert!(round1.contains("\n- Exit 0 · Completed · "));
    assert!(!round1.contains("## Result"));
    let r1_round = rounds.iter().find(|round| round.number() == 1).unwrap();
    let document = crate::session::document::round(&session, r1_round);
    assert!(document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title == "Result") && block.collapsed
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
    assert_eq!(round16.matches("\n- Exit 0 · Completed · ").count(), 2);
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
    assert!(round11.contains("\n- Exit 0 · Completed · "));

    let round13 = body(13);
    assert!(round13.contains("## Poll · Write stdin"));
    assert!(round13.contains("Poll status · Completed"));
    assert!(!round13.contains("Operation "));

    let round2 = body(2);
    assert!(round2.contains("## Question"));
    assert!(round2.contains("- Question · Accepted · accepted true · answered no"));
    assert_eq!(round2.matches("- `Option`:").count(), 2);

    let round31 = body(31);
    assert!(round31.contains("\n- Exit 1 · Failed · "));
    assert!(!round31.contains("Operation "));

    let round7 = body(7);
    assert!(round7.starts_with(
        "- Turn 01 · Round 07 · Response unavailable\n- Duration · Unavailable\n- Tokens · "
    ));
    assert!(round7.contains("Response content unavailable"));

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
    assert!(document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title == "Result") && block.collapsed
    }));
    assert!(!document.blocks.iter().any(|block| {
        matches!(&block.kind, BlockKind::Section(title) if title.starts_with("Operation"))
    }));

    let empty = std::collections::BTreeMap::new();
    let default = crate::session::round_content_with_expansion(&session, round, &empty);
    assert!(
        default.starts_with("- Turn 01 · Round 01 · Response recorded"),
        "{default}"
    );
    assert!(default.contains("- Tokens · 10 input · 4 cached input · 2 output · partial"));
    assert!(default.contains("echo hello"), "{default}");
    assert!(
        default.contains("- Exit 0 · Completed · ≈500 ms · Inferred"),
        "{default}"
    );
    assert!(!default.contains("long-result-row-00"));
    assert!(!default.contains("Native role"));
    assert!(!default.contains("Evidence ·"));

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
    assert!(screen.contains("Result · collapsed"), "{screen}");
    assert!(
        screen.contains("Exit 0 · Completed · ≈500 ms · Inferred"),
        "{screen}"
    );
    assert!(!screen.contains("long-result-row-00"), "{screen}");

    let ordinary = app.detail_copy_markdown(detail).unwrap();
    assert_eq!(ordinary, default);
    assert!(!ordinary.contains("long-result-row-00"));
    assert!(!ordinary.contains("Session · "));

    let (_, key) = app
        .hits
        .detail_section_buttons
        .iter()
        .find(|(pane, _, key)| *pane == detail && key.contains("Result"))
        .map(|(_, _, key)| (detail, key.clone()))
        .expect("Result disclosure");
    app.toggle_detail_section(detail, &key);
    frame(&mut app, &mut terminal);
    let expanded_screen = body_text(&app, &terminal, detail);
    assert!(
        expanded_screen.contains("long-result-row-00"),
        "{expanded_screen}"
    );
    let expanded = app.detail_copy_markdown(detail).unwrap();
    assert!(expanded.contains("long-result-row-00"), "{expanded}");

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

    let short_session = compact_result_session("ok");
    let short_round = short_session.access().rounds().next().unwrap();
    let short = crate::session::round_content_with_expansion(&short_session, short_round, &empty);
    assert!(short.contains("## Result"), "{short}");
    assert!(short.contains("ok"), "{short}");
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

    // Round 7 remains a genuine usage-only inference with unavailable content.
    let round7 = &rounds[6];
    let tokens7 = round7.usage().unwrap();
    assert_eq!(
        (tokens7.input, tokens7.cached_input, tokens7.output),
        (Some(30687), Some(30464), Some(1))
    );
    assert!(!round7.has_outputs());
    assert_eq!(round7.inputs().count(), 0);
    assert_eq!(round7.outputs().count(), 0);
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
        "- Turn 01 · Round 07 · Response unavailable\n- Duration · Unavailable\n- Tokens · 30687 input · 30464 cached input · 1 output\n- Response content unavailable\n"
    ), "{round7_body}");
    assert!(!round7_body.contains("## Steering"), "{round7_body}");
    assert!(!round7_body.contains("## Result"), "{round7_body}");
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

    // Steering belongs to Round 8; the sleep result is retained context, not
    // a fresh Round 8 input.
    let turns: Vec<_> = access.turns().collect();
    let steer8 = turns[0].steering().next().expect("first steering");
    assert_eq!(steer8.round_id(), Some(rounds[7].id()));
    let steer39 = turns[3].steering().next().expect("second steering");
    assert_eq!(steer39.round_id(), Some(rounds[38].id()));
    let document8 = crate::session::document::round(&session, &rounds[7]);
    let previous8 = document8
        .blocks
        .iter()
        .enumerate()
        .find_map(|(index, block)| match &block.kind {
            BlockKind::Section(title) if title.starts_with("Previous Context") => {
                Some((index, block.collapsed, block.section_key.clone()))
            }
            _ => None,
        })
        .expect("Round 8 retained context");
    assert!(previous8.1);
    let sleep_pos = document8
        .blocks
        .iter()
        .position(|block| match &block.kind {
            BlockKind::Section(text) | BlockKind::Metrics(text) | BlockKind::Text(text) => {
                text.contains("Sleep completed.")
            }
            BlockKind::Field { key, value, .. } => {
                key.contains("Sleep completed.") || value.contains("Sleep completed.")
            }
            BlockKind::Message { parts, .. } => {
                parts.iter().any(|part| part.contains("Sleep completed."))
            }
            BlockKind::Command { script, .. } => script.contains("Sleep completed."),
            BlockKind::Code { text, .. } => text.contains("Sleep completed."),
            BlockKind::Diff(text) => text.contains("Sleep completed."),
        })
        .expect("sleep result retained in Round 8");
    assert!(sleep_pos > previous8.0);
    let round8_body = body(8);
    assert!(!round8_body.contains("Sleep completed."), "{round8_body}");
    assert!(!round8_body.contains("## Result"), "{round8_body}");
    assert!(round8_body.contains("## Steering"), "{round8_body}");
    let mut expansion = std::collections::BTreeMap::new();
    expansion.insert(previous8.2, true);
    let expanded8 = crate::session::round_content_with_expansion(&session, rounds[7], &expansion);
    assert!(expanded8.contains("Sleep completed."), "{expanded8}");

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
    assert_eq!(context7, round7_body);

    // One brick per round, with no separate steering brick.
    let round_ids: Vec<String> = rounds.iter().map(|round| round.id().to_owned()).collect();
    let app = App::from_session(session);
    assert_eq!(app.wall_ids().len(), 45);
    assert_eq!(app.wall_ids(), round_ids.as_slice());
}
