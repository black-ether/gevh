//! L4.3a: automatic Session tabs for newly registered live sessions and compact
//! Session tab labels.

use super::workspace::{Lifecycle, LiveBinding, RegisterOutcome};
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
fn first_registration_adopts_demo_view_without_adding_a_tab() {
    let root = root_dir();
    let path = recording(&root, "first", "");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let demo_view = app.view().id();
    let tabs_before: Vec<TabId> = session_tabs(&app, pane)
        .iter()
        .map(|&(id, _, _)| id)
        .collect();
    assert_eq!(tabs_before.len(), 1);
    let strip_before: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.id())
        .collect();
    let views_before = app.win.views.len();

    app.register(ShellId(0), "gev", path);
    let first = newest_id(&app);

    assert_eq!(app.view_session(demo_view), first);
    assert_eq!(
        app.win.views.len(),
        views_before,
        "the demo placeholder view is reused"
    );
    assert_eq!(
        session_tabs(&app, pane)
            .iter()
            .map(|&(id, _, _)| id)
            .collect::<Vec<_>>(),
        tabs_before,
        "no duplicate Session tab is created"
    );
    assert_eq!(
        app.win
            .tab_strip(pane)
            .unwrap()
            .tabs()
            .iter()
            .map(|tab| tab.id())
            .collect::<Vec<_>>(),
        strip_before,
        "the pane's tabs are unchanged"
    );
    assert!(app.extra_session_tabs(pane).is_empty());
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
    assert_eq!(app.win.layout.focus(), pane);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn concurrent_registrations_create_distinct_tabs_without_copies_in_other_panes() {
    let root = root_dir();
    let first = recording(&root, "one", "");
    let second = recording(&root, "two", "");
    let third = recording(&root, "three", "");
    let mut app = App::new();
    app.open_prompt_workspace();
    let focus = app.win.layout.focus();
    app.register(ShellId(0), "gev", first);
    let first_id = newest_id(&app);
    app.register(ShellId(1), "gev", second);
    let second_id = newest_id(&app);
    app.register(ShellId(2), "gev", third);
    let third_id = newest_id(&app);
    assert!(first_id != second_id && second_id != third_id && first_id != third_id);

    let tabs = session_tabs(&app, focus);
    assert_eq!(
        tabs.iter().map(|t| t.2).collect::<Vec<_>>(),
        [0, 1, 2],
        "each session gets its own Session tab"
    );
    assert!(tabs.windows(2).all(|pair| pair[0].0 != pair[1].0));
    assert_eq!(app.view_session(tabs[0].1), first_id);
    assert_eq!(app.view_session(tabs[1].1), second_id);
    assert_eq!(app.view_session(tabs[2].1), third_id);
    assert_eq!(
        app.kind_in(focus),
        pane::Kind::Wall,
        "registration does not change the active tab"
    );
    assert_eq!(app.win.layout.focus(), focus);

    let panes: Vec<PaneId> = app
        .win
        .layout
        .panes(Rect::default())
        .into_iter()
        .map(|pane| pane.id)
        .collect();
    assert_eq!(panes.len(), 3);
    for pane in panes.into_iter().filter(|&pane| pane != focus) {
        let other = session_tabs(&app, pane);
        assert_eq!(
            other.len(),
            1,
            "no automatic copy is created in another pane"
        );
        assert_eq!(app.view_session(other[0].1), first_id);
    }
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_tab_labels_use_harness_prefix_and_session_id_for_every_view() {
    let root = root_dir();
    let first = recording(&root, "one", "");
    let mut app = App::new();
    app.register(ShellId(0), "gev", first);
    let first_id = newest_id(&app);
    let label = app.ws.get(first_id).unwrap().tab_label();
    assert_eq!(label, format!("gev{}", first_id));

    // Known and longer harness names use the same five-character prefix rule.
    let codex_id = app
        .ws
        .insert_synthetic(SessionSource::Live(LiveBinding::waiting(
            ShellId(10),
            "codex",
        )));
    assert_eq!(
        app.ws.get(codex_id).unwrap().tab_label(),
        format!("codex{codex_id}")
    );
    let claude_id = app
        .ws
        .insert_synthetic(SessionSource::Live(LiveBinding::waiting(
            ShellId(11),
            "claude",
        )));
    assert_eq!(
        app.ws.get(claude_id).unwrap().tab_label(),
        format!("claud{claude_id}")
    );

    // Two views of one session display the same short session label.
    let pane = app.win.layout.focus();
    app.add_session_tab(pane);
    let tabs = session_tabs(&app, pane);
    assert_eq!(tabs.len(), 2);
    assert_eq!(app.win.views.get(tabs[0].1).session, Some(first_id));
    assert_eq!(app.win.views.get(tabs[1].1).session, Some(first_id));
    let rendered = frame_text(&mut app, 100);
    assert_eq!(
        rendered.matches(&label).count(),
        2,
        "both Session tabs show {label}: {rendered}"
    );
    // The label is bound to identity and harness, not to the tab or view.
    assert_eq!(app.ws.get(first_id).unwrap().tab_label(), label);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn registration_does_not_steal_focus_or_change_active_tabs() {
    let root = root_dir();
    let first = recording(&root, "one", "");
    let second = recording(&root, "two", "");
    let mut app = App::new();
    app.open_prompt_workspace();
    let panes: Vec<PaneId> = app
        .win
        .layout
        .panes(Rect::default())
        .into_iter()
        .map(|pane| pane.id)
        .collect();
    let focus = panes[1];
    app.win.layout.set_focus(focus);
    let active_before: Vec<(PaneId, pane::Kind, Option<TabId>)> = panes
        .iter()
        .map(|&pane| {
            (
                pane,
                app.active_pane_kind(pane),
                app.win
                    .tab_strip(pane)
                    .and_then(TabStrip::active_tab)
                    .map(|tab| tab.id()),
            )
        })
        .collect();

    app.register(ShellId(0), "gev", first);
    let first_id = newest_id(&app);
    app.register(ShellId(1), "gev", second);
    let second_id = newest_id(&app);

    assert_eq!(app.win.layout.focus(), focus, "focus is not stolen");
    for (pane, kind, tab) in active_before {
        assert_eq!(
            app.active_pane_kind(pane),
            kind,
            "pane {pane} changed active tab"
        );
        assert_eq!(
            app.win
                .tab_strip(pane)
                .and_then(TabStrip::active_tab)
                .map(|active| active.id()),
            tab,
            "pane {pane} changed active tab identity"
        );
    }
    assert_eq!(
        app.win.session_focus, None,
        "registration is not user input"
    );
    assert_eq!(
        app.extra_session_tabs(focus),
        vec![1],
        "the new tab lands in the focused Session pane without activation"
    );
    let tabs = session_tabs(&app, focus);
    assert_eq!(app.view_session(tabs[0].1), first_id);
    assert_eq!(app.view_session(tabs[1].1), second_id);
    for pane in panes.into_iter().filter(|&pane| pane != focus) {
        assert!(app.extra_session_tabs(pane).is_empty());
    }
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn automatic_tab_prefers_session_panes_and_falls_back_to_the_focused_pane() {
    let root = root_dir();
    let first = recording(&root, "one", "");
    let second = recording(&root, "two", "");
    let third = recording(&root, "three", "");
    let mut app = App::new();
    app.open_prompt_workspace();
    let panes: Vec<PaneId> = app
        .win
        .layout
        .panes(Rect::default())
        .into_iter()
        .map(|pane| pane.id)
        .collect();
    let focus_pane = panes[2];
    let recent_pane = panes[1];
    let recent_view = app.pane_session_view(recent_pane).unwrap();

    // Remove the Session tab from the pane that will hold focus so the
    // fallback order is observable.
    app.win.layout.set_focus(focus_pane);
    app.set_kind_in(focus_pane, pane::Kind::Wall);
    app.close_focused_tab();
    assert!(session_tabs(&app, focus_pane).is_empty());
    app.set_kind_in(focus_pane, pane::Kind::System);
    app.win.layout.set_focus(focus_pane);

    app.win.session_focus = Some(recent_view);
    app.register(ShellId(0), "gev", first);
    let first_id = newest_id(&app);
    assert!(
        session_tabs(&app, focus_pane).is_empty(),
        "the first session reuses the demo views instead of adding one"
    );
    app.register(ShellId(1), "gev", second);
    let second_id = newest_id(&app);
    assert_eq!(app.win.layout.focus(), focus_pane);
    assert!(
        session_tabs(&app, focus_pane).is_empty(),
        "a non-Session focused pane is skipped while a valid Session pane exists"
    );
    let recent_tabs = session_tabs(&app, recent_pane);
    assert_eq!(recent_tabs.len(), 2);
    assert_eq!(app.view_session(recent_tabs[1].1), second_id);
    assert_eq!(app.view_session(recent_tabs[0].1), first_id);

    // With no last-interacted view, an existing Session-containing pane wins.
    app.win.session_focus = None;
    app.register(ShellId(2), "gev", third);
    let third_id = newest_id(&app);
    assert_eq!(app.win.layout.focus(), focus_pane);
    let first_pane_tabs = session_tabs(&app, panes[0]);
    assert_eq!(first_pane_tabs.len(), 2);
    assert_eq!(app.view_session(first_pane_tabs[1].1), third_id);
    assert!(session_tabs(&app, focus_pane).is_empty());

    // Focused pane with no Session-containing pane left: append without
    // replacing its active tab.
    for pane in &panes {
        while !session_tabs(&app, *pane).is_empty() {
            app.win.layout.set_focus(*pane);
            let slot = session_tabs(&app, *pane)[0].2;
            let kind = if slot == 0 {
                pane::Kind::Wall
            } else {
                pane::Kind::SessionTab(slot)
            };
            app.set_kind_in(*pane, kind);
            app.close_focused_tab();
        }
    }
    app.win.layout.set_focus(focus_pane);
    assert_eq!(app.active_pane_kind(focus_pane), pane::Kind::System);
    let fourth = recording(&root, "four", "");
    app.register(ShellId(3), "gev", fourth);
    let fourth_id = newest_id(&app);
    let tabs = session_tabs(&app, focus_pane);
    assert_eq!(
        tabs.len(),
        1,
        "the only Session tab goes to the focused pane"
    );
    assert_eq!(tabs[0].2, 0);
    assert_eq!(app.view_session(tabs[0].1), fourth_id);
    assert_eq!(
        app.active_pane_kind(focus_pane),
        pane::Kind::System,
        "the active tab is not replaced"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn automatic_tabs_persist_as_existing_slots_without_runtime_session_ids() {
    let root = root_dir();
    let first = recording(&root, "one", "");
    let second = recording(&root, "two", "");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.register(ShellId(0), "gev", first);
    let first_id = newest_id(&app);
    app.register(ShellId(1), "gev", second);
    let second_id = newest_id(&app);
    let saved = app.current_layout_preferences();
    assert!(
        saved.contains("session,session-1,detail,answer,system,changes"),
        "{saved}"
    );
    assert!(!saved.contains(&app.ws.get(first_id).unwrap().tab_label()));
    assert!(!saved.contains(&app.ws.get(second_id).unwrap().tab_label()));

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    assert_eq!(
        reopened
            .open_tabs(pane)
            .filter_map(pane::Kind::config_name)
            .collect::<Vec<_>>(),
        [
            "session",
            "session-1",
            "detail",
            "answer",
            "system",
            "changes"
        ]
    );
    assert_eq!(reopened.extra_session_tabs(pane), vec![1]);
    drop(app);
    drop(reopened);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn waiting_session_registration_adds_no_duplicate_tab() {
    let root = root_dir();
    let path = recording(&root, "managed", "");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let demo_view = app.view().id();
    let tabs_before = session_tabs(&app, pane).len();

    let (waiting, placeholders) = app.ws.start_waiting(ShellId(0), "gev");
    app.adopt_placeholders(&placeholders, waiting);
    app.sync_session(waiting);
    assert_eq!(
        app.view_session(demo_view),
        waiting,
        "the waiting launch adopts the existing view"
    );
    assert_eq!(session_tabs(&app, pane).len(), tabs_before);
    assert!(app.extra_session_tabs(pane).is_empty());

    app.register(ShellId(0), "gev", path);
    assert_eq!(app.ws.session_entries().len(), 1);
    assert_eq!(
        app.ws.session_entries()[0].id,
        waiting,
        "registration preserves the waiting identity"
    );
    assert_eq!(app.win.views.len(), 1, "the waiting view is reused");
    assert_eq!(session_tabs(&app, pane).len(), tabs_before);
    assert!(app.extra_session_tabs(pane).is_empty());
    assert_eq!(app.view_session(demo_view), waiting);
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn closing_an_automatic_tab_keeps_monitoring() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let pane = app.win.layout.focus();
    let first = recording(&root, "one", "");
    let second = recording(&root, "two", "");
    app.register(shell, "gev", first);
    let first_id = newest_id(&app);
    app.register(shell, "gev", second.clone());
    let second_id = newest_id(&app);
    assert_ne!(first_id, second_id);

    let tabs = session_tabs(&app, pane);
    assert_eq!(tabs.len(), 2);
    assert_eq!(app.view_session(tabs[1].1), second_id);
    let views_before = app.win.views.len();

    app.set_kind_in(pane, pane::Kind::SessionTab(1));
    assert_eq!(app.kind_in(pane), pane::Kind::SessionTab(1));
    app.close_focused_tab();
    assert_eq!(app.win.layout.focus(), pane);
    assert!(app.extra_session_tabs(pane).is_empty());
    assert_eq!(session_tabs(&app, pane).len(), 1);
    assert_eq!(
        app.win.views.len(),
        views_before - 1,
        "closing the tab drops only its view"
    );

    let live = app.ws.get(second_id).unwrap().live().unwrap();
    assert_eq!(live.state, Lifecycle::Following);
    assert!(live.reader.is_some());
    append(&second, &turn_line(1));
    until(&mut app, |app| {
        app.ws
            .get(second_id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert!(app
        .ws
        .get(second_id)
        .unwrap()
        .live()
        .is_some_and(|live| live.reader.is_some()));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn closed_automatic_tab_is_not_recreated_by_updates_or_duplicate_registration() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let pane = app.win.layout.focus();
    let first = recording(&root, "one", "");
    let second_path = recording(&root, "two", "");
    app.register(shell, "gev", first);
    app.register(shell, "gev", second_path.clone());
    let second_id = newest_id(&app);
    let auto_view = session_tabs(&app, pane)
        .into_iter()
        .find_map(|(_, view, slot)| (slot > 0).then_some(view))
        .expect("the second registration created an automatic tab");
    assert_eq!(app.win.views.get(auto_view).session, Some(second_id));

    app.set_kind_in(pane, pane::Kind::SessionTab(1));
    app.close_focused_tab();
    let tabs_after: Vec<TabId> = session_tabs(&app, pane).iter().map(|t| t.0).collect();
    let views_after = app.win.views.len();

    for turn in 1..=3 {
        append(&second_path, &turn_line(turn));
    }
    until(&mut app, |app| {
        app.ws
            .get(second_id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 3)
    });
    assert!(matches!(
        app.register(shell, "gev", second_path),
        RegisterOutcome::Duplicate
    ));
    for _ in 0..5 {
        app.tick();
    }

    let tabs_now: Vec<TabId> = session_tabs(&app, pane).iter().map(|t| t.0).collect();
    assert_eq!(tabs_now, tabs_after, "the closed tab stays closed");
    assert_eq!(app.win.views.len(), views_after);
    assert!(app
        .ws
        .get(second_id)
        .unwrap()
        .live()
        .is_some_and(|live| live.reader.is_some()));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn manual_views_of_one_session_share_label_and_stay_independent() {
    let root = root_dir();
    let first = recording(&root, "one", "");
    let second = recording(&root, "two", "");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.register(ShellId(0), "gev", first);
    let first_id = newest_id(&app);

    app.add_session_tab(pane);
    let tabs = session_tabs(&app, pane);
    assert_eq!(tabs.len(), 2, "manual additional views remain supported");
    let first_view = tabs[0].1;
    let manual_view = tabs[1].1;
    assert_ne!(first_view, manual_view);
    assert_eq!(app.win.views.get(first_view).session, Some(first_id));
    assert_eq!(app.win.views.get(manual_view).session, Some(first_id));
    app.win
        .views
        .get_mut(first_view)
        .set_mode(WallMode::Context);
    app.win.views.get_mut(manual_view).size = Size::Large;

    let label = app.ws.get(first_id).unwrap().tab_label();
    let rendered = frame_text(&mut app, 100);
    assert_eq!(rendered.matches(&label).count(), 2, "{rendered}");

    // A second registration adds its own automatic tab; rebinding the manual
    // view through the picker leaves the automatic tab, the first view and
    // the manual view's display preferences intact.
    app.register(ShellId(1), "gev", second);
    let second_id = newest_id(&app);
    assert_eq!(session_tabs(&app, pane).len(), 3);
    let index = app
        .active_session_entries()
        .iter()
        .position(|entry| entry.id == second_id)
        .unwrap();
    // The manual tab is active; the picker binds the pane's active view.
    assert_eq!(app.kind_in(pane), pane::Kind::SessionTab(1));
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.open_session_menu();
    app.session_menu = Some(SessionMenu { selected: index });
    app.choose_session(index, false);
    assert_eq!(app.view_session(manual_view), second_id);
    assert_eq!(app.view_session(first_view), first_id);
    assert_eq!(app.win.views.get(manual_view).mode, WallMode::Round);
    assert_eq!(app.win.views.get(manual_view).size, Size::Large);
    assert_eq!(
        session_tabs(&app, pane).len(),
        3,
        "manual rebinding creates no extra tab"
    );
    let auto_view = session_tabs(&app, pane)
        .into_iter()
        .find_map(|(_, view, slot)| (slot == 2).then_some(view))
        .unwrap();
    assert_eq!(app.win.views.get(auto_view).session, Some(second_id));
    let second_label = app.ws.get(second_id).unwrap().tab_label();
    let rendered = frame_text(&mut app, 100);
    assert_eq!(rendered.matches(&second_label).count(), 2, "{rendered}");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ordinary_editor_exit_ends_following_while_shell_remains_running() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let path = recording(&root, "ordinary", "");
    app.register(shell, "gev", path.clone());
    let session = newest_id(&app);
    until(&mut app, |app| {
        app.ws
            .get(session)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.session_id.as_deref() == Some("ordinary"))
    });
    assert_eq!(
        app.ws.get(session).unwrap().live().unwrap().state,
        Lifecycle::Following
    );
    // An ordinary editor exit writes session_end while its parent shell stays
    // running; the session must leave `following` for a terminal state.
    append(&path, "{\"kind\":\"session_end\"}\n");
    until(&mut app, |app| {
        app.ws.get(session).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Ended)
        })
    });
    let live = app.ws.get(session).unwrap().live().unwrap();
    assert!(live.reader.is_none());
    assert!(live.state != Lifecycle::Following);
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn completed_session_closes_its_automatic_tab_and_removal_leaves_manual_views_unresolved() {
    let mut app = App::new();
    let (shell, root) = rooted_shell(&mut app);
    let pane = app.win.layout.focus();
    let done = recording(&root, "done", "{\"kind\":\"session_end\"}\n");
    let live_path = recording(&root, "live", "");
    app.register(shell, "gev", done);
    let done_id = newest_id(&app);
    app.register(shell, "gev", live_path.clone());
    let live_id = newest_id(&app);

    until(&mut app, |app| {
        app.ws.get(done_id).is_some_and(|record| {
            record
                .live()
                .is_some_and(|live| live.state == Lifecycle::Ended && live.reader.is_none())
        })
    });
    let done_label = app.ws.get(done_id).unwrap().tab_label();
    assert_eq!(
        app.ws.get(done_id).unwrap().live().unwrap().state,
        Lifecycle::Ended
    );
    assert_eq!(app.ws.get(done_id).unwrap().tab_label(), done_label);
    let tabs = session_tabs(&app, pane);
    assert_eq!(
        tabs.len(),
        1,
        "the completed session's automatic tab closes while the live tab stays"
    );
    assert_eq!(app.view_session(tabs[0].1), live_id);

    // A manual view can still inspect the retained completed history.
    let views_before: Vec<_> = app.win.views.ids().collect();
    app.add_session_tab(pane);
    let manual_view = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("a manual Session tab allocates a new view");
    assert!(app.bind_session_view(manual_view, done_id));
    assert!(!app.win.views.get(manual_view).automatic);

    assert!(app.remove_session_record(done_id));
    assert!(app.ws.get(done_id).is_none());
    assert!(
        app.win.views.contains(manual_view),
        "explicit removal keeps manual views"
    );
    assert_eq!(
        app.view_session(manual_view),
        done_id,
        "the manual view stays bound to the removed identity"
    );
    assert_eq!(app.view_session(tabs[0].1), live_id);
    assert_eq!(
        app.ws
            .session_entries()
            .iter()
            .map(|e| e.id)
            .collect::<Vec<_>>(),
        [live_id]
    );

    append(&live_path, &turn_line(1));
    until(&mut app, |app| {
        app.ws
            .get(live_id)
            .and_then(|record| record.snapshot())
            .is_some_and(|snapshot| snapshot.turns.len() == 1)
    });
    assert!(app
        .ws
        .get(live_id)
        .unwrap()
        .live()
        .is_some_and(|live| live.reader.is_some()));
    let rendered = frame_text(&mut app, 100);
    assert!(
        rendered.contains(&app.ws.get(live_id).unwrap().tab_label()),
        "{rendered}"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
}
