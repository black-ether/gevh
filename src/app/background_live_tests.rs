//! Focused background live projection preparation tests.

use super::*;
use crate::session::live::Reader;
use crate::session::Session;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
fn removal_and_shutdown_during_preparation_join_within_bound() {
    for shutdown in [false, true] {
        let (_dir, path, _all) = temp_prefix("bg-bounded", "greeting-codex.jsonl", usize::MAX);
        let started = Arc::new(AtomicBool::new(false));
        let worker_started = started.clone();
        let worker_path = path.clone();
        let reader = Reader::<workspace::Projection>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |_| {
                worker_started.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(120));
                workspace::Projection::default()
            },
        )
        .unwrap();
        let mut app = new_app();
        let mut binding = workspace::LiveBinding::monitoring("codex");
        binding.path = Some(path.clone());
        binding.state = workspace::Lifecycle::Following;
        binding.installed = Some(Session::default());
        binding.reader = Some(reader);
        let id = app.ws.insert_synthetic(SessionSource::Live(binding));
        let start = Instant::now();
        while !started.load(Ordering::SeqCst) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        let close_start = Instant::now();
        if shutdown {
            drop(app);
        } else {
            assert!(app.remove_session_record(id));
            assert!(app.ws.get(id).is_none());
        }
        assert!(
            close_start.elapsed() < Duration::from_secs(1),
            "preparation join waited too long: {:?}",
            close_start.elapsed()
        );
    }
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
