use super::test_support::*;
use super::*;
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

fn playback_button(app: &App, action: PlaybackAction) -> Rect {
    app.hits
        .playback_buttons
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("no {action:?} transport control"))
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
        let full = app.wall_ids().len();
        assert!(full > 0);

        // The recording opens at its end, so Toggle restarts it from zero.
        let t = Instant::now();
        app.control_at(PlaybackAction::Toggle, t);
        assert!(app.playback().unwrap().playing());
        play_to(&mut app, t + Duration::from_secs(8));
        frame(&mut app, &mut terminal);
        let early = app.wall_ids().len();
        assert!(early > 0 && early < full, "early={early} full={full}");

        // Park the left wall at the top; let the right one follow the newest rows.
        app.win.layout.set_focus(left);
        let (subject_slot, rect) = tile(&app, left, 0);
        click(&mut app, rect);
        key(&mut app, KeyCode::Home);
        frame(&mut app, &mut terminal);
        let parked_before = position(&app, parked);
        let hidden_before = (
            app.win.views.get(hidden).sel,
            app.win.views.get(hidden).scroll,
            app.win.views.get(hidden).follow,
        );
        // Restarting playback drops the geometry cache too; a tab that is out of
        // sight is never laid out again, so it must stay empty.
        let hidden_geometry = app.win.views.get(hidden).flow.width;
        let subject = app.slot_id(parked, subject_slot);
        app.win.layout.set_focus(right);
        key(&mut app, KeyCode::End);
        frame(&mut app, &mut terminal);
        assert!(app.win.views.get(following).follow);

        let mut observed = (early, app.snapshot().unwrap().raw_records.len(), early);
        for at in [12u64, 20, 40, 80] {
            play_to(&mut app, t + Duration::from_secs(at));
            frame(&mut app, &mut terminal);
            let slots = app.wall_ids().len();
            let records = app.snapshot().unwrap().raw_records.len();
            assert!(
                records > observed.1 || slots != observed.0 || slots > observed.2,
                "{width}: no new data arrived at {at}s"
            );
            observed = (slots, records, slots);
            assert!(slots > 0);
            for view in [parked, following, hidden] {
                assert_eq!(
                    app.win.views.get(view).slots,
                    slots,
                    "{width}: a view missed new data at {at}s"
                );
            }
            // The hidden tab was reindexed without being laid out or moved.
            assert_eq!(
                app.win.views.get(hidden).flow.width,
                hidden_geometry,
                "{width}: the hidden Session tab was laid out at {at}s"
            );
            assert_eq!(hidden_geometry, 0);
            assert_eq!(
                (
                    app.win.views.get(hidden).sel,
                    app.win.views.get(hidden).scroll,
                    app.win.views.get(hidden).follow,
                ),
                hidden_before,
                "{width}: the hidden Session tab lost its inspection state at {at}s"
            );
            // The parked wall keeps its slot; if a new inference brick absorbs the
            // selected activity, the target follows that brick.
            assert_eq!(app.win.views.get(parked).sel, parked_before.0);
            let current = app.slot_id(parked, subject_slot);
            let DetailId::Imported(subject_id) = &subject.id else {
                panic!("the parked subject is an activity");
            };
            let DetailId::Imported(current_id) = &current.id else {
                panic!("the parked target is an activity");
            };
            let projection = app.ws.default_session().projection();
            if current_id != subject_id {
                assert_eq!(
                    projection.brick_slot(subject_id),
                    Some(parked_before.0.unwrap()),
                    "{width}: the substitution was unrelated at {at}s"
                );
            }
            assert_eq!(
                projection.brick_slot(current_id),
                Some(parked_before.0.unwrap())
            );
            assert_eq!(
                (
                    app.win.views.get(parked).scroll,
                    app.win.views.get(parked).follow,
                ),
                (parked_before.1, parked_before.2),
                "{width}: the parked wall moved at {at}s"
            );
            // The following wall advances with the recording.
            let view = app.win.views.get(following);
            let window_h = view.wall_window_h(app.win.window_rows, wall_body(&app, right).height);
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
    assert_eq!(app.win.views.get(hidden).mode, WallMode::Context);
    assert_eq!(app.win.views.get(context).mode, WallMode::Context);
    assert_eq!(app.win.views.get(execution).mode, WallMode::Round);
    // The toggle cleared this view's geometry and it has not been drawn since.
    let drawn_width = app.win.views.get(hidden).flow.width;
    assert_eq!(drawn_width, 0);

    // Restarting playback drops every view's inspection position. The first
    // occurrences then give every view slot 0, which is the position that must
    // survive each later arrival.
    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    play_to(&mut app, t + Duration::from_secs(10));
    frame(&mut app, &mut terminal);
    let hidden_before = (
        app.win
            .views
            .get(hidden)
            .sel
            .map(|i| app.slot_id(hidden, i)),
        app.win.views.get(hidden).scroll,
        app.win.views.get(hidden).left,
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
            app.win.views.get(execution).slots,
            app.wall_ids().len(),
            "{at}s: the Execution view missed new activities"
        );
        assert_eq!(
            app.win.views.get(context).slots,
            app.context().count,
            "{at}s: the Context view missed new occurrences"
        );
        assert_eq!(
            app.win.views.get(hidden).slots,
            app.context().count,
            "{at}s: the hidden Context view missed new occurrences"
        );
        assert_eq!(
            app.win.views.get(execution).flow.count,
            app.wall_ids().len()
        );
        assert_eq!(app.win.views.get(context).flow.count, app.context().count);
        assert_eq!(
            app.win.views.get(hidden).flow.width,
            drawn_width,
            "{at}s: the hidden Context view was laid out"
        );
        assert_eq!(
            (
                app.win
                    .views
                    .get(hidden)
                    .sel
                    .map(|i| app.slot_id(hidden, i)),
                app.win.views.get(hidden).scroll,
                app.win.views.get(hidden).left,
            ),
            hidden_before,
            "{at}s: the hidden Context view lost its inspection state"
        );
        let blocks = drawn_slots(&app, right);
        assert!(blocks.iter().all(|slot| *slot < app.context().count));
        widened |= blocks.iter().any(|slot| *slot >= app.wall_ids().len());
    }
    assert!(
        widened,
        "the Context view never indexed its own, wider domain"
    );
}

#[test]
fn live_over_recording_auto_unfolds_frontier_hidden_section() {
    use crate::detail_settings::{SectionKind, SectionState};
    for flow in [false, true] {
    let mut app = recording("codex.jsonl");
    app.detail_settings.flow = flow;
    let (_left, right) = two_panes(&mut app, Kind::Wall);
    app.set_kind_in(right, Kind::Detail);
    for kind in [
        SectionKind::UserInput,
        SectionKind::Thinking,
        SectionKind::Tool,
        SectionKind::ToolResult,
        SectionKind::Progress,
        SectionKind::FinalAnswer,
    ] {
        app.detail_settings.set_section(kind, SectionState::Hide);
    }
    app.toggle_live(right);
    let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    play_to(&mut app, t + Duration::from_secs(900));
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, right);
    assert!(
        screen.contains("Final Answer") && screen.contains("example"),
        "frontier Final Answer section should auto-unfold in live mode: {screen}"
    );
    app.toggle_live(right);
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, right);
    assert!(
        !screen.contains("Final Answer"),
        "live off restores Hide (flow={flow}): {screen}"
    );
    }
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
    play_to(&mut app, t + Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    // The user picks a round once playback is running.
    let (slot, rect) = tile(&app, left, 2);
    click(&mut app, rect);
    frame(&mut app, &mut terminal);
    assert_eq!(app.default_view_id(), Some(wall));
    let subject = app.slot_id(wall, slot);
    assert_eq!(app.detail_id(right), Some(subject.clone()));
    assert_eq!(
        app.detail_view(right).unwrap().viewport.event,
        Some(subject.clone())
    );

    for at in [45u64, 55, 65] {
        play_to(&mut app, t + Duration::from_secs(at));
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.default_view_id(),
            Some(wall),
            "{at}s: ingestion moved the Detail source"
        );
        assert_eq!(
            app.win.views.get(wall).sel,
            app.slot_in_wall(&subject, WallMode::Round)
        );
        let selected_slot = app.win.views.get(wall).sel.unwrap();
        let selected = app.slot_id(wall, selected_slot);
        assert_eq!(app.detail_id(right), Some(selected.clone()));
        if selected != subject {
            assert_eq!(
                app.slot_in_wall(&subject, WallMode::Round),
                Some(selected_slot),
                "{at}s: detail moved to an unrelated target"
            );
        }
        assert_eq!(
            app.detail_view(right).unwrap().viewport.event,
            Some(selected)
        );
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
        .live_id()
        .clone()
        .map(|id| app.current_target(id))
        .expect("the recording has a live activity");
    assert_eq!(app.detail_id(right), Some(first_live.clone()));
    for at in [60u64, 120, 200] {
        play_to(&mut app, t + Duration::from_secs(at));
        frame(&mut app, &mut terminal);
        let live = app
            .live_id()
            .clone()
            .map(|id| app.current_target(id))
            .expect("a live activity exists");
        let DetailTarget {
            id: DetailId::Imported(id),
            ..
        } = &live
        else {
            panic!("a recording's Live subject is a round");
        };
        assert!(
            app.wall_ids().contains(id),
            "{at}s: Live named a round the recording had not revealed"
        );
        assert_eq!(app.detail_id(right), Some(live));
        let (other_slot, rect) = tile(&app, left, 1);
        click(&mut app, rect);
        frame(&mut app, &mut terminal);
        assert_eq!(app.win.views.get(wall).sel, Some(other_slot));
        assert_eq!(
            app.detail_id(right),
            Some(app.current_target(app.live_id().clone().unwrap())),
            "{at}s: the wall selection steered Live"
        );
        assert_eq!(app.default_view_id(), Some(wall));
    }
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
    app.win.layout.set_focus(left);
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
    app.win.layout.set_focus(right);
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
    let late_execution = app.slot_id(execution, app.win.views.get(execution).sel.unwrap());
    let late_context = app.slot_id(context, app.win.views.get(context).sel.unwrap());

    // Backwards past both subjects: nothing survives, nothing panics.
    app.seek(Duration::from_secs(40));
    frame(&mut app, &mut terminal);
    for view in [execution, context] {
        let seen = app.win.views.get(view);
        assert_eq!(seen.slots, app.slots(seen));
        assert!(
            seen.sel.is_none_or(|slot| slot < seen.slots),
            "a seek left a selection out of bounds"
        );
        assert_eq!(seen.flow.count, seen.slots);
    }
    // The dead selection falls back to the last revealed slot, not to the old subject.
    assert_eq!(
        app.win.views.get(execution).sel,
        Some(app.win.views.get(execution).slots - 1)
    );
    let clamped = app.slot_id(execution, app.win.views.get(execution).sel.unwrap());
    assert_ne!(clamped, late_execution, "a dead subject came back");
    assert!(app
        .win
        .views
        .get(context)
        .sel
        .is_none_or(|slot| slot < app.win.views.get(context).slots));

    // Forward again: the clamped subject is preserved by identity; the old one is not
    // restored by a manual selection (only a pin waits for its subject).
    app.seek(Duration::MAX);
    frame(&mut app, &mut terminal);
    assert_eq!(
        app.win
            .views
            .get(execution)
            .sel
            .map(|i| app.slot_id(execution, i)),
        Some(clamped.clone())
    );
    assert_ne!(
        app.win
            .views
            .get(execution)
            .sel
            .map(|i| app.slot_id(execution, i)),
        Some(late_execution)
    );
    assert!(app
        .win
        .views
        .get(context)
        .sel
        .is_none_or(|slot| slot < app.win.views.get(context).slots));
    assert_ne!(
        app.win
            .views
            .get(context)
            .sel
            .map(|i| app.slot_id(context, i)),
        Some(late_context),
        "a dead occurrence came back"
    );

    // Empty recording: no selection anywhere until activities arrive again.
    app.seek(Duration::ZERO);
    frame(&mut app, &mut terminal);
    assert_eq!(app.wall_ids().len(), 0);
    for view in [execution, context] {
        assert_eq!(app.win.views.get(view).sel, None);
        assert_eq!(app.win.views.get(view).slots, 0);
        assert_eq!(app.win.views.get(view).scroll, 0);
    }
    app.seek(Duration::from_secs(1));
    frame(&mut app, &mut terminal);
    for view in [execution, context] {
        let seen = app.win.views.get(view);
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
            .is_some_and(|id| app.win.views.get(id).mode.is_context()));
    }
    let t = Instant::now();
    for app in [&mut played, &mut sought] {
        app.control_at(PlaybackAction::Toggle, t);
    }
    play_to(&mut played, t + Duration::from_secs(40));
    sought.seek(Duration::from_secs(40));
    assert_eq!(
        played.playback().unwrap().elapsed(),
        Duration::from_secs(40)
    );
    assert_eq!(
        sought.playback().unwrap().elapsed(),
        Duration::from_secs(40)
    );
    assert_eq!(played.wall_ids(), sought.wall_ids());
    assert_eq!(played.context().count, sought.context().count);
    assert_eq!(played.context().references, sought.context().references);
    assert_eq!(played.live_id(), sought.live_id());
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
        let (left, right) = (played.win.views.get(a), sought.win.views.get(b));
        assert_eq!(left.slots, right.slots);
        assert_eq!(left.mode, right.mode);
        assert_eq!(left.sel, right.sel);
        assert_eq!(left.scroll, right.scroll);
        assert_eq!(left.follow, right.follow);
    }
    assert_eq!(played.win.views.len(), 2);
    assert_eq!(sought.win.views.len(), 2);
}

#[test]
fn live_auto_unfold_targets_the_animating_section_not_a_waiting_hidden_one() {
    use crate::detail_settings::{SectionKind, SectionState};
    use serde_json::json;
    let stamp = |ms: u64| format!("2026-01-01T00:00:{:02}.{:03}Z", ms / 1000, ms % 1000);
    let rows = [
        json!({"timestamp":stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        json!({"timestamp":stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"go"}}),
        json!({"timestamp":stamp(1000),"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","id":"m1","phase":"commentary","response_id":"r1","content":"AAAAAAAAAAAAAAAAAAAA","duration_ms":1200,"time_to_first_token_ms":200}}),
        json!({"timestamp":stamp(1000),"type":"response_item","metadata":{"history_sequence":3,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","id":"m2","phase":"final_answer","response_id":"r1","content":"BBBBBBBBBBBBBBBBBBBB","duration_ms":1200,"time_to_first_token_ms":200}}),
        json!({"timestamp":stamp(10000),"type":"world_state"}),
    ];
    let mut bytes = String::new();
    for row in rows {
        bytes.push_str(&row.to_string());
        bytes.push('\n');
    }
    let dir = crate::temp::TestDir::new("live-auto-unfold-animating");
    let path = dir.join("recording.jsonl");
    std::fs::write(&path, bytes).unwrap();
    for flow in [false, true] {
        let mut app = App::load_recording("codex", &path).unwrap();
        app.open_prompt_workspace();
        app.detail_settings.flow = flow;
        app.detail_settings
            .set_section(SectionKind::Progress, SectionState::Open);
        app.detail_settings
            .set_section(SectionKind::FinalAnswer, SectionState::Hide);
        let (_left, right) = two_panes(&mut app, Kind::Wall);
        app.set_kind_in(right, Kind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
        frame(&mut app, &mut terminal);
        let (_, live) = app.hits.live_buttons[0];
        click(&mut app, live);
        frame(&mut app, &mut terminal);
        let t = Instant::now();
        app.control_at(PlaybackAction::Toggle, t);
        app.advance_playback(t + Duration::from_millis(1300));
        frame(&mut app, &mut terminal);
        let early = body_text(&app, &terminal, right);
        assert!(
            early.contains("Progress") && early.contains("AAAAAAA"),
            "flow={flow}: progress section should animate first: {early}"
        );
        assert!(
            !early.contains("BBBB"),
            "flow={flow}: waiting hidden Final Answer revealed early: {early}"
        );
        app.advance_playback(t + Duration::from_millis(2000));
        frame(&mut app, &mut terminal);
        let later = body_text(&app, &terminal, right);
        assert!(
            later.contains("Final Answer") && later.contains("BB"),
            "flow={flow}: animating hidden Final Answer should auto-unfold: {later}"
        );
        assert!(
            !later.contains(&"B".repeat(20)),
            "flow={flow}: Final Answer should still be partial: {later}"
        );
    }
}
