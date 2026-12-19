//! L4.1e: session retention, picker binding/removal and discovery boundaries.
//!
//! These tests exercise the registered-session lifecycle through the public
//! application operations, using small real recording files for live readers
//! and synthetic records where only identity/lifecycle behavior matters.

use super::test_support::inspection;
use super::*;
use crate::bsp::Dir;
use crate::session::Session as Snapshot;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn newest_session(app: &App) -> SessionId {
    app.ws.session_entries().last().unwrap().id
}

fn until(app: &mut App, ready: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !ready(app) {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "condition timed out"
        );
        std::thread::sleep(Duration::from_millis(16));
        app.tick();
    }
}

fn write_recording(root: &Path, name: &str, body: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(&path, body).unwrap();
    path
}

fn copy_dir(source: &Path, target: &Path) {
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to);
        } else {
            std::fs::copy(&from, &to).unwrap();
        }
    }
}

fn fixture_recording(root: &Path, name: &str, fixture: &str) -> PathBuf {
    let dir = root.join(name);
    copy_dir(&Path::new("tests/fixtures/gev").join(fixture), &dir);
    dir.join("events.jsonl")
}

fn codex_session() -> Snapshot {
    crate::session::import("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap()
}

fn synthetic(snapshot: Snapshot) -> SessionSource {
    SessionSource::Static(StaticSession { snapshot })
}

fn detail_pane(app: &mut App) -> crate::bsp::PaneId {
    let pane = app.win.layout.split(0, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(pane, pane::Kind::Detail);
    pane
}

fn open_menus(app: &mut App) {
    let pane = app.win.layout.focus();
    let tab_id = app
        .win
        .tab_strip(pane)
        .and_then(|strip| {
            strip
                .tabs()
                .iter()
                .find(|tab| matches!(tab.kind(), TabKind::Session(_)))
                .map(|tab| tab.id())
        })
        .expect("a Session tab exists");
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.tab_menu_tab = Some(tab_id);
}

#[test]
fn sequential_recordings_remain_independently_inspectable() {
    let root = crate::pty::launch_root().unwrap();
    let first_path = fixture_recording(&root, "first", "direct");
    let second_path = fixture_recording(&root, "second", "need");
    let mut app = App::new();
    let demo_view = app.view().id();
    app.register(ShellId(0), "gev", first_path);
    let first = app.current_session_id();
    assert_eq!(
        app.view_session(demo_view),
        first,
        "the demo placeholder view binds to the first real session"
    );
    until(&mut app, |app| {
        app.ws.get(first).is_some_and(|record| {
            record.live().is_some_and(|live| {
                live.state == super::workspace::Lifecycle::Ended && live.reader.is_none()
            })
        })
    });
    assert!(
        !app.win.views.contains(demo_view),
        "the automatic demo-adopted view closes when the session ends"
    );
    assert!(app.ws.get(first).is_some(), "the record stays retained");

    app.register(ShellId(0), "gev", second_path);
    let second = newest_session(&app);
    assert_ne!(first, second);
    assert_eq!(
        app.ws.default_session_id(),
        Some(first),
        "a later registration keeps the established real default"
    );
    until(&mut app, |app| {
        app.ws.get(second).is_some_and(|record| {
            record.live().is_some_and(|live| {
                live.state == super::workspace::Lifecycle::Ended && live.reader.is_none()
            })
        })
    });
    assert_eq!(
        app.session_count(),
        2,
        "both sequential sessions are retained"
    );
    assert!(
        app.win.tab_strip(0).is_some_and(|strip| !strip
            .tabs()
            .iter()
            .any(|tab| matches!(tab.kind(), TabKind::Session(_)))),
        "both automatic Session tabs closed on completion"
    );

    let first_ids = app.ws.get(first).unwrap().projection().wall_ids.clone();
    let second_ids = app.ws.get(second).unwrap().projection().wall_ids.clone();
    assert!(!first_ids.is_empty() && !second_ids.is_empty());
    assert_ne!(
        first_ids, second_ids,
        "the fixtures have distinct histories"
    );

    // Manual views inspect each retained history independently.
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(0);
    let first_view = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("a manual Session tab allocates a new view");
    assert_eq!(app.view_session(first_view), first);
    assert_eq!(
        app.win.views.get(first_view).slots,
        first_ids.len(),
        "the first view keeps the first projection length"
    );
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(0);
    let second_view = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("a manual Session tab allocates a new view");
    assert!(app.bind_session_view(second_view, second));
    assert_eq!(app.view_session(second_view), second);
    assert_eq!(
        app.win.views.get(second_view).slots,
        second_ids.len(),
        "the second view uses the second projection length"
    );
    assert_eq!(app.slot_id(first_view, 0).session, first);
    assert_eq!(app.slot_id(second_view, 0).session, second);
    assert_eq!(
        app.ws
            .get(first)
            .unwrap()
            .snapshot()
            .unwrap()
            .session_id
            .as_deref(),
        Some("18f087dc052a4ffc")
    );
    assert_eq!(
        app.ws
            .get(second)
            .unwrap()
            .snapshot()
            .unwrap()
            .session_id
            .as_deref(),
        Some("18f087aff89d4344")
    );
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn disconnected_sessions_retain_snapshots_and_projections_across_registration() {
    let root = crate::pty::launch_root().unwrap();
    let first_path = write_recording(
        &root,
        "first",
        "{\"kind\":\"session_start\",\"session_id\":\"first\"}\n{\"kind\":\"turn_start\",\"question\":\"partial\",\"target\":{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]},\"ts\":\"2026-12-15T00:00:00.000Z\",\"turn_id\":1}\n",
    );
    let mut app = App::new();
    app.register(ShellId(0), "gev", first_path);
    let first = app.current_session_id();
    until(&mut app, |app| {
        app.ws.get(first).is_some_and(|record| {
            record.live().is_some_and(|live| {
                live.state == super::workspace::Lifecycle::Disconnected && live.reader.is_none()
            })
        })
    });
    let first_projection = app.ws.get(first).unwrap().projection().wall_ids.len();
    assert_eq!(
        app.ws
            .get(first)
            .unwrap()
            .snapshot()
            .unwrap()
            .session_id
            .as_deref(),
        Some("first")
    );
    // The automatic view closed at disconnection; a manual view keeps
    // inspecting the retained history.
    app.add_session_tab(0);
    let first_view = app.view().id();
    assert_eq!(app.view_session(first_view), first);

    let second_path = write_recording(
        &root,
        "second",
        "{\"kind\":\"session_start\",\"session_id\":\"second\"}\n{\"kind\":\"session_end\"}\n",
    );
    app.register(ShellId(0), "gev", second_path);
    let second = newest_session(&app);
    assert_ne!(first, second);
    assert_eq!(app.session_count(), 2);
    assert_eq!(app.ws.default_session_id(), Some(first));
    let retained = app
        .ws
        .get(first)
        .expect("the disconnected session is retained");
    assert_eq!(retained.lifecycle_status(), "disconnected");
    assert_eq!(
        retained.snapshot().unwrap().session_id.as_deref(),
        Some("first")
    );
    assert_eq!(retained.projection().wall_ids.len(), first_projection);
    assert_eq!(
        app.view_session(first_view),
        first,
        "the manual view still inspects the disconnected session"
    );
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn new_registration_does_not_rebind_existing_real_session_views() {
    let root = crate::pty::launch_root().unwrap();
    let first_path = write_recording(
        &root,
        "first",
        "{\"kind\":\"session_start\",\"session_id\":\"first\"}\n{\"kind\":\"session_end\"}\n",
    );
    let mut app = App::new();
    app.register(ShellId(0), "gev", first_path);
    let first = app.current_session_id();
    until(&mut app, |app| {
        app.ws
            .get(first)
            .is_some_and(|record| record.live().is_some_and(|live| live.reader.is_none()))
    });
    // The automatic demo view closed at completion; a manual view keeps
    // inspecting the retained session across the new registration.
    app.add_session_tab(0);
    let view = app.view().id();
    let before = inspection(&app, view);

    let second_path = write_recording(
        &root,
        "second",
        "{\"kind\":\"session_start\",\"session_id\":\"second\"}\n",
    );
    app.register(ShellId(0), "gev", second_path);
    let second = newest_session(&app);
    assert_ne!(first, second);
    assert_eq!(app.view_session(view), first);
    assert_eq!(inspection(&app, view), before);
    assert_eq!(app.session_count(), 2);
    assert_eq!(app.ws.default_session_id(), Some(first));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pins_survive_subsequent_registrations() {
    let root = crate::pty::launch_root().unwrap();
    let mut app = App::from_session(codex_session());
    let retained = app.current_session_id();
    let view = app.view().id();
    app.win.views.get_mut(view).sel = Some(7);
    let detail = detail_pane(&mut app);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("the selected activity is pinned");
    assert_eq!(pinned.session, retained);
    assert_eq!(app.detail_id(detail), Some(pinned.clone()));

    let path = write_recording(
        &root,
        "next",
        "{\"kind\":\"session_start\",\"session_id\":\"next\"}\n{\"kind\":\"session_end\"}\n",
    );
    app.register(ShellId(0), "gev", path);
    let second = newest_session(&app);
    assert_ne!(second, retained);
    assert_eq!(app.ws.default_session_id(), Some(retained));
    until(&mut app, |app| {
        app.ws
            .get(second)
            .is_some_and(|record| record.live().is_some_and(|live| live.reader.is_none()))
    });

    assert_eq!(app.view_session(view), retained);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone()),
        "the pin stays qualified to the retained session"
    );
    assert_eq!(app.detail_id(detail), Some(pinned));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selecting_historical_sessions_does_not_stop_live_monitoring() {
    let root = crate::pty::launch_root().unwrap();
    let first_path = write_recording(
        &root,
        "first",
        "{\"kind\":\"session_start\",\"session_id\":\"first\"}\n{\"kind\":\"session_end\"}\n",
    );
    let mut app = App::new();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    app.register(shell, "gev", first_path);
    let first = app.current_session_id();
    until(&mut app, |app| {
        app.ws
            .get(first)
            .is_some_and(|record| record.live().is_some_and(|live| live.reader.is_none()))
    });
    // The automatic view closed at completion; a manual view keeps the
    // historical session under inspection.
    app.add_session_tab(0);

    let second_path = write_recording(
        &root,
        "second",
        "{\"kind\":\"session_start\",\"session_id\":\"second\"}\n",
    );
    app.register(shell, "gev", second_path.clone());
    let second = newest_session(&app);
    assert_ne!(first, second);
    assert_eq!(app.ws.default_session_id(), Some(first));
    until(&mut app, |app| {
        app.ws.get(second).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == super::workspace::Lifecycle::Following)
        })
    });
    let view = app.view().id();
    assert_eq!(app.view_session(view), first, "the view inspects history");
    assert_eq!(app.ws.default_session_id(), Some(first));

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&second_path)
        .unwrap();
    file.write_all(
        b"{\"kind\":\"turn_start\",\"question\":\"while inspecting history\",\"target\":{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]},\"ts\":\"2026-12-15T00:00:00.000Z\",\"turn_id\":1}\n",
    )
    .unwrap();
    until(&mut app, |app| {
        app.ws
            .get(second)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(app.view_session(view), first);
    assert_eq!(
        app.ws
            .get(first)
            .unwrap()
            .snapshot()
            .unwrap()
            .session_id
            .as_deref(),
        Some("first")
    );
    assert_eq!(
        app.ws.get(second).unwrap().snapshot().unwrap().turns.len(),
        1
    );
    assert!(app.ws.get(second).unwrap().live().is_some_and(|live| {
        live.state == super::workspace::Lifecycle::Following && live.reader.is_some()
    }));
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn duplicate_registration_does_not_create_duplicate_readers_or_records() {
    let root = crate::pty::launch_root().unwrap();
    let path = write_recording(
        &root,
        "dup",
        "{\"kind\":\"session_start\",\"session_id\":\"dup\"}\n",
    );
    std::fs::create_dir_all(root.join("dup/sub")).unwrap();
    let alias = root.join("dup/sub/../events.jsonl");
    let mut app = App::new();
    app.register(ShellId(0), "gev", path.clone());
    let first = app.current_session_id();
    assert_eq!(app.session_count(), 1);
    assert_eq!(app.live_reader_count(), 1);

    // Same canonical path through another spelling: no new record or reader.
    app.register(ShellId(0), "gev", alias);
    assert_eq!(app.session_count(), 1);
    assert_eq!(app.live_reader_count(), 1);
    assert_eq!(app.current_session_id(), first);

    // A distinct path registers concurrently with its own record and reader.
    let other = write_recording(
        &root,
        "other",
        "{\"kind\":\"session_start\",\"session_id\":\"other\"}\n",
    );
    app.register(ShellId(0), "gev", other.clone());
    let other_id = newest_session(&app);
    assert_ne!(other_id, first);
    assert_eq!(app.session_count(), 2);
    assert_eq!(app.live_reader_count(), 2);
    assert_eq!(app.ws.default_session_id(), Some(first));

    // Another spelling of the second path is still a duplicate.
    app.register(ShellId(0), "gev", root.join("other/../other/events.jsonl"));
    assert_eq!(app.session_count(), 2);
    assert_eq!(app.live_reader_count(), 2);

    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"{\"kind\":\"session_end\"}\n")
        .unwrap();
    until(&mut app, |app| {
        app.ws
            .get(first)
            .is_some_and(|record| record.live().is_some_and(|live| live.reader.is_none()))
    });
    assert_eq!(app.live_reader_count(), 0);
    // Same path after the first reader ended is still the same session record.
    app.register(ShellId(0), "gev", path);
    assert_eq!(app.session_count(), 2);
    assert_eq!(app.live_reader_count(), 0);
    assert_eq!(app.ws.default_session_id(), Some(first));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn concurrent_registrations_create_independent_live_readers() {
    let root = crate::pty::launch_root().unwrap();
    let first = write_recording(
        &root,
        "one",
        "{\"kind\":\"session_start\",\"session_id\":\"one\"}\n",
    );
    let second = write_recording(
        &root,
        "two",
        "{\"kind\":\"session_start\",\"session_id\":\"two\"}\n",
    );
    let mut app = App::new();
    app.register(ShellId(0), "gev", first);
    let first_id = app.current_session_id();
    app.register(ShellId(1), "gev", second);
    let second_id = newest_session(&app);
    assert_ne!(first_id, second_id);
    assert_eq!(app.ws.default_session_id(), Some(first_id));
    assert_eq!(app.session_count(), 2, "the demo placeholder was retired");
    assert_eq!(app.live_reader_count(), 2);
    for id in [first_id, second_id] {
        let live = app.ws.get(id).and_then(|record| record.live()).unwrap();
        assert_eq!(live.state, super::workspace::Lifecycle::Following);
        assert!(live.reader.is_some());
        assert!(live.installed.is_some(), "each record owns its snapshot");
    }
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn removing_a_session_invalidates_references_without_cross_session_fallback() {
    let mut app = App::from_session(codex_session());
    let retained = app.current_session_id();
    let second = app.ws.insert_synthetic(synthetic(codex_session()));
    app.sync_session(second);
    let view = app.view().id();
    assert!(app.bind_session_view(view, second));
    let detail = detail_pane(&mut app);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("second session activity pinned");
    assert_eq!(pinned.session, second);

    assert!(app.remove_session_record(second));
    assert!(app.ws.get(second).is_none());
    assert!(app.ws.get(retained).is_some());
    assert_eq!(app.view_session(view), second, "the view is not rebound");
    assert!(app.view_record(view).is_none());
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone()),
        "the pin still names the removed session"
    );
    assert_eq!(
        app.detail_id(detail),
        None,
        "it never resolves to another session"
    );
    assert_eq!(app.slot_in_wall(&pinned, WallMode::Execution), None);
    app.prepare_detail(detail);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned),
        "preparing the detail keeps the removed pin for its unavailable state"
    );

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let rendered = terminal.backend().to_string();
    assert!(
        rendered.contains("Session unavailable"),
        "removed pinned content renders unavailable: {rendered}"
    );
}

#[test]
fn removing_a_live_session_record_keeps_its_terminal() {
    let root = crate::pty::launch_root().unwrap();
    let path = write_recording(
        &root,
        "live",
        "{\"kind\":\"session_start\",\"session_id\":\"live\"}\n",
    );
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell =
        app.insert_missing_shell(pane, PathBuf::from("missing-shell"), "unavailable".into());
    app.register(shell, "gev", path);
    let session = app.current_session_id();
    assert!(app.ws.get(session).is_some());
    assert!(app.remove_session_record(session));
    assert!(app.ws.get(session).is_none());
    assert!(
        app.ws.missing_shells.contains_key(&shell),
        "removing a session record does not remove its associated terminal"
    );
    assert_eq!(app.ws.shells.len(), 0);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn session_picker_lists_identity_harness_status_and_binds_and_removes() {
    let root = crate::pty::launch_root().unwrap();
    let first_path = write_recording(
        &root,
        "first",
        "{\"kind\":\"session_start\",\"session_id\":\"first\"}\n{\"kind\":\"turn_start\",\"question\":\"q1\",\"target\":{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]},\"ts\":\"2026-12-15T00:00:01.000Z\",\"turn_id\":1}\n{\"kind\":\"session_end\"}\n",
    );
    let second_path = write_recording(
        &root,
        "second",
        "{\"kind\":\"session_start\",\"session_id\":\"second\"}\n",
    );
    let mut app = App::new();
    app.register(ShellId(0), "gev", first_path);
    let first = app.current_session_id();
    until(&mut app, |app| {
        app.ws
            .get(first)
            .is_some_and(|record| record.live().is_some_and(|live| live.reader.is_none()))
    });
    app.register(ShellId(0), "gev", second_path);
    let second = newest_session(&app);
    until(&mut app, |app| {
        app.ws.get(second).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == super::workspace::Lifecycle::Following)
        })
    });
    let view = app.view().id();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 24)).unwrap();
    open_menus(&mut app);
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let menu = terminal.backend().to_string();
    assert!(menu.contains("s Sessions (1)"), "{menu}");
    assert!(menu.contains("h Discover"), "{menu}");
    assert!(!menu.contains("h History"));

    // Active sessions only in `s Sessions`.
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE), 10);
    assert!(app.session_menu.is_some());
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let list = terminal.backend().to_string();
    assert!(list.contains(&format!("#{second} gev")), "{list}");
    assert!(list.contains("following"), "{list}");
    assert!(!list.contains(&format!("#{first} gev")), "{list}");
    assert!(!list.contains("ended"), "{list}");
    // Select the active second session and bind this Session tab to it.
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
    assert_eq!(app.view_session(view), second);
    assert!(app.tab_menu.is_none() && app.session_menu.is_none());

    // Discover lists retained workspace sessions for the selected harness.
    open_menus(&mut app);
    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), 10);
    assert!(app.discover_menu.is_some());
    app.select_discover_harness(crate::app::Harness::Gev);
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let discover = terminal.backend().to_string();
    assert!(discover.contains("Discover"), "{discover}");
    assert!(discover.contains("Codex"), "{discover}");
    assert!(discover.contains("gev"), "{discover}");
    assert!(discover.contains("first"), "{discover}");
    assert!(discover.contains("Inspect"), "{discover}");
    assert!(discover.contains("Follow"), "{discover}");

    // Explicitly remove the first retained session from Discover.
    let index = app
        .discover_menu
        .as_ref()
        .unwrap()
        .visible_entries()
        .position(|entry| entry.session == Some(first))
        .expect("the retained session is listed");
    app.choose_discover(index, super::sessions::DiscoverAction::Remove);
    assert!(app.ws.get(first).is_none());
    assert!(app.ws.get(second).is_some());
    assert_eq!(app.view_session(view), second);
    assert_eq!(app.ws.default_session_id(), Some(second));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn binding_one_view_resets_only_that_view() {
    let mut app = App::from_session(codex_session());
    let first = app.current_session_id();
    let second = app.ws.insert_synthetic(synthetic(
        crate::session::import("gev", Path::new("tests/fixtures/gev/need/events.jsonl")).unwrap(),
    ));
    app.sync_session(second);
    app.add_session_tab(0);
    let views: Vec<_> = app.win.views.ids().collect();
    assert_eq!(views.len(), 2);
    let target = views[1];
    let untouched = views[0];
    let untouched_before = inspection(&app, untouched);
    {
        let view = app.win.views.get_mut(target);
        view.set_mode(WallMode::Context);
        view.size = Size::Large;
        view.sel = Some(1);
        view.scroll = 4;
        view.left = 3;
        view.context_panned = true;
        view.reveal_mapped = true;
        let execution = view.state_mut(WallMode::Execution);
        execution.size = Size::Micro;
        execution.sel = Some(2);
        execution.scroll = 9;
        execution.follow = false;
        execution.wall_anchor = Some((
            DetailTarget::new(first, DetailId::Imported("old".into())),
            2,
        ));
    }
    assert!(app.bind_session_view(target, second));
    let view = app.win.views.get(target);
    assert_eq!(view.session, Some(second));
    assert_eq!(
        view.mode,
        WallMode::Context,
        "binding keeps the view's display mode"
    );
    assert_eq!(
        view.size,
        Size::Large,
        "binding keeps the view's brick size"
    );
    assert_eq!(view.left, 0);
    assert!(!view.context_panned);
    assert!(view.wall_anchor.is_none());
    assert!(!view.reveal_mapped);
    let execution = view.state(WallMode::Execution);
    assert_eq!(
        execution.size,
        Size::Micro,
        "binding keeps the other mode's brick size"
    );
    assert!(execution.sel.is_none());
    assert_eq!(execution.scroll, 0);
    assert!(execution.wall_anchor.is_none());
    assert!(!execution.reveal_mapped);
    let expected = if view.mode.is_context() {
        app.ws.get(second).unwrap().projection().context.count
    } else {
        app.ws.get(second).unwrap().projection().wall_ids.len()
    };
    assert_eq!(view.slots, expected);
    assert_eq!(inspection(&app, untouched), untouched_before);
    assert_eq!(app.view_session(untouched), first);
}
