//! Focused background live projection preparation tests.

use super::*;
use crate::session::live::{self, PrepareProbe, Reader};
use crate::session::Session;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use workspace::{LiveRevisionKind, PreparedLive, PROJECTION_BUILDS};

fn fixture_lines(relative: &str) -> Vec<Vec<u8>> {
    fs::read(Path::new("tests/fixtures").join(relative))
        .unwrap()
        .split_inclusive(|&byte| byte == b'\n')
        .map(<[u8]>::to_vec)
        .collect()
}

fn temp_prefix(
    name: &str,
    relative: &str,
    lines: usize,
) -> (crate::temp::TestDir, PathBuf, Vec<Vec<u8>>) {
    let dir = crate::temp::TestDir::new(name);
    let path = dir.join("recording.jsonl");
    let all = fixture_lines(relative);
    let mut file = fs::File::create(&path).unwrap();
    for line in all.iter().take(lines.min(all.len())) {
        use std::io::Write;
        file.write_all(line).unwrap();
    }
    (dir, path, all)
}

fn append_lines(path: &Path, lines: &[Vec<u8>]) {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
    for line in lines {
        file.write_all(line).unwrap();
    }
    file.flush().unwrap();
}

fn new_app() -> App {
    let mut app = App::new();
    app.set_gev_monitoring(false);
    app.set_codex_monitoring(false);
    app
}

fn register_live(app: &mut App, path: &Path) -> SessionId {
    match app.register_monitored("codex", path.to_path_buf()) {
        workspace::RegisterOutcome::Registered { id, .. } => id,
        _ => panic!("live registration failed"),
    }
}

fn wait_until(app: &mut App, mut ready: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    loop {
        if ready(app) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn assert_same_projection(actual: &workspace::Projection, expected: &workspace::Projection) {
    assert_eq!(actual.wall_ids, expected.wall_ids);
    assert_eq!(actual.wall_groups, expected.wall_groups);
    assert_eq!(format!("{:?}", actual.wall), format!("{:?}", expected.wall));
    let actual_rows: Vec<_> = actual
        .context
        .rows
        .iter()
        .map(|row| (row.id.clone(), row.start, row.dot))
        .collect();
    let expected_rows: Vec<_> = expected
        .context
        .rows
        .iter()
        .map(|row| (row.id.clone(), row.start, row.dot))
        .collect();
    assert_eq!(actual_rows, expected_rows);
    assert_eq!(actual.context.references, expected.context.references);
    assert_eq!(actual.context.count, expected.context.count);
    assert_eq!(actual.live_id, expected.live_id);
}

#[test]
fn prepared_live_matches_synchronous_projection_and_installs_without_rebuild() {
    for (adapter, relative) in [
        ("codex", "greeting-codex.jsonl"),
        ("codex", "codex.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
    ] {
        let (_dir, path, _all) = temp_prefix("bg-equiv", relative, usize::MAX);
        let expected = crate::session::import(adapter, &path).unwrap();
        let expected_records = expected.raw_records.len();
        let mut app = new_app();
        let id = match app.register_monitored(adapter, path.clone()) {
            workspace::RegisterOutcome::Registered { id, .. } => id,
            _ => panic!("live registration failed"),
        };
        wait_until(&mut app, |app| {
            app.ws.get(id).is_some_and(|record| {
                record.snapshot().is_some_and(|snapshot| {
                    snapshot.raw_records.len() == expected_records
                        && snapshot.has_semantic_projection()
                })
            })
        });
        let record = app.ws.get(id).unwrap();
        let snapshot = record.snapshot().expect("installed snapshot");
        assert!(snapshot.has_semantic_projection());
        assert_eq!(
            serde_json::to_vec(snapshot).unwrap(),
            serde_json::to_vec(&expected).unwrap(),
            "snapshot equivalence for {relative}"
        );
        assert_eq!(
            snapshot.markdown().transcript(),
            expected.markdown().transcript(),
            "transcript equivalence for {relative}"
        );
        assert_eq!(
            snapshot.markdown().execution(),
            expected.markdown().execution(),
            "execution equivalence for {relative}"
        );
        // Cold clone resets the semantic cache; rebuilding synchronously must
        // reproduce exactly the prepared projection from the same snapshot.
        let cold = snapshot.clone();
        assert!(!cold.has_semantic_projection());
        let sync = workspace::Projection::build(&cold);
        assert_same_projection(record.projection(), &sync);
        assert_eq!(
            snapshot.semantic_projection().execution_order,
            cold.semantic_projection().execution_order,
            "semantic execution order equivalence for {relative}"
        );
        assert_eq!(
            snapshot.semantic_projection().activity_by_id,
            cold.semantic_projection().activity_by_id,
            "semantic activity index equivalence for {relative}"
        );
        assert_eq!(
            snapshot.semantic_projection().recovered_provenance,
            cold.semantic_projection().recovered_provenance,
            "semantic provenance equivalence for {relative}"
        );
        assert_eq!(
            snapshot.projection(None),
            cold.projection(None),
            "semantic projection document equivalence for {relative}"
        );
        assert!(record.snapshot_revision() >= 2);
        assert_eq!(
            record.live().unwrap().installed_kind(),
            Some(LiveRevisionKind::Snapshot)
        );

        // Installing an already prepared revision on the UI does not call the
        // canonical builder or reset the installed snapshot's semantic cache.
        let next_snapshot = expected.clone();
        let next_projection = workspace::Projection::build(&next_snapshot);
        let sequence = record.live().unwrap().installed_sequence();
        let revision = record.snapshot_revision();
        PROJECTION_BUILDS.store(0, Ordering::SeqCst);
        assert!(app.install_live_prepared_session(
            id,
            PreparedLive {
                session: id,
                reader_revision: sequence + 1,
                kind: LiveRevisionKind::Snapshot,
                snapshot: next_snapshot,
                projection: next_projection,
            }
        ));
        assert_eq!(PROJECTION_BUILDS.load(Ordering::SeqCst), 0);
        let record = app.ws.get(id).unwrap();
        assert_eq!(record.snapshot_revision(), revision + 1);
        assert!(record.snapshot().unwrap().has_semantic_projection());
        assert_eq!(
            record.live().unwrap().installed_kind(),
            Some(LiveRevisionKind::Snapshot)
        );
        assert_same_projection(record.projection(), &sync);
    }
}

#[test]
fn stale_out_of_order_wrong_session_and_removed_revisions_rejected() {
    let (_dir, path, _all) = temp_prefix("bg-stale", "greeting-codex.jsonl", 0);
    let mut app = new_app();
    let id = register_live(&mut app, &path);
    wait_until(&mut app, |app| {
        app.ws
            .get(id)
            .is_some_and(|record| record.snapshot_revision() > 0)
    });
    let record = app.ws.get(id).unwrap();
    let base_sequence = record.live().unwrap().installed_sequence();

    let snapshot_a =
        crate::session::import("codex", Path::new("tests/fixtures/greeting-codex.jsonl")).unwrap();
    let projection_a = workspace::Projection::build(&snapshot_a);
    let snapshot_b =
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let projection_b = workspace::Projection::build(&snapshot_b);

    assert!(app
        .ws
        .install_live_prepared(
            id,
            PreparedLive {
                session: id,
                reader_revision: base_sequence + 10,
                kind: LiveRevisionKind::Snapshot,
                snapshot: snapshot_a,
                projection: projection_a,
            }
        )
        .is_some());
    let record = app.ws.get(id).unwrap();
    let revision = record.snapshot_revision();
    let installed = serde_json::to_vec(record.snapshot().unwrap()).unwrap();
    let wall_ids = record.projection().wall_ids.clone();
    assert_eq!(
        record.live().unwrap().installed_sequence(),
        base_sequence + 10
    );

    assert!(app
        .ws
        .install_live_prepared(
            id,
            PreparedLive {
                session: id,
                reader_revision: base_sequence + 9,
                kind: LiveRevisionKind::Snapshot,
                snapshot: snapshot_b,
                projection: projection_b,
            }
        )
        .is_none());
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.snapshot_revision(), revision);
    assert_eq!(
        serde_json::to_vec(record.snapshot().unwrap()).unwrap(),
        installed
    );
    assert_eq!(record.projection().wall_ids, wall_ids);

    // Wrong record identity and non-live targets reject the prepared revision.
    let other = app
        .ws
        .install(SessionSource::Demo(DemoSession::new(Mode::Live)));
    let snapshot_c =
        crate::session::import("codex", Path::new("tests/fixtures/greeting-codex.jsonl")).unwrap();
    let projection_c = workspace::Projection::build(&snapshot_c);
    assert!(app
        .ws
        .install_live_prepared(
            other,
            PreparedLive {
                session: id,
                reader_revision: base_sequence + 11,
                kind: LiveRevisionKind::Finished { partial: false },
                snapshot: snapshot_c,
                projection: projection_c,
            }
        )
        .is_none());
    let snapshot_d =
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let projection_d = workspace::Projection::build(&snapshot_d);
    assert!(app
        .ws
        .install_live_prepared(
            other,
            PreparedLive {
                session: other,
                reader_revision: 1,
                kind: LiveRevisionKind::Finished { partial: false },
                snapshot: snapshot_d,
                projection: projection_d,
            }
        )
        .is_none());
    assert_eq!(app.ws.get(other).unwrap().snapshot_revision(), 0);

    // Removed records reject still-pending preparation results.
    assert!(app.ws.remove_session(id, Mode::Live));
    let snapshot_e =
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let projection_e = workspace::Projection::build(&snapshot_e);
    let prepared = PreparedLive {
        session: id,
        reader_revision: base_sequence + 20,
        kind: LiveRevisionKind::Finished { partial: false },
        snapshot: snapshot_e,
        projection: projection_e,
    };
    assert!(app.ws.install_live_prepared(id, prepared).is_none());
    let snapshot_f =
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let projection_f = workspace::Projection::build(&snapshot_f);
    assert!(!app.install_live_prepared_session(
        id,
        PreparedLive {
            session: id,
            reader_revision: base_sequence + 21,
            kind: LiveRevisionKind::Finished { partial: false },
            snapshot: snapshot_f,
            projection: projection_f,
        }
    ));
}

#[test]
fn live_prepared_update_atomically_reindexes_multiple_views_without_ui_build() {
    let (_dir, path, all) = temp_prefix("bg-multi", "greeting-codex.jsonl", 5);
    let mut app = new_app();
    let id = register_live(&mut app, &path);
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record
                .snapshot()
                .is_some_and(|snapshot| !snapshot.raw_records.is_empty())
        })
    });
    let pane = app.win.layout.focus();
    app.add_session_tab(pane);
    let views: Vec<_> = app
        .win
        .views
        .ids()
        .filter(|&view| app.win.views.get(view).session == Some(id))
        .collect();
    assert!(views.len() >= 2, "two views share the same session");
    app.win.views.get_mut(views[0]).follow = false;

    let revision = app.ws.get(id).unwrap().snapshot_revision();
    PROJECTION_BUILDS.store(0, Ordering::SeqCst);
    append_lines(&path, &all[5..]);
    wait_until(&mut app, |app| {
        app.ws
            .get(id)
            .is_some_and(|record| record.snapshot_revision() > revision)
    });
    assert_eq!(
        PROJECTION_BUILDS.load(Ordering::SeqCst),
        1,
        "one worker preparation; UI installation must not rebuild"
    );
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.snapshot_revision(), revision + 1);
    let snapshot = record.snapshot().unwrap();
    assert!(snapshot.has_semantic_projection());
    let expected = crate::session::import("codex", &path).unwrap();
    assert_eq!(snapshot.raw_records.len(), expected.raw_records.len());
    let cold = snapshot.clone();
    let sync = workspace::Projection::build(&cold);
    assert_same_projection(record.projection(), &sync);
    let slots = (
        record.projection().wall_ids.len(),
        record.projection().context.count,
    );
    for &view in &views {
        let view = app.win.views.get(view);
        assert_eq!(view.state(WallMode::Round).slots, slots.0);
        assert_eq!(view.state(WallMode::Context).slots, slots.1);
    }
    assert!(!app.win.views.get(views[0]).follow);
}

#[test]
fn finalized_live_session_installs_final_prepared_revision() {
    let (_dir, path, all) = temp_prefix("bg-final", "greeting-codex.jsonl", 5);
    let mut app = new_app();
    let id = register_live(&mut app, &path);
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record
                .snapshot()
                .is_some_and(|snapshot| !snapshot.raw_records.is_empty())
        })
    });
    let revision = app.ws.get(id).unwrap().snapshot_revision();
    append_lines(&path, &all[5..]);
    {
        let live = app.ws.get(id).unwrap().live().unwrap();
        live.reader.as_ref().unwrap().finish();
    }
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.live().is_some_and(|live| {
                live.reader.is_none()
                    && live.installed_kind() == Some(LiveRevisionKind::Finished { partial: false })
            })
        })
    });
    let record = app.ws.get(id).unwrap();
    assert!(record.snapshot_revision() > revision);
    assert_eq!(
        record.live().unwrap().state,
        workspace::Lifecycle::Disconnected
    );
    let expected = crate::session::import("codex", &path).unwrap();
    let snapshot = record.snapshot().unwrap();
    assert_eq!(
        serde_json::to_vec(snapshot).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert!(snapshot.has_semantic_projection());
    let cold = snapshot.clone();
    let sync = workspace::Projection::build(&cold);
    assert_same_projection(record.projection(), &sync);
    let revision = record.snapshot_revision();
    let sequence = record.live().unwrap().installed_sequence();
    assert!(!app.poll_managed(), "finalization is terminal");
    assert_eq!(app.ws.get(id).unwrap().snapshot_revision(), revision);
    let extra_snapshot = expected.clone();
    let extra_projection = workspace::Projection::build(&extra_snapshot);
    assert!(app
        .ws
        .install_live_prepared(
            id,
            PreparedLive {
                session: id,
                reader_revision: sequence + 1,
                kind: LiveRevisionKind::Finished { partial: false },
                snapshot: extra_snapshot,
                projection: extra_projection,
            }
        )
        .is_none());
}

#[test]
fn live_worker_panic_is_observable_and_clears_reader() {
    let (_dir, path, _all) = temp_prefix("bg-panic", "greeting-codex.jsonl", usize::MAX);
    let mut app = new_app();
    let mut binding = workspace::LiveBinding::monitoring("codex");
    binding.path = Some(path.clone());
    binding.state = workspace::Lifecycle::Following;
    binding.installed = Some(Session::default());
    let reader_path = path.clone();
    binding.reader = Some(
        Reader::<workspace::Projection>::start(
            "codex",
            move || Ok(Some(reader_path.clone())),
            |_| -> workspace::Projection { panic!("prepared projection explosion") },
        )
        .unwrap(),
    );
    let id = app.ws.insert_synthetic(SessionSource::Live(binding));
    let start = Instant::now();
    loop {
        let changed = app.poll_managed();
        let live = app.ws.get(id).unwrap().live().unwrap();
        if live.reader.is_none() {
            assert!(changed);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "panic not observed"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let live = app.ws.get(id).unwrap().live().unwrap();
    assert_eq!(live.state, workspace::Lifecycle::Disconnected);
    assert!(
        live.status.contains("Recording error") && live.status.contains("panicked"),
        "status = {}",
        live.status
    );
    assert!(!app.poll_managed());
    assert_eq!(
        app.ws.get(id).unwrap().live().unwrap().state,
        workspace::Lifecycle::Disconnected
    );
}

#[test]
fn live_preparation_and_recorded_loading_are_independent() {
    let (_dir, path, all) = temp_prefix("bg-concurrent", "greeting-codex.jsonl", 5);
    let mut app = new_app();
    let live_id = register_live(&mut app, &path);
    wait_until(&mut app, |app| {
        app.ws.get(live_id).is_some_and(|record| {
            record
                .snapshot()
                .is_some_and(|snapshot| !snapshot.raw_records.is_empty())
        })
    });
    let gate = Arc::new(loading::LoadGate::new(
        loading::LoadGateStage::BeforeProjection,
    ));
    app.arm_loading_gate(gate.clone());
    let load_path = Path::new("tests/fixtures/codex.jsonl").to_path_buf();
    let load_id = app.inspect_recording_snapshot("codex", &load_path).unwrap();
    let view = app.pane_session_view(app.win.layout.focus()).unwrap();
    assert!(app.bind_session_view(view, load_id));
    gate.wait_reached();
    assert_eq!(app.active_loading_workers(), 1);
    let before = app.ws.get(live_id).unwrap().snapshot_revision();
    append_lines(&path, &all[5..]);
    wait_until(&mut app, |app| {
        app.ws
            .get(live_id)
            .is_some_and(|record| record.snapshot_revision() > before)
    });
    assert!(
        app.ws.get(load_id).unwrap().snapshot().is_none(),
        "recorded loading is still gated while live preparation completes"
    );
    gate.release();
    wait_until(&mut app, |app| {
        app.ws.get(load_id).is_some_and(|record| {
            record.snapshot().is_some()
                && record.loading().is_none_or(|loading| !loading.is_active())
        })
    });
    assert_eq!(app.active_loading_workers(), 0);
    let live_expected = crate::session::import("codex", &path).unwrap();
    let live = app.ws.get(live_id).unwrap();
    assert_eq!(
        live.snapshot().unwrap().raw_records.len(),
        live_expected.raw_records.len()
    );
    assert!(live.snapshot().unwrap().has_semantic_projection());
    assert!(app
        .ws
        .get(load_id)
        .unwrap()
        .snapshot()
        .unwrap()
        .has_semantic_projection());
}

fn insert_blocked_live(app: &mut App, path: &Path, probe: &PrepareProbe) -> SessionId {
    let hook = probe.hook();
    let worker_path = path.to_path_buf();
    let reader = Reader::<workspace::Projection>::start(
        "codex",
        move || Ok(Some(worker_path.clone())),
        move |session| {
            hook.block();
            workspace::Projection::build(session)
        },
    )
    .unwrap();
    let mut binding = workspace::LiveBinding::monitoring("codex");
    binding.path = Some(path.to_path_buf());
    binding.state = workspace::Lifecycle::Following;
    binding.installed = Some(Session::default());
    binding.reader = Some(reader);
    app.ws.insert_synthetic(SessionSource::Live(binding))
}

#[test]
fn removal_and_shutdown_are_nonblocking_while_preparation_remains_blocked() {
    for shutdown in [false, true] {
        let scope = live::live_registry_scope(1);
        let (_dir, path, _all) = temp_prefix(
            if shutdown {
                "bg-shutdown-blocked"
            } else {
                "bg-remove-blocked"
            },
            "greeting-codex.jsonl",
            usize::MAX,
        );
        let probe = PrepareProbe::new();
        let mut app = new_app();
        let id = insert_blocked_live(&mut app, &path, &probe);
        assert!(probe.wait_started(Duration::from_secs(5)));
        let start = Instant::now();
        if shutdown {
            drop(app);
        } else {
            assert!(app.remove_session_record(id));
            assert!(app.ws.get(id).is_none());
        }
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "shutdown={shutdown} waited for preparation: {elapsed:?}"
        );
        assert!(
            probe.is_blocked(),
            "preparation must remain blocked after retirement"
        );
        assert_eq!(
            scope.snapshot().0,
            1,
            "retired group keeps its reservation while blocked"
        );
        probe.release();
        assert!(
            scope.wait_for_empty(Duration::from_secs(5)),
            "retired worker group not released after exit: {:?}",
            scope.snapshot()
        );
    }
}

#[test]
fn stop_following_is_nonblocking_while_preparation_remains_blocked() {
    let scope = live::live_registry_scope(1);
    let (_dir, path, _all) =
        temp_prefix("bg-stop-follow-blocked", "greeting-codex.jsonl", usize::MAX);
    let probe = PrepareProbe::new();
    let mut app = new_app();
    let id = insert_blocked_live(&mut app, &path, &probe);
    assert!(probe.wait_started(Duration::from_secs(5)));
    let revision = app.ws.get(id).unwrap().snapshot_revision();
    let start = Instant::now();
    assert!(app.stop_following_session(id));
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "stop-following waited for preparation: {elapsed:?}"
    );
    assert!(
        probe.is_blocked(),
        "preparation must remain blocked after stop-following"
    );
    let record = app.ws.get(id).unwrap();
    let active = record.live().unwrap();
    assert_eq!(active.state, workspace::Lifecycle::Disconnected);
    assert_eq!(active.status, "Stopped following");
    assert!(active.reader.is_none());
    assert_eq!(scope.snapshot().0, 1);
    probe.release();
    assert!(scope.wait_for_empty(Duration::from_secs(5)));
    let _ = app.poll_managed();
    assert_eq!(app.ws.get(id).unwrap().snapshot_revision(), revision);
    assert_eq!(
        app.ws.get(id).unwrap().live().unwrap().state,
        workspace::Lifecycle::Disconnected
    );
}

#[test]
fn capacity_exhaustion_while_retired_workers_remain_blocked_releases_after_exit() {
    let scope = live::live_registry_scope(2);
    let (_dir, path, _all) = temp_prefix("bg-capacity", "greeting-codex.jsonl", usize::MAX);
    let probe_a = PrepareProbe::new();
    let mut app_a = new_app();
    let id_a = insert_blocked_live(&mut app_a, &path, &probe_a);
    assert!(probe_a.wait_started(Duration::from_secs(5)));
    assert!(app_a.remove_session_record(id_a));
    assert_eq!(scope.snapshot().0, 1);

    let probe_b = PrepareProbe::new();
    let mut app_b = new_app();
    let id_b = insert_blocked_live(&mut app_b, &path, &probe_b);
    assert!(probe_b.wait_started(Duration::from_secs(5)));
    assert!(app_b.remove_session_record(id_b));
    assert_eq!(scope.snapshot().0, 2);

    let probe_c = PrepareProbe::new();
    let hook_c = probe_c.hook();
    let worker_path = path.clone();
    let error = Reader::<workspace::Projection>::start(
        "codex",
        move || Ok(Some(worker_path.clone())),
        move |session| {
            hook_c.block();
            workspace::Projection::build(session)
        },
    )
    .err()
    .expect("capacity must reject a new live worker group");
    let message = error.to_string();
    assert!(
        message.contains("live session worker limit reached") && message.contains("2/2"),
        "unexpected capacity error: {message}"
    );
    assert_eq!(probe_c.calls(), 0);
    assert_eq!(scope.snapshot().0, 2);

    probe_a.release();
    assert!(
        scope.wait_for_groups_at_most(1, Duration::from_secs(5)),
        "released retired group still occupied: {:?}",
        scope.snapshot()
    );
    let probe_d = PrepareProbe::new();
    let mut app_d = new_app();
    let id_d = insert_blocked_live(&mut app_d, &path, &probe_d);
    assert!(probe_d.wait_started(Duration::from_secs(5)));
    assert!(app_d.remove_session_record(id_d));
    assert_eq!(scope.snapshot().0, 2);

    probe_b.release();
    probe_d.release();
    assert!(
        scope.wait_for_empty(Duration::from_secs(5)),
        "retired groups not released after exit: {:?}",
        scope.snapshot()
    );
    drop(app_a);
    drop(app_b);
    drop(app_d);
}

#[test]
fn repeated_removal_and_reopening_stays_within_bound_until_exit() {
    let scope = live::live_registry_scope(3);
    let (_dir, path, _all) = temp_prefix("bg-repeat", "greeting-codex.jsonl", usize::MAX);
    let mut probes = Vec::new();
    for cycle in 0..5 {
        let probe = PrepareProbe::new();
        let mut app = new_app();
        let id = insert_blocked_live(&mut app, &path, &probe);
        assert!(probe.wait_started(Duration::from_secs(5)));
        assert!(app.remove_session_record(id));
        drop(app);
        probes.push(probe);
        assert_eq!(
            scope.snapshot().0,
            (cycle + 1).min(3),
            "unexpected occupied groups at cycle {cycle}"
        );
        if probes.len() == 3 {
            let oldest = probes.remove(0);
            oldest.release();
            assert!(
                scope.wait_for_groups_at_most(2, Duration::from_secs(5)),
                "released group did not exit at cycle {cycle}: {:?}",
                scope.snapshot()
            );
        }
    }
    for probe in &probes {
        probe.release();
    }
    assert!(
        scope.wait_for_empty(Duration::from_secs(5)),
        "remaining retired groups not released: {:?}",
        scope.snapshot()
    );
}

#[test]
fn replacement_reader_isolation_rejects_retired_publication() {
    let scope = live::live_registry_scope(2);
    let (_dir, path, _all) = temp_prefix("bg-replacement", "greeting-codex.jsonl", usize::MAX);
    let expected = crate::session::import("codex", &path).unwrap();
    let probe = PrepareProbe::new();
    let mut app = new_app();
    let id = insert_blocked_live(&mut app, &path, &probe);
    assert!(probe.wait_started(Duration::from_secs(5)));
    assert!(app.stop_following_session(id));
    assert!(app
        .ws
        .follow_existing_live(id, path.clone(), "codex")
        .unwrap());
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.snapshot().is_some_and(|snapshot| {
                snapshot.raw_records.len() == expected.raw_records.len()
                    && snapshot.has_semantic_projection()
            })
        })
    });
    let record = app.ws.get(id).unwrap();
    let replacement_revision = record.snapshot_revision();
    let replacement_sequence = record.live().unwrap().installed_sequence();
    let replacement_bytes = serde_json::to_vec(record.snapshot().unwrap()).unwrap();
    let replacement_wall = record.projection().wall_ids.clone();
    assert!(record.live().unwrap().reader.is_some());
    assert_eq!(
        scope.snapshot().0,
        2,
        "retired and replacement readers both occupy groups"
    );

    probe.release();
    assert!(
        scope.wait_for_groups_at_most(1, Duration::from_secs(5)),
        "retired reader still occupied after exit: {:?}",
        scope.snapshot()
    );
    let _ = app.poll_managed();
    let record = app.ws.get(id).unwrap();
    assert_eq!(record.snapshot_revision(), replacement_revision);
    assert_eq!(
        record.live().unwrap().installed_sequence(),
        replacement_sequence
    );
    assert_eq!(
        serde_json::to_vec(record.snapshot().unwrap()).unwrap(),
        replacement_bytes
    );
    assert_eq!(record.projection().wall_ids, replacement_wall);
    assert!(record.live().unwrap().reader.is_some());

    assert!(app.stop_following_session(id));
    drop(app);
    assert!(scope.wait_for_empty(Duration::from_secs(5)));
}

#[test]
fn multiple_blocked_live_sessions_and_recorded_loading_are_independent() {
    let scope = live::live_registry_scope(4);
    let (_dir_a, path_a, _all_a) =
        temp_prefix("bg-multi-live-a", "greeting-codex.jsonl", usize::MAX);
    let (_dir_b, path_b, _all_b) = temp_prefix("bg-multi-live-b", "codex.jsonl", usize::MAX);
    let probe_a = PrepareProbe::new();
    let probe_b = PrepareProbe::new();
    let mut app = new_app();
    let id_a = insert_blocked_live(&mut app, &path_a, &probe_a);
    let id_b = insert_blocked_live(&mut app, &path_b, &probe_b);
    assert!(probe_a.wait_started(Duration::from_secs(5)));
    assert!(probe_b.wait_started(Duration::from_secs(5)));
    assert_eq!(scope.snapshot().0, 2);
    let revision_a = app.ws.get(id_a).unwrap().snapshot_revision();
    let revision_b = app.ws.get(id_b).unwrap().snapshot_revision();

    let gate = Arc::new(loading::LoadGate::new(
        loading::LoadGateStage::BeforeProjection,
    ));
    app.arm_loading_gate(gate.clone());
    let load_path = Path::new("tests/fixtures/codex.jsonl").to_path_buf();
    let load_id = app.inspect_recording_snapshot("codex", &load_path).unwrap();
    let view = app.pane_session_view(app.win.layout.focus()).unwrap();
    assert!(app.bind_session_view(view, load_id));
    gate.wait_reached();
    assert_eq!(app.active_loading_workers(), 1);

    gate.release();
    wait_until(&mut app, |app| {
        app.ws.get(load_id).is_some_and(|record| {
            record.snapshot().is_some()
                && record.loading().is_none_or(|loading| !loading.is_active())
        })
    });
    assert_eq!(app.active_loading_workers(), 0);
    assert!(
        probe_a.is_blocked() && probe_b.is_blocked(),
        "recorded loading must not unblock or wait for live preparation"
    );
    assert_eq!(app.ws.get(id_a).unwrap().snapshot_revision(), revision_a);
    assert_eq!(app.ws.get(id_b).unwrap().snapshot_revision(), revision_b);

    probe_a.release();
    probe_b.release();
    let expected_a = crate::session::import("codex", &path_a).unwrap();
    let expected_b = crate::session::import("codex", &path_b).unwrap();
    wait_until(&mut app, |app| {
        app.ws.get(id_a).is_some_and(|record| {
            record.snapshot().is_some_and(|snapshot| {
                snapshot.raw_records.len() == expected_a.raw_records.len()
                    && snapshot.has_semantic_projection()
            })
        }) && app.ws.get(id_b).is_some_and(|record| {
            record.snapshot().is_some_and(|snapshot| {
                snapshot.raw_records.len() == expected_b.raw_records.len()
                    && snapshot.has_semantic_projection()
            })
        })
    });
    assert_eq!(
        scope.snapshot().0,
        2,
        "active live readers still own their groups"
    );
    drop(app);
    assert!(
        scope.wait_for_empty(Duration::from_secs(5)),
        "shutdown did not release active live groups: {:?}",
        scope.snapshot()
    );
}

#[test]
fn app_registration_observes_first_and_second_worker_spawn_failure() {
    for fail_at in [1usize, 2] {
        let scope = live::live_registry_scope(2);
        let (_dir, path, _all) =
            temp_prefix(&format!("bg-spawn-{fail_at}"), "greeting-codex.jsonl", 5);
        let mut app = new_app();
        let before = app.session_count();
        live::fail_live_worker_spawn_at(fail_at);
        match app.register_monitored("codex", path) {
            workspace::RegisterOutcome::Failed { message } => {
                assert!(
                    message.contains("injected live") && message.contains("spawn failure"),
                    "unexpected registration error: {message}"
                );
            }
            _ => panic!("expected observable registration failure"),
        }
        assert_eq!(app.session_count(), before);
        assert_eq!(app.live_reader_count(), 0);
        assert!(
            scope.wait_for_empty(Duration::from_secs(5)),
            "failed registration leaked a live worker reservation: {:?}",
            scope.snapshot()
        );
    }
}

#[test]
fn successive_live_revisions_update_retention_without_changing_published_snapshots() {
    let (_dir, path, all) = temp_prefix("live-retention", "context-retention.jsonl", 4);
    let mut app = new_app();
    let id = register_live(&mut app, &path);
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.snapshot().is_some_and(|snapshot| {
                snapshot.access().rounds().count() == 2 && snapshot.has_semantic_projection()
            })
        })
    });
    let old = app.ws.get(id).unwrap().snapshot().unwrap().clone();
    let old_markdown = old.access().markdown_context();
    let old_context = crate::context::Context::new(&old);
    assert_eq!(
        old_context
            .input(&old, old_context.rows[0].start)
            .unwrap()
            .prior,
        None
    );
    assert_eq!(
        old_context
            .input(&old, old_context.rows[1].start)
            .unwrap()
            .prior,
        Some(1)
    );

    let revision = app.ws.get(id).unwrap().snapshot_revision();
    append_lines(&path, &all[4..6]);
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.snapshot().is_some_and(|snapshot| {
                snapshot.access().rounds().count() == 3 && snapshot.has_semantic_projection()
            }) && record.snapshot_revision() > revision
        })
    });
    let mid = app.ws.get(id).unwrap().snapshot().unwrap().clone();
    let mid_revision = app.ws.get(id).unwrap().snapshot_revision();
    let mid_context = crate::context::Context::new(&mid);
    assert_eq!(
        mid_context
            .input(&mid, mid_context.rows[2].start + 3)
            .unwrap()
            .prior,
        None
    );
    assert_eq!(
        mid_context
            .input(&mid, mid_context.rows[2].start + 4)
            .unwrap()
            .prior,
        None
    );
    let mid_round3 = mid.access().rounds().nth(2).unwrap();
    assert_eq!(
        mid.access()
            .context_occurrence(mid_round3.id(), crate::session::ContextDirection::Input, 0)
            .unwrap()
            .prior(),
        Some(1)
    );

    append_lines(&path, &all[6..]);
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record.snapshot().is_some_and(|snapshot| {
                snapshot.access().rounds().count() == 4 && snapshot.has_semantic_projection()
            }) && record.snapshot_revision() > mid_revision
        })
    });
    let record = app.ws.get(id).unwrap();
    assert!(record.snapshot_revision() > mid_revision);
    let new = record.snapshot().unwrap();
    let new_context = crate::context::Context::new(new);
    assert_eq!(
        new_context
            .input(new, new_context.rows[3].start + 3)
            .unwrap()
            .prior,
        Some(3)
    );
    assert_eq!(
        new_context
            .input(new, new_context.rows[3].start + 6)
            .unwrap()
            .prior,
        None
    );
    assert_eq!(
        record
            .projection()
            .context
            .input(new, new_context.rows[3].start + 3)
            .unwrap()
            .prior,
        Some(3)
    );
    let round4 = new.access().rounds().nth(3).unwrap();
    assert_eq!(round4.inputs().nth(3).unwrap().prior(), Some(3));
    assert_eq!(round4.inputs().nth(6).unwrap().prior(), None);

    // Earlier published snapshots keep their own revision's retention.
    assert_eq!(old.access().rounds().count(), 2);
    assert_eq!(old.access().markdown_context(), old_markdown);
    let old_again = crate::context::Context::new(&old);
    assert_eq!(
        old_again
            .input(&old, old_again.rows[0].start)
            .unwrap()
            .prior,
        None
    );
    assert_eq!(mid.access().rounds().count(), 3);
    assert_eq!(
        mid_context
            .input(&mid, mid_context.rows[1].start)
            .unwrap()
            .prior,
        Some(1)
    );
}
