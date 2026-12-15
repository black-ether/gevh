//! Terminal detachment and recovery regressions (L4.1d.2).
//!
//! Detached status is derived from the absence of an explicit `TabKind::Shell`
//! placement; these tests use real PTYs to prove processes survive presentation
//! removal and that recovery preserves identity, output and monitoring.

use super::*;
use crate::pty::PtyTab;
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};
use std::time::{Duration, Instant};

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

fn flavor(app: &App, shell: ShellId) -> &'static str {
    match app.ws.shells[&shell].title() {
        "cmd" | "powershell" | "pwsh" => "cmd",
        _ => "posix",
    }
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
        assert!(
            Instant::now() < deadline,
            "the shell never settled:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn pump_until(app: &mut App, mut ready: impl FnMut(&App) -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        if ready(app) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for(app: &mut App, shell: ShellId, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        if screen(app, shell).lines().any(|line| line.trim() == needle) {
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

fn type_keys(tab: &mut PtyTab, command: &str) {
    // A leading space absorbs the occasional first-byte loss while ConPTY's
    // first input handshake completes and is otherwise ignored by the shell.
    for ch in format!(" {command}").chars() {
        tab.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    tab.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
}

fn run_in(app: &mut App, pane: crate::bsp::PaneId, shell: ShellId, command: &str) {
    app.set_kind_in(pane, Kind::Shell(shell));
    app.win.layout.set_focus(pane);
    for ch in format!(" {command}").chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), 10);
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
}

fn open_shell(app: &mut App) -> (crate::bsp::PaneId, ShellId) {
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(app, shell);
    (pane, shell)
}

fn draw(app: &mut App, terminal: &mut Terminal<TestBackend>) {
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
}

fn rendered(terminal: &Terminal<TestBackend>) -> String {
    terminal.backend().to_string()
}

fn mouse_click(app: &mut App, button: MouseButton, x: u16, y: u16) {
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

#[test]
fn process_and_output_survive_detachment_and_reattachment_recovers_the_terminal() {
    let mut app = App::new();
    let (pane, shell) = open_shell(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    draw(&mut app, &mut terminal);
    let dimensions = app.ws.shells[&shell].dimensions();

    let posix = flavor(&app, shell) == "posix";
    let history_command = if posix {
        "seq 1 40"
    } else {
        "for /L %i in (1,1,40) do @echo HISTORY_%i"
    };
    run_in(&mut app, pane, shell, history_command);
    wait_for(&mut app, shell, if posix { "40" } else { "HISTORY_40" });
    let history_before = app.ws.shells[&shell].screen_snapshot().history;
    assert!(history_before > 0, "the test needs available scrollback");
    run_in(&mut app, pane, shell, "echo BEFORE_DETACH");
    wait_for(&mut app, shell, "BEFORE_DETACH");

    assert!(app.detach_active_terminal(pane));
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));
    assert_eq!(app.detached_terminals(), [shell]);
    assert_eq!(app.detached_count(), 1);
    assert_eq!(app.detached_running_count(), 1);
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());

    // The detached process still accepts input and the emulator still processes
    // its output without any presentation being drawn.
    {
        let tab = app.ws.shells.get_mut(&shell).unwrap();
        type_keys(tab, "echo AFTER_DETACH");
    }
    pump_until(
        &mut app,
        |app| screen(app, shell).contains("AFTER_DETACH"),
        "detached terminal stopped processing output",
    );
    assert_eq!(
        app.ws.shells[&shell].dimensions(),
        dimensions,
        "a detached terminal keeps its last effective dimensions"
    );
    draw(&mut app, &mut terminal);
    assert_eq!(
        app.ws.shells[&shell].dimensions(),
        dimensions,
        "drawing the workspace never resizes a detached terminal"
    );
    assert!(app.detached_terminals() == [shell]);

    assert!(app.attach_terminal(shell));
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert_eq!(app.kind(), Kind::Shell(shell));
    assert!(app.detached_terminals().is_empty());
    assert_eq!(app.ws.shells[&shell].dimensions(), dimensions);
    draw(&mut app, &mut terminal);
    let text = screen(&app, shell);
    assert!(text.contains("BEFORE_DETACH"));
    assert!(text.contains("AFTER_DETACH"));
    let history_after = app.ws.shells[&shell].screen_snapshot().history;
    assert!(
        history_after >= history_before,
        "available scrollback survived detachment and reattachment"
    );
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
}

#[test]
fn panel_closure_detaches_every_terminal_in_the_panel() {
    let mut app = App::new();
    let home = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let pane = app.win.layout.focus();
    let first = app.focused_shell_id();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let second = app.focused_shell_id();
    assert_ne!(first, second);
    wait_quiet(&mut app, first);
    wait_quiet(&mut app, second);
    run_in(&mut app, pane, first, "echo FIRST_ALIVE");
    run_in(&mut app, pane, second, "echo SECOND_ALIVE");
    wait_for(&mut app, first, "FIRST_ALIVE");
    wait_for(&mut app, second, "SECOND_ALIVE");

    app.win.layout.set_focus(pane);
    app.close_focused_pane();
    assert_eq!(app.win.layout.pane_count(), 1);
    assert_eq!(app.win.layout.focus(), home);
    assert_eq!(app.detached_terminals(), [first, second]);
    for shell in [first, second] {
        assert!(app.ws.shells.contains_key(&shell));
        assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
        assert!(screen(&app, shell).contains(if shell == first {
            "FIRST_ALIVE"
        } else {
            "SECOND_ALIVE"
        }));
    }
    assert!(!app.tab_is_open(home, Kind::Shell(first)));
    assert!(!app.tab_is_open(home, Kind::Shell(second)));

    assert!(app.attach_terminal(first));
    assert!(app.tab_is_open(home, Kind::Shell(first)));
    assert_eq!(app.kind(), Kind::Shell(first));
    assert_eq!(app.detached_terminals(), [second]);
    assert!(screen(&app, first).contains("FIRST_ALIVE"));
    assert!(app.attach_terminal(second));
    assert!(app.tab_is_open(home, Kind::Shell(second)));
    assert_eq!(app.kind(), Kind::Shell(second));
    assert!(app.detached_terminals().is_empty());
    assert!(app.ws.shells.contains_key(&first));
    assert!(app.ws.shells.contains_key(&second));
}

#[test]
fn layout_replacement_detaches_old_processes_and_spawns_fresh_slots() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let old = app.focused_shell_id();
    wait_quiet(&mut app, old);
    run_in(&mut app, pane, old, "echo OLD_SESSION_OUTPUT");
    wait_for(&mut app, old, "OLD_SESSION_OUTPUT");
    let saved = app.layout_preferences();
    assert!(saved.contains("terminal"));
    app.layout_presets.push(("Keep".to_owned(), saved.clone()));

    app.choose_layout(0);
    assert_eq!(app.detached_terminals(), [old]);
    assert!(!app.tab_is_open(pane, Kind::Shell(old)));
    assert!(!app.ws.shells.get_mut(&old).unwrap().exited());
    assert!(screen(&app, old).contains("OLD_SESSION_OUTPUT"));
    let detached_layout = app.current_layout_preferences();
    assert!(
        !detached_layout.contains("terminal"),
        "a detached process is not written into the layout"
    );
    let mut plain = App::new();
    plain.restore_layout(&detached_layout).unwrap();
    plain.open_restored_terminals();
    assert!(plain.ws.shells.is_empty());
    assert!(plain.detached_terminals().is_empty());

    app.restore_layout(&saved).unwrap();
    // Reserved restoration slots are tab placements with no resource yet:
    // they are not detached terminals and the old process is not reused.
    assert_eq!(app.detached_terminals(), [old]);
    let pending: Vec<ShellId> = app.win.pending_shells.keys().copied().collect();
    assert_eq!(pending.len(), 1);
    let reserved = pending[0];
    assert!(reserved > old);
    assert!(!app.ws.shells.contains_key(&reserved));
    assert!(app.tab_is_open(pane, Kind::Shell(reserved)));
    assert!(!app.tab_is_open(pane, Kind::Shell(old)));

    app.open_restored_terminals();
    assert!(app.win.pending_shells.is_empty());
    assert!(app.ws.shells.contains_key(&reserved));
    assert_eq!(app.detached_terminals(), [old]);
    assert_eq!(app.kind_in(pane), Kind::Shell(reserved));
    assert!(!app.ws.shells.get_mut(&reserved).unwrap().exited());
    assert!(!app.ws.shells.get_mut(&old).unwrap().exited());
    wait_quiet(&mut app, reserved);
    assert!(
        !screen(&app, reserved).contains("OLD_SESSION_OUTPUT"),
        "the restored slot is a fresh process, not the detached terminal"
    );

    // Applying the preset detaches the now-displaced fresh terminal and spawns
    // another fresh process for its saved slot.
    let body = app.layout_preferences();
    app.layout_presets.push(("Body".to_owned(), body));
    app.choose_layout(4);
    assert!(app.detached_terminals().contains(&reserved));
    assert!(app.ws.shells.contains_key(&old));
    assert_eq!(app.pane_terminals(pane).len(), 1);
    assert_ne!(app.pane_terminals(pane), [reserved]);

    // Detaching does not persist the process description: a new application
    // built from the saved layout starts only its own fresh slot and has no
    // share of the detached resource.
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    let fresh_ids: Vec<ShellId> = reopened.ws.shells.keys().copied().collect();
    assert_eq!(fresh_ids.len(), 1);
    assert!(reopened.ws.shells.contains_key(&fresh_ids[0]));
    assert!(reopened.tab_is_open(pane, Kind::Shell(fresh_ids[0])));
    assert!(reopened.detached_terminals().is_empty());
    assert_eq!(reopened.layout_preferences(), saved);
}

#[test]
fn invalid_layouts_leave_attached_and_detached_resources_unchanged() {
    let mut app = App::new();
    let attached_pane = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let detached_pane = app.win.layout.focus();
    let detached = app.focused_shell_id();
    app.win.layout.set_focus(attached_pane);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let attached = app.focused_shell_id();
    wait_quiet(&mut app, attached);
    wait_quiet(&mut app, detached);
    assert!(app.detach_active_terminal(detached_pane));
    app.win.layout.set_focus(attached_pane);
    assert_eq!(app.detached_terminals(), [detached]);

    let saved = app.layout_preferences();
    let keys: Vec<ShellId> = app.ws.shells.keys().copied().collect();
    let pending = app.win.pending_shells.len();
    assert!(app.restore_layout(&format!("{saved}invalid\n")).is_none());
    assert!(app
        .restore_layout(&format!("{saved}\n[preset Bad]\ninvalid\n"))
        .is_none());

    assert_eq!(app.layout_preferences(), saved);
    assert_eq!(app.ws.shells.keys().copied().collect::<Vec<_>>(), keys);
    assert_eq!(app.win.pending_shells.len(), pending);
    assert_eq!(app.detached_terminals(), [detached]);
    assert!(app.tab_is_open(attached_pane, Kind::Shell(attached)));
    assert!(!app.tab_is_open(attached_pane, Kind::Shell(detached)));
    assert!(!app.ws.shells.get_mut(&attached).unwrap().exited());
    assert!(!app.ws.shells.get_mut(&detached).unwrap().exited());
}

#[test]
fn explicit_termination_removes_only_the_target_terminal() {
    let mut app = App::new();
    let (pane, attached) = open_shell(&mut app);
    app.split_focused(crate::bsp::Dir::Horizontal);
    let other_pane = app.win.layout.focus();
    let target = app.focused_shell_id();
    wait_quiet(&mut app, target);
    app.win.layout.set_focus(other_pane);
    app.close_focused_pane();
    assert_eq!(app.win.layout.focus(), pane);
    assert_eq!(app.detached_terminals(), [target]);

    app.terminate_terminal(target);
    assert!(!app.ws.shells.contains_key(&target));
    assert!(app.ws.shells.contains_key(&attached));
    assert!(!app.ws.shells.get_mut(&attached).unwrap().exited());
    assert!(app.tab_is_open(pane, Kind::Shell(attached)));
    assert!(app.detached_terminals().is_empty());
    assert!(!app.attach_terminal(target));
}

#[test]
fn exited_output_is_retained_until_dismissed_and_reported_in_status_and_quit() {
    let mut app = App::new();
    let (pane, exited) = open_shell(&mut app);
    run_in(&mut app, pane, exited, "echo EXITED_RETAINS");
    wait_for(&mut app, exited, "EXITED_RETAINS");
    run_in(&mut app, pane, exited, "exit");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        if app.ws.shells.get_mut(&exited).is_some_and(PtyTab::exited) {
            break;
        }
        assert!(Instant::now() < deadline, "shell never exited");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(screen(&app, exited).contains("EXITED_RETAINS"));
    assert!(app.detach_active_terminal(pane));
    assert_eq!(app.detached_terminals(), [exited]);

    app.try_open_shell(&crate::shell::executable()).unwrap();
    let running = app.focused_shell_id();
    wait_quiet(&mut app, running);
    assert!(app.detach_active_terminal(pane));
    assert_eq!(app.detached_terminals(), [exited, running]);
    let entries = app.detached_terminal_entries();
    assert_eq!(entries[0].0, exited);
    assert_eq!(entries[0].2, "exited");
    assert_eq!(entries[1].0, running);
    assert_eq!(entries[1].2, "running");
    assert!(screen(&app, exited).contains("EXITED_RETAINS"));

    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    draw(&mut app, &mut terminal);
    let text = rendered(&terminal);
    assert!(text.contains("2 detached"), "header: {text}");
    app.confirm_quit = true;
    draw(&mut app, &mut terminal);
    let quit = rendered(&terminal);
    assert!(
        quit.contains("1 detached terminal running"),
        "quit confirmation: {quit}"
    );
    app.confirm_quit = false;

    assert!(app.attach_terminal(exited));
    assert_eq!(app.kind(), Kind::Shell(exited));
    assert!(screen(&app, exited).contains("EXITED_RETAINS"));
    app.terminate_terminal(exited);
    assert!(!app.ws.shells.contains_key(&exited));
    assert_eq!(app.detached_terminals(), [running]);
    assert!(app.ws.shells.contains_key(&running));
    assert!(!app.ws.shells.get_mut(&running).unwrap().exited());
    assert!(!app.attach_terminal(exited));
}

#[test]
fn tab_menu_lists_detached_terminals_and_attaches_and_dismisses() {
    let mut app = App::new();
    let (pane, shell) = open_shell(&mut app);
    let title = app.terminal_title(shell).unwrap();
    assert!(app.detach_active_terminal(pane));
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    draw(&mut app, &mut terminal);
    let menu = rendered(&terminal);
    assert!(menu.contains("Detached (1)"), "{menu}");
    assert!(menu.contains("d Detach"), "{menu}");

    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE), 10);
    assert!(app.detached_menu.is_some());
    draw(&mut app, &mut terminal);
    let list = rendered(&terminal);
    assert!(list.contains(&format!("#{shell}")), "{list}");
    assert!(list.contains(&title), "{list}");
    assert!(list.contains("running"), "{list}");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert_eq!(app.kind(), Kind::Shell(shell));
    assert!(app.detached_terminals().is_empty());
    assert!(app.tab_menu.is_none());
    assert!(app.detached_menu.is_none());

    // Explicit detach from the same tab menu.
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE), 10);
    assert_eq!(app.detached_terminals(), [shell]);
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.tab_menu.is_none());

    // Dismiss/terminate the selected detached entry with x.
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE), 10);
    assert!(app.detached_menu.is_some());
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE), 10);
    assert!(app.detached_terminals().is_empty());
    assert!(!app.ws.shells.contains_key(&shell));
    assert!(app.tab_menu.is_none());
    assert!(app.detached_menu.is_none());
}

#[test]
fn tab_menu_mouse_paths_attach_and_dismiss_detached_terminals() {
    let mut app = App::new();
    let (pane, first) = open_shell(&mut app);
    assert!(app.detach_active_terminal(pane));
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let second = app.focused_shell_id();
    wait_quiet(&mut app, second);
    assert!(app.detach_active_terminal(pane));
    assert_eq!(app.detached_terminals(), [first, second]);

    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    draw(&mut app, &mut terminal);
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|(_, owner, _)| *owner == pane)
        .unwrap()
        .2;
    mouse_click(&mut app, MouseButton::Right, tab.x, tab.y);
    draw(&mut app, &mut terminal);
    let popup = app.hits.tab_menu.unwrap();
    let types = app.tab_types().len();
    mouse_click(
        &mut app,
        MouseButton::Left,
        popup.x + 1,
        popup.y + types as u16 + 2,
    );
    assert!(app.detached_menu.is_some());
    draw(&mut app, &mut terminal);
    let (menu, _) = app.hits.detached_menu.unwrap();
    mouse_click(&mut app, MouseButton::Left, menu.x + 2, menu.y + 1);
    assert!(app.tab_is_open(pane, Kind::Shell(first)));
    assert_eq!(app.detached_terminals(), [second]);
    assert!(app.tab_menu.is_none());

    draw(&mut app, &mut terminal);
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|(id, owner, _)| {
            *owner == pane
                && app
                    .win
                    .tab_strip(pane)
                    .and_then(|strip| strip.tab(*id))
                    .is_some_and(|tab| tab.kind() == TabKind::Shell(first))
        })
        .unwrap()
        .2;
    mouse_click(&mut app, MouseButton::Right, tab.x, tab.y);
    draw(&mut app, &mut terminal);
    let popup = app.hits.tab_menu.unwrap();
    mouse_click(
        &mut app,
        MouseButton::Left,
        popup.x + 1,
        popup.y + types as u16 + 2,
    );
    draw(&mut app, &mut terminal);
    let (menu, _) = app.hits.detached_menu.unwrap();
    mouse_click(&mut app, MouseButton::Left, menu.right() - 2, menu.y + 1);
    assert!(app.detached_terminals().is_empty());
    assert!(!app.ws.shells.contains_key(&second));
    assert!(app.ws.shells.contains_key(&first));
    assert!(app.tab_is_open(pane, Kind::Shell(first)));

    // Explicit detach through the tab-menu row and the mouse.
    draw(&mut app, &mut terminal);
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|(_, owner, _)| *owner == pane)
        .unwrap()
        .2;
    mouse_click(&mut app, MouseButton::Right, tab.x, tab.y);
    draw(&mut app, &mut terminal);
    let popup = app.hits.tab_menu.unwrap();
    mouse_click(
        &mut app,
        MouseButton::Left,
        popup.x + 1,
        popup.y + types as u16 + 1,
    );
    assert_eq!(app.detached_terminals(), [first]);
    assert!(!app.tab_is_open(pane, Kind::Shell(first)));
    assert!(app.ws.shells.contains_key(&first));
}

#[test]
fn application_exit_terminates_detached_processes() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("gevh-detached-exit-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let marker_name = "alive.txt";
    let marker = dir.join(marker_name);
    let mut command = if cfg!(windows) {
        let mut command = portable_pty::CommandBuilder::new("cmd.exe");
        command.args([
            "/d",
            "/c",
            &format!("ping -n 2 127.0.0.1 >nul & echo alive>{marker_name}"),
        ]);
        command
    } else {
        let mut command = portable_pty::CommandBuilder::new("/bin/sh");
        command.args(["-c", &format!("sleep 1; echo alive > '{marker_name}'")]);
        command
    };
    command.cwd(&dir);
    let tab = crate::pty::PtyTab::spawn_command(
        80,
        24,
        std::path::Path::new(if cfg!(windows) { "cmd.exe" } else { "sh" }),
        command,
    )
    .unwrap();
    {
        let mut app = App::new();
        let pane = app.win.layout.focus();
        let shell = app.insert_shell(tab, pane);
        assert!(app.detach_terminal(pane, shell));
        assert_eq!(app.detached_terminals(), [shell]);
        assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
        drop(app);
    }
    std::thread::sleep(Duration::from_millis(1800));
    assert!(
        !marker.exists(),
        "a detached child outlived the application: {}",
        marker.display()
    );
    let _ = std::fs::remove_dir_all(dir);
}
