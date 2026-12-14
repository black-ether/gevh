use super::*;
use crate::bsp::{Dir, PaneId};
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

#[test]
fn imported_reprojection_tracks_selection_scroll_follow_and_pin() {
    use crate::session::{Ingestor, Kind as ActivityKind};
    let mut r = Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    r.push(br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"start"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":"checking"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x"}}
{"type":"token_usage_record","payload":{"response_id":"a","usage":{}}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"end"}}
"#);
    let mut s = r.finish();
    assert_eq!(s.activities[1].kind, ActivityKind::Assistant);
    let ids: Vec<_> = s.execution().map(|a| a.id.clone()).collect();
    let links = std::mem::take(&mut s.activities[1].links);
    let mut app = App::from_session(s);
    app.refresh_layout(app.view().id(), 3);
    app.view_mut().sel = Some(2);
    app.toggle_detail_pin(0);
    app.view_mut().sel = Some(1);
    app.view_mut().scroll = 1;
    app.prepare_detail(1).viewport.scroll = 7;
    app.imported.as_mut().unwrap().activities[1].links = links;
    app.sync_wall();
    assert_eq!(app.view().sel, Some(2));
    assert_eq!(app.view().scroll, 2);
    assert_eq!(app.detail_event_index(0), Some(1));
    assert_eq!(app.detail_id(0), Some(DetailId::Imported(ids[2].clone())));
    assert_eq!(app.detail_id(1), Some(DetailId::Imported(ids[1].clone())));
    assert_eq!(app.prepare_detail(1).viewport.scroll, 7);
    assert_eq!(&app.wall_ids[3..], &ids[3..]);
    app.refresh_layout(app.view().id(), 6);
    assert_eq!(app.view().scroll, 1);
    app.refresh_layout(app.view().id(), 3);
    assert_eq!(app.view().scroll, 2);
    app.toggle_detail_pin(0);
    assert_eq!(app.detail_id(0), app.detail_id(1));
    assert!(app
        .imported
        .as_ref()
        .unwrap()
        .execution()
        .map(|a| &a.id)
        .eq(&ids));
}

#[test]
fn imported_codex_navigation_and_pin() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    assert_eq!(app.view().slots, 169);
    assert_eq!(app.next_wakeup(), None);
    assert!(app.events().is_empty());
    let mut terminal = Terminal::new(TestBackend::new(64, 18)).unwrap();
    frame(&mut app, &mut terminal);
    for i in 1..app.view().slots {
        key(&mut app, KeyCode::Right);
        assert_eq!(app.view().sel, Some(i));
    }
    frame(&mut app, &mut terminal);
    assert!(
        app.view().scroll > 0
            && app
                .hits
                .blocks
                .iter()
                .any(|(i, _)| *i == app.view().slots - 1)
    );
    key(&mut app, KeyCode::Home);
    frame(&mut app, &mut terminal);
    let (i, area) = *app
        .hits
        .blocks
        .iter()
        .find(|(i, _)| {
            app.imported
                .as_ref()
                .unwrap()
                .resolve(&app.wall_ids[*i])
                .unwrap()
                .kind
                == crate::session::Kind::Tool
        })
        .unwrap();
    click(&mut app, area);
    assert_eq!(app.view().sel, Some(i));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let session = app.imported.as_ref().unwrap();
    let id = app.wall_ids[i].clone();
    let native = session.execution().position(|a| a.id == id).unwrap();
    assert!(body_text(&app, &terminal, 0).contains("sample input 17"));
    assert!(
        crate::execution::metadata(session, &session.activities[native])
            .iter()
            .any(|line| line.to_string().contains(&id))
    );
    key(&mut app, KeyCode::Char('p'));
    app.view_mut().sel = Some(3);
    app.imported.as_mut().unwrap().activities.swap(native, 4);
    app.sync_wall();
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_event_index(0), Some(4));
    assert!(body_text(&app, &terminal, 0).contains("sample input 17"));
    assert_eq!(app.imported.as_ref().unwrap().activities[4].id, id);
    key(&mut app, KeyCode::Char('p'));
    assert_eq!(app.detail_event_index(0), Some(3));
    assert!(app.hits.file_links.is_empty());
}

#[test]
fn imported_inference_slots_follow_and_pin_by_round() {
    let session = crate::session::import(
        "gev",
        std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
    )
    .unwrap();
    let mut app = App::from_session(session);
    app.open_prompt_workspace();
    let detail = *app
        .kinds
        .iter()
        .find(|(_, k)| **k == Kind::Detail)
        .unwrap()
        .0;
    let mut terminal = Terminal::new(TestBackend::new(112, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let slots = app.hits.blocks.clone();
    assert_eq!(slots.len(), 3);
    let dot = slots[2].1;
    assert_eq!((dot.width, dot.height), (3, 1));
    assert_eq!(
        terminal.backend().buffer()[(dot.x + 1, dot.y)].symbol(),
        "●"
    );
    click(&mut app, dot); // Padding still belongs to the dot.
    frame(&mut app, &mut terminal);
    assert_eq!(app.view().sel, Some(2));
    assert!(body_text(&app, &terminal, detail).contains("#3 Model inference  done"));
    app.toggle_detail_pin(detail);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Left);
    frame(&mut app, &mut terminal);
    assert_eq!(app.view().sel, Some(0));
    assert_eq!(app.hits.blocks, slots);
    assert_eq!(
        app.detail_id(detail),
        Some(DetailId::Imported(app.wall_ids[2].clone()))
    );
    assert!(body_text(&app, &terminal, detail).contains("#3 Model inference"));
    app.toggle_detail_pin(detail);
    frame(&mut app, &mut terminal);
    let text = body_text(&app, &terminal, detail);
    assert!(text.contains("#1 Model inference  done") && text.contains("first token 3 ms"));
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        dot.x + 1,
        dot.y,
    );
    assert_eq!(app.view().sel, Some(2));
}

#[test]
fn imported_gev_workspace_and_shell() {
    let session = crate::session::import(
        "gev",
        std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
    )
    .unwrap();
    let mut app = App::from_session(session);
    app.open_prompt_workspace();
    let saved = app.layout_preferences();
    app.choose_layout(0);
    app.restore_layout(&saved).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    frame(&mut app, &mut terminal);
    assert_eq!(app.hits.blocks.len(), 3);
    let area = app.hits.blocks[1].1;
    click(&mut app, area);
    frame(&mut app, &mut terminal);
    let detail = *app
        .kinds
        .iter()
        .find(|(_, kind)| **kind == Kind::Detail)
        .unwrap()
        .0;
    let text = body_text(&app, &terminal, detail);
    assert!(
        text.contains("Retrieval")
            && text.contains("fixture data")
            && !text.contains("Parent · Recorded")
    );
    assert!(app.hits.file_links.is_empty());
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == detail)
        .unwrap()
        .rect;
    for (kind, x) in [
        (MouseEventKind::Down(MouseButton::Left), area.x),
        (MouseEventKind::Drag(MouseButton::Left), area.x + 11),
        (MouseEventKind::Up(MouseButton::Left), area.x + 11),
    ] {
        mouse(&mut app, kind, x, area.y);
        frame(&mut app, &mut terminal);
    }
    assert!(app.take_selection_copy().unwrap().contains("Retrieval"));
    let toggle = app
        .hits
        .metadata_buttons
        .iter()
        .find(|(p, _)| *p == detail)
        .unwrap()
        .1;
    click(&mut app, toggle);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, detail).contains("Parent · Recorded"));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    assert!(!body_text(&app, &terminal, detail).contains("Parent · Recorded"));
    app.layout.set_focus(0);
    for code in ['s', 'r', 'o'] {
        key(&mut app, KeyCode::Char(code))
    }
    app.set_kind(Kind::System);
    app.handle_paste("ignored");
    assert!(app.prompt.text.is_empty());
    assert_eq!(app.kind(), Kind::Wall);
    assert_eq!(app.view().slots, 3);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    assert!(app.kind_is_shell());
    frame(&mut app, &mut terminal);
    app.close_focused_tab();
    assert!(app.shells.is_empty());
    assert_eq!(app.view().sel, Some(1));
    assert_eq!(app.next_wakeup(), None);
}

fn app_with_events(count: usize) -> App {
    let mut app = App::new();
    app.session = Session::generate_stress(count);
    app.arrived = count;
    app.clock_ms = app.session.total_ms;
    for (index, event) in app.session.events.iter_mut().enumerate() {
        event.title = format!("Brick {index}");
        event.output = (0..48)
            .map(|row| format!("Brick {index}, context row {row} with wrapping at narrow widths"))
            .collect();
    }
    app.view_mut().sel = Some(0);
    app
}

fn two_panes(app: &mut App, kind: Kind) -> (PaneId, PaneId) {
    let left = app.layout.focus();
    let right = app.layout.split(left, Dir::Horizontal, 0.67).unwrap();
    app.set_kind_in(left, kind);
    app.set_kind_in(right, kind);
    app.layout.set_focus(left);
    (left, right)
}

// L4.0b: every open Session tab owns its view, so two panels or two tabs inspect
// independently. Identities are allocated per (pane, tab) and dropped with the tab,
// never derived from a pane's position or from the tab that currently has focus.
#[test]
fn each_session_tab_and_pane_owns_a_distinct_session_view() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    let wall = app
        .view_id(0, None)
        .expect("pane 0 opens on its Session tab");
    assert_eq!(app.views.len(), 1);

    app.add_session_tab(0);
    let first_extra = app.view_id(0, Some(1)).unwrap();
    app.add_session_tab(0);
    let second_extra = app.view_id(0, Some(2)).unwrap();
    assert!(
        wall != first_extra && first_extra != second_extra && second_extra != wall,
        "every Session tab has its own view"
    );

    let (left, right) = two_panes(&mut app, Kind::Wall);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();
    assert_eq!(left_view, wall, "the first pane keeps its Session view");
    assert_ne!(right_view, wall, "a split pane does not share its view");
    assert_ne!(left_view, right_view);
    assert_eq!(app.view_id(0, Some(1)), Some(first_extra));
    assert_eq!(app.view_id(0, Some(2)), Some(second_extra));

    // Closing a Session tab takes its view with it and leaves the others untouched.
    app.layout.set_focus(left);
    app.set_kind_in(left, Kind::SessionTab(2));
    app.toggle_wall_in(second_extra);
    assert!(app.views.get(second_extra).in_context);
    app.close_focused_tab();
    assert_eq!(app.view_id(left, Some(2)), None);
    assert!(!app.views.contains(second_extra));
    assert_eq!(app.view_id(left, Some(1)), Some(first_extra));
    assert!(!app.views.get(first_extra).in_context);

    // Closing a pane takes every view it owned, and no other pane's.
    app.layout.set_focus(right);
    app.close_focused_pane();
    assert!(!app.views.contains(right_view));
    assert!(app.views.contains(left_view));
    assert!(app.views.contains(first_extra));
}

// Two panels showing Execution and Context in the same frame, each at its own
// width, with each view's slot count and geometry matching the mode it draws.
#[test]
fn two_panes_render_different_modes_in_one_frame() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);

    // The right pane switches itself to Context through its own mode control.
    let button = app
        .hits
        .mode_buttons
        .iter()
        .find(|(pane, _)| *pane == right)
        .unwrap()
        .1;
    click(&mut app, button);
    frame(&mut app, &mut terminal);

    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();
    assert_ne!(left_view, right_view);
    assert!(
        !app.views.get(left_view).in_context,
        "the left pane kept Execution"
    );
    assert!(
        app.views.get(right_view).in_context,
        "the right pane shows Context"
    );
    assert_ne!(app.wall_ids.len(), app.context.count);
    assert_eq!(app.views.get(left_view).slots, app.wall_ids.len());
    assert_eq!(app.views.get(right_view).slots, app.context.count);

    let body = |pane: PaneId| {
        app.hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == pane)
            .unwrap()
            .1
    };
    assert_ne!(body(left).width, body(right).width);
    assert_eq!(app.views.get(left_view).flow.width, body(left).width);
    assert_eq!(app.views.get(right_view).flow.width, body(right).width);
    assert_eq!(
        app.views.get(left_view).flow.count,
        app.views.get(left_view).slots
    );
    assert_eq!(
        app.views.get(right_view).flow.count,
        app.views.get(right_view).slots
    );

    // Context numbers its rows and indexes slots past the Execution projection.
    let context_text = body_text(&app, &terminal, right);
    assert!(context_text.contains("01"), "{context_text}");
    assert!(app
        .hits
        .blocks
        .iter()
        .any(|(slot, _)| *slot >= app.wall_ids.len()));
    assert!(app
        .hits
        .blocks
        .iter()
        .all(|(slot, _)| *slot < app.context.count));

    // Leaving Context on the right leaves the left pane where it was.
    click(&mut app, button);
    frame(&mut app, &mut terminal);
    assert!(!app.views.get(right_view).in_context);
    assert_eq!(app.views.get(right_view).slots, app.wall_ids.len());
    assert!(!app.views.get(left_view).in_context);
    assert_eq!(app.views.get(left_view).slots, app.wall_ids.len());
}

// Two Session tabs in one pane, each with its own mode, restored on switch.
#[test]
fn two_session_tabs_in_one_pane_keep_their_own_modes() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);
    app.add_session_tab(0);
    frame(&mut app, &mut terminal);

    let wall = app.view_id(0, None).unwrap();
    let extra = app.view_id(0, Some(1)).unwrap();
    assert_ne!(wall, extra);

    // S1 opens on Execution; only it switches to Context.
    let button = app
        .hits
        .mode_buttons
        .iter()
        .find(|(pane, _)| *pane == 0)
        .unwrap()
        .1;
    click(&mut app, button);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(extra).in_context);
    assert_eq!(app.views.get(extra).slots, app.context.count);
    assert!(
        !app.views.get(wall).in_context,
        "the pane's Session tab kept Execution"
    );
    assert_eq!(app.views.get(wall).slots, app.wall_ids.len());

    let tab = |app: &App, kind: Kind| {
        app.hits
            .tabs
            .iter()
            .find(|(tab, pane, _)| *tab == kind && *pane == 0)
            .unwrap()
            .2
    };
    // Switching away and back restores each tab's own mode.
    let wall_tab = tab(&app, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::Wall);
    assert!(!app.views.get(wall).in_context);
    assert!(app.views.get(extra).in_context);

    let extra_tab = tab(&app, Kind::SessionTab(1));
    click(&mut app, extra_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::SessionTab(1));
    assert!(
        app.views.get(extra).in_context,
        "S1 came back showing Context"
    );
    assert_eq!(app.views.get(extra).slots, app.context.count);
    assert_eq!(app.views.get(extra).flow.count, app.context.count);
    assert_eq!(app.views.get(wall).flow.count, app.wall_ids.len());
}

// New evidence reindexes every view once, without resetting an independent
// inspection position, and each view re-lays out at its own pane's width.
#[test]
fn a_session_update_reindexes_every_view_without_moving_its_position() {
    use crate::session::Ingestor;
    let first = br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"start"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":"checking"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x"}}
"#;
    let second =
        br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"end"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"y"}}
"#;
    let ingest = |batches: &[&[u8]]| {
        let mut reader =
            Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for batch in batches {
            reader.push(batch);
        }
        reader.finish()
    };
    let mut app = App::from_session(ingest(&[first]));
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let button = app
        .hits
        .mode_buttons
        .iter()
        .find(|(pane, _)| *pane == right)
        .unwrap()
        .1;
    click(&mut app, button);
    frame(&mut app, &mut terminal);

    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();
    assert!(app.views.get(right_view).in_context);
    let execution_id = app
        .views
        .get(left_view)
        .sel
        .map(|slot| app.wall_ids[slot].clone())
        .expect("the Execution view has a selection");
    let context_slot = app
        .views
        .get(right_view)
        .sel
        .expect("the Context view has a selection");
    let context_id = app.slot_id(right_view, context_slot);

    let updated = ingest(&[first, second]);
    let expected = (crate::execution::wall_order(&updated).len(), {
        let context = crate::context::Context::new(&updated);
        context.count
    });
    app.imported = Some(updated);
    app.sync_wall();

    assert_eq!(app.wall_ids.len(), expected.0);
    assert_eq!(app.context.count, expected.1);
    assert_eq!(app.views.get(left_view).slots, app.wall_ids.len());
    assert_eq!(app.views.get(right_view).slots, app.context.count);
    assert_eq!(
        app.views
            .get(left_view)
            .sel
            .map(|slot| app.wall_ids[slot].clone()),
        Some(execution_id),
        "the Execution view kept the activity it was inspecting"
    );
    assert_eq!(
        app.views
            .get(right_view)
            .sel
            .map(|slot| app.slot_id(right_view, slot)),
        Some(context_id),
        "the Context view kept the occurrence it was inspecting"
    );

    // Both views re-lay out for the pane that draws them, not for a shared width.
    frame(&mut app, &mut terminal);
    let body = |pane: PaneId| {
        app.hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == pane)
            .unwrap()
            .1
    };
    assert_ne!(body(left).width, body(right).width);
    assert_eq!(app.views.get(left_view).flow.width, body(left).width);
    assert_eq!(app.views.get(right_view).flow.width, body(right).width);
    assert_eq!(
        app.views.get(left_view).flow.count,
        app.views.get(left_view).slots
    );
    assert_eq!(
        app.views.get(right_view).flow.count,
        app.views.get(right_view).slots
    );
}

// The intended default for an unpinned Detail: the Session view input last reached.
#[test]
fn an_unpinned_detail_reads_the_session_view_input_last_reached() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let lower = app.layout.split(left, Dir::Vertical, 0.55).unwrap();
    app.set_kind_in(lower, Kind::Wall);
    app.layout.set_focus(lower);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let block_in = |app: &App, pane: PaneId, nth: usize| {
        let body = app
            .hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == pane)
            .unwrap()
            .1;
        app.hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .nth(nth)
            .unwrap()
            .1
    };

    let target = block_in(&app, lower, 1);
    click(&mut app, target);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, right).contains("Brick 1"));
    assert!(body_text(&app, &terminal, left).contains("Brick 1"));

    let upper = app.layout.split(lower, Dir::Horizontal, 0.4).unwrap();
    app.set_kind_in(upper, Kind::Wall);
    frame(&mut app, &mut terminal);
    let target = block_in(&app, upper, 0);
    click(&mut app, target);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, right).contains("Brick 0"));
    assert!(body_text(&app, &terminal, left).contains("Brick 0"));
    assert_eq!(app.detail_event_index(right), Some(0));
}

// Regression guard for the defect the first L4.0 port hit while building an
// Execution tile: geometry built for one mode was indexed against the other
// mode's projection. Both slot domains are asserted after every mode switch and
// at two widths, so a view whose flow outlives its projection fails here.
#[test]
fn drawn_tiles_index_the_projection_of_the_mode_they_draw() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    for (width, height) in [(140, 32), (72, 18)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        for _ in 0..2 {
            for size in [Size::Small, Size::Compact] {
                app.view_mut().size = size;
                app.invalidate_wall_geometry();
                frame(&mut app, &mut terminal);
                assert_eq!(app.view().flow.count, app.view().slots);
                for (slot, rect) in &app.hits.blocks {
                    if app.view().in_context {
                        assert!(*slot < app.context.count, "{width}x{height} ctx {slot}");
                    } else {
                        assert!(*slot < app.wall_ids.len(), "{width}x{height} exec {slot}");
                    }
                    assert!(rect.width > 0 && rect.height > 0);
                }
            }
            app.toggle_wall();
        }
    }
}

// ---- L4.0c: independent navigation and input routing ----

/// The wall body a pane drew: the rectangle its mouse events land in.
fn wall_body(app: &App, pane: PaneId) -> Rect {
    app.hits
        .wall_bodies
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, body)| *body)
        .unwrap_or_else(|| panic!("pane {pane} drew no Session wall"))
}

/// The slot and rectangle of the `nth` tile one pane drew, in draw order.
fn tile(app: &App, pane: PaneId, nth: usize) -> (usize, Rect) {
    let body = wall_body(app, pane);
    app.hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .nth(nth)
        .copied()
        .unwrap_or_else(|| panic!("pane {pane} drew no Session tile {nth}"))
}

fn wheel(app: &mut App, kind: MouseEventKind, pane: PaneId) {
    let body = wall_body(app, pane);
    mouse(app, kind, body.x + 1, body.y + 1);
}

fn shift_wheel(app: &mut App, kind: MouseEventKind, pane: PaneId) {
    let body = wall_body(app, pane);
    app.handle_mouse(
        MouseEvent {
            kind,
            column: body.x + 1,
            row: body.y + 1,
            modifiers: KeyModifiers::SHIFT,
        },
        2,
    );
}

fn mode_button(app: &App, pane: PaneId) -> Rect {
    app.hits
        .mode_buttons
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} drew no mode control"))
}

fn tab_rect(app: &App, pane: PaneId, kind: Kind) -> Rect {
    app.hits
        .tabs
        .iter()
        .find(|(tab, owner, _)| *tab == kind && *owner == pane)
        .map(|(_, _, rect)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} drew no {kind:?} tab"))
}

fn imported_session() -> crate::session::Session {
    crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap()
}

// Two visible Session panels: selection, scrolling and Follow each belong to the
// view of the pane that received the event, driven through real key and mouse
// dispatch and asserted on the rendered walls.
#[test]
fn two_session_panels_navigate_selection_scroll_and_follow_independently() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let (left_view, right_view) = (
        app.view_id(left, None).unwrap(),
        app.view_id(right, None).unwrap(),
    );
    assert_ne!(left_view, right_view);
    assert_eq!(app.views.get(left_view).sel, Some(0));
    assert_eq!(app.views.get(right_view).sel, Some(0));

    // A click selects in the pane under the pointer, and only there.
    let (slot, target) = tile(&app, right, 4);
    assert_ne!(slot, 0);
    click(&mut app, target);
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(right_view).sel, Some(slot));
    assert_eq!(app.views.get(left_view).sel, Some(0));

    // Arrow keys move the focused view one slot, leaving the other alone.
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(right_view).sel, Some(slot + 1));
    assert_eq!(app.views.get(left_view).sel, Some(0));

    // The wheel scrolls and drops Follow in the view it lands on.
    let scroll_before = app.views.get(right_view).scroll;
    wheel(&mut app, MouseEventKind::ScrollDown, right);
    wheel(&mut app, MouseEventKind::ScrollDown, right);
    frame(&mut app, &mut terminal);
    assert!(
        app.views.get(right_view).scroll > scroll_before,
        "the wheel did not scroll the pane it landed in"
    );
    assert!(!app.views.get(right_view).follow);
    assert_eq!(app.views.get(left_view).scroll, 0);
    assert_eq!(app.views.get(left_view).sel, Some(0));

    // Follow is per view: End engages it in one wall only.
    let lower = tile(&app, left, 2).1;
    click(&mut app, lower);
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(left_view).follow);
    assert!(!app.views.get(right_view).follow);
    let right_scroll = app.views.get(right_view).scroll;
    key(&mut app, KeyCode::Home);
    frame(&mut app, &mut terminal);
    assert!(!app.views.get(left_view).follow);
    assert_eq!(app.views.get(left_view).scroll, 0);
    assert_eq!(app.views.get(right_view).scroll, right_scroll);
}

// Two Session tabs inside one pane: keys act on the tab on display, and each tab
// comes back with the selection it had.
#[test]
fn two_session_tabs_in_one_panel_navigate_independently() {
    let mut app = app_with_events(6);
    let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
    frame(&mut app, &mut terminal);
    app.add_session_tab(0);
    frame(&mut app, &mut terminal);
    let wall_view = app.view_id(0, None).unwrap();
    let extra = app.view_id(0, Some(1)).unwrap();
    assert_eq!(app.kind_in(0), Kind::SessionTab(1));

    // S1 receives the keys; the pane's own Session tab keeps its position.
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(extra).sel, Some(1));
    assert_eq!(app.views.get(wall_view).sel, Some(0));

    // Switching to the Wall tab moves the keys to the Wall view.
    let wall_tab = tab_rect(&app, 0, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::Wall);
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(wall_view).sel, Some(1));
    assert_eq!(
        app.views.get(extra).sel,
        Some(1),
        "the hidden Session tab did not move"
    );

    // Coming back restores S1's own position, and keys act on it again.
    let extra_tab = tab_rect(&app, 0, Kind::SessionTab(1));
    click(&mut app, extra_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::SessionTab(1));
    assert_eq!(app.views.get(extra).sel, Some(1));
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(extra).sel, Some(2));
    assert_eq!(app.views.get(wall_view).sel, Some(1));
}

// Execution and Context in one frame, each navigating on its own: selection,
// horizontal pan and the Detail source all follow the receiving view.
#[test]
fn execution_and_context_panes_navigate_and_pan_independently() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let (left_view, right_view) = (
        app.view_id(left, None).unwrap(),
        app.view_id(right, None).unwrap(),
    );

    // The left pane is the Detail source after a click in its wall.
    let first = tile(&app, left, 1).1;
    click(&mut app, first);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(left_view));

    // The right pane switches itself to Context with its own mode control.
    let mode = mode_button(&app, right);
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(right_view).in_context);
    assert!(!app.views.get(left_view).in_context);

    // Context navigation happens in the Context pane only.
    let left_before = app.views.get(left_view).sel;
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(left_view).sel, left_before);
    assert_eq!(app.default_view_id(), Some(right_view));

    // A larger brick makes the Context row overflow its pane, so it can pan.
    key(&mut app, KeyCode::Char('t'));
    frame(&mut app, &mut terminal);
    let view = app.views.get(right_view);
    assert!(
        view.max_left() > 0,
        "longest {} per_row {}",
        view.flow.longest,
        view.flow.per_row
    );

    // Panning is input: the view it lands on becomes the Detail source.
    let left_tile = tile(&app, left, 1).1;
    click(&mut app, left_tile);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(left_view));
    shift_wheel(&mut app, MouseEventKind::ScrollLeft, right);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.default_view_id(),
        Some(right_view),
        "panning left the other view as the Detail source"
    );

    // Shift+wheel pans the Context view under the pointer, and only it.
    let context_slot = app.views.get(right_view).sel;
    shift_wheel(&mut app, MouseEventKind::ScrollRight, right);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(right_view).left > 0);
    assert!(app.views.get(right_view).context_panned);
    assert_eq!(app.views.get(right_view).sel, context_slot);
    assert_eq!(app.views.get(left_view).left, 0);
    assert_eq!(app.views.get(left_view).sel, left_before);
    assert_eq!(app.views.get(right_view).left_column(), {
        let left = app.views.get(right_view).left;
        assert!(left >= 3, "pan moved {left} occurrences");
        left
    });

    // A middle-button drag pans the same way and is input to that view too.
    let left_tile = tile(&app, left, 1).1;
    click(&mut app, left_tile);
    let body = wall_body(&app, right);
    let points = [(4, 2), (7, 2), (7, 2)];
    for (kind, (dx, dy)) in [
        (MouseEventKind::Down(MouseButton::Middle), points[0]),
        (MouseEventKind::Drag(MouseButton::Middle), points[1]),
        (MouseEventKind::Up(MouseButton::Middle), points[2]),
    ] {
        mouse(&mut app, kind, body.x + dx, body.y + dy);
    }
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.default_view_id(),
        Some(right_view),
        "a Context drag did not become the Detail source"
    );
    assert_eq!(app.views.get(left_view).left, 0);
}

// Brick size and Follow belong to one view; the other keeps its own.
#[test]
fn brick_size_and_follow_stay_per_view() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let (left_view, right_view) = (
        app.view_id(left, None).unwrap(),
        app.view_id(right, None).unwrap(),
    );
    let default_size = app.views.get(right_view).size;

    app.layout.set_focus(left);
    key(&mut app, KeyCode::Char('t'));
    frame(&mut app, &mut terminal);
    let sized = app.views.get(left_view).size;
    assert_ne!(sized, default_size);
    assert_eq!(app.views.get(right_view).size, default_size);
    assert_eq!(app.views.get(left_view).flow.size, sized);
    assert_eq!(app.views.get(right_view).flow.size, default_size);

    // The rendered walls show each view's own brick height.
    let heights = |pane: PaneId| {
        let body = wall_body(&app, pane);
        let mut seen: Vec<u16> = app
            .hits
            .blocks
            .iter()
            .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
            .map(|(_, rect)| rect.height)
            .collect();
        seen.sort_unstable();
        seen.dedup();
        seen
    };
    assert_eq!(heights(left), vec![sized.tile_h()]);
    assert_eq!(heights(right), vec![default_size.tile_h()]);

    // Follow ends up per view: one wall follows, the other stays parked.
    key(&mut app, KeyCode::End);
    app.layout.set_focus(right);
    key(&mut app, KeyCode::Home);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(left_view).follow);
    assert!(!app.views.get(right_view).follow);
    assert_eq!(app.views.get(right_view).scroll, 0);
}

// Everything a view decides about how it is shown and inspected. Two of these
// must be equal when only one view was rendered or navigated.
#[derive(Debug, PartialEq)]
struct Inspection {
    mode: bool,
    size: Size,
    other_size: Size,
    sel: Option<usize>,
    scroll: usize,
    follow: bool,
    left: usize,
    panned: bool,
    slots: usize,
    anchor: Option<(DetailId, usize)>,
    saved: Option<SavedWall>,
    reveal: bool,
    flow: (u16, usize, usize),
}

fn inspection(app: &App, id: SessionViewId) -> Inspection {
    let view = app.views.get(id);
    Inspection {
        mode: view.in_context,
        size: view.size,
        other_size: view.other_size,
        sel: view.sel,
        scroll: view.scroll,
        follow: view.follow,
        left: view.left,
        panned: view.context_panned,
        slots: view.slots,
        anchor: view.wall_anchor.clone(),
        saved: view.other_wall.as_ref().cloned(),
        reveal: view.reveal_mapped,
        flow: (view.flow.width, view.flow.count, view.flow.rows),
    }
}

/// Selection, scroll and Follow: what a view remembers about where it is.
fn position(app: &App, view: SessionViewId) -> (Option<usize>, usize, bool) {
    let view = app.views.get(view);
    (view.sel, view.scroll, view.follow)
}

/// A cell inside a pane's wall that no tile covers, so a click clears the
/// selection instead of picking a tile.
fn empty_cell(app: &App, pane: PaneId) -> (u16, u16) {
    let body = wall_body(app, pane);
    for y in body.top()..body.bottom() {
        for x in body.left()..body.right() {
            if !app
                .hits
                .blocks
                .iter()
                .any(|(_, rect)| rect.contains((x, y).into()))
            {
                return (x, y);
            }
        }
    }
    panic!("pane {pane} has no empty wall cell")
}

fn identity(app: &App, view: SessionViewId) -> Option<DetailId> {
    app.views
        .get(view)
        .sel
        .filter(|&slot| slot < app.views.get(view).slots)
        .map(|slot| app.slot_id(view, slot))
}

// Rendering and ingestion are passive: they may re-index every view, but they
// never move another view's inspection position or the Detail source.
#[test]
fn rendering_and_ingestion_leave_other_views_and_the_detail_source_alone() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    app.add_session_tab(left);
    let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
    frame(&mut app, &mut terminal);
    // S1 stays open but out of sight: the wall below is the pane's own Session tab.
    let wall_tab = tab_rect(&app, left, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(left), Kind::Wall);
    let left_view = app.view_id(left, None).unwrap();
    let extra = app.view_id(left, Some(1)).unwrap();
    let right_view = app.view_id(right, None).unwrap();

    // Three views with three different inspection states, all set by input.
    let (slot, rect) = tile(&app, left, 2);
    click(&mut app, rect);
    key(&mut app, KeyCode::Char('t'));
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    let mode = mode_button(&app, right);
    click(&mut app, mode);
    wheel(&mut app, MouseEventKind::ScrollDown, right);
    wheel(&mut app, MouseEventKind::ScrollDown, right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(right_view));
    let source = app.default_view_id();

    let before: Vec<(SessionViewId, Inspection)> = [left_view, extra, right_view]
        .into_iter()
        .map(|id| (id, inspection(&app, id)))
        .collect();
    assert!(before[0].1.sel.is_some() && before[2].1.mode);
    assert_ne!(before[0].1.size, before[2].1.size);
    assert!(before[0].1.follow && !before[2].1.follow);
    let _ = slot;

    // Two identical frames change nothing in any view, and keep the source.
    frame(&mut app, &mut terminal);
    frame(&mut app, &mut terminal);
    for (id, seen) in &before {
        assert_eq!(&inspection(&app, *id), seen, "rendering moved a view");
    }
    assert_eq!(app.default_view_id(), source, "rendering moved the source");
    assert!(app.detail_in_context());

    // Background ingestion re-indexes every view but keeps the source.
    let mut grown = app.imported.clone().unwrap();
    let mut reader =
        crate::session::Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    reader.push(
        br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"more"}}
"#,
    );
    let extra_session = reader.finish();
    grown.activities.extend(extra_session.activities);
    app.imported = Some(grown);
    app.sync_wall();
    assert_eq!(app.default_view_id(), source, "ingestion moved the source");
    assert!(app.detail_in_context());

    // A geometry refresh of one view is local: the others are untouched.
    let survivors: Vec<(SessionViewId, Inspection)> = [left_view, extra]
        .into_iter()
        .map(|id| (id, inspection(&app, id)))
        .collect();
    app.refresh_view_geometry(right_view);
    for (id, seen) in &survivors {
        assert_eq!(
            &inspection(&app, *id),
            seen,
            "geometry refresh reached a view"
        );
    }
    assert_eq!(app.default_view_id(), source);
}

// Each view's saved position for the other display mode survives the toggle.
#[test]
fn switching_display_mode_restores_each_views_saved_position() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();
    let right_before = inspection(&app, right_view);

    // Left parks its Execution wall above the end, with nothing selected, so the
    // saved position is exact rather than a subject mapped into the other mode.
    let empty = empty_cell(&app, left);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        empty.0,
        empty.1,
    );
    wheel(&mut app, MouseEventKind::ScrollDown, left);
    wheel(&mut app, MouseEventKind::ScrollDown, left);
    frame(&mut app, &mut terminal);
    let execution_position = position(&app, left_view);
    assert_eq!(execution_position.0, None);
    assert!(execution_position.1 > 0);
    assert!(!execution_position.2);

    // Context has a position of its own.
    let mode = mode_button(&app, left);
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(left_view).in_context);
    let context_empty = empty_cell(&app, left);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        context_empty.0,
        context_empty.1,
    );
    wheel(&mut app, MouseEventKind::ScrollDown, left);
    frame(&mut app, &mut terminal);
    let context_position = position(&app, left_view);
    assert_eq!(context_position.0, None);
    assert!(context_position.1 > 0);
    assert!(!context_position.2);

    // Execution comes back at the position it was left in.
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    assert!(!app.views.get(left_view).in_context);
    assert_eq!(position(&app, left_view), execution_position);

    // Context comes back at its own position.
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(left_view).in_context);
    assert_eq!(position(&app, left_view), context_position);

    // None of that reached the other pane.
    assert_eq!(inspection(&app, right_view), right_before);
}

// Panel widths, a divider drag and panel zoom each re-flow their own view.
#[test]
fn resizing_and_zoom_keep_each_views_geometry_and_position() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();

    let left_rect = tile(&app, left, 2).1;
    click(&mut app, left_rect);
    let right_rect = tile(&app, right, 6).1;
    click(&mut app, right_rect);
    frame(&mut app, &mut terminal);
    let left_subject = identity(&app, left_view).unwrap();
    let right_subject = identity(&app, right_view).unwrap();
    let widths = (wall_body(&app, left).width, wall_body(&app, right).width);

    // Dragging the divider widens the left pane.
    let divider = app.hits.dividers[0].line;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        divider.x,
        divider.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        divider.x + 10,
        divider.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        divider.x + 10,
        divider.y,
    );
    frame(&mut app, &mut terminal);
    assert!(wall_body(&app, left).width > widths.0);
    assert_eq!(
        app.views.get(left_view).flow.width,
        wall_body(&app, left).width
    );
    assert_eq!(
        app.views.get(right_view).flow.width,
        wall_body(&app, right).width
    );
    assert_eq!(identity(&app, left_view).unwrap(), left_subject);
    assert_eq!(identity(&app, right_view).unwrap(), right_subject);

    // Zoom re-flows the focused pane at the full width without touching the other.
    let hidden = inspection(&app, left_view);
    app.layout.set_focus(right);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(right));
    assert!(wall_body(&app, right).width > widths.1);
    assert_eq!(
        app.views.get(right_view).flow.width,
        wall_body(&app, right).width
    );
    assert_eq!(inspection(&app, left_view), hidden);

    // Leaving zoom restores both widths and both positions.
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), None);
    assert_eq!(
        app.views.get(left_view).flow.width,
        wall_body(&app, left).width
    );
    assert_eq!(
        app.views.get(right_view).flow.width,
        wall_body(&app, right).width
    );
    assert_eq!(identity(&app, left_view).unwrap(), left_subject);
    assert_eq!(identity(&app, right_view).unwrap(), right_subject);
}

#[test]
fn closing_and_reopening_a_session_tab_leaves_surviving_views_alone() {
    let mut app = App::from_session(imported_session());
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.add_session_tab(0);
    frame(&mut app, &mut terminal);
    let wall_view = app.view_id(0, None).unwrap();
    let extra = app.view_id(0, Some(1)).unwrap();

    // S1 inspects Context while the pane's own Session tab stays in Execution.
    let mode = mode_button(&app, 0);
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    let context_rect = tile(&app, 0, 3).1;
    click(&mut app, context_rect);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(extra).in_context);
    let wall_before = inspection(&app, wall_view);
    assert!(!wall_before.mode);

    // Alt+W closes S1 and takes its view with it.
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    frame(&mut app, &mut terminal);
    assert!(!app.views.contains(extra));
    assert_eq!(inspection(&app, wall_view), wall_before);

    // Reopening gives a fresh view; identities are never reused and the
    // surviving view keeps its position.
    app.add_session_tab(0);
    frame(&mut app, &mut terminal);
    let reopened = app.view_id(0, Some(1)).unwrap();
    assert_ne!(reopened, extra);
    assert!(!app.views.get(reopened).in_context);
    assert_eq!(inspection(&app, wall_view), wall_before);
}

// Pinned and Live keep their own subject while Session input moves elsewhere.
#[test]
fn pinned_and_live_details_ignore_input_in_another_session_view() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();

    // An unpinned Detail reads the Session view input last reached.
    let (first_slot, first) = tile(&app, left, 1);
    click(&mut app, first);
    frame(&mut app, &mut terminal);
    let first_id = app.slot_id(left_view, first_slot);
    assert_eq!(app.detail_id(right), Some(first_id.clone()));

    // Pinning keeps it while the wall moves on.
    let detail_body = app
        .hits
        .bodies
        .iter()
        .find(|(pane, _, _)| *pane == right)
        .unwrap()
        .2;
    click(&mut app, Rect::new(detail_body.x + 1, detail_body.y, 1, 1));
    key(&mut app, KeyCode::Char('p'));
    frame(&mut app, &mut terminal);
    assert_eq!(app.details[&right].pinned, Some(first_id.clone()));
    let (second_slot, second) = tile(&app, left, 3);
    click(&mut app, second);
    frame(&mut app, &mut terminal);
    let moved_to = app.slot_id(left_view, second_slot);
    assert_ne!(moved_to, first_id);
    assert_eq!(app.detail_id(right), Some(first_id));

    // Live reads the shared newest activity, whatever the Session input does.
    // The Live control only draws for a recording, so this drives the same
    // handler its button calls.
    app.toggle_live(right);
    frame(&mut app, &mut terminal);
    let live = app.live_id.clone();
    assert_eq!(app.detail_id(right), live);
    let third_rect = tile(&app, left, 0).1;
    click(&mut app, third_rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_id(right), live);
}

// The demo's System pane owns a hidden Session tab. Typing there must reveal the
// question in the Session view the workspace is showing, not in the hidden one.
#[test]
fn typing_a_prompt_reveals_the_question_in_the_visible_session_view() {
    let mut app = App::new();
    let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
    app.open_prompt_workspace();
    frame(&mut app, &mut terminal);
    let system = app
        .kinds
        .iter()
        .find(|(_, kind)| matches!(kind, Kind::System))
        .map(|(pane, _)| *pane)
        .expect("the demo prompt workspace has a System pane");
    let wall_view = app.view_id(0, None).unwrap();
    let system_view = app
        .session_view(system)
        .expect("the System pane keeps its own Session tab");

    app.layout.set_focus(system);
    app.handle_paste("Explain this change");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
    frame(&mut app, &mut terminal);
    assert!(app.session_started);
    let question = app.events().len() - 1;
    assert_eq!(app.views.get(wall_view).sel, Some(question));
    assert!(app.views.get(wall_view).follow);
    assert_eq!(
        app.views.get(system_view).sel,
        None,
        "the hidden Session tab absorbed the reveal"
    );
}

// ---- L4.0d: shared updates, playback and Detail linking ----

fn recording(name: &str) -> App {
    App::load_recording("codex", &std::path::Path::new("tests/fixtures").join(name)).unwrap()
}

/// Advance the one shared playback clock to `target`, delivering every batch due by
/// then. Bounded batches mean one call may not carry the whole prefix.
fn play_to(app: &mut App, target: Instant) {
    for _ in 0..64 {
        let before = app.wall_ids.len();
        app.advance_playback(target);
        if app.wall_ids.len() == before {
            break;
        }
    }
}

/// The slots one pane drew tiles for, in draw order.
fn drawn_slots(app: &App, pane: PaneId) -> Vec<usize> {
    let body = wall_body(app, pane);
    app.hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .map(|(slot, _)| *slot)
        .collect()
}

fn playback_button(app: &App, action: PlaybackAction) -> Rect {
    app.hits
        .playback_buttons
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("no {action:?} transport control"))
}

// Two walls select the same activity. One shows it at the top; the other has been
// wheeled away from it. Drawing the first wall must not scroll the second: the
// question "is the selection visible?" has to be asked of the view that is drawn.
#[test]
fn a_parked_wall_keeps_its_selection_out_of_view_when_the_other_wall_draws_it() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();

    let (slot, rect) = tile(&app, left, 3);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(
        identity(&app, left_view),
        Some(app.slot_id(left_view, slot))
    );

    let (same, rect) = tile(&app, right, 3);
    assert_eq!(same, slot, "both walls index the same projection");
    click(&mut app, rect);
    for _ in 0..6 {
        wheel(&mut app, MouseEventKind::ScrollDown, right);
    }
    frame(&mut app, &mut terminal);
    let parked = position(&app, right_view);
    assert_eq!(parked.0, Some(slot));
    assert!(
        parked.1 > 0,
        "the wheel parked the right wall below the top"
    );
    assert!(!parked.2);
    assert!(
        !drawn_slots(&app, right).contains(&slot),
        "the parked wall scrolled away from its selection"
    );

    frame(&mut app, &mut terminal);
    frame(&mut app, &mut terminal);
    assert_eq!(
        position(&app, right_view),
        parked,
        "drawing the other wall pulled the parked selection back into view"
    );
    assert_eq!(position(&app, left_view), (Some(slot), 0, false));
}

// Resizing re-flows both walls. A wall that was wheeled away from its own selection
// must not be pulled back to it because the other wall happens to show that slot.
#[test]
fn a_resize_never_pulls_a_parked_selection_into_view() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let right_view = app.view_id(right, None).unwrap();

    // The left wall shows the top of the projection, including the slot the right
    // wall will select.
    let (slot, rect) = tile(&app, right, 4);
    click(&mut app, rect);
    for _ in 0..6 {
        wheel(&mut app, MouseEventKind::ScrollDown, right);
    }
    frame(&mut app, &mut terminal);
    assert_eq!(position(&app, right_view).0, Some(slot));
    assert!(!position(&app, right_view).2);
    assert!(
        drawn_slots(&app, left).contains(&slot),
        "the other wall draws the parked wall's selection"
    );
    assert!(!drawn_slots(&app, right).contains(&slot));

    // Dragging the divider re-flows both walls at new widths.
    let divider = app.hits.dividers[0].line;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        divider.x,
        divider.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        divider.x - 8,
        divider.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        divider.x - 8,
        divider.y,
    );
    frame(&mut app, &mut terminal);
    frame(&mut app, &mut terminal);
    assert_eq!(
        position(&app, right_view).0,
        Some(slot),
        "the parked wall lost its selection"
    );
    assert!(
        !drawn_slots(&app, right).contains(&slot),
        "resizing pulled the parked selection back into view"
    );
}

// A playing recording reaches every open view, including a tab that is not on
// display, and only the wall that follows advances with it.
#[test]
fn a_playing_recording_reaches_every_view_and_only_following_walls_advance() {
    for width in [120u16, 88] {
        let mut app = recording("codex.jsonl");
        let (left, right) = two_panes(&mut app, Kind::Wall);
        app.add_session_tab(left);
        let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
        frame(&mut app, &mut terminal);
        let wall_tab = tab_rect(&app, left, Kind::Wall);
        click(&mut app, wall_tab);
        frame(&mut app, &mut terminal);
        assert_eq!(app.kind_in(left), Kind::Wall);
        let parked = app.view_id(left, None).unwrap();
        let hidden = app.view_id(left, Some(1)).unwrap();
        let following = app.view_id(right, None).unwrap();
        assert_ne!(parked, hidden);
        let full = app.wall_ids.len();
        assert!(full > 0);

        // The recording opens at its end, so Toggle restarts it from zero.
        let t = Instant::now();
        app.control_at(PlaybackAction::Toggle, t);
        assert!(app.playback.as_ref().unwrap().playing());
        play_to(&mut app, t + Duration::from_secs(5));
        frame(&mut app, &mut terminal);
        let early = app.wall_ids.len();
        assert!(early > 0 && early < full);

        // Park the left wall at the top; let the right one follow the newest rows.
        app.layout.set_focus(left);
        let (subject_slot, rect) = tile(&app, left, 0);
        click(&mut app, rect);
        key(&mut app, KeyCode::Home);
        frame(&mut app, &mut terminal);
        let parked_before = position(&app, parked);
        let hidden_before = (
            app.views.get(hidden).sel,
            app.views.get(hidden).scroll,
            app.views.get(hidden).follow,
        );
        // Restarting playback drops the geometry cache too; a tab that is out of
        // sight is never laid out again, so it must stay empty.
        let hidden_geometry = app.views.get(hidden).flow.width;
        let subject = app.slot_id(parked, subject_slot);
        app.layout.set_focus(right);
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        assert!(app.views.get(following).follow);

        for at in [10u64, 20, 40, 80] {
            play_to(&mut app, t + Duration::from_secs(at));
            frame(&mut app, &mut terminal);
            let slots = app.wall_ids.len();
            assert!(slots > early, "{width}: no new data arrived at {at}s");
            for view in [parked, following, hidden] {
                assert_eq!(
                    app.views.get(view).slots,
                    slots,
                    "{width}: a view missed new data at {at}s"
                );
            }
            // The hidden tab was reindexed without being laid out or moved.
            assert_eq!(
                app.views.get(hidden).flow.width,
                hidden_geometry,
                "{width}: the hidden Session tab was laid out at {at}s"
            );
            assert_eq!(hidden_geometry, 0);
            assert_eq!(
                (
                    app.views.get(hidden).sel,
                    app.views.get(hidden).scroll,
                    app.views.get(hidden).follow,
                ),
                hidden_before,
                "{width}: the hidden Session tab lost its inspection state at {at}s"
            );
            // The parked wall inspects the same activity from the same place.
            assert_eq!(app.views.get(parked).sel, parked_before.0);
            assert_eq!(app.slot_id(parked, subject_slot), subject);
            assert_eq!(
                (app.views.get(parked).scroll, app.views.get(parked).follow,),
                (parked_before.1, parked_before.2),
                "{width}: the parked wall moved at {at}s"
            );
            // The following wall advances with the recording.
            let view = app.views.get(following);
            let window_h = view.wall_window_h(app.window_rows, wall_body(&app, right).height);
            assert_eq!(view.scroll_rows(window_h), view.max_scroll(window_h));
            assert!(
                drawn_slots(&app, right).contains(&(slots - 1)),
                "{width}: the follower did not reach the newest activity at {at}s"
            );
            assert_eq!(
                app.default_view_id(),
                Some(following),
                "{width}: background ingestion moved the Detail source"
            );
        }
    }
}

// Execution and Context views — one visible, one in a hidden tab — each track their
// own domain of the one shared projection while the recording plays.
#[test]
fn execution_and_context_views_track_their_own_projections_during_playback() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(130, 32)).unwrap();
    frame(&mut app, &mut terminal);
    let execution = app.view_id(left, None).unwrap();
    let context = app.view_id(right, None).unwrap();
    let mode = mode_button(&app, right);
    click(&mut app, mode);
    app.add_session_tab(left);
    frame(&mut app, &mut terminal);
    let hidden = app.view_id(left, Some(1)).unwrap();
    let mode = mode_button(&app, left);
    click(&mut app, mode);
    let wall_tab = tab_rect(&app, left, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(left), Kind::Wall);
    assert!(app.views.get(hidden).in_context);
    assert!(app.views.get(context).in_context);
    assert!(!app.views.get(execution).in_context);
    // The toggle cleared this view's geometry and it has not been drawn since.
    let drawn_width = app.views.get(hidden).flow.width;
    assert_eq!(drawn_width, 0);

    // Restarting playback drops every view's inspection position. The first
    // occurrences then give every view slot 0, which is the position that must
    // survive each later arrival.
    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    play_to(&mut app, t + Duration::from_secs(10));
    frame(&mut app, &mut terminal);
    let hidden_before = (
        app.views.get(hidden).sel.map(|i| app.slot_id(hidden, i)),
        app.views.get(hidden).scroll,
        app.views.get(hidden).left,
    );
    assert!(
        hidden_before.0.is_some(),
        "the Context view has no position"
    );
    let mut widened = false;
    for at in [20u64, 40, 80] {
        play_to(&mut app, t + Duration::from_secs(at));
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.views.get(execution).slots,
            app.wall_ids.len(),
            "{at}s: the Execution view missed new activities"
        );
        assert_eq!(
            app.views.get(context).slots,
            app.context.count,
            "{at}s: the Context view missed new occurrences"
        );
        assert_eq!(
            app.views.get(hidden).slots,
            app.context.count,
            "{at}s: the hidden Context view missed new occurrences"
        );
        assert_eq!(app.views.get(execution).flow.count, app.wall_ids.len());
        assert_eq!(app.views.get(context).flow.count, app.context.count);
        assert_eq!(
            app.views.get(hidden).flow.width,
            drawn_width,
            "{at}s: the hidden Context view was laid out"
        );
        assert_eq!(
            (
                app.views.get(hidden).sel.map(|i| app.slot_id(hidden, i)),
                app.views.get(hidden).scroll,
                app.views.get(hidden).left,
            ),
            hidden_before,
            "{at}s: the hidden Context view lost its inspection state"
        );
        let blocks = drawn_slots(&app, right);
        assert!(blocks.iter().all(|slot| *slot < app.context.count));
        widened |= blocks.iter().any(|slot| *slot >= app.wall_ids.len());
    }
    assert!(
        widened,
        "the Context view never indexed its own, wider domain"
    );
}

// Playback ingestion and passive rendering leave the unpinned Detail source and its
// subject alone; Live reads the newest recorded activity whatever the wall inspects.
#[test]
fn playback_and_rendering_never_move_the_detail_source_and_live_tracks_the_recording() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
    frame(&mut app, &mut terminal);
    let wall = app.view_id(left, None).unwrap();

    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    play_to(&mut app, t + Duration::from_secs(5));
    frame(&mut app, &mut terminal);
    // The user picks an activity once playback is running.
    let (slot, rect) = tile(&app, left, 2);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(wall));
    let subject = app.slot_id(wall, slot);
    assert_eq!(app.detail_id(right), Some(subject.clone()));
    assert_eq!(app.details[&right].viewport.event, Some(subject.clone()));

    for at in [10u64, 20, 40] {
        play_to(&mut app, t + Duration::from_secs(at));
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.default_view_id(),
            Some(wall),
            "{at}s: ingestion moved the Detail source"
        );
        assert_eq!(app.views.get(wall).sel, Some(slot));
        assert_eq!(app.detail_id(right), Some(subject.clone()));
        assert_eq!(app.details[&right].viewport.event, Some(subject.clone()));
    }

    // Transport clicks are playback input, not Session input.
    let toggle = playback_button(&app, PlaybackAction::Toggle);
    click(&mut app, toggle);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.default_view_id(),
        Some(wall),
        "a transport click moved the source"
    );

    // Live reads the shared newest activity: it follows the projection as it grows,
    // and neither the wall selection nor the Detail source steers it.
    app.toggle_live(right);
    frame(&mut app, &mut terminal);
    let first_live = app
        .live_id
        .clone()
        .expect("the recording has a live activity");
    assert_eq!(app.detail_id(right), Some(first_live.clone()));
    for at in [60u64, 120, 200] {
        play_to(&mut app, t + Duration::from_secs(at));
        frame(&mut app, &mut terminal);
        let live = app.live_id.clone().expect("a live activity exists");
        let DetailId::Imported(id) = &live else {
            panic!("a recording's Live subject is an activity");
        };
        assert!(
            app.wall_ids.contains(id),
            "{at}s: Live named an activity the recording had not revealed"
        );
        assert_eq!(app.detail_id(right), Some(live));
        let (other_slot, rect) = tile(&app, left, 1);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.views.get(wall).sel, Some(other_slot));
        assert_eq!(
            app.detail_id(right),
            Some(app.live_id.clone().unwrap()),
            "{at}s: the wall selection steered Live"
        );
        assert_eq!(app.default_view_id(), Some(wall));
    }
}

/// The rectangle one pane drew for a specific slot.
fn block_for(app: &App, pane: PaneId, slot: usize) -> Rect {
    let body = wall_body(app, pane);
    app.hits
        .blocks
        .iter()
        .find(|(s, rect)| *s == slot && body.contains((rect.x, rect.y).into()))
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} did not draw slot {slot}"))
}

// The unpinned Detail takes both its subject and its presentation from the Session
// view that received the last input, so switching the source switches both.
#[test]
fn switching_the_source_between_views_switches_the_details_mode_and_subject() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let detail = app.layout.split(right, Dir::Vertical, 0.45).unwrap();
    app.set_kind_in(detail, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();

    // Execution: a tile in the left wall.
    let (slot, rect) = tile(&app, left, 2);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    let execution = app.slot_id(left_view, slot);
    assert_eq!(app.default_view_id(), Some(left_view));
    assert_eq!(app.detail_id(detail), Some(execution.clone()));
    assert!(!app.detail_in_context());
    assert!(app.detail_input(detail).is_none());
    let execution_text = body_text(&app, &terminal, detail);

    // Context: a round dot in the right wall.
    let mode = mode_button(&app, right);
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    let dot = app.context.rows[0].dot;
    let rect = block_for(&app, right, dot);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    let round = app.slot_id(right_view, dot);
    assert_eq!(app.default_view_id(), Some(right_view));
    assert_eq!(app.detail_id(detail), Some(round.clone()));
    assert!(app.detail_in_context());
    assert_ne!(round, execution);
    assert!(app.detail_input(detail).is_none());
    assert_eq!(
        app.detail_event_index(detail),
        app.wall_ids.iter().position(|id| Some(id)
            == match &round {
                DetailId::Imported(id) => Some(id),
                _ => None,
            })
    );
    let round_text = body_text(&app, &terminal, detail);
    assert_ne!(
        round_text, execution_text,
        "the Detail kept the Execution presentation"
    );

    // Context input: the same wall, a different kind of subject.
    let start = app
        .context
        .rows
        .iter()
        .find(|row| row.start != row.dot)
        .expect("the recording has a round with inputs")
        .start;
    let rect = block_for(&app, right, start);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    let input = app
        .detail_id(detail)
        .expect("the selected input is the subject");
    assert!(matches!(input, DetailId::Input { .. }), "{input:?}");
    assert_eq!(input, app.slot_id(right_view, start));
    assert!(app.detail_input(detail).is_some());
    assert!(app.detail_in_context());
    assert_eq!(app.default_view_id(), Some(right_view));

    // Back to Execution: presentation and subject follow the click again.
    let (slot, rect) = tile(&app, left, 4);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(left_view));
    assert!(!app.detail_in_context());
    assert_eq!(app.detail_id(detail), Some(app.slot_id(left_view, slot)));
    assert_ne!(app.detail_id(detail), Some(round.clone()));
}

// A pinned Detail keeps its own subject while the Session input moves between views,
// and waits for that identity through a seek that has not revealed it yet.
#[test]
fn a_pinned_detail_keeps_its_identity_across_sources_and_seeks() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
    frame(&mut app, &mut terminal);
    let wall = app.view_id(left, None).unwrap();
    app.add_session_tab(left);
    frame(&mut app, &mut terminal);
    let extra = app.view_id(left, Some(1)).unwrap();
    let wall_tab = tab_rect(&app, left, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);

    // Pin an activity near the end of the recording.
    let last = app.wall_ids.len() - 3;
    app.views.get_mut(wall).sel = Some(last);
    frame(&mut app, &mut terminal);
    let pinned = app
        .detail_id(right)
        .expect("the wall selection is the subject");
    let pin_button = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == right)
        .unwrap()
        .1;
    click(&mut app, pin_button);
    frame(&mut app, &mut terminal);
    assert_eq!(app.details[&right].pinned, Some(pinned.clone()));
    assert!(!app.details[&right].live);

    // Moving the Session input to the other tab does not move the pin.
    let extra_tab = tab_rect(&app, left, Kind::SessionTab(1));
    click(&mut app, extra_tab);
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(extra));
    assert_eq!(app.detail_id(right), Some(pinned.clone()));
    assert!(app.detail_in_context() == app.views.get(extra).in_context);

    // A seek that has not revealed the pinned activity waits for it.
    app.seek(Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    assert_eq!(app.details[&right].pinned, Some(pinned.clone()));
    assert_eq!(app.detail_id(right), None);
    assert!(body_text(&app, &terminal, right).contains("Waiting for pinned item"));
    assert_eq!(
        app.default_view_id(),
        Some(extra),
        "the seek moved the source"
    );

    // Seeking forward restores it by identity, not by slot.
    app.seek(Duration::MAX);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_id(right), Some(pinned.clone()));
    assert!(!body_text(&app, &terminal, right).contains("Waiting for pinned item"));
    assert_eq!(app.default_view_id(), Some(extra));
}

// Seeking with several independent views: a revealed subject keeps its identity, a
// dead one is clamped into the revealed prefix, and nothing is ever left out of
// bounds. The single shared clock is what every view reads.
#[test]
fn seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
    frame(&mut app, &mut terminal);
    let execution = app.view_id(left, None).unwrap();
    let context = app.view_id(right, None).unwrap();
    let mode = mode_button(&app, right);
    click(&mut app, mode);
    frame(&mut app, &mut terminal);

    // Late subjects, chosen through the walls after following to the end.
    app.layout.set_focus(left);
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    let body = wall_body(&app, left);
    let last_execution = app
        .hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .map(|(slot, _)| *slot)
        .next_back()
        .unwrap();
    let rect = block_for(&app, left, last_execution);
    click(&mut app, rect);
    app.layout.set_focus(right);
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    let body = wall_body(&app, right);
    let last_context = app
        .hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .map(|(slot, _)| *slot)
        .next_back()
        .unwrap();
    let rect = block_for(&app, right, last_context);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    let late_execution = app.slot_id(execution, app.views.get(execution).sel.unwrap());
    let late_context = app.slot_id(context, app.views.get(context).sel.unwrap());

    // Backwards past both subjects: nothing survives, nothing panics.
    app.seek(Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    for view in [execution, context] {
        let seen = app.views.get(view);
        assert_eq!(seen.slots, app.slots(seen));
        assert!(
            seen.sel.is_none_or(|slot| slot < seen.slots),
            "a seek left a selection out of bounds"
        );
        assert_eq!(seen.flow.count, seen.slots);
    }
    // The dead selection falls back to the last revealed slot, not to the old subject.
    assert_eq!(
        app.views.get(execution).sel,
        Some(app.views.get(execution).slots - 1)
    );
    let clamped = app.slot_id(execution, app.views.get(execution).sel.unwrap());
    assert_ne!(clamped, late_execution, "a dead subject came back");
    assert!(app
        .views
        .get(context)
        .sel
        .is_none_or(|slot| slot < app.views.get(context).slots));

    // Forward again: the clamped subject is preserved by identity; the old one is not
    // restored by a manual selection (only a pin waits for its subject).
    app.seek(Duration::MAX);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.views
            .get(execution)
            .sel
            .map(|i| app.slot_id(execution, i)),
        Some(clamped.clone())
    );
    assert_ne!(
        app.views
            .get(execution)
            .sel
            .map(|i| app.slot_id(execution, i)),
        Some(late_execution)
    );
    assert!(app
        .views
        .get(context)
        .sel
        .is_none_or(|slot| slot < app.views.get(context).slots));
    assert_ne!(
        app.views.get(context).sel.map(|i| app.slot_id(context, i)),
        Some(late_context),
        "a dead occurrence came back"
    );

    // Empty recording: no selection anywhere until activities arrive again.
    app.seek(Duration::ZERO);
    frame(&mut app, &mut terminal);
    assert_eq!(app.wall_ids.len(), 0);
    for view in [execution, context] {
        assert_eq!(app.views.get(view).sel, None);
        assert_eq!(app.views.get(view).slots, 0);
        assert_eq!(app.views.get(view).scroll, 0);
    }
    app.seek(Duration::from_secs(1));
    frame(&mut app, &mut terminal);
    for view in [execution, context] {
        let seen = app.views.get(view);
        if app.slots(seen) > 0 {
            assert_eq!(seen.sel, Some(0), "the revealed activity was not selected");
        } else {
            assert_eq!(seen.sel, None, "an empty wall selected a slot");
        }
    }
}

// Playing to a time and seeking to it install the same projection in every view: one
// playback clock, one session, no per-view copy.
#[test]
fn playing_and_seeking_deliver_the_same_projection_to_every_view() {
    let mut played = recording("codex.jsonl");
    let mut sought = recording("codex.jsonl");
    for app in [&mut played, &mut sought] {
        let (_left, right) = two_panes(app, Kind::Wall);
        let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
        frame(app, &mut terminal);
        let mode = mode_button(app, right);
        click(app, mode);
        frame(app, &mut terminal);
        assert!(app
            .view_id(right, None)
            .is_some_and(|id| app.views.get(id).in_context));
    }
    let t = Instant::now();
    for app in [&mut played, &mut sought] {
        app.control_at(PlaybackAction::Toggle, t);
    }
    play_to(&mut played, t + Duration::from_secs(40));
    sought.seek(Duration::from_secs(40));
    assert_eq!(
        played.playback.as_ref().unwrap().elapsed(),
        Duration::from_secs(40)
    );
    assert_eq!(
        sought.playback.as_ref().unwrap().elapsed(),
        Duration::from_secs(40)
    );
    assert_eq!(played.wall_ids, sought.wall_ids);
    assert_eq!(played.context.count, sought.context.count);
    assert_eq!(played.context.references, sought.context.references);
    assert_eq!(played.live_id, sought.live_id);
    for (a, b) in [
        (
            played.view_id(0, None).unwrap(),
            sought.view_id(0, None).unwrap(),
        ),
        (
            played.view_id(1, None).unwrap(),
            sought.view_id(1, None).unwrap(),
        ),
    ] {
        let (left, right) = (played.views.get(a), sought.views.get(b));
        assert_eq!(left.slots, right.slots);
        assert_eq!(left.in_context, right.in_context);
        assert_eq!(left.sel, right.sel);
        assert_eq!(left.scroll, right.scroll);
        assert_eq!(left.follow, right.follow);
    }
    assert_eq!(played.views.len(), 2);
    assert_eq!(sought.views.len(), 2);
}

// Restart, seek and a replaced session reset different things. Restart drops every
// view's inspection position; completion keeps it; a new session starts fresh views.
#[test]
fn restart_completion_and_replacement_have_distinct_reset_rules() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(150, 34)).unwrap();
    frame(&mut app, &mut terminal);
    let execution = app.view_id(left, None).unwrap();
    let context = app.view_id(right, None).unwrap();
    let mode = mode_button(&app, right);
    click(&mut app, mode);
    app.layout.set_focus(left);
    key(&mut app, KeyCode::Char('t'));
    frame(&mut app, &mut terminal);
    let execution_size = app.views.get(execution).size;
    let context_size = app.views.get(context).size;
    assert_ne!(execution_size, context_size);

    // Start playback, then give both views an inspection position to lose.
    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    play_to(&mut app, t + Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    let body = wall_body(&app, left);
    let first = app
        .hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .map(|(slot, _)| *slot)
        .next()
        .unwrap();
    let rect = block_for(&app, left, first);
    click(&mut app, rect);
    key(&mut app, KeyCode::Home);
    app.layout.set_focus(right);
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    assert!(app.views.get(context).follow);
    assert_eq!(app.views.get(execution).sel, Some(first));
    assert_eq!(app.views.get(execution).scroll, 0);

    // Completion keeps every view's position and stops the clock.
    play_to(&mut app, t + Duration::from_secs(3600));
    frame(&mut app, &mut terminal);
    assert!(!app.playback.as_ref().unwrap().playing());
    assert!(app.snapshot().is_some());
    assert_eq!(app.views.get(execution).sel, Some(first));
    assert_eq!(app.views.get(execution).scroll, 0);
    assert!(!app.views.get(execution).follow);
    assert!(app.views.get(context).follow);
    assert_eq!(
        app.views.get(execution).slots,
        app.wall_ids.len(),
        "completion left a view short of the recording"
    );

    // Restarting drops inspection in every view, keeps appearance and the pins.
    // Asserted before the next draw, which legitimately rebuilds geometry.
    app.control_at(PlaybackAction::Toggle, t + Duration::from_secs(3601));
    assert!(app.playback.as_ref().unwrap().playing());
    for view in [execution, context] {
        let seen = app.views.get(view);
        assert!(seen.sel.is_none_or(|slot| slot < seen.slots));
        assert_eq!(seen.scroll, 0, "restart kept a scroll position");
        assert!(!seen.follow, "restart kept Follow");
        assert_eq!(seen.left, 0, "restart kept a horizontal pan");
        assert!(!seen.context_panned);
        assert!(
            seen.other_wall.is_none(),
            "restart kept a saved mode position"
        );
        assert!(seen.wall_anchor.is_none());
        assert_eq!(seen.flow.width, 0, "restart kept geometry");
    }
    frame(&mut app, &mut terminal);
    assert_eq!(app.views.get(execution).size, execution_size);
    assert_eq!(app.views.get(context).size, context_size);
    assert!(!app.views.get(execution).in_context);
    assert!(app.views.get(context).in_context);
    assert!(app.wall_ids.len() < 8);

    // Seeking within the same recording keeps Follow and size; only positions move.
    app.seek(Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    assert!(app.wall_ids.len() > 8);
    assert_eq!(app.views.get(execution).size, execution_size);
    for view in [execution, context] {
        let seen = app.views.get(view);
        assert!(seen.sel.is_none_or(|slot| slot < seen.slots));
        assert_eq!(seen.flow.count, seen.slots);
    }

    // A replaced session starts from fresh views, not from the old inspection state.
    let fresh = App::from_session(imported_session());
    assert_eq!(fresh.views.len(), 1);
    let only = fresh.view_id(0, None).unwrap();
    assert_eq!(fresh.default_view_id(), Some(only));
    assert_eq!(fresh.views.get(only).sel, Some(0));
    assert!(!fresh.views.get(only).follow);
    assert!(fresh.views.get(only).other_wall.is_none());
    assert_eq!(fresh.session_focus, None);
    let demo = App::new();
    let only = demo.view_id(0, None).unwrap();
    assert_eq!(demo.views.get(only).sel, None);
    assert!(demo.views.get(only).follow);
}

// Restarting the stream itself (`r`, or the `s` mode switch) is the same reset as a
// recording restart: positions that name the previous session's slots go, while the
// display mode and brick size stay. Follow stays on because a live stream should
// track the new one.
#[test]
fn restarting_the_demo_stream_drops_positions_that_name_the_old_session() {
    let mut app = app_with_events(4);
    let stale = DetailId::Demo(1);
    {
        let view = app.view_mut();
        view.in_context = true;
        view.size = Size::Large;
        view.left = 6;
        view.context_panned = true;
        view.other_wall = Some(SavedWall {
            selected: Some(stale.clone()),
            anchor: Some((stale.clone(), 2)),
            scroll: 4,
            follow: false,
        });
        view.wall_anchor = Some((stale, 3));
        view.reveal_mapped = true;
    }

    app.restart_session(Mode::Live);

    let view = app.view();
    assert!(view.in_context, "the restart changed the display mode");
    assert_eq!(view.size, Size::Large, "the restart changed the brick size");
    assert_eq!(view.left, 0, "a Context pan survived the restart");
    assert!(!view.context_panned);
    assert!(
        view.other_wall.is_none(),
        "a saved mode position survived the restart"
    );
    assert!(view.wall_anchor.is_none());
    assert!(!view.reveal_mapped);
    assert!(view.sel.is_none());
    assert!(view.follow, "a live stream should follow after a restart");
}

// The source can disappear under an unpinned Detail. The fallback is the first
// surviving view; with no Session view left the workspace still renders, and a
// reopened one resumes normal Detail operation.
#[test]
fn closing_the_source_falls_back_and_closing_every_session_view_is_safe() {
    let mut app = recording("codex.jsonl");
    let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
    app.add_session_tab(0);
    let detail = app.layout.split(0, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(detail, Kind::Detail);
    frame(&mut app, &mut terminal);
    let wall_view = app.view_id(0, None).unwrap();
    let extra = app.view_id(0, Some(1)).unwrap();

    // S1 is the interaction source.
    let (slot, rect) = tile(&app, 0, 2);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(extra));
    assert_eq!(app.detail_id(detail), Some(app.slot_id(extra, slot)));

    // Closing S1 takes its view; the fallback is deterministic, not empty.
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    frame(&mut app, &mut terminal);
    assert!(!app.views.contains(extra));
    assert_eq!(app.default_view_id(), Some(wall_view));
    let fallback = app
        .views
        .get(wall_view)
        .sel
        .expect("the survivor has a position");
    assert_eq!(
        app.detail_id(detail),
        Some(app.slot_id(wall_view, fallback))
    );

    // Close this pane's surviving Session tab, then the one the Detail pane keeps
    // open without showing it. Every open Session tab owns a view, shown or not, so
    // only closing both leaves no Session view behind.
    app.set_kind_in(0, Kind::Wall);
    frame(&mut app, &mut terminal);
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::Detail);
    app.layout.set_focus(detail);
    app.set_kind_in(detail, Kind::Wall);
    frame(&mut app, &mut terminal);
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(detail), Kind::Detail);
    assert_eq!(
        app.views.ids().count(),
        0,
        "a Session view outlived its tab"
    );
    assert_eq!(app.default_view_id(), None);
    assert!(!app.detail_in_context());
    assert_eq!(app.detail_id(detail), None);
    assert_eq!(app.details[&detail].viewport.event, None);
    assert!(app.snapshot().is_some());
    assert!(app
        .hits
        .bodies
        .iter()
        .any(|(pane, kind, _)| *pane == detail && *kind == Kind::Detail));

    // Reopening a Session view seeds it from the projection and resumes Detail.
    app.set_kind_in(0, Kind::Wall);
    frame(&mut app, &mut terminal);
    let reopened = app.view_id(0, None).unwrap();
    assert_eq!(app.default_view_id(), Some(reopened));
    assert_eq!(app.views.get(reopened).sel, Some(0));
    assert_eq!(app.detail_id(detail), Some(app.slot_id(reopened, 0)));
    let (slot, rect) = tile(&app, 0, 3);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(reopened));
    assert_eq!(app.detail_id(detail), Some(app.slot_id(reopened, slot)));
    assert!(app.hits.wall_bodies.iter().any(|(pane, _)| *pane == 0));
}

fn frame(app: &mut App, terminal: &mut Terminal<TestBackend>) {
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
}

fn body_text(app: &App, terminal: &Terminal<TestBackend>, pane: PaneId) -> String {
    let (_, area) = app
        .hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id == pane)
        .unwrap();
    let buffer = terminal.backend().buffer();
    (area.top()..area.bottom())
        .map(|y| {
            (area.left()..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

fn key(app: &mut App, code: KeyCode) {
    // Text pages use their own height, even with a different Session height.
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 2);
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        2,
    );
}

fn click(app: &mut App, area: Rect) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), area.x, area.y);
}

#[test]
fn follow_views_share_session_selection_until_one_is_pinned() {
    let mut app = app_with_events(2);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let wall = app.layout.split(left, Dir::Vertical, 0.68).unwrap();
    app.set_kind_in(wall, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(160, 28)).unwrap();
    frame(&mut app, &mut terminal);
    for pane in [left, right] {
        assert!(body_text(&app, &terminal, pane).contains("Brick 0"));
    }

    let button = app
        .hits
        .detail_pin_buttons
        .iter()
        .find(|(pane, _)| *pane == right)
        .unwrap()
        .1;
    let toolbar = terminal.backend().buffer();
    assert_eq!(toolbar[(button.x, button.y)].symbol(), "");
    assert_eq!(toolbar[(button.x + 1, button.y)].symbol(), "│");
    click(&mut app, button);
    assert_eq!(app.layout.focus(), right);
    let second_brick = app
        .hits
        .blocks
        .iter()
        .find(|(index, _)| *index == 1)
        .unwrap()
        .1;
    click(&mut app, second_brick);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("Brick 1"));
    assert!(body_text(&app, &terminal, right).contains("Brick 0"));
    assert_eq!(
        terminal.backend().buffer()[(button.x, button.y)].fg,
        app.theme.palette().accent
    );

    // Focus the right pane through its actual tab hit target, then use the pin shortcut.
    let detail_tab = app
        .hits
        .tabs
        .iter()
        .find(|(kind, pane, _)| *kind == Kind::Detail && *pane == right)
        .unwrap()
        .2;
    click(&mut app, detail_tab);
    key(&mut app, KeyCode::Char('p'));
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, right).contains("Brick 1"));
    assert_ne!(
        terminal.backend().buffer()[(button.x, button.y)].fg,
        app.theme.palette().accent
    );
}

#[test]
fn text_selection_stays_in_its_pane_in_both_split_directions() {
    for dir in [Dir::Horizontal, Dir::Vertical] {
        let mut app = app_with_events(4);
        let origin = app.layout.focus();
        let other = app.layout.split(origin, dir, 0.59).unwrap();
        app.set_kind_in(origin, Kind::Answer);
        app.set_kind_in(other, Kind::System);
        app.handle_paste("NEIGHBOR");
        let mut terminal = Terminal::new(TestBackend::new(95, 26)).unwrap();
        frame(&mut app, &mut terminal);
        let source = app
            .hits
            .text_areas
            .iter()
            .find(|a| a.pane == origin)
            .unwrap()
            .rect;
        let neighbor = app
            .hits
            .text_areas
            .iter()
            .find(|a| a.pane == other)
            .unwrap()
            .rect;
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            source.x,
            source.y,
        );
        frame(&mut app, &mut terminal);
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            neighbor.x,
            neighbor.y,
        );
        frame(&mut app, &mut terminal);
        assert!(app.take_selection_copy().is_none());
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            neighbor.x,
            neighbor.y,
        );
        frame(&mut app, &mut terminal);
        let copied = app.take_selection_copy().unwrap().to_owned();
        assert!(copied.starts_with("Waiting for a question."));
        assert!(!copied.contains("NEIGHBOR"));
        assert_eq!(app.selection.as_ref().unwrap().area.pane, origin);
        assert!(terminal.backend().buffer()[(source.x, source.y)]
            .modifier
            .contains(ratatui::style::Modifier::REVERSED));

        let shifted_copy = KeyEvent::new(
            KeyCode::Char('C'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        app.handle_key(shifted_copy, 2);
        frame(&mut app, &mut terminal);
        assert_eq!(app.take_selection_copy(), Some(copied.as_str()));

        if dir == Dir::Horizontal {
            key(&mut app, KeyCode::Esc);
            assert_eq!(app.kind_in(origin), Kind::Answer);
        } else {
            app.shortcuts.restore_preferences("F12 = Ctrl+Shift+c\n");
            app.handle_key(shifted_copy, 2);
            assert!(app.settings_open);
            assert!(app.take_selection_copy().is_none());
        }
        assert!(app.selection.is_none());
    }
}

#[test]
fn text_selection_yields_to_controls_and_shift_drag() {
    let mut app = app_with_events(4);
    let (origin, _) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let scrollbar = app.hits.detail_scrollbars[0];
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        scrollbar.track.x,
        scrollbar.thumb.y,
    );
    assert!(app.detail_scroll_drag.is_some());
    assert!(app.selection.is_none());
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        scrollbar.track.x,
        scrollbar.thumb.y,
    );

    let divider = app.hits.dividers[0].line;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        divider.x,
        divider.y,
    );
    assert!(app.drag.is_some());
    assert!(app.selection.is_none());
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        divider.x,
        divider.y,
    );

    let tab = app
        .hits
        .tabs
        .iter()
        .find(|&&(kind, pane, _)| kind == Kind::System && pane == origin)
        .unwrap()
        .2;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        tab.x,
        tab.y,
    );
    assert_eq!(app.kind_in(origin), Kind::System);
    assert!(app.selection.is_none());
    frame(&mut app, &mut terminal);

    let request = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == origin)
        .unwrap()
        .rect;
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse(
            MouseEvent {
                kind,
                column: request.x,
                row: request.y,
                modifiers: KeyModifiers::SHIFT,
            },
            2,
        );
    }
    assert!(app.selection.is_none());
}

#[test]
fn text_selection_invalidates_before_copy_after_view_changes() {
    let mut app = app_with_events(4);
    let (origin, _) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
    let select = |app: &mut App, terminal: &mut Terminal<TestBackend>| {
        frame(app, terminal);
        let rect = app
            .hits
            .text_areas
            .iter()
            .find(|area| area.pane == origin)
            .unwrap()
            .rect;
        mouse(app, MouseEventKind::Down(MouseButton::Left), rect.x, rect.y);
        frame(app, terminal);
        mouse(
            app,
            MouseEventKind::Drag(MouseButton::Left),
            rect.x + 8,
            rect.y + 2,
        );
        mouse(
            app,
            MouseEventKind::Up(MouseButton::Left),
            rect.x + 8,
            rect.y + 2,
        );
        frame(app, terminal);
        assert!(app.selection.as_ref().unwrap().text().is_some());
        rect
    };
    let rect = select(&mut app, &mut terminal);
    mouse(&mut app, MouseEventKind::ScrollDown, rect.x, rect.y);
    assert!(app.selection.is_none());

    select(&mut app, &mut terminal);
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_none());
    assert!(app.take_selection_copy().is_none());

    select(&mut app, &mut terminal);
    terminal.backend_mut().resize(90, 24);
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_none());

    select(&mut app, &mut terminal);
    app.close_focused_pane();
    assert!(app.selection.is_none());
}

#[test]
fn detail_input_and_scrollbars_use_the_receiving_panes_geometry() {
    let mut app = app_with_events(2);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let below = app.layout.split(left, Dir::Vertical, 0.45).unwrap();
    app.set_kind_in(below, Kind::System);
    app.layout.set_focus(left);
    let mut terminal = Terminal::new(TestBackend::new(140, 26)).unwrap();
    frame(&mut app, &mut terminal);
    let bar = |app: &App, pane| {
        *app.hits
            .detail_scrollbars
            .iter()
            .find(|bar| bar.pane == pane)
            .unwrap()
    };
    let left_bar = bar(&app, left);
    let right_bar = bar(&app, right);
    assert_ne!(left_bar.track.height, right_bar.track.height);
    assert_ne!(left_bar.max_scroll, right_bar.max_scroll);

    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.details[&left].viewport.scroll, left_bar.track.height);
    mouse(
        &mut app,
        MouseEventKind::ScrollDown,
        right_bar.track.x - 1,
        right_bar.track.y,
    );
    assert_eq!(app.details[&right].viewport.scroll, 3);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.layout.focus(), left);
    assert_eq!(app.details[&right].viewport.scroll, 3);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.details[&right].viewport.scroll, 3);
    assert_eq!(app.view().sel, Some(0));

    frame(&mut app, &mut terminal);
    let right_bar = bar(&app, right);
    click(&mut app, right_bar.thumb);
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        left_bar.track.x,
        right_bar.track.bottom(),
    );
    assert_eq!(app.details[&right].viewport.scroll, right_bar.max_scroll);
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        left_bar.track.x,
        right_bar.track.bottom(),
    );
    assert_eq!(app.details[&left].viewport.scroll, left_bar.track.height);

    // Resize only the split inside the left side. The right viewport and thumb stay put.
    frame(&mut app, &mut terminal);
    let right_thumb = bar(&app, right).thumb;
    let divider = app
        .hits
        .dividers
        .iter()
        .find(|divider| divider.dir == Dir::Vertical)
        .unwrap();
    app.layout.set_ratio(divider.split, 0.62);
    frame(&mut app, &mut terminal);
    assert_ne!(bar(&app, left).track.height, left_bar.track.height);
    assert_eq!(bar(&app, right).thumb, right_thumb);
    assert_eq!(app.details[&right].viewport.scroll, right_bar.max_scroll);
}

#[test]
fn clock_redraws_only_when_a_running_detail_is_visible() {
    let mut app = app_with_events(1);
    app.session_started = true;
    app.animate = false;
    app.clock_ms = 0;
    app.session.total_ms = 2000;
    app.session.events[0].start_ms = 0;
    app.session.events[0].dur_ms = 1000;
    app.kinds.clear();
    assert!(!app.advance_session(100));
    assert_eq!(app.next_wakeup(), None);

    app.set_kind(Kind::Detail);
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(100)));
    assert!(app.advance_session(100));
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    frame(&mut app, &mut terminal);
    let pane = app.layout.focus();
    assert!(body_text(&app, &terminal, pane).contains("0.2s"));

    app.set_kind(Kind::Wall);
    assert!(!app.advance_session(100));
    assert_eq!(app.next_wakeup(), None);
    app.set_kind(Kind::Detail);
    assert!(app.advance_session(700));
    assert_eq!(app.next_wakeup(), None);
    assert!(!app.advance_session(100));
}

#[test]
fn pinned_running_event_updates_without_animation_or_selection() {
    let mut app = app_with_events(2);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    app.session_started = true;
    app.animate = false;
    app.clock_ms = app.events()[1].start_ms;
    app.session.events[0].dur_ms = app.clock_ms - app.events()[0].start_ms + 225;
    app.session.events[0].outcome = data::Outcome::Completed;
    key(&mut app, KeyCode::Char('p'));
    app.view_mut().sel = Some(1);
    app.layout.set_focus(right);
    let mut terminal = Terminal::new(TestBackend::new(150, 20)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("running"));
    assert!(app.next_wakeup().unwrap() <= Duration::from_millis(100));
    assert!(app.advance_session(100));
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("running"));

    // The completion still needs a redraw when ordinary clock redraws are quiet.
    app.set_kind_in(right, Kind::Shell(ShellId(0)));
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(125)));
    assert!(app.advance_session(125));
    app.set_kind_in(right, Kind::Detail);
    frame(&mut app, &mut terminal);
    let pinned = body_text(&app, &terminal, left);
    assert!(pinned.contains("Brick 0"));
    assert!(pinned.contains("done"));
    assert!(body_text(&app, &terminal, right).contains("Brick 1"));
}

#[test]
fn detail_state_survives_switching_and_is_discarded_by_close_or_replace() {
    let mut app = app_with_events(2);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::Char('p'));
    key(&mut app, KeyCode::End);
    let scroll = app.details[&left].viewport.scroll;
    assert!(scroll > 0);
    app.set_kind(Kind::Wall);
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    app.set_kind(Kind::Detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.details[&left].viewport.scroll, scroll);
    assert_eq!(app.detail_event(left).unwrap().id, 0);

    app.close_focused_tab();
    assert!(!app.details.contains_key(&left));
    app.set_kind(Kind::Detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.details[&left].viewport.scroll, 0);
    assert_eq!(app.detail_event(left).unwrap().id, 1);

    app.layout.set_focus(right);
    key(&mut app, KeyCode::Char('p'));
    app.close_focused_pane();
    assert!(!app.details.contains_key(&right));
    key(&mut app, KeyCode::Char('p'));
    let saved = app.layout_preferences();
    assert!(app.restore_layout("invalid").is_none());
    assert_eq!(app.details[&left].pinned, Some(DetailId::Demo(1)));
    app.restore_layout(&saved).unwrap();
    assert!(app.details.is_empty());
    assert!(app.hits.detail_pin_buttons.is_empty());
    frame(&mut app, &mut terminal);
    assert_eq!(app.details[&left].pinned, None);
}

#[test]
fn removed_event_and_session_restart_clear_pins() {
    let mut app = app_with_events(2);
    let pane = app.layout.focus();
    app.set_kind(Kind::Detail);
    app.view_mut().sel = Some(1);
    key(&mut app, KeyCode::Char('p'));
    assert_eq!(app.details[&pane].pinned, Some(DetailId::Demo(1)));
    app.session.events.swap(0, 1);
    app.view_mut().sel = Some(1);
    assert_eq!(app.detail_event(pane).unwrap().id, 1);
    app.session.events.remove(0);
    app.arrived = 1;
    app.view_mut().sel = Some(0);
    app.prepare_detail(pane);
    assert_eq!(app.details[&pane].pinned, None);
    assert_eq!(app.detail_event(pane).unwrap().id, 0);

    key(&mut app, KeyCode::Char('p'));
    app.restart_session(Mode::Live);
    assert!(app.details.is_empty());
    assert!(app.detail_event(pane).is_none());
}

#[test]
fn answer_viewports_have_independent_wrap_limits_and_page_heights() {
    let mut app = app_with_events(1);
    let (left, right) = two_panes(&mut app, Kind::Answer);
    let below = app.layout.split(right, Dir::Vertical, 0.48).unwrap();
    app.set_kind_in(below, Kind::System);
    app.session.events[0].question = Some(Question {
        source: QuestionSource::User,
        answer: data::prototype_answer(),
    });
    let mut terminal = Terminal::new(TestBackend::new(74, 21)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(right);
    key(&mut app, KeyCode::PageDown);
    let right_viewport = &app.answers[&right];
    let scroll = right_viewport.page.min(right_viewport.max_scroll);
    assert!(scroll > 2);
    assert_eq!(right_viewport.scroll, scroll);
    assert_eq!(app.answers[&left].scroll, 0);
    frame(&mut app, &mut terminal);
    assert_eq!(app.answers[&right].scroll, scroll);
    app.set_kind(Kind::Wall);
    frame(&mut app, &mut terminal);
    app.set_kind(Kind::Answer);
    frame(&mut app, &mut terminal);
    assert_eq!(app.answers[&right].scroll, scroll);
}

#[test]
fn wheel_dispatch_at_every_split_cell() {
    let mut app =
        App::load_recording("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let bottom = app.layout.split(right, Dir::Vertical, 0.55).unwrap();
    let corner = app.layout.split(bottom, Dir::Horizontal, 0.45).unwrap();
    app.set_kind_in(bottom, Kind::Detail);
    app.set_kind_in(corner, Kind::Detail);
    for (w, h, focus, timeline) in [
        (148, 36, left, true),
        (114, 29, corner, false),
        (157, 43, right, true),
    ] {
        app.layout.set_focus(focus);
        app.show_timeline = timeline;
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        frame(&mut app, &mut terminal);
        assert_eq!(app.hits.timeline_track.is_some(), timeline);
        // Derive expected cells independently of the mouse hit list. Include the
        // scrollbar, exclude the border, tab strip and Detail action row.
        let panes = app.layout.panes(app.hits.tree.unwrap().0);
        assert_eq!(panes.len(), 4);
        for p in &panes {
            // Give every viewport room to move regardless of the recorded event length.
            app.prepare_detail(p.id).viewport.fit(1, 100);
        }
        for y in 0..h {
            for x in 0..w {
                let owner = panes
                    .iter()
                    .find(|p| {
                        let r = p.area;
                        x > r.x && x + 1 < r.right() && y >= r.y + 3 && y + 1 < r.bottom()
                    })
                    .map(|p| p.id);
                for _ in 0..2 {
                    mouse(&mut app, MouseEventKind::ScrollDown, x, y);
                }
                for p in &panes {
                    let v = &mut app.details.get_mut(&p.id).unwrap().viewport;
                    assert_eq!(
                        v.scroll,
                        if Some(p.id) == owner { 6 } else { 0 },
                        "pane {} at {x},{y}",
                        p.id
                    );
                    v.scroll = 0;
                }
                assert_eq!(app.layout.focus(), focus);
            }
        }
        app.layout.nudge(Dir::Horizontal, 0.1);
    }
}

#[test]
fn wheel_ignores_chrome_and_never_retargets_keyboard() {
    let mut app = app_with_events(120);
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let below = app.layout.split(right, Dir::Vertical, 0.5).unwrap();
    app.set_kind_in(below, Kind::System);
    app.layout.set_focus(left);
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
    frame(&mut app, &mut terminal);
    let mut edges = vec![(0, 0), (99, 27)];
    for d in &app.hits.dividers {
        edges.push((d.line.x, d.line.y));
        edges.push((d.line.right() - 1, d.line.bottom() - 1));
    }
    for (_, r) in &app.hits.pane_rects {
        edges.extend([
            (r.x, r.y),
            (r.right() - 1, r.bottom() - 1),
            (r.right() - 2, r.y + 1),
        ]);
    }
    app.view_mut().follow = true;
    for (x, y) in edges {
        mouse(&mut app, MouseEventKind::ScrollUp, x, y);
        assert!(app.view().follow, "{x},{y}");
    }
    let r = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == below)
        .unwrap()
        .rect;
    mouse(&mut app, MouseEventKind::ScrollDown, r.x, r.y);
    app.handle_paste("ignored");
    assert_eq!(app.layout.focus(), left);
    app.set_kind_in(below, Kind::Wall);
    mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
    assert!(app.view().follow);
    frame(&mut app, &mut terminal);
    mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
    assert!(!app.view().follow);
    assert_eq!(app.layout.focus(), left);

    // Do not trust a previous frame between changing a ratio and drawing.
    app.view_mut().follow = true;
    app.layout.nudge(Dir::Horizontal, 0.2);
    mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
    assert!(app.view().follow);
    let mut resized = Terminal::new(TestBackend::new(132, 42)).unwrap();
    frame(&mut app, &mut resized);
    let body = app
        .hits
        .wall_bodies
        .iter()
        .find(|(id, _)| *id == below)
        .unwrap()
        .1;
    mouse(
        &mut app,
        MouseEventKind::ScrollUp,
        body.right() - 1,
        body.bottom() - 1,
    );
    assert!(!app.view().follow);
    assert_eq!(app.view().flow.width, body.width);
}

#[test]
fn session_navigation_uses_the_receiving_pane_width() {
    let mut app = app_with_events(120);
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    frame(&mut app, &mut terminal);
    let pane_body = |pane| {
        app.hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == pane)
            .unwrap()
            .1
    };
    let (left_body, right_body) = (pane_body(left), pane_body(right));
    let (tile, _, gap) = app.view().size.dims();
    let per_row = |width| usize::from((width + gap) / (tile + gap));
    let expected = per_row(left_body.width);
    assert_ne!(expected, per_row(right_body.width));
    assert_eq!(app.hits.wall, left_body);
    let expected_max = (app.arrived.div_ceil(expected) as u16)
        .saturating_sub(app.view().wall_window_h(app.window_rows, left_body.height));
    assert_eq!(app.hits.wall_max_scroll, usize::from(expected_max));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.view().sel, Some(expected));
    mouse(
        &mut app,
        MouseEventKind::ScrollUp,
        right_body.x,
        right_body.y,
    );
    assert_eq!(app.view().flow.width, right_body.width);
    // Independent views: the wheel re-flowed the pane it landed in and left the
    // other pane's inspection position untouched.
    let right_view = app.view_id(right, None).unwrap();
    let left_view = app.view_id(left, None).unwrap();
    assert_eq!(app.views.get(right_view).flow.width, right_body.width);
    assert_eq!(app.views.get(right_view).sel, None);
    assert_eq!(app.views.get(left_view).sel, Some(expected));
}
fn alt_z(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT), 5);
}

fn row_text(terminal: &Terminal<TestBackend>, y: u16, x: u16, width: u16) -> String {
    let buffer = terminal.backend().buffer();
    (x..x + width)
        .map(|column| buffer[(column, y)].symbol().to_owned())
        .collect()
}

#[test]
fn zoom_maximizes_the_focused_pane_and_restores_the_nested_split() {
    let mut app = app_with_events(4);
    let left = app.layout.focus();
    let right = app.layout.split(left, Dir::Horizontal, 0.62).unwrap();
    let bottom = app.layout.split(right, Dir::Vertical, 0.45).unwrap();
    app.layout.set_ratio(2, 0.31);
    app.set_kind_in(left, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    app.set_kind_in(bottom, Kind::Answer);
    let mut terminal = Terminal::new(TestBackend::new(140, 36)).unwrap();
    frame(&mut app, &mut terminal);

    let tree = app.hits.tree.unwrap().0;
    let before = app.hits.pane_rects.clone();
    let ratios = app.layout.ratio_of(1).zip(app.layout.ratio_of(2));
    assert_eq!(before.len(), 3);

    app.layout.set_focus(right);
    let saved = app.layout_preferences();
    alt_z(&mut app);
    frame(&mut app, &mut terminal);

    assert_eq!(app.zoomed(), Some(right));
    assert_eq!(
        app.hits.pane_rects,
        [(right, tree)],
        "one pane fills the tree"
    );
    assert!(app.hits.dividers.is_empty(), "no split lines while zoomed");
    assert!(
        app.hits.tabs.iter().all(|(_, owner, _)| *owner == right),
        "the maximized view owns every tab rectangle"
    );
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|(kind, owner, _)| *owner == right && *kind == Kind::Detail)
        .expect("the zoomed pane keeps its tab strip");
    assert!(tab.2.y > tree.y && tab.2.y < tree.bottom());
    assert!(
        row_text(&terminal, tree.y, tree.x, tree.width).contains("ZOOM"),
        "the zoom indicator is drawn on the maximized border"
    );
    // Zoom is presentation: the tree, its ratios and the saved layout are untouched.
    assert_eq!(app.layout.ratio_of(1).zip(app.layout.ratio_of(2)), ratios);
    assert_eq!(app.layout_preferences(), saved);

    alt_z(&mut app);
    frame(&mut app, &mut terminal);

    assert_eq!(app.zoomed(), None);
    assert_eq!(
        app.hits.pane_rects, before,
        "the split comes back unchanged"
    );
    assert_eq!(app.hits.dividers.len(), 2);
    assert!(!row_text(&terminal, tree.y, tree.x, tree.width).contains("ZOOM"));
    assert_eq!(app.layout_preferences(), saved);
}

#[test]
fn a_zoomed_pane_keeps_its_tabs_and_switches_them() {
    let mut app = app_with_events(4);
    let (left, _right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(left);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);

    let tree = app.hits.tree.unwrap().0;
    assert_eq!(app.hits.pane_rects, [(left, tree)]);
    let session_tab = app
        .hits
        .tabs
        .iter()
        .find(|(kind, owner, _)| *owner == left && *kind == Kind::Wall)
        .map(|(_, _, rect)| *rect)
        .expect("the Session tab is on the zoomed tab strip");
    click(&mut app, session_tab);
    assert_eq!(app.kind_in(left), Kind::Wall);
    assert_eq!(app.zoomed(), Some(left), "tab switching keeps the zoom");

    frame(&mut app, &mut terminal);
    assert_eq!(app.hits.pane_rects, [(left, tree)]);
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL), 5);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(left));
    assert_eq!(app.hits.pane_rects, [(left, tree)]);
    assert_eq!(app.layout.focus(), left);
}

#[test]
fn zoom_follows_window_resizing() {
    let mut app = app_with_events(3);
    let (left, _right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(left);
    alt_z(&mut app);
    for (width, height) in [(80, 24), (150, 40), (64, 20)] {
        terminal.resize(Rect::new(0, 0, width, height)).unwrap();
        terminal.backend_mut().resize(width, height);
        frame(&mut app, &mut terminal);
        let tree = app.hits.tree.unwrap().0;
        assert_eq!(tree.width, width);
        assert_eq!(app.zoomed(), Some(left));
        assert_eq!(
            app.hits.pane_rects,
            [(left, tree)],
            "the zoom fills {width}x{height}"
        );
        assert_eq!(app.hits.bodies.len(), 1);
    }
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    let tree = app.hits.tree.unwrap().0;
    assert_eq!(
        app.hits.pane_rects,
        app.layout
            .panes(tree)
            .into_iter()
            .map(|pane| (pane.id, pane.area))
            .collect::<Vec<_>>()
    );
}

#[test]
fn zoom_rebuilds_mouse_hit_regions_before_during_and_after() {
    let mut app = app_with_events(4);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(left);

    // Before zoom: clicking the neighbour's body moves focus there.
    let body = |app: &App, pane: PaneId| {
        app.hits
            .bodies
            .iter()
            .find(|(id, _, _)| *id == pane)
            .map(|(_, _, rect)| *rect)
            .unwrap()
    };
    let neighbour = body(&app, right);
    let hidden = body(&app, left);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        neighbour.x + 1,
        neighbour.y + 1,
    );
    frame(&mut app, &mut terminal);
    assert_eq!(app.layout.focus(), right);

    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    let tree = app.hits.tree.unwrap().0;
    assert_eq!(app.hits.pane_rects, [(right, tree)]);
    assert!(
        app.current_geometry(),
        "hit rectangles must describe the zoomed view"
    );

    // A cell that used to belong to the hidden pane now routes to the maximized pane:
    // a click keeps focus here and a wheel scrolls this pane's viewport.
    let stale_cell = Rect::new(hidden.x + 2, hidden.y + 4, 1, 1);
    assert!(
        hidden.contains((stale_cell.x, stale_cell.y).into()),
        "the cell belonged to the pane that zoom hides"
    );
    let scroll_before = app
        .details
        .get(&right)
        .map_or(0, |view| view.viewport.scroll);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        stale_cell.x,
        stale_cell.y,
    );
    mouse(
        &mut app,
        MouseEventKind::ScrollDown,
        stale_cell.x,
        stale_cell.y,
    );
    assert_eq!(app.layout.focus(), right);
    let scroll_after = app
        .details
        .get(&right)
        .map_or(0, |view| view.viewport.scroll);
    assert!(
        scroll_after > scroll_before,
        "the wheel reached the zoomed pane: {scroll_before} -> {scroll_after}"
    );

    // Leaving zoom puts the original regions back.
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    let neighbour = body(&app, left);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        neighbour.x + 1,
        neighbour.y + 1,
    );
    frame(&mut app, &mut terminal);
    assert_eq!(app.layout.focus(), left);
    assert!(app.current_geometry());
}

#[test]
fn zoom_resizes_the_terminal_pty_and_restores_its_dimensions() {
    let mut app = App::new();
    let wall = app.layout.focus();
    app.split_focused(Dir::Horizontal);
    let shell_pane = app.layout.focus();
    assert_ne!(shell_pane, wall);
    let shell = app.focused_shell_id();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);

    let body = |app: &App| {
        app.hits
            .bodies
            .iter()
            .find(|(id, _, _)| *id == shell_pane)
            .map(|(_, _, rect)| *rect)
            .unwrap()
    };
    // The gutter is reserved before the pty size is chosen, so the pty is one column narrower.
    let normal_body = body(&app);
    let normal = app.shells[&shell].dimensions();
    assert_eq!(normal, (normal_body.width - 1, normal_body.height));

    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    let zoom_body = body(&app);
    let zoomed = app.shells[&shell].dimensions();
    assert_eq!(zoomed, (zoom_body.width - 1, zoom_body.height));
    assert!(
        zoomed.0 > normal.0 && zoomed.1 >= normal.1,
        "the maximized pty should grow: {normal:?} -> {zoomed:?}"
    );

    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.shells[&shell].dimensions(),
        normal,
        "restoring the split restores the pty dimensions"
    );
}

#[test]
fn a_hidden_shell_keeps_running_while_its_neighbour_is_zoomed() {
    let mut app = App::new();
    let wall = app.layout.focus();
    app.split_focused(Dir::Horizontal);
    let shell_pane = app.layout.focus();
    let shell = app.focused_shell_id();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);

    app.layout.set_focus(wall);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(wall));
    assert!(
        !app.hits.bodies.iter().any(|(id, _, _)| *id == shell_pane),
        "the shell pane is hidden while the wall is zoomed"
    );

    {
        let tab = app.shells.get_mut(&shell).unwrap();
        tab.paste("echo ZOOM_BACKGROUND");
        tab.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }
    let painted = |app: &App| {
        app.shells[&shell]
            .screen_snapshot()
            .lines
            .iter()
            .any(|line| {
                let text: String = line.iter().map(|cell| cell.text.as_str()).collect();
                text.trim() == "ZOOM_BACKGROUND"
            })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !painted(&app) {
        assert!(
            Instant::now() < deadline,
            "the hidden pty stopped producing output while zoomed"
        );
        std::thread::sleep(Duration::from_millis(10));
        app.pump_shells();
        frame(&mut app, &mut terminal);
    }
    // The pane is still hidden and the zoom survived the background work.
    assert_eq!(app.zoomed(), Some(wall));
    assert_eq!(app.layout.pane_count(), 2);
    assert!(app.shells[&shell].exit.is_none());
}

#[test]
fn closing_the_zoomed_pane_restores_a_valid_workspace() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(right);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(right));

    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL), 5);
    assert_eq!(app.layout.pane_count(), 1);
    assert_eq!(app.layout.focus(), left);
    assert_eq!(app.zoomed(), None);

    frame(&mut app, &mut terminal);
    let tree = app.hits.tree.unwrap().0;
    assert_eq!(app.hits.pane_rects, [(left, tree)]);
    assert!(app.hits.dividers.is_empty());
    assert_eq!(app.hits.bodies.len(), 1);
}

#[test]
fn zoom_leaves_a_single_pane_workspace_valid() {
    let mut app = app_with_events(2);
    let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let tree = app.hits.tree.unwrap().0;
    let before = app.layout_preferences();
    for _ in 0..3 {
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), None, "there is nothing to maximize");
        assert_eq!(app.hits.pane_rects, [(app.layout.focus(), tree)]);
        assert_eq!(app.layout_preferences(), before);
    }
}

#[test]
fn repeated_zoom_toggles_restore_the_layout_and_never_persist_the_override() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    app.layout.split(right, Dir::Vertical, 0.42);
    app.layout.set_ratio(2, 0.66);
    app.layout.set_focus(left);
    let mut terminal = Terminal::new(TestBackend::new(140, 36)).unwrap();
    frame(&mut app, &mut terminal);
    let before = app.hits.pane_rects.clone();
    let saved = app.layout_preferences();

    for _ in 0..4 {
        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), Some(left));
        assert_eq!(app.hits.pane_rects.len(), 1);
        assert_eq!(
            app.layout_preferences(),
            saved,
            "persisted preferences never describe the maximized view"
        );

        alt_z(&mut app);
        frame(&mut app, &mut terminal);
        assert_eq!(app.zoomed(), None);
        assert_eq!(app.hits.pane_rects, before);
        assert_eq!(app.layout_preferences(), saved);
    }

    // A layout saved while zoomed still restores the split, not the maximized view.
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    let saved_while_zoomed = app.layout_preferences();
    let mut restored = App::new();
    assert!(restored.restore_layout(&saved_while_zoomed).is_some());
    let mut other = Terminal::new(TestBackend::new(140, 36)).unwrap();
    frame(&mut restored, &mut other);
    assert_eq!(restored.zoomed(), None);
    assert_eq!(restored.hits.pane_rects, before);
    assert_eq!(restored.layout.preferences(), app.layout.preferences());
}

#[test]
fn zoom_ends_when_focus_leaves_the_maximized_pane() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    app.set_kind_in(left, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(right);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(right));

    // Esc returns to Session, which is a different pane, so the override ends.
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 5);
    frame(&mut app, &mut terminal);
    assert_eq!(app.layout.focus(), left);
    assert_eq!(app.zoomed(), None);
    assert_eq!(
        app.hits.pane_rects,
        app.layout
            .panes(app.hits.tree.unwrap().0)
            .into_iter()
            .map(|pane| (pane.id, pane.area))
            .collect::<Vec<_>>()
    );
}
#[test]
fn pane_zoom_owns_its_shortcut_without_disturbing_the_others() {
    let shortcuts = crate::shortcuts::Shortcuts::new();
    let zoom = KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT);
    assert!(
        shortcuts.is_bound(zoom),
        "Alt+Z must be a registered binding"
    );
    assert_eq!(
        shortcuts.hint(KeyCode::Char('z'), KeyModifiers::ALT),
        "Alt+z"
    );
    let resolved = shortcuts
        .resolve(zoom, crate::shortcuts::Scope::Global)
        .expect("Alt+Z is global");
    assert_eq!(resolved.code, KeyCode::Char('z'));
    // The proposed Ctrl+G prefix collides with Show Session, which stays as it was.
    let show_session = shortcuts
        .resolve(
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
            crate::shortcuts::Scope::Global,
        )
        .expect("Ctrl+G is still Show Session");
    assert_eq!(show_session.code, KeyCode::Char('g'));
    // Ctrl+Z stays free for the terminal.
    assert!(!shortcuts.is_bound(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL)));
}
