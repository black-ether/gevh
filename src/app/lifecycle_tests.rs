//! L4.2b: default inspection policy, independent managed launches and playback
//! targeting across retained sessions.

use super::test_support::inspection;
use super::workspace::{Lifecycle, LiveBinding};
use super::*;
use crate::bsp::Dir;
use crate::pty::PtyTab;
use crate::session::playback::Playback;
use crate::session::Session as Snapshot;
use portable_pty::CommandBuilder;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn until(app: &mut App, ready: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !ready(app) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "condition timed out"
        );
        std::thread::sleep(Duration::from_millis(16));
        app.tick();
    }
}

fn spawn_rooted_shell(app: &mut App) -> (ShellId, PathBuf) {
    let pane = app.win.layout.focus();
    let mut cmd = CommandBuilder::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
    cmd.env_remove("GEV_AI_LOG_DIR");
    cmd.env("GEV_CONFIG_DIR", crate::pty::launch_root().unwrap());
    let root = crate::pty::pane_environment(&mut cmd).unwrap().unwrap();
    let mut tab = PtyTab::spawn_command(80, 24, Path::new("shell"), cmd).unwrap();
    tab.recording_root = Some(root.clone());
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    app.win.layout.set_focus(pane);
    (id, root)
}

fn turn_line(session: &str, turn: u64) -> String {
    format!(
        "{{\"kind\":\"turn_start\",\"question\":\"q{turn}\",\"session_id\":\"{session}\",\"target\":{{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]}},\"ts\":\"2026-12-15T00:00:0{turn}.000Z\",\"turn_id\":{turn}}}\n"
    )
}

fn write_recording(root: &Path, name: &str, session: &str, extra: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        format!("{{\"kind\":\"session_start\",\"session_id\":\"{session}\"}}\n{extra}"),
    )
    .unwrap();
    path
}

fn append(path: &Path, text: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn session_by_name(app: &App, name: &str) -> Option<SessionId> {
    app.ws.session_entries().iter().find_map(|entry| {
        let record = app.ws.get(entry.id)?;
        (record.snapshot()?.session_id.as_deref() == Some(name)).then_some(entry.id)
    })
}

fn synthetic(snapshot: Snapshot) -> SessionSource {
    SessionSource::Static(StaticSession { snapshot })
}

fn live_source(shell: u64, state: Lifecycle) -> SessionSource {
    let mut binding = LiveBinding::waiting(ShellId(shell), "gev");
    binding.state = state;
    binding.installed = Some(Snapshot::default());
    SessionSource::Live(binding)
}

fn add_recorded(app: &mut App, adapter: &str, path: &Path) -> SessionId {
    let (playback, snapshot) = Playback::load(adapter, path).unwrap();
    let id = app
        .ws
        .insert_synthetic(SessionSource::Recorded(RecordedSession {
            playback,
            installed: Some(snapshot),
        }));
    app.sync_session(id);
    id
}

fn pick(app: &mut App, pane: crate::bsp::PaneId, session: SessionId) {
    let active = app
        .active_session_entries()
        .iter()
        .position(|entry| entry.id == session);
    if let Some(index) = active {
        app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
        app.session_menu = Some(SessionMenu { selected: index });
        app.choose_session(index, false);
    } else {
        let session_tab = app
            .win
            .tab_strip(pane)
            .and_then(|strip| {
                strip
                    .tabs()
                    .iter()
                    .find(|tab| matches!(tab.kind(), TabKind::Session(_)))
                    .map(|tab| tab.id())
            })
            .or_else(|| {
                app.add_session_tab(pane);
                app.win.tab_strip(pane).and_then(|strip| {
                    strip
                        .tabs()
                        .iter()
                        .find(|tab| matches!(tab.kind(), TabKind::Session(_)))
                        .map(|tab| tab.id())
                })
            });
        app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
        app.tab_menu_tab = session_tab;
        assert!(app.open_discover_menu());
        let harness = match app.ws.get(session).map(SessionRecord::harness) {
            Some(name) if name.eq_ignore_ascii_case("codex") => crate::app::Harness::Codex,
            _ => crate::app::Harness::Gev,
        };
        app.select_discover_harness(harness);
        let index = app
            .discover_menu
            .as_ref()
            .unwrap()
            .visible_entries()
            .position(|entry| entry.session == Some(session))
            .expect("the session is listed");
        assert!(app.choose_discover(index, super::sessions::DiscoverAction::Inspect));
    }
    assert!(app.tab_menu.is_none() && app.session_menu.is_none());
}

fn frame_text(app: &mut App, width: u16) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..24)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn default_replaces_demo_once_and_stays_stable_across_concurrent_registrations() {
    let mut app = App::new();
    let demo = app.ws.default_id();
    assert!(app.ws.get(demo).unwrap().is_demo());
    let (_, root_a) = spawn_rooted_shell(&mut app);
    let (_, root_b) = spawn_rooted_shell(&mut app);
    write_recording(&root_a, "a", "a", "");
    until(&mut app, |app| session_by_name(app, "a").is_some());
    let a = session_by_name(&app, "a").unwrap();
    assert_eq!(
        app.ws.default_session_id(),
        Some(a),
        "the first real session replaces the demo as the default"
    );
    assert!(app.ws.get(demo).is_none(), "the demo placeholder retired");

    // Two more recordings register concurrently (both roots are scanned in the
    // same discovery pass); neither changes the established real default.
    write_recording(&root_a, "a2", "a2", "");
    write_recording(&root_b, "b", "b", "");
    until(&mut app, |app| {
        app.session_count() == 3
            && session_by_name(app, "a2").is_some()
            && session_by_name(app, "b").is_some()
    });
    assert_eq!(app.live_reader_count(), 3);
    assert_eq!(
        app.ws.default_session_id(),
        Some(a),
        "subsequent concurrent registrations keep the existing real default"
    );
    assert!(session_by_name(&app, "a2").is_some());
    assert!(session_by_name(&app, "b").is_some());
    drop(app);
    let _ = std::fs::remove_dir_all(root_a);
    let _ = std::fs::remove_dir_all(root_b);
}

#[test]
fn default_replacement_prefers_active_live_over_retained_history() {
    let mut app = App::from_session(
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap(),
    );
    let original = app.ws.default_id();
    let active_live = app
        .ws
        .insert_synthetic(live_source(1, Lifecycle::Following));
    let retained_static = app.ws.insert_synthetic(synthetic(
        crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap(),
    ));
    let retained_ended = app.ws.insert_synthetic(live_source(3, Lifecycle::Ended));
    let newest_active_live = app.ws.insert_synthetic(live_source(4, Lifecycle::Waiting));
    assert_eq!(app.ws.default_session_id(), Some(original));

    // Views referring to the removed default stay unavailable.
    let old_view = app.win.views.allocate(original);
    assert!(app.remove_session_record(original));
    assert_eq!(app.win.views.get(old_view).session, Some(original));
    assert!(app.view_record(old_view).is_none());
    assert_eq!(
        app.ws.default_session_id(),
        Some(newest_active_live),
        "the newest active live session wins deterministically"
    );

    assert!(app.remove_session_record(newest_active_live));
    assert_eq!(
        app.ws.default_session_id(),
        Some(active_live),
        "active live sessions are preferred over newer retained history"
    );

    assert!(app.remove_session_record(active_live));
    assert_eq!(
        app.ws.default_session_id(),
        Some(retained_ended),
        "without active live sessions the newest retained record is chosen"
    );
    assert!(app.ws.get(retained_static).is_some());
}

#[test]
fn removing_the_final_session_restores_demo_in_configured_mode() {
    for mode in [Mode::Live, Mode::Stress] {
        let mut app = App::new();
        let old = app.ws.default_id();
        app.mode = mode;
        assert!(app.remove_session_record(old));
        assert!(app.ws.get(old).is_none());
        assert_eq!(app.session_count(), 1);
        let restored = app.ws.default_id();
        assert_ne!(restored, old);
        let demo = app
            .ws
            .get(restored)
            .and_then(|record| record.demo())
            .unwrap();
        assert_eq!(
            demo.started,
            mode == Mode::Stress,
            "restored demo uses the configured application mode"
        );
    }
}

#[test]
fn picker_switches_recorded_playback_target_without_resetting_previous_position() {
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.open_prompt_workspace();
    let a = app.ws.default_id();
    let b = add_recorded(
        &mut app,
        "codex",
        Path::new("tests/fixtures/context-window.jsonl"),
    );
    let b_total = app
        .ws
        .get(b)
        .unwrap()
        .playback()
        .unwrap()
        .total()
        .unwrap()
        .0;
    assert!(b_total < Duration::from_secs(5));
    assert_eq!(app.ws.playback_id(), Some(a));
    assert_eq!(
        app.ws.default_session_id(),
        Some(a),
        "inserting a retained recording does not change the default"
    );

    let view = app.view().id();
    app.win.views.get_mut(view).sel = Some(7);
    let detail = app.win.layout.split(0, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("the selected activity is pinned");
    assert_eq!(pinned.session, a);

    let t = Instant::now();
    let at = |ms: u64| t + Duration::from_millis(ms);
    app.control_at(PlaybackAction::Toggle, t);
    assert_eq!(app.ws.playback_id(), Some(a));
    assert!(app.playback().unwrap().playing());
    app.advance_playback(at(500));
    let a_elapsed = app.ws.get(a).unwrap().playback().unwrap().elapsed();
    assert!(a_elapsed >= Duration::from_millis(400));
    assert_eq!(app.ws.get(a).unwrap().lifecycle_status(), "playing");

    pick(&mut app, 0, b);
    assert_eq!(app.view_session(app.pane_session_view(0).unwrap()), b);
    assert_eq!(app.ws.playback_id(), Some(b));
    assert!(std::ptr::eq(
        app.playback().unwrap(),
        app.ws.get(b).unwrap().playback().unwrap()
    ));
    assert!(!app.ws.get(a).unwrap().playback().unwrap().playing());
    assert_eq!(
        app.ws.get(a).unwrap().playback().unwrap().elapsed(),
        a_elapsed,
        "switching pauses the previous transport without resetting its position"
    );
    assert_eq!(app.ws.get(a).unwrap().lifecycle_status(), "recorded");
    assert_eq!(app.next_wakeup(), None, "both transports are parked");
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone())
    );
    assert!(
        app.detail_id(detail)
            .is_none_or(|target| target.session == a),
        "the pinned detail never resolves against another session"
    );

    // Controls now operate on the selected recorded session.
    app.control_at(PlaybackAction::Toggle, at(600));
    assert!(app.playback().unwrap().playing());
    assert_eq!(app.ws.get(b).unwrap().lifecycle_status(), "playing");
    app.advance_playback(at(1000));
    let b_elapsed = app.ws.get(b).unwrap().playback().unwrap().elapsed();
    assert!(b_elapsed >= Duration::from_millis(300));
    assert_eq!(
        app.ws.get(a).unwrap().playback().unwrap().elapsed(),
        a_elapsed,
        "only the active transport advances"
    );
    assert_eq!(app.ws.get(a).unwrap().lifecycle_status(), "recorded");
    assert!(app.next_wakeup().is_some(), "the active transport wakes");

    app.seek(Duration::from_millis(1000));
    assert_eq!(
        app.ws.get(b).unwrap().playback().unwrap().elapsed(),
        Duration::from_millis(1000)
    );
    assert_eq!(
        app.ws.get(a).unwrap().playback().unwrap().elapsed(),
        a_elapsed
    );
    let text = frame_text(&mut app, 112);
    assert!(text.contains("00:00:01:000"), "{text}");
    assert!(
        text.contains("≈00:00:02:") && !text.contains("00:11:09"),
        "timeline shows the selected recording: {text}"
    );

    // Switching back pauses the selected transport at its current position.
    pick(&mut app, 0, a);
    assert_eq!(app.ws.playback_id(), Some(a));
    assert!(!app.ws.get(b).unwrap().playback().unwrap().playing());
    assert_eq!(
        app.ws.get(b).unwrap().playback().unwrap().elapsed(),
        Duration::from_millis(1000)
    );
    assert_eq!(app.ws.get(b).unwrap().lifecycle_status(), "recorded");
    assert_eq!(
        app.ws.get(a).unwrap().playback().unwrap().elapsed(),
        a_elapsed
    );

    let t3 = at(2000);
    app.control_at(PlaybackAction::Toggle, t3);
    assert!(app.playback().unwrap().playing());
    app.advance_playback(at(2300));
    let resumed = app.ws.get(a).unwrap().playback().unwrap().elapsed();
    assert!(
        resumed >= a_elapsed + Duration::from_millis(250),
        "the resumed transport continues from its preserved position"
    );
    assert_eq!(
        app.ws.get(b).unwrap().playback().unwrap().elapsed(),
        Duration::from_millis(1000)
    );

    // Restart at EOF targets the selected recording and leaves the other intact.
    pick(&mut app, 0, b);
    app.seek(Duration::MAX);
    assert!(!app.playback().unwrap().playing());
    let a_records = app.ws.get(a).unwrap().snapshot().unwrap().records.len();
    app.control_at(PlaybackAction::Toggle, at(3000));
    assert_eq!(app.ws.playback_id(), Some(b));
    assert!(app.playback().unwrap().playing());
    assert_eq!(
        app.ws.get(a).unwrap().snapshot().unwrap().records.len(),
        a_records,
        "restarting the selected recording leaves the other snapshot intact"
    );
    assert_eq!(app.detail_view(detail).unwrap().pinned, Some(pinned));
}

#[test]
fn concurrent_live_monitoring_and_inspection_do_not_redirect_playback() {
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.open_prompt_workspace();
    let a = app.ws.default_id();
    let b = add_recorded(
        &mut app,
        "codex",
        Path::new("tests/fixtures/context-window.jsonl"),
    );
    pick(&mut app, 0, b);
    let view_b = app.view().id();
    app.win.views.get_mut(view_b).sel = Some(1);
    let detail = app.win.layout.split(0, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("a B activity is pinned");
    assert_eq!(pinned.session, b);

    let t = Instant::now();
    let at = |ms: u64| t + Duration::from_millis(ms);
    app.control_at(PlaybackAction::Toggle, t);
    assert_eq!(app.ws.playback_id(), Some(b));
    app.advance_playback(at(200));
    let target_ptr = app.playback().unwrap() as *const Playback;
    let b_elapsed = app.ws.get(b).unwrap().playback().unwrap().elapsed();

    // A second inspection view bound to another recorded session does not
    // redirect the active playback transport, and its inspection state is
    // untouched by recorded playback and live monitoring.
    app.add_session_tab(0);
    let view_a = app.win.views.ids().find(|&id| id != view_b).unwrap();
    assert!(app.bind_session_view(view_a, a));
    assert_eq!(app.view_session(view_a), a);
    {
        let view = app.win.views.get_mut(view_a);
        view.sel = Some(3);
        view.left = 2;
    }
    let view_a_before = inspection(&app, view_a);
    assert_eq!(app.ws.playback_id(), Some(b));
    assert!(std::ptr::eq(target_ptr, app.playback().unwrap()));
    assert!(app.playback().unwrap().playing());

    // Concurrent live discovery registers and monitors its own session while
    // recorded playback continues.
    let (_, root) = spawn_rooted_shell(&mut app);
    let live_path = write_recording(&root, "live", "live", "");
    until(&mut app, |app| {
        session_by_name(app, "live").is_some_and(|id| {
            app.ws.get(id).is_some_and(|record| {
                record.live().is_some_and(|live| {
                    live.state == Lifecycle::Following
                        && live.reader.is_some()
                        && record.snapshot().is_some()
                })
            })
        })
    });
    let live = session_by_name(&app, "live").unwrap();
    assert_eq!(
        app.ws.default_session_id(),
        Some(a),
        "live discovery does not change the recorded default"
    );
    assert_eq!(app.ws.playback_id(), Some(b));
    assert!(std::ptr::eq(target_ptr, app.playback().unwrap()));
    assert!(app.playback().unwrap().playing());
    assert!(app.ws.get(b).unwrap().playback().unwrap().elapsed() >= b_elapsed);

    let before_advance = app.ws.get(b).unwrap().playback().unwrap().elapsed();
    app.advance_playback(Instant::now() + Duration::from_millis(200));
    assert!(
        app.ws.get(b).unwrap().playback().unwrap().elapsed() > before_advance,
        "recorded playback advances alongside live monitoring"
    );

    append(&live_path, &turn_line("live", 1));
    until(&mut app, |app| {
        app.ws
            .get(live)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(app.ws.playback_id(), Some(b));
    assert!(std::ptr::eq(target_ptr, app.playback().unwrap()));
    assert!(app.playback().unwrap().playing());
    assert_eq!(inspection(&app, view_a), view_a_before);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone())
    );
    assert!(app
        .detail_id(detail)
        .is_none_or(|target| target.session == b));
    assert_eq!(app.live_reader_count(), 1);
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));

    // Selecting the live session through the picker binds the pane's Session
    // tab but never redirects the recorded playback transport.
    let bound_view = app.pane_session_view(0).unwrap();
    assert_eq!(app.view_session(bound_view), b);
    pick(&mut app, 0, live);
    assert_eq!(app.view_session(bound_view), live);
    assert_eq!(app.ws.playback_id(), Some(b));
    assert!(std::ptr::eq(target_ptr, app.playback().unwrap()));
    assert!(app.playback().unwrap().playing());
    assert_eq!(app.view_session(view_a), a);
    assert_eq!(inspection(&app, view_a), view_a_before);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}
