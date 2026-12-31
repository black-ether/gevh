//! Non-blocking recorded-session loading regressions.

use super::loading::{LoadGate, LoadGateStage, LoadPhase, LoadResult, LoaderEvent, SessionLoader};
use super::*;
use crate::session::playback::LoadError;
use crate::session::playback::{LoadProgress, Playback};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait_until(app: &mut App, mut ready: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !ready(app) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "condition timed out"
        );
        app.tick();
        std::thread::yield_now();
    }
}

fn wait_idle(app: &mut App) {
    wait_until(app, |app| !app.loading_busy());
    app.tick();
}

fn wait_flag(flag: &AtomicBool) {
    let start = Instant::now();
    while !flag.load(Ordering::Acquire) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "worker timed out"
        );
        std::thread::yield_now();
    }
}

fn frame_text(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn temp_copy(name: &str, fixture: &Path) -> (crate::temp::TestDir, PathBuf) {
    let dir = crate::temp::TestDir::new(name);
    let path = dir.join("recording.jsonl");
    std::fs::copy(fixture, &path).unwrap();
    (dir, path)
}

fn start(app: &mut App, adapter: &'static str, path: &Path) -> SessionId {
    app.inspect_recording_snapshot(adapter, path).unwrap()
}

fn fixture(name: &str) -> PathBuf {
    Path::new("tests/fixtures").join(name)
}

#[test]
fn background_loading_matches_synchronous_preparation_and_reuses_projection() {
    for (adapter, relative) in [
        ("codex", "codex.jsonl"),
        ("codex", "greeting-codex.jsonl"),
        ("codex", "window.jsonl"),
        ("codex", "context-window.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
    ] {
        let path = fixture(relative);
        let (sync_playback, sync_snapshot) = Playback::load(adapter, &path).unwrap();
        drop(sync_playback);
        let mut app = App::open_recording(adapter, &path);
        let id = app.ws.default_session_id().unwrap();
        wait_idle(&mut app);
        let record = app.ws.get(id).unwrap();
        let snapshot = record.snapshot().expect("background snapshot installed");
        assert_eq!(
            serde_json::to_value(snapshot).unwrap(),
            serde_json::to_value(&sync_snapshot).unwrap(),
            "snapshot equivalence for {relative}"
        );
        assert_eq!(
            snapshot.markdown().transcript(),
            sync_snapshot.markdown().transcript(),
            "transcript equivalence for {relative}"
        );
        assert_eq!(
            snapshot.markdown().execution(),
            sync_snapshot.markdown().execution(),
            "execution document equivalence for {relative}"
        );
        if let Some(activity) = sync_snapshot.activities.first() {
            assert_eq!(
                snapshot.markdown().activity(&activity.id),
                sync_snapshot.markdown().activity(&activity.id),
                "activity detail equivalence for {relative}"
            );
        }
        let sync_projection = super::workspace::Projection::build(&sync_snapshot);
        assert_eq!(
            record.projection().wall_ids,
            sync_projection.wall_ids,
            "round wall ids for {relative}"
        );
        assert_eq!(record.projection().wall_groups, sync_projection.wall_groups);
        assert_eq!(
            format!("{:?}", record.projection().wall),
            format!("{:?}", sync_projection.wall),
            "wall bricks/actions/reverse mappings for {relative}"
        );
        let bg_rows: Vec<_> = record
            .projection()
            .context
            .rows
            .iter()
            .map(|row| (row.id.clone(), row.start, row.dot))
            .collect();
        let sync_rows: Vec<_> = sync_projection
            .context
            .rows
            .iter()
            .map(|row| (row.id.clone(), row.start, row.dot))
            .collect();
        assert_eq!(bg_rows, sync_rows, "Context rows for {relative}");
        assert_eq!(
            record.projection().context.references,
            sync_projection.context.references
        );
        assert_eq!(record.projection().live_id, sync_projection.live_id);
        // Prepared semantic projection survives transfer and the UI does not
        // rebuild the projection on installation or first draw.
        assert!(snapshot.has_semantic_projection());
        assert_eq!(record.snapshot_revision(), 1);
        let _ = frame_text(&mut app, 120, 32);
        let record = app.ws.get(id).unwrap();
        assert_eq!(record.snapshot_revision(), 1);
        assert!(record.snapshot().unwrap().has_semantic_projection());
    }
}

#[test]
fn async_install_selects_playback_transport_and_shows_timeline() {
    for (adapter, relative) in [("codex", "codex.jsonl"), ("gev", "gev/direct/events.jsonl")] {
        let path = fixture(relative);
        let mut app = App::open_recording(adapter, &path);
        let id = app.ws.default_session_id().unwrap();
        assert!(
            app.playback().is_none(),
            "no transport while {relative} is still loading"
        );
        wait_idle(&mut app);
        assert_eq!(
            app.ws.playback_id(),
            Some(id),
            "installing {relative} selects it as the playback transport"
        );
        assert!(app.playback().is_some(), "playback available for {relative}");
        let _ = frame_text(&mut app, 120, 32);
        assert!(
            app.hits.timeline_track.is_some(),
            "timeline row drawn for freshly loaded {relative}"
        );
    }
}

#[test]
fn loading_phase_progress_and_delayed_indicator_render_in_session_pane() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let id = start(&mut app, "codex", &fixture);
    let view = app.pane_session_view(app.win.layout.focus()).unwrap();
    assert_eq!(app.view_session(view), id);
    wait_idle(&mut app);
    // Re-create a deterministic loading state in the installed record's slot
    // is not needed: inspect a separate path under a fresh app below.
    let mut app = App::new();
    let id = start(&mut app, "codex", &fixture);
    {
        let loading = app.ws.get_mut(id).unwrap().loading_mut().unwrap();
        loading.phase = LoadPhase::Reading {
            processed: 7_079_270,
            total: 12_204_518,
        };
        loading.registered_at = Instant::now();
    }
    let hidden = frame_text(&mut app, 120, 30);
    assert!(!hidden.contains("Loading session…"), "{hidden}");

    let loading = app.ws.get_mut(id).unwrap().loading_mut().unwrap();
    loading.registered_at = Instant::now() - Duration::from_millis(250);
    let visible = frame_text(&mut app, 120, 30);
    assert!(visible.contains("Loading session…"), "{visible}");
    assert!(visible.contains("58%"), "{visible}");
    assert!(visible.contains("MB"), "{visible}");

    let loading = app.ws.get_mut(id).unwrap().loading_mut().unwrap();
    loading.phase = LoadPhase::PreparingProjection;
    let preparing = frame_text(&mut app, 120, 30);
    assert!(preparing.contains("Preparing session…"), "{preparing}");
}

#[test]
fn loading_gate_reports_preparing_phase_and_hides_wall_until_installed() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    app.arm_loading_gate(gate.clone());
    let id = start(&mut app, "codex", &fixture);
    gate.wait_reached();
    wait_until(&mut app, |app| {
        app.ws
            .get(id)
            .and_then(SessionRecord::loading)
            .is_some_and(|loading| matches!(loading.phase, LoadPhase::PreparingProjection))
    });
    assert!(app.ws.get(id).unwrap().snapshot().is_none());
    assert!(app.slots(app.win.views.get(app.win.views.ids().next().unwrap())) == 0);
    let old = Instant::now();
    app.ws
        .get_mut(id)
        .unwrap()
        .loading_mut()
        .unwrap()
        .registered_at = old - Duration::from_millis(250);
    let text = frame_text(&mut app, 120, 30);
    assert!(text.contains("Preparing session…"), "{text}");
    assert!(!text.contains("No model rounds identified"), "{text}");
    gate.release();
    wait_idle(&mut app);
    let record = app.ws.get(id).unwrap();
    assert!(record.snapshot().is_some());
    assert!(record.loading().is_none());
    assert!(record.projection().wall_ids.len() > 0);
}

#[test]
fn failed_loading_shows_actionable_error_in_pane() {
    let dir = crate::temp::TestDir::new("load-fail");
    let path = dir.join("missing.jsonl");
    let mut app = App::new();
    let id = start(&mut app, "codex", &path);
    wait_idle(&mut app);
    let record = app.ws.get(id).unwrap();
    let loading = record.loading().expect("failed loading record remains");
    assert!(matches!(loading.phase, LoadPhase::Failed(_)));
    let text = frame_text(&mut app, 140, 30);
    assert!(text.contains("Failed to load session"), "{text}");
    assert!(
        text.contains("Check the recording file and adapter"),
        "{text}"
    );
}

#[test]
fn closing_loading_tab_cancels_cooperatively() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    app.arm_loading_gate(gate.clone());
    let id = start(&mut app, "codex", &fixture);
    gate.wait_reached();
    let (_cancel, done) = app.loading_tokens(id).unwrap();
    app.close_focused_tab();
    assert!(matches!(
        app.ws
            .get(id)
            .and_then(SessionRecord::loading)
            .map(|l| &l.phase),
        Some(LoadPhase::Cancelled)
    ));
    gate.release();
    wait_flag(&done);
    wait_idle(&mut app);
    assert!(app
        .ws
        .get(id)
        .is_none_or(|record| record.snapshot().is_none()));
    assert_eq!(app.active_loading_workers(), 0);
}

#[test]
fn application_shutdown_cancels_without_joining_ui_thread() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    app.arm_loading_gate(gate.clone());
    let id = start(&mut app, "codex", &fixture);
    gate.wait_reached();
    let (cancel, done) = app.loading_tokens(id).unwrap();
    drop(app);
    assert!(cancel.load(Ordering::Relaxed));
    gate.release();
    wait_flag(&done);
}

#[test]
fn duplicate_requests_share_one_worker_and_stable_identity() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    app.arm_loading_gate(gate.clone());
    let id = start(&mut app, "codex", &fixture);
    gate.wait_reached();
    let request = app.ws.get(id).unwrap().loading().unwrap().request;
    let first_id = start(&mut app, "codex", &fixture);
    assert_eq!(id, first_id);
    assert_eq!(app.ws.get(id).unwrap().loading().unwrap().request, request);
    assert_eq!(app.loading_job_count(), 1);
    assert_eq!(app.active_loading_workers(), 1);
    assert_eq!(app.ws.session_entries().len(), 1);
    gate.release();
    wait_idle(&mut app);
    assert!(app.ws.get(id).unwrap().snapshot().is_some());
}

#[test]
fn rapid_selection_changes_cancel_abandoned_and_keep_newer_selection() {
    let (dir_a, path_a) = temp_copy("load-rapid-a", &fixture("codex.jsonl"));
    let (_dir_b, path_b) = temp_copy("load-rapid-b", &fixture("greeting-codex.jsonl"));
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    app.arm_loading_gate(gate.clone());
    let a = start(&mut app, "codex", &path_a);
    gate.wait_reached();
    let (_cancel_a, done_a) = app.loading_tokens(a).unwrap();
    let b = start(&mut app, "codex", &path_b);
    let view = app.pane_session_view(app.win.layout.focus()).unwrap();
    assert!(app.bind_session_view(view, b));
    assert!(matches!(
        app.ws
            .get(a)
            .and_then(SessionRecord::loading)
            .map(|l| &l.phase),
        Some(LoadPhase::Cancelled)
    ));
    wait_until(&mut app, |app| {
        app.ws
            .get(b)
            .is_some_and(|record| record.snapshot().is_some())
    });
    gate.release();
    wait_flag(&done_a);
    wait_idle(&mut app);
    assert!(app
        .ws
        .get(a)
        .is_none_or(|record| record.snapshot().is_none()));
    assert_eq!(app.view_session(view), b);
    assert!(app.ws.get(b).unwrap().snapshot().is_some());
    drop(dir_a);
}

#[test]
fn stale_completion_is_rejected_after_retry() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeResult));
    app.arm_loading_gate(gate.clone());
    let id = start(&mut app, "codex", &fixture);
    gate.wait_reached();
    let old_request = app.ws.get(id).unwrap().loading().unwrap().request;
    let (_old_cancel, old_done) = app.loading_tokens(id).unwrap();
    app.loader.cancel(old_request);
    app.ws.cancel_loading(id, old_request);
    app.tick();
    // Retry in place: a new request installs first.
    let same_id = start(&mut app, "codex", &fixture);
    assert_eq!(same_id, id);
    wait_until(&mut app, |app| {
        app.ws
            .get(id)
            .is_some_and(|record| record.snapshot().is_some())
    });
    let revision = app.ws.get(id).unwrap().snapshot_revision();
    gate.release();
    wait_flag(&old_done);
    wait_idle(&mut app);
    let record = app.ws.get(id).unwrap();
    assert!(record.snapshot().is_some());
    assert!(record.loading().is_none());
    assert_eq!(record.snapshot_revision(), revision);
}

#[test]
fn recording_growth_during_loading_is_outside_captured_boundary_and_follow_tracks_it() {
    let (_dir, path) = temp_copy("load-growth", &fixture("codex.jsonl"));
    let baseline = {
        let (playback, snapshot) = Playback::load("codex", &path).unwrap();
        drop(playback);
        snapshot
    };
    let mut app = App::new();
    let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeResult));
    app.arm_loading_gate(gate.clone());
    let id = start(&mut app, "codex", &path);
    gate.wait_reached();
    let extra = "{\"type\":\"event_msg\",\"timestamp\":\"2026-12-21T00:00:00.000Z\",\"payload\":{\"type\":\"task_complete\",\"turn_id\":\"late\"}}\n";
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut file, extra.as_bytes()).unwrap();
    drop(file);
    gate.release();
    wait_idle(&mut app);
    let loaded = app.ws.get(id).unwrap().snapshot().unwrap();
    assert_eq!(
        serde_json::to_value(loaded).unwrap(),
        serde_json::to_value(&baseline).unwrap(),
        "records appended after the captured boundary are not in the loaded snapshot"
    );
    // Existing follow/resume-on-growth path picks up the appended record.
    let before = loaded.raw_records.len();
    assert!(app
        .ws
        .follow_existing_live(id, path.clone(), "codex")
        .unwrap());
    let start = Instant::now();
    while app
        .ws
        .get(id)
        .and_then(SessionRecord::snapshot)
        .is_none_or(|snapshot| snapshot.raw_records.len() <= before)
    {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "follow timed out"
        );
        app.tick();
        std::thread::yield_now();
    }
}

#[test]
fn recorded_to_live_follow_publishes_incremental_command_links_on_growth() {
    use crate::session::{Evidence, Kind, Link};
    let dir = crate::temp::TestDir::new("recorded-to-live");
    let path = dir.join("recording.jsonl");
    let t0 = 1_767_225_600_000u64;
    let rows = vec![
        serde_json::json!({
            "type": "response_item",
            "timestamp": t0.to_string(),
            "metadata": {},
            "payload": {
                "type": "function_call",
                "name": "exec",
                "call_id": "call-a",
                "arguments": "{\"cmd\":\"one\"}",
                "turn_id": "t1",
            },
        }),
        serde_json::json!({
            "type": "response_item",
            "timestamp": (t0 + 10).to_string(),
            "metadata": {},
            "payload": {
                "type": "function_call",
                "name": "exec",
                "call_id": "call-b",
                "arguments": "{\"cmd\":\"two\"}",
                "turn_id": "t1",
            },
        }),
        serde_json::json!({
            "type": "event_msg",
            "timestamp": (t0 + 100).to_string(),
            "payload": {
                "type": "item_completed",
                "started_at_ms": t0 + 100,
                "completed_at_ms": t0 + 150,
                "turn_id": "t1",
                "item": {
                    "type": "CommandExecution",
                    "id": "cmd-late",
                    "command": "unmatched-script",
                    "cwd": "C:/repo",
                    "aggregated_output": "shared-late",
                    "status": "completed",
                    "exit_code": 0,
                },
            },
        }),
    ];
    let mut text = String::new();
    for row in &rows {
        text.push_str(&format!("{row}\n"));
    }
    std::fs::write(&path, text).unwrap();
    let parent = |snapshot: &crate::session::Session| {
        snapshot
            .activities
            .iter()
            .filter(|activity| activity.kind == Kind::Command)
            .flat_map(|activity| activity.links.iter())
            .find_map(|link| match link {
                Link::Parent { parent, evidence } => Some((parent.clone(), *evidence)),
                _ => None,
            })
    };
    let mut app = App::load_recording("codex", &path).unwrap();
    let id = app.ws.default_session_id().unwrap();
    assert_eq!(parent(app.ws.get(id).unwrap().snapshot().unwrap()), None);
    let tool_id = app
        .ws
        .get(id)
        .unwrap()
        .snapshot()
        .unwrap()
        .activities
        .iter()
        .find(|activity| activity.kind == Kind::Tool)
        .unwrap()
        .id
        .clone();
    assert!(app
        .ws
        .follow_existing_live(id, path.clone(), "codex")
        .unwrap());
    let late = serde_json::json!({
        "type": "response_item",
        "timestamp": (t0 + 200).to_string(),
        "metadata": {},
        "payload": {
            "type": "function_call_output",
            "call_id": "call-a",
            "output": "shared-late",
        },
    });
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut file, format!("{late}\n").as_bytes()).unwrap();
    drop(file);
    let expected = Some((tool_id, Evidence::Inferred));
    wait_until(&mut app, |app| {
        app.ws.get(id).is_some_and(|record| {
            record
                .snapshot()
                .is_some_and(|snapshot| parent(snapshot) == expected)
        })
    });
    let record = app.ws.get(id).unwrap();
    assert!(record.live().unwrap().reader.is_some());
    assert_eq!(parent(record.snapshot().unwrap()), expected);
}

#[test]
fn truncation_during_capture_fails_with_actionable_error() {
    let (_dir, path) = temp_copy("load-truncate", &fixture("codex.jsonl"));
    let cancel = AtomicBool::new(false);
    let mut truncated = false;
    let result = Playback::load_controlled("codex", &path, &cancel, &mut |progress| {
        if let LoadProgress::Reading { bytes, .. } = progress {
            if bytes > 0 && !truncated {
                truncated = true;
                let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
                file.set_len(0).unwrap();
            }
        }
    });
    match result {
        Err(LoadError::Io(error)) => {
            assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
            assert!(error.to_string().contains("truncated during loading"));
        }
        _ => panic!("truncated capture unexpectedly succeeded"),
    }
}

#[test]
fn background_worker_concurrency_is_bounded_and_queue_drains() {
    use super::loading::SessionLoader;
    let fixture = fixture("codex.jsonl");
    let mut loader = SessionLoader::default();
    let mut gates = Vec::new();
    let mut requests = Vec::new();
    for index in 0..3 {
        let request = loader.reserve_request();
        let session = SessionId::from_test(index + 1);
        if index < 2 {
            let gate = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
            loader.arm_gate(gate.clone());
            gates.push(gate);
        }
        loader.submit(request, session, "codex".into(), fixture.clone());
        requests.push((request, session));
    }
    assert_eq!(loader.active_workers(), 2);
    assert_eq!(loader.job_count(), 3);
    gates[0].wait_reached();
    gates[1].wait_reached();
    gates[0].release();
    let start = Instant::now();
    loop {
        let events = loader.poll();
        if events.iter().any(|event| {
            matches!(event, super::loading::LoaderEvent::Finished { request, .. } if *request == requests[0].0)
        }) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "first worker did not finish"
        );
        std::thread::yield_now();
    }
    // The queued third job starts as soon as one worker slot is free.
    assert_eq!(loader.active_workers(), 2);
    gates[1].release();
    let start = Instant::now();
    while loader.job_count() > 0 {
        let _ = loader.poll();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "workers did not drain"
        );
        std::thread::yield_now();
    }
    assert_eq!(loader.active_workers(), 0);
}

#[test]
fn preparation_panic_transitions_request_to_failed_and_releases_slot() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    app.loader.arm_panic(LoadGateStage::BeforeProjection);
    let id = start(&mut app, "codex", &fixture);
    let request = app.ws.get(id).unwrap().loading().unwrap().request;
    wait_idle(&mut app);
    let record = app.ws.get(id).unwrap();
    let loading = record.loading().expect("panicked loading record remains");
    assert_eq!(loading.request, request);
    assert!(!loading.is_active());
    match &loading.phase {
        LoadPhase::Failed(message) => {
            assert!(message.contains("panicked"), "{message}");
            assert!(message.contains("injected"), "{message}");
        }
        phase => panic!("expected Failed, got {phase:?}"),
    }
    assert!(record.snapshot().is_none());
    assert_eq!(app.active_loading_workers(), 0);
    assert_eq!(app.loading_job_count(), 0);
    let text = frame_text(&mut app, 140, 30);
    assert!(text.contains("Failed to load session"), "{text}");
    assert!(
        text.contains("Check the recording file and adapter"),
        "{text}"
    );
}

#[test]
fn two_panicking_workers_do_not_permanently_exhaust_loader() {
    let fixture_a = fixture("codex.jsonl");
    let fixture_b = fixture("greeting-codex.jsonl");
    let fixture_c = fixture("window.jsonl");
    let mut loader = SessionLoader::default();
    let gate_a = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    let gate_b = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    loader.arm_gate(gate_a.clone());
    loader.arm_panic(LoadGateStage::BeforeProjection);
    let request_a = loader.reserve_request();
    let session_a = SessionId::from_test(1);
    loader.submit(request_a, session_a, "codex".into(), fixture_a);
    loader.arm_gate(gate_b.clone());
    loader.arm_panic(LoadGateStage::BeforeProjection);
    let request_b = loader.reserve_request();
    let session_b = SessionId::from_test(2);
    loader.submit(request_b, session_b, "codex".into(), fixture_b);
    assert_eq!(loader.active_workers(), 2);
    gate_a.wait_reached();
    gate_b.wait_reached();
    gate_a.release();
    gate_b.release();
    let mut failed = Vec::new();
    let start = Instant::now();
    while failed.len() < 2 {
        for event in loader.poll() {
            if let LoaderEvent::Finished {
                request,
                result: LoadResult::Failed(_),
                ..
            } = event
            {
                failed.push(request);
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "panicking workers did not terminate"
        );
        std::thread::yield_now();
    }
    assert!(failed.contains(&request_a), "{failed:?}");
    assert!(failed.contains(&request_b), "{failed:?}");
    assert_eq!(loader.active_workers(), 0);

    let request_c = loader.reserve_request();
    let session_c = SessionId::from_test(3);
    loader.submit(request_c, session_c, "codex".into(), fixture_c);
    assert_eq!(loader.active_workers(), 1);
    let mut c_ready = false;
    let start = Instant::now();
    while loader.job_count() > 0 {
        for event in loader.poll() {
            if let LoaderEvent::Finished {
                request,
                result: LoadResult::Ready(_),
                ..
            } = event
            {
                if request == request_c {
                    c_ready = true;
                }
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "loader did not recover after panics"
        );
        std::thread::yield_now();
    }
    assert!(c_ready);
    assert_eq!(loader.active_workers(), 0);
}

#[test]
fn queued_work_proceeds_after_worker_panic() {
    let fixture_a = fixture("codex.jsonl");
    let fixture_b = fixture("greeting-codex.jsonl");
    let fixture_c = fixture("window.jsonl");
    let mut loader = SessionLoader::default();
    let gate_a = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    let gate_b = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    loader.arm_gate(gate_a.clone());
    loader.arm_panic(LoadGateStage::BeforeProjection);
    let request_a = loader.reserve_request();
    loader.submit(
        request_a,
        SessionId::from_test(1),
        "codex".into(),
        fixture_a,
    );
    loader.arm_gate(gate_b.clone());
    let request_b = loader.reserve_request();
    loader.submit(
        request_b,
        SessionId::from_test(2),
        "codex".into(),
        fixture_b,
    );
    let request_c = loader.reserve_request();
    loader.submit(
        request_c,
        SessionId::from_test(3),
        "codex".into(),
        fixture_c,
    );
    assert_eq!(loader.active_workers(), 2);
    assert_eq!(loader.job_count(), 3);
    gate_a.wait_reached();
    gate_b.wait_reached();
    gate_a.release();

    let mut a_failed = false;
    let mut c_ready = false;
    let start = Instant::now();
    while !c_ready {
        for event in loader.poll() {
            match event {
                LoaderEvent::Finished {
                    request,
                    result: LoadResult::Failed(_),
                    ..
                } if request == request_a => a_failed = true,
                LoaderEvent::Finished {
                    request,
                    result: LoadResult::Ready(_),
                    ..
                } if request == request_c => c_ready = true,
                _ => {}
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "queued job did not proceed after panic"
        );
        std::thread::yield_now();
    }
    assert!(a_failed);
    assert!(c_ready);
    assert_eq!(loader.active_workers(), 1);
    gate_b.release();
    let start = Instant::now();
    while loader.job_count() > 0 {
        let _ = loader.poll();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "loader did not drain"
        );
        std::thread::yield_now();
    }
    assert_eq!(loader.active_workers(), 0);
}

#[test]
fn failed_request_can_be_retried_successfully() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    app.loader.arm_panic(LoadGateStage::BeforeProjection);
    let id = start(&mut app, "codex", &fixture);
    let first_request = app.ws.get(id).unwrap().loading().unwrap().request;
    wait_idle(&mut app);
    assert!(matches!(
        app.ws
            .get(id)
            .and_then(SessionRecord::loading)
            .map(|loading| &loading.phase),
        Some(LoadPhase::Failed(_))
    ));
    assert!(app.ws.get(id).unwrap().snapshot().is_none());

    let same_id = start(&mut app, "codex", &fixture);
    assert_eq!(same_id, id);
    let second_request = app.ws.get(id).unwrap().loading().unwrap().request;
    assert_ne!(first_request, second_request);
    wait_idle(&mut app);
    let record = app.ws.get(id).unwrap();
    assert!(record.snapshot().is_some());
    assert!(record.loading().is_none());
    assert_eq!(app.active_loading_workers(), 0);
    assert_eq!(app.loading_job_count(), 0);
}

#[test]
fn spawn_failure_does_not_undercount_or_exceed_worker_bound() {
    let fixture_a = fixture("codex.jsonl");
    let fixture_b = fixture("greeting-codex.jsonl");
    let fixture_c = fixture("window.jsonl");
    let fixture_d = fixture("context-window.jsonl");
    let mut loader = SessionLoader::default();
    let gate_a = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    loader.arm_gate(gate_a.clone());
    let request_a = loader.reserve_request();
    loader.submit(
        request_a,
        SessionId::from_test(1),
        "codex".into(),
        fixture_a,
    );
    assert_eq!(loader.active_workers(), 1);

    loader.arm_spawn_failure();
    let request_b = loader.reserve_request();
    loader.submit(
        request_b,
        SessionId::from_test(2),
        "codex".into(),
        fixture_b,
    );
    let mut b_failed = false;
    let start = Instant::now();
    while !b_failed {
        for event in loader.poll() {
            if let LoaderEvent::Finished {
                request,
                result: LoadResult::Failed(message),
                ..
            } = event
            {
                if request == request_b {
                    assert!(message.contains("cannot start"), "{message}");
                    b_failed = true;
                }
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "spawn failure event was not delivered"
        );
        std::thread::yield_now();
    }
    assert_eq!(loader.active_workers(), 1);
    assert_eq!(loader.job_count(), 1);

    let gate_c = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    loader.arm_gate(gate_c.clone());
    let request_c = loader.reserve_request();
    loader.submit(
        request_c,
        SessionId::from_test(3),
        "codex".into(),
        fixture_c,
    );
    assert_eq!(loader.active_workers(), 2);
    let request_d = loader.reserve_request();
    loader.submit(
        request_d,
        SessionId::from_test(4),
        "codex".into(),
        fixture_d,
    );
    assert_eq!(loader.active_workers(), 2);
    assert_eq!(loader.job_count(), 3);
    gate_a.wait_reached();
    gate_c.wait_reached();

    gate_a.release();
    let mut a_done = false;
    let start = Instant::now();
    while !a_done {
        for event in loader.poll() {
            if let LoaderEvent::Finished { request, .. } = event {
                if request == request_a {
                    a_done = true;
                }
            }
        }
        assert!(loader.active_workers() <= 2);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "first worker did not finish"
        );
        std::thread::yield_now();
    }
    assert!(loader.active_workers() <= 2);

    gate_c.release();
    let start = Instant::now();
    while loader.job_count() > 0 {
        let _ = loader.poll();
        assert!(loader.active_workers() <= 2);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "loader did not drain"
        );
        std::thread::yield_now();
    }
    assert_eq!(loader.active_workers(), 0);
}

#[test]
fn cancellation_followed_by_worker_panic_preserves_newer_request_and_slot() {
    let fixture = fixture("codex.jsonl");
    let mut app = App::new();
    let gate_old = Arc::new(LoadGate::new(LoadGateStage::BeforeProjection));
    app.loader.arm_gate(gate_old.clone());
    app.loader.arm_panic(LoadGateStage::BeforeProjection);
    let id = start(&mut app, "codex", &fixture);
    gate_old.wait_reached();
    let old_request = app.ws.get(id).unwrap().loading().unwrap().request;
    let (_old_cancel, old_done) = app.loading_tokens(id).unwrap();
    app.loader.cancel(old_request);
    assert!(app.ws.cancel_loading(id, old_request));
    app.tick();
    assert!(matches!(
        app.ws
            .get(id)
            .and_then(SessionRecord::loading)
            .map(|loading| &loading.phase),
        Some(LoadPhase::Cancelled)
    ));
    assert_eq!(
        app.active_loading_workers(),
        1,
        "cancelled worker retains its slot until termination"
    );

    let gate_new = Arc::new(LoadGate::new(LoadGateStage::BeforeResult));
    app.loader.arm_gate(gate_new.clone());
    let same_id = start(&mut app, "codex", &fixture);
    assert_eq!(same_id, id);
    let new_request = app.ws.get(id).unwrap().loading().unwrap().request;
    assert_ne!(old_request, new_request);
    gate_new.wait_reached();
    assert_eq!(app.active_loading_workers(), 2);

    gate_old.release();
    wait_flag(&old_done);
    wait_until(&mut app, |app| app.active_loading_workers() == 1);
    let loading = app.ws.get(id).unwrap().loading().unwrap();
    assert_eq!(loading.request, new_request);
    assert!(loading.is_active(), "{:?}", loading.phase);
    assert!(app.ws.get(id).unwrap().snapshot().is_none());
    assert_eq!(
        app.active_loading_workers(),
        1,
        "old panic released only its own worker slot"
    );

    gate_new.release();
    wait_idle(&mut app);
    let record = app.ws.get(id).unwrap();
    assert!(record.snapshot().is_some());
    assert!(record.loading().is_none());
    assert_eq!(app.active_loading_workers(), 0);
}

#[derive(Clone, Copy)]
struct ProcessSample {
    rss: u64,
    peak_rss: u64,
}

#[cfg(windows)]
fn process_sample() -> ProcessSample {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut core::ffi::c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let handle = unsafe { GetCurrentProcess() };
    let mut counters = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            handle,
            &mut counters,
            std::mem::size_of::<ProcessMemoryCounters>() as u32,
        )
    };
    assert_ne!(ok, 0);
    ProcessSample {
        rss: counters.working_set_size as u64,
        peak_rss: counters.peak_working_set_size as u64,
    }
}

#[cfg(not(windows))]
fn process_sample() -> ProcessSample {
    ProcessSample {
        rss: 0,
        peak_rss: 0,
    }
}

fn perf_path() -> (String, PathBuf) {
    let path = PathBuf::from(std::env::var("GEVH_PERF_FILE").expect("GEVH_PERF_FILE"));
    let adapter = std::env::var("GEVH_PERF_ADAPTER").unwrap_or_else(|_| "codex".into());
    (adapter, path)
}

#[test]
#[ignore = "release performance probe; set GEVH_PERF_FILE and GEVH_PERF_ADAPTER"]
fn perf_probe_sync_baseline() {
    let (adapter, path) = perf_path();
    let bytes = std::fs::metadata(&path).unwrap().len();
    let t = Instant::now();
    let (playback, snapshot) = Playback::load(&adapter, &path).unwrap();
    let ingest = t.elapsed();
    drop(playback);
    let t = Instant::now();
    let semantic = snapshot.semantic_projection();
    let semantic_time = t.elapsed();
    let semantic_rounds = semantic.rounds.len();
    let t = Instant::now();
    let wall = crate::session::wall_projection(&snapshot);
    let wall_time = t.elapsed();
    let t = Instant::now();
    let context = crate::context::Context::new(&snapshot);
    let context_time = t.elapsed();
    let total_projection = semantic_time + wall_time + context_time;
    let rounds = snapshot.access().rounds().count();
    let activities = snapshot.activities.len();
    let mem = process_sample();
    println!(
        "SYNC file={} bytes={} activities={} rounds={} semantic_rounds={} ingest_ms={:.2} semantic_ms={:.2} wall_ms={:.2} context_ms={:.2} projection_ms={:.2} wall_ids={} wall_slots={} context_rows={} rss_mib={:.1} peak_mib={:.1}",
        path.display(),
        bytes,
        activities,
        rounds,
        semantic_rounds,
        ingest.as_secs_f64() * 1000.0,
        semantic_time.as_secs_f64() * 1000.0,
        wall_time.as_secs_f64() * 1000.0,
        context_time.as_secs_f64() * 1000.0,
        total_projection.as_secs_f64() * 1000.0,
        snapshot.access().rounds().count(),
        wall.slots.len(),
        context.count,
        mem.rss as f64 / (1024.0 * 1024.0),
        mem.peak_rss as f64 / (1024.0 * 1024.0),
    );
}

#[test]
#[ignore = "release performance probe; set GEVH_PERF_FILE and GEVH_PERF_ADAPTER"]
fn perf_probe_background() {
    let (adapter, path) = perf_path();
    let adapter: &'static str = if adapter == "gev" { "gev" } else { "codex" };
    let bytes = std::fs::metadata(&path).unwrap().len();
    let mut app = App::new();
    let t0 = Instant::now();
    let id = start(&mut app, adapter, &path);
    let registration = t0.elapsed();
    let mut first_progress = None;
    let mut first_preparing = None;
    let mut first_visible = None;
    let mut installed = None;
    let mut install_ms = 0.0;
    let mut max_workers = 0usize;
    let mut tick_times = Vec::new();
    let mut draw_times = Vec::new();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 32)).unwrap();
    let start_time = Instant::now();
    loop {
        let before_installed = app.ws.get(id).is_some_and(|r| r.snapshot().is_some());
        let tick_start = Instant::now();
        app.tick();
        let tick_elapsed = tick_start.elapsed();
        tick_times.push(tick_elapsed.as_secs_f64() * 1000.0);
        max_workers = max_workers.max(app.active_loading_workers());
        if let Some(record) = app.ws.get(id) {
            if let Some(loading) = record.loading() {
                match loading.phase {
                    LoadPhase::Queued => {}
                    _ => {
                        if first_progress.is_none() {
                            first_progress = Some(start_time.elapsed());
                        }
                        if matches!(loading.phase, LoadPhase::PreparingProjection)
                            && first_preparing.is_none()
                        {
                            first_preparing = Some(start_time.elapsed());
                        }
                    }
                }
            }
            if !before_installed && record.snapshot().is_some() {
                installed = Some(start_time.elapsed());
                install_ms = tick_elapsed.as_secs_f64() * 1000.0;
            }
        }
        let draw_start = Instant::now();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        draw_times.push(draw_start.elapsed().as_secs_f64() * 1000.0);
        if first_visible.is_none() {
            let buffer = terminal.backend().buffer();
            let text: String = (0..32)
                .flat_map(|y| (0..120).map(move |x| buffer[(x, y)].symbol().to_owned()))
                .collect();
            if text.contains("Loading session") || text.contains("Preparing session") {
                first_visible = Some(start_time.elapsed());
            }
        }
        if installed.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let snapshot = app.ws.get(id).unwrap().snapshot().unwrap();
    let rounds = snapshot.access().rounds().count();
    let activities = snapshot.activities.len();
    let total = installed.unwrap();
    let preparing = first_preparing.unwrap_or(total);
    let ingest_ms = preparing.as_secs_f64() * 1000.0;
    let projection_ms = total.saturating_sub(preparing).as_secs_f64() * 1000.0;
    tick_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    draw_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = |v: &[f64]| {
        v.get((v.len() as f64 * 0.95) as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let mem = process_sample();
    drop(app);

    // Cancellation latency on a fresh second load of the same recording.
    let mut cancel_app = App::new();
    let cancel_id = start(&mut cancel_app, adapter, &path);
    let cancel_start = Instant::now();
    loop {
        cancel_app.tick();
        let phase = cancel_app
            .ws
            .get(cancel_id)
            .and_then(SessionRecord::loading)
            .map(|loading| loading.phase.clone());
        if matches!(phase, Some(LoadPhase::Interpreting { .. })) {
            break;
        }
        assert!(cancel_start.elapsed() < Duration::from_secs(30));
        std::thread::yield_now();
    }
    let cancel_t0 = Instant::now();
    cancel_app.remove_session_record(cancel_id);
    while cancel_app.loading_busy() {
        cancel_app.tick();
        std::thread::yield_now();
    }
    let cancel_latency = cancel_t0.elapsed();
    drop(cancel_app);

    println!(
        "BACKGROUND file={} bytes={} activities={} rounds={} registration_ms={:.2} first_progress_ms={:.2} first_visible_ms={:.2} ingest_ms={:.2} projection_ms={:.2} install_ms={:.2} total_ms={:.2} tick_p95_ms={:.2} tick_max_ms={:.2} draw_p95_ms={:.2} draw_max_ms={:.2} max_workers={} cancel_ms={:.2} rss_mib={:.1} peak_mib={:.1}",
        path.display(),
        bytes,
        activities,
        rounds,
        registration.as_secs_f64() * 1000.0,
        first_progress.map_or(-1.0, |d| d.as_secs_f64() * 1000.0),
        first_visible.map_or(-1.0, |d| d.as_secs_f64() * 1000.0),
        ingest_ms,
        projection_ms,
        install_ms,
        total.as_secs_f64() * 1000.0,
        p95(&tick_times),
        tick_times.last().copied().unwrap_or(0.0),
        p95(&draw_times),
        draw_times.last().copied().unwrap_or(0.0),
        max_workers,
        cancel_latency.as_secs_f64() * 1000.0,
        mem.rss as f64 / (1024.0 * 1024.0),
        mem.peak_rss as f64 / (1024.0 * 1024.0),
    );
}
