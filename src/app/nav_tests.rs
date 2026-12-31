use super::test_support::*;
use super::*;
use crate::bsp::{Dir, PaneId};
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

#[test]
fn imported_codex_navigation_and_pin() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    assert_eq!(app.view().slots, app.wall_ids().len());
    assert_eq!(app.snapshot().unwrap().activities.len(), 169);
    assert_eq!(app.wall_ids().len(), 42);
    assert_eq!(app.next_wakeup(), None);
    assert!(app.events().is_empty());
    let mut terminal = Terminal::new(TestBackend::new(64, 18)).unwrap();
    frame(&mut app, &mut terminal);
    for i in 1..app.view().slots {
        key(&mut app, KeyCode::Right);
        assert_eq!(app.view().sel, Some(i));
    }
    frame(&mut app, &mut terminal);
    assert!(app
        .hits
        .blocks
        .iter()
        .any(|(i, _)| *i == app.view().slots - 1));
    key(&mut app, KeyCode::Home);
    frame(&mut app, &mut terminal);
    let (i, area) = *app
        .hits
        .blocks
        .iter()
        .find(|(i, _)| {
            let snapshot = app.installed_snapshot().unwrap();
            let round_id = &app.wall_ids()[*i];
            snapshot
                .access()
                .round(round_id)
                .is_some_and(|round| round.executions().next().is_some())
        })
        .expect("a round with an execution");
    let round_id = app.wall_ids()[i].clone();
    click(&mut app, area);
    assert_eq!(app.view().sel, Some(i));
    key(&mut app, KeyCode::Enter);
    frame(&mut app, &mut terminal);
    let body = app.detail_copy_markdown(0).unwrap();
    assert!(body.contains("Execution"), "{body}");
    key(&mut app, KeyCode::Char('p'));
    app.view_mut().sel = Some(3);
    let snapshot = app.installed_snapshot_mut().unwrap();
    let non_models: Vec<usize> = snapshot
        .activities
        .iter()
        .enumerate()
        .filter_map(|(index, activity)| {
            (activity.round.is_none() && activity.kind != crate::session::Kind::Model)
                .then_some(index)
        })
        .collect();
    assert!(non_models.len() >= 2);
    snapshot.activities.swap(non_models[0], non_models[1]);
    app.sync_wall();
    frame(&mut app, &mut terminal);
    let expected_index = app
        .ws
        .default_session()
        .projection()
        .brick_slot(&round_id)
        .expect("the pinned round still owns a brick");
    assert_eq!(app.detail_event_index(0), Some(expected_index));
    assert!(app.detail_copy_markdown(0).unwrap().contains("Execution"));
    key(&mut app, KeyCode::Char('p'));
    assert_eq!(app.detail_event_index(0), app.view().sel);
    let _ = round_id;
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
    let detail = app
        .win
        .tabs
        .iter()
        .find_map(|(&pane, strip)| {
            strip
                .active_tab()
                .is_some_and(|tab| tab.legacy_kind() == Kind::Detail)
                .then_some(pane)
        })
        .unwrap();
    let mut terminal = Terminal::new(TestBackend::new(112, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let slots = app.hits.blocks.clone();
    assert_eq!(slots.len(), 2);
    let dot = slots[1].1;
    assert_eq!((dot.width, dot.height), (3, 1));
    assert_eq!(
        terminal.backend().buffer()[(dot.x + 1, dot.y)].symbol(),
        "●"
    );
    click(&mut app, dot); // Padding still belongs to the dot.
    frame(&mut app, &mut terminal);
    assert_eq!(app.view().sel, Some(1));
    let text = body_text(&app, &terminal, detail);
    assert!(
        text.contains("#2 Turn 01 · Round 02") && !text.contains("Model inference"),
        "{text}"
    );
    app.toggle_detail_pin(detail);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Left);
    frame(&mut app, &mut terminal);
    assert_eq!(app.view().sel, Some(0));
    assert_eq!(app.hits.blocks, slots);
    assert_eq!(
        app.detail_id(detail),
        Some(app.current_target(DetailId::Imported(app.wall_ids()[1].clone())))
    );
    assert!(body_text(&app, &terminal, detail).contains("#2 Turn 01 · Round 02"));
    app.toggle_detail_pin(detail);
    frame(&mut app, &mut terminal);
    let text = body_text(&app, &terminal, detail);
    assert!(
        text.contains("#1 Turn 01 · Round 01") && text.contains("3 ms"),
        "{text}"
    );
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        dot.x + 1,
        dot.y,
    );
    assert_eq!(app.view().sel, Some(1));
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

// ---- L4.0c: independent navigation and input routing ----

// Two visible Session panels: selection, scrolling and Follow each belong to the
// view of the pane that received the event, driven through real key and mouse
// dispatch and asserted on the rendered walls.
#[test]
fn two_session_panels_navigate_selection_scroll_and_follow_independently() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(90, 12)).unwrap();
    frame(&mut app, &mut terminal);
    let (left_view, right_view) = (
        app.view_id(left, None).unwrap(),
        app.view_id(right, None).unwrap(),
    );
    app.win.views.get_mut(left_view).size = Size::Large;
    app.win.views.get_mut(right_view).size = Size::Large;
    frame(&mut app, &mut terminal);
    assert_ne!(left_view, right_view);
    assert_eq!(app.win.views.get(left_view).sel, Some(0));
    assert_eq!(app.win.views.get(right_view).sel, Some(0));

    // A click selects in the pane under the pointer, and only there.
    let (slot, target) = tile(&app, right, 4);
    assert_ne!(slot, 0);
    click(&mut app, target);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(right_view).sel, Some(slot));
    assert_eq!(app.win.views.get(left_view).sel, Some(0));

    // Arrow keys move the focused view one slot, leaving the other alone.
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(right_view).sel, Some(slot + 1));
    assert_eq!(app.win.views.get(left_view).sel, Some(0));

    // The wheel scrolls and drops Follow in the view it lands on.
    let scroll_before = app.win.views.get(right_view).scroll;
    wheel(&mut app, MouseEventKind::ScrollDown, right);
    wheel(&mut app, MouseEventKind::ScrollDown, right);
    frame(&mut app, &mut terminal);
    assert!(
        app.win.views.get(right_view).scroll > scroll_before,
        "the wheel did not scroll the pane it landed in"
    );
    assert!(!app.win.views.get(right_view).follow);
    assert_eq!(app.win.views.get(left_view).scroll, 0);
    assert_eq!(app.win.views.get(left_view).sel, Some(0));

    // Follow is per view: End engages it in one wall only.
    let lower = tile(&app, left, 2).1;
    click(&mut app, lower);
    frame(&mut app, &mut terminal);
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    assert!(app.win.views.get(left_view).follow);
    assert!(!app.win.views.get(right_view).follow);
    let right_scroll = app.win.views.get(right_view).scroll;
    key(&mut app, KeyCode::Home);
    frame(&mut app, &mut terminal);
    assert!(!app.win.views.get(left_view).follow);
    assert_eq!(app.win.views.get(left_view).scroll, 0);
    assert_eq!(app.win.views.get(right_view).scroll, right_scroll);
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
    assert_eq!(app.win.views.get(extra).sel, Some(1));
    assert_eq!(app.win.views.get(wall_view).sel, Some(0));

    // Switching to the Wall tab moves the keys to the Wall view.
    let wall_tab = tab_rect(&app, 0, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::Wall);
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(wall_view).sel, Some(1));
    assert_eq!(
        app.win.views.get(extra).sel,
        Some(1),
        "the hidden Session tab did not move"
    );

    // Coming back restores S1's own position, and keys act on it again.
    let extra_tab = tab_rect(&app, 0, Kind::SessionTab(1));
    click(&mut app, extra_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::SessionTab(1));
    assert_eq!(app.win.views.get(extra).sel, Some(1));
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(extra).sel, Some(2));
    assert_eq!(app.win.views.get(wall_view).sel, Some(1));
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
    assert_eq!(app.win.views.get(right_view).mode, WallMode::Context);
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Round);

    // Context navigation happens in the Context pane only.
    let left_before = app.win.views.get(left_view).sel;
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(left_view).sel, left_before);
    assert_eq!(app.default_view_id(), Some(right_view));

    // A larger brick makes the Context row overflow its pane, so it can pan.
    key(&mut app, KeyCode::Char('t'));
    frame(&mut app, &mut terminal);
    let view = app.win.views.get(right_view);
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
    let context_slot = app.win.views.get(right_view).sel;
    shift_wheel(&mut app, MouseEventKind::ScrollRight, right);
    frame(&mut app, &mut terminal);
    assert!(app.win.views.get(right_view).left > 0);
    assert!(app.win.views.get(right_view).context_panned);
    assert_eq!(app.win.views.get(right_view).sel, context_slot);
    assert_eq!(app.win.views.get(left_view).left, 0);
    assert_eq!(app.win.views.get(left_view).sel, left_before);
    assert_eq!(app.win.views.get(right_view).left_column(), {
        let left = app.win.views.get(right_view).left;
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
    assert_eq!(app.win.views.get(left_view).left, 0);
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
    let default_size = app.win.views.get(right_view).size;

    app.win.layout.set_focus(left);
    key(&mut app, KeyCode::Char('t'));
    frame(&mut app, &mut terminal);
    let sized = app.win.views.get(left_view).size;
    assert_ne!(sized, default_size);
    assert_eq!(app.win.views.get(right_view).size, default_size);
    assert_eq!(app.win.views.get(left_view).flow.size, sized);
    assert_eq!(app.win.views.get(right_view).flow.size, default_size);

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
    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::Home);
    frame(&mut app, &mut terminal);
    assert!(app.win.views.get(left_view).follow);
    assert!(!app.win.views.get(right_view).follow);
    assert_eq!(app.win.views.get(right_view).scroll, 0);
}

#[test]
fn text_selection_stays_in_its_pane_in_both_split_directions() {
    for dir in [Dir::Horizontal, Dir::Vertical] {
        let mut app = app_with_events(4);
        let origin = app.win.layout.focus();
        let other = app.win.layout.split(origin, dir, 0.59).unwrap();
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

    let system_tab = app
        .tab_id_for_kind(origin, Kind::System)
        .expect("the origin pane has a Request tab");
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|&&(id, pane, _)| id == system_tab && pane == origin)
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
fn text_selection_survives_scroll_and_invalidates_after_view_changes() {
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
    frame(&mut app, &mut terminal);
    assert!(
        app.selection
            .as_ref()
            .is_some_and(|selection| selection.is_active()),
        "scrolling a Detail selection must preserve it"
    );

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
fn wheel_dispatch_at_every_split_cell() {
    let mut app =
        App::load_recording("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let bottom = app.win.layout.split(right, Dir::Vertical, 0.55).unwrap();
    let corner = app.win.layout.split(bottom, Dir::Horizontal, 0.45).unwrap();
    app.set_kind_in(bottom, Kind::Detail);
    app.set_kind_in(corner, Kind::Detail);
    for (w, h, focus, timeline) in [
        (148, 36, left, true),
        (114, 29, corner, false),
        (157, 43, right, true),
    ] {
        app.win.layout.set_focus(focus);
        app.show_timeline = timeline;
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        frame(&mut app, &mut terminal);
        assert_eq!(app.hits.timeline_track.is_some(), timeline);
        // Derive expected cells independently of the mouse hit list. Include the
        // scrollbar, exclude the border, tab strip and Detail action row.
        let panes = app.win.layout.panes(app.hits.tree.unwrap().0);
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
                    let v = &mut app.detail_view_mut(p.id).viewport;
                    assert_eq!(
                        v.scroll,
                        if Some(p.id) == owner { 6 } else { 0 },
                        "pane {} at {x},{y}",
                        p.id
                    );
                    v.scroll = 0;
                }
                assert_eq!(app.win.layout.focus(), focus);
            }
        }
        app.win.layout.nudge(Dir::Horizontal, 0.1);
    }
}

#[test]
fn wheel_ignores_chrome_and_never_retargets_keyboard() {
    let mut app = app_with_events(120);
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let below = app.win.layout.split(right, Dir::Vertical, 0.5).unwrap();
    app.set_kind_in(below, Kind::System);
    app.win.layout.set_focus(left);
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
    assert_eq!(app.win.layout.focus(), left);
    app.set_kind_in(below, Kind::Wall);
    mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
    assert!(app.view().follow);
    frame(&mut app, &mut terminal);
    mouse(&mut app, MouseEventKind::ScrollUp, r.x, r.y);
    assert!(!app.view().follow);
    assert_eq!(app.win.layout.focus(), left);

    // Do not trust a previous frame between changing a ratio and drawing.
    app.view_mut().follow = true;
    app.win.layout.nudge(Dir::Horizontal, 0.2);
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
    let expected_max = (app.demo_arrived().div_ceil(expected) as u16).saturating_sub(
        app.view()
            .wall_window_h(app.win.window_rows, left_body.height),
    );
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
    assert_eq!(app.win.views.get(right_view).flow.width, right_body.width);
    assert_eq!(app.win.views.get(right_view).sel, None);
    assert_eq!(app.win.views.get(left_view).sel, Some(expected));
}

fn reversed_cells_in(terminal: &Terminal<TestBackend>, area: Rect) -> usize {
    let buffer = terminal.backend().buffer();
    (area.top()..area.bottom())
        .flat_map(|y| (area.left()..area.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            buffer[(x, y)]
                .modifier
                .contains(ratatui::style::Modifier::REVERSED)
        })
        .count()
}

#[test]
fn detail_selection_survives_scroll_restores_highlight_and_copies_offscreen() {
    let mut app = app_with_events(2);
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 22)).unwrap();
    frame(&mut app, &mut terminal);
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == pane)
        .unwrap()
        .rect;
    let body_y = area.y + 2;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        body_y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 14,
        body_y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        area.x + 14,
        body_y,
    );
    frame(&mut app, &mut terminal);
    let selected = app.take_selection_copy().unwrap().to_owned();
    assert!(selected.contains("Model context"), "{selected}");
    assert!(reversed_cells_in(&terminal, area) > 0);

    for _ in 0..8 {
        mouse(&mut app, MouseEventKind::ScrollDown, area.x + 1, area.y + 1);
        frame(&mut app, &mut terminal);
    }
    assert!(
        app.selection
            .as_ref()
            .is_some_and(|selection| selection.is_active()),
        "mouse-wheel scrolling must keep the selection"
    );
    assert!(!body_text(&app, &terminal, pane).contains("Model context"));
    assert_eq!(
        reversed_cells_in(&terminal, area),
        0,
        "off-screen selected text is not highlighted in unrelated cells"
    );
    for _ in 0..8 {
        mouse(&mut app, MouseEventKind::ScrollUp, area.x + 1, area.y + 1);
        frame(&mut app, &mut terminal);
    }
    assert!(body_text(&app, &terminal, pane).contains("Model context"));
    assert!(
        reversed_cells_in(&terminal, area) > 0,
        "scrolling back restores the visible highlight"
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 2);
    frame(&mut app, &mut terminal);
    assert_eq!(app.take_selection_copy(), Some(selected.as_str()));

    // Keyboard scrolling also preserves the selection.
    key(&mut app, KeyCode::PageDown);
    frame(&mut app, &mut terminal);
    assert!(
        app.selection
            .as_ref()
            .is_some_and(|selection| selection.is_active()),
        "keyboard scrolling must keep the selection"
    );
}

#[test]
fn detail_mouse_drag_extends_across_scrolled_content_and_wrapped_text() {
    let mut app = app_with_events(2);
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(58, 20)).unwrap();
    frame(&mut app, &mut terminal);
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == pane)
        .unwrap()
        .rect;
    let first_body_row = area.y + 2;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        first_body_row,
    );
    for _ in 0..5 {
        mouse(&mut app, MouseEventKind::ScrollDown, area.x + 1, area.y + 1);
        frame(&mut app, &mut terminal);
    }
    let target_row = area.y + area.height - 3;
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 20,
        target_row,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        area.x + 20,
        target_row,
    );
    frame(&mut app, &mut terminal);
    let copied = app.take_selection_copy().unwrap().to_owned();
    assert!(copied.contains("Model context"), "{copied}");
    assert!(
        copied.contains("with wrapping at narrow widths"),
        "{copied}"
    );
    assert!(
        copied.lines().count() >= 10,
        "range must include off-screen lines: {copied}"
    );
    assert_eq!(app.selection.as_ref().unwrap().area.pane, pane);
}

#[test]
fn detail_selection_invalidates_on_document_replacement() {
    let mut app = recording("codex.jsonl");
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let pane = app.win.layout.focus();
    let detail = app.win.layout.split(pane, Dir::Horizontal, 0.6).unwrap();
    app.set_kind_in(detail, Kind::Detail);
    let view = app.default_view_id().unwrap();
    let mut terminal = Terminal::new(TestBackend::new(150, 30)).unwrap();
    let select = |app: &mut App, terminal: &mut Terminal<TestBackend>| {
        frame(app, terminal);
        let area = app
            .hits
            .text_areas
            .iter()
            .find(|area| area.pane == detail)
            .unwrap()
            .rect;
        mouse(app, MouseEventKind::Down(MouseButton::Left), area.x, area.y);
        mouse(
            app,
            MouseEventKind::Drag(MouseButton::Left),
            area.x + 18,
            area.y,
        );
        mouse(
            app,
            MouseEventKind::Up(MouseButton::Left),
            area.x + 18,
            area.y,
        );
        frame(app, terminal);
        assert!(app
            .selection
            .as_ref()
            .is_some_and(|selection| selection.is_active()));
    };

    select(&mut app, &mut terminal);
    app.detail_settings.summary_identity = !app.detail_settings.summary_identity;
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_none());
    assert!(app.take_selection_copy().is_none());

    select(&mut app, &mut terminal);
    app.toggle_metadata(detail);
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_none());
    assert!(app.take_selection_copy().is_none());
    app.toggle_metadata(detail);
    frame(&mut app, &mut terminal);

    select(&mut app, &mut terminal);
    let session = app.current_session_id();
    app.sync_session(session);
    frame(&mut app, &mut terminal);
    assert!(
        app.selection.is_none(),
        "live revision invalidates selection"
    );
    assert!(app.take_selection_copy().is_none());

    select(&mut app, &mut terminal);
    let beta = app
        .ws
        .insert_synthetic(SessionSource::Static(StaticSession {
            snapshot: imported_session(),
        }));
    app.sync_session(beta);
    assert!(app.bind_session_view(view, beta));
    frame(&mut app, &mut terminal);
    assert!(
        app.selection.is_none(),
        "switching session invalidates selection"
    );
    assert!(app.take_selection_copy().is_none());

    // Selecting another round changes the ordinary document key.
    let mut app = recording("codex.jsonl");
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let detail = app.win.layout.split(0, Dir::Horizontal, 0.6).unwrap();
    app.set_kind_in(detail, Kind::Detail);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(150, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let area = app
        .hits
        .text_areas
        .iter()
        .find(|area| area.pane == detail)
        .unwrap()
        .rect;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        area.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        area.x + 18,
        area.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        area.x + 18,
        area.y,
    );
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_some());
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    assert!(app.selection.is_none());
    assert!(app.take_selection_copy().is_none());
}
