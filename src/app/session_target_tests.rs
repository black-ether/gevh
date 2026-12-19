//! L4.1b: session-qualified views, inspection targets and resolution boundaries.
//!
//! Synthetic session records are inserted directly into the registry to prove
//! identity isolation without enabling concurrent production ingestion.

use super::test_support::inspection;
use super::*;
use crate::bsp::Dir;
use crate::session::Session as Snapshot;
use std::path::Path;

fn codex_session() -> Snapshot {
    crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap()
}

fn gev_session(fixture: &str) -> Snapshot {
    crate::session::import("gev", Path::new(fixture)).unwrap()
}

fn synthetic(snapshot: Snapshot) -> SessionSource {
    SessionSource::Static(StaticSession { snapshot })
}

fn detail_pane(app: &mut App) -> crate::bsp::PaneId {
    let pane = app.win.layout.split(0, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(pane, pane::Kind::Detail);
    pane
}

#[test]
fn every_session_view_binds_to_a_valid_session() {
    let mut app = App::new();
    let session = app.current_session_id();
    app.add_session_tab(0);
    let views: Vec<_> = app.win.views.ids().collect();
    assert_eq!(views.len(), 2);
    for &view in &views {
        assert_eq!(app.win.views.get(view).session, Some(session));
        assert!(app.ws.get(session).is_some());
        assert_eq!(app.view_session(view), session);
    }

    // The replacement path rebinds the view to the fresh session identity.
    app.install_snapshot(Snapshot::default());
    let replacement = app.current_session_id();
    assert_ne!(replacement, session);
    assert!(app.ws.get(session).is_none());
    assert!(app.ws.get(replacement).is_some());
    for &view in &views {
        assert_eq!(app.win.views.get(view).session, Some(replacement));
        assert!(app
            .ws
            .get(app.win.views.get(view).session.unwrap())
            .is_some());
    }

    // Closing both open Session tabs drops both views; reopening binds a fresh
    // view to the live record.
    app.close_focused_tab();
    app.close_focused_tab();
    assert_eq!(app.win.views.len(), 0);
    app.set_kind(pane::Kind::Wall);
    let reopened = app.view_id(0, None).unwrap();
    assert_eq!(app.win.views.get(reopened).session, Some(replacement));
    assert!(app
        .ws
        .get(app.win.views.get(reopened).session.unwrap())
        .is_some());
}

#[test]
fn two_views_of_one_session_share_its_authoritative_projection() {
    let mut app = App::from_session(codex_session());
    let session = app.current_session_id();
    app.add_session_tab(0);
    let views: Vec<_> = app.win.views.ids().collect();
    assert_eq!(views.len(), 2);
    for &view in &views {
        assert_eq!(app.win.views.get(view).session, Some(session));
    }
    let first = app.view_record(views[0]).unwrap().projection();
    let second = app.view_record(views[1]).unwrap().projection();
    assert!(
        std::ptr::eq(first, second),
        "views should share one projection"
    );
    assert_eq!(app.win.views.get(views[0]).slots, app.wall_ids().len());
    assert_eq!(app.win.views.get(views[1]).slots, app.wall_ids().len());
}

#[test]
fn matching_activity_ids_in_two_records_never_resolve_across_sessions() {
    let full = codex_session();
    let probe = App::from_session(full.clone());
    let shared = probe
        .wall_ids()
        .iter()
        .find(|id| {
            full.resolve(id)
                .is_some_and(|activity| activity.round.is_none())
        })
        .cloned()
        .expect("a standalone projected brick");
    let mut second = full.clone();
    // Same activity identities, different display order: the shared id lands on
    // a different projected slot in the second record.
    let moved = second
        .activities
        .iter()
        .position(|activity| activity.id == shared)
        .map(|index| second.activities.remove(index))
        .unwrap();
    second.activities.push(moved);
    let mut app = App::from_session(full);
    let first_session = app.current_session_id();
    let second_session = app.ws.insert_synthetic(synthetic(second));
    assert_ne!(first_session, second_session);

    let first_view = app.view_id(0, None).unwrap();
    let second_view = app.win.views.allocate(second_session);
    app.sync_session(second_session);
    let first_ids = app
        .ws
        .get(first_session)
        .unwrap()
        .projection()
        .wall_ids
        .clone();
    let second_ids = app
        .ws
        .get(second_session)
        .unwrap()
        .projection()
        .wall_ids
        .clone();
    let first_slot = first_ids.iter().position(|id| *id == shared).unwrap();
    let second_slot = second_ids.iter().position(|id| *id == shared).unwrap();
    assert_ne!(
        first_slot, second_slot,
        "the fixtures should differ in order"
    );

    let first_target = DetailTarget::new(first_session, DetailId::Imported(shared.clone()));
    let second_target = DetailTarget::new(second_session, DetailId::Imported(shared));
    assert_eq!(app.slot_id(first_view, first_slot), first_target);
    assert_eq!(app.slot_id(second_view, second_slot), second_target);
    assert_eq!(
        app.slot_in_wall(&first_target, WallMode::Execution),
        Some(first_slot)
    );
    assert_eq!(
        app.slot_in_wall(&second_target, WallMode::Execution),
        Some(second_slot)
    );
    assert_eq!(app.target_event_index(&first_target), Some(first_slot));
    assert_eq!(app.target_event_index(&second_target), Some(second_slot));
}

#[test]
fn a_removed_session_id_never_resolves_against_a_newly_allocated_session() {
    let snapshot = codex_session();
    let mut app = App::from_session(snapshot.clone());
    let old_session = app.current_session_id();
    let old_target = app.slot_id(app.view().id(), 0);
    assert_eq!(old_target.session, old_session);

    let new_session = app.ws.insert_synthetic(synthetic(snapshot));
    app.ws.get_mut(new_session).unwrap().reproject();
    assert_ne!(new_session, old_session);
    assert!(
        app.ws.remove_session(old_session, Mode::Live),
        "the old session is explicitly removed"
    );
    assert!(app.ws.get(old_session).is_none());
    assert!(app.ws.get(new_session).is_some());

    // The old SessionId names a missing session even though the new record has
    // the same activity id at slot 0.
    assert_eq!(app.slot_in_wall(&old_target, WallMode::Execution), None);
    assert_eq!(app.target_event_index(&old_target), None);
    let rebound = DetailTarget::new(new_session, old_target.id.clone());
    assert_eq!(app.slot_in_wall(&rebound, WallMode::Execution), Some(0));
    assert_eq!(app.target_event_index(&rebound), Some(0));
}

#[test]
fn projection_updates_only_reindex_views_bound_to_the_updated_session() {
    let first = codex_session();
    let second = gev_session("tests/fixtures/gev/need/events.jsonl");
    let mut app = App::from_session(first);
    let first_session = app.current_session_id();
    let second_session = app.ws.insert_synthetic(synthetic(second));
    let first_view = app.view_id(0, None).unwrap();
    let second_view = app.win.views.allocate(second_session);
    app.sync_session(second_session);
    {
        let view = app.win.views.get_mut(second_view);
        view.sel = Some(1);
        view.scroll = 3;
        view.follow = false;
        view.size = Size::Large;
    }
    let before = inspection(&app, second_view);
    let first_before = app.win.views.get(first_view).slots;

    let replacement = gev_session("tests/fixtures/gev/direct/events.jsonl");
    app.ws
        .get_mut(first_session)
        .unwrap()
        .install_snapshot(replacement);
    app.sync_session(first_session);

    assert_ne!(
        app.win.views.get(first_view).slots,
        first_before,
        "the updated session's view should reindex"
    );
    assert_eq!(
        inspection(&app, second_view),
        before,
        "an unrelated session's view must not change"
    );
    assert_eq!(app.win.views.get(second_view).session, Some(second_session));
    assert!(app.ws.get(second_session).is_some());
}

#[test]
fn detail_follows_the_source_view_and_its_session() {
    let full = codex_session();
    let mut second = full.clone();
    let moved = second.activities.remove(0);
    second.activities.push(moved);
    let mut app = App::from_session(full);
    let first_session = app.current_session_id();
    let second_session = app.ws.insert_synthetic(synthetic(second));
    let first_view = app.view_id(0, None).unwrap();
    let second_view = app.win.views.allocate(second_session);
    app.sync_session(second_session);
    app.win.views.get_mut(first_view).sel = Some(0);
    app.win.views.get_mut(second_view).sel = Some(1);
    let detail = detail_pane(&mut app);

    app.win.session_focus = Some(second_view);
    let target = app
        .detail_id(detail)
        .expect("the focused view has a target");
    let second_ids = app
        .ws
        .get(second_session)
        .unwrap()
        .projection()
        .wall_ids
        .clone();
    assert_eq!(target.session, second_session);
    assert_eq!(target.id, DetailId::Imported(second_ids[1].clone()));
    assert_eq!(app.detail_event_index(detail), Some(1));

    app.switch_wall_mode_in(second_view, WallMode::Context);
    assert!(app.detail_in_context());
    app.win.session_focus = Some(first_view);
    let target = app.detail_id(detail).expect("the first view has a target");
    assert_eq!(target.session, first_session);
    assert!(!app.detail_in_context());

    // A pin stays fixed to the qualified session even when focus moves.
    app.win.session_focus = Some(second_view);
    let pinned = app.detail_id(detail).unwrap();
    app.detail_view_mut(detail).pinned = Some(pinned.clone());
    app.win.session_focus = Some(first_view);
    assert_eq!(app.detail_id(detail), Some(pinned));
    app.detail_view_mut(detail).pinned = None;
    assert_eq!(
        app.detail_id(detail).map(|target| target.session),
        Some(first_session)
    );
}

#[test]
fn a_pinned_input_stops_resolving_when_its_projection_slot_disappears() {
    let mut app = App::from_session(codex_session());
    let session = app.current_session_id();
    let detail = detail_pane(&mut app);
    let target = {
        let record = app.ws.get(session).unwrap();
        let row = record
            .projection()
            .context
            .rows
            .iter()
            .find(|row| row.start != row.dot)
            .expect("the fixture has a round input");
        DetailTarget::new(session, record.slot_id(WallMode::Context, row.start))
    };
    assert!(matches!(target.id, DetailId::Input { .. }), "{target:?}");
    assert!(app.target_event_index(&target).is_some());
    app.detail_view_mut(detail).pinned = Some(target.clone());
    assert_eq!(app.detail_id(detail), Some(target.clone()));

    // The session survives, but its new projection no longer holds that input.
    app.ws
        .get_mut(session)
        .unwrap()
        .install_snapshot(Snapshot::default());
    app.sync_session(session);

    assert_eq!(app.target_event_index(&target), None);
    assert_eq!(
        app.detail_id(detail),
        None,
        "the vanished input pin must not resolve"
    );
    app.prepare_detail(detail);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        None,
        "a non-playback pin is cleared with other vanished targets"
    );
}

#[test]
fn pins_remain_correct_across_playback_seek_and_restart() {
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.open_prompt_workspace();
    let detail = app
        .win
        .tabs
        .iter()
        .find_map(|(&pane, strip)| {
            strip
                .active_tab()
                .is_some_and(|tab| tab.legacy_kind() == pane::Kind::Detail)
                .then_some(pane)
        })
        .unwrap();
    let session = app.current_session_id();
    app.view_mut().sel = Some(7);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("the selected activity is pinned");
    assert_eq!(pinned.session, session);

    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone())
    );
    assert_eq!(
        app.detail_view(detail)
            .unwrap()
            .pinned
            .as_ref()
            .unwrap()
            .session,
        session
    );
    assert_eq!(
        app.detail_id(detail),
        None,
        "restart must wait for evidence"
    );

    app.seek(Duration::MAX);
    assert_eq!(app.detail_id(detail), Some(pinned.clone()));
    app.seek(Duration::ZERO);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone())
    );
    assert_eq!(app.detail_id(detail), None);
    app.seek(Duration::MAX);
    assert_eq!(app.detail_id(detail), Some(pinned));
}

#[test]
fn recording_replacement_rebinds_views_and_clears_stale_inspection_state() {
    let mut app = App::new();
    let old_session = app.current_session_id();
    let stale_target = app.current_target(DetailId::Demo(1));
    let stale_saved = DetailTarget::new(old_session, DetailId::Imported("stale".into()));
    {
        let view = app.view_mut();
        view.set_mode(WallMode::Context);
        view.size = Size::Large;
        view.follow = false;
        view.wall_anchor = Some((stale_saved.clone(), 2));
        view.reveal_mapped = true;
        let execution = view.state_mut(WallMode::Execution);
        execution.sel = Some(1);
        execution.wall_anchor = Some((stale_saved.clone(), 4));
        execution.scroll = 9;
        execution.follow = false;
    }
    let other_session = app.ws.insert_synthetic(synthetic(gev_session(
        "tests/fixtures/gev/need/events.jsonl",
    )));
    let other_view = app.win.views.allocate(other_session);
    app.sync_session(other_session);
    app.win.views.get_mut(other_view).sel = Some(1);
    app.win.views.get_mut(other_view).scroll = 2;
    app.win.views.get_mut(other_view).follow = false;
    let other_before = inspection(&app, other_view);
    let detail = detail_pane(&mut app);
    {
        let view = app.detail_view_mut(detail);
        view.pinned = Some(stale_target.clone());
        view.viewport.event = Some(stale_target.clone());
    }

    let root = crate::pty::launch_root().unwrap();
    let dir = root.join("replacement");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        "{\"kind\":\"session_start\",\"session_id\":\"replacement\"}\n{\"kind\":\"session_end\"}\n",
    )
    .unwrap();
    app.register(ShellId(0), "gev", path);

    let new_session = app.current_session_id();
    assert_ne!(new_session, old_session);
    assert!(app.ws.get(old_session).is_none());
    assert!(app.ws.get(new_session).is_some());
    let view_id = app.view_id(0, None).unwrap();
    let view = app.win.views.get(view_id);
    assert_eq!(view.session, Some(new_session));
    assert_eq!(
        view.mode,
        WallMode::Context,
        "replacement changed the display mode"
    );
    assert_eq!(view.size, Size::Large, "replacement changed the brick size");
    assert!(!view.follow, "replacement changed Follow");
    assert!(view.wall_anchor.is_none());
    assert!(!view.reveal_mapped);
    let execution = view.state(WallMode::Execution);
    assert!(execution.sel.is_none());
    assert_eq!(execution.scroll, 0);
    assert!(execution.wall_anchor.is_none());
    assert!(!execution.reveal_mapped);
    let detail_view = &app.detail_view(detail).unwrap();
    assert!(detail_view.pinned.is_none());
    assert!(detail_view.viewport.event.is_none());
    assert_eq!(app.slot_in_wall(&stale_saved, WallMode::Execution), None);
    assert_eq!(app.target_event_index(&stale_target), None);
    assert_ne!(app.detail_id(detail), Some(stale_target));
    assert_eq!(app.win.views.get(other_view).session, Some(other_session));
    assert_eq!(
        inspection(&app, other_view),
        other_before,
        "replacement must leave an unrelated session's view untouched"
    );

    let deadline = Instant::now() + Duration::from_secs(8);
    while app.live().is_some_and(|live| live.reader.is_some()) {
        assert!(Instant::now() < deadline, "the reader never finished");
        std::thread::sleep(Duration::from_millis(16));
        app.tick();
    }
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn closing_every_session_view_leaves_the_session_monitored() {
    let root = crate::pty::launch_root().unwrap();
    let dir = root.join("closing-views");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        "{\"kind\":\"session_start\",\"session_id\":\"closing\"}\n",
    )
    .unwrap();
    let mut app = App::new();
    app.register(ShellId(0), "gev", path);
    let session = app.current_session_id();
    app.close_focused_tab();
    assert_eq!(app.win.views.len(), 0);
    assert_eq!(app.session_count(), 1);
    assert!(app.ws.get(session).is_some());
    let live = app.live().expect("the live record is still bound");
    assert_eq!(live.state, super::workspace::Lifecycle::Following);
    assert!(live.reader.is_some(), "monitoring continues without a view");
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
