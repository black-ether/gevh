use super::test_support::*;
use super::*;
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};

fn greeting_session() -> crate::session::Session {
    crate::session::import(
        "codex",
        std::path::Path::new("tests/fixtures/greeting-codex.jsonl"),
    )
    .unwrap()
}

fn greeting_prefix() -> crate::session::Session {
    let path = std::path::Path::new("tests/fixtures/greeting-codex.jsonl");
    let bytes = std::fs::read(path).unwrap();
    let mut reader = crate::session::Ingestor::new("codex", path).unwrap();
    let lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
    for line in &lines[..9] {
        reader.push(line);
    }
    reader.finish()
}

fn sectioned_session() -> crate::session::Session {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let long_result = (0..20)
        .map(|n| format!("tool row {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let long_thinking = (0..20)
        .map(|n| format!("thinking row {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"first question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"answer one"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r1","turn_id":"t1","usage":{"input_tokens":4,"output_tokens":2}}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"second question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"function_call","response_id":"r2","call_id":"call","name":"exec","arguments":"{\"cmd\":\"echo long\"}"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r2","turn_id":"t1","usage":{"input_tokens":8,"output_tokens":3}}}),
        json!({"type":"response_item","metadata":{"history_sequence":5},"payload":{"type":"function_call_output","call_id":"call","output":long_result}}),
        json!({"type":"response_item","metadata":{"history_sequence":6},"payload":{"type":"message","role":"user","content":"steer section"}}),
        json!({"type":"response_item","metadata":{"history_sequence":7,"sampled_through_sequence":6},"payload":{"type":"reasoning","response_id":"r3","summary":[{"type":"summary_text","text":long_thinking}]}}),
        json!({"type":"response_item","metadata":{"history_sequence":8,"sampled_through_sequence":6},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r3","content":"answer two"}}),
        json!({"type":"token_usage_record","payload":{"response_id":"r3","turn_id":"t1","usage":{"input_tokens":9,"output_tokens":4}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    reader.finish()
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

#[test]
fn final_answer_inference_uses_letter_a_while_other_rounds_keep_the_model_dot() {
    let mut app = App::from_session(greeting_session());
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let rect = app.hits.blocks[0].1;
    let x = rect.x + (rect.width - 1) / 2;
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(x, rect.y)].symbol(), "A");

    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    let mut terminal = Terminal::new(TestBackend::new(160, 32)).unwrap();
    frame(&mut app, &mut terminal);
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| {
            app.snapshot()
                .and_then(|s| s.semantic_activity(id))
                .is_some_and(|view| {
                    matches!(
                        view.content,
                        crate::session::semantic::Content::Model(ref model)
                            if !model
                                .outputs
                                .iter()
                                .any(|message| message.role == crate::session::semantic::Role::FinalAnswer)
                    )
                })
        })
        .expect("a non-answer inference round");
    let rect = block_for(&app, app.win.layout.focus(), slot);
    let x = rect.x + (rect.width - 1) / 2;
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(x, rect.y)].symbol(), "●");
}

#[test]
fn routine_harness_inputs_stay_out_of_default_detail_and_remain_in_metadata_copy() {
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(180, 44)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Instructions"), "{screen}");
    assert!(!screen.contains("Base greeting rules"), "{screen}");
    assert!(!screen.contains("Follow fixture rules"), "{screen}");
    assert!(screen.contains("User"), "{screen}");
    assert!(screen.contains("Final Answer"), "{screen}");
    assert!(!screen.contains("Activity ID"), "{screen}");
    assert!(!screen.contains("Raw record"), "{screen}");

    let copy = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Copy control")
        .1;
    click(&mut app, copy);
    let ordinary = app.take_markdown_copy().unwrap();
    assert!(ordinary.contains("hi"));
    assert!(ordinary.contains("Hello! What would you like to work on?"));
    assert!(!ordinary.contains("Base greeting rules"));
    assert!(!ordinary.contains("Follow fixture rules"));
    assert!(!ordinary.contains("Activity ID"));
    assert!(!ordinary.contains("\"role\""));
    assert!(!ordinary.contains("Raw record"));

    app.prepare_detail(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let copy = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Copy control")
        .1;
    click(&mut app, copy);
    let expanded = app.take_markdown_copy().unwrap();
    assert!(expanded.contains("Base greeting rules"));
    assert!(expanded.contains("Follow fixture rules"));
    assert!(expanded.contains("- Activity ID:"));
    assert!(expanded.contains("Round 01"));
    assert!(!expanded.contains("\"role\""));
}

#[test]
fn live_absorption_keeps_selection_coherent_and_a_pin_on_its_original_resource() {
    let prefix = greeting_prefix();
    assert_eq!(prefix.activities.len(), 6);
    let mut app = App::from_session(prefix);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 26)).unwrap();
    frame(&mut app, &mut terminal);
    let wall = app.view_id(0, None).unwrap();
    let initial_rounds = app.wall_ids().len();
    assert!(initial_rounds <= 1);

    let full = greeting_session();
    let model = full
        .execution()
        .find(|activity| activity.round.is_some())
        .unwrap()
        .id
        .clone();
    *app.installed_snapshot_mut().unwrap() = full;
    app.sync_wall();
    frame(&mut app, &mut terminal);
    assert_eq!(app.wall_ids().len(), 1);
    let view = app.win.views.get(wall);
    assert_eq!(view.sel, Some(0));
    assert_eq!(app.slot_id(wall, 0).id, DetailId::Imported(model.clone()));
    let projection = app.ws.default_session().projection();
    assert_eq!(projection.brick_slot(&model), Some(0));

    // Pinning the round keeps its identity through reflow and Detail Copy is
    // the round semantic document.
    let pin = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Pin control")
        .1;
    click(&mut app, pin);
    let pinned = app.detail_id(detail).unwrap();
    assert_eq!(pinned.id, DetailId::Imported(model));
    let pinned_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(pinned_copy.contains("Hello! What would you like to work on?"));
    assert!(pinned_copy.contains("hi"));
    assert!(pinned_copy.contains("Final Answer"));
    assert!(!pinned_copy.contains("Base greeting rules"));
    assert!(!pinned_copy.contains("Raw record"));
    app.toggle_detail_pin(detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_id(detail), Some(pinned));
}

#[test]
fn per_activity_access_and_full_export_are_unchanged_by_grouping() {
    let session = greeting_session();
    let access = session.access();
    let before = access.markdown_execution();
    assert!(before.contains("Base greeting rules"));
    assert!(before.contains("hi"));
    assert!(before.contains("Hello! What would you like to work on?"));
    let ids: Vec<_> = session.activities.iter().map(|a| a.id.clone()).collect();
    let mut app = App::from_session(session);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.wall_ids().len(), 1);
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.access().markdown_execution(), before);
    for id in ids {
        assert!(snapshot.access().markdown_activity(&id).is_some());
        assert!(snapshot.access().markdown_activity_content(&id).is_some());
    }
}

#[test]
fn forward_and_backward_playback_seeking_rebuilds_the_same_projection() {
    let mut app = recording("codex.jsonl");
    let full = app.wall_ids().to_vec();
    assert_eq!(full.len(), 42);
    app.seek(Duration::from_secs(18));
    let mid = app.wall_ids().to_vec();
    assert!(mid.len() < full.len());
    app.seek(Duration::ZERO);
    assert!(app.wall_ids().is_empty());
    app.seek(Duration::from_secs(18));
    assert_eq!(app.wall_ids(), mid);
    app.seek(Duration::MAX);
    assert_eq!(app.wall_ids(), full);
    assert_eq!(app.context().rows.len(), 42);
}

fn section_header(app: &App, pane: crate::bsp::PaneId, title: &str) -> Rect {
    app.hits
        .detail_section_buttons
        .iter()
        .find(|(owner, _, key)| {
            *owner == pane
                && key
                    .split('\u{1f}')
                    .next()
                    .is_some_and(|section| section == title || section.starts_with(title))
        })
        .map(|(_, rect, _)| *rect)
        .unwrap_or_else(|| panic!("Detail pane {pane} drew no {title:?} section header"))
}

fn click_section(app: &mut App, pane: crate::bsp::PaneId, title: &str) {
    let rect = section_header(app, pane, title);
    click(app, rect);
}

fn detail_copy(app: &mut App, pane: crate::bsp::PaneId) -> String {
    let copy = app
        .hits
        .detail_copy_buttons
        .iter()
        .find(|(owner, _)| *owner == pane)
        .expect("Detail Copy control")
        .1;
    click(app, copy);
    app.take_markdown_copy().expect("copied Markdown")
}

#[test]
fn grouped_detail_section_headers_toggle_independently_and_copy_expanded_content() {
    let mut app = App::from_session(sectioned_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(2);
    let mut terminal = Terminal::new(TestBackend::new(200, 100)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▸ Result"), "{screen}");
    assert!(screen.contains("▸ \u{f475} Thinking"), "{screen}");
    assert!(screen.contains("Steering"), "{screen}");
    assert!(!screen.contains("tool row 0"), "{screen}");
    assert!(!screen.contains("thinking row 0"), "{screen}");
    assert!(screen.contains("steer section"), "{screen}");

    // Expand only the result input; the thinking output stays collapsed.
    click_section(&mut app, detail, "Result");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("tool row 0"), "{screen}");
    assert!(!screen.contains("▸ Result"), "{screen}");
    assert!(screen.contains("▾ Result"), "{screen}");
    assert!(screen.contains("▸ \u{f475} Thinking"), "{screen}");
    assert!(!screen.contains("thinking row 0"), "{screen}");

    // A second section expands independently.
    click_section(&mut app, detail, "Thinking");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("tool row 0"), "{screen}");
    assert!(screen.contains("thinking row 0"), "{screen}");
    assert!(!screen.contains("▸ \u{f475} Thinking"), "{screen}");
    assert!(screen.contains("▾ \u{f475} Thinking"), "{screen}");

    // Collapsing the first section leaves the second expanded.
    click_section(&mut app, detail, "Result");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("tool row 0"), "{screen}");
    assert!(screen.contains("thinking row 0"), "{screen}");
    assert!(screen.contains("▸ Result"), "{screen}");

    // A default-expanded section collapses and restores independently as well.
    click_section(&mut app, detail, "Steering");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("steer section"), "{screen}");
    assert!(screen.contains("answer two"), "{screen}");
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("thinking row 0"), "{markdown}");
    assert!(markdown.contains("answer two"), "{markdown}");
    assert!(!markdown.contains("tool row 0"), "{markdown}");
    assert!(!markdown.contains("## Steering"), "{markdown}");
    click_section(&mut app, detail, "Steering");
    frame(&mut app, &mut terminal);

    // Expanded content stays in Copy even when the viewport is far away.
    app.set_detail_scroll(detail, 900);
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("thinking row 0"), "{markdown}");
    assert!(markdown.contains("## Steering"), "{markdown}");
    assert!(markdown.contains("steer section"), "{markdown}");
    assert!(!markdown.contains("tool row 0"), "{markdown}");
    assert!(!markdown.contains("Activity ID"));

    // Metadata visibility is independent and preserves section state.
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    assert!(metadata.contains("tool row 0"), "{metadata}");
    assert!(metadata.contains("thinking row 0"), "{metadata}");
    assert!(metadata.contains("- Activity ID:"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("thinking row 0"), "{markdown}");
    assert!(markdown.contains("steer section"), "{markdown}");
    assert!(!markdown.contains("tool row 0"), "{markdown}");
}

#[test]
fn grouped_detail_sections_are_keyboard_accessible_and_per_view() {
    let mut app = App::from_session(sectioned_session());
    let wall = app.win.layout.focus();
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(2);
    let (left, right) = two_panes(&mut app, PaneKind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(200, 100)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(left);

    // Tab focuses the first disclosure header, Space toggles it.
    key(&mut app, KeyCode::Tab);
    let first = app
        .detail_view(left)
        .unwrap()
        .viewport
        .focused_section()
        .map(str::to_owned)
        .expect("a focused section");
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_view(left)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&first),
        Some(&true)
    );
    assert!(!body_text(&app, &terminal, right).contains(&first));

    // Shift+Tab/BackTab moves backward, and Right/Left expand/collapse directly.
    app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT), 2);
    let focused = app
        .detail_view(left)
        .unwrap()
        .viewport
        .focused_section()
        .map(str::to_owned)
        .expect("a focused section");
    let was_expanded = app
        .detail_view(left)
        .unwrap()
        .viewport
        .section_expansion()
        .get(&focused)
        .copied()
        .unwrap_or(false);
    key(&mut app, KeyCode::Left);
    frame(&mut app, &mut terminal);
    let after_left = app
        .detail_view(left)
        .unwrap()
        .viewport
        .section_expansion()
        .get(&focused)
        .copied()
        .unwrap_or(false);
    assert!(!after_left || was_expanded == after_left);
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    let title = focused.split('\u{1f}').next().unwrap();
    assert!(
        !body_text(&app, &terminal, left).contains(&format!("▸ {title}")),
        "{}",
        body_text(&app, &terminal, left)
    );

    // Enter still toggles Metadata, and returning restores the same expansion.
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("Activity ID"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(
        !body_text(&app, &terminal, left).contains(&format!("▸ {title}")),
        "{}",
        body_text(&app, &terminal, left)
    );

    // Each Detail view keeps its own expansion state.
    app.win.layout.set_focus(right);
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, right).contains(&first));
    key(&mut app, KeyCode::Tab);
    let right_first = app
        .detail_view(right)
        .unwrap()
        .viewport
        .focused_section()
        .map(str::to_owned)
        .expect("a focused section");
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_view(right)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&right_first),
        Some(&true)
    );
    assert_eq!(
        app.detail_view(left)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&first),
        Some(&true)
    );

    // Pinning does not disturb the Detail's independent section state.
    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::Char('p'));
    frame(&mut app, &mut terminal);
    assert!(app.detail_view(right).unwrap().pinned.is_some());
    assert_eq!(
        app.detail_view(right)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&right_first),
        Some(&true)
    );
}

#[test]
fn wrapped_and_scrolled_grouped_detail_section_headers_are_hittable() {
    let mut app = App::from_session(sectioned_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(2);
    let mut terminal = Terminal::new(TestBackend::new(92, 20)).unwrap();
    let mut found = None;
    for scroll in 0..80u16 {
        app.set_detail_scroll(detail, scroll);
        frame(&mut app, &mut terminal);
        if let Some((rect, key)) = app
            .hits
            .detail_section_buttons
            .iter()
            .find(|(pane, _, key)| *pane == detail && key.starts_with("Result\u{1f}"))
            .map(|(_, rect, key)| (*rect, key.clone()))
        {
            found = Some((rect, key));
            break;
        }
    }
    let (rect, key) = found.expect("Result header is visible after scrolling");
    assert!(rect.height >= 1);
    // Clicking the header's last rendered row still toggles that section.
    click(
        &mut app,
        Rect::new(rect.x, rect.bottom() - 1, rect.width, 1),
    );
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_view(detail)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&key),
        Some(&true)
    );
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert!(copy.contains("tool row 0"), "{copy}");
}

#[test]
fn grouped_detail_header_mouse_click_uses_rendered_rows() {
    let mut app = App::from_session(sectioned_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(2);
    let mut terminal = Terminal::new(TestBackend::new(140, 50)).unwrap();
    frame(&mut app, &mut terminal);
    let pane_rect = app
        .hits
        .pane_rects
        .iter()
        .find(|(pane, _)| *pane == detail)
        .map(|(_, rect)| *rect)
        .unwrap();
    let screen = body_text(&app, &terminal, detail);
    let before_collapsed = screen.matches("▸ Result").count();
    assert_eq!(before_collapsed, 1);
    let rows: Vec<&str> = screen.lines().collect();
    let row = rows
        .iter()
        .position(|line| line.contains("▸ Result"))
        .expect("result header row");
    let (rect, key) = app
        .hits
        .detail_section_buttons
        .iter()
        .filter(|(pane, rect, _)| *pane == detail && rect.y == pane_rect.y + row as u16)
        .map(|(_, rect, key)| (*rect, key.clone()))
        .next()
        .expect("rendered header has a hit rectangle");
    assert!(key.starts_with("Result"));
    assert!(rect.height >= 1);
    click(&mut app, Rect::new(rect.x + 1, rect.bottom() - 1, 1, 1));
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_view(detail)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&key),
        Some(&true)
    );
    assert_eq!(
        body_text(&app, &terminal, detail)
            .matches("▸ Result")
            .count(),
        before_collapsed - 1
    );
}

#[test]
fn grouped_detail_keyboard_expands_execution_brick_and_context_dot() {
    // A collapsed Result section in a round document supports disclosure keys.
    let mut app = App::from_session(sectioned_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(2);
    let mut terminal = Terminal::new(TestBackend::new(160, 80)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Tab);
    let focused = app
        .detail_view(detail)
        .unwrap()
        .viewport
        .focused_section()
        .map(str::to_owned)
        .expect("a focused section");
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_view(detail)
            .unwrap()
            .viewport
            .section_expansion()
            .get(&focused),
        Some(&true)
    );

    // Context inference dot for the same round also supports disclosure keys.
    let mut app = App::from_session(greeting_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    frame(&mut app, &mut terminal);
    let mode = mode_button(&app, wall);
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    let dot = app.context().rows[0].dot;
    let dot_rect = block_for(&app, wall, dot);
    click(&mut app, dot_rect);
    frame(&mut app, &mut terminal);
    assert!(app.detail_in_context());
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(
        body_text(&app, &terminal, detail).contains("Base greeting rules"),
        "{}",
        body_text(&app, &terminal, detail)
    );
}

#[test]
fn keyboard_section_focus_scrolls_into_view_when_detail_is_short() {
    let mut app = App::from_session(sectioned_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(2);
    let mut terminal = Terminal::new(TestBackend::new(120, 14)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Tab);
    let focused = app
        .detail_view(detail)
        .unwrap()
        .viewport
        .focused_section()
        .map(str::to_owned)
        .expect("a focused section");
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    let title = focused.split('\u{1f}').next().unwrap();
    assert!(!screen.contains(&format!("▸ {title}")), "{screen}");
}

fn standalone_tool_session() -> crate::session::Session {
    use crate::session::Ingestor;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let chunk = serde_json::json!({
        "chunk_id": "x",
        "exit_code": 1,
        "output": "first\nsecond",
        "original_token_count": 9,
        "wall_time_seconds": 0.042
    });
    for row in [
        serde_json::json!({
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "x",
                "status": "completed",
                "input": "text(await run())"
            }
        }),
        serde_json::json!({
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "x",
                "output": [
                    {"type": "input_text", "text": "Script completed\nWall time 1.5 seconds\nOutput:\n"},
                    {"type": "input_text", "text": chunk.to_string()}
                ]
            }
        }),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    reader.finish()
}

#[test]
fn standalone_brick_detail_sections_toggle_mouse_keyboard_and_copy() {
    let mut app = App::from_session(standalone_tool_session());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    assert_eq!(app.wall_ids().len(), 1);
    app.win.views.get_mut(view).sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 50)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Execution · exec"), "{screen}");
    assert!(screen.contains("▾ Codex expression"), "{screen}");
    assert!(screen.contains("await run()"), "{screen}");
    assert_eq!(screen.matches("await run()").count(), 1, "{screen}");

    click_section(&mut app, detail, "Codex expression");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▸ Codex expression"), "{screen}");
    let markdown = detail_copy(&mut app, detail);
    assert!(!markdown.contains("await run()"), "{markdown}");
    click_section(&mut app, detail, "Codex expression");
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("await run()"), "{markdown}");

    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    assert!(metadata.contains("- Activity ID:"), "{metadata}");
    assert!(metadata.contains("await run()"), "{metadata}");
}

#[test]
fn codex_expression_header_triangle_folds_long_expression_and_keeps_command_and_metadata() {
    use crate::session::Ingestor;
    use serde_json::json;
    let marker = "LONG_UI_EXPRESSION_MARKER";
    let long = format!(
        "await eval(load('missing'))('{marker}{}');",
        "x".repeat(300)
    );
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({
            "timestamp": "2026-01-01T00:00:02.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "call-ui",
                "status": "completed",
                "input": long
            }
        }),
        json!({
            "timestamp": "2026-01-01T00:00:03.000Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "call-ui",
                "output": [
                    {"type": "input_text", "text": "Script completed\nWall time 0.5 seconds\nOutput:\n"},
                    {"type": "input_text", "text": "UNRESOLVED_UI_PAYLOAD"}
                ]
            }
        }),
        json!({
            "timestamp": "2026-01-01T00:00:04.000Z",
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "started_at_ms": 1767225602050_u64,
                "completed_at_ms": 1767225602250_u64,
                "item": {
                    "id": "native-ui",
                    "type": "CommandExecution",
                    "command": ["pwsh", "-Command", "echo recovered ui"],
                    "cwd": "C:/repo",
                    "source": "unified_exec",
                    "status": "failed",
                    "exit_code": 1,
                    "aggregated_output": "native ui output",
                    "durationMs": 200,
                    "parent_call_id": "call-ui",
                    "process_id": 7001
                }
            }
        }),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 80)).unwrap();
    frame(&mut app, &mut terminal);

    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▸ Codex expression"), "{screen}");
    assert!(screen.contains("▾ Recovered native command"), "{screen}");
    assert!(screen.contains("echo recovered ui"), "{screen}");
    assert!(screen.contains("Process · 7001"), "{screen}");
    assert!(screen.contains("Outcome · Exit 1 · Failed"), "{screen}");
    assert!(!screen.contains(marker), "{screen}");
    assert!(!screen.contains("UNRESOLVED_UI_PAYLOAD"), "{screen}");
    assert!(!screen.contains("Unresolved Result"), "{screen}");
    assert!(
        !screen.contains("expression ownership unresolved"),
        "{screen}"
    );
    assert!(!screen.contains("invocation-level evidence"), "{screen}");
    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata = body_text(&app, &terminal, detail);
    assert!(
        metadata.contains("Recovered command · invocation-level evidence · Recorded · expression")
            && metadata.contains("ownership unresolved"),
        "{metadata}"
    );
    app.detail_view_mut(detail).viewport.metadata = false;
    frame(&mut app, &mut terminal);
    for header in [
        "Codex expression",
        "Recovered native command",
        "Execution · exec",
    ] {
        let line = screen
            .lines()
            .find(|line| line.contains(header))
            .unwrap_or_else(|| panic!("missing {header} in {screen}"));
        assert!(!line.contains('─'), "dash header: {line}");
    }

    // Mouse disclosure toggles the folded long expression while the recovered
    // command remains visible.
    click_section(&mut app, detail, "Codex expression");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("▾ Codex expression"), "{screen}");
    assert!(screen.contains(marker), "{screen}");
    assert!(screen.contains("echo recovered ui"), "{screen}");
    let expanded_copy = detail_copy(&mut app, detail);
    assert!(expanded_copy.contains(marker), "{expanded_copy}");
    assert!(
        expanded_copy.contains("echo recovered ui"),
        "{expanded_copy}"
    );
    assert!(
        !expanded_copy.contains("redefined helper"),
        "{expanded_copy}"
    );
    assert!(
        !expanded_copy.contains("UNRESOLVED_UI_PAYLOAD"),
        "{expanded_copy}"
    );

    click_section(&mut app, detail, "Codex expression");
    frame(&mut app, &mut terminal);
    let collapsed_copy = detail_copy(&mut app, detail);
    assert!(!collapsed_copy.contains(marker), "{collapsed_copy}");
    assert!(
        collapsed_copy.contains("echo recovered ui"),
        "{collapsed_copy}"
    );

    // Existing keyboard disclosure controls toggle the same expression header.
    app.win.layout.set_focus(detail);
    frame(&mut app, &mut terminal);
    let mut focused = None;
    for _ in 0..10 {
        focused = app
            .detail_view(detail)
            .and_then(|view| view.viewport.focused_section())
            .map(str::to_owned);
        if focused
            .as_deref()
            .is_some_and(|key| key.starts_with("Codex expression\u{1f}"))
        {
            break;
        }
        key(&mut app, KeyCode::Tab);
        frame(&mut app, &mut terminal);
    }
    assert!(
        focused
            .as_deref()
            .is_some_and(|key| key.starts_with("Codex expression\u{1f}")),
        "{focused:?}"
    );
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(
        body_text(&app, &terminal, detail).contains("▾ Codex expression"),
        "{}",
        body_text(&app, &terminal, detail)
    );
    assert!(
        body_text(&app, &terminal, detail).contains(marker),
        "{}",
        body_text(&app, &terminal, detail)
    );
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(
        body_text(&app, &terminal, detail).contains("▸ Codex expression"),
        "{}",
        body_text(&app, &terminal, detail)
    );

    // Metadata retains the parser reason, original expression and unresolved payload.
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    assert!(metadata.contains("- Activity ID:"), "{metadata}");
    assert!(
        metadata.contains("redefined helper is not a recognized literal pattern"),
        "{metadata}"
    );
    assert!(metadata.contains(marker), "{metadata}");
    assert!(metadata.contains("UNRESOLVED_UI_PAYLOAD"), "{metadata}");
}

fn multi_turn_tool_session() -> crate::session::Session {
    use crate::session::Ingestor;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let long_output = (0..20)
        .map(|n| format!("tool row {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    for row in [
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"question one"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer one"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":4,"output_tokens":2}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"question two"}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"function_call","response_id":"r2","call_id":"call","name":"exec","arguments":"{\"cmd\":\"echo long\"}"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r2","usage":{"input_tokens":8,"output_tokens":3}}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":5},"payload":{"type":"function_call_output","call_id":"call","output":long_output}}),
        serde_json::json!({"type":"response_item","metadata":{"history_sequence":6,"sampled_through_sequence":5},"payload":{"type":"message","role":"assistant","phase":"final_answer","content":"answer two"}}),
        serde_json::json!({"type":"token_usage_record","payload":{"response_id":"r3","usage":{"input_tokens":9,"output_tokens":4}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    reader.finish()
}

#[test]
fn retained_history_stays_out_of_round_detail_and_remains_in_context() {
    let session = multi_turn_tool_session();
    let second_model = session
        .execution()
        .filter(|activity| activity.round.is_some())
        .nth(2)
        .unwrap()
        .id
        .clone();
    let context_content = session
        .access()
        .markdown_context_round_content(&second_model)
        .unwrap();
    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| id == &second_model)
        .expect("third inference round brick");
    app.win.views.get_mut(view).sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(200, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Previous Context"), "{screen}");
    assert!(screen.contains("answer two"), "{screen}");
    assert!(!screen.contains("Native role"), "{screen}");
    assert!(screen.contains("▸ Result"), "{screen}");
    assert!(!screen.contains("question one"), "{screen}");
    assert!(!screen.contains("answer one"), "{screen}");
    assert!(!screen.contains("question two"), "{screen}");
    assert!(!screen.contains("Retained input"), "{screen}");

    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("answer two"), "{markdown}");
    assert!(!markdown.contains("question one"), "{markdown}");
    assert!(!markdown.contains("answer one"), "{markdown}");
    assert!(!markdown.contains("question two"), "{markdown}");
    assert!(!markdown.contains("Previous Context"), "{markdown}");

    assert!(
        context_content.contains("question one"),
        "{context_content}"
    );
    assert!(context_content.contains("answer one"), "{context_content}");
    assert!(
        context_content.contains("question two"),
        "{context_content}"
    );
    assert!(context_content.contains("answer two"), "{context_content}");
    assert!(context_content.contains("tool row 0"), "{context_content}");
}

#[test]
fn codex_lengthy_tool_result_is_not_appended_to_the_action_and_stays_in_metadata() {
    use crate::session::Ingestor;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let output = (0..20)
        .map(|n| format!("long result row {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    for row in [
        serde_json::json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x","input":"run()"}}),
        serde_json::json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"x","output":output}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let mut app = App::from_session(reader.finish());
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    assert_eq!(app.wall_ids().len(), 1);
    app.win.views.get_mut(view).sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Execution · exec"), "{screen}");
    assert!(screen.contains("run()"), "{screen}");
    assert!(!screen.contains("long result row 0"), "{screen}");
    let copy = detail_copy(&mut app, detail);
    assert!(!copy.contains("long result row 0"), "{copy}");
    assert!(!copy.contains("long result row 19"), "{copy}");
    assert!(!copy.contains("- Activity ID:"), "{copy}");
    assert!(!copy.contains("Original invocation · raw"), "{copy}");

    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    assert!(metadata.contains("- Activity ID:"), "{metadata}");
    assert!(metadata.contains("long result row 0"), "{metadata}");
    assert!(metadata.contains("long result row 19"), "{metadata}");
}

#[test]
fn late_command_evidence_merges_action_without_duplicate_brick_or_selection_loss() {
    use serde_json::json;
    const T0: u64 = 1_767_225_600_000;
    let stamp = |offset: u64| {
        let total = T0 + offset;
        let seconds = (total / 1000 - T0 / 1000) % 86_400;
        format!(
            "2026-01-01T{:02}:{:02}:{:02}.{:03}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            total % 1000
        )
    };
    let rows = [
        json!({
            "timestamp": stamp(1000),
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "turn_id": "t1",
                "name": "exec",
                "call_id": "call-a",
                "input": "await eval(load(''))(`Get-Date -Format o`)"
            }
        }),
        json!({
            "timestamp": stamp(2500),
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "turn_id": "t1",
                "started_at_ms": T0 + 1050,
                "completed_at_ms": T0 + 2600,
                "item": {
                    "type": "CommandExecution",
                    "id": "exec-a",
                    "process_id": "4242",
                    "command": [r"C:\Program Files\PowerShell\7\pwsh.exe", "-Command", "Get-Date -Format o"],
                    "cwd": r"C:\repo",
                    "source": "unified_exec",
                    "status": "failed",
                    "exit_code": 1,
                    "aggregated_output": "clock output",
                    "durationMs": 1550
                }
            }
        }),
        json!({
            "timestamp": stamp(2700),
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "turn_id": "t1",
                "call_id": "call-a",
                "output": "4242"
            }
        }),
    ];
    let mut reader =
        crate::session::Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    reader.push(format!("{}\n", rows[0]).as_bytes());
    let prefix = reader.snapshot().clone();
    let tool = prefix
        .execution()
        .find(|a| a.kind == crate::session::Kind::Tool)
        .unwrap();
    let tool_id = tool.id.clone();
    let mut app = App::from_session(prefix);
    let detail = split_detail(&mut app);
    let wall = app.view_id(0, None).unwrap();
    assert_eq!(app.wall_ids().len(), 1);
    app.win.views.get_mut(wall).sel = Some(0);
    let before_ids = app.wall_ids().to_vec();
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    frame(&mut app, &mut terminal);

    reader.push(format!("{}\n", rows[1]).as_bytes());
    reader.push(format!("{}\n", rows[2]).as_bytes());
    let full = reader.finish();
    *app.installed_snapshot_mut().unwrap() = full;
    app.sync_wall();
    frame(&mut app, &mut terminal);
    assert_eq!(app.wall_ids(), before_ids.as_slice());
    assert_eq!(app.slot_id(wall, 0).id, app.detail_id(detail).unwrap().id);
    let screen = body_text(&app, &terminal, detail);
    assert_eq!(screen.matches("Get-Date -Format o").count(), 1, "{screen}");
    assert!(!screen.contains("await eval"), "{screen}");
    assert!(!screen.contains("clock output"), "{screen}");
    assert!(
        screen.contains("Outcome · Exit 1 · Failed · 1.550 s"),
        "{screen}"
    );
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert_eq!(copy.matches("Get-Date -Format o").count(), 1, "{copy}");
    assert!(!copy.contains("await eval"), "{copy}");
    assert!(!copy.contains("clock output"), "{copy}");
    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata = app.detail_copy_markdown(detail).unwrap();
    assert!(metadata.contains("clock output"), "{metadata}");
    let _ = tool_id;
}

#[test]
fn round_copy_scope_excludes_turn_owned_standalone_and_supplementary_stays_separate() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"request"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"round one answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2,"total_tokens":12}}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"t1","item":{"id":"file-turn","type":"FileChange","status":"completed","stdout":"turn-only-evidence","changes":{"src/turn-only.rs":{"type":"update","unified_diff":"+turn-only"}}}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let session = reader.finish();
    assert_eq!(session.access().rounds().count(), 1);
    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    app.win.views.get_mut(view).sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.wall_ids().len(),
        1,
        "no supplementary brick in Round mode"
    );
    let copy = detail_copy(&mut app, detail);
    assert!(copy.contains("round one answer"), "{copy}");
    for excluded in [
        "src/turn-only.rs",
        "turn-only-evidence",
        "+turn-only",
        "Supplementary",
    ] {
        assert!(
            !copy.contains(excluded),
            "round copy leaked {excluded:?}\n{copy}"
        );
    }
    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    for excluded in ["src/turn-only.rs", "turn-only-evidence", "Supplementary"] {
        assert!(
            !metadata.contains(excluded),
            "round metadata copy leaked {excluded:?}\n{metadata}"
        );
    }
    let supplementary = crate::session::supplementary_document(app.snapshot().expect("snapshot"));
    assert!(
        supplementary.contains("src/turn-only.rs"),
        "{supplementary}"
    );
    assert!(
        supplementary.contains("turn-only-evidence"),
        "{supplementary}"
    );
    assert_eq!(supplementary.matches("src/turn-only.rs").count(), 1);

    // Clearing the Round wall selection reaches the dedicated supplementary
    // Detail target without adding a brick or duplicating round content.
    app.detail_view_mut(detail).viewport.metadata = false;
    app.win.views.get_mut(view).sel = None;
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Supplementary)
    );
    let copied_supplementary = detail_copy(&mut app, detail);
    assert!(
        copied_supplementary.contains("src/turn-only.rs"),
        "{copied_supplementary}"
    );
    assert_eq!(copied_supplementary.matches("src/turn-only.rs").count(), 1);
    assert!(
        !copied_supplementary.contains("round one answer"),
        "{copied_supplementary}"
    );
    assert_eq!(app.wall_ids().len(), 1);
}

#[test]
fn round_copy_contains_exactly_the_selected_round() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"first question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r1","content":"first answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r1","usage":{"input_tokens":10,"output_tokens":2}}}),
        json!({"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"message","role":"user","content":"second question"}}),
        json!({"type":"response_item","metadata":{"history_sequence":4,"sampled_through_sequence":3},"payload":{"type":"message","role":"assistant","phase":"final_answer","response_id":"r2","content":"second answer"}}),
        json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"r2","usage":{"input_tokens":20,"output_tokens":3}}}),
    ] {
        reader.push(format!("{row}\n").as_bytes());
    }
    let session = reader.finish();
    assert_eq!(session.access().rounds().count(), 2);
    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();

    app.win.views.get_mut(view).sel = Some(0);
    frame(&mut app, &mut terminal);
    let first = detail_copy(&mut app, detail);
    assert!(first.contains("Round 01"), "{first}");
    assert!(first.contains("first question"), "{first}");
    assert!(first.contains("first answer"), "{first}");
    assert!(!first.contains("Round 02"), "{first}");
    assert!(!first.contains("second question"), "{first}");
    assert!(!first.contains("second answer"), "{first}");

    app.win.views.get_mut(view).sel = Some(1);
    frame(&mut app, &mut terminal);
    let second = detail_copy(&mut app, detail);
    assert!(second.contains("Round 02"), "{second}");
    assert!(second.contains("second question"), "{second}");
    assert!(second.contains("second answer"), "{second}");
    assert!(!second.contains("Round 01"), "{second}");
    assert!(!second.contains("first question"), "{second}");
    assert!(!second.contains("first answer"), "{second}");
    assert!(!second.contains("Supplementary"), "{second}");
}

#[test]
fn context_copy_of_unavailable_response_round_keeps_identity_usage_and_availability() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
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
    let round2_id = session
        .access()
        .rounds()
        .nth(1)
        .expect("usage-only round")
        .id()
        .to_owned();
    let expected = session
        .access()
        .markdown_context_round_content(&round2_id)
        .unwrap();
    assert!(!expected.contains("(none)"), "{expected}");
    assert!(expected.contains("Round 02"), "{expected}");
    assert!(
        expected.contains("9 input · 3 cached input · 1 output · partial"),
        "{expected}"
    );
    assert!(expected.contains("Response unavailable"), "{expected}");
    assert!(
        expected.contains("Response content unavailable"),
        "{expected}"
    );

    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    app.view_mut().set_mode(WallMode::Context);
    let dot = app
        .context()
        .rows
        .iter()
        .find(|row| row.id == round2_id)
        .expect("round 2 context row")
        .dot;
    app.view_mut().sel = Some(dot);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).unwrap().id,
        DetailId::Imported(round2_id)
    );
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert!(copy.contains("Round 02"), "{copy}");
    assert!(
        copy.contains("9 input · 3 cached input · 1 output · partial"),
        "{copy}"
    );
    assert!(copy.contains("Response unavailable"), "{copy}");
    assert!(copy.contains("Response content unavailable"), "{copy}");
    assert!(!copy.contains("(none)"), "{copy}");
}

#[test]
fn zero_round_supplementary_evidence_is_accessible_without_round_bricks() {
    use crate::session::Ingestor;
    use serde_json::json;
    let mut reader =
        Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    reader.push(
        format!(
            "{}\n",
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"orphan-file","type":"FileChange","status":"completed","stdout":"orphan-evidence","changes":{"src/orphan.rs":{"type":"update","unified_diff":"+orphan"}}}}})
        )
        .as_bytes(),
    );
    let session = reader.finish();
    assert_eq!(session.access().rounds().count(), 0);
    assert_eq!(session.access().unassociated_activities().count(), 1);
    let mut app = App::from_session(session);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(app.wall_ids().is_empty());
    assert_eq!(app.view().slots, 0);
    assert!(matches!(
        app.detail_id(detail).map(|target| target.id),
        Some(DetailId::Supplementary)
    ));
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert!(copy.contains("src/orphan.rs"), "{copy}");
    assert!(copy.contains("+orphan"), "{copy}");
    assert_eq!(copy.matches("src/orphan.rs").count(), 1);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("Session") && screen.contains("Supplementary activities"),
        "{screen}"
    );
    assert!(
        !screen.contains("#0") && !screen.contains("unknown"),
        "{screen}"
    );
}
