use super::*;

#[test]
fn shell_owns_interrupt_and_escape_until_ctrl_g() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell_id = app.insert_missing_shell(
        pane,
        std::path::PathBuf::from("missing-shell"),
        "unavailable".into(),
    );
    let shell = pane::Kind::Shell(shell_id);
    app.set_kind(shell);
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    let quit = KeyEvent::new(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    app.handle_key(ctrl_c, 5);
    assert!(!app.confirm_quit);
    assert!(!app.quit);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 5);
    assert!(!app.confirm_quit);
    assert_eq!(app.kind(), shell);
    app.handle_key(quit, 5);
    assert!(app.confirm_quit);
    assert!(!app.quit);
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE), 5);
    assert!(app.quit);

    let mut wall = App::new();
    wall.set_kind(pane::Kind::Wall);
    wall.handle_key(ctrl_c, 5);
    assert!(!wall.confirm_quit, "Ctrl+C never quits gevh");
    wall.handle_key(quit, 5);
    assert!(wall.confirm_quit);
}

#[test]
fn splitting_opens_one_real_shell_tab_and_closing_the_pane_detaches_it() {
    let mut app = App::new();
    let original = app.win.layout.focus();
    app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::ALT), 5);
    let split = app.win.layout.focus();
    assert_ne!(split, original);
    let shell_id = app.focused_shell_id();
    let shell = pane::Kind::Shell(shell_id);
    assert_eq!(app.open_tabs(split).collect::<Vec<_>>(), [shell]);
    assert!(!app.tab_is_open(original, shell));

    app.set_kind(pane::Kind::Detail);
    app.close_focused_pane();
    assert!(app.ws.shells.contains_key(&shell_id));
    assert!(!app.ws.shells.get_mut(&shell_id).unwrap().exited());
    assert_eq!(app.detached_terminals(), [shell_id]);
    assert!(!app.tab_is_open(original, shell));
}

#[test]
fn directional_focus_follows_split_geometry_and_stops_at_edges() {
    let mut app = App::new();
    let left = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let top_right = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Vertical);
    let bottom_right = app.win.layout.focus();
    app.hits.pane_rects = app
        .win
        .layout
        .panes(Rect::new(0, 0, 81, 25))
        .into_iter()
        .map(|pane| (pane.id, pane.area))
        .collect();

    for (arrow, expected) in [
        (KeyCode::Up, top_right),
        (KeyCode::Up, top_right),
        (KeyCode::Down, bottom_right),
        (KeyCode::Left, left),
        (KeyCode::Right, top_right),
    ] {
        app.handle_key(
            KeyEvent::new(arrow, KeyModifiers::CONTROL | KeyModifiers::ALT),
            5,
        );
        assert_eq!(app.win.layout.focus(), expected);
    }
}

#[test]
fn escape_returns_to_session_from_every_auxiliary_panel() {
    use pane::Kind;

    let mut app = App::new();
    let session = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let auxiliary = app.win.layout.focus();
    let escape = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    for kind in [Kind::Detail, Kind::Answer, Kind::System] {
        app.win.layout.set_focus(auxiliary);
        app.set_kind(kind);
        app.handle_key(escape, 5);
        assert_eq!(app.win.layout.focus(), session);
        assert_eq!(app.kind_in(auxiliary), kind);
    }

    let mut app = App::new();
    app.set_kind(Kind::System);
    app.handle_key(escape, 5);
    assert_eq!(app.kind(), Kind::Wall);
}

#[test]
fn appearance_preferences_survive_a_new_app() {
    let dir = crate::temp::TestDir::new("appearance");
    let path = dir.join("appearance.conf");
    let mut original = App::new();
    crate::appearance::save_preferences(&path, &original.appearance_preferences()).unwrap();
    original.show_top_bar = false;
    original.show_shortcut_hints = false;
    original.theme = crate::appearance::Theme::Ocean;
    original.session_colors.background = crate::appearance::ColorChoice::White;
    let expected = original.appearance_preferences();
    crate::appearance::save_preferences(&path, &expected).unwrap();

    let mut reopened = App::new();
    reopened.restore_appearance(&std::fs::read_to_string(&path).unwrap());
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.appearance_preferences(), expected);
}

#[test]
fn settings_rebinds_a_shortcut_and_rejects_duplicates() {
    let mut app = App::new();
    let settings_key = KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE);
    app.handle_key(settings_key, 5);
    assert!(app.settings_open);

    let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
    app.handle_key(press(KeyCode::Char('/')), 5);
    for c in "QUIT".chars() {
        app.handle_key(press(KeyCode::Char(c)), 5);
    }
    assert_eq!(app.shortcuts.matches(), vec![app.shortcuts.selected]);
    assert_eq!(app.shortcuts.bindings[app.shortcuts.selected].label, "Quit");
    app.handle_key(press(KeyCode::Enter), 5);
    app.handle_key(press(KeyCode::Enter), 5);
    app.handle_key(press(KeyCode::F(12)), 5);
    assert!(app.shortcuts.capturing);
    assert!(!app.shortcuts.message.is_empty());

    app.handle_key(press(KeyCode::F(6)), 5);
    app.handle_key(press(KeyCode::Esc), 5);
    app.handle_key(press(KeyCode::Char('q')), 5);
    assert!(!app.quit);
    app.handle_key(press(KeyCode::F(6)), 5);
    assert!(app.confirm_quit);
    app.handle_key(press(KeyCode::Char('y')), 5);
    assert!(app.quit);
    assert_eq!(
        app.shortcuts.hint(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        ),
        "F6"
    );

    let dir = crate::temp::TestDir::new("shortcuts");
    let path = dir.join("shortcuts.conf");
    crate::appearance::save_preferences(&path, &app.shortcuts.preferences()).unwrap();
    let mut reopened = App::new();
    reopened
        .shortcuts
        .restore_preferences(&std::fs::read_to_string(&path).unwrap());
    std::fs::remove_file(path).unwrap();
    reopened.handle_key(press(KeyCode::Char('q')), 5);
    assert!(!reopened.quit);
    reopened.handle_key(press(KeyCode::F(6)), 5);
    assert!(reopened.confirm_quit);
    reopened.handle_key(press(KeyCode::Char('y')), 5);
    assert!(reopened.quit);
}

#[test]
fn shipped_default_quit_binding_is_ctrl_shift_q_and_ctrl_c_never_quits() {
    let mut app = App::new();
    assert!(
        app.shortcuts
            .preferences()
            .contains("Ctrl+Shift+q = Ctrl+Shift+q\n")
    );
    assert!(!app.shortcuts.preferences().contains("Ctrl+c = Ctrl+c\n"));
    let quit = KeyEvent::new(
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    app.handle_key(quit, 5);
    assert!(app.confirm_quit);
    assert!(!app.quit);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 5);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 5);
    assert!(!app.confirm_quit);
    assert!(!app.quit);
}

#[test]
fn legacy_shortcuts_migrate_custom_quit_but_drop_ctrl_c_default() {
    let mut migrated = App::new();
    migrated.shortcuts.restore_preferences(
        "Ctrl+c = Ctrl+c\nCtrl+Shift+q = Ctrl+Shift+q\nF12 = F12\n",
    );
    assert!(
        migrated
            .shortcuts
            .preferences()
            .contains("Ctrl+Shift+q = Ctrl+Shift+q\n")
    );
    migrated.shortcuts.restore_preferences("Ctrl+c = F6\n");
    assert!(migrated.shortcuts.preferences().contains("Ctrl+Shift+q = F6\n"));
    migrated.handle_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE), 5);
    assert!(migrated.confirm_quit);
}
