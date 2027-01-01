//! Q4-P7b-C2: resource ownership and retention across close, replacement and pane closure.

use super::test_support::*;
use super::*;
use crate::app::workspace::RegisterOutcome;
use crate::bsp::{Dir, PaneId};
use crate::selection::{DocPosition, Selection, TextArea};
use crate::session::flow::FlowPlace;
use crate::temp::TestDir;
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn clear_pane_tabs(app: &mut App, pane: PaneId) {
    let tabs: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .map(|strip| strip.tabs().iter().map(|tab| tab.id()).collect())
        .unwrap_or_default();
    for tab in tabs {
        app.remove_tab(pane, tab);
    }
}

fn screen(app: &App, shell: ShellId) -> String {
    app.ws.shells[&shell]
        .screen_snapshot()
        .lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|cell| cell.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn wait_quiet(app: &mut App, shell: ShellId) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut idle = Instant::now();
    loop {
        if app.pump_shells() {
            idle = Instant::now();
        }
        let text = screen(app, shell);
        if !text.trim().is_empty() && idle.elapsed() >= Duration::from_millis(250) {
            return;
        }
        assert!(Instant::now() < deadline, "shell never settled:\n{text}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_exited(app: &mut App, shell: ShellId) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        if app
            .ws
            .shells
            .get_mut(&shell)
            .is_some_and(crate::pty::PtyTab::exited)
        {
            return;
        }
        assert!(Instant::now() < deadline, "shell never exited");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run_in(app: &mut App, pane: PaneId, shell: ShellId, command: &str) {
    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, Kind::Shell(shell));
    app.handle_paste(command);
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
}

fn shared_terminal_in_two_panes(app: &mut App) -> (PaneId, PaneId, ShellId) {
    let a = app.win.layout.focus();
    let b = app
        .split_focused_layout(Dir::Horizontal, 0.5)
        .expect("second pane");
    let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
    let shell = app.insert_shared_shell(tab);
    app.win.layout.set_focus(a);
    (a, b, shell)
}

#[test]
fn closing_active_shared_placement_keeps_active_survivor() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    app.set_kind_in(a, Kind::Shell(shell));
    app.set_kind_in(b, Kind::Shell(shell));
    app.win.layout.set_focus(a);

    app.close_focused_tab();

    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(!app.tab_is_open(a, Kind::Shell(shell)));
    assert!(app.tab_is_open(b, Kind::Shell(shell)));
    assert_eq!(app.kind_in(b), Kind::Shell(shell));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn closing_active_shared_placement_keeps_inactive_survivor() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    app.set_kind_in(a, Kind::Shell(shell));
    app.set_kind_in(b, Kind::Detail);
    assert!(app.tab_is_open(b, Kind::Shell(shell)));
    assert_eq!(app.kind_in(b), Kind::Detail);
    app.win.layout.set_focus(a);

    app.close_focused_tab();

    assert!(
        app.ws.shells.contains_key(&shell),
        "B2: survivor kept alive"
    );
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(!app.tab_is_open(a, Kind::Shell(shell)));
    assert!(app.tab_is_open(b, Kind::Shell(shell)));
    assert_eq!(app.kind_in(b), Kind::Detail);
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn closing_pane_preserves_shared_terminal_with_inactive_survivor() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    app.set_kind_in(a, Kind::Shell(shell));
    app.set_kind_in(b, Kind::Detail);
    app.win.layout.set_focus(a);

    app.close_focused_pane();

    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(
        app.ws.shells.contains_key(&shell),
        "B2: pane close kept survivor"
    );
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.tab_is_open(b, Kind::Shell(shell)));
    assert_eq!(app.kind_in(b), Kind::Detail);
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn closing_inactive_shared_placement_preserves_survivor_and_final_close_releases() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    app.set_kind_in(a, Kind::Detail);
    app.set_kind_in(b, Kind::Detail);
    let tab_a = app.tab_id_for_kind(a, Kind::Shell(shell)).unwrap();
    let target_a = app.win.tab_strip(a).unwrap().tab(tab_a).unwrap();

    app.close_tab_confirmed(a, target_a);

    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(!app.tab_is_open(a, Kind::Shell(shell)));
    assert!(app.tab_is_open(b, Kind::Shell(shell)));

    let tab_b = app.tab_id_for_kind(b, Kind::Shell(shell)).unwrap();
    let target_b = app.win.tab_strip(b).unwrap().tab(tab_b).unwrap();
    app.close_tab_confirmed(b, target_b);

    assert!(!app.ws.shells.contains_key(&shell));
    assert!(!app.shell_placed(shell));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn explicit_termination_removes_every_shared_placement() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    app.set_kind_in(a, Kind::Shell(shell));
    app.set_kind_in(b, Kind::Shell(shell));
    assert!(app.tab_is_open(a, Kind::Shell(shell)));
    assert!(app.tab_is_open(b, Kind::Shell(shell)));

    app.terminate_terminal(shell);

    assert!(!app.ws.shells.contains_key(&shell));
    assert!(!app.tab_is_open(a, Kind::Shell(shell)));
    assert!(!app.tab_is_open(b, Kind::Shell(shell)));
    assert!(!app.shell_placed(shell));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn shared_terminal_replacement_with_inactive_survivor_needs_no_confirmation_or_detach() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    app.set_kind_in(a, Kind::Shell(shell));
    app.set_kind_in(b, Kind::Detail);
    let tab_a = app.tab_id_for_kind(a, Kind::Shell(shell)).unwrap();
    let target_a = app.win.tab_strip(a).unwrap().tab(tab_a).unwrap();

    let replaced = app
        .begin_tab_replacement(a, target_a, ReplacementDestination::NewNote)
        .unwrap()
        .expect("no confirmation needed");

    assert!(app.pending_terminal_replace.is_none());
    assert!(!app.tab_is_open(a, Kind::Shell(shell)));
    assert_eq!(app.kind_in(a), Kind::Notepad);
    assert_eq!(
        app.win.tab_strip(a).unwrap().active_tab().unwrap().id(),
        replaced
    );
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.tab_is_open(b, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn running_terminal_replacement_keeps_terminate_keep_running_and_cancel_outcomes() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    clear_pane_tabs(&mut app, pane);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);

    // Cancel leaves the terminal attached and unchanged.
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let target = app.win.tab_strip(pane).unwrap().tab(shell_tab).unwrap();
    assert!(app
        .begin_tab_replacement(pane, target, ReplacementDestination::NewNote)
        .unwrap()
        .is_none());
    assert!(app.pending_terminal_replace.is_some());
    app.respond_terminal_replace(TerminalReplaceChoice::Cancel);
    assert!(app.pending_terminal_replace.is_none());
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());

    // Keep running detaches the running terminal, and recovery attaches it again.
    assert!(app
        .begin_tab_replacement(pane, target, ReplacementDestination::NewNote)
        .unwrap()
        .is_none());
    app.respond_terminal_replace(TerminalReplaceChoice::KeepRunning);
    assert!(app.pending_terminal_replace.is_none());
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));
    assert_eq!(app.kind_in(pane), Kind::Notepad);
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert_eq!(app.detached_terminals(), [shell]);
    assert!(app.attach_terminal(shell));
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());

    // Terminate removes the terminal and leaves no detached entry.
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let target = app.win.tab_strip(pane).unwrap().tab(shell_tab).unwrap();
    assert!(app
        .begin_tab_replacement(pane, target, ReplacementDestination::NewNote)
        .unwrap()
        .is_none());
    app.respond_terminal_replace(TerminalReplaceChoice::Terminate);
    assert!(app.pending_terminal_replace.is_none());
    assert!(!app.ws.shells.contains_key(&shell));
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());
}

struct SessionDeps {
    app: App,
    session: SessionId,
    session_pane: PaneId,
    dep_pane: PaneId,
    pinned: DetailTarget,
}

fn detail_selection(app: &mut App, pane: PaneId) {
    let target = app.detail_id(pane);
    let key = app
        .detail_document_key(pane, false, 60, target)
        .expect("detail document key");
    let area = TextArea {
        pane,
        kind: Kind::Detail,
        rect: Rect::new(0, 0, 60, 12),
        gutter: None,
    };
    let position = DocPosition {
        place: Some(FlowPlace::Session),
        order: 0,
        line: 0,
        char: 0,
    };
    app.selection = Some(Selection::new_detail(area, key, position));
}

fn session_with_dependents() -> SessionDeps {
    let mut app = App::from_session(imported_session());
    let session = app.current_session_id();
    let session_pane = app.win.layout.focus();
    app.view_mut().sel = Some(0);
    let dep_pane = app
        .win
        .layout
        .split(session_pane, Dir::Horizontal, 0.5)
        .unwrap();
    app.set_kind_in(dep_pane, Kind::Detail);
    if let Some(tab) = app.tab_id_for_kind(dep_pane, Kind::Wall) {
        app.remove_tab(dep_pane, tab);
    }
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    app.win.layout.set_focus(dep_pane);
    app.toggle_detail_pin(dep_pane);
    let pinned = app
        .detail_view(dep_pane)
        .unwrap()
        .pinned
        .clone()
        .expect("pinned target");
    let answer_tab = app.answer_tab_id(dep_pane).expect("answer tab");
    app.win
        .answers
        .entry(answer_tab)
        .or_default()
        .show(Some(pinned.clone()));
    detail_selection(&mut app, dep_pane);
    assert!(app.open_session_search());
    app.session_search.as_mut().unwrap().input.text = "fixture".chars().collect();
    app.session_search.as_mut().unwrap().input.cursor = 7;
    app.run_session_search();
    app.close_session_search();
    assert!(app.closed_searches.contains_key(&session));
    app.win.layout.set_focus(session_pane);
    app.set_kind_in(session_pane, Kind::Wall);
    SessionDeps {
        app,
        session,
        session_pane,
        dep_pane,
        pinned,
    }
}

fn assert_dependents_purged(app: &mut App, session: SessionId, dep_pane: PaneId) {
    assert!(app.ws.get(session).is_some(), "session record retained");
    let detail = app
        .detail_view(dep_pane)
        .expect("dependent Detail tab remains");
    assert!(detail.pinned.is_none(), "pin cleared");
    assert_eq!(detail.viewport.event, None, "viewport event cleared");
    assert!(detail.viewport.search_match.is_none());
    assert_eq!(detail.flow.active_round, None);
    assert!(!app.detail_copy_available(dep_pane));
    assert!(app.detail_copy_markdown(dep_pane).is_err());
    let answer_tab = app
        .answer_tab_id(dep_pane)
        .expect("dependent Answer tab remains");
    assert!(
        !app.win.answers.contains_key(&answer_tab),
        "Answer presentation state cleared"
    );
    assert!(app.selection.is_none(), "selection cleared");
    assert!(
        !app.closed_searches.contains_key(&session),
        "closed search cleared"
    );
    assert!(app
        .session_search
        .as_ref()
        .is_none_or(|search| search.session != session && search.results.is_empty()));
}

fn assert_dependents_preserved(
    app: &mut App,
    session: SessionId,
    dep_pane: PaneId,
    pinned: &DetailTarget,
) {
    assert!(app.ws.get(session).is_some(), "session record retained");
    let detail = app
        .detail_view(dep_pane)
        .expect("dependent Detail tab remains");
    assert_eq!(detail.pinned.as_ref(), Some(pinned));
    assert_eq!(app.detail_id(dep_pane).as_ref(), Some(pinned));
    assert!(app.detail_copy_available(dep_pane));
    let answer_tab = app.answer_tab_id(dep_pane).unwrap();
    assert_eq!(
        app.win
            .answers
            .get(&answer_tab)
            .and_then(|v| v.event.as_ref()),
        Some(pinned)
    );
    assert!(app.closed_searches.contains_key(&session));
}

#[test]
fn closing_final_session_tab_with_fallback_purges_dependents_and_retains_record() {
    let mut f = session_with_dependents();
    assert!(f.app.tab_is_open(f.session_pane, Kind::Detail));

    f.app.close_focused_tab();

    assert_eq!(f.app.kind_in(f.session_pane), Kind::Detail);
    assert_eq!(f.app.pane_session_view(f.session_pane), None);
    assert_dependents_purged(&mut f.app, f.session, f.dep_pane);
}

#[test]
fn closing_final_session_tab_without_fallback_purges_dependents_and_retains_record() {
    let mut f = session_with_dependents();
    for kind in [Kind::Detail, Kind::Answer, Kind::System, Kind::Changes] {
        if let Some(tab) = f.app.tab_id_for_kind(f.session_pane, kind) {
            f.app.remove_tab(f.session_pane, tab);
        }
    }
    f.app.set_kind_in(f.session_pane, Kind::Wall);
    assert_eq!(f.app.win.tab_strip(f.session_pane).unwrap().tabs().len(), 1);

    f.app.close_focused_tab();

    assert!(f
        .app
        .win
        .tab_strip(f.session_pane)
        .unwrap()
        .tabs()
        .is_empty());
    assert_eq!(f.app.kind_in(f.session_pane), Kind::Empty);
    assert_dependents_purged(&mut f.app, f.session, f.dep_pane);
}

#[test]
fn replacing_final_session_tab_purges_dependents_and_retains_record() {
    let mut f = session_with_dependents();
    let session_tab = f.app.tab_id_for_kind(f.session_pane, Kind::Wall).unwrap();
    let target = f
        .app
        .win
        .tab_strip(f.session_pane)
        .unwrap()
        .tab(session_tab)
        .unwrap();
    let old_view = f.app.view_id(f.session_pane, None).unwrap();

    let replaced = f
        .app
        .begin_tab_replacement(f.session_pane, target, ReplacementDestination::NewNote)
        .unwrap();

    assert!(replaced.is_some());
    assert!(!f.app.win.views.contains(old_view));
    assert_eq!(f.app.kind_in(f.session_pane), Kind::Notepad);
    assert_dependents_purged(&mut f.app, f.session, f.dep_pane);
}

#[test]
fn closing_pane_with_final_session_view_purges_dependents_and_retains_record() {
    let mut f = session_with_dependents();
    f.app.win.layout.set_focus(f.session_pane);

    f.app.close_focused_pane();

    assert_eq!(f.app.win.layout.pane_count(), 1);
    assert_eq!(f.app.win.layout.focus(), f.dep_pane);
    assert_dependents_purged(&mut f.app, f.session, f.dep_pane);
}

#[test]
fn another_session_view_preserves_dependents_on_tab_close() {
    let mut f = session_with_dependents();
    f.app.add_session_tab(f.session_pane);
    let slot0 = f.app.tab_id_for_kind(f.session_pane, Kind::Wall).unwrap();
    let target = f
        .app
        .win
        .tab_strip(f.session_pane)
        .unwrap()
        .tab(slot0)
        .unwrap();
    let extra_view = f.app.view_id(f.session_pane, Some(1)).unwrap();
    assert_eq!(f.app.view_session(extra_view), f.session);
    let pinned = f.pinned.clone();

    f.app.close_tab_confirmed(f.session_pane, target);

    assert!(f.app.win.views.contains(extra_view));
    assert_dependents_preserved(&mut f.app, f.session, f.dep_pane, &pinned);
}

#[test]
fn another_session_view_preserves_dependents_on_replacement() {
    let mut f = session_with_dependents();
    f.app.add_session_tab(f.session_pane);
    let slot0 = f.app.tab_id_for_kind(f.session_pane, Kind::Wall).unwrap();
    let target = f
        .app
        .win
        .tab_strip(f.session_pane)
        .unwrap()
        .tab(slot0)
        .unwrap();
    let extra_view = f.app.view_id(f.session_pane, Some(1)).unwrap();
    assert_eq!(f.app.view_session(extra_view), f.session);
    let pinned = f.pinned.clone();

    let replaced = f
        .app
        .begin_tab_replacement(f.session_pane, target, ReplacementDestination::NewNote)
        .unwrap();

    assert!(replaced.is_some());
    assert!(f.app.win.views.contains(extra_view));
    assert_dependents_preserved(&mut f.app, f.session, f.dep_pane, &pinned);
}

#[test]
fn another_session_view_preserves_dependents_on_pane_close() {
    let mut f = session_with_dependents();
    let extra_pane = f
        .app
        .win
        .layout
        .split(f.session_pane, Dir::Vertical, 0.5)
        .unwrap();
    f.app.set_kind_in(extra_pane, Kind::Wall);
    let extra_view = f.app.pane_session_view(extra_pane).unwrap();
    assert!(f.app.bind_session_view(extra_view, f.session));
    let pinned = f.pinned.clone();
    f.app.win.layout.set_focus(f.session_pane);

    f.app.close_focused_pane();

    assert!(f.app.win.views.contains(extra_view));
    assert_eq!(f.app.view_session(extra_view), f.session);
    assert_dependents_preserved(&mut f.app, f.session, f.dep_pane, &pinned);
}

#[test]
fn explicit_record_removal_keeps_existing_behavior() {
    let mut f = session_with_dependents();
    let view = f.app.view_id(f.session_pane, None).unwrap();

    assert!(f.app.remove_session_record(f.session));

    assert!(f.app.ws.get(f.session).is_none());
    assert!(f.app.win.views.contains(view));
    assert_eq!(f.app.view_session(view), f.session);
    let detail = f.app.detail_view(f.dep_pane).unwrap();
    assert!(detail.pinned.is_none());
    assert_eq!(f.app.detail_id(f.dep_pane), None);
    let answer_tab = f.app.answer_tab_id(f.dep_pane).unwrap();
    assert!(!f.app.win.answers.contains_key(&answer_tab));
    assert!(!f.app.closed_searches.contains_key(&f.session));
    assert!(f.app.selection.is_none());
}

#[test]
fn discovery_opens_subsequent_session_in_empty_pane_after_final_session_close() {
    let dir = TestDir::new("resource-lifecycle-discovery");
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        "{\"kind\":\"session_start\",\"session_id\":\"second\"}\n",
    )
    .unwrap();
    let mut f = session_with_dependents();
    for kind in [Kind::Detail, Kind::Answer, Kind::System, Kind::Changes] {
        if let Some(tab) = f.app.tab_id_for_kind(f.session_pane, kind) {
            f.app.remove_tab(f.session_pane, tab);
        }
    }
    f.app.set_kind_in(f.session_pane, Kind::Wall);
    f.app.close_focused_tab();
    assert_eq!(f.app.kind_in(f.session_pane), Kind::Empty);
    assert!(f.app.ws.get(f.session).is_some());

    let RegisterOutcome::Registered { id: second, .. } = f.app.register_monitored("gev", path)
    else {
        panic!("second session did not register");
    };
    assert_ne!(second, f.session);
    assert!(f.app.ws.get(f.session).is_some());
    let tabs: Vec<(TabId, SessionViewId)> = f
        .app
        .win
        .tab_strip(f.session_pane)
        .unwrap()
        .tabs()
        .iter()
        .filter_map(|tab| match tab.kind() {
            TabKind::Session(view) => Some((tab.id(), view)),
            _ => None,
        })
        .collect();
    assert_eq!(tabs.len(), 1, "one automatic Session tab in the empty pane");
    let (_, view) = tabs[0];
    assert_eq!(f.app.view_session(view), second);
    assert!(f.app.win.views.get(view).automatic);
    assert_eq!(f.app.win.layout.focus(), f.session_pane);
    drop(f.app);
}

#[test]
fn replacing_unavailable_terminal_releases_missing_resource_without_detached_entry() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    clear_pane_tabs(&mut app, pane);
    let shell =
        app.insert_missing_shell(pane, PathBuf::from("missing-shell"), "unavailable".into());
    app.set_kind_in(pane, Kind::Shell(shell));
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let target = app.win.tab_strip(pane).unwrap().tab(shell_tab).unwrap();

    let replaced = app
        .begin_tab_replacement(pane, target, ReplacementDestination::NewNote)
        .unwrap();

    assert!(replaced.is_some());
    assert!(app.pending_terminal_replace.is_none());
    assert!(!app.ws.missing_shells.contains_key(&shell));
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());
    assert_eq!(app.kind_in(pane), Kind::Notepad);
}

#[test]
fn replacing_exited_shared_terminal_preserves_other_placement() {
    let mut app = App::new();
    let (a, b, shell) = shared_terminal_in_two_panes(&mut app);
    wait_quiet(&mut app, shell);
    run_in(&mut app, a, shell, "exit");
    wait_exited(&mut app, shell);
    app.set_kind_in(b, Kind::Detail);
    app.set_kind_in(a, Kind::Shell(shell));
    let shell_tab = app.tab_id_for_kind(a, Kind::Shell(shell)).unwrap();
    let target = app.win.tab_strip(a).unwrap().tab(shell_tab).unwrap();

    let replaced = app
        .begin_tab_replacement(a, target, ReplacementDestination::NewNote)
        .unwrap();

    assert!(replaced.is_some());
    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(!app.tab_is_open(a, Kind::Shell(shell)));
    assert!(app.tab_is_open(b, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn shared_placements_and_detach_recover_keep_one_terminal_reservation() {
    let scope = crate::pty::registry_scope(32);
    let dir = TestDir::new("resource-shared-placement");
    let mut app = App::new();
    app.set_recording_directory_override(dir.path().to_path_buf());
    let (a, _b, shell) = shared_terminal_in_two_panes(&mut app);
    let reservation_id = app.ws.shells[&shell].resource_reservation_id();
    assert_eq!(scope.snapshot().2, 1);

    let tab_a = app.tab_id_for_kind(a, Kind::Shell(shell)).unwrap();
    let target_a = app.win.tab_strip(a).unwrap().tab(tab_a).unwrap();
    app.close_tab_confirmed(a, target_a);
    assert!(app.ws.shells.contains_key(&shell));
    assert_eq!(
        app.ws.shells[&shell].resource_reservation_id(),
        reservation_id
    );
    assert_eq!(scope.snapshot().2, 1);
    app.terminate_terminal(shell);
    assert!(
        scope.wait_for_empty(Duration::from_secs(3)),
        "shared terminal termination leaked reservation: {:?}",
        scope.snapshot()
    );

    let pane = app.win.layout.focus();
    let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
    let reservation_id = tab.resource_reservation_id();
    let shell = app.insert_shell(tab, pane);
    app.set_kind_in(pane, Kind::Shell(shell));
    assert_eq!(scope.snapshot().2, 1);
    assert!(app.detach_terminal(pane, shell));
    assert_eq!(
        app.ws.shells[&shell].resource_reservation_id(),
        reservation_id
    );
    assert_eq!(scope.snapshot().2, 1);
    assert!(app.attach_terminal(shell));
    assert_eq!(
        app.ws.shells[&shell].resource_reservation_id(),
        reservation_id
    );
    assert_eq!(scope.snapshot().2, 1);
    app.terminate_terminal(shell);
    assert!(
        scope.wait_for_empty(Duration::from_secs(3)),
        "detached/recovered terminal termination leaked reservation: {:?}",
        scope.snapshot()
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn terminal_open_at_resource_limit_surfaces_feedback_and_recovers() {
    let scope = crate::pty::registry_scope(1);
    let dir = TestDir::new("resource-limit-feedback");
    let mut app = App::new();
    app.set_recording_directory_override(dir.path().to_path_buf());
    app.open_shell_with(&crate::shell::executable());
    assert_eq!(app.ws.shells.len(), 1);
    let shell = app.focused_shell_id();
    assert_eq!(scope.snapshot().2, 1);
    app.feedback = None;
    app.open_shell_with(&crate::shell::executable());
    let feedback = app
        .feedback
        .as_deref()
        .expect("terminal-open limit feedback");
    assert!(feedback.contains("Cannot open terminal"), "{feedback}");
    assert!(
        feedback.contains("terminal resource limit reached"),
        "{feedback}"
    );
    assert!(feedback.contains("1/1"), "{feedback}");
    assert_eq!(app.ws.shells.len(), 1);

    app.terminate_terminal(shell);
    assert!(
        scope.wait_for_empty(Duration::from_secs(3)),
        "termination did not release slot: {:?}",
        scope.snapshot()
    );
    app.feedback = None;
    app.open_shell_with(&crate::shell::executable());
    assert_eq!(app.ws.shells.len(), 1);
    assert_eq!(scope.snapshot().2, 1);
    let shell = app.focused_shell_id();
    app.terminate_terminal(shell);
    assert!(scope.wait_for_empty(Duration::from_secs(3)));
    let _ = std::fs::remove_dir_all(dir.path());
}
