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

/// How to talk to a shell: cmd.exe and POSIX shells spell these differently.
fn flavor(app: &App, shell: ShellId) -> &'static str {
    match app.ws.shells[&shell].title() {
        "cmd" | "powershell" | "pwsh" => "cmd",
        _ => "posix",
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

    let dir_a = std::env::temp_dir().join(format!("gevh-own-a-{}", std::process::id()));
    let dir_b = std::env::temp_dir().join(format!("gevh-own-b-{}", std::process::id()));
    for dir in [&dir_a, &dir_b] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let posix_a = flavor(&app, shell_a) == "posix";
    let path_a = dir_a.to_string_lossy().replace('\\', "/");
    let path_b = dir_b.to_string_lossy().replace('\\', "/");

    if posix_a {
        run_in(&mut app, a, shell_a, &format!("cd \"{path_a}\""));
        run_in(&mut app, a, shell_a, "export GEVH_PANE_VAR=alpha");
        run_in(&mut app, a, shell_a, "echo PWD_A:$PWD");
        run_in(&mut app, a, shell_a, "echo ENV_A:$GEVH_PANE_VAR");
        run_in(&mut app, b, shell_b, &format!("cd \"{path_b}\""));
        run_in(&mut app, b, shell_b, "echo PWD_B:$PWD");
        run_in(&mut app, b, shell_b, "echo ENV_B:$GEVH_PANE_VAR");
    } else {
        run_in(&mut app, a, shell_a, &format!("cd /d \"{path_a}\""));
        run_in(&mut app, a, shell_a, "set GEVH_PANE_VAR=alpha");
        run_in(&mut app, a, shell_a, "echo PWD_A:%CD%");
        run_in(&mut app, a, shell_a, "echo ENV_A:%GEVH_PANE_VAR%");
        run_in(&mut app, b, shell_b, &format!("cd /d \"{path_b}\""));
        run_in(&mut app, b, shell_b, "echo PWD_B:%CD%");
        run_in(&mut app, b, shell_b, "echo ENV_B:%GEVH_PANE_VAR%");
    }

    wait_for(&mut app, shell_a, "ENV_A:alpha");
    wait_for(&mut app, shell_b, "ENV_B:");
    let text_a = screen(&app, shell_a);
    let text_b = screen(&app, shell_b);

    // Working directory: each pane reports its own and never the other's.
    let name_a = dir_a.file_name().unwrap().to_string_lossy().to_string();
    let name_b = dir_b.file_name().unwrap().to_string_lossy().to_string();
    let pwd_a = text_a
        .lines()
        .find(|line| line.trim_start().starts_with("PWD_A:"))
        .unwrap_or_default();
    let pwd_b = text_b
        .lines()
        .find(|line| line.trim_start().starts_with("PWD_B:"))
        .unwrap_or_default();
    assert!(
        pwd_a.contains(&name_a) && !pwd_a.contains(&name_b),
        "pane A working directory: {pwd_a:?}\n{text_a}"
    );
    assert!(
        pwd_b.contains(&name_b) && !pwd_b.contains(&name_a),
        "pane B working directory: {pwd_b:?}\n{text_b}"
    );
    assert!(
        !text_a.contains("PWD_B:"),
        "pane A never ran pane B's command"
    );
    assert!(
        !text_b.contains("PWD_A:"),
        "pane B never ran pane A's command"
    );
    // Environment: A's variable does not leak into B.
    assert!(text_a
        .lines()
        .any(|line| line.trim_start().starts_with("ENV_A:alpha")));
    assert!(
        !text_b.contains("alpha"),
        "pane B sees pane A's environment:\n{text_b}"
    );
    // Scrollback: B never saw A's output.
    assert!(!text_b.contains("ENV_A:"));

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

    let busy = if flavor(&app, shell_a) == "posix" {
        "sleep 30"
    } else {
        "ping -n 30 127.0.0.1 > nul"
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

    run_in(&mut app, b, shell_b, "echo ZOOM_KEEPS");
    wait_for(&mut app, shell_b, "ZOOM_KEEPS");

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
    assert!(
        screen(&app, shell_b).contains("ZOOM_KEEPS"),
        "scrollback survives the zoom"
    );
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
            text.trim() == "SELECTION_DONE"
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
    assert!(app.selection.as_ref().unwrap().is_active());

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
    assert!(app.selection.is_none());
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
        assert!(!app.ws.shells.contains_key(&removed));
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
                text.trim() == "H12_ROUTED"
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
        let expected = if selected_elsewhere {
            assert_eq!(app.kind(), Kind::Shell(shared));
            vec![survivor, owned, shared]
        } else {
            assert_eq!(app.kind(), Kind::Shell(survivor));
            vec![survivor, owned]
        };
        assert_eq!(app.ws.shells.keys().copied().collect::<Vec<_>>(), expected);
        let expected_tabs = if selected_elsewhere {
            vec![survivor, shared]
        } else {
            vec![survivor]
        };
        assert_eq!(open_shell_tabs(&app, 0), expected_tabs);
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
