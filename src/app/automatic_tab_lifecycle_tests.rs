//! L4.3a follow-up: automatic Session tab lifecycle and window-local provenance.

use super::workspace::Lifecycle;
use super::*;
use crate::bsp::PaneId;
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

fn live_fixture(root: &Path, name: &str) -> PathBuf {
    let source = Path::new("tests/fixtures/gev/direct");
    let dir = root.join(name);
    std::fs::create_dir_all(dir.join("payloads")).unwrap();
    for entry in std::fs::read_dir(source.join("payloads")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join("payloads").join(entry.file_name())).unwrap();
    }
    let events = std::fs::read_to_string(source.join("events.jsonl")).unwrap();
    let live: String = events
        .lines()
        .filter(|line| !line.contains("\"kind\":\"session_end\""))
        .map(|line| format!("{line}\n"))
        .collect();
    let path = dir.join("events.jsonl");
    std::fs::write(&path, live).unwrap();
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
    app.win.layout.set_focus(pane);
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

fn disconnected(app: &App, session: SessionId) -> bool {
    app.ws.get(session).is_some_and(|record| {
        record
            .live()
            .is_some_and(|live| live.state == Lifecycle::Disconnected && live.reader.is_none())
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

#[test]
fn initial_demo_view_adopted_by_first_session_follows_automatic_lifecycle() {
    // Fresh workspace: the initial demo view is automatic and closes when the
    // first discovered session completes.
    let root = root_dir();
    let path = recording(&root, "first", "{\"kind\":\"session_end\"}\n");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let demo_view = app.view().id();
    assert!(app.win.views.get(demo_view).automatic);
    app.register(ShellId(0), "gev", path);
    let first = newest_id(&app);
    assert_eq!(app.view_session(demo_view), first);
    assert!(app.win.views.get(demo_view).automatic);
    assert_eq!(session_tabs(&app, pane).len(), 1);
    until(&mut app, |app| {
        ended(app, first) && !app.win.views.contains(demo_view)
    });
    assert!(session_tabs(&app, pane).is_empty());
    assert!(app.ws.get(first).is_some());
    assert_eq!(app.ws.get(first).unwrap().lifecycle_status(), "ended");
    assert!(app
        .ws
        .session_entries()
        .iter()
        .any(|entry| entry.id == first && entry.status == "ended"));

    // A restored default layout's slot-0 Session view is automatic too.
    let saved = App::new().layout_preferences();
    let root = root_dir();
    let path = recording(&root, "restored", "{\"kind\":\"session_end\"}\n");
    let mut app = App::new();
    app.restore_layout(&saved).unwrap();
    let pane = app.win.layout.focus();
    let restored_view = app.pane_session_view(pane).unwrap();
    assert!(
        app.win.views.get(restored_view).automatic,
        "the restored default Session tab is automatic"
    );
    app.register(ShellId(0), "gev", path);
    let first = newest_id(&app);
    assert_eq!(app.view_session(restored_view), first);
    until(&mut app, |app| {
        ended(app, first) && !app.win.views.contains(restored_view)
    });
    assert!(session_tabs(&app, pane).is_empty());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn automatic_tabs_close_in_every_pane_without_focus_steal() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    app.open_prompt_workspace();
    let panes: Vec<PaneId> = app
        .win
        .layout
        .panes(Rect::default())
        .into_iter()
        .map(|pane| pane.id)
        .collect();
    let focus_pane = panes[2];
    let first_pane = panes[0];
    app.win.layout.set_focus(focus_pane);
    let first_path = recording(&root, "first", "");
    let second_path = recording(&root, "second", "");
    app.set_kind_in(first_pane, pane::Kind::Wall);
    app.register(shell, "gev", first_path.clone());
    let first = newest_id(&app);
    app.register(shell, "gev", second_path.clone());
    let second = newest_id(&app);
    until(&mut app, |app| {
        app.ws.get(first).is_some_and(|record| {
            record
                .snapshot()
                .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("first"))
        }) && app.ws.get(second).is_some_and(|record| {
            record
                .snapshot()
                .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("second"))
        })
    });
    assert_eq!(session_tabs(&app, first_pane).len(), 1);
    assert_eq!(session_tabs(&app, panes[1]).len(), 1);
    assert_eq!(session_tabs(&app, focus_pane).len(), 2);
    assert_eq!(app.active_pane_kind(first_pane), pane::Kind::Wall);
    let focus_kind = app.active_pane_kind(focus_pane);
    let middle_kind = app.active_pane_kind(panes[1]);
    let focus_before = app.win.layout.focus();

    append(&first_path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        ended(app, first)
            && [first_pane, panes[1], focus_pane].iter().all(|&pane| {
                session_tabs(app, pane)
                    .iter()
                    .all(|&(_, view, _)| app.view_session(view) != first)
            })
    });
    assert_eq!(
        app.active_pane_kind(first_pane),
        pane::Kind::Detail,
        "the active automatic tab uses the existing fallback"
    );
    assert_eq!(app.active_pane_kind(panes[1]), middle_kind);
    assert_eq!(app.active_pane_kind(focus_pane), focus_kind);
    assert_eq!(app.win.layout.focus(), focus_before, "focus is not stolen");
    let remaining = session_tabs(&app, focus_pane);
    assert_eq!(remaining.len(), 1);
    assert_eq!(app.view_session(remaining[0].1), second);
    assert!(app.ws.get(second).is_some_and(|record| {
        record
            .live()
            .is_some_and(|live| live.state == Lifecycle::Following && live.reader.is_some())
    }));

    append(&second_path, &turn_line(1));
    until(&mut app, |app| {
        app.ws
            .get(second)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(session_tabs(&app, focus_pane).len(), 1);
    append(&second_path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        ended(app, second) && session_tabs(app, focus_pane).is_empty()
    });
    assert_eq!(app.win.layout.focus(), focus_before);
    assert_eq!(app.active_pane_kind(focus_pane), focus_kind);
    assert!(panes
        .iter()
        .all(|&pane| session_tabs(&app, pane).is_empty()));
    assert_eq!(app.session_count(), 2, "both records stay retained");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn disconnected_automatic_tab_closes_and_record_is_retained() {
    let root = root_dir();
    let path = recording(&root, "partial", &turn_line(1));
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let demo_view = app.view().id();
    app.register(ShellId(0), "gev", path);
    let session = newest_id(&app);
    assert_eq!(app.view_session(demo_view), session);
    until(&mut app, |app| {
        disconnected(app, session) && !app.win.views.contains(demo_view)
    });
    assert!(session_tabs(&app, pane).is_empty());
    let record = app.ws.get(session).expect("disconnected record retained");
    assert_eq!(record.lifecycle_status(), "disconnected");
    assert!(record.snapshot().is_some());
    assert_eq!(
        record.snapshot().unwrap().session_id.as_deref(),
        Some("partial")
    );
    assert!(app
        .ws
        .session_entries()
        .iter()
        .any(|entry| entry.id == session && entry.status == "disconnected"));

    // A new manual view can still inspect the retained history.
    app.add_session_tab(pane);
    let manual = app.pane_session_view(pane).unwrap();
    assert_eq!(app.view_session(manual), session);
    assert!(!app.win.views.get(manual).automatic);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn inactivity_and_partial_ingestion_do_not_close_the_automatic_tab() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let pane = app.win.layout.focus();
    let path = recording(&root, "slow", "");
    app.register(shell, "gev", path.clone());
    let session = newest_id(&app);
    until(&mut app, |app| {
        app.ws
            .get(session)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("slow"))
    });
    let tab = session_tabs(&app, pane)
        .into_iter()
        .find(|&(_, view, _)| app.view_session(view) == session)
        .expect("automatic tab is open")
        .0;
    assert_eq!(
        app.ws.get(session).unwrap().live().unwrap().state,
        Lifecycle::Following
    );

    // Inactivity: no new events, still following and tab stays.
    std::thread::sleep(Duration::from_millis(250));
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(
        app.ws.get(session).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    assert!(session_tabs(&app, pane).iter().any(|t| t.0 == tab));

    // An incomplete ingested line is temporary; the tab stays.
    let line = turn_line(1);
    let split = line.len() / 2;
    append(&path, &line[..split]);
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(20));
        app.tick();
    }
    assert_eq!(
        app.ws.get(session).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    assert!(session_tabs(&app, pane).iter().any(|t| t.0 == tab));

    append(&path, &line[split..]);
    until(&mut app, |app| {
        app.ws
            .get(session)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(
        app.ws.get(session).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    assert!(session_tabs(&app, pane).iter().any(|t| t.0 == tab));

    append(&path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        ended(app, session) && session_tabs(app, pane).is_empty()
    });
    assert!(app.ws.get(session).is_some());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn manual_and_rebound_views_survive_session_completion() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let pane = app.win.layout.focus();
    let first_path = recording(&root, "first", "");
    let second_path = recording(&root, "second", "");
    app.register(shell, "gev", first_path.clone());
    let first = newest_id(&app);
    app.register(shell, "gev", second_path.clone());
    let second = newest_id(&app);
    until(&mut app, |app| {
        app.ws
            .get(first)
            .and_then(|r| r.snapshot())
            .is_some_and(|s| s.session_id.as_deref() == Some("first"))
            && app
                .ws
                .get(second)
                .and_then(|r| r.snapshot())
                .is_some_and(|s| s.session_id.as_deref() == Some("second"))
    });
    let auto = session_tabs(&app, pane);
    assert_eq!(auto.len(), 2);
    let auto_first = auto
        .iter()
        .find(|&&(_, view, slot)| slot == 0 && app.view_session(view) == first)
        .expect("automatic first-session tab")
        .1;
    let auto_second_view = auto
        .iter()
        .find(|&&(_, view, _)| app.view_session(view) == second)
        .expect("automatic second-session view")
        .1;
    assert!(app.win.views.get(auto_first).automatic);

    // A manually created view of the first session.
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(pane);
    let manual = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("manual view");
    assert_eq!(app.view_session(manual), first);
    assert!(!app.win.views.get(manual).automatic);
    {
        let view = app.win.views.get_mut(manual);
        view.set_mode(WallMode::Context);
        view.size = Size::Large;
        view.scroll = 7;
    }

    // Deliberately rebinding the automatic second-session view makes it manual.
    assert!(app.bind_session_view(auto_second_view, first));
    assert!(!app.win.views.get(auto_second_view).automatic);
    assert_eq!(app.view_session(auto_second_view), first);

    append(&first_path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        ended(app, first) && !app.win.views.contains(auto_first)
    });
    assert!(session_tabs(&app, pane).iter().all(|t| t.1 != auto_first));
    assert_eq!(app.view_session(manual), first);
    assert_eq!(app.view_session(auto_second_view), first);
    assert_eq!(app.win.views.get(manual).scroll, 7);
    assert_eq!(app.win.views.get(manual).mode, WallMode::Context);
    assert_eq!(app.win.views.get(manual).size, Size::Large);
    assert_eq!(app.win.layout.focus(), pane);

    // The other session keeps monitoring without any new automatic tab.
    assert!(app.ws.get(second).is_some_and(|record| {
        record
            .live()
            .is_some_and(|live| live.state == Lifecycle::Following && live.reader.is_some())
    }));
    append(&second_path, &turn_line(1));
    until(&mut app, |app| {
        app.ws
            .get(second)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert_eq!(session_tabs(&app, pane).len(), 2);

    // Additional manual views of the retained/other sessions remain available.
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(pane);
    let extra = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("manual view");
    assert!(app.bind_session_view(extra, second));
    assert!(!app.win.views.get(extra).automatic);
    assert_eq!(app.view_session(extra), second);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn completed_history_picker_pin_and_session_ids_survive() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let pane = app.win.layout.focus();
    let first_path = live_fixture(&root, "first");
    app.register(shell, "gev", first_path.clone());
    let first = newest_id(&app);
    let view = session_tabs(&app, pane)[0].1;
    until(&mut app, |app| {
        app.ws
            .get(first)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
            && app.win.views.get(view).slots > 0
    });
    let projection_len = app.ws.get(first).unwrap().projection().wall_ids.len();
    assert!(projection_len > 0);
    app.win.views.get_mut(view).sel = Some(0);
    let target = app.slot_id(view, 0);
    assert_eq!(target.session, first);
    let detail_tab = app.detail_tab_id(pane).expect("default Detail tab");
    app.win.details.entry(detail_tab).or_default().pinned = Some(target.clone());

    append(&first_path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        ended(app, first) && !app.win.views.contains(view)
    });
    let record = app.ws.get(first).expect("completed record retained");
    assert_eq!(record.lifecycle_status(), "ended");
    assert_eq!(record.projection().wall_ids.len(), projection_len);
    assert_eq!(
        record.snapshot().unwrap().session_id.as_deref(),
        Some("18f087dc052a4ffc")
    );
    assert!(app
        .ws
        .session_entries()
        .iter()
        .any(|entry| entry.id == first && entry.status == "ended"));
    assert_eq!(app.detail_view(pane).unwrap().pinned, Some(target.clone()));
    assert_eq!(
        app.detail_id(pane),
        Some(target.clone()),
        "the Detail pin resolves while its record remains"
    );

    // The Discover picker binds a manual view to the retained history.
    app.add_session_tab(pane);
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    assert!(app.open_discover_menu());
    app.select_discover_harness(crate::app::Harness::Gev);
    let index = app
        .discover_menu
        .as_ref()
        .unwrap()
        .visible_entries()
        .position(|entry| entry.session == Some(first))
        .expect("retained session is in Discover");
    assert!(app.choose_discover(index, super::sessions::DiscoverAction::Inspect));
    let picked = app
        .pane_session_view(pane)
        .expect("picker created a Session view");
    assert_eq!(app.view_session(picked), first);
    assert!(!app.win.views.get(picked).automatic);
    assert_eq!(app.win.views.get(picked).slots, projection_len);
    assert_eq!(
        app.ws.get(first).unwrap().snapshot().unwrap().turns.len(),
        1
    );

    // Additional manual views of the retained session remain independent.
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(pane);
    let extra = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("manual view");
    assert_eq!(app.view_session(extra), first);
    assert!(!app.win.views.get(extra).automatic);
    app.win.views.get_mut(picked).set_mode(WallMode::Context);
    assert_eq!(app.win.views.get(extra).mode, WallMode::Execution);
    frame_text(&mut app, 100);

    // Explicit removal keeps manual views unresolved; ids are never reused.
    assert!(app.remove_session_record(first));
    assert!(app.ws.get(first).is_none());
    assert!(app.win.views.contains(picked));
    assert_eq!(app.view_session(picked), first);
    assert!(app.win.views.contains(extra));
    let third_path = recording(&root, "third", "");
    app.register(shell, "gev", third_path);
    let third = newest_id(&app);
    assert_ne!(third, first);
    let first_number: u64 = first.to_string().parse().unwrap();
    let third_number: u64 = third.to_string().parse().unwrap();
    assert!(
        third_number > first_number,
        "SessionIds are monotonic and never reused"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}
