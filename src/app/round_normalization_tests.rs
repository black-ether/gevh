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
fn grouped_detail_collapses_instructions_and_copy_uses_the_same_document() {
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(180, 44)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("Harness Input · base instructions · collapsed"),
        "{screen}"
    );
    assert!(
        screen.contains("Harness Input · configuration · collapsed"),
        "{screen}"
    );
    assert!(
        screen.contains("Harness Input · injected instructions · collapsed"),
        "{screen}"
    );
    assert!(screen.contains("User Input"), "{screen}");
    assert!(!screen.contains("Base greeting rules"), "{screen}");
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
    assert!(expanded.contains("Membership: Output"));
    assert!(expanded.contains("- Activity ID:"));
    assert!(!expanded.contains("\"role\""));
    assert!(!expanded.contains("Raw record"));
}

#[test]
fn live_absorption_keeps_selection_coherent_and_a_pin_on_its_original_resource() {
    let prefix = greeting_prefix();
    assert_eq!(prefix.activities.len(), 6);
    let injected = prefix
        .activities
        .iter()
        .find(|a| a.details.first().is_some_and(|o| o.line == 8))
        .unwrap()
        .id
        .clone();
    let question = prefix
        .activities
        .iter()
        .find(|a| a.details.first().is_some_and(|o| o.line == 9))
        .unwrap()
        .id
        .clone();
    let mut app = App::from_session(prefix);
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(140, 26)).unwrap();
    frame(&mut app, &mut terminal);
    let wall = app.view_id(0, None).unwrap();
    assert_eq!(app.wall_ids().len(), 6);
    let injected_slot = app
        .wall_ids()
        .iter()
        .position(|id| id == &injected)
        .unwrap();
    let question_slot = app
        .wall_ids()
        .iter()
        .position(|id| id == &question)
        .unwrap();
    app.win.views.get_mut(wall).sel = Some(injected_slot);
    frame(&mut app, &mut terminal);
    let pin = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == detail)
        .expect("Detail Pin control")
        .1;
    click(&mut app, pin);
    let pinned = app.detail_id(detail).unwrap();
    assert_eq!(pinned.id, DetailId::Imported(injected.clone()));
    app.win.views.get_mut(wall).sel = Some(question_slot);
    frame(&mut app, &mut terminal);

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
    assert_eq!(projection.brick_slot(&question), Some(0));
    assert_eq!(projection.brick_slot(&injected), Some(0));
    // The individually pinned message is still itself, not replaced by the
    // brick that absorbed it, and its Detail Copy remains that resource.
    assert_eq!(app.detail_id(detail), Some(pinned.clone()));
    let pinned_copy = app.detail_copy_markdown(detail).unwrap();
    assert!(pinned_copy.contains("Follow fixture rules"));
    assert!(!pinned_copy.contains("Hello! What would you like to work on?"));
    assert!(!pinned_copy.contains("Raw record"));

    app.toggle_detail_pin(detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_id(detail), app.slot_id(wall, 0).into());
    let followed = app.detail_copy_markdown(detail).unwrap();
    assert!(followed.contains("Hello! What would you like to work on?"));
    assert!(followed.contains("hi"));
    assert!(!followed.contains("Base greeting rules"));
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
    assert_eq!(full.len(), 147);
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
                    .is_some_and(|section| section == title)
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
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(200, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(
        screen.contains("Harness Input · base instructions · collapsed"),
        "{screen}"
    );
    assert!(
        screen.contains("Harness Input · injected instructions · collapsed"),
        "{screen}"
    );
    assert!(!screen.contains("Base greeting rules"), "{screen}");
    assert!(!screen.contains("Follow fixture rules"), "{screen}");

    // Expand only the base instructions; neighbouring collapsed sections stay closed.
    click_section(&mut app, detail, "Harness Input · base instructions");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Base greeting rules"), "{screen}");
    assert!(
        !screen.contains("Harness Input · base instructions · collapsed"),
        "{screen}"
    );
    assert!(
        screen.contains("Harness Input · injected instructions · collapsed"),
        "{screen}"
    );
    assert!(!screen.contains("Follow fixture rules"), "{screen}");

    // A second section expands independently.
    click_section(&mut app, detail, "Harness Input · injected instructions");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Base greeting rules"), "{screen}");
    assert!(screen.contains("Follow fixture rules"), "{screen}");
    assert!(
        !screen.contains("Harness Input · injected instructions · collapsed"),
        "{screen}"
    );

    // Collapsing the first section leaves the second expanded.
    click_section(&mut app, detail, "Harness Input · base instructions");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Base greeting rules"), "{screen}");
    assert!(screen.contains("Follow fixture rules"), "{screen}");
    assert!(
        screen.contains("Harness Input · base instructions · collapsed"),
        "{screen}"
    );

    // A default-expanded section collapses and restores independently as well.
    click_section(&mut app, detail, "User Input");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("\nhi\n"), "{screen}");
    assert!(
        screen.contains("Hello! What would you like to work on?"),
        "{screen}"
    );
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("Follow fixture rules"));
    assert!(markdown.contains("Hello! What would you like to work on?"));
    assert!(!markdown.contains("Base greeting rules"));
    assert!(!markdown.contains("## User Input"));
    click_section(&mut app, detail, "User Input");
    frame(&mut app, &mut terminal);

    // Expanded content stays in Copy even when the viewport is far away.
    app.set_detail_scroll(detail, 900);
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("Follow fixture rules"));
    assert!(markdown.contains("## User Input"));
    assert!(markdown.contains("hi"));
    assert!(!markdown.contains("Base greeting rules"));
    assert!(!markdown.contains("Activity ID"));

    // Metadata visibility is independent and preserves section state.
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    assert!(metadata.contains("Base greeting rules"));
    assert!(metadata.contains("Follow fixture rules"));
    assert!(metadata.contains("- Activity ID:"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("Follow fixture rules"));
    assert!(markdown.contains("hi"));
    assert!(!markdown.contains("Base greeting rules"));
}

#[test]
fn grouped_detail_sections_are_keyboard_accessible_and_per_view() {
    let mut app = App::from_session(greeting_session());
    let (left, right) = two_panes(&mut app, PaneKind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(200, 80)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(left);

    // Tab focuses the first disclosure header, Space toggles it.
    key(&mut app, KeyCode::Tab);
    assert_eq!(
        app.detail_view(left)
            .unwrap()
            .viewport
            .focused_section()
            .map(|key| key.split('\u{1f}').next().unwrap()),
        Some("Harness Input · base instructions")
    );
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("Base greeting rules"));
    assert!(!body_text(&app, &terminal, right).contains("Base greeting rules"));

    // Shift+Tab/BackTab moves backward, and Right/Left expand/collapse directly.
    app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT), 2);
    assert!(app
        .detail_view(left)
        .unwrap()
        .viewport
        .focused_section()
        .is_some());
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Left);
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, left).contains("Base greeting rules"));
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("Base greeting rules"));

    // Enter still toggles Metadata, and returning restores the same expansion.
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("Activity ID"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("Base greeting rules"));

    // Each Detail view keeps its own expansion state.
    app.win.layout.set_focus(right);
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, right).contains("Base greeting rules"));
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, right).contains("Base greeting rules"));
    assert!(body_text(&app, &terminal, left).contains("Base greeting rules"));

    // Pinning does not disturb the Detail's independent section state.
    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::Char('p'));
    frame(&mut app, &mut terminal);
    assert!(app.detail_view(right).unwrap().pinned.is_some());
    assert!(body_text(&app, &terminal, right).contains("Base greeting rules"));
}

#[test]
fn wrapped_and_scrolled_grouped_detail_section_headers_are_hittable() {
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(92, 20)).unwrap();
    let mut found = None;
    for scroll in 0..80u16 {
        app.set_detail_scroll(detail, scroll);
        frame(&mut app, &mut terminal);
        if let Some((rect, key)) = app
            .hits
            .detail_section_buttons
            .iter()
            .find(|(pane, _, key)| {
                *pane == detail && key.contains("Harness Input · injected instructions")
            })
            .map(|(_, rect, key)| (*rect, key.clone()))
        {
            found = Some((rect, key));
            break;
        }
    }
    let (rect, key) = found.expect("injected instructions header is visible after scrolling");
    assert!(rect.height >= 1);
    // Clicking the header's last wrapped row still toggles that section.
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
    assert!(copy.contains("Follow fixture rules"));
}

#[test]
fn grouped_detail_header_mouse_click_uses_rendered_wrapped_rows() {
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let pane_rect = app
        .hits
        .pane_rects
        .iter()
        .find(|(pane, _)| *pane == detail)
        .map(|(_, rect)| *rect)
        .unwrap();
    let screen = body_text(&app, &terminal, detail);
    let rows: Vec<&str> = screen.lines().collect();
    let row = rows
        .iter()
        .position(|line| line.contains("Harness Input · configuration"))
        .expect("wrapped developer header row");
    assert!(rows[row + 1].contains("collapsed"), "{screen}");
    let (rect, key) = app
        .hits
        .detail_section_buttons
        .iter()
        .filter(|(pane, rect, _)| *pane == detail && rect.y == pane_rect.y + row as u16)
        .map(|(_, rect, key)| (*rect, key.clone()))
        .next()
        .expect("rendered header has a hit rectangle");
    assert!(key.starts_with("Harness Input · configuration"));
    assert_eq!(rect.height, 2);
    assert_eq!(rect.y, pane_rect.y + row as u16);

    // Click the second visual row of the wrapped header, not its first row.
    click(
        &mut app,
        Rect::new(rect.x + 1, pane_rect.y + row as u16 + 1, 1, 1),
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
    assert!(
        !body_text(&app, &terminal, detail).contains("Harness Input · configuration · collapsed"),
        "the clicked header expanded"
    );
}

#[test]
fn grouped_detail_keyboard_expands_execution_brick_and_context_dot() {
    // Execution inference brick (the final-answer `A` tile).
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(
        body_text(&app, &terminal, detail).contains("Base greeting rules"),
        "{}",
        body_text(&app, &terminal, detail)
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
    let mut app = App::from_session(greeting_session());
    let detail = split_detail(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(120, 14)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Base greeting rules"), "{screen}");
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
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| app.ws.default_session().projection().group(id).is_none())
        .expect("standalone tool brick");
    app.win.views.get_mut(view).sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(180, 50)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("──── Action · exec ────"), "{screen}");
    assert!(screen.contains("──── Tool Result ────"), "{screen}");
    assert!(!screen.contains("──── Output ────"), "{screen}");
    assert!(!screen.contains("──── Result ────"), "{screen}");

    // Mouse toggles a standalone brick section without touching its neighbours.
    click_section(&mut app, detail, "Action · exec");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Action · exec · collapsed"), "{screen}");
    assert!(screen.contains("──── Tool Result ────"), "{screen}");
    let markdown = detail_copy(&mut app, detail);
    assert!(!markdown.contains("## Action · exec"), "{markdown}");
    assert!(markdown.contains("## Tool Result"), "{markdown}");

    click_section(&mut app, detail, "Action · exec");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("──── Action · exec ────"), "{screen}");
    assert!(!screen.contains("Action · exec · collapsed"), "{screen}");
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("## Action · exec"), "{markdown}");
    assert!(markdown.contains("## Tool Result"), "{markdown}");

    // Keyboard Tab advances from the clicked Action header to Tool Result; Space toggles it.
    app.win.layout.set_focus(detail);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(
        body_text(&app, &terminal, detail).contains("Tool Result · collapsed"),
        "{}",
        body_text(&app, &terminal, detail)
    );
    key(&mut app, KeyCode::Char(' '));
    frame(&mut app, &mut terminal);
    assert!(
        !body_text(&app, &terminal, detail).contains("Tool Result · collapsed"),
        "{}",
        body_text(&app, &terminal, detail)
    );

    // Metadata stays independent and contains collapsed sections too.
    click_section(&mut app, detail, "Action · exec");
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let metadata = detail_copy(&mut app, detail);
    assert!(metadata.contains("## Action · exec"), "{metadata}");
    assert!(metadata.contains("- Activity ID:"), "{metadata}");
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(!markdown.contains("## Action · exec"), "{markdown}");
    assert!(markdown.contains("## Tool Result"), "{markdown}");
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
fn previous_context_is_collapsed_expands_and_copies_off_viewport_content() {
    let session = multi_turn_tool_session();
    let second_model = session
        .execution()
        .filter(|activity| activity.round.is_some())
        .nth(2)
        .unwrap()
        .id
        .clone();
    let mut app = App::from_session(session);
    let wall = app.win.layout.focus();
    let detail = split_detail(&mut app);
    let view = app.view_id(wall, None).unwrap();
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| id == &second_model)
        .expect("second inference round brick");
    app.win.views.get_mut(view).sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(200, 80)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Previous Context · collapsed"), "{screen}");
    assert!(screen.contains("answer two"), "{screen}");
    assert!(
        screen.contains("Native role · function_call_output"),
        "{screen}"
    );
    assert!(!screen.contains("question one"), "{screen}");
    assert!(!screen.contains("answer one"), "{screen}");
    assert!(!screen.contains("question two"), "{screen}");
    assert!(!screen.contains("Retained input"), "{screen}");

    click_section(&mut app, detail, "Previous Context");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Previous Context · collapsed"), "{screen}");
    assert!(screen.contains("question one"), "{screen}");
    assert!(screen.contains("answer one"), "{screen}");
    assert!(screen.contains("question two"), "{screen}");
    assert!(screen.contains("Agent Feedback · final answer"), "{screen}");
    assert!(!screen.contains("Retained input"), "{screen}");

    app.set_detail_scroll(detail, 900);
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(markdown.contains("answer one"), "{markdown}");
    assert!(markdown.contains("question one"), "{markdown}");
    assert!(!markdown.contains("Retained input"), "{markdown}");

    app.set_detail_scroll(detail, 0);
    frame(&mut app, &mut terminal);
    click_section(&mut app, detail, "Previous Context");
    frame(&mut app, &mut terminal);
    let markdown = detail_copy(&mut app, detail);
    assert!(!markdown.contains("answer one"), "{markdown}");
    assert!(!markdown.contains("question one"), "{markdown}");
    assert!(markdown.contains("answer two"), "{markdown}");
}

#[test]
fn codex_lengthy_tool_result_collapses_and_user_expansion_overrides_default() {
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
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| app.ws.default_session().projection().group(id).is_none())
        .expect("standalone tool brick");
    app.win.views.get_mut(view).sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("Action · exec"), "{screen}");
    assert!(screen.contains("run()"), "{screen}");
    assert!(screen.contains("Tool Result · collapsed"), "{screen}");
    assert!(!screen.contains("long result row 0"), "{screen}");
    let collapsed_copy = detail_copy(&mut app, detail);
    assert!(
        collapsed_copy.contains("## Action · exec"),
        "{collapsed_copy}"
    );
    assert!(
        !collapsed_copy.contains("long result row 0"),
        "{collapsed_copy}"
    );

    click_section(&mut app, detail, "Tool Result");
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(!screen.contains("Tool Result · collapsed"), "{screen}");
    assert!(screen.contains("long result row 0"), "{screen}");
    let expanded_copy = detail_copy(&mut app, detail);
    assert!(
        expanded_copy.contains("long result row 0"),
        "{expanded_copy}"
    );
    assert!(
        expanded_copy.contains("long result row 19"),
        "{expanded_copy}"
    );
    assert!(!expanded_copy.contains("## Input"), "{expanded_copy}");
    assert!(!expanded_copy.contains("## Output"), "{expanded_copy}");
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
    let rows = vec![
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
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    frame(&mut app, &mut terminal);
    let wall = app.view_id(0, None).unwrap();
    let slot = app
        .wall_ids()
        .iter()
        .position(|id| id == &tool_id)
        .expect("tool brick");
    let before_ids = app.wall_ids().to_vec();
    app.win.views.get_mut(wall).sel = Some(slot);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(detail).unwrap().id,
        DetailId::Imported(tool_id.clone())
    );

    reader.push(format!("{}\n", rows[1]).as_bytes());
    reader.push(format!("{}\n", rows[2]).as_bytes());
    let full = reader.finish();
    *app.installed_snapshot_mut().unwrap() = full;
    app.sync_wall();
    frame(&mut app, &mut terminal);
    assert_eq!(app.wall_ids(), before_ids.as_slice());
    assert_eq!(
        app.slot_id(wall, slot).id,
        DetailId::Imported(tool_id.clone())
    );
    assert_eq!(
        app.detail_id(detail).unwrap().id,
        DetailId::Imported(tool_id.clone())
    );
    let screen = body_text(&app, &terminal, detail);
    assert_eq!(screen.matches("Get-Date -Format o").count(), 1, "{screen}");
    assert!(!screen.contains("await eval"), "{screen}");
    assert!(screen.contains("Exit code · 1"), "{screen}");
    assert!(screen.contains("clock output"), "{screen}");
    assert!(
        screen.contains("Action · original invocation · collapsed"),
        "{screen}"
    );
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert_eq!(copy.matches("Get-Date -Format o").count(), 1, "{copy}");
    assert!(!copy.contains("await eval"), "{copy}");
}
