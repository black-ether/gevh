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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellFlavor {
    Posix,
    Cmd,
    PowerShell,
}

fn flavor(app: &App, shell: ShellId) -> ShellFlavor {
    match app.ws.shells[&shell].title() {
        "cmd" => ShellFlavor::Cmd,
        "powershell" | "pwsh" => ShellFlavor::PowerShell,
        _ => ShellFlavor::Posix,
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

fn shell_tabs_in(app: &App, pane: crate::bsp::PaneId) -> Vec<ShellId> {
    app.win
        .tab_strip(pane)
        .into_iter()
        .flat_map(|strip| strip.tabs().iter())
        .filter_map(|tab| match tab.kind() {
            TabKind::Shell(shell) => Some(shell),
            _ => None,
        })
        .collect()
}

fn placement_of(app: &mut App, shell: ShellId) -> crate::TerminalPlacement {
    app.list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == shell)
        .unwrap_or_else(|| panic!("terminal {shell} missing from list"))
        .placement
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

    let (history_command, history_marker) = match flavor(&app, shell) {
        ShellFlavor::Posix => ("seq 1 40", "40"),
        ShellFlavor::Cmd => ("for /L %i in (1,1,40) do @echo HISTORY_%i", "HISTORY_40"),
        ShellFlavor::PowerShell => ("1..40 | ForEach-Object { 'HISTORY_' + $_ }", "HISTORY_40"),
    };
    run_in(&mut app, pane, shell, history_command);
    wait_for(&mut app, shell, history_marker);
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
fn preset_switches_reuse_live_shells_while_direct_restore_and_restart_stay_fresh() {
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
    assert!(app.detached_terminals().is_empty());
    assert!(!app.tab_is_open(pane, Kind::Shell(old)));
    assert_eq!(app.win.shell_placement_count(old), 1);
    assert!(!app.ws.shells.get_mut(&old).unwrap().exited());
    assert!(screen(&app, old).contains("OLD_SESSION_OUTPUT"));
    let detached_layout = app.current_layout_preferences();
    assert!(
        !detached_layout.contains("terminal"),
        "a hidden layout terminal is not written into the active layout"
    );
    let mut plain = App::new();
    plain.restore_layout(&detached_layout).unwrap();
    plain.open_restored_terminals();
    assert!(plain.ws.shells.is_empty());
    assert!(plain.detached_terminals().is_empty());

    // Returning to the preset restores the same live process and tab.
    app.choose_layout(4);
    assert!(app.detached_terminals().is_empty());
    assert!(app.tab_is_open(pane, Kind::Shell(old)));
    assert_eq!(app.kind_in(pane), Kind::Shell(old));
    assert_eq!(app.ws.shells.keys().copied().collect::<Vec<_>>(), [old]);
    assert!(screen(&app, old).contains("OLD_SESSION_OUTPUT"));
    assert_eq!(app.current_layout_preferences(), saved);

    // A direct layout restore (file reload) still spawns fresh slots and
    // turns the displaced live shell into a genuinely detached resource.
    app.restore_layout(&saved).unwrap();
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

    // Fresh application startup from the persisted layout creates its own
    // fresh shell and has no share of either earlier live resource.
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    let fresh_ids: Vec<ShellId> = reopened.ws.shells.keys().copied().collect();
    assert_eq!(fresh_ids.len(), 1);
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
    let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    draw(&mut app, &mut terminal);
    let menu = rendered(&terminal);
    assert!(!menu.contains("Detached ("), "{menu}");
    assert!(!menu.contains("d Detach"), "{menu}");
    assert!(!menu.contains("n Notes"), "{menu}");

    // The minimal recovery path remains available from the keyboard picker.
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

    // Detachment still occurs through lifecycle actions (here the test helper),
    // and the recovery picker can dismiss/terminate the detached entry.
    assert!(app.detach_active_terminal(pane));
    assert_eq!(app.detached_terminals(), [shell]);
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));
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
fn header_indicator_mouse_paths_attach_and_dismiss_detached_terminals() {
    let mut app = App::new();
    let (pane, first) = open_shell(&mut app);
    assert!(app.detach_active_terminal(pane));
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let second = app.focused_shell_id();
    wait_quiet(&mut app, second);
    assert!(app.detach_active_terminal(pane));
    assert_eq!(app.detached_terminals(), [first, second]);

    let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
    draw(&mut app, &mut terminal);
    let indicator = app
        .hits
        .detached_indicator
        .expect("detached indicator drawn in the header");
    mouse_click(&mut app, MouseButton::Left, indicator.x, indicator.y);
    assert!(app.detached_menu.is_some());
    draw(&mut app, &mut terminal);
    let (menu, _) = app.hits.detached_menu.unwrap();
    mouse_click(&mut app, MouseButton::Left, menu.x + 2, menu.y + 1);
    assert!(app.tab_is_open(pane, Kind::Shell(first)));
    assert_eq!(app.detached_terminals(), [second]);
    assert!(app.tab_menu.is_none());

    draw(&mut app, &mut terminal);
    let indicator = app
        .hits
        .detached_indicator
        .expect("indicator remains drawn");
    mouse_click(&mut app, MouseButton::Left, indicator.x, indicator.y);
    draw(&mut app, &mut terminal);
    let (menu, _) = app.hits.detached_menu.unwrap();
    mouse_click(&mut app, MouseButton::Left, menu.right() - 2, menu.y + 1);
    assert!(app.detached_terminals().is_empty());
    assert!(!app.ws.shells.contains_key(&second));
    assert!(app.ws.shells.contains_key(&first));
    assert!(app.tab_is_open(pane, Kind::Shell(first)));
}

#[test]
fn repeated_layout_switches_preserve_live_tabs_activity_identity_and_placement() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let first = app.focused_shell_id();
    wait_quiet(&mut app, first);
    app.rename_shell(first, Some("Alpha Build".into())).unwrap();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let second = app.focused_shell_id();
    wait_quiet(&mut app, second);
    app.rename_shell(second, Some("Alpha Logs".into())).unwrap();
    app.set_kind_in(pane, Kind::Shell(first));
    let alpha_body = app.current_layout_preferences();
    app.layout_presets
        .push(("Alpha".to_owned(), alpha_body.clone()));

    let delayed = match flavor(&app, first) {
        ShellFlavor::Posix => "sleep 0.4; echo ALPHA_INACTIVE_DONE",
        ShellFlavor::Cmd => "ping -n 2 127.0.0.1 >nul & echo ALPHA_INACTIVE_DONE",
        ShellFlavor::PowerShell => {
            "Start-Sleep -Milliseconds 400; Write-Output ALPHA_INACTIVE_DONE"
        }
    };
    run_in(&mut app, pane, first, delayed);

    // Leaving the layout hides its live terminals instead of detaching them.
    app.choose_layout(0);
    assert!(app.detached_terminals().is_empty());
    assert!(shell_tabs_in(&app, pane).is_empty());
    for shell in [first, second] {
        assert_eq!(
            placement_of(&mut app, shell),
            crate::TerminalPlacement::Attached { placements: 1 }
        );
        assert!(app.ws.shells.contains_key(&shell));
        assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    }
    wait_for(&mut app, first, "ALPHA_INACTIVE_DONE");

    // Build a second live layout while the first is hidden.
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let beta = app.focused_shell_id();
    wait_quiet(&mut app, beta);
    app.rename_shell(beta, Some("Beta Shell".into())).unwrap();
    let beta_body = app.current_layout_preferences();
    app.layout_presets
        .push(("Beta".to_owned(), beta_body.clone()));
    let all_ids = vec![first, second, beta];

    app.choose_layout(4);
    assert_eq!(shell_tabs_in(&app, pane), [first, second]);
    assert_eq!(app.kind(), Kind::Shell(first));
    assert_eq!(app.terminal_title(first).as_deref(), Some("Alpha Build"));
    assert_eq!(app.terminal_title(second).as_deref(), Some("Alpha Logs"));
    assert!(screen(&app, first).contains("ALPHA_INACTIVE_DONE"));
    assert_eq!(app.ws.shells.keys().copied().collect::<Vec<_>>(), all_ids);
    assert!(app.detached_terminals().is_empty());
    assert_eq!(
        placement_of(&mut app, first),
        crate::TerminalPlacement::Attached { placements: 1 }
    );
    assert_eq!(
        placement_of(&mut app, second),
        crate::TerminalPlacement::Attached { placements: 1 }
    );
    assert_eq!(
        placement_of(&mut app, beta),
        crate::TerminalPlacement::Attached { placements: 1 }
    );
    run_in(&mut app, pane, first, "echo ALPHA_ACTIVE_AGAIN");
    wait_for(&mut app, first, "ALPHA_ACTIVE_AGAIN");

    for cycle in 0..2 {
        app.choose_layout(5);
        assert_eq!(shell_tabs_in(&app, pane), [beta], "cycle {cycle}");
        assert_eq!(app.kind(), Kind::Shell(beta), "cycle {cycle}");
        assert_eq!(
            app.terminal_title(beta).as_deref(),
            Some("Beta Shell"),
            "cycle {cycle}"
        );
        assert_eq!(
            app.ws.shells.keys().copied().collect::<Vec<_>>(),
            all_ids,
            "cycle {cycle}: switch must not terminate, duplicate or recreate"
        );
        assert!(app.detached_terminals().is_empty(), "cycle {cycle}");
        for shell in [first, second, beta] {
            assert_eq!(
                placement_of(&mut app, shell),
                crate::TerminalPlacement::Attached { placements: 1 },
                "cycle {cycle} shell {shell}"
            );
        }
        assert!(screen(&app, first).contains("ALPHA_ACTIVE_AGAIN"));

        app.choose_layout(4);
        assert_eq!(shell_tabs_in(&app, pane), [first, second], "cycle {cycle}");
        assert_eq!(app.kind(), Kind::Shell(first), "cycle {cycle}");
        assert_eq!(
            app.terminal_title(first).as_deref(),
            Some("Alpha Build"),
            "cycle {cycle}"
        );
        assert_eq!(
            app.terminal_title(second).as_deref(),
            Some("Alpha Logs"),
            "cycle {cycle}"
        );
        assert_eq!(
            app.ws.shells.keys().copied().collect::<Vec<_>>(),
            all_ids,
            "cycle {cycle}"
        );
        assert!(screen(&app, first).contains("ALPHA_INACTIVE_DONE"));
        assert!(app.detached_terminals().is_empty(), "cycle {cycle}");
    }

    // Disk persistence keeps only the active layout/presets and fresh startup
    // spawns fresh processes; hidden live layouts are never persisted.
    app.choose_layout(5);
    let persisted = app.layout_preferences();
    assert_eq!(app.current_layout_preferences(), beta_body);
    let mut reopened = App::new();
    reopened.restore_layout(&persisted).unwrap();
    reopened.open_restored_terminals();
    assert_eq!(reopened.current_layout_preferences(), beta_body);
    assert_eq!(reopened.layout_presets.len(), 2);
    assert_eq!(reopened.ws.shells.len(), 1);
    let fresh = reopened.ws.shells.keys().copied().next().unwrap();
    assert_eq!(shell_tabs_in(&reopened, pane), [fresh]);
    assert!(reopened.detached_terminals().is_empty());
}

#[test]
fn closing_a_restored_terminal_terminates_it_and_does_not_resurrect_it() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    app.rename_shell(shell, Some("Closable".into())).unwrap();
    let saved = app.current_layout_preferences();
    app.layout_presets
        .push(("Closable".to_owned(), saved.clone()));

    app.choose_layout(0);
    assert!(app.detached_terminals().is_empty());
    app.choose_layout(4);
    assert_eq!(shell_tabs_in(&app, pane), [shell]);
    assert_eq!(app.kind(), Kind::Shell(shell));

    // Closing the restored Terminal tab follows the existing closure policy:
    // its final placement terminates the process.
    app.close_focused_tab();
    assert!(!app.ws.shells.contains_key(&shell));
    assert!(app.ws.missing_shells.is_empty());
    assert!(app.win.pending_shells.is_empty());
    assert!(app.detached_terminals().is_empty());
    assert!(!app.tab_is_open(pane, Kind::Shell(shell)));

    // Returning to the layout again restores the surviving tabs but never
    // resurrects the closed terminal or invents a replacement process.
    app.choose_layout(0);
    app.choose_layout(4);
    assert!(app.ws.shells.is_empty());
    assert!(app.win.pending_shells.is_empty());
    assert!(shell_tabs_in(&app, pane).is_empty());
    assert!(app.detached_terminals().is_empty());
    assert_eq!(app.ws.missing_shells.len(), 0);
}

#[test]
fn removed_preset_releases_its_hidden_terminals_to_detached_recovery() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    let saved = app.current_layout_preferences();
    app.layout_presets
        .push(("Removed".to_owned(), saved.clone()));

    app.choose_layout(0);
    assert!(app.detached_terminals().is_empty());
    assert_eq!(
        placement_of(&mut app, shell),
        crate::TerminalPlacement::Attached { placements: 1 }
    );
    assert!(app.ws.shells.contains_key(&shell));

    // The preset definition disappears; its hidden layout must not keep an
    // orphaned placement alive. The process becomes a genuinely detached
    // resource and remains recoverable through the existing attach path.
    app.layout_presets.clear();
    app.choose_layout(0);
    assert_eq!(app.detached_terminals(), [shell]);
    assert_eq!(
        placement_of(&mut app, shell),
        crate::TerminalPlacement::Detached
    );
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(app.attach_terminal(shell));
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    assert!(app.detached_terminals().is_empty());
}

#[test]
fn shared_restored_terminals_keep_one_resource_and_placement_relationships() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let b = app.win.layout.focus();
    let owned_b = app.focused_shell_id();
    wait_quiet(&mut app, owned_b);
    app.win.layout.set_focus(a);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let owned_a = app.focused_shell_id();
    wait_quiet(&mut app, owned_a);
    let shared = {
        let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
        app.insert_shared_shell(tab)
    };
    wait_quiet(&mut app, shared);
    app.rename_shell(shared, Some("Shared Name".into())).unwrap();
    assert_eq!(shell_tabs_in(&app, a), [owned_a, shared]);
    assert_eq!(shell_tabs_in(&app, b), [owned_b, shared]);
    assert_eq!(app.terminal_title(shared).as_deref(), Some("Shared Name"));
    app.set_kind_in(a, Kind::Shell(owned_a));
    app.set_kind_in(b, Kind::Detail);
    let saved = app.current_layout_preferences();
    app.layout_presets
        .push(("Shared".to_owned(), saved.clone()));

    app.choose_layout(0);
    assert!(app.ws.is_shared(shared));
    assert!(app.ws.shells.contains_key(&shared));
    assert_eq!(shell_tabs_in(&app, 0), [shared]);
    assert!(app.detached_terminals().is_empty());
    assert_eq!(
        placement_of(&mut app, owned_a),
        crate::TerminalPlacement::Attached { placements: 1 }
    );
    assert_eq!(
        placement_of(&mut app, owned_b),
        crate::TerminalPlacement::Attached { placements: 1 }
    );

    app.choose_layout(4);
    assert_eq!(
        app.ws.shells.keys().copied().collect::<Vec<_>>(),
        [owned_b, owned_a, shared]
    );
    assert_eq!(shell_tabs_in(&app, a), [owned_a, shared]);
    assert_eq!(shell_tabs_in(&app, b), [owned_b, shared]);
    assert!(app.ws.is_shared(shared));
    assert_eq!(app.terminal_title(shared).as_deref(), Some("Shared Name"));
    assert_eq!(app.kind_in(a), Kind::Shell(owned_a));
    assert_eq!(app.kind_in(b), Kind::Detail);
    // Two active pane placements plus the preserved placement in the
    // inactive built-in layout.
    assert_eq!(
        placement_of(&mut app, shared),
        crate::TerminalPlacement::Attached { placements: 3 }
    );
    assert!(app.detached_terminals().is_empty());

    // Closing one restored shared placement follows the existing policy: the
    // survivor keeps the terminal alive.
    let shared_tab = app
        .tab_id_for_kind(a, Kind::Shell(shared))
        .expect("shared tab in pane A");
    let target = app.win.tab_strip(a).unwrap().tab(shared_tab).unwrap();
    app.close_tab_confirmed(a, target);
    assert!(app.ws.shells.contains_key(&shared));
    assert!(!app.tab_is_open(a, Kind::Shell(shared)));
    assert!(app.tab_is_open(b, Kind::Shell(shared)));
    assert!(app.detached_terminals().is_empty());
    assert_eq!(shell_tabs_in(&app, b), [owned_b, shared]);
    assert_ne!(app.current_layout_preferences(), saved);
}

#[test]
fn application_exit_terminates_detached_processes() {
    let dir = crate::temp::TestDir::new("detached-exit");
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
