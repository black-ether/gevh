use super::*;
use pane::Kind;
use ratatui::backend::TestBackend;

fn open_shared_shell(app: &mut App) -> ShellId {
    #[cfg(windows)]
    let shell = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
    #[cfg(not(windows))]
    let shell = std::path::PathBuf::from("/bin/sh");
    attach_shared_shell(app, &shell)
}

/// How to talk to a shell: cmd.exe, PowerShell and POSIX shells spell these differently.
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

/// Types a command into `pane`'s terminal, exactly as a user would.
fn run_in(app: &mut App, pane: crate::bsp::PaneId, shell: ShellId, command: &str) {
    app.set_kind_in(pane, pane::Kind::Shell(shell));
    app.win.layout.set_focus(pane);
    app.handle_paste(command);
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
}

/// Waits until the shell has printed something and then gone quiet.
///
/// Input written while a child is still starting, or still handling an interrupt, is dropped by
/// ConPTY, so the tests type only once the terminal has settled.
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

/// Opens a terminal with Ctrl+R in the focused pane, as a user would.
fn terminal_in_focused(app: &mut App) -> ShellId {
    let pane = app.win.layout.focus();
    ctrl_r(app);
    let shell = app.focused_shell_id();
    assert!(open_shell_tabs(app, pane).contains(&shell));
    wait_quiet(app, shell);
    shell
}

/// Splits the focused pane, which hands the new pane a terminal of its own.
fn split_with_terminal(app: &mut App, dir: crate::bsp::Dir) -> (crate::bsp::PaneId, ShellId) {
    app.split_focused(dir);
    let pane = app.win.layout.focus();
    let shell = app.focused_shell_id();
    assert!(open_shell_tabs(app, pane).contains(&shell));
    wait_quiet(app, shell);
    (pane, shell)
}

#[test]
fn terminals_in_two_panes_keep_working_directory_and_environment_separate() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    let shell_a = terminal_in_focused(&mut app);
    let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
    assert_ne!(shell_a, shell_b);

    let dir_a = crate::temp::TestDir::new("own-a");
    let dir_b = crate::temp::TestDir::new("own-b");
    let path_a = dir_a.to_string_lossy().replace('\\', "/");
    let path_b = dir_b.to_string_lossy().replace('\\', "/");

    match flavor(&app, shell_a) {
        ShellFlavor::Posix => {
            run_in(&mut app, a, shell_a, &format!("cd \"{path_a}\""));
            run_in(&mut app, a, shell_a, "export GEVH_PANE_VAR=alpha");
            run_in(&mut app, a, shell_a, "echo PWD_A:$PWD");
            run_in(&mut app, a, shell_a, "echo ENV_A:$GEVH_PANE_VAR");
            run_in(&mut app, b, shell_b, &format!("cd \"{path_b}\""));
            run_in(&mut app, b, shell_b, "echo PWD_B:$PWD");
            run_in(&mut app, b, shell_b, "echo ENV_B:$GEVH_PANE_VAR");
        }
        ShellFlavor::Cmd => {
            run_in(&mut app, a, shell_a, &format!("cd /d \"{path_a}\""));
            run_in(&mut app, a, shell_a, "set GEVH_PANE_VAR=alpha");
            run_in(&mut app, a, shell_a, "echo PWD_A:%CD%");
            run_in(&mut app, a, shell_a, "echo ENV_A:%GEVH_PANE_VAR%");
            run_in(&mut app, b, shell_b, &format!("cd /d \"{path_b}\""));
            run_in(&mut app, b, shell_b, "echo PWD_B:%CD%");
            run_in(&mut app, b, shell_b, "echo ENV_B:%GEVH_PANE_VAR%");
        }
        ShellFlavor::PowerShell => {
            run_in(&mut app, a, shell_a, &format!("cd \"{path_a}\""));
            run_in(&mut app, a, shell_a, "$env:GEVH_PANE_VAR = 'alpha'");
            run_in(&mut app, a, shell_a, "Write-Output \"PWD_A:$PWD\"");
            run_in(
                &mut app,
                a,
                shell_a,
                "Write-Output \"ENV_A:$env:GEVH_PANE_VAR\"",
            );
            run_in(&mut app, b, shell_b, &format!("cd \"{path_b}\""));
            run_in(&mut app, b, shell_b, "Write-Output \"PWD_B:$PWD\"");
            run_in(
                &mut app,
                b,
                shell_b,
                "Write-Output \"ENV_B:$env:GEVH_PANE_VAR\"",
            );
        }
    }

    wait_for(&mut app, shell_a, "ENV_A:alpha");
    wait_for(&mut app, shell_b, "ENV_B:");
    let text_a = screen(&app, shell_a);
    let text_b = screen(&app, shell_b);

    // Working directory: each pane reports its own and never the other's.
    let name_a = dir_a.file_name().unwrap().to_string_lossy().to_string();
    let name_b = dir_b.file_name().unwrap().to_string_lossy().to_string();
    let compact_a: String = text_a.chars().filter(|c| !c.is_whitespace()).collect();
    let compact_b: String = text_b.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        compact_a.contains(&format!("PWD_A:"))
            && compact_a.contains(&name_a)
            && !compact_a.contains(&name_b),
        "pane A working directory:\n{text_a}"
    );
    assert!(
        compact_b.contains(&format!("PWD_B:"))
            && compact_b.contains(&name_b)
            && !compact_b.contains(&name_a),
        "pane B working directory:\n{text_b}"
    );
    assert!(
        !text_a.contains("PWD_B:"),
        "pane A never ran pane B's command"
    );
    assert!(
        !text_b.contains("PWD_A:"),
        "pane B never ran pane A's command"
    );
    // Environment: A's variable does not leak into B. The output may share
    // a line with the POSIX prompt ("# ENV_A:alpha") when the shell read
    // the queued commands from its input buffer; the echoed command line
    // cannot produce this text (it contains the variable name, not its
    // value), so a containment check is exact here.
    assert!(text_a.lines().any(|line| line.contains("ENV_A:alpha")));
    assert!(
        !text_b.contains("alpha"),
        "pane B sees pane A's environment:\n{text_b}"
    );
    // Scrollback: B never saw A's output.
    assert!(!text_b.contains("ENV_A:"));

    drop(app);
    for dir in [dir_a, dir_b] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn interrupting_one_terminal_leaves_the_other_alone() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    let shell_a = terminal_in_focused(&mut app);
    let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);

    run_in(&mut app, b, shell_b, "echo BEFORE_B");
    wait_for(&mut app, shell_b, "BEFORE_B");

    let busy = match flavor(&app, shell_a) {
        ShellFlavor::Posix => "sleep 30",
        ShellFlavor::Cmd => "ping -n 30 127.0.0.1 > nul",
        ShellFlavor::PowerShell => "ping -n 30 127.0.0.1 > nul",
    };
    run_in(&mut app, a, shell_a, busy);
    std::thread::sleep(Duration::from_millis(300));

    // Ctrl+C in pane A interrupts its foreground child and nothing else.
    app.win.layout.set_focus(a);
    app.set_kind_in(a, pane::Kind::Shell(shell_a));
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 10);
    assert!(
        !app.confirm_quit,
        "the interrupt reached the terminal, not the quit prompt"
    );
    wait_quiet(&mut app, shell_a);

    run_in(&mut app, a, shell_a, "echo AFTER_A");
    wait_for(&mut app, shell_a, "AFTER_A");
    // Pane B was never interrupted and still answers.
    run_in(&mut app, b, shell_b, "echo AFTER_B");
    wait_for(&mut app, shell_b, "AFTER_B");
    assert!(screen(&app, shell_b).contains("BEFORE_B"));
    assert!(!screen(&app, shell_b).contains("AFTER_A"));
}

#[test]
fn closing_one_terminal_keeps_the_other_running() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    let shell_a = terminal_in_focused(&mut app);
    let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
    run_in(&mut app, b, shell_b, "echo STILL_HERE");
    wait_for(&mut app, shell_b, "STILL_HERE");

    // Close pane A's terminal tab from the keyboard.
    app.win.layout.set_focus(a);
    app.set_kind_in(a, pane::Kind::Shell(shell_a));
    app.close_focused_tab();
    assert!(
        !app.ws.shells.contains_key(&shell_a),
        "the closed tab's shell is released"
    );
    assert!(app.ws.shells.contains_key(&shell_b));
    assert!(!app.ws.shells.get_mut(&shell_b).unwrap().exited());
    assert!(app.tab_is_open(b, pane::Kind::Shell(shell_b)));

    run_in(&mut app, b, shell_b, "echo AFTER_CLOSE");
    wait_for(&mut app, shell_b, "AFTER_CLOSE");
}

#[test]
fn nested_splits_each_own_their_terminal() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    let shell_a = terminal_in_focused(&mut app);
    let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
    let (c, shell_c) = split_with_terminal(&mut app, crate::bsp::Dir::Vertical);

    let mut owned = vec![(a, shell_a), (b, shell_b), (c, shell_c)];
    owned.sort_by_key(|(pane, _)| *pane);
    assert_eq!(app.ws.shells.len(), 3);
    for (pane, shell) in &owned {
        assert!(app.ws.shells.contains_key(shell));
        assert_eq!(
            open_shell_tabs(&app, *pane),
            vec![*shell],
            "pane {pane} shows exactly its own terminal"
        );
    }
}

#[test]
fn restored_and_preset_terminals_stay_with_their_pane() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    let _ = terminal_in_focused(&mut app);
    let (b, _) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
    let saved = app.layout_preferences();

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    for pane in [a, b] {
        let tabs = open_shell_tabs(&reopened, pane);
        assert_eq!(tabs.len(), 1, "pane {pane} restores one terminal");
        assert!(reopened.ws.shells.contains_key(&tabs[0]));
    }
    assert_ne!(
        open_shell_tabs(&reopened, a),
        open_shell_tabs(&reopened, b),
        "restored terminals are not the same shell"
    );
    assert_eq!(reopened.layout_preferences(), saved);

    // The same holds when the layout arrives as a preset.
    app.layout_presets.push(("Owned".to_owned(), saved.clone()));
    app.choose_layout(0);
    app.choose_layout(4);
    for pane in [a, b] {
        let tabs = open_shell_tabs(&app, pane);
        assert_eq!(tabs.len(), 1);
        assert!(app.ws.shells.contains_key(&tabs[0]));
    }
    assert_eq!(app.current_layout_preferences(), saved);
}

#[test]
fn zooming_a_pane_does_not_change_its_terminal() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    let shell_a = terminal_in_focused(&mut app);
    let (b, shell_b) = split_with_terminal(&mut app, crate::bsp::Dir::Horizontal);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    let render = |terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
                  app: &mut App| {
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    };
    render(&mut terminal, &mut app);

    let zoom_command = match flavor(&app, shell_b) {
        // The echoed command must not itself contain the marker: the long
        // prompt wraps the command line in a narrow split pane, while the
        // short output line remains intact across zoom reflow.
        ShellFlavor::Posix => "printf 'ZOOM_%s\\n' KEEPS",
        ShellFlavor::Cmd => "echo ZOOM_%GEVH_ZOOM_EMPTY%KEEPS",
        ShellFlavor::PowerShell => "Write-Output ('ZOOM_' + 'KEEPS')",
    };
    run_in(&mut app, b, shell_b, zoom_command);
    wait_for(&mut app, shell_b, "ZOOM_KEEPS");
    wait_quiet(&mut app, shell_b);

    app.win.layout.set_focus(b);
    let before = app.kind_in(b);
    app.toggle_zoom();
    render(&mut terminal, &mut app);
    assert_eq!(app.zoomed(), Some(b));
    assert_eq!(app.kind_in(b), before, "the zoomed pane keeps its tab");
    assert_eq!(open_shell_tabs(&app, b), vec![shell_b]);
    assert!(app.ws.shells.contains_key(&shell_b));

    app.toggle_zoom();
    render(&mut terminal, &mut app);
    assert_eq!(app.zoomed(), None);
    assert_eq!(app.kind_in(b), before);
    assert_eq!(open_shell_tabs(&app, a), vec![shell_a]);
    assert_eq!(open_shell_tabs(&app, b), vec![shell_b]);
    wait_quiet(&mut app, shell_b);
    let remaining_screen = screen(&app, shell_b);
    if !remaining_screen.contains("ZOOM_KEEPS") {
        let history = app.ws.shells[&shell_b].screen_snapshot().history;
        let retained = retained_terminal_text(&mut app, shell_b);
        assert!(
            retained.contains("ZOOM_KEEPS"),
            "terminal output did not survive the zoom; history={history}; screen follows:\n{remaining_screen}"
        );
    }
}

/// Captures the terminal's visible rows plus all scrollback rows while
/// preserving the current scroll position.
fn retained_terminal_text(app: &mut App, shell: ShellId) -> String {
    let tab = app.ws.shells.get_mut(&shell).expect("terminal is present");
    let snapshot = tab.screen_snapshot();
    let original_scrollback = snapshot.scrollback;
    let mut text = String::new();
    for offset in 0..=snapshot.history {
        tab.scroll_to(offset);
        let snapshot = tab.screen_snapshot();
        for line in snapshot.lines {
            for cell in line {
                text.push_str(&cell.text);
            }
            text.push('\n');
        }
    }
    tab.scroll_to(original_scrollback);
    text
}

/// Adds a shell explicitly shared across panes. Nothing a key press or a panel
/// split does produces one any more, so these regressions attach one themselves.
fn attach_shared_shell(app: &mut App, shell: &std::path::Path) -> ShellId {
    let tab = app.spawn_shell(shell).unwrap();
    let id = app.insert_shared_shell(tab);
    app.set_kind(pane::Kind::Shell(id));
    id
}

fn ctrl_r(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL), 5);
}

#[test]
fn every_terminal_tab_belongs_to_the_pane_that_opened_it() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let b = app.win.layout.focus();
    // Ctrl+R twice in the new pane: three terminals exist, one owned by each pane.
    ctrl_r(&mut app);
    let b_tabs = open_shell_tabs(&app, b);
    assert_eq!(b_tabs.len(), 2, "the split shell and the new one");

    app.win.layout.set_focus(a);
    ctrl_r(&mut app);
    let a_tabs = open_shell_tabs(&app, a);

    assert_eq!(a_tabs.len(), 1, "pane A shows only the terminal it opened");
    assert_eq!(
        open_shell_tabs(&app, b),
        b_tabs,
        "pane B is not handed A's terminal"
    );
    for &shell in &a_tabs {
        assert!(app.ws.shells.contains_key(&shell));
        assert!(!b_tabs.contains(&shell));
    }
    for &shell in &b_tabs {
        assert!(app.ws.shells.contains_key(&shell));
        assert!(!a_tabs.contains(&shell));
    }
}

fn open_shell_tabs(app: &App, pane: crate::bsp::PaneId) -> Vec<ShellId> {
    app.open_tabs(pane)
        .filter_map(|kind| match kind {
            Kind::Shell(id) => Some(id),
            _ => None,
        })
        .collect()
}

#[test]
fn text_selection_copies_with_ctrl_c_then_restores_interrupt() {
    let mut app = App::new();
    let id = open_shared_shell(&mut app);
    let mut terminal = ratatui::Terminal::new(TestBackend::new(90, 20)).unwrap();
    let render = |terminal: &mut ratatui::Terminal<TestBackend>, app: &mut App| {
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    };
    render(&mut terminal, &mut app);
    #[cfg(windows)]
    let command = "for /L %i in (1,1,60) do @echo SELECTION_TEST";
    #[cfg(not(windows))]
    let command = "i=0; while [ $i -lt 60 ]; do echo SELECTION_TEST; i=$((i+1)); done";
    app.handle_paste(command);
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key(enter, 20);
    app.handle_paste("echo SELECTION_DONE");
    app.handle_key(enter, 20);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let tab = app.ws.shells.get_mut(&id).unwrap();
        let screen = tab.screen_snapshot();
        if screen.lines.iter().any(|line| {
            let text: String = line.iter().map(|cell| cell.text.as_str()).collect();
            // The marker output may share a line with the POSIX prompt
            // ("# SELECTION_DONE") when the shell read the queued commands
            // from its input buffer; the echoed command line itself is
            // excluded by the "echo" prefix check.
            let text = text.trim();
            text.ends_with("SELECTION_DONE") && !text.starts_with("echo")
        }) {
            assert!(screen.history >= 30);
            tab.scroll_to(1);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "shell did not finish writing scrollback"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    render(&mut terminal, &mut app);
    let rect = app.hits.text_areas[0].rect;
    for (kind, column) in [
        (MouseEventKind::Down(MouseButton::Left), rect.x),
        (MouseEventKind::Drag(MouseButton::Left), rect.x + 5),
        (MouseEventKind::Up(MouseButton::Left), rect.x + 5),
    ] {
        app.handle_mouse(
            MouseEvent {
                kind,
                column,
                row: rect.y + 2,
                modifiers: KeyModifiers::NONE,
            },
            20,
        );
        render(&mut terminal, &mut app);
    }
    assert_eq!(app.take_selection_copy(), Some("SELECT"));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    app.handle_key(ctrl_c, 20);
    render(&mut terminal, &mut app);
    assert_eq!(app.take_selection_copy(), Some("SELECT"));
    assert!(!app.confirm_quit);
    assert!(
        app.selection.as_ref().is_some_and(|s| s.is_active())
            || app
                .terminal_selection
                .as_ref()
                .is_some_and(|selection| !selection.dragging)
    );

    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse(
            MouseEvent {
                kind,
                column: rect.x + 10,
                row: rect.y + 2,
                modifiers: KeyModifiers::NONE,
            },
            20,
        );
    }
    render(&mut terminal, &mut app);
    assert!(app.selection.is_none() && app.terminal_selection.is_none());
    assert!(app.take_selection_copy().is_none());
    app.handle_key(ctrl_c, 20);
    assert!(!app.confirm_quit);
    assert_eq!(app.ws.shells[&id].screen_snapshot().scrollback, 0);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 20);

    app.shortcuts.restore_preferences("Ctrl+c = F6\n");
    app.handle_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE), 20);
    assert!(app.confirm_quit);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 20);
    app.handle_key(ctrl_c, 20);
    assert!(!app.confirm_quit);
    // PtyTab::write returns the shell to the live viewport before sending input.
    assert_eq!(app.ws.shells[&id].screen_snapshot().scrollback, 0);
}

#[test]
fn removing_first_middle_and_last_keeps_survivor_order_and_input_routing() {
    let mut app = App::new();
    let original = app.win.layout.focus();
    let first = open_shared_shell(&mut app);
    let survivor = open_shared_shell(&mut app);
    let middle = open_shared_shell(&mut app);
    let last = open_shared_shell(&mut app);
    let other = app
        .win
        .layout
        .split(original, crate::bsp::Dir::Horizontal, 0.5)
        .unwrap();
    app.set_kind_in(other, Kind::Shell(survivor));
    app.win.layout.set_focus(original);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 28)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let drawn = app
        .hits
        .tabs
        .iter()
        .filter_map(|&(tab, pane, rect)| {
            let kind = app.win.tab_strip(pane)?.tab(tab)?.kind();
            match kind {
                TabKind::Shell(id) if pane == original => Some((id, rect)),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        drawn.iter().map(|&(id, _)| id).collect::<Vec<_>>(),
        [first, survivor, middle, last]
    );

    for (removed, expected) in [
        (first, &[survivor, middle, last][..]),
        (middle, &[survivor, last][..]),
        (last, &[survivor][..]),
    ] {
        app.set_kind(Kind::Shell(removed));
        app.close_focused_tab();
        assert_eq!(open_shell_tabs(&app, original), expected);
        assert_eq!(app.kind_in(other), Kind::Shell(survivor));
        assert!(
            app.ws.shells.contains_key(&removed),
            "another shared placement keeps the terminal alive"
        );
        assert!(app.tab_is_open(other, Kind::Shell(removed)));
    }

    let new_shell = open_shared_shell(&mut app);
    assert!(new_shell > last);
    assert_eq!(open_shell_tabs(&app, original), [survivor, new_shell]);
    let stale_rect = drawn[0].1;
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: stale_rect.x,
            row: stale_rect.y,
            modifiers: KeyModifiers::NONE,
        },
        10,
    );
    assert_eq!(app.kind_in(original), Kind::Shell(new_shell));

    app.win.layout.set_focus(other);
    app.handle_paste("echo H12_ROUTED");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 10);
    let has_output = |id| {
        app.ws.shells[&id]
            .screen_snapshot()
            .lines
            .iter()
            .any(|line| {
                let text: String = line.iter().map(|cell| cell.text.as_str()).collect();
                // As with SELECTION_DONE above: the output may share a
                // line with the POSIX prompt; exclude the echoed command.
                let text = text.trim();
                text.ends_with("H12_ROUTED") && !text.starts_with("echo")
            })
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !has_output(survivor) {
        assert!(
            Instant::now() < deadline,
            "surviving shell did not receive input"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!has_output(new_shell));
}

#[test]
fn shared_selection_and_closed_markers_survive_unrelated_removal() {
    let mut app = App::new();
    let original = app.win.layout.focus();
    let earlier = open_shared_shell(&mut app);
    let shared_id = open_shared_shell(&mut app);
    let shared = Kind::Shell(shared_id);
    let other = app
        .win
        .layout
        .split(original, crate::bsp::Dir::Horizontal, 0.5)
        .unwrap();
    app.set_kind_in(other, shared);
    app.win.layout.set_focus(original);
    app.shell_scroll_drag = Some((original, shared_id, 0));
    app.close_focused_tab();

    assert!(app.shell_scroll_drag.is_none());
    assert!(!app.tab_is_open(original, shared));
    assert_eq!(app.kind_in(other), shared);
    assert!(app.tab_is_open(other, shared));

    app.set_kind(Kind::Shell(earlier));
    app.close_focused_tab();
    assert!(
        app.win
            .tab_strip(original)
            .is_some_and(|strip| !strip.tabs().iter().any(|tab| tab.legacy_kind() == shared)),
        "the closed shared tab is gone from this pane's strip"
    );
    assert!(!app.tab_is_open(original, shared));
    assert_eq!(app.kind_in(other), shared);

    app.win.layout.set_focus(other);
    app.set_kind(Kind::Detail);
    assert!(app.tab_is_open(other, shared));
    app.set_kind(shared);
    app.close_focused_tab();
    assert!(!app.ws.shells.contains_key(&shared_id));
    assert!(!app
        .win
        .tabs
        .values()
        .any(|strip| strip.tabs().iter().any(|tab| tab.legacy_kind() == shared)));
}

#[test]
fn closing_a_pane_detaches_its_owned_shell_and_only_unselected_active_shared_shell() {
    for selected_elsewhere in [false, true] {
        let mut app = App::new();
        let survivor = open_shared_shell(&mut app);
        app.split_focused(crate::bsp::Dir::Horizontal);
        let pane = app.win.layout.focus();
        let owned = app.focused_shell_id();
        app.add_session_tab(pane);
        let shared = open_shared_shell(&mut app);
        if selected_elsewhere {
            app.set_kind_in(0, Kind::Shell(shared));
        }
        let area = Rect::new(50, 2, 8, 1);
        let shared_tab = app
            .tab_id_for_kind(pane, Kind::Shell(shared))
            .expect("the shared shell is placed in this pane's strip");
        app.hits.add_session_tabs.push((pane, area));
        app.hits.tabs.push((shared_tab, pane, area));
        app.shell_scroll_drag = Some((pane, shared, 0));
        app.tab_menu = Some((pane, area));

        app.close_focused_pane();

        assert_eq!(app.win.layout.focus(), 0);
        assert!(!app.win.tabs.contains_key(&pane));
        assert!(
            app.ws.shells.contains_key(&owned),
            "closing a panel detaches its hidden owned terminal"
        );
        assert!(!app.ws.shells.get_mut(&owned).unwrap().exited());
        assert_eq!(app.detached_terminals(), [owned]);
        assert!(app.shell_scroll_drag.is_none());
        assert!(app.tab_menu.is_none());
        assert!(app.hits.tabs.is_empty());
        if selected_elsewhere {
            assert_eq!(app.kind(), Kind::Shell(shared));
        } else {
            assert_eq!(app.kind(), Kind::Shell(survivor));
        }
        assert_eq!(
            app.ws.shells.keys().copied().collect::<Vec<_>>(),
            vec![survivor, owned, shared],
            "a shared shell stays alive while another pane still places it"
        );
        assert_eq!(open_shell_tabs(&app, 0), vec![survivor, shared]);
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: area.x,
                row: area.y,
                modifiers: KeyModifiers::NONE,
            },
            10,
        );
        assert!(!app.win.tabs.contains_key(&pane));
    }
}

fn send_mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) {
    app.handle_mouse(
        MouseEvent {
            kind,
            column,
            row,
            modifiers,
        },
        20,
    );
}

fn marker_position(
    app: &App,
    shell: ShellId,
    area: ratatui::layout::Rect,
    needle: &str,
) -> (u16, u16) {
    let snapshot = app.ws.shells[&shell].screen_snapshot();
    for (row, line) in snapshot.lines.iter().enumerate() {
        let mut text = String::new();
        for cell in line {
            if !cell.wide_cont {
                text.push_str(&cell.text);
            }
        }
        if let Some(byte) = text.find(needle) {
            let col = text[..byte].chars().count();
            return (area.x + col as u16, area.y + row as u16);
        }
    }
    panic!(
        "marker {needle:?} not found on screen:\n{}",
        screen(app, shell)
    );
}

fn drag_select(app: &mut App, start: (u16, u16), end: (u16, u16), modifiers: KeyModifiers) {
    send_mouse(
        app,
        MouseEventKind::Down(MouseButton::Left),
        start.0,
        start.1,
        modifiers,
    );
    send_mouse(
        app,
        MouseEventKind::Drag(MouseButton::Left),
        end.0,
        end.1,
        modifiers,
    );
    send_mouse(
        app,
        MouseEventKind::Up(MouseButton::Left),
        end.0,
        end.1,
        modifiers,
    );
}

#[test]
fn scrollback_selection_handles_wheel_autoscroll_pane_bounds_and_copy() {
    let mut app = App::new();
    let origin = app.win.layout.focus();
    let shell = open_shared_shell(&mut app);
    let other = app
        .win
        .layout
        .split(origin, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(other, Kind::System);
    app.win.layout.set_focus(other);
    app.handle_paste("NEIGHBOR");
    app.win.layout.set_focus(origin);
    #[cfg(windows)]
    let command = "for /L %i in (1,1,80) do @echo LINE_%i";
    #[cfg(not(windows))]
    let command = "i=1; while [ $i -le 80 ]; do echo LINE_$i; i=$((i+1)); done";
    run_in(&mut app, origin, shell, command);
    wait_for(&mut app, shell, "LINE_80");
    wait_quiet(&mut app, shell);

    let mut terminal = ratatui::Terminal::new(TestBackend::new(130, 34)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;

    // Backward drag from the live bottom over one viewport, then wheel while
    // still holding the gesture to extend through multiple viewport lengths.
    send_mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        rect.x + 8,
        rect.y + rect.height - 1,
        KeyModifiers::NONE,
    );
    send_mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        rect.x + 4,
        rect.y,
        KeyModifiers::NONE,
    );
    let wheel_steps = (rect.height / 3 + 4) as usize;
    for _ in 0..wheel_steps {
        send_mouse(
            &mut app,
            MouseEventKind::ScrollUp,
            rect.x + 4,
            rect.y,
            KeyModifiers::NONE,
        );
    }
    let snapshot = app.ws.shells[&shell].screen_snapshot();
    assert!(
        snapshot.scrollback > rect.height,
        "wheel selection did not extend through several viewports: {}",
        snapshot.scrollback
    );
    assert!(!snapshot.lines[0][0].selected);
    assert!(snapshot.lines[0][4].selected);
    assert!(app
        .terminal_selection
        .as_ref()
        .is_some_and(|selection| selection.dragging));

    send_mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        rect.x + 4,
        rect.y,
        KeyModifiers::NONE,
    );
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let copied = app
        .take_selection_copy()
        .expect("completed scrollback selection copies")
        .to_owned();
    assert!(copied.lines().count() > usize::from(rect.height));
    assert!(
        copied.lines().filter(|line| line.contains("LINE_")).count() > 20,
        "selection missed scrollback content: {copied:?}"
    );

    // Scrolling after completion keeps the selection and its text.
    for _ in 0..(wheel_steps + 4) {
        send_mouse(
            &mut app,
            MouseEventKind::ScrollDown,
            rect.x + 1,
            rect.y + 1,
            KeyModifiers::NONE,
        );
    }
    assert_eq!(app.ws.shells[&shell].screen_snapshot().scrollback, 0);
    assert!(app.terminal_selection.is_some());
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let bottom = rect.y + rect.height - 1;
    let snapshot = app.ws.shells[&shell].screen_snapshot();
    assert!(snapshot.lines[rect.height as usize - 1][0].selected);
    assert!(!snapshot.lines[rect.height as usize - 1][10].selected);
    assert!(terminal.backend().buffer()[(rect.x, bottom)]
        .modifier
        .contains(ratatui::style::Modifier::REVERSED));
    assert!(!terminal.backend().buffer()[(rect.x + 10, bottom)]
        .modifier
        .contains(ratatui::style::Modifier::REVERSED));
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 20);
    assert!(!app.confirm_quit);
    assert_eq!(
        app.take_selection_copy(),
        Some(copied.as_str()),
        "Ctrl+C copies the preserved selection instead of interrupting"
    );

    // Dragging into an adjacent pane stays clamped to the originating terminal.
    let neighbor = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == other)
        .unwrap()
        .rect;
    drag_select(
        &mut app,
        (rect.x + 1, rect.y + 1),
        (neighbor.x + 2, neighbor.y + 2),
        KeyModifiers::NONE,
    );
    let isolated = app.take_selection_copy().map(str::to_owned);
    assert!(isolated.is_some());
    assert!(!isolated.unwrap().contains("NEIGHBOR"));
    let selection = app.terminal_selection.as_ref().unwrap();
    assert_eq!(selection.pane, origin);
    assert_eq!(selection.shell, shell);

    // Dragging above the content boundary auto-scrolls the terminal.
    send_mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        rect.x + 1,
        rect.y + 2,
        KeyModifiers::NONE,
    );
    send_mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        rect.x + 1,
        rect.y.saturating_sub(1),
        KeyModifiers::NONE,
    );
    assert!(app.ws.shells[&shell].screen_snapshot().scrollback > 0);
    assert!(app
        .terminal_selection
        .as_ref()
        .is_some_and(|selection| selection.dragging));
    send_mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        rect.x + 1,
        rect.y.saturating_sub(1),
        KeyModifiers::NONE,
    );
    assert!(app
        .terminal_selection
        .as_ref()
        .is_some_and(|selection| !selection.dragging));
}

fn quiet_terminal(app: &mut App, pane: crate::bsp::PaneId) -> ShellId {
    #[cfg(windows)]
    let shell_path = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
    #[cfg(not(windows))]
    let shell_path = std::path::PathBuf::from("/bin/sh");
    let mut command = portable_pty::CommandBuilder::new(&shell_path);
    #[cfg(windows)]
    command.args(["/c", "pause >nul"]);
    #[cfg(not(windows))]
    command.args(["-c", "sleep 30"]);
    let mut tab = crate::pty::PtyTab::spawn_command(80, 24, &shell_path, command).unwrap();
    let mut stream = Vec::new();
    for n in 1..=12 {
        stream.extend_from_slice(format!("LIFE_LINE_{n:02}\r\n").as_bytes());
    }
    tab.feed(&stream);
    let shell = app.insert_shell(tab, pane);
    app.set_kind_in(pane, Kind::Shell(shell));
    shell
}

#[test]
fn scrollback_selection_lifecycle_resize_alternate_screen_and_detach() {
    let mut app = App::new();
    let origin = app.win.layout.focus();
    let shell = quiet_terminal(&mut app, origin);
    let marker = "LIFE_LINE_05";

    let render = |app: &mut App, width, height| {
        let mut terminal = ratatui::Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal
    };
    let mut terminal = render(&mut app, 120, 32);
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;
    let (x, y) = marker_position(&app, shell, rect, marker);
    drag_select(
        &mut app,
        (x, y),
        (x + marker.len() as u16 - 1, y),
        KeyModifiers::NONE,
    );
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert_eq!(app.take_selection_copy(), Some(marker));
    let base = app.ws.shells[&shell]
        .selection_text()
        .expect("terminal selection text");
    assert_eq!(base, marker);

    // Height-only resize preserves selection through the emulator.
    let _ = render(&mut app, 120, 38);
    assert!(app.terminal_selection.is_some());
    assert_eq!(
        app.ws.shells[&shell].selection_text().as_deref(),
        Some(base.as_str())
    );

    // Width change clears both emulator and presentation selection.
    terminal = render(&mut app, 100, 38);
    assert!(app.terminal_selection.is_none());
    assert!(app.ws.shells[&shell].selection_text().is_none());

    // Reselect, then alternate-screen transition clears safely.
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;
    let (x, y) = marker_position(&app, shell, rect, marker);
    drag_select(
        &mut app,
        (x, y),
        (x + marker.len() as u16 - 1, y),
        KeyModifiers::NONE,
    );
    assert!(app.terminal_selection.is_some());
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .feed(b"\x1b[?1049hALT");
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(app.terminal_selection.is_none());
    assert!(app.ws.shells[&shell].selection_text().is_none());
    app.ws.shells.get_mut(&shell).unwrap().feed(b"\x1b[?1049l");
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(app.terminal_selection.is_none());

    // Tab change clears; detachment clears; attachment starts clean.
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;
    let (x, y) = marker_position(&app, shell, rect, marker);
    drag_select(
        &mut app,
        (x, y),
        (x + marker.len() as u16 - 1, y),
        KeyModifiers::NONE,
    );
    assert!(app.terminal_selection.is_some());
    app.set_kind_in(origin, Kind::Detail);
    assert!(app.terminal_selection.is_none());
    assert!(app.ws.shells[&shell].selection_text().is_none());
    app.set_kind_in(origin, Kind::Shell(shell));
    terminal = render(&mut app, 100, 38);
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;
    let (x, y) = marker_position(&app, shell, rect, marker);
    drag_select(
        &mut app,
        (x, y),
        (x + marker.len() as u16 - 1, y),
        KeyModifiers::NONE,
    );
    assert!(app.detach_active_terminal(origin));
    assert!(app.terminal_selection.is_none());
    assert!(app.ws.shells[&shell].selection_text().is_none());
    app.win.layout.set_focus(origin);
    assert!(app.attach_terminal(shell));
    assert!(app.terminal_selection.is_none());
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;
    let (x, y) = marker_position(&app, shell, rect, marker);
    drag_select(
        &mut app,
        (x, y),
        (x + marker.len() as u16 - 1, y),
        KeyModifiers::NONE,
    );
    assert!(app.terminal_selection.is_some());
    app.terminate_terminal(shell);
    assert!(app.terminal_selection.is_none());
}

#[test]
fn child_mouse_tracking_and_shift_override_keep_host_selection_priority() {
    let mut app = App::new();
    let origin = app.win.layout.focus();
    let shell = open_shared_shell(&mut app);
    #[cfg(windows)]
    {
        run_in(&mut app, origin, shell, "set m=OK");
        run_in(&mut app, origin, shell, "echo TRACK_%m%_123");
    }
    #[cfg(not(windows))]
    run_in(
        &mut app,
        origin,
        shell,
        "m=OK; printf 'TRACK_%s_123\\n' \"$m\"",
    );
    wait_for(&mut app, shell, "TRACK_OK_123");
    wait_quiet(&mut app, shell);
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .feed(b"\x1b[?1002h\x1b[?1006h");
    let mut terminal = ratatui::Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let rect = app
        .hits
        .text_areas
        .iter()
        .find(|a| a.pane == origin)
        .unwrap()
        .rect;
    let (x, y) = marker_position(&app, shell, rect, "TRACK_OK_123");
    let end = x + "TRACK_OK_123".len() as u16 - 1;

    // Shift-drag overrides child mouse tracking and selects host text.
    drag_select(&mut app, (x, y), (end, y), KeyModifiers::SHIFT);
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(app.terminal_selection.is_some());
    assert!(app.child_drag.is_none());
    assert_eq!(app.take_selection_copy(), Some("TRACK_OK_123"));
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 20);
    assert!(!app.confirm_quit);
    assert_eq!(app.take_selection_copy(), Some("TRACK_OK_123"));

    // A plain press clears the host selection and is reported to the child;
    // drag/release continue the child gesture instead of starting host selection.
    send_mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        KeyModifiers::NONE,
    );
    assert!(app.terminal_selection.is_none());
    assert!(app.child_drag.is_some());
    send_mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        end,
        y,
        KeyModifiers::NONE,
    );
    send_mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        end,
        y,
        KeyModifiers::NONE,
    );
    assert!(app.child_drag.is_none());
    assert!(app.terminal_selection.is_none());

    // Ctrl+C with no valid selection still falls through to terminal input.
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 20);
    assert!(!app.confirm_quit);
    assert!(app.take_selection_copy().is_none());
}
