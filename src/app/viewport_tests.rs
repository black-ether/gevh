use super::test_support::*;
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
    let wall = app.wall_ids().to_vec();
    assert_eq!(wall.len(), 5, "the detached assistant is standalone");
    let position = |app: &App, id: &str| {
        app.wall_ids()
            .iter()
            .position(|candidate| candidate == id)
            .unwrap()
    };
    let tool = ids[3].clone();
    let end = ids[4].clone();
    let tool_slot = position(&app, &tool);
    let end_slot = position(&app, &end);
    app.view_mut().sel = Some(end_slot);
    app.toggle_detail_pin(0);
    app.view_mut().sel = Some(tool_slot);
    app.view_mut().scroll = 1;
    app.prepare_detail(1).viewport.scroll = 7;
    app.installed_snapshot_mut().unwrap().activities[1].links = links;
    app.sync_wall();
    let projected = app.wall_ids().to_vec();
    assert_eq!(
        projected,
        vec![ids[0].clone(), ids[2].clone(), tool.clone(), end.clone()],
        "the detached assistant joins its inference brick on reprojection"
    );
    let tool_slot = position(&app, &tool);
    let end_slot = position(&app, &end);
    assert_eq!(app.view().sel, Some(tool_slot));
    assert_eq!(
        app.slot_id(app.view().id(), tool_slot).id,
        DetailId::Imported(tool.clone())
    );
    assert_eq!(app.view().scroll, 1);
    assert_eq!(
        app.detail_id(0),
        Some(app.current_target(DetailId::Imported(end.clone())))
    );
    assert_eq!(
        app.detail_id(1),
        Some(app.current_target(DetailId::Imported(tool.clone())))
    );
    assert_eq!(
        app.slot_in_wall(
            &app.current_target(DetailId::Imported(end.clone())),
            WallMode::Execution
        ),
        Some(end_slot)
    );
    assert_eq!(
        app.slot_in_wall(
            &app.current_target(DetailId::Imported(ids[1].clone())),
            WallMode::Execution
        ),
        app.slot_in_wall(
            &app.current_target(DetailId::Imported(ids[2].clone())),
            WallMode::Execution
        )
    );
    assert_eq!(app.prepare_detail(1).viewport.scroll, 7);
    app.refresh_layout(app.view().id(), 6);
    assert_eq!(app.view().scroll, 0);
    app.refresh_layout(app.view().id(), 3);
    assert_eq!(app.view().scroll, 1);
    app.toggle_detail_pin(0);
    assert_eq!(app.detail_id(0), app.detail_id(1));
    assert!(app
        .installed_snapshot()
        .unwrap()
        .execution()
        .map(|a| &a.id)
        .eq(&ids));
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
    let text = body_text(&app, &terminal, detail);
    assert!(
        text.contains("Action")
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
    assert!(app.take_selection_copy().unwrap().contains("Action"));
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
    app.win.layout.set_focus(0);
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
    assert!(app.ws.shells.is_empty());
    assert_eq!(app.view().sel, Some(1));
    assert_eq!(app.next_wakeup(), None);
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
                    if app.view().mode.is_context() {
                        assert!(*slot < app.context().count, "{width}x{height} ctx {slot}");
                    } else {
                        assert!(*slot < app.wall_ids().len(), "{width}x{height} exec {slot}");
                    }
                    assert!(rect.width > 0 && rect.height > 0);
                }
            }
            app.toggle_wall();
        }
    }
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
    assert!(before[0].1.sel.is_some() && before[2].1.mode == WallMode::Context);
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
    let mut grown = app.installed_snapshot().unwrap().clone();
    let mut reader =
        crate::session::Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    reader.push(
        br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"more"}}
"#,
    );
    let extra_session = reader.finish();
    grown.activities.extend(extra_session.activities);
    app.install_snapshot(grown);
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
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Context);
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
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Execution);
    assert_eq!(position(&app, left_view), execution_position);

    // Context comes back at its own position.
    click(&mut app, mode);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Context);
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
        app.win.views.get(left_view).flow.width,
        wall_body(&app, left).width
    );
    assert_eq!(
        app.win.views.get(right_view).flow.width,
        wall_body(&app, right).width
    );
    assert_eq!(identity(&app, left_view).unwrap(), left_subject);
    assert_eq!(identity(&app, right_view).unwrap(), right_subject);

    // Zoom re-flows the focused pane at the full width without touching the other.
    let hidden = inspection(&app, left_view);
    app.win.layout.set_focus(right);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(right));
    assert!(wall_body(&app, right).width > widths.1);
    assert_eq!(
        app.win.views.get(right_view).flow.width,
        wall_body(&app, right).width
    );
    assert_eq!(inspection(&app, left_view), hidden);

    // Leaving zoom restores both widths and both positions.
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), None);
    assert_eq!(
        app.win.views.get(left_view).flow.width,
        wall_body(&app, left).width
    );
    assert_eq!(
        app.win.views.get(right_view).flow.width,
        wall_body(&app, right).width
    );
    assert_eq!(identity(&app, left_view).unwrap(), left_subject);
    assert_eq!(identity(&app, right_view).unwrap(), right_subject);
}

// ---- L4.0d: shared updates, playback and Detail linking ----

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

fn row_text(terminal: &Terminal<TestBackend>, y: u16, x: u16, width: u16) -> String {
    let buffer = terminal.backend().buffer();
    (x..x + width)
        .map(|column| buffer[(column, y)].symbol().to_owned())
        .collect()
}

#[test]
fn zoom_maximizes_the_focused_pane_and_restores_the_nested_split() {
    let mut app = app_with_events(4);
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.62).unwrap();
    let bottom = app.win.layout.split(right, Dir::Vertical, 0.45).unwrap();
    app.win.layout.set_ratio(2, 0.31);
    app.set_kind_in(left, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    app.set_kind_in(bottom, Kind::Answer);
    let mut terminal = Terminal::new(TestBackend::new(140, 36)).unwrap();
    frame(&mut app, &mut terminal);

    let tree = app.hits.tree.unwrap().0;
    let before = app.hits.pane_rects.clone();
    let ratios = app.win.layout.ratio_of(1).zip(app.win.layout.ratio_of(2));
    assert_eq!(before.len(), 3);

    app.win.layout.set_focus(right);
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
    let detail_id = app
        .tab_id_for_kind(right, Kind::Detail)
        .expect("the right pane has a Detail tab");
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|(id, owner, _)| *owner == right && *id == detail_id)
        .expect("the zoomed pane keeps its tab strip");
    assert!(tab.2.y > tree.y && tab.2.y < tree.bottom());
    assert!(
        row_text(&terminal, tree.y, tree.x, tree.width).contains("ZOOM"),
        "the zoom indicator is drawn on the maximized border"
    );
    // Zoom is presentation: the tree, its ratios and the saved layout are untouched.
    assert_eq!(
        app.win.layout.ratio_of(1).zip(app.win.layout.ratio_of(2)),
        ratios
    );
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
    app.win.layout.set_focus(left);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);

    let tree = app.hits.tree.unwrap().0;
    assert_eq!(app.hits.pane_rects, [(left, tree)]);
    let wall_id = app
        .tab_id_for_kind(left, Kind::Wall)
        .expect("the left pane has a Session tab");
    let session_tab = app
        .hits
        .tabs
        .iter()
        .find(|(id, owner, _)| *owner == left && *id == wall_id)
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
    assert_eq!(app.win.layout.focus(), left);
}

#[test]
fn zoom_follows_window_resizing() {
    let mut app = app_with_events(3);
    let (left, _right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(left);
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
        app.win
            .layout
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
    app.win.layout.set_focus(left);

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
    assert_eq!(app.win.layout.focus(), right);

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
        .detail_view(right)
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
    assert_eq!(app.win.layout.focus(), right);
    let scroll_after = app
        .detail_view(right)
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
    assert_eq!(app.win.layout.focus(), left);
    assert!(app.current_geometry());
}

#[test]
fn zoom_resizes_the_terminal_pty_and_restores_its_dimensions() {
    let mut app = App::new();
    let wall = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let shell_pane = app.win.layout.focus();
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
    let normal = app.ws.shells[&shell].dimensions();
    assert_eq!(normal, (normal_body.width - 1, normal_body.height));

    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    let zoom_body = body(&app);
    let zoomed = app.ws.shells[&shell].dimensions();
    assert_eq!(zoomed, (zoom_body.width - 1, zoom_body.height));
    assert!(
        zoomed.0 > normal.0 && zoomed.1 >= normal.1,
        "the maximized pty should grow: {normal:?} -> {zoomed:?}"
    );

    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.ws.shells[&shell].dimensions(),
        normal,
        "restoring the split restores the pty dimensions"
    );
}

#[test]
fn a_hidden_shell_keeps_running_while_its_neighbour_is_zoomed() {
    let mut app = App::new();
    let wall = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let shell_pane = app.win.layout.focus();
    let shell = app.focused_shell_id();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);

    app.win.layout.set_focus(wall);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(wall));
    assert!(
        !app.hits.bodies.iter().any(|(id, _, _)| *id == shell_pane),
        "the shell pane is hidden while the wall is zoomed"
    );

    {
        let tab = app.ws.shells.get_mut(&shell).unwrap();
        tab.paste("echo ZOOM_BACKGROUND");
        tab.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }
    let painted = |app: &App| {
        app.ws.shells[&shell]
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
    assert_eq!(app.win.layout.pane_count(), 2);
    assert!(app.ws.shells[&shell].exit.is_none());
}

#[test]
fn closing_the_zoomed_pane_restores_a_valid_workspace() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(right);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(right));

    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL), 5);
    assert_eq!(app.win.layout.pane_count(), 1);
    assert_eq!(app.win.layout.focus(), left);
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
        assert_eq!(app.hits.pane_rects, [(app.win.layout.focus(), tree)]);
        assert_eq!(app.layout_preferences(), before);
    }
}

#[test]
fn repeated_zoom_toggles_restore_the_layout_and_never_persist_the_override() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    app.win.layout.split(right, Dir::Vertical, 0.42);
    app.win.layout.set_ratio(2, 0.66);
    app.win.layout.set_focus(left);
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
    assert_eq!(
        restored.win.layout.preferences(),
        app.win.layout.preferences()
    );
}

#[test]
fn zoom_ends_when_focus_leaves_the_maximized_pane() {
    let mut app = app_with_events(3);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    app.set_kind_in(left, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(right);
    alt_z(&mut app);
    frame(&mut app, &mut terminal);
    assert_eq!(app.zoomed(), Some(right));

    // Esc returns to Session, which is a different pane, so the override ends.
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 5);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.layout.focus(), left);
    assert_eq!(app.zoomed(), None);
    assert_eq!(
        app.hits.pane_rects,
        app.win
            .layout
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
