use super::test_support::*;
use super::workspace::Lifecycle;
use super::*;
use crate::detail_settings::{DetailSettings, SectionKind, SectionState};
use crate::session::document::{self, BlockKind, Document};
use crate::session::{Ingestor, Session, TurnState};
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

fn codex_rows(rows: &[serde_json::Value]) -> Session {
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

fn event(ms: u64, payload: serde_json::Value) -> serde_json::Value {
    json!({"timestamp": stamp(ms), "type": "event_msg", "payload": payload})
}

fn item(ms: u64, seq: u64, sampled: Option<u64>, payload: serde_json::Value) -> serde_json::Value {
    let mut metadata = json!({"history_sequence": seq});
    if let Some(sampled) = sampled {
        metadata["sampled_through_sequence"] = json!(sampled);
    }
    json!({"timestamp": stamp(ms), "type": "response_item", "metadata": metadata, "payload": payload})
}

fn user(ms: u64, seq: u64, text: &str) -> serde_json::Value {
    item(
        ms,
        seq,
        None,
        json!({"type": "message", "role": "user", "content": text}),
    )
}

fn assistant(
    ms: u64,
    seq: u64,
    sampled: u64,
    response: &str,
    phase: &str,
    text: &str,
) -> serde_json::Value {
    item(
        ms,
        seq,
        Some(sampled),
        json!({
            "type": "message", "role": "assistant", "phase": phase,
            "response_id": response, "content": text
        }),
    )
}

fn usage(ms: u64, response: &str, input: u64, cached: u64, output: u64) -> serde_json::Value {
    json!({
        "timestamp": stamp(ms),
        "type": "token_usage_record",
        "payload": {
            "response_id": response,
            "usage": {
                "input_tokens": input,
                "cached_input_tokens": cached,
                "cache_write_input_tokens": 0,
                "output_tokens": output,
                "reasoning_output_tokens": 0,
                "total_tokens": input + output
            }
        }
    })
}

fn multi_turn_rows() -> Vec<serde_json::Value> {
    vec![
        event(0, json!({"type": "task_started", "turn_id": "turn-a"})),
        user(0, 1, "first request"),
        item(
            100,
            2,
            Some(1),
            json!({
                "type": "message", "role": "assistant", "phase": "commentary",
                "response_id": "r1", "content": "working"
            }),
        ),
        item(
            200,
            3,
            Some(2),
            json!({
                "type": "function_call", "response_id": "r1",
                "call_id": "call-1", "name": "exec", "arguments": "{\"cmd\":\"echo child\"}"
            }),
        ),
        item(
            250,
            4,
            None,
            json!({
                "type": "function_call_output", "call_id": "call-1",
                "output": "UNIQUE_CHILD_EXEC_ONLY"
            }),
        ),
        user(300, 5, "steer without new turn"),
        assistant(500, 6, 5, "r2", "final_answer", "first final answer"),
        usage(600, "r2", 10, 2, 3),
        event(
            2000,
            json!({"type": "task_complete", "turn_id": "turn-a", "duration_ms": 1500}),
        ),
        event(3000, json!({"type": "task_started", "turn_id": "turn-b"})),
        user(3000, 7, "active request"),
    ]
}

fn three_turns_rows() -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for turn in 0..3u64 {
        let seq = turn * 3 + 1;
        let base = turn * 5000;
        let id = format!("turn-{turn}");
        rows.push(event(base, json!({"type": "task_started", "turn_id": id})));
        rows.push(user(base, seq, &format!("request {turn}")));
        rows.push(assistant(
            base + 100,
            seq + 1,
            seq,
            &format!("r{turn}"),
            "final_answer",
            &format!("answer {turn}"),
        ));
        rows.push(usage(base + 150, &format!("r{turn}"), 10 + turn, 0, 2));
        rows.push(event(
            base + 500,
            json!({"type": "task_complete", "turn_id": id}),
        ));
    }
    rows
}

fn document_text(document: &Document) -> String {
    document
        .blocks
        .iter()
        .filter_map(|block| document::block_text(&block.kind))
        .collect::<Vec<_>>()
        .join("\n")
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

#[test]
fn turn_wall_and_detail_present_turns_requests_steering_children_and_final_answers() {
    let session = codex_rows(&multi_turn_rows());
    let turns: Vec<_> = session.access().turns().collect();
    assert_eq!(turns.len(), 2, "steering must not create a new turn");
    let first = turns[0];
    let second = turns[1];
    assert_eq!(first.id(), "turn-a");
    assert_eq!(first.state(), TurnState::Completed);
    assert_eq!(
        first.initial_request().unwrap().content().unwrap(),
        &json!("first request")
    );
    let steering: Vec<_> = first.steering().collect();
    assert_eq!(steering.len(), 1);
    assert_eq!(
        steering[0].content().unwrap(),
        &json!("steer without new turn")
    );
    assert!(first.round_count() >= 2, "multiple rounds within one turn");
    assert!(first.execution_count() >= 1);
    assert_eq!(second.id(), "turn-b");
    assert_eq!(second.state(), TurnState::Open);
    assert_eq!(
        second.initial_request().unwrap().content().unwrap(),
        &json!("active request")
    );
    assert_eq!(second.steering().count(), 0);

    let empty = std::collections::BTreeMap::new();
    let first_copy = crate::session::turn_content_with_settings(
        &session,
        first,
        &DetailSettings::default(),
        &empty,
    );
    assert!(first_copy.contains("Turn 01 · turn-a"), "{first_copy}");
    assert!(first_copy.contains("Completed"), "{first_copy}");
    assert!(first_copy.contains("Started 2026-01-01"), "{first_copy}");
    assert!(
        first_copy.contains("Duration 1.500 s · Recorded") || first_copy.contains("1.500 s"),
        "{first_copy}"
    );
    assert!(
        first_copy.contains("13 total") || first_copy.contains("10 input"),
        "{first_copy}"
    );
    assert!(
        first_copy.contains(&format!("Rounds {}", first.round_count())),
        "{first_copy}"
    );
    assert!(
        first_copy.contains(&format!("Executions {}", first.execution_count())),
        "{first_copy}"
    );
    assert!(first_copy.contains("first request"), "{first_copy}");
    assert!(
        first_copy.contains("steer without new turn"),
        "{first_copy}"
    );
    assert!(first_copy.contains("Child rounds"), "{first_copy}");
    for round in first.rounds() {
        assert!(
            first_copy.contains(round.id()),
            "missing child round {}",
            round.id()
        );
    }
    assert!(first_copy.contains("first final answer"), "{first_copy}");
    assert!(
        !first_copy.contains("UNIQUE_CHILD_EXEC_ONLY"),
        "Turn Detail must not concatenate child documents: {first_copy}"
    );
    let first_doc = document::turn(&session, &first);
    assert!(!document_text(&first_doc).contains("UNIQUE_CHILD_EXEC_ONLY"));
    let complete = session.access().markdown_turn("turn-a").unwrap();
    assert!(complete.contains("Evidence"), "{complete}");
    assert!(complete.contains("first final answer"), "{complete}");
    assert!(!complete.contains("UNIQUE_CHILD_EXEC_ONLY"), "{complete}");

    let second_copy = crate::session::turn_content_with_settings(
        &session,
        second,
        &DetailSettings::default(),
        &empty,
    );
    assert!(second_copy.contains("Turn 02 · turn-b"), "{second_copy}");
    assert!(second_copy.contains("Open"), "{second_copy}");
    assert!(second_copy.contains("active request"), "{second_copy}");
    assert!(
        second_copy.contains("Tokens") && second_copy.contains("Unavailable"),
        "{second_copy}"
    );
    assert!(
        second_copy.contains("Duration") && second_copy.contains("Unavailable"),
        "{second_copy}"
    );
    assert!(
        second_copy.contains("Final answer · unavailable"),
        "{second_copy}"
    );
    assert!(
        second_copy.contains("No final answer recorded"),
        "{second_copy}"
    );
    assert!(!second_copy.contains("invented"), "{second_copy}");

    let mut app = App::from_session(session.clone());
    let detail = split_detail(&mut app);
    let view = app.view_id(0, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Turn);
    let mut terminal = Terminal::new(TestBackend::new(170, 64)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).mode, WallMode::Turn);
    assert_eq!(app.win.views.get(view).slots, 2);
    assert_eq!(app.win.views.get(view).flow.count, 2);
    assert_eq!(
        app.slot_id_in(view, WallMode::Turn, 0).id,
        DetailId::Turn("turn-a".into())
    );
    assert_eq!(
        app.slot_id_in(view, WallMode::Turn, 1).id,
        DetailId::Turn("turn-b".into())
    );
    let (_, tile0) = tile(&app, 0, 0);
    let selection = app.session_colors.execution_selection();
    let buffer = terminal.backend().buffer();
    assert!(
        (tile0.y..tile0.bottom())
            .any(|y| { (tile0.x..tile0.right()).any(|x| buffer[(x, y)].bg == selection) }),
        "selected Turn brick must be green"
    );

    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Turn 01 · turn-a"), "{screen}");
    assert!(screen.contains("Completed"), "{screen}");
    assert!(screen.contains("first request"), "{screen}");
    assert!(screen.contains("steer without new turn"), "{screen}");
    assert!(screen.contains("Child rounds"), "{screen}");
    assert!(screen.contains("first final answer"), "{screen}");
    assert!(!screen.contains("UNIQUE_CHILD_EXEC_ONLY"), "{screen}");
    assert!(!app.hits.detail_surfaces.is_empty());
    assert!(app
        .detail_document_key(detail, false, 80, app.detail_id(detail),)
        .is_some());
    assert_eq!(app.detail_copy_markdown(detail).unwrap(), first_copy);

    app.win.views.get_mut(view).sel = Some(1);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Turn 02 · turn-b"), "{screen}");
    assert!(screen.contains("Open"), "{screen}");
    assert!(screen.contains("Final answer · unavailable"), "{screen}");
    assert!(screen.contains("active request"), "{screen}");
    assert!(!screen.contains("first final answer"), "{screen}");

    // Detail settings and disclosure still apply to the new document.
    let mut settings = DetailSettings::default();
    settings.set_section(SectionKind::Steering, SectionState::Hide);
    let first_hidden =
        crate::session::turn_content_with_settings(&session, first, &settings, &empty);
    assert!(
        !first_hidden.contains("steer without new turn"),
        "{first_hidden}"
    );
    assert!(first_hidden.contains("first request"), "{first_hidden}");

    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata = body_text(&app, &terminal, detail);
    assert!(metadata.contains("Metadata"), "{metadata}");
    assert!(metadata.contains("turn-b"), "{metadata}");
    assert!(metadata.contains("Request 1"), "{metadata}");
    assert!(!metadata.contains("invented"), "{metadata}");
    let metadata_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(metadata_copy.contains("Evidence"), "{metadata_copy}");
    assert!(metadata_copy.contains("turn-b"), "{metadata_copy}");
}

#[test]
fn turn_modes_keep_independent_selection_pin_follow_and_multiple_views() {
    let session = codex_rows(&three_turns_rows());
    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(160, 44)).unwrap();
    frame(&mut app, &mut terminal);
    app.switch_wall_mode_in(view, WallMode::Turn);
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).slots, 3);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("turn-0".into()))
    );

    app.toggle_detail_pin(detail);
    app.win.views.get_mut(view).sel = Some(2);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("turn-0".into())),
        "a pinned Turn follows nothing"
    );
    assert!(body_text(&app, &terminal, detail).contains("request 0"));

    // Pinning survives switching away from Turn and still resolves its Turn.
    app.switch_wall_mode_in(view, WallMode::Context);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).mode, WallMode::Context);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("turn-0".into()))
    );
    app.switch_wall_mode_in(view, WallMode::Turn);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).sel, Some(2));
    app.toggle_detail_pin(detail);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("turn-2".into()))
    );

    // Live follows the newest Turn while wall selection remains independent.
    app.toggle_live(detail);
    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("turn-2".into()))
    );
    assert_eq!(app.win.views.get(view).sel, Some(0));
    app.toggle_live(detail);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("turn-0".into()))
    );

    // Two Session views of the same session retain independent Turn states.
    let mut multi = App::from_session(codex_rows(&three_turns_rows()));
    let (left, right) = two_panes(&mut multi, PaneKind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(150, 30)).unwrap();
    frame(&mut multi, &mut terminal);
    let left_view = multi.view_id(left, None).unwrap();
    let right_view = multi.view_id(right, None).unwrap();
    multi.switch_wall_mode_in(left_view, WallMode::Turn);
    multi.switch_wall_mode_in(right_view, WallMode::Turn);
    frame(&mut multi, &mut terminal);
    {
        let left_state = multi.win.views.get_mut(left_view).state_mut(WallMode::Turn);
        left_state.size = Size::Compact;
        left_state.sel = Some(0);
        left_state.follow = false;
        left_state.scroll = 0;
        let right_state = multi
            .win
            .views
            .get_mut(right_view)
            .state_mut(WallMode::Turn);
        right_state.size = Size::Large;
        right_state.sel = Some(2);
        right_state.follow = true;
    }
    frame(&mut multi, &mut terminal);
    assert_eq!(multi.win.views.get(left_view).sel, Some(0));
    assert_eq!(multi.win.views.get(right_view).sel, Some(2));
    assert_eq!(
        multi.win.views.get(left_view).state(WallMode::Turn).size,
        Size::Compact
    );
    assert_eq!(
        multi.win.views.get(right_view).state(WallMode::Turn).size,
        Size::Large
    );
    multi.switch_wall_mode_in(left_view, WallMode::Round);
    frame(&mut multi, &mut terminal);
    assert_eq!(multi.win.views.get(right_view).mode, WallMode::Turn);
    assert_eq!(multi.win.views.get(right_view).sel, Some(2));
    assert_eq!(
        multi.slot_id_in(right_view, WallMode::Turn, 2).id,
        DetailId::Turn("turn-2".into())
    );

    // Round -> Turn mapping selects the owning turn, and Turn -> Round
    // restores the saved round identity inside that turn.
    let mut mapped = App::from_session(codex_rows(&three_turns_rows()));
    let _ = split_detail(&mut mapped);
    let mapped_view = mapped.view_id(0, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut mapped, &mut terminal);
    let round_one_id = mapped
        .snapshot()
        .unwrap()
        .access()
        .rounds()
        .nth(1)
        .expect("second round")
        .id()
        .to_owned();
    let round_one = mapped
        .wall_ids()
        .iter()
        .position(|id| *id == round_one_id)
        .unwrap();
    mapped.win.views.get_mut(mapped_view).sel = Some(round_one);
    let round_target = mapped.slot_id_in(mapped_view, WallMode::Round, round_one);
    mapped.switch_wall_mode_in(mapped_view, WallMode::Turn);
    assert_eq!(mapped.win.views.get(mapped_view).mode, WallMode::Turn);
    assert_eq!(
        mapped
            .slot_id_in(
                mapped_view,
                WallMode::Turn,
                mapped.win.views.get(mapped_view).sel.unwrap()
            )
            .id,
        DetailId::Turn("turn-1".into())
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
}

#[test]
fn turn_wall_handles_zero_turns_compaction_and_codex_gev_inputs() {
    for fixture in ["window.jsonl", "context-window.jsonl"] {
        let session =
            crate::session::import("codex", &Path::new("tests/fixtures").join(fixture)).unwrap();
        assert_eq!(session.access().turns().count(), 0, "{fixture}");
        let mut app = App::from_session(session);
        let detail = split_detail(&mut app);
        let view = app.view_id(0, None).unwrap();
        app.switch_wall_mode_in(view, WallMode::Turn);
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        frame(&mut app, &mut terminal);
        assert_eq!(app.win.views.get(view).slots, 0, "{fixture}");
        assert_eq!(app.win.views.get(view).sel, None, "{fixture}");
        let wall_screen = body_text(&app, &terminal, 0);
        assert!(
            wall_screen.contains("No turns identified"),
            "{fixture}: {wall_screen}"
        );
        let screen = body_text(&app, &terminal, detail);
        assert!(
            !screen.contains("Turn 01"),
            "{fixture}: invented turn in {screen}"
        );
    }

    // Compaction preserves existing turns and stable child round references.
    let session = codex_rows(&[
        event(0, json!({"type": "task_started", "turn_id": "t-compact"})),
        user(0, 1, "compact request"),
        assistant(100, 2, 1, "r1", "commentary", "before compaction"),
        json!({
            "timestamp": stamp(200),
            "type": "compacted",
            "payload": {
                "previous_window_id": "original",
                "window_id": "next",
                "replacement_history": [{"type": "message", "role": "user", "content": "summary"}],
                "replacement_history_metadata": [{"history_sequence": 3}]
            }
        }),
        assistant(300, 4, 3, "r2", "final_answer", "after compaction"),
        usage(350, "r2", 7, 0, 1),
        event(
            500,
            json!({"type": "task_complete", "turn_id": "t-compact"}),
        ),
    ]);
    let turns: Vec<_> = session.access().turns().collect();
    assert_eq!(turns.len(), 1);
    let copy = crate::session::turn_content_with_settings(
        &session,
        turns[0],
        &DetailSettings::default(),
        &std::collections::BTreeMap::new(),
    );
    assert!(copy.contains("compact request"), "{copy}");
    assert!(copy.contains("after compaction"), "{copy}");
    for round in turns[0].rounds() {
        assert!(copy.contains(round.id()), "{copy}");
    }

    // Interrupted, failed and active turns keep their observed states and
    // missing answer/usage boundaries without invented values.
    let states = codex_rows(&[
        event(0, json!({"type": "task_started", "turn_id": "t-i"})),
        user(0, 1, "interrupted request"),
        event(
            100,
            json!({"type": "turn_aborted", "turn_id": "t-i", "reason": "interrupted"}),
        ),
        event(200, json!({"type": "task_started", "turn_id": "t-f"})),
        user(200, 2, "failed request"),
        event(
            300,
            json!({"type": "task_complete", "turn_id": "t-f", "outcome": "failed"}),
        ),
        event(400, json!({"type": "task_started", "turn_id": "t-o"})),
        user(400, 3, "open request"),
    ]);
    let states_turns: Vec<_> = states.access().turns().collect();
    assert_eq!(states_turns[0].state(), TurnState::Interrupted);
    assert_eq!(states_turns[1].state(), TurnState::Failed);
    assert_eq!(states_turns[2].state(), TurnState::Open);
    for (turn, label) in states_turns.iter().zip(["Interrupted", "Failed", "Open"]) {
        let copy = crate::session::turn_content_with_settings(
            &states,
            *turn,
            &DetailSettings::default(),
            &std::collections::BTreeMap::new(),
        );
        assert!(copy.contains(label), "{label}: {copy}");
        assert!(copy.contains("Tokens · Unavailable"), "{copy}");
        assert!(copy.contains("Final answer · unavailable"), "{copy}");
        assert_eq!(
            turn.markdown(),
            states.access().markdown_turn(turn.id()).unwrap()
        );
    }

    // Codex and gev recordings keep their native turn/round/execution counts.
    let codex = crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    assert!(codex.access().turns().count() >= 1);
    let gev_direct =
        crate::session::import("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    let gev_need =
        crate::session::import("gev", Path::new("tests/fixtures/gev/need/events.jsonl")).unwrap();
    for (name, session) in [("direct", gev_direct), ("need", gev_need), ("codex", codex)] {
        let turns: Vec<_> = session.access().turns().collect();
        assert!(!turns.is_empty(), "{name}");
        let turn = turns[0];
        let copy = crate::session::turn_content_with_settings(
            &session,
            turn,
            &DetailSettings::default(),
            &std::collections::BTreeMap::new(),
        );
        assert!(
            copy.contains(&format!("Turn {:02}", turn.number())),
            "{name}: {copy}"
        );
        assert!(copy.contains("Child rounds"), "{name}: {copy}");
        assert!(
            copy.contains(&format!("Rounds {}", turn.round_count())),
            "{name}: {copy}"
        );
        assert!(
            copy.contains(&format!("Executions {}", turn.execution_count())),
            "{name}: {copy}"
        );
        for round in turn.rounds() {
            assert!(
                copy.contains(round.id()),
                "{name}: missing child {}",
                round.id()
            );
        }
    }
}

#[test]
fn turn_wall_receives_live_revisions_and_preserves_turn_identity() {
    let dir = crate::temp::TestDir::new("turn-live");
    let path = dir.join("rollout-turn-live.jsonl");
    let first: String = [
        event(0, json!({"type": "task_started", "turn_id": "live-1"})),
        user(0, 1, "live request one"),
        assistant(100, 2, 1, "r1", "final_answer", "live answer one"),
        usage(150, "r1", 10, 0, 2),
        event(500, json!({"type": "task_complete", "turn_id": "live-1"})),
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
            .is_some_and(|snapshot| snapshot.access().turns().count() == 1)
    });
    let detail = split_detail(&mut app);
    let view = app
        .win
        .views
        .ids()
        .find(|&view| app.win.views.get(view).session == Some(id))
        .unwrap();
    app.switch_wall_mode_in(view, WallMode::Turn);
    app.win.views.get_mut(view).sel = Some(0);
    app.toggle_live(detail);
    let mut terminal = Terminal::new(TestBackend::new(130, 32)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).slots, 1);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("live-1".into()))
    );

    let second: String = [
        event(600, json!({"type": "task_started", "turn_id": "live-2"})),
        user(600, 3, "live request two"),
        assistant(700, 4, 3, "r2", "final_answer", "live answer two"),
        usage(750, "r2", 20, 0, 4),
        event(900, json!({"type": "task_complete", "turn_id": "live-2"})),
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
            .is_some_and(|snapshot| snapshot.access().turns().count() == 2)
    });
    frame(&mut app, &mut terminal);
    let selected = app.win.views.get(view).sel.unwrap();
    assert_eq!(app.win.views.get(view).slots, 2);
    assert_eq!(
        app.slot_id_in(view, WallMode::Turn, selected).id,
        DetailId::Turn("live-1".into()),
        "existing turn identity survives a live revision"
    );
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Turn("live-2".into())),
        "Live Turn Detail follows the newest turn"
    );
    assert_eq!(
        app.ws.get(id).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("live answer two"), "{screen}");
}

#[test]
fn turn_detail_playback_reveals_gate_final_answers_without_future_leaks() {
    let dir = crate::temp::TestDir::new("turn-playback");
    let path = dir.join("rollout-turn-playback.jsonl");
    let rows = [
        event(0, json!({"type": "task_started", "turn_id": "t-reveal"})),
        user(0, 1, "reveal request"),
        assistant(2000, 2, 1, "r1", "final_answer", "FUTURE-ANSWER-1234567890"),
        usage(2200, "r1", 5, 0, 2),
        event(
            2500,
            json!({"type": "task_complete", "turn_id": "t-reveal"}),
        ),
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
    app.switch_wall_mode_in(wall, WallMode::Turn);
    let mut terminal = Terminal::new(TestBackend::new(150, 48)).unwrap();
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
    app.advance_playback(t + Duration::from_millis(1500));
    let before = frame(&mut app);
    assert!(before.contains("Turn 01"), "{before}");
    assert!(before.contains("reveal request"), "{before}");
    assert!(!before.contains("FUTURE"), "future answer leaked: {before}");
    assert!(before.contains("Final answer · unavailable"), "{before}");

    app.advance_playback(t + Duration::from_millis(2100));
    let partial = frame(&mut app);
    assert!(partial.contains("Final Answer"), "{partial}");
    assert!(partial.contains("FUT"), "partial answer missing: {partial}");
    assert!(
        !partial.contains("FUTURE-ANSWER-1234567890"),
        "future answer fully leaked: {partial}"
    );
    app.advance_playback(t + Duration::from_millis(4000));
    let full = frame(&mut app);
    assert!(full.contains("FUTURE-ANSWER-1234567890"), "{full}");
    app.seek(Duration::from_millis(1500));
    let earlier = frame(&mut app);
    assert!(
        !earlier.contains("FUTURE"),
        "backward seek leaked: {earlier}"
    );
    assert!(earlier.contains("Final answer · unavailable"), "{earlier}");
    let _ = detail;
}

#[test]
fn large_turn_materializes_only_bounded_references() {
    let mut rows = vec![
        event(0, json!({"type": "task_started", "turn_id": "t-large"})),
        user(0, 1, "large request"),
    ];
    let rounds = 184u64;
    for round in 0..rounds {
        let seq = 2 + round * 2;
        let ms = 100 + round * 10;
        rows.push(assistant(
            ms,
            seq,
            seq - 1,
            &format!("r{round}"),
            "commentary",
            &format!("child-round-body-{round:03}"),
        ));
        rows.push(usage(ms + 1, &format!("r{round}"), round + 1, 0, 1));
    }
    let last_ms = 100 + rounds * 10 + 100;
    let last_seq = 2 + rounds * 2;
    rows.push(assistant(
        last_ms,
        last_seq,
        last_seq - 1,
        "r-final",
        "final_answer",
        "large final answer",
    ));
    rows.push(usage(last_ms + 1, "r-final", 1000, 0, 10));
    rows.push(event(
        last_ms + 100,
        json!({"type": "task_complete", "turn_id": "t-large"}),
    ));
    let session = codex_rows(&rows);
    let turn = session.access().turn("t-large").unwrap();
    assert_eq!(turn.round_count(), 185);
    assert_eq!(turn.rounds().count(), 185);
    let document = document::turn(&session, &turn);
    let text = document_text(&document);
    assert!(text.contains("Turn 01 · t-large"), "{text}");
    assert!(text.contains("large final answer"), "{text}");
    assert!(text.contains("Child rounds"), "{text}");
    assert_eq!(
        document
            .blocks
            .iter()
            .filter(|block| matches!(&block.kind, BlockKind::Metrics(line) if line.starts_with("Round ")))
            .count(),
        185
    );
    assert!(!text.contains("child-round-body-000"));
    assert!(!text.contains("child-round-body-183"));
    let copy = crate::session::turn_content_with_settings(
        &session,
        turn,
        &DetailSettings::default(),
        &std::collections::BTreeMap::new(),
    );
    for round in turn.rounds() {
        assert!(copy.contains(round.id()));
    }
    assert!(!copy.contains("child-round-body-000"));
    // Metadata expansion also stays bounded to turn-level facts and references.
    let metadata = crate::execution::turn_metadata(&session, turn);
    let metadata = metadata
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(metadata.contains("Metadata"), "{metadata}");
    assert!(metadata.contains("t-large"), "{metadata}");
    assert!(!metadata.contains("child-round-body-000"));
}
