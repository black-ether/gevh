//! L4.2a: concurrent discovery, registration, monitoring and inspection policy.

use super::test_support::inspection;
use super::workspace::Lifecycle;
use super::*;
use crate::pty::PtyTab;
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

fn all_live_ready(app: &App, n: usize) -> bool {
    app.session_count() == n
        && app.live_reader_count() == n
        && app.ws.session_entries().iter().all(|entry| {
            app.ws.get(entry.id).is_some_and(|record| {
                record.live().is_some_and(|live| {
                    live.state == Lifecycle::Following
                        && live.reader.is_some()
                        && record
                            .snapshot()
                            .is_some_and(|snapshot| snapshot.session_id.is_some())
                })
            })
        })
}

#[test]
fn two_and_five_recordings_register_and_monitor_concurrently() {
    for n in [2usize, 5] {
        let mut app = App::new();
        let mut roots = Vec::new();
        for i in 0..n {
            let (_, root) = spawn_rooted_shell(&mut app);
            write_recording(&root, &format!("r{i}"), &format!("s{i}"), "");
            roots.push(root);
        }
        until(&mut app, |app| all_live_ready(app, n));
        let mut names = std::collections::BTreeSet::new();
        for entry in app.ws.session_entries() {
            let record = app.ws.get(entry.id).unwrap();
            let live = record.live().unwrap();
            assert_eq!(live.state, Lifecycle::Following);
            assert!(live.reader.is_some());
            assert!(record.snapshot().is_some());
            names.insert(
                record
                    .snapshot()
                    .unwrap()
                    .session_id
                    .clone()
                    .expect("recording identity"),
            );
        }
        assert_eq!(names.len(), n, "each recording has its own snapshot");
        assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));
        drop(app);
        for root in roots {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

#[test]
fn interleaved_updates_reach_their_own_sessions_and_views() {
    let mut app = App::new();
    let (_, root_a) = spawn_rooted_shell(&mut app);
    let (_, root_b) = spawn_rooted_shell(&mut app);
    let path_a = write_recording(&root_a, "a", "alpha", &turn_line("alpha", 1));
    let path_b = write_recording(&root_b, "b", "beta", "");
    until(&mut app, |app| all_live_ready(app, 2));
    let alpha = session_by_name(&app, "alpha").unwrap();
    let beta = session_by_name(&app, "beta").unwrap();
    assert_ne!(alpha, beta);

    let view_a = app.view().id();
    assert_eq!(app.view_session(view_a), alpha);
    // Registration of the second session created its own automatic tab.
    let auto_view = app
        .win
        .views
        .ids()
        .find(|&id| id != view_a)
        .expect("the second session has an automatic view");
    assert_eq!(app.view_session(auto_view), beta);
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(0);
    let view_b = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("a manual Session tab allocates a new view");
    assert_eq!(
        app.view_session(view_b),
        alpha,
        "a new inspection view follows the focused Session view's binding"
    );
    assert!(app.bind_session_view(view_b, beta));
    assert_eq!(app.view_session(view_a), alpha);
    assert_eq!(app.view_session(view_b), beta);
    let before_b = inspection(&app, view_b);

    append(&path_a, &turn_line("alpha", 2));
    until(&mut app, |app| {
        app.ws
            .get(alpha)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    assert_eq!(
        app.ws.get(beta).unwrap().snapshot().unwrap().turns.len(),
        0,
        "beta's snapshot never received alpha's update"
    );
    assert_eq!(app.view_session(view_a), alpha);
    assert_eq!(app.view_session(view_b), beta);
    assert_eq!(inspection(&app, view_b), before_b);

    append(&path_b, &turn_line("beta", 1));
    until(&mut app, |app| {
        app.ws
            .get(beta)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(
        app.ws.get(alpha).unwrap().snapshot().unwrap().turns.len(),
        2,
        "alpha kept its own interleaved history"
    );
    assert_eq!(app.view_session(view_a), alpha);
    assert_eq!(app.view_session(view_b), beta);
    drop(app);
    let _ = std::fs::remove_dir_all(root_a);
    let _ = std::fs::remove_dir_all(root_b);
}

#[test]
fn a_failed_discovery_root_does_not_block_other_roots() {
    let mut app = App::new();
    let (bad_shell, bad_root) = spawn_rooted_shell(&mut app);
    let (good_shell, good_root) = spawn_rooted_shell(&mut app);
    std::fs::remove_dir_all(&bad_root).unwrap();
    write_recording(&good_root, "good", "good", "");
    until(&mut app, |app| session_by_name(app, "good").is_some());
    assert_eq!(app.live_reader_count(), 1);
    assert!(
        app.ws.discovery_error_for(bad_shell).is_some(),
        "the failed root reports its own error"
    );
    assert!(
        app.ws.discovery_error_for(good_shell).is_none(),
        "the healthy root has no error"
    );
    assert!(app
        .ws
        .get(session_by_name(&app, "good").unwrap())
        .and_then(|record| record.live())
        .is_some_and(|live| live.shell == Some(good_shell)));
    drop(app);
    let _ = std::fs::remove_dir_all(good_root);
}

#[test]
fn failed_registration_keeps_the_candidate_recoverable_with_a_cooldown() {
    let mut app = App::new();
    let (shell, root) = spawn_rooted_shell(&mut app);
    let path = write_recording(&root, "recover", "recover", "");
    app.ws.fail_next_registrations(&path, 1);
    until(&mut app, |app| {
        app.ws
            .discovery_error_for(shell)
            .is_some_and(|error| error.contains("injected registration failure"))
    });
    assert_eq!(
        app.session_count(),
        1,
        "no record was inserted for the failure"
    );
    assert!(
        app.snapshot().is_none(),
        "the demo placeholder is still active"
    );
    assert!(
        !app.ws.shells[&shell].seen.contains(&path),
        "a failed candidate is not marked processed"
    );
    // The next scan cycle is throttled by the retry cooldown, not a tight loop.
    std::thread::sleep(Duration::from_millis(300));
    app.tick();
    assert!(
        app.snapshot().is_none(),
        "the candidate waits for its retry deadline"
    );
    until(&mut app, |app| session_by_name(app, "recover").is_some());
    assert!(app.ws.discovery_error_for(shell).is_none());
    assert!(app.ws.shells[&shell].seen.contains(&path));
    assert_eq!(app.live_reader_count(), 1);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn disabling_gev_monitoring_stops_discovery_and_keeps_readers_and_terminals() {
    let mut app = App::new();
    let (shell_a, root_a) = spawn_rooted_shell(&mut app);
    let path_a = write_recording(&root_a, "a", "sa", "");
    until(&mut app, |app| session_by_name(app, "sa").is_some());
    let a = session_by_name(&app, "sa").unwrap();

    app.set_gev_monitoring(false);
    assert!(!app.monitor_gev);
    assert!(!app.gev_monitoring_enabled());
    assert!(!app.appearance_preferences().contains("monitor_gev=true\n"));

    // Existing reader keeps ingesting and the terminal keeps running.
    append(&path_a, &turn_line("sa", 1));
    until(&mut app, |app| {
        app.ws
            .get(a)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert!(app.ws.shells.contains_key(&shell_a));
    assert!(!app.ws.shells.get_mut(&shell_a).unwrap().exited());
    assert_eq!(
        app.ws.get(a).unwrap().live().unwrap().state,
        Lifecycle::Following
    );

    // New recordings in existing and new shells are not automatically discovered.
    let _path_b = write_recording(&root_a, "b", "sb", "");
    let (_shell_b, root_b) = spawn_rooted_shell(&mut app);
    let _path_c = write_recording(&root_b, "c", "sc", "");
    std::thread::sleep(Duration::from_millis(400));
    for _ in 0..10 {
        app.tick();
    }
    assert!(session_by_name(&app, "sb").is_none());
    assert!(session_by_name(&app, "sc").is_none());
    assert_eq!(app.ws.live_reader_count(), 1);

    // Re-enabling discovery registers what appeared while disabled.
    app.set_gev_monitoring(true);
    assert!(app.gev_monitoring_enabled());
    until(&mut app, |app| {
        session_by_name(app, "sb").is_some() && session_by_name(app, "sc").is_some()
    });
    assert!(session_by_name(&app, "sa").is_some());
    drop(app);
    let _ = std::fs::remove_dir_all(root_a);
    let _ = std::fs::remove_dir_all(root_b);
}

#[test]
fn session_lifecycle_changes_stay_isolated() {
    let mut app = App::new();
    let (shell_a, root_a) = spawn_rooted_shell(&mut app);
    let (shell_b, root_b) = spawn_rooted_shell(&mut app);
    let (_shell_c, root_c) = spawn_rooted_shell(&mut app);
    let path_a = write_recording(&root_a, "a", "sa", "");
    let _path_b = write_recording(&root_b, "b", "sb", "");
    let path_c = write_recording(&root_c, "c", "sc", "");
    until(&mut app, |app| all_live_ready(app, 3));
    let a = session_by_name(&app, "sa").unwrap();
    let b = session_by_name(&app, "sb").unwrap();
    let c = session_by_name(&app, "sc").unwrap();

    // Completing one reader leaves the others following.
    append(&path_a, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        app.ws.get(a).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Ended && live.reader.is_none())
        })
    });
    assert_eq!(app.live_reader_count(), 2);
    for id in [b, c] {
        assert_eq!(
            app.ws.get(id).unwrap().live().unwrap().state,
            Lifecycle::Following
        );
    }

    // Disconnecting one shell leaves the other session polling.
    app.terminate_terminal(shell_b);
    until(&mut app, |app| {
        app.ws.get(b).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Disconnected && live.reader.is_none())
        })
    });
    assert!(app.ws.get(c).unwrap().live().unwrap().reader.is_some());

    // Ingesting into the surviving session still reaches its record.
    append(&path_c, &turn_line("sc", 1));
    until(&mut app, |app| {
        app.ws
            .get(c)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });

    // Removing an ended record does not interrupt the surviving session.
    assert!(app.remove_session_record(a));
    assert!(app.ws.get(a).is_none());
    assert!(app.ws.shells.contains_key(&shell_a));
    assert_eq!(
        app.ws.get(c).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    assert!(app.ws.get(c).unwrap().live().unwrap().reader.is_some());
    append(&path_c, &turn_line("sc", 2));
    until(&mut app, |app| {
        app.ws
            .get(c)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 2)
    });
    drop(app);
    let _ = std::fs::remove_dir_all(root_a);
    let _ = std::fs::remove_dir_all(root_b);
    let _ = std::fs::remove_dir_all(root_c);
}

#[test]
fn detaching_a_terminal_keeps_its_session_monitored() {
    let mut app = App::new();
    let (shell, root) = spawn_rooted_shell(&mut app);
    let path = write_recording(&root, "detach", "detached", "");
    until(&mut app, |app| session_by_name(app, "detached").is_some());
    let session = session_by_name(&app, "detached").unwrap();
    let pane = app.win.layout.focus();
    assert!(app.detach_active_terminal(pane));
    assert!(app.detached_terminals().contains(&shell));
    assert_eq!(
        app.ws.get(session).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    assert!(app
        .ws
        .get(session)
        .unwrap()
        .live()
        .unwrap()
        .reader
        .is_some());

    append(&path, &turn_line("detached", 1));
    until(&mut app, |app| {
        app.ws
            .get(session)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert!(app
        .ws
        .get(session)
        .unwrap()
        .live()
        .unwrap()
        .reader
        .is_some());
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn historical_inspection_and_playback_survive_concurrent_ingestion() {
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.open_prompt_workspace();
    let recorded = app.ws.default_session_id().unwrap();
    let recorded_native = app
        .ws
        .get(recorded)
        .unwrap()
        .snapshot()
        .unwrap()
        .session_id
        .clone();
    let playback_ptr = app.playback().unwrap() as *const Playback;
    let view = app.view().id();
    app.win.views.get_mut(view).sel = Some(7);
    let detail = app
        .win
        .layout
        .split(0, crate::bsp::Dir::Horizontal, 0.5)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("the selected activity is pinned");
    assert_eq!(pinned.session, recorded);
    app.playback_control(PlaybackAction::Toggle);
    assert!(app.playback().unwrap().playing());

    let (_, root) = spawn_rooted_shell(&mut app);
    let live_path = write_recording(&root, "live", "concurrent", "");
    until(&mut app, |app| session_by_name(app, "concurrent").is_some());
    let live = session_by_name(&app, "concurrent").unwrap();
    assert_ne!(live, recorded);
    assert_eq!(
        app.ws.default_session_id(),
        Some(recorded),
        "discovery does not change an established real-session default"
    );
    assert_eq!(
        app.ws.playback_id(),
        Some(recorded),
        "registration never redirects the playback transport"
    );
    assert!(std::ptr::eq(playback_ptr, app.playback().unwrap()));
    assert!(app.playback().unwrap().playing());
    assert_eq!(app.view_session(view), recorded);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone())
    );

    append(&live_path, &turn_line("concurrent", 1));
    until(&mut app, |app| {
        app.ws
            .get(live)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert!(std::ptr::eq(playback_ptr, app.playback().unwrap()));
    assert_eq!(app.ws.playback_id(), Some(recorded));
    assert_eq!(app.view_session(view), recorded);
    assert_eq!(app.detail_view(detail).unwrap().pinned, Some(pinned));
    assert_eq!(
        app.ws.get(recorded).unwrap().snapshot().unwrap().session_id,
        recorded_native,
        "concurrent ingestion leaves the recorded snapshot intact"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn monitoring_continues_with_zero_visible_session_views() {
    let mut app = App::new();
    let (_, root) = spawn_rooted_shell(&mut app);
    let path = write_recording(&root, "blind", "blind", "");
    until(&mut app, |app| session_by_name(app, "blind").is_some());
    let session = session_by_name(&app, "blind").unwrap();
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Wall);
    app.close_focused_tab();
    assert_eq!(app.win.views.len(), 0);
    assert_eq!(app.session_count(), 1);
    assert!(app.ws.get(session).is_some());
    assert!(app
        .ws
        .get(session)
        .unwrap()
        .live()
        .unwrap()
        .reader
        .is_some());
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));

    append(&path, &turn_line("blind", 1));
    until(&mut app, |app| {
        app.ws
            .get(session)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(app.win.views.len(), 0);
    assert!(app
        .ws
        .get(session)
        .unwrap()
        .live()
        .unwrap()
        .reader
        .is_some());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn new_views_follow_focused_binding_or_default_and_default_removal_is_deterministic() {
    let mut app = App::new();
    let (_, root_a) = spawn_rooted_shell(&mut app);
    let (_, root_b) = spawn_rooted_shell(&mut app);
    write_recording(&root_a, "a", "va", "");
    write_recording(&root_b, "b", "vb", "");
    until(&mut app, |app| all_live_ready(app, 2));
    let a = session_by_name(&app, "va").unwrap();
    let b = session_by_name(&app, "vb").unwrap();
    let default = app.ws.default_id();
    let other = if default == a { b } else { a };

    // Bind the focused pane's view to the non-default session.
    let view = app.view().id();
    assert!(app.bind_session_view(view, other));
    app.win.layout.set_focus(0);
    app.add_session_tab(0);
    let extra = app.win.views.ids().find(|&id| id != view).unwrap();
    assert_eq!(
        app.view_session(extra),
        other,
        "the focused Session view's binding wins over the default"
    );

    // Splitting a layout creates another inspection view in the new pane and
    // follows the focused Session view's binding too.
    app.win.layout.set_focus(0);
    let copied_pane = app
        .split_focused_layout(crate::bsp::Dir::Horizontal, 0.5)
        .unwrap();
    assert_eq!(
        app.view_session(app.pane_session_view(copied_pane).unwrap()),
        other
    );

    // A fresh shell-only pane has no Session view binding, so it falls back to
    // the stable default session.
    app.win.layout.set_focus(0);
    app.split_focused(crate::bsp::Dir::Vertical);
    let fresh = app.win.layout.focus();
    assert_ne!(fresh, 0);
    app.set_kind_in(fresh, pane::Kind::Wall);
    let fresh_view = app.pane_session_view(fresh).unwrap();
    assert_eq!(app.view_session(fresh_view), default);

    // Removing the default picks the highest remaining id deterministically.
    let view_on_default = app.win.views.allocate(default);
    app.sync_session(default);
    assert!(app.remove_session_record(default));
    assert!(app.ws.get(default).is_none());
    let expected = app
        .ws
        .session_entries()
        .iter()
        .map(|entry| entry.id)
        .max()
        .unwrap();
    assert_eq!(app.ws.default_session_id(), Some(expected));
    assert_eq!(
        app.view_session(view_on_default),
        default,
        "references to a removed session stay unresolved"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root_a);
    let _ = std::fs::remove_dir_all(root_b);
}

#[test]
fn explicitly_removed_recording_is_not_revived_by_discovery() {
    let mut app = App::new();
    let (shell, root) = spawn_rooted_shell(&mut app);
    let path = write_recording(&root, "gone", "gone", "");
    app.register(shell, "gev", path.clone());
    let session = app.current_session_id();
    assert!(app.ws.get(session).is_some());
    assert!(!app.ws.shells[&shell].seen.contains(&path));
    assert!(app.remove_session_record(session));
    assert!(app.ws.get(session).is_none());
    until(&mut app, |app| app.ws.shells[&shell].seen.contains(&path));
    assert_eq!(app.ws.session_entries().len(), 1);
    assert_eq!(
        app.ws
            .session_entries()
            .iter()
            .filter(|entry| {
                app.ws
                    .get(entry.id)
                    .and_then(|record| record.live())
                    .is_some()
            })
            .count(),
        0
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ordinary_discovery_keeps_unrelated_waiting_launch_record() {
    let mut app = App::new();
    let (waiting_shell, waiting_root) = spawn_rooted_shell(&mut app);
    let (waiting, placeholders) = app.ws.start_waiting(waiting_shell, "gev");
    app.adopt_placeholders(&placeholders, waiting);
    app.sync_session(waiting);
    assert_eq!(
        app.view().session,
        Some(waiting),
        "the initial view adopts the waiting launch"
    );
    let (_, root) = spawn_rooted_shell(&mut app);
    write_recording(&root, "ordinary", "ordinary", "");
    until(&mut app, |app| session_by_name(app, "ordinary").is_some());
    let ordinary = session_by_name(&app, "ordinary").unwrap();
    assert_ne!(ordinary, waiting);
    let still_waiting = app.ws.get(waiting).expect("waiting record retained");
    assert_eq!(
        still_waiting.live().unwrap().state,
        Lifecycle::Waiting,
        "ordinary discovery does not retire an unrelated waiting launch"
    );
    assert_eq!(still_waiting.live().unwrap().shell, Some(waiting_shell));
    assert_eq!(
        app.view().session,
        Some(waiting),
        "the existing binding is not stolen"
    );
    assert_eq!(
        app.ws.default_session_id(),
        Some(waiting),
        "an existing real default is not changed by discovery"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(waiting_root);
}

#[derive(Clone, Copy)]
struct ProcessSample {
    cpu: f64,
    rss: u64,
    peak_rss: u64,
}

#[cfg(windows)]
fn process_sample() -> ProcessSample {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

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
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = creation;
    let mut kernel = creation;
    let mut user = creation;
    let ok = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    assert_ne!(ok, 0);
    let ticks = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    let cpu = (ticks(kernel) + ticks(user)) as f64 / 10_000_000.0;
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
        cpu,
        rss: counters.working_set_size as u64,
        peak_rss: counters.peak_working_set_size as u64,
    }
}

#[cfg(unix)]
fn process_sample() -> ProcessSample {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let close = stat.rfind(')').unwrap();
    let fields: Vec<&str> = stat[close + 2..].split_whitespace().collect();
    let ticks: f64 = fields[11].parse::<f64>().unwrap() + fields[12].parse::<f64>().unwrap();
    let ticks_per_sec = 100.0;
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb = |name: &str| -> u64 {
        status
            .lines()
            .find(|line| line.starts_with(name))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
            * 1024
    };
    ProcessSample {
        cpu: ticks / ticks_per_sec,
        rss: kb("VmRSS:"),
        peak_rss: kb("VmHWM:"),
    }
}

#[test]
#[ignore = "manual reader scaling probe (GEVH_PROBE_READERS, GEVH_PROBE_SECONDS)"]
fn reader_scaling_probe() {
    let readers = std::env::var("GEVH_PROBE_READERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1);
    let seconds = std::env::var("GEVH_PROBE_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(5);
    let baseline = process_sample();
    let mut app = App::new();
    let (_, root) = spawn_rooted_shell(&mut app);
    for i in 0..readers {
        write_recording(&root, &format!("p{i}"), &format!("probe{i}"), "");
    }
    until(&mut app, |app| all_live_ready(app, readers));
    std::thread::sleep(Duration::from_millis(300));
    let loaded = process_sample();
    let now = process_sample();
    let start = Instant::now();
    let deadline = start + Duration::from_secs(seconds);
    let mut ticks = 0u64;
    let mut tick_time = Duration::ZERO;
    let mut max_tick = Duration::ZERO;
    let mut wakeups_ok = true;
    while Instant::now() < deadline {
        wakeups_ok &= app.next_wakeup() == Some(Duration::from_millis(50));
        let tick_start = Instant::now();
        app.tick();
        let elapsed_tick = tick_start.elapsed();
        tick_time += elapsed_tick;
        max_tick = max_tick.max(elapsed_tick);
        ticks += 1;
        let sleep_for = Duration::from_millis(50).saturating_sub(elapsed_tick);
        if !sleep_for.is_zero() {
            std::thread::sleep(sleep_for);
        }
    }
    let wall = start.elapsed();
    let after = process_sample();
    assert!(wakeups_ok);
    assert_eq!(app.live_reader_count(), readers);
    let cpu = after.cpu - now.cpu;
    eprintln!(
        "readers={} wall_s={:.3} ticks={} tick_avg_us={:.1} tick_max_us={:.1} polls_per_s={:.1} wakeup_ms=50 cpu_s={:.4} cpu_pct_one_core={:.2} rss_kb_base={} rss_kb_loaded={} rss_kb_after={} rss_delta_kb={} peak_rss_kb={}",
        readers,
        wall.as_secs_f64(),
        ticks,
        tick_time.as_micros() as f64 / ticks.max(1) as f64,
        max_tick.as_micros(),
        ticks as f64 * readers as f64 / wall.as_secs_f64().max(0.001),
        cpu,
        cpu / wall.as_secs_f64().max(0.001) * 100.0,
        baseline.rss / 1024,
        loaded.rss / 1024,
        after.rss / 1024,
        after.rss as i64 / 1024 - baseline.rss as i64 / 1024,
        after.peak_rss / 1024,
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}
