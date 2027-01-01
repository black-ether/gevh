use super::*;

#[test]
fn closing_the_last_pane_requires_quit_confirmation() {
    let mut app = App::new();
    assert_eq!(app.win.layout.pane_count(), 1);
    app.close_focused_pane();
    assert!(app.confirm_quit);
    assert!(!app.quit);
}

#[test]
fn tab_dropdown_changes_only_the_pane_that_owns_it() {
    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let other = app.win.layout.focus();
    let other_kind = app.kind();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let (_, owner, tab) = *app
        .hits
        .tabs
        .iter()
        .find(|(_, id, _)| *id != other)
        .unwrap();
    let click = |button, column, row| MouseEvent {
        kind: MouseEventKind::Down(button),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(click(MouseButton::Right, tab.x, tab.y), 10);
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let menu = app.hits.tab_menu.unwrap();
    app.handle_mouse(click(MouseButton::Left, menu.x + 1, menu.y + 3), 10);
    assert_eq!(app.kind_in(owner), pane::Kind::Answer);
    assert_eq!(app.kind_in(other), other_kind);
    assert!(app.tab_menu.is_none());
}

#[test]
fn custom_shell_keeps_invalid_input_and_opens_a_corrected_path() {
    let mut app = App::new();
    let owner = app.win.layout.focus();
    app.tab_menu = Some((owner, Rect::new(2, 2, 8, 1)));
    app.open_shell_menu();
    let custom_index = app.shell_menu.as_ref().unwrap().choices.len();
    for _ in 0..custom_index {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 10);
    }
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key(enter, 10);
    app.handle_paste(".");
    app.handle_key(enter, 10);
    let prompt = app.custom_shell.as_ref().unwrap();
    assert_eq!(prompt.input.text, ['.']);
    assert!(prompt.error.is_some());
    assert!(app.ws.shells.is_empty());

    #[cfg(windows)]
    let shell = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
    #[cfg(not(windows))]
    let shell = std::path::PathBuf::from("/bin/sh");
    app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE), 10);
    app.handle_paste(&format!("\"{}\"", shell.display()));
    app.handle_key(enter, 10);
    assert!(app.custom_shell.is_none());
    let shell_id = app.focused_shell_id();
    assert_eq!(app.win.layout.focus(), owner);
    assert_eq!(
        app.ws.shells[&shell_id].title(),
        crate::shell::label(&shell)
    );
}

#[cfg(windows)]
#[test]
fn shell_dropdown_opens_command_prompt_in_the_menu_pane() {
    let mut app = App::new();
    let owner = app.win.layout.focus();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let (_, _, tab) = app.hits.tabs[0];
    let click = |button, column, row| MouseEvent {
        kind: MouseEventKind::Down(button),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(click(MouseButton::Right, tab.x, tab.y), 10);
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let trigger = app.hits.shell_menu_trigger.unwrap();
    app.handle_mouse(click(MouseButton::Left, trigger.x, trigger.y), 10);
    let menu = app.shell_menu.as_ref().unwrap();
    let cmd = menu
        .choices
        .iter()
        .position(|path| crate::shell::label(path).eq_ignore_ascii_case("cmd"))
        .expect("Command Prompt should be detected on Windows");
    for _ in 0..cmd {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 10);
    }
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let (popup, first) = app.hits.shell_menu.unwrap();
    assert_eq!(popup.x, app.hits.tab_menu.unwrap().right());
    app.handle_mouse(
        click(
            MouseButton::Left,
            popup.x + 1,
            popup.y + 1 + (cmd - first) as u16,
        ),
        10,
    );
    let shell_id = app.focused_shell_id();
    assert_eq!(app.win.layout.focus(), owner);
    assert!(app.ws.shells[&shell_id].title().eq_ignore_ascii_case("cmd"));
    assert!(app.tab_menu.is_none());
    assert!(app.shell_menu.is_none());
}

#[test]
fn clicking_plus_adds_a_tab_and_keeps_plus_at_the_same_position() {
    let mut app = App::new();
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let (id, plus) = app.hits.add_session_tabs[0];
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: plus.x,
        row: plus.y,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(click, 5);
    assert_eq!(app.kind_in(id), pane::Kind::SessionTab(1));
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert_eq!(app.hits.add_session_tabs[0], (id, plus));
    app.handle_mouse(click, 5);
    assert_eq!(app.kind_in(id), pane::Kind::SessionTab(2));
    app.prev_tab();
    assert_eq!(app.kind_in(id), pane::Kind::SessionTab(1));
    app.close_focused_tab();
    assert_eq!(app.extra_session_tabs(id), &[2]);
    assert_eq!(app.win.layout.pane_count(), 1);
}

#[test]
fn closing_session_hides_its_tab_and_keeps_the_pane_open() {
    let mut app = App::new();
    let close = KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT);
    let id = app.win.layout.focus();
    let wall = app.tab_id_for_kind(id, pane::Kind::Wall).unwrap();

    app.handle_key(close, 5);
    assert_eq!(app.kind(), pane::Kind::Detail);
    assert!(!app.tab_is_open(id, pane::Kind::Wall));
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(!app.quit);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert!(!app.hits.tabs.iter().any(|&(tab, _, _)| tab == wall));

    app.handle_key(close, 5);
    app.handle_key(close, 5);
    app.handle_key(close, 5);
    app.handle_key(close, 5);
    assert_eq!(app.kind(), pane::Kind::Empty);
    assert!(app.win.tab_strip(id).unwrap().tabs().is_empty());
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(!app.can_close_focused_tab());
}

#[test]
fn closing_a_tab_returns_to_session_without_closing_its_pane() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.set_kind(pane::Kind::Detail);
    let detail = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    assert_eq!(app.kind(), pane::Kind::Wall);
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(!app.quit);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert!(!app.hits.tabs.iter().any(|&(tab, _, _)| tab == detail));
    app.next_tab();
    assert_eq!(app.kind(), pane::Kind::Answer);

    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let (_, plus) = app.hits.add_session_tabs[0];
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: plus.x,
            row: plus.y,
            modifiers: KeyModifiers::SHIFT,
        },
        5,
    );
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let reopened = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    assert_ne!(reopened, detail, "reopening allocates a fresh tab identity");
    assert!(app.hits.tabs.iter().any(|&(tab, _, _)| tab == reopened));
}

#[test]
fn close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere() {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let focused = app.win.layout.focus();
    let shell = pane::Kind::Shell(app.focused_shell_id());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let (_, wall) = app
        .hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id != focused)
        .unwrap();
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Moved,
            column: wall.x,
            row: wall.y,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );

    app.add_session_tab(focused);
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    assert_eq!(app.win.layout.focus(), focused);
    assert_eq!(app.kind_in(focused), shell);
    assert!(app.extra_session_tabs(focused).is_empty());
    assert_eq!(app.win.layout.pane_count(), 2);
}

/// The wall is closable like any other pane once there is more than one.
#[test]
fn the_wall_pane_can_be_closed_when_it_is_not_the_last() {
    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Vertical);
    assert_eq!(app.win.layout.pane_count(), 2);
    app.win.layout.set_focus(0);
    assert_eq!(app.kind_in(0), pane::Kind::Wall);
    app.close_focused_pane();
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(!app.quit, "one pane is left, so the app stays up");
    assert!(
        !app.win.tabs.contains_key(&0),
        "the wall's strip went with its pane"
    );
}

#[test]
fn closing_final_session_tab_keeps_pane_as_explicit_empty_state() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    let pane = app.win.layout.focus();
    for kind in [
        pane::Kind::Answer,
        pane::Kind::System,
        pane::Kind::Changes,
        pane::Kind::Detail,
    ] {
        if let Some(tab) = app.tab_id_for_kind(pane, kind) {
            app.remove_tab(pane, tab);
        }
    }
    let view = app.pane_session_view(pane).unwrap();
    let session_id = app.view_session(view);
    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, pane::Kind::Wall);
    assert!(app.can_close_focused_tab());
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 5);
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(!app.quit && !app.confirm_quit);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(!app.tab_is_open(pane, pane::Kind::Wall));
    assert!(
        app.ws.get(session_id).is_some(),
        "closing the final view retains the session record"
    );
    assert!(!app.can_close_focused_tab());

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let text: String = (0..24)
        .map(|y| {
            (0..80)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("No active sessions"), "{text}");

    app.close_focused_pane();
    assert!(app.confirm_quit);
    assert!(!app.quit);
}

#[test]
fn custom_shell_prompt_accepts_explicit_arguments() {
    let mut app = App::new();
    let owner = app.win.layout.focus();
    app.tab_menu = Some((owner, Rect::new(2, 2, 8, 1)));
    app.open_shell_menu();
    let custom_index = app.shell_menu.as_ref().unwrap().choices.len();
    for _ in 0..custom_index {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 10);
    }
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key(enter, 10);

    #[cfg(windows)]
    let (shell, args, prompt) = {
        let shell = std::path::PathBuf::from(std::env::var_os("ComSpec").unwrap());
        let prompt = format!(r#""{}" /d /q"#, shell.display());
        (shell, vec!["/d".to_owned(), "/q".to_owned()], prompt)
    };
    #[cfg(not(windows))]
    let (shell, args, prompt) = (
        std::path::PathBuf::from("/bin/sh"),
        vec!["-i".to_owned()],
        r#""/bin/sh" -i"#.to_owned(),
    );
    app.handle_paste(&prompt);
    app.handle_key(enter, 10);
    assert!(app.custom_shell.is_none());
    let shell_id = app.focused_shell_id();
    assert_eq!(app.win.layout.focus(), owner);
    assert_eq!(app.ws.shells[&shell_id].shell_path(), shell.as_path());
    assert_eq!(app.ws.shells[&shell_id].options().args, args);
    assert!(app.ws.shells[&shell_id]
        .options()
        .working_directory
        .is_some());
}
