//! L4.3a follow-up: active/history session lists, empty final automatic tab
//! presentation and manual historical inspection.

use super::workspace::{Lifecycle, LiveBinding, RecordedSession, StaticSession};
use super::*;
use crate::bsp::{Dir, PaneId};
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

fn root_dir() -> crate::temp::TestDir {
    crate::pty::launch_root().unwrap()
}

fn recording(root: &Path, name: &str, extra: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        format!("{{\"kind\":\"session_start\",\"session_id\":\"{name}\"}}\n{extra}"),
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

fn turn_line(turn: u64) -> String {
    format!(
        "{{\"kind\":\"turn_start\",\"question\":\"q{turn}\",\"target\":{{\"breadcrumb\":\"\",\"kind\":\"document\",\"ranges\":[]}},\"ts\":\"2026-12-15T00:00:0{turn}.000Z\",\"turn_id\":{turn}}}\n"
    )
}

fn rooted_shell(app: &mut App) -> (ShellId, PathBuf) {
    let pane = app.win.layout.focus();
    let mut cmd = CommandBuilder::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
    cmd.env_remove("GEV_AI_LOG_DIR");
    cmd.env("GEV_CONFIG_DIR", crate::pty::launch_root().unwrap());
    let root = crate::pty::pane_environment(&mut cmd).unwrap().unwrap();
    let mut tab = PtyTab::spawn_command(80, 24, Path::new("shell"), cmd).unwrap();
    tab.recording_root = Some(root.clone());
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    (id, root)
}

fn session_tabs(app: &App, pane: PaneId) -> Vec<(TabId, SessionViewId, usize)> {
    app.win
        .tab_strip(pane)
        .into_iter()
        .flat_map(|strip| strip.tabs().iter())
        .filter_map(|tab| match tab.kind() {
            TabKind::Session(view) => Some((tab.id(), view, tab.session_slot())),
            _ => None,
        })
        .collect()
}

fn newest_id(app: &App) -> SessionId {
    app.ws.session_entries().last().unwrap().id
}

fn ended(app: &App, session: SessionId) -> bool {
    app.ws.get(session).is_some_and(|record| {
        record
            .live()
            .is_some_and(|live| live.state == Lifecycle::Ended && live.reader.is_none())
    })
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
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn menu_frame(app: &mut App, width: u16) -> String {
    let pane = app.win.layout.focus();
    if !app.win.tab_strip(pane).is_some_and(|strip| {
        strip
            .tabs()
            .iter()
            .any(|tab| matches!(tab.kind(), TabKind::Session(_)))
    }) {
        app.add_session_tab(pane);
    }
    let tab_id = app
        .win
        .tab_strip(pane)
        .and_then(|strip| {
            strip
                .tabs()
                .iter()
                .rfind(|tab| matches!(tab.kind(), TabKind::Session(_)))
                .map(|tab| tab.id())
        })
        .expect("a Session tab exists");
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.tab_menu_tab = Some(tab_id);
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    terminal.backend().to_string()
}

fn live_source(shell: u64, state: Lifecycle) -> SessionSource {
    live_source_with(shell, state, Snapshot::default())
}

fn live_source_with(shell: u64, state: Lifecycle, snapshot: Snapshot) -> SessionSource {
    let mut binding = LiveBinding::waiting(ShellId(shell), "gev");
    binding.state = state;
    binding.installed = Some(snapshot);
    SessionSource::Live(binding)
}

fn ids(entries: &[super::workspace::SessionEntry]) -> Vec<SessionId> {
    entries.iter().map(|entry| entry.id).collect()
}

fn sole_session_pane(app: &mut App) -> PaneId {
    let pane = app.win.layout.focus();
    for kind in [
        pane::Kind::Answer,
        pane::Kind::System,
        pane::Kind::Changes,
        pane::Kind::Detail,
    ] {
        app.set_kind_in(pane, kind);
        app.close_focused_tab();
    }
    assert_eq!(session_tabs(app, pane).len(), 1);
    pane
}

#[test]
fn active_and_history_lists_separate_sessions_and_imported_recordings() {
    let mut app = App::new();
    let demo = app.ws.default_id();
    let waiting = app.ws.insert_synthetic(live_source(1, Lifecycle::Waiting));
    let following = app
        .ws
        .insert_synthetic(live_source(2, Lifecycle::Following));
    let draining = app.ws.insert_synthetic(live_source(3, Lifecycle::Draining));
    let ended = app.ws.insert_synthetic(live_source_with(
        4,
        Lifecycle::Ended,
        crate::session::import("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap(),
    ));
    let disconnected = app
        .ws
        .insert_synthetic(live_source(5, Lifecycle::Disconnected));
    let static_id = app
        .ws
        .insert_synthetic(SessionSource::Static(StaticSession {
            snapshot: crate::session::import(
                "gev",
                Path::new("tests/fixtures/gev/need/events.jsonl"),
            )
            .unwrap(),
        }));
    let (playback, snapshot) =
        Playback::load("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let recorded = app
        .ws
        .insert_synthetic(SessionSource::Recorded(RecordedSession {
            playback,
            installed: Some(snapshot),
        }));

    assert_eq!(
        ids(&app.active_session_entries()),
        [waiting, following, draining],
        "active sessions are waiting/following/draining live records"
    );
    assert_eq!(
        ids(&app.history_session_entries()),
        [ended, disconnected, static_id, recorded],
        "history includes completed, disconnected and imported/recorded sessions"
    );
    assert!(app
        .ws
        .session_entries()
        .iter()
        .any(|entry| entry.id == demo && entry.harness == "demo"));
    assert!(app.active_session_entries().iter().all(|e| e.id != demo));
    assert!(app.history_session_entries().iter().all(|e| e.id != demo));

    let tab_menu = menu_frame(&mut app, 110);
    assert!(tab_menu.contains("s Sessions (3)"), "{tab_menu}");
    assert!(tab_menu.contains("h Discover"), "{tab_menu}");
    assert!(!tab_menu.contains("h History"));

    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE), 10);
    assert!(app.session_menu.is_some());
    assert_eq!(
        ids(&app.session_menu_entries()),
        [waiting, following, draining]
    );
    let active_frame = {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        terminal.backend().to_string()
    };
    assert!(
        active_frame.contains(&format!("#{following} gev")),
        "{active_frame}"
    );
    assert!(active_frame.contains("following"), "{active_frame}");
    assert!(active_frame.contains("draining"), "{active_frame}");
    assert!(
        !active_frame.contains(&format!("#{ended} gev")),
        "{active_frame}"
    );
    assert!(
        !active_frame.contains(&format!("#{static_id} gev")),
        "{active_frame}"
    );

    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 10);
    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), 10);
    assert!(app.discover_menu.is_some());
    app.select_discover_harness(crate::app::Harness::Gev);
    let gev_ids: Vec<SessionId> = app
        .discover_menu
        .as_ref()
        .unwrap()
        .visible_entries()
        .filter_map(|entry| entry.session)
        .collect();
    assert!(gev_ids.contains(&ended), "{gev_ids:?}");
    assert!(gev_ids.contains(&disconnected), "{gev_ids:?}");
    assert!(gev_ids.contains(&static_id), "{gev_ids:?}");
    assert!(!gev_ids.contains(&following), "{gev_ids:?}");
    assert!(!gev_ids.contains(&recorded), "{gev_ids:?}");
    let gev_frame = {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        terminal.backend().to_string()
    };
    assert!(gev_frame.contains("Discover"), "{gev_frame}");
    assert!(gev_frame.contains("Codex"), "{gev_frame}");
    assert!(gev_frame.contains("gev"), "{gev_frame}");
    assert!(gev_frame.contains("Inspect"), "{gev_frame}");
    assert!(gev_frame.contains("Follow"), "{gev_frame}");
    assert!(
        !gev_frame.contains(&format!("#{following} gev")),
        "{gev_frame}"
    );

    app.select_discover_harness(crate::app::Harness::Codex);
    let codex_ids: Vec<SessionId> = app
        .discover_menu
        .as_ref()
        .unwrap()
        .visible_entries()
        .filter_map(|entry| entry.session)
        .collect();
    assert!(codex_ids.contains(&recorded), "{codex_ids:?}");
    assert!(!codex_ids.contains(&ended), "{codex_ids:?}");
}

#[test]
fn final_automatic_tab_closes_to_empty_pane_and_next_discovered_session_opens_there() {
    let mut app = App::new();
    let pane = sole_session_pane(&mut app);
    let shell_pane = app.win.layout.split(pane, Dir::Horizontal, 0.5).unwrap();
    app.win.tabs.insert(shell_pane, TabStrip::new());
    app.win.layout.set_focus(shell_pane);
    let (shell, root) = rooted_shell(&mut app);
    app.win.layout.set_focus(pane);

    let first_path = recording(&root, "first", "");
    app.register(shell, "gev", first_path.clone());
    let first = newest_id(&app);
    until(&mut app, |app| {
        app.ws
            .get(first)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("first"))
    });
    let (tab, view, _) = session_tabs(&app, pane)[0];
    assert_eq!(app.view_session_binding(view), Some(first));
    assert!(app.win.views.get(view).automatic);

    append(&first_path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| session_tabs(app, pane).is_empty());
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(!app.win.views.contains(view));
    assert_eq!(app.session_count(), 1, "no synthetic record is created");
    assert!(app.ws.get(first).is_some());
    assert_eq!(app.ws.get(first).unwrap().lifecycle_status(), "ended");
    assert!(app.active_session_entries().is_empty());
    assert!(
        app.history_session_entries().is_empty(),
        "the empty completed recording is not historical"
    );
    let empty = frame_text(&mut app, 100);
    assert!(empty.contains("No active sessions"), "{empty}");
    assert!(!empty.contains("Session unavailable"), "{empty}");
    assert!(
        !empty.contains(&app.ws.get(first).unwrap().tab_label()),
        "{empty}"
    );
    assert_eq!(app.win.layout.focus(), pane);

    // The next discovered live session opens its automatic tab in the empty pane.
    let second_path = recording(&root, "second", "");
    until(&mut app, |app| {
        app.active_session_entries().iter().any(|entry| {
            app.ws
                .get(entry.id)
                .and_then(|record| record.snapshot())
                .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("second"))
        })
    });
    let second = app
        .active_session_entries()
        .iter()
        .find(|entry| entry.id != first)
        .unwrap()
        .id;
    let second_tabs = session_tabs(&app, pane);
    assert_eq!(
        second_tabs.len(),
        1,
        "one automatic tab opens in the empty pane"
    );
    let (new_tab, new_view, _) = second_tabs[0];
    assert_eq!(app.view_session_binding(new_view), Some(second));
    assert!(app.win.views.get(new_view).automatic);
    assert_ne!(new_tab, tab, "a fresh tab identity is allocated");
    assert_eq!(
        app.win.layout.focus(),
        pane,
        "discovery does not steal focus"
    );
    assert_eq!(ids(&app.active_session_entries()), [second]);
    assert!(
        app.history_session_entries().is_empty(),
        "the empty completed first recording stays out of history"
    );
    assert_eq!(app.session_count(), 2);
    let active = frame_text(&mut app, 100);
    assert!(!active.contains("No active sessions"), "{active}");
    assert!(
        active.contains(&app.ws.get(second).unwrap().tab_label()),
        "{active}"
    );

    append(&second_path, &turn_line(1));
    until(&mut app, |app| {
        app.ws
            .get(second)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(session_tabs(&app, pane), vec![(new_tab, new_view, 0)]);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn manual_historical_inspection_survives_empty_presentation_and_new_sessions() {
    let root = root_dir();
    let first_path = recording(
        &root,
        "first",
        &format!("{}{{\"kind\":\"session_end\"}}\n", turn_line(1)),
    );
    let mut app = App::new();
    let pane = sole_session_pane(&mut app);
    app.register(ShellId(0), "gev", first_path);
    let first = newest_id(&app);
    until(&mut app, |app| session_tabs(app, pane).is_empty());
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(frame_text(&mut app, 100).contains("No active sessions"));

    // Bind the empty pane to the completed historical record through Discover;
    // it becomes a manual historical view.
    assert_eq!(ids(&app.history_session_entries()), [first]);
    app.set_kind_in(pane, pane::Kind::Wall);
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    assert!(app.open_discover_menu());
    app.select_discover_harness(crate::app::Harness::Gev);
    let index = app
        .discover_menu
        .as_ref()
        .unwrap()
        .visible_entries()
        .position(|entry| entry.session == Some(first))
        .expect("retained session is listed");
    assert!(app.choose_discover(index, super::sessions::DiscoverAction::Inspect));
    let (_, view, _) = session_tabs(&app, pane)[0];
    assert_eq!(app.view_session(view), first);
    assert!(!app.win.views.get(view).automatic);
    assert_eq!(app.win.views.get(view).session, Some(first));
    assert_eq!(
        app.ws.get(first).unwrap().snapshot().unwrap().turns.len(),
        1
    );
    {
        let historical = app.win.views.get_mut(view);
        historical.set_mode(WallMode::Context);
        historical.size = Size::Large;
        historical.scroll = 3;
    }
    let historical_frame = frame_text(&mut app, 100);
    assert!(!historical_frame.contains("No active sessions"));
    assert!(historical_frame.contains(&app.ws.get(first).unwrap().tab_label()));

    // A later session creates its own automatic tab and leaves the manual
    // historical view and its presentation untouched.
    let second_path = recording(&root, "second", "");
    app.register(ShellId(1), "gev", second_path);
    let second = app
        .active_session_entries()
        .iter()
        .find(|entry| entry.id != first)
        .unwrap()
        .id;
    assert_eq!(session_tabs(&app, pane).len(), 2);
    assert_eq!(app.view_session(view), first);
    assert!(!app.win.views.get(view).automatic);
    assert_eq!(app.win.views.get(view).mode, WallMode::Context);
    assert_eq!(app.win.views.get(view).size, Size::Large);
    assert_eq!(app.win.views.get(view).scroll, 3);
    let automatic = session_tabs(&app, pane)
        .into_iter()
        .find(|&(_, candidate, _)| candidate != view)
        .unwrap()
        .1;
    assert_eq!(app.view_session_binding(automatic), Some(second));
    assert!(app.win.views.get(automatic).automatic);

    // Explicit removal keeps manual views bound to the removed identity; the
    // active manual view remains the pane's Session view.
    assert!(app.remove_session_record(first));
    assert_eq!(app.win.views.get(view).session, Some(first));
    assert!(app.ws.get(first).is_none());
    assert_eq!(app.pane_session_view(pane), Some(view));
    assert_eq!(app.view_session_binding(automatic), Some(second));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

fn event_line(json: &str) -> String {
    format!("{json}\n")
}

fn request_start_line(turn: u64, request: u64) -> String {
    event_line(&format!(
        "{{\"kind\":\"request_start\",\"turn_id\":{turn},\"request_id\":{request},\"provider\":\"fixture\",\"model\":\"m\",\"base_url\":\"http://127.0.0.1\"}}"
    ))
}

fn request_end_line(turn: u64, request: u64, outcome: &str) -> String {
    event_line(&format!(
        "{{\"kind\":\"request_end\",\"turn_id\":{turn},\"request_id\":{request},\"outcome\":\"{outcome}\",\"status\":200}}"
    ))
}

fn turn_end_line(turn: u64, outcome: &str) -> String {
    event_line(&format!(
        "{{\"kind\":\"turn_end\",\"turn_id\":{turn},\"outcome\":\"{outcome}\"}}"
    ))
}

#[test]
fn opening_and_exiting_without_a_question_is_not_history() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let dir = root.join("empty");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        concat!(
            "{\"kind\":\"session_start\",\"session_id\":\"empty\",\"title\":\"Untitled\",\"file\":{\"path\":\"x\"}}\n",
            "{\"kind\":\"conversation_title\",\"title\":\"Empty draft\"}\n",
            "{\"kind\":\"token_usage_record\",\"usage\":{\"total_tokens\":42}}\n",
            "{\"kind\":\"session_end\",\"turns\":0,\"requests\":0,\"need_rounds\":0,\"usage\":{\"total_tokens\":42},\"log_errors\":0}\n",
        ),
    )
    .unwrap();
    app.register(shell, "gev", path.clone());
    let empty = newest_id(&app);
    until(&mut app, |app| ended(app, empty));
    assert!(path.exists(), "the recording file is retained on disk");
    assert!(
        app.ws.get(empty).is_some(),
        "the runtime record keeps its identity and snapshot"
    );
    let snapshot = app.ws.get(empty).unwrap().snapshot().unwrap();
    assert!(snapshot.turns.is_empty());
    assert!(snapshot.activities.is_empty());
    assert!(app.active_session_entries().is_empty());
    assert!(
        app.history_session_entries().is_empty(),
        "a definitively empty completed runtime session is not history"
    );
    let menu = menu_frame(&mut app, 110);
    assert!(menu.contains("s Sessions (0)"), "{menu}");
    assert!(menu.contains("h Discover"), "{menu}");

    // Manual views and references to the retained runtime record still resolve.
    let manual = app.win.views.allocate(empty);
    assert!(app.bind_session_view(manual, empty));
    assert_eq!(app.view_session(manual), empty);
    assert_eq!(app.view_session_binding(manual), Some(empty));
    assert_eq!(
        app.view_record(manual)
            .and_then(|record| record.snapshot())
            .and_then(|snapshot| snapshot.session_id.as_deref()),
        Some("empty")
    );

    let next_path = recording(
        &root,
        "next",
        &format!("{}{{\"kind\":\"session_end\"}}\n", turn_line(1)),
    );
    app.register(shell, "gev", next_path);
    let next = newest_id(&app);
    assert!(
        next > empty,
        "SessionIds remain monotonic and are never reused"
    );
    assert!(app.ws.get(empty).is_some());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn successful_turns_are_listed_in_history() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let path = recording(
        &root,
        "success",
        &format!(
            "{}{}{}{}{}",
            turn_line(1),
            request_start_line(1, 1),
            request_end_line(1, 1, "completed"),
            turn_end_line(1, "answered"),
            "{\"kind\":\"session_end\",\"turns\":1,\"requests\":1}\n",
        ),
    );
    app.register(shell, "gev", path);
    let session = newest_id(&app);
    until(&mut app, |app| ended(app, session));
    assert_eq!(ids(&app.history_session_entries()), [session]);
    assert!(menu_frame(&mut app, 110).contains("h Discover"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn failed_and_cancelled_requests_remain_in_history() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let failed_path = recording(
        &root,
        "failed",
        &format!(
            "{}{}{}{}{}",
            turn_line(1),
            request_start_line(1, 1),
            request_end_line(1, 1, "error"),
            turn_end_line(1, "error"),
            "{\"kind\":\"session_end\",\"turns\":1,\"requests\":1}\n",
        ),
    );
    app.register(shell, "gev", failed_path);
    let failed = newest_id(&app);
    until(&mut app, |app| ended(app, failed));

    let cancelled_path = recording(
        &root,
        "cancelled",
        &format!(
            "{}{}{}{}{}",
            turn_line(2),
            request_start_line(2, 2),
            request_end_line(2, 2, "cancelled"),
            turn_end_line(2, "cancelled"),
            "{\"kind\":\"session_end\",\"turns\":1,\"requests\":1}\n",
        ),
    );
    app.register(shell, "gev", cancelled_path);
    let cancelled = newest_id(&app);
    until(&mut app, |app| ended(app, cancelled));

    assert_eq!(ids(&app.history_session_entries()), [failed, cancelled]);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn previous_activity_before_conversation_reset_remains_in_history() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let path = recording(
        &root,
        "reset",
        &format!(
            "{}{}{}{}{}{}{}{}{}{}",
            turn_line(1),
            request_start_line(1, 1),
            request_end_line(1, 1, "completed"),
            turn_end_line(1, "answered"),
            turn_line(2),
            request_start_line(2, 2),
            turn_end_line(2, "cancelled"),
            request_end_line(2, 2, "cancelled"),
            "{\"kind\":\"turn_amend\",\"turn_id\":2,\"reason\":\"late_request_end\"}\n",
            "{\"kind\":\"session_end\",\"turns\":2,\"requests\":2}\n",
        ),
    );
    app.register(shell, "gev", path);
    let session = newest_id(&app);
    until(&mut app, |app| ended(app, session));
    let snapshot = app.ws.get(session).unwrap().snapshot().unwrap();
    assert_eq!(snapshot.turns.len(), 2);
    assert_eq!(snapshot.activities.len(), 2);
    assert_eq!(ids(&app.history_session_entries()), [session]);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn incomplete_empty_recording_remains_in_history() {
    let root = root_dir();
    let path = recording(&root, "partial", "");
    let mut app = App::new();
    app.register(ShellId(0), "gev", path);
    let session = newest_id(&app);
    until(&mut app, |app| {
        app.ws.get(session).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Disconnected && live.reader.is_none())
        })
    });
    assert_eq!(ids(&app.history_session_entries()), [session]);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}
