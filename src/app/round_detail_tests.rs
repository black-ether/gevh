use super::test_support::*;
use super::*;
use crate::session::document::BlockKind;
use crate::session::semantic::Status;
use crate::session::{ApprovalState, OperationKind, QuestionState};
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
