use super::test_support::*;
use super::*;
use crate::bsp::{Dir, PaneId};
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

// The intended default for an unpinned Detail: the Session view input last reached.
#[test]
fn an_unpinned_detail_reads_the_session_view_input_last_reached() {
    let mut app = app_with_events(3);
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let lower = app.win.layout.split(left, Dir::Vertical, 0.55).unwrap();
    app.set_kind_in(lower, Kind::Wall);
    app.win.layout.set_focus(lower);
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

    let upper = app.win.layout.split(lower, Dir::Horizontal, 0.4).unwrap();
    app.set_kind_in(upper, Kind::Wall);
    frame(&mut app, &mut terminal);
    let target = block_in(&app, upper, 0);
    click(&mut app, target);
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, right).contains("Brick 0"));
    assert!(body_text(&app, &terminal, left).contains("Brick 0"));
    assert_eq!(app.detail_event_index(right), Some(0));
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
    assert_eq!(
        app.detail_view(right).unwrap().pinned,
        Some(first_id.clone())
    );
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
    let live = app.live_id().clone();
    assert_eq!(
        app.detail_id(right),
        live.as_ref().map(|id| app.current_target(id.clone()))
    );
    let third_rect = tile(&app, left, 0).1;
    click(&mut app, third_rect);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.detail_id(right),
        live.as_ref().map(|id| app.current_target(id.clone()))
    );
}

// The unpinned Detail takes both its subject and its presentation from the Session
// view that received the last input, so switching the source switches both.
#[test]
fn switching_the_source_between_views_switches_the_details_mode_and_subject() {
    let mut app = recording("codex.jsonl");
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let detail = app.win.layout.split(right, Dir::Vertical, 0.45).unwrap();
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
    let dot = app.context().rows[0].dot;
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
        app.wall_ids().iter().position(|id| Some(id)
            == match &round.id {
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
        .context()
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
    assert!(matches!(input.id, DetailId::Input { .. }), "{input:?}");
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
    let last = app.wall_ids().len() - 3;
    app.win.views.get_mut(wall).sel = Some(last);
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
    assert_eq!(app.detail_view(right).unwrap().pinned, Some(pinned.clone()));
    assert!(!app.detail_view(right).unwrap().live);

    // Moving the Session input to the other tab does not move the pin.
    let extra_tab = tab_rect(&app, left, Kind::SessionTab(1));
    click(&mut app, extra_tab);
    key(&mut app, KeyCode::Right);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(extra));
    assert_eq!(app.detail_id(right), Some(pinned.clone()));
    assert_eq!(
        app.detail_mode().is_context(),
        app.win.views.get(extra).mode.is_context()
    );

    // A seek that has not revealed the pinned activity waits for it.
    app.seek(Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_view(right).unwrap().pinned, Some(pinned.clone()));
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

#[test]
fn detail_input_and_scrollbars_use_the_receiving_panes_geometry() {
    let mut app = app_with_events(2);
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let below = app.win.layout.split(left, Dir::Vertical, 0.45).unwrap();
    app.set_kind_in(below, Kind::System);
    app.win.layout.set_focus(left);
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
    assert_eq!(
        app.detail_view(left).unwrap().viewport.scroll,
        left_bar.track.height
    );
    mouse(
        &mut app,
        MouseEventKind::ScrollDown,
        right_bar.track.x - 1,
        right_bar.track.y,
    );
    assert_eq!(app.detail_view(right).unwrap().viewport.scroll, 3);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.win.layout.focus(), left);
    assert_eq!(app.detail_view(right).unwrap().viewport.scroll, 3);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.detail_view(right).unwrap().viewport.scroll, 3);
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
    assert_eq!(
        app.detail_view(right).unwrap().viewport.scroll,
        right_bar.max_scroll
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        left_bar.track.x,
        right_bar.track.bottom(),
    );
    assert_eq!(
        app.detail_view(left).unwrap().viewport.scroll,
        left_bar.track.height
    );

    // Resize only the split inside the left side. The right viewport and thumb stay put.
    frame(&mut app, &mut terminal);
    let right_thumb = bar(&app, right).thumb;
    let divider = app
        .hits
        .dividers
        .iter()
        .find(|divider| divider.dir == Dir::Vertical)
        .unwrap();
    app.win.layout.set_ratio(divider.split, 0.62);
    frame(&mut app, &mut terminal);
    assert_ne!(bar(&app, left).track.height, left_bar.track.height);
    assert_eq!(bar(&app, right).thumb, right_thumb);
    assert_eq!(
        app.detail_view(right).unwrap().viewport.scroll,
        right_bar.max_scroll
    );
}

#[test]
fn clock_redraws_only_when_a_running_detail_is_visible() {
    let mut app = app_with_events(1);
    app.animate = false;
    {
        let demo = app.demo_mut().unwrap();
        demo.started = true;
        demo.clock_ms = 0;
        demo.session.total_ms = 2000;
        demo.session.events[0].start_ms = 0;
        demo.session.events[0].dur_ms = 1000;
    }
    app.set_kind(Kind::Wall);
    assert!(!app.advance_session(100));
    assert_eq!(app.next_wakeup(), None);

    app.set_kind(Kind::Detail);
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(100)));
    assert!(app.advance_session(100));
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    frame(&mut app, &mut terminal);
    let pane = app.win.layout.focus();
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
    app.animate = false;
    let started_at = app.events()[1].start_ms;
    {
        let demo = app.demo_mut().unwrap();
        demo.started = true;
        demo.clock_ms = started_at;
        let duration = demo.clock_ms - demo.session.events[0].start_ms + 225;
        demo.session.events[0].dur_ms = duration;
        demo.session.events[0].outcome = data::Outcome::Completed;
    }
    key(&mut app, KeyCode::Char('p'));
    app.view_mut().sel = Some(1);
    app.win.layout.set_focus(right);
    let mut terminal = Terminal::new(TestBackend::new(150, 20)).unwrap();
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("running"));
    assert!(app.next_wakeup().unwrap() <= Duration::from_millis(100));
    assert!(app.advance_session(100));
    frame(&mut app, &mut terminal);
    assert!(body_text(&app, &terminal, left).contains("running"));

    // The completion still needs a redraw when ordinary clock redraws are quiet.
    let missing = app.insert_missing_shell(
        right,
        std::path::PathBuf::from("missing-shell"),
        "unavailable".into(),
    );
    app.set_kind_in(right, Kind::Shell(missing));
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
    let scroll = app.detail_view(left).unwrap().viewport.scroll;
    assert!(scroll > 0);
    app.set_kind(Kind::Wall);
    app.view_mut().sel = Some(1);
    frame(&mut app, &mut terminal);
    app.set_kind(Kind::Detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_view(left).unwrap().viewport.scroll, scroll);
    assert_eq!(app.detail_event(left).unwrap().id, 0);

    app.close_focused_tab();
    assert!(app.detail_view(left).is_none());
    app.set_kind(Kind::Detail);
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_view(left).unwrap().viewport.scroll, 0);
    assert_eq!(app.detail_event(left).unwrap().id, 1);

    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::Char('p'));
    app.close_focused_pane();
    assert!(app.detail_view(right).is_none());
    key(&mut app, KeyCode::Char('p'));
    let saved = app.layout_preferences();
    assert!(app.restore_layout("invalid").is_none());
    assert_eq!(
        app.detail_view(left).unwrap().pinned,
        Some(app.current_target(DetailId::Demo(1)))
    );
    app.restore_layout(&saved).unwrap();
    assert!(app.win.details.is_empty());
    assert!(app.hits.detail_pin_buttons.is_empty());
    frame(&mut app, &mut terminal);
    assert_eq!(app.detail_view(left).unwrap().pinned, None);
}

#[test]
fn removed_event_and_session_restart_clear_pins() {
    let mut app = app_with_events(2);
    let pane = app.win.layout.focus();
    app.set_kind(Kind::Detail);
    app.view_mut().sel = Some(1);
    key(&mut app, KeyCode::Char('p'));
    assert_eq!(
        app.detail_view(pane).unwrap().pinned,
        Some(app.current_target(DetailId::Demo(1)))
    );
    {
        let demo = app.demo_mut().unwrap();
        demo.session.events.swap(0, 1);
    }
    app.view_mut().sel = Some(1);
    assert_eq!(app.detail_event(pane).unwrap().id, 1);
    {
        let demo = app.demo_mut().unwrap();
        demo.session.events.remove(0);
        demo.arrived = 1;
    }
    app.view_mut().sel = Some(0);
    app.prepare_detail(pane);
    assert_eq!(app.detail_view(pane).unwrap().pinned, None);
    assert_eq!(app.detail_event(pane).unwrap().id, 0);

    key(&mut app, KeyCode::Char('p'));
    app.restart_session(Mode::Live);
    assert!(app.win.details.is_empty());
    assert!(app.detail_event(pane).is_none());
}

#[test]
fn answer_viewports_have_independent_wrap_limits_and_page_heights() {
    let mut app = app_with_events(1);
    let (left, right) = two_panes(&mut app, Kind::Answer);
    let below = app.win.layout.split(right, Dir::Vertical, 0.48).unwrap();
    app.set_kind_in(below, Kind::System);
    app.demo_mut().unwrap().session.events[0].question = Some(Question {
        source: QuestionSource::User,
        answer: data::prototype_answer(),
    });
    let mut terminal = Terminal::new(TestBackend::new(74, 21)).unwrap();
    frame(&mut app, &mut terminal);
    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::PageDown);
    let right_viewport = &app.answer_view(right).unwrap();
    let scroll = right_viewport.page.min(right_viewport.max_scroll);
    assert!(scroll > 2);
    assert_eq!(right_viewport.scroll, scroll);
    assert_eq!(app.answer_view(left).unwrap().scroll, 0);
    frame(&mut app, &mut terminal);
    assert_eq!(app.answer_view(right).unwrap().scroll, scroll);
    app.set_kind(Kind::Wall);
    frame(&mut app, &mut terminal);
    app.set_kind(Kind::Answer);
    frame(&mut app, &mut terminal);
    assert_eq!(app.answer_view(right).unwrap().scroll, scroll);
}

#[test]
fn nonflow_detail_cache_reuses_document_and_layout_and_invalidates_on_inputs() {
    use crate::detail_settings::{SectionKind, SectionState};
    use crate::session_view::WallMode;

    let mut app = App::from_session(imported_session());
    let wall = app.win.layout.focus();
    let detail = app.win.layout.split(wall, Dir::Horizontal, 0.58).unwrap();
    app.set_kind_in(detail, Kind::Detail);
    let view = app.view().id();
    app.switch_wall_mode_in(view, WallMode::Context);
    let slot = app
        .context()
        .rows
        .iter()
        .find(|row| row.start != row.dot)
        .expect("fixture needs a context input")
        .start;
    app.win.views.get_mut(view).sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
    frame(&mut app, &mut terminal);
    let counts = |app: &App| {
        let cache = &app.detail_view(detail).expect("detail state").cache;
        (
            cache.document_builds(),
            cache.layout_builds(),
            cache.cached_layout_count(),
            cache.retained_bytes(),
        )
    };
    let (docs, layouts, cached_layouts, retained) = counts(&app);
    assert_eq!(docs, 1, "initial frame builds the document once");
    assert!(layouts >= 1 && layouts <= 2);
    assert!(cached_layouts <= 2);
    assert!(
        retained > 0,
        "cache reports retained document/layout memory"
    );

    // Ordinary repeated redraws do neither document construction nor layout.
    for _ in 0..5 {
        frame(&mut app, &mut terminal);
    }
    assert_eq!(
        counts(&app).0,
        docs,
        "unchanged redraw rebuilt the document"
    );
    assert_eq!(
        counts(&app).1,
        layouts,
        "unchanged redraw recomputed the layout"
    );

    // Scrolling and text selection are transient presentation state.
    app.prepare_detail(detail).viewport.scroll = 2;
    frame(&mut app, &mut terminal);
    assert_eq!(counts(&app).0, docs);
    assert_eq!(counts(&app).1, layouts);
    app.prepare_detail(detail).viewport.scroll = 0;
    frame(&mut app, &mut terminal);
    assert_eq!(counts(&app).0, docs);
    assert_eq!(counts(&app).1, layouts);

    // Context dragging changes wall pan only; the Detail document/layout stay cached.
    let area = wall_body(&app, wall);
    let (cx, cy) = (area.x + area.width / 2, area.y + area.height / 2);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Middle), cx, cy);
    for i in 1..=4u16 {
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Middle),
            cx.saturating_sub(i * 3),
            cy.saturating_sub(i),
        );
        frame(&mut app, &mut terminal);
        assert_eq!(counts(&app).0, docs, "Context drag rebuilt the document");
        assert_eq!(counts(&app).1, layouts, "Context drag recomputed layout");
    }
    mouse(&mut app, MouseEventKind::Up(MouseButton::Middle), cx, cy);

    // A width change replaces the document/layout only when width changes.
    terminal.resize(Rect::new(0, 0, 132, 32)).unwrap();
    terminal.backend_mut().resize(132, 32);
    frame(&mut app, &mut terminal);
    let (docs_w, layouts_w, cached_w, _) = counts(&app);
    assert_eq!(docs_w, docs + 1, "width change must invalidate document");
    assert!(layouts_w > layouts, "width change must recompute layout");
    assert!(cached_w <= 2, "cache keeps at most two width layouts");

    // Disclosure/settings/metadata affect rendered content and invalidate.
    app.detail_view_mut(detail).viewport.metadata = true;
    frame(&mut app, &mut terminal);
    let docs_m = counts(&app).0;
    assert_eq!(docs_m, docs_w + 1, "metadata view invalidation");

    app.detail_settings
        .set_section(SectionKind::Metadata, SectionState::Open);
    frame(&mut app, &mut terminal);
    let docs_s = counts(&app).0;
    assert_eq!(docs_s, docs_m + 1, "settings invalidation");

    app.detail_view_mut(detail)
        .viewport
        .focus_section_path(&["detail-section".to_owned()]);
    frame(&mut app, &mut terminal);
    let docs_e = counts(&app).0;
    assert_eq!(docs_e, docs_s + 1, "disclosure/reveal invalidation");

    // Snapshot revision replacement invalidates the single retained document.
    app.ws.default_session_mut().reproject();
    frame(&mut app, &mut terminal);
    let docs_r = counts(&app).0;
    assert_eq!(docs_r, docs_e + 1, "revision invalidation");
    assert!(counts(&app).2 <= 2, "retained layouts stay bounded");

    // Navigating to another target replaces rather than accumulating caches.
    let other_slot = app
        .context()
        .rows
        .iter()
        .find(|row| row.start != row.dot && row.start != slot)
        .map(|row| row.start)
        .unwrap_or_else(|| app.context().rows[0].dot);
    app.win.views.get_mut(view).sel = Some(other_slot);
    frame(&mut app, &mut terminal);
    let docs_t = counts(&app).0;
    assert_eq!(docs_t, docs_r + 1, "target change invalidation");
    assert!(counts(&app).2 <= 2);

    // Removing the session purges dependent Detail state and its cache.
    let session = app.ws.default_id_for_test();
    assert!(app.remove_session_record(session));
    assert_eq!(
        app.detail_view(detail)
            .map_or(0, |view| view.cache.retained_bytes()),
        0,
        "session removal released cached detail resources"
    );
}

#[test]
fn independent_detail_panes_keep_independent_nonflow_caches() {
    use crate::session_view::WallMode;

    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Detail);
    let view = app.view().id();
    app.switch_wall_mode_in(view, WallMode::Context);
    let slot = app
        .context()
        .rows
        .iter()
        .find(|row| row.start != row.dot)
        .expect("fixture needs a context input")
        .start;
    app.win.views.get_mut(view).sel = Some(slot);
    let mut terminal = Terminal::new(TestBackend::new(160, 36)).unwrap();
    frame(&mut app, &mut terminal);
    let counts = |app: &App, pane| {
        let cache = &app.detail_view(pane).expect("detail state").cache;
        (cache.document_builds(), cache.layout_builds())
    };
    let left_before = counts(&app, left);
    let right_before = counts(&app, right);
    assert_eq!(left_before.0, 1);
    assert_eq!(right_before.0, 1);
    app.prepare_detail(left).viewport.scroll = 3;
    frame(&mut app, &mut terminal);
    assert_eq!(counts(&app, left), left_before);
    assert_eq!(counts(&app, right), right_before);
    let right_key_before = app.detail_view(right).unwrap().cache.retained_bytes();
    app.ws.default_session_mut().reproject();
    frame(&mut app, &mut terminal);
    assert!(counts(&app, left).0 > left_before.0);
    assert!(counts(&app, right).0 > right_before.0);
    assert!(app.detail_view(right).unwrap().cache.retained_bytes() > 0);
    assert!(right_key_before > 0);
}
