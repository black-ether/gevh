use super::test_support::*;
use super::*;
use crate::bsp::{Dir, PaneId};
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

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
    assert_eq!(app.win.views.len(), 1);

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
    app.win.layout.set_focus(left);
    app.set_kind_in(left, Kind::SessionTab(2));
    app.toggle_wall_in(second_extra);
    assert_eq!(app.win.views.get(second_extra).mode, WallMode::Context);
    app.close_focused_tab();
    assert_eq!(app.view_id(left, Some(2)), None);
    assert!(!app.win.views.contains(second_extra));
    assert_eq!(app.view_id(left, Some(1)), Some(first_extra));
    assert_eq!(app.win.views.get(first_extra).mode, WallMode::Execution);

    // Closing a pane takes every view it owned, and no other pane's.
    app.win.layout.set_focus(right);
    app.close_focused_pane();
    assert!(!app.win.views.contains(right_view));
    assert!(app.win.views.contains(left_view));
    assert!(app.win.views.contains(first_extra));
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
    assert_eq!(
        app.win.views.get(left_view).mode,
        WallMode::Execution,
        "the left pane kept Execution"
    );
    assert_eq!(
        app.win.views.get(right_view).mode,
        WallMode::Context,
        "the right pane shows Context"
    );
    assert_ne!(app.wall_ids().len(), app.context().count);
    assert_eq!(app.win.views.get(left_view).slots, app.wall_ids().len());
    assert_eq!(app.win.views.get(right_view).slots, app.context().count);

    let body = |pane: PaneId| {
        app.hits
            .wall_bodies
            .iter()
            .find(|(id, _)| *id == pane)
            .unwrap()
            .1
    };
    assert_ne!(body(left).width, body(right).width);
    assert_eq!(app.win.views.get(left_view).flow.width, body(left).width);
    assert_eq!(app.win.views.get(right_view).flow.width, body(right).width);
    assert_eq!(
        app.win.views.get(left_view).flow.count,
        app.win.views.get(left_view).slots
    );
    assert_eq!(
        app.win.views.get(right_view).flow.count,
        app.win.views.get(right_view).slots
    );

    // Context numbers its rows and indexes slots past the Execution projection.
    let context_text = body_text(&app, &terminal, right);
    assert!(context_text.contains("01"), "{context_text}");
    assert!(app
        .hits
        .blocks
        .iter()
        .any(|(slot, _)| *slot >= app.wall_ids().len()));
    assert!(app
        .hits
        .blocks
        .iter()
        .all(|(slot, _)| *slot < app.context().count));

    // Leaving Context on the right leaves the left pane where it was.
    click(&mut app, button);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(right_view).mode, WallMode::Execution);
    assert_eq!(app.win.views.get(right_view).slots, app.wall_ids().len());
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Execution);
    assert_eq!(app.win.views.get(left_view).slots, app.wall_ids().len());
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
    assert_eq!(app.win.views.get(extra).mode, WallMode::Context);
    assert_eq!(app.win.views.get(extra).slots, app.context().count);
    assert_eq!(
        app.win.views.get(wall).mode,
        WallMode::Execution,
        "the pane's Session tab kept Execution"
    );
    assert_eq!(app.win.views.get(wall).slots, app.wall_ids().len());

    let tab = |app: &App, kind: Kind| {
        let id = app.tab_id_for_kind(0, kind).unwrap();
        app.hits
            .tabs
            .iter()
            .find(|(tab, pane, _)| *tab == id && *pane == 0)
            .unwrap()
            .2
    };
    // Switching away and back restores each tab's own mode.
    let wall_tab = tab(&app, Kind::Wall);
    click(&mut app, wall_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::Wall);
    assert_eq!(app.win.views.get(wall).mode, WallMode::Execution);
    assert_eq!(app.win.views.get(extra).mode, WallMode::Context);

    let extra_tab = tab(&app, Kind::SessionTab(1));
    click(&mut app, extra_tab);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(0), Kind::SessionTab(1));
    assert_eq!(
        app.win.views.get(extra).mode,
        WallMode::Context,
        "S1 came back showing Context"
    );
    assert_eq!(app.win.views.get(extra).slots, app.context().count);
    assert_eq!(app.win.views.get(extra).flow.count, app.context().count);
    assert_eq!(app.win.views.get(wall).flow.count, app.wall_ids().len());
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
    assert_eq!(app.win.views.get(right_view).mode, WallMode::Context);
    let execution_id = app
        .win
        .views
        .get(left_view)
        .sel
        .map(|slot| app.wall_ids()[slot].clone())
        .expect("the Execution view has a selection");
    let context_slot = app
        .win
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
    app.install_snapshot(updated);
    app.sync_wall();

    assert_eq!(app.wall_ids().len(), expected.0);
    assert_eq!(app.context().count, expected.1);
    assert_eq!(app.win.views.get(left_view).slots, app.wall_ids().len());
    assert_eq!(app.win.views.get(right_view).slots, app.context().count);
    assert_eq!(
        app.win
            .views
            .get(left_view)
            .sel
            .map(|slot| app.wall_ids()[slot].clone()),
        Some(execution_id),
        "the Execution view kept the activity it was inspecting"
    );
    assert_eq!(
        app.win
            .views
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
    assert_eq!(app.win.views.get(left_view).flow.width, body(left).width);
    assert_eq!(app.win.views.get(right_view).flow.width, body(right).width);
    assert_eq!(
        app.win.views.get(left_view).flow.count,
        app.win.views.get(left_view).slots
    );
    assert_eq!(
        app.win.views.get(right_view).flow.count,
        app.win.views.get(right_view).slots
    );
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
    assert_eq!(app.win.views.get(extra).mode, WallMode::Context);
    let wall_before = inspection(&app, wall_view);
    assert_eq!(wall_before.mode, WallMode::Execution);

    // Alt+W closes S1 and takes its view with it.
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    frame(&mut app, &mut terminal);
    assert!(!app.win.views.contains(extra));
    assert_eq!(inspection(&app, wall_view), wall_before);

    // Reopening gives a fresh view; identities are never reused and the
    // surviving view keeps its position.
    app.add_session_tab(0);
    frame(&mut app, &mut terminal);
    let reopened = app.view_id(0, Some(1)).unwrap();
    assert_ne!(reopened, extra);
    assert_eq!(app.win.views.get(reopened).mode, WallMode::Execution);
    assert_eq!(inspection(&app, wall_view), wall_before);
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
        .win
        .tabs
        .iter()
        .find_map(|(&pane, strip)| {
            strip
                .active_tab()
                .is_some_and(|tab| tab.legacy_kind() == Kind::System)
                .then_some(pane)
        })
        .expect("the demo prompt workspace has a System pane");
    let wall_view = app.view_id(0, None).unwrap();
    let system_view = app
        .session_view(system)
        .expect("the System pane keeps its own Session tab");

    app.win.layout.set_focus(system);
    app.handle_paste("Explain this change");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
    frame(&mut app, &mut terminal);
    assert!(app.demo().unwrap().started);
    let question = app.events().len() - 1;
    assert_eq!(app.win.views.get(wall_view).sel, Some(question));
    assert!(app.win.views.get(wall_view).follow);
    assert_eq!(
        app.win.views.get(system_view).sel,
        None,
        "the hidden Session tab absorbed the reveal"
    );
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
    app.win.layout.set_focus(left);
    key(&mut app, KeyCode::Char('t'));
    frame(&mut app, &mut terminal);
    let execution_size = app.win.views.get(execution).size;
    let context_size = app.win.views.get(context).size;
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
    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::End);
    frame(&mut app, &mut terminal);
    assert!(app.win.views.get(context).follow);
    assert_eq!(app.win.views.get(execution).sel, Some(first));
    assert_eq!(app.win.views.get(execution).scroll, 0);

    // Completion keeps every view's position and stops the clock.
    play_to(&mut app, t + Duration::from_secs(3600));
    frame(&mut app, &mut terminal);
    assert!(!app.playback().unwrap().playing());
    assert!(app.snapshot().is_some());
    assert_eq!(app.win.views.get(execution).sel, Some(first));
    assert_eq!(app.win.views.get(execution).scroll, 0);
    assert!(!app.win.views.get(execution).follow);
    assert!(app.win.views.get(context).follow);
    assert_eq!(
        app.win.views.get(execution).slots,
        app.wall_ids().len(),
        "completion left a view short of the recording"
    );

    // Restarting drops inspection in every view, keeps appearance and the pins.
    // Asserted before the next draw, which legitimately rebuilds geometry.
    app.control_at(PlaybackAction::Toggle, t + Duration::from_secs(3601));
    assert!(app.playback().unwrap().playing());
    for view in [execution, context] {
        let seen = app.win.views.get(view);
        for mode in WallMode::ALL {
            let state = seen.state(mode);
            assert!(state.sel.is_none_or(|slot| slot < state.slots));
            assert_eq!(state.scroll, 0, "restart kept a scroll position");
            assert!(!state.follow, "restart kept Follow");
            assert_eq!(state.left, 0, "restart kept a horizontal pan");
            assert!(!state.context_panned);
            assert!(
                state.wall_anchor.is_none(),
                "restart kept a saved mode anchor"
            );
            assert!(!state.reveal_mapped);
            assert_eq!(state.flow.width, 0, "restart kept geometry");
        }
    }
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(execution).size, execution_size);
    assert_eq!(app.win.views.get(context).size, context_size);
    assert_eq!(app.win.views.get(execution).mode, WallMode::Execution);
    assert_eq!(app.win.views.get(context).mode, WallMode::Context);
    assert!(app.wall_ids().len() < 8);

    // Seeking within the same recording keeps Follow and size; only positions move.
    app.seek(Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    assert!(app.wall_ids().len() > 8);
    assert_eq!(app.win.views.get(execution).size, execution_size);
    for view in [execution, context] {
        let seen = app.win.views.get(view);
        assert!(seen.sel.is_none_or(|slot| slot < seen.slots));
        assert_eq!(seen.flow.count, seen.slots);
    }

    // A replaced session starts from fresh views, not from the old inspection state.
    let fresh = App::from_session(imported_session());
    assert_eq!(fresh.win.views.len(), 1);
    let only = fresh.view_id(0, None).unwrap();
    assert_eq!(fresh.default_view_id(), Some(only));
    assert_eq!(fresh.win.views.get(only).sel, Some(0));
    assert!(!fresh.win.views.get(only).follow);
    let fresh_context = fresh.win.views.get(only).state(WallMode::Context);
    assert!(fresh_context.sel.is_none());
    assert_eq!(fresh_context.scroll, 0);
    assert!(fresh_context.wall_anchor.is_none());
    assert_eq!(fresh.win.session_focus, None);
    let demo = App::new();
    let only = demo.view_id(0, None).unwrap();
    assert_eq!(demo.win.views.get(only).sel, None);
    assert!(demo.win.views.get(only).follow);
}

// Restarting the stream itself (`r`, or the `s` mode switch) is the same reset as a
// recording restart: positions that name the previous session's slots go, while the
// display mode and brick size stay. Follow stays on because a live stream should
// track the new one.
#[test]
fn restarting_the_demo_stream_drops_positions_that_name_the_old_session() {
    let mut app = app_with_events(4);
    let stale = app.current_target(DetailId::Demo(1));
    {
        let view = app.view_mut();
        view.set_mode(WallMode::Context);
        view.size = Size::Large;
        view.left = 6;
        view.context_panned = true;
        view.wall_anchor = Some((stale.clone(), 3));
        view.reveal_mapped = true;
        let execution = view.state_mut(WallMode::Execution);
        execution.size = Size::Compact;
        execution.sel = Some(0);
        execution.scroll = 4;
        execution.follow = false;
        execution.wall_anchor = Some((stale, 2));
    }

    app.restart_session(Mode::Live);

    let view = app.view();
    assert_eq!(
        view.mode,
        WallMode::Context,
        "the restart changed the display mode"
    );
    assert_eq!(view.size, Size::Large, "the restart changed the brick size");
    assert_eq!(view.left, 0, "a Context pan survived the restart");
    assert!(!view.context_panned);
    assert!(view.wall_anchor.is_none());
    assert!(!view.reveal_mapped);
    assert!(view.sel.is_none());
    assert!(view.follow, "a live stream should follow after a restart");
    let execution = view.state(WallMode::Execution);
    assert_eq!(
        execution.size,
        Size::Compact,
        "the restart changed the other mode's brick size"
    );
    assert!(execution.sel.is_none());
    assert_eq!(execution.scroll, 0);
    assert!(execution.wall_anchor.is_none());
    assert!(!execution.reveal_mapped);
}

// The source can disappear under an unpinned Detail. The fallback is the first
// surviving view; with no Session view left the workspace still renders, and a
// reopened one resumes normal Detail operation.
#[test]
fn closing_the_source_falls_back_and_closing_every_session_view_is_safe() {
    let mut app = recording("codex.jsonl");
    let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
    app.add_session_tab(0);
    let detail = app.win.layout.split(0, Dir::Horizontal, 0.5).unwrap();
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
    assert!(!app.win.views.contains(extra));
    assert_eq!(app.default_view_id(), Some(wall_view));
    let fallback = app
        .win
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
    app.win.layout.set_focus(detail);
    app.set_kind_in(detail, Kind::Wall);
    frame(&mut app, &mut terminal);
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    frame(&mut app, &mut terminal);
    assert_eq!(app.kind_in(detail), Kind::Detail);
    assert_eq!(
        app.win.views.ids().count(),
        0,
        "a Session view outlived its tab"
    );
    assert_eq!(app.default_view_id(), None);
    assert!(!app.detail_in_context());
    assert_eq!(app.detail_id(detail), None);
    assert_eq!(app.detail_view(detail).unwrap().viewport.event, None);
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
    assert_eq!(app.win.views.get(reopened).sel, Some(0));
    assert_eq!(app.detail_id(detail), Some(app.slot_id(reopened, 0)));
    let (slot, rect) = tile(&app, 0, 3);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(reopened));
    assert_eq!(app.detail_id(detail), Some(app.slot_id(reopened, slot)));
    assert!(app.hits.wall_bodies.iter().any(|(pane, _)| *pane == 0));
}

#[test]
fn follow_views_share_session_selection_until_one_is_pinned() {
    let mut app = app_with_events(2);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let wall = app.win.layout.split(left, Dir::Vertical, 0.68).unwrap();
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
    assert_eq!(app.win.layout.focus(), right);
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
    let detail_tab_id = app
        .tab_id_for_kind(right, Kind::Detail)
        .expect("the right pane has a Detail tab");
    let detail_tab = app
        .hits
        .tabs
        .iter()
        .find(|(id, pane, _)| *id == detail_tab_id && *pane == right)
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
