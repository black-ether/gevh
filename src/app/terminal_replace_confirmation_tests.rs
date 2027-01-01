//! Q4-P6i-C1: terminal replacement confirmation regressions.

use super::*;
use crate::temp::TestDir;
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};
use std::time::{Duration, Instant};

fn draw(app: &mut App, terminal: &mut Terminal<TestBackend>) {
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
}

fn rendered(terminal: &Terminal<TestBackend>) -> String {
    terminal.backend().to_string()
}

fn mouse(app: &mut App, button: MouseButton, x: u16, y: u16) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(button),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        10,
    );
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 10);
}

fn ctrl(app: &mut App, character: char) {
    app.handle_key(
        KeyEvent::new(KeyCode::Char(character), KeyModifiers::CONTROL),
        10,
    );
}

fn empty_pane(app: &mut App, pane: crate::bsp::PaneId) {
    let tabs: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .map(|strip| strip.tabs().iter().map(|tab| tab.id()).collect())
        .unwrap_or_default();
    for tab in tabs {
        app.remove_tab(pane, tab);
    }
    app.win.layout.set_focus(pane);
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

fn wait_for(app: &mut App, shell: ShellId, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        if screen(app, shell).contains(needle) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "terminal never printed {needle:?}; it shows:\n{}",
            screen(app, shell)
        );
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

fn run_in(app: &mut App, pane: crate::bsp::PaneId, shell: ShellId, command: &str) {
    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, Kind::Shell(shell));
    app.handle_paste(command);
    key(app, KeyCode::Enter);
}

fn open_shell(app: &mut App) -> (crate::bsp::PaneId, ShellId) {
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(app, shell);
    (pane, shell)
}

fn tab_rect(app: &App, pane: crate::bsp::PaneId, tab: TabId) -> Rect {
    app.hits
        .tabs
        .iter()
        .find(|(id, owner, _)| *id == tab && *owner == pane)
        .map(|(_, _, rect)| *rect)
        .unwrap_or_else(|| {
            panic!(
                "pane {pane} did not draw tab {:?}",
                app.win.tab_strip(pane).and_then(|strip| strip.tab(tab))
            )
        })
}

fn right_click_tab(
    app: &mut App,
    terminal: &mut Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    tab: TabId,
) -> Rect {
    draw(app, terminal);
    let rect = tab_rect(app, pane, tab);
    mouse(app, MouseButton::Right, rect.x, rect.y);
    draw(app, terminal);
    rect
}

fn right_click_shell(
    app: &mut App,
    terminal: &mut Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    shell: ShellId,
) -> Rect {
    let tab = app
        .tab_id_for_kind(pane, Kind::Shell(shell))
        .expect("shell tab");
    right_click_tab(app, terminal, pane, tab)
}

fn button_rect(app: &App, choice: TerminalReplaceChoice) -> Rect {
    app.hits
        .terminal_replace_buttons
        .iter()
        .find(|(button, _)| *button == choice)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("missing {choice:?} popup button"))
}

fn click_button(app: &mut App, choice: TerminalReplaceChoice) {
    let rect = button_rect(app, choice);
    mouse(app, MouseButton::Left, rect.x + rect.width / 2, rect.y);
}

#[test]
fn final_running_terminal_requires_confirmation_and_cancel_esc_leave_it_unchanged() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let (_, shell) = open_shell(&mut app);
    run_in(&mut app, pane, shell, "echo BEFORE_CONFIRM");
    wait_for(&mut app, shell, "BEFORE_CONFIRM");
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let before_ids: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.id())
        .collect();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('2')); // Details (absent in the emptied pane)
    let pending = app
        .pending_terminal_replace
        .as_ref()
        .expect("running terminal replacement asks for confirmation");
    assert_eq!(pending.focus, TerminalReplaceChoice::Cancel);
    assert_eq!(pending.shell, shell);
    assert_eq!(pending.tab, shell_tab);
    // Nothing is detached, terminated or replaced before confirmation.
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert_eq!(
        app.win
            .tab_strip(pane)
            .unwrap()
            .tabs()
            .iter()
            .map(|tab| tab.id())
            .collect::<Vec<_>>(),
        before_ids
    );
    assert!(app.detached_terminals().is_empty());

    draw(&mut app, &mut terminal);
    let popup = rendered(&terminal);
    assert!(popup.contains("Replace terminal?"), "{popup}");
    assert!(
        popup.contains("The current terminal is still running."),
        "{popup}"
    );
    assert!(popup.contains("Terminate"), "{popup}");
    assert!(popup.contains("Keep running"), "{popup}");
    assert!(popup.contains("Cancel"), "{popup}");
    assert_eq!(app.hits.terminal_replace_buttons.len(), 3);

    // Default focus is Cancel: Enter leaves everything unchanged.
    key(&mut app, KeyCode::Enter);
    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());

    // Esc dismisses from the default focus without side effects.
    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('2'));
    assert!(app.pending_terminal_replace.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert_eq!(
        app.win
            .tab_strip(pane)
            .unwrap()
            .tabs()
            .iter()
            .map(|tab| tab.id())
            .collect::<Vec<_>>(),
        before_ids
    );
    assert!(app.detached_terminals().is_empty());
    assert!(screen(&app, shell).contains("BEFORE_CONFIRM"));

    // Mouse activation of Cancel also leaves the terminal untouched.
    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('2'));
    draw(&mut app, &mut terminal);
    click_button(&mut app, TerminalReplaceChoice::Cancel);
    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn terminate_choice_shuts_down_original_and_preserves_tab_position_and_order() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.set_kind_in(pane, Kind::Detail);
    app.set_kind_in(pane, Kind::Answer);
    let _note = app.add_notepad_tab(pane);
    app.win.layout.set_focus(pane);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let before_ids: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.id())
        .collect();
    assert_eq!(before_ids.len(), 4);
    assert_eq!(before_ids[3], shell_tab);
    let pane_count = app.win.layout.pane_count();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('4')); // Request/System (absent in the strip)
    assert!(app.pending_terminal_replace.is_some());
    draw(&mut app, &mut terminal);
    click_button(&mut app, TerminalReplaceChoice::Terminate);

    assert!(app.pending_terminal_replace.is_none());
    assert!(
        !app.ws.shells.contains_key(&shell),
        "Terminate uses the existing shutdown path"
    );
    assert!(app.detached_terminals().is_empty());
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 4);
    assert_eq!(strip.tabs()[0].id(), before_ids[0]);
    assert_eq!(strip.tabs()[1].id(), before_ids[1]);
    assert_eq!(strip.tabs()[2].id(), before_ids[2]);
    assert_eq!(strip.tabs()[3].kind(), TabKind::System);
    assert_ne!(strip.tabs()[3].id(), shell_tab);
    assert_eq!(strip.active_tab().unwrap().id(), strip.tabs()[3].id());
    assert_eq!(app.win.layout.pane_count(), pane_count);
    assert_eq!(app.win.layout.focus(), pane);
}

#[test]
fn keep_running_detaches_original_and_header_indicator_recovers_it() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.set_kind_in(pane, Kind::Detail);
    app.win.layout.set_focus(pane);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    run_in(&mut app, pane, shell, "echo KEEP_ALIVE");
    wait_for(&mut app, shell, "KEEP_ALIVE");
    let detail_tab = app.tab_id_for_kind(pane, Kind::Detail).unwrap();
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(140, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('4'));
    assert!(app.pending_terminal_replace.is_some());
    draw(&mut app, &mut terminal);
    key(&mut app, KeyCode::Left); // Cancel -> Keep running
    assert_eq!(
        app.pending_terminal_replace.as_ref().unwrap().focus,
        TerminalReplaceChoice::KeepRunning
    );
    key(&mut app, KeyCode::Enter);

    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert_eq!(app.detached_terminals(), [shell]);
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 2);
    assert_eq!(strip.tabs()[0].id(), detail_tab);
    assert_eq!(strip.tabs()[1].kind(), TabKind::System);
    assert_ne!(strip.tabs()[1].id(), shell_tab);
    assert!(!strip.contains(shell_tab));
    assert!(screen(&app, shell).contains("KEEP_ALIVE"));

    // Detached recovery remains available through the top-bar indicator.
    draw(&mut app, &mut terminal);
    let indicator = app
        .hits
        .detached_indicator
        .expect("detached indicator drawn in the header");
    mouse(&mut app, MouseButton::Left, indicator.x, indicator.y);
    assert!(app.detached_menu.is_some());
    draw(&mut app, &mut terminal);
    let (menu, _) = app.hits.detached_menu.expect("detached picker drawn");
    mouse(&mut app, MouseButton::Left, menu.x + 2, menu.y + 1);

    assert!(app.detached_terminals().is_empty());
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(screen(&app, shell).contains("KEEP_ALIVE"));
}

#[test]
fn shared_terminal_still_visible_in_another_tab_replaces_without_confirmation() {
    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let pane = app.win.layout.focus();
    let other_pane = app
        .win
        .layout
        .panes(Rect::default())
        .into_iter()
        .map(|pane| pane.id)
        .find(|&id| id != pane)
        .expect("second pane");
    let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
    let shell = app.insert_shared_shell(tab);
    wait_quiet(&mut app, shell);
    assert!(app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .any(|tab| tab.kind() == TabKind::Shell(shell)));
    assert!(app
        .win
        .tab_strip(other_pane)
        .unwrap()
        .tabs()
        .iter()
        .any(|tab| tab.kind() == TabKind::Shell(shell)));
    let count_before = app.win.tab_strip(pane).unwrap().tabs().len();
    let mut terminal = Terminal::new(TestBackend::new(140, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('7'));
    assert!(app.note_menu.is_some());
    key(&mut app, KeyCode::Enter); // New note

    assert!(
        app.pending_terminal_replace.is_none(),
        "a shared terminal still visible elsewhere needs no confirmation"
    );
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), count_before);
    assert!(!strip
        .tabs()
        .iter()
        .any(|tab| tab.kind() == TabKind::Shell(shell)));
    assert!(app
        .win
        .tab_strip(other_pane)
        .unwrap()
        .tabs()
        .iter()
        .any(|tab| tab.kind() == TabKind::Shell(shell)));
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn exited_terminal_replaces_without_confirmation() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let (_, shell) = open_shell(&mut app);
    run_in(&mut app, pane, shell, "exit");
    wait_exited(&mut app, shell);
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('2')); // Details

    assert!(app.pending_terminal_replace.is_none());
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 1);
    assert_eq!(strip.tabs()[0].kind(), TabKind::Detail);
    assert_ne!(strip.tabs()[0].id(), shell_tab);
    assert!(
        !app.ws.shells.contains_key(&shell),
        "replacing the final exited placement releases its resource"
    );
    assert!(
        app.detached_terminals().is_empty(),
        "no detached entry for a replaced exited terminal"
    );
}

#[test]
fn stale_original_tab_preserves_terminal_and_reports_reason() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let (_, shell) = open_shell(&mut app);
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('7'));
    key(&mut app, KeyCode::Enter); // New note
    assert!(app.pending_terminal_replace.is_some());

    // The original tab disappears before the user confirms.
    app.remove_tab(pane, shell_tab);
    key(&mut app, KeyCode::Left); // Cancel -> Keep running
    key(&mut app, KeyCode::Enter);

    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert_eq!(app.detached_terminals(), [shell]);
    assert!(app.win.notepads.is_empty());
    assert!(
        app.feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("no longer available")),
        "{:?}",
        app.feedback
    );
}

#[test]
fn stale_replacement_destination_preserves_terminal_and_reports_reason() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let (_, shell) = open_shell(&mut app);
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('4')); // Request/System
    assert!(app.pending_terminal_replace.is_some());

    // The intended destination becomes occupied while the popup is open.
    app.set_kind_in(pane, Kind::System);
    key(&mut app, KeyCode::Left); // Cancel -> Keep running
    key(&mut app, KeyCode::Enter);

    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.win.tab_strip(pane).unwrap().contains(shell_tab));
    assert!(app.detached_terminals().is_empty());
    assert!(
        app.feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("already open")),
        "{:?}",
        app.feedback
    );
}

#[test]
fn stale_saved_note_destination_preserves_terminal_and_defers_loading() {
    let dir = TestDir::new("terminal-replace-stale-note");
    let notes = dir.join("notes");
    let mut app = App::new();
    app.configure_notes_directory(notes.clone());
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let note_tab = app.add_notepad_tab(pane);
    app.handle_paste("saved body");
    ctrl(&mut app, 's');
    let id = app
        .win
        .notepads
        .get(&note_tab)
        .and_then(|doc| doc.note_id())
        .cloned()
        .expect("saved note id");
    empty_pane(&mut app, pane);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    key(&mut app, KeyCode::Char('7'));
    draw(&mut app, &mut terminal);
    let (_, _) = app.hits.note_menu.expect("note picker drawn");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert!(app.pending_terminal_replace.is_some());
    assert!(
        app.win.notepads.is_empty(),
        "the saved note is not loaded before confirmation"
    );

    std::fs::remove_file(notes.join(format!("{}.txt", id.as_str()))).unwrap();
    key(&mut app, KeyCode::Left); // Cancel -> Keep running
    key(&mut app, KeyCode::Enter);

    assert!(app.pending_terminal_replace.is_none());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.win.tab_strip(pane).unwrap().contains(shell_tab));
    assert!(app.win.notepads.is_empty());
    assert!(app.detached_terminals().is_empty());
    assert!(
        app.feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("no longer available")),
        "{:?}",
        app.feedback
    );
}

#[test]
fn nonterminal_and_same_terminal_replacement_do_not_prompt() {
    // Notepad replacement remains immediate.
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.set_kind_in(pane, Kind::Detail);
    let note_tab = app.add_notepad_tab(pane);
    let detail_tab = app.tab_id_for_kind(pane, Kind::Detail).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, note_tab);
    key(&mut app, KeyCode::Char('4')); // Request/System
    assert!(app.pending_terminal_replace.is_none());
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 2);
    assert_eq!(strip.tabs()[0].id(), detail_tab);
    assert_eq!(strip.tabs()[1].kind(), TabKind::System);

    // Session replacement remains immediate and cleans up its view.
    let mut session_app = App::new();
    let session_pane = session_app.win.layout.focus();
    empty_pane(&mut session_app, session_pane);
    session_app.set_kind_in(session_pane, Kind::Wall);
    let session = session_app.current_session_id();
    let view = session_app
        .session_view(session_pane)
        .expect("session view");
    let session_tab = session_app
        .tab_id_for_kind(session_pane, Kind::Wall)
        .unwrap();
    let mut session_terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(
        &mut session_app,
        &mut session_terminal,
        session_pane,
        session_tab,
    );
    key(&mut session_app, KeyCode::Char('4'));
    assert!(session_app.pending_terminal_replace.is_none());
    let strip = session_app.win.tab_strip(session_pane).unwrap();
    assert_eq!(strip.tabs().len(), 1);
    assert_eq!(strip.tabs()[0].kind(), TabKind::System);
    assert!(!session_app.win.views.contains(view));
    assert!(session_app.ws.get(session).is_some());

    // Selecting the same terminal activates it without prompting or replacing.
    let mut shell_app = App::new();
    let shell_pane = shell_app.win.layout.focus();
    empty_pane(&mut shell_app, shell_pane);
    let (_, shell) = open_shell(&mut shell_app);
    let shell_tab = shell_app
        .tab_id_for_kind(shell_pane, Kind::Shell(shell))
        .unwrap();
    let path = shell_app.ws.shells[&shell].shell_path().to_path_buf();
    let options = shell_app.ws.shells[&shell].options().clone();
    let mut shell_terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_shell(&mut shell_app, &mut shell_terminal, shell_pane, shell);
    shell_app
        .replace_clicked_with_shell(&path, &options)
        .unwrap();
    assert!(shell_app.pending_terminal_replace.is_none());
    assert_eq!(shell_app.ws.shells.len(), 1);
    let strip = shell_app.win.tab_strip(shell_pane).unwrap();
    assert_eq!(strip.tabs().len(), 1);
    assert_eq!(strip.tabs()[0].id(), shell_tab);
    assert_eq!(strip.tabs()[0].kind(), TabKind::Shell(shell));
    assert!(shell_app.tab_menu.is_none());
}

#[test]
fn shell_destination_is_not_spawned_until_confirmation() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let (_, shell) = open_shell(&mut app);
    let shell_tab = app.tab_id_for_kind(pane, Kind::Shell(shell)).unwrap();
    let path = app.ws.shells[&shell].shell_path().to_path_buf();
    let options = crate::pty::ShellOptions {
        title: Some("Replacement shell".into()),
        ..Default::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();

    right_click_shell(&mut app, &mut terminal, pane, shell);
    app.replace_clicked_with_shell(&path, &options).unwrap();
    assert!(app.pending_terminal_replace.is_some());
    assert_eq!(
        app.ws.shells.len(),
        1,
        "no replacement shell before confirm"
    );
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 1);
    assert!(app.win.tab_strip(pane).unwrap().contains(shell_tab));

    // Esc cancels the shell destination without spawning or replacing.
    key(&mut app, KeyCode::Esc);
    assert!(app.pending_terminal_replace.is_none());
    assert_eq!(app.ws.shells.len(), 1);
    assert!(app.win.tab_strip(pane).unwrap().contains(shell_tab));

    // Reopen and keep the original running while the replacement shell spawns.
    right_click_shell(&mut app, &mut terminal, pane, shell);
    app.replace_clicked_with_shell(&path, &options).unwrap();
    assert!(app.pending_terminal_replace.is_some());
    key(&mut app, KeyCode::Left); // Cancel -> Keep running
    key(&mut app, KeyCode::Enter);
    assert!(app.pending_terminal_replace.is_none());
    assert_eq!(app.ws.shells.len(), 2);
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert_eq!(app.detached_terminals(), [shell]);
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 1);
    let TabKind::Shell(replacement) = strip.tabs()[0].kind() else {
        panic!("replacement tab should be a terminal");
    };
    assert_ne!(replacement, shell);
    assert!(app.ws.shells.contains_key(&replacement));
}
