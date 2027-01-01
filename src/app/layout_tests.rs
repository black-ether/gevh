use super::persist::escape_shell;
use super::*;

#[test]
fn imported_layout_keeps_demo_tabs_and_presets_across_resize() {
    use pane::Kind;
    let mut demo = App::new();
    demo.open_prompt_workspace();
    let preset = demo.layout_preferences();
    demo.layout_presets.push(("demo".into(), preset));
    let saved = demo.layout_preferences();
    let mut imported = App::from_session(crate::session::Session::default());
    imported.restore_layout(&saved).unwrap();
    assert_eq!(imported.layout_preferences(), saved);
    assert_eq!(imported.kind_in(1), Kind::Detail);
    assert_eq!(imported.kind_in(2), Kind::Detail);
    assert!(!imported.tab_is_open(2, Kind::System));
    imported.nudge_focused(1);
    let changed = imported.layout_preferences();
    assert_ne!(changed, saved);
    demo.restore_layout(&changed).unwrap();
    assert_eq!(demo.kind_in(1), Kind::Answer);
    assert_eq!(demo.kind_in(2), Kind::System);
    assert_eq!(demo.layout_preferences(), changed);
}

#[test]
fn built_in_layout_replacement_detaches_pane_shells_and_keeps_shared_shells() {
    use pane::Kind;

    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let owner = app.win.layout.focus();
    let owned = app.focused_shell_id();
    let shared = shared_terminal(&mut app);
    app.set_kind(Kind::Detail);
    assert!(app.tab_is_open(owner, Kind::Shell(owned)));

    app.choose_layout(0);
    assert_eq!(
        app.ws.shells.keys().copied().collect::<Vec<_>>(),
        [owned, shared]
    );
    assert!(app.tab_is_open(0, Kind::Shell(shared)));
    assert!(app.ws.is_shared(shared));
    assert!(!app.ws.shells.get_mut(&shared).unwrap().exited());
    assert!(app.ws.shells.contains_key(&owned));
    assert!(!app.ws.shells.get_mut(&owned).unwrap().exited());
    assert_eq!(app.detached_terminals(), [owned]);
    app.set_kind(Kind::Shell(shared));
    app.close_focused_tab();
    assert!(!app.ws.shells.contains_key(&shared));
    assert!(app.ws.shells.contains_key(&owned));
    assert_eq!(app.detached_terminals(), [owned]);
}

#[test]
fn applying_the_current_layout_preset_keeps_its_live_shells() {
    use pane::Kind;

    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let owner = app.win.layout.focus();
    let owned = app.focused_shell_id();
    let shared = shared_terminal(&mut app);
    app.set_kind(Kind::Shell(owned));
    let saved = app.current_layout_preferences();
    app.layout_presets.push(("Split".to_owned(), saved.clone()));

    app.choose_layout(4);
    assert_eq!(app.win.layout.focus(), owner);
    assert_eq!(app.current_layout_preferences(), saved);
    assert_eq!(app.layout_presets.len(), 1);
    let shells = app.ws.shells.keys().copied().collect::<Vec<_>>();
    assert_eq!(shells, [owned, shared], "no process was recreated");
    assert!(app.ws.is_shared(shared));
    assert!(app.ws.shells.contains_key(&owned));
    assert!(!app.ws.shells.get_mut(&owned).unwrap().exited());
    assert!(app.detached_terminals().is_empty());
    assert!(app.tab_is_open(owner, Kind::Shell(owned)));
    assert!(app.tab_is_open(owner, Kind::Shell(shared)));
    assert_eq!(
        app.win.active_layout,
        Some(LayoutKey::Preset("Split".into()))
    );
}

#[test]
fn rejected_layout_replacement_preserves_pane_shells() {
    use pane::Kind;

    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let owner = app.win.layout.focus();
    let owned = app.focused_shell_id();
    let saved = app.layout_preferences();
    let area = Rect::new(0, 0, 80, 20);
    app.hits.add_session_tabs.push((owner, area));
    app.tab_menu = Some((owner, area));
    app.shell_scroll_drag = Some((owner, owned, 0));

    assert!(app.restore_layout(&format!("{saved}invalid\n")).is_none());
    assert!(app
        .restore_layout(&format!("{saved}\n[preset Bad]\ninvalid\n"))
        .is_none());
    assert_eq!(app.layout_preferences(), saved);
    assert_eq!(app.win.layout.focus(), owner);
    assert_eq!(app.kind(), Kind::Shell(owned));
    assert_eq!(app.ws.shells.len(), 1);
    assert!(app.tab_is_open(owner, Kind::Shell(owned)));
    assert!(!app.ws.is_shared(owned));
    assert!(!app.ws.shells.get_mut(&owned).unwrap().exited());
    assert_eq!(app.hits.add_session_tabs, [(owner, area)]);
    assert_eq!(app.tab_menu, Some((owner, area)));
    assert_eq!(app.shell_scroll_drag, Some((owner, owned, 0)));
}

#[test]
fn direct_restore_clears_input_targets_even_when_pane_ids_are_reused() {
    let mut app = App::new();
    app.choose_layout(1);
    let pane = app.win.layout.focus();
    let area = Rect::new(2, 2, 8, 1);
    let saved = app.layout_preferences();
    app.hits.add_session_tabs.push((pane, area));
    app.tab_menu = Some((pane, area));
    app.detail_scroll_drag = Some((pane, 0));

    app.restore_layout(&saved).unwrap();

    assert_eq!(app.win.layout.focus(), pane);
    assert!(app.tab_menu.is_none());
    assert!(app.detail_scroll_drag.is_none());
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        },
        10,
    );
    assert_eq!(app.kind(), pane::Kind::Wall);
    assert!(app.extra_session_tabs(pane).is_empty());
}

use crate::bsp::{Dir, PaneId};
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

/// Adds a shell explicitly shared across panes, for the test-only sharing contract.
fn shared_terminal(app: &mut App) -> ShellId {
    let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
    let id = app.insert_shared_shell(tab);
    app.set_kind(Kind::Shell(id));
    id
}

fn open_shell_tabs(app: &App, pane: PaneId) -> Vec<ShellId> {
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

fn pane_pending_shells(app: &App, pane: PaneId) -> Vec<ShellId> {
    open_shell_tabs(app, pane)
        .into_iter()
        .filter(|shell| app.win.pending_shells.contains_key(shell))
        .collect()
}

/// A shell that is not the launching shell, so a test can prove two types are kept apart.
#[cfg(windows)]
fn other_shell() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("ComSpec").expect("ComSpec is set"))
}

#[cfg(not(windows))]
fn other_shell() -> std::path::PathBuf {
    // The fixture needs a real shell that differs from the detected default:
    // on hosts whose default already is /bin/sh (e.g. Linux launched under
    // dash), returning /bin/sh would make the two "types" identical.
    let default = crate::shell::executable();
    [
        "/bin/bash",
        "/bin/zsh",
        "/bin/sh",
        "/usr/bin/bash",
        "/usr/bin/zsh",
    ]
    .into_iter()
    .map(std::path::PathBuf::from)
    .find(|path| path.is_file() && *path != default)
    .expect("the test needs a second installed shell distinct from the default")
}

fn shells_of(app: &App, pane: PaneId) -> Vec<std::path::PathBuf> {
    app.pane_terminals(pane)
        .iter()
        .map(|id| app.ws.shells[id].shell_path().to_path_buf())
        .collect()
}

#[test]
fn terminal_tabs_remember_which_shell_they_run() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let b = app.win.layout.focus();

    let default = crate::shell::executable();
    let other = other_shell();
    app.win.layout.set_focus(a);
    app.try_open_shell(&default).unwrap();
    app.try_open_shell(&other).unwrap();
    app.win.layout.set_focus(b);
    app.try_open_shell(&other).unwrap();
    // Pane A owns exactly the two types the test opened; pane B keeps the shell its split
    // gave it and then the one opened there.
    let before_a = shells_of(&app, a);
    let before_b = shells_of(&app, b);
    assert_eq!(before_a, [default.clone(), other.clone()]);
    assert_eq!(before_b, [default.clone(), other.clone()]);
    assert_ne!(before_a[0], before_a[1], "two different shell types");

    let saved = app.layout_preferences();
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();

    assert_eq!(
        shells_of(&reopened, a),
        before_a,
        "the two types in one panel come back in order"
    );
    assert_eq!(
        shells_of(&reopened, b),
        before_b,
        "the other panel's terminals come back with their own types"
    );
}

/// A saved layout with a single pane, written by hand so the file can say exactly what the
/// test needs to read.
fn hand_written(line: &str) -> String {
    format!("focus 0\npane 0\n\n{line}")
}

fn shell_token(path: &std::path::Path) -> String {
    format!("terminal@{}", escape_shell(&path.to_string_lossy()))
}

#[cfg(windows)]
fn powershell_shell() -> Option<std::path::PathBuf> {
    [
        "C:/Program Files/PowerShell/7/pwsh.exe",
        "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
    ]
    .into_iter()
    .map(std::path::PathBuf::from)
    .find(|path| path.is_file())
}

#[cfg(not(windows))]
fn powershell_shell() -> Option<std::path::PathBuf> {
    None
}

#[test]
fn an_explicit_saved_shell_ignores_the_default_shell() {
    // Field 2 stays the generic name; the strip carries the shell.
    let explicit = other_shell();
    let line = format!(
        "0|terminal||session,answer,system|detail,terminal,{}|1",
        shell_token(&explicit)
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line))
        .expect("the saved layout loads");
    app.open_restored_terminals();

    assert_eq!(
        shells_of(&app, 0),
        [crate::shell::executable(), explicit],
        "the generic token follows the default, the explicit one does not"
    );
}

#[test]
fn a_generic_terminal_token_still_restores_the_default_shell() {
    // Exactly the token 81257e6 wrote.
    let mut app = App::new();
    app.restore_layout(&hand_written(
        "0|terminal||session,answer,system|detail,terminal|1",
    ))
    .expect("a pre-shell layout still loads");
    app.open_restored_terminals();

    assert_eq!(shells_of(&app, 0), [crate::shell::executable()]);
    assert!(app.ws.missing_shells.is_empty());
}

#[test]
fn each_panel_restores_its_own_shell_type() {
    let default = crate::shell::executable();
    let other = other_shell();
    let mut expected = vec![default.clone(), other.clone()];
    if let Some(powershell) = powershell_shell() {
        expected.push(powershell);
    }
    assert!(
        expected
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            >= 2,
        "the test needs at least two shell types"
    );

    let mut app = App::new();
    let first = app.win.layout.focus();
    let mut panes = vec![first];
    for path in expected.iter().skip(1) {
        app.win.layout.set_focus(*panes.last().unwrap());
        app.split_focused(crate::bsp::Dir::Horizontal);
        let pane = app.win.layout.focus();
        app.try_open_shell(path).unwrap();
        panes.push(pane);
    }
    // Pane one holds the default shell and the second type.
    app.win.layout.set_focus(first);
    app.try_open_shell(&expected[0]).unwrap();
    app.try_open_shell(&expected[1]).unwrap();

    let saved = app.layout_preferences();
    let before: Vec<_> = panes.iter().map(|pane| shells_of(&app, *pane)).collect();
    assert!(saved.contains(&shell_token(&expected[0])));
    assert!(saved.contains(&shell_token(&expected[1])));

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    let after: Vec<_> = panes
        .iter()
        .map(|pane| shells_of(&reopened, *pane))
        .collect();
    assert_eq!(after, before, "every panel keeps its own shell types");
    assert_eq!(shells_of(&reopened, first), [default, other]);
}

#[test]
fn an_unavailable_saved_shell_is_reported_not_replaced() {
    let present = crate::shell::executable();
    let absent = if cfg!(windows) {
        std::path::PathBuf::from("C:/gevh/definitely/not/here/missing.exe")
    } else {
        std::path::PathBuf::from("/gevh/definitely/not/here/missing")
    };
    let line = format!(
        "0|terminal||session,answer,system|detail,{},{}|2",
        shell_token(&present),
        shell_token(&absent)
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line)).unwrap();
    app.open_restored_terminals();

    // The missing shell is a tab of its own, not a replacement and not a silent default.
    let terminals = app.pane_terminals(0);
    assert_eq!(terminals.len(), 2, "both slots are still there");
    assert_eq!(app.ws.shells[&terminals[0]].shell_path(), present.as_path());
    assert!(
        !app.ws.shells.contains_key(&terminals[1]),
        "nothing was started for the missing shell"
    );
    let missing = app
        .missing_shell(terminals[1])
        .expect("the failure is recorded");
    assert_eq!(missing.path, absent);
    assert!(app.tab_is_open(0, pane::Kind::Shell(terminals[1])));
    assert!(!missing.error.is_empty());
    assert_eq!(app.kind_in(0), pane::Kind::Shell(terminals[1]));

    // The strip names it, and the pane body explains it.
    let title = app.terminal_title(terminals[1]).unwrap();
    assert!(title.contains("unavailable"), "strip title: {title}");
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let text = terminal.backend().to_string();
    assert!(text.contains("shell unavailable"), "body:\n{text}");
    assert!(
        text.contains(absent.file_name().unwrap().to_str().unwrap()),
        "body names the missing shell:\n{text}"
    );
    // The working terminal in the same pane is untouched.
    assert!(app.ws.shells.contains_key(&terminals[0]));
}

#[test]
fn restored_terminal_tabs_reserve_unique_shell_ids_before_spawning() {
    let default = crate::shell::executable();
    let other = other_shell();
    let line = format!(
        "0|terminal||session,answer,system|detail,{},{}|2",
        shell_token(&default),
        shell_token(&other)
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line))
        .expect("the saved layout loads");
    let tabs: Vec<ShellId> = app
        .win
        .tab_strip(0)
        .unwrap()
        .tabs()
        .iter()
        .filter_map(|tab| match tab.kind() {
            TabKind::Shell(shell) => Some(shell),
            _ => None,
        })
        .collect();
    assert_eq!(tabs.len(), 2);
    assert_ne!(tabs[0], tabs[1]);
    assert!(app.ws.shells.is_empty(), "restoring must not spawn yet");
    assert_eq!(
        app.win
            .pending_shells
            .get(&tabs[0])
            .and_then(|pending| pending.executable.clone()),
        Some(default.clone())
    );
    assert_eq!(
        app.win
            .pending_shells
            .get(&tabs[1])
            .and_then(|pending| pending.executable.clone()),
        Some(other.clone())
    );

    app.open_restored_terminals();

    assert!(app.win.pending_shells.is_empty());
    assert_eq!(
        app.ws.shells[&tabs[0]].shell_path(),
        default.as_path(),
        "each restored tab resolves the shell reserved for it"
    );
    assert_eq!(app.ws.shells[&tabs[1]].shell_path(), other.as_path());
}

#[test]
fn presets_keep_each_terminals_shell() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    app.try_open_shell(&other_shell()).unwrap();
    let before = shells_of(&app, pane);
    let old_ids = app.pane_terminals(pane);
    let body = app.current_layout_preferences();
    app.layout_presets.push(("Shells".to_owned(), body.clone()));

    app.choose_layout(0);
    assert_eq!(app.ws.shells.len(), 2);
    assert!(app.detached_terminals().is_empty());
    assert_eq!(app.win.shell_placement_count(old_ids[0]), 1);
    assert!(app.ws.shells.get_mut(&old_ids[0]).unwrap().exit.is_none());
    assert!(!app.tab_is_open(pane, pane::Kind::Shell(old_ids[0])));
    app.choose_layout(4);

    assert_eq!(
        shells_of(&app, pane),
        before,
        "the preset restores both types"
    );
    let new_ids = app.pane_terminals(pane);
    assert_eq!(
        new_ids, old_ids,
        "returning to the layout reuses its running terminals"
    );
    assert_eq!(app.current_layout_preferences(), body);
    assert_eq!(app.ws.shells.len(), 2);
    assert!(app.detached_terminals().is_empty());

    let mut reopened = App::new();
    reopened.restore_layout(&app.layout_preferences()).unwrap();
    reopened.open_restored_terminals();
    assert_eq!(shells_of(&reopened, pane), before);
}

#[test]
fn zooming_does_not_change_a_terminals_shell() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    app.try_open_shell(&other_shell()).unwrap();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let before = shells_of(&app, pane);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();

    app.win.layout.set_focus(pane);
    app.toggle_zoom();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert_eq!(app.zoomed(), Some(pane));
    assert_eq!(shells_of(&app, pane), before);

    app.toggle_zoom();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert_eq!(shells_of(&app, pane), before);
}

/// One token per open tab, in strip order, using the persisted vocabulary.
fn tab_tokens(app: &App, pane: PaneId) -> Vec<String> {
    app.open_tabs(pane)
        .map(|kind| match kind {
            Kind::Shell(_) => "terminal".to_owned(),
            kind => kind.config_name().expect("named tab"),
        })
        .collect()
}

fn active_token(app: &App, pane: PaneId) -> String {
    match app.kind_in(pane) {
        Kind::Shell(_) => "terminal".to_owned(),
        kind => kind.config_name().expect("named tab"),
    }
}

/// Adds a private shell tab to `pane` and returns its kind.
fn open_terminal(app: &mut App, pane: PaneId) -> Kind {
    let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
    let id = app.insert_shell(tab, pane);
    let kind = Kind::Shell(id);
    app.set_kind_in(pane, kind);
    kind
}

#[test]
fn session_tab_duplicates_and_active_index_survive() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let b = app.win.layout.focus();
    app.add_session_tab(b);
    app.add_session_tab(b);
    open_terminal(&mut app, b);
    let saved = app.layout_preferences();
    let before = (tab_tokens(&app, a), tab_tokens(&app, b));
    assert_eq!(
        before.1,
        ["session-1", "session-2", "terminal", "terminal"],
        "two Session views and two terminals, in creation order"
    );

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();

    assert_eq!(tab_tokens(&reopened, a), before.0);
    assert_eq!(tab_tokens(&reopened, b), before.1);
    // The last terminal was active, and it is the last one again after the relaunch.
    let terminals = reopened.pane_terminals(b);
    assert_eq!(terminals.len(), 2);
    assert_eq!(reopened.kind_in(b), Kind::Shell(terminals[1]));
    assert_eq!(reopened.layout_preferences(), saved);
}

#[test]
fn closed_default_tabs_stay_closed_across_a_relaunch() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.set_kind_in(a, Kind::Answer);
    app.close_focused_tab();
    app.set_kind_in(a, Kind::System);
    app.close_focused_tab();
    app.set_kind_in(a, Kind::Wall);
    let saved = app.layout_preferences();

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();

    assert_eq!(reopened.kind_in(a), Kind::Wall);
    assert!(reopened.tab_is_open(a, Kind::Wall));
    assert!(reopened.tab_is_open(a, Kind::Detail));
    assert!(
        !reopened.tab_is_open(a, Kind::Answer),
        "closed stays closed"
    );
    assert!(!reopened.tab_is_open(a, Kind::System));
    assert_eq!(reopened.layout_preferences(), saved);

    // They must not creep back on the next cycle either.
    let mut third = App::new();
    third
        .restore_layout(&reopened.layout_preferences())
        .unwrap();
    assert!(!third.tab_is_open(a, Kind::Answer));
    assert!(!third.tab_is_open(a, Kind::System));
}

#[test]
fn saving_while_zoomed_keeps_the_split_layout() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    app.split_focused(Dir::Vertical);
    app.win.layout.set_focus(a);
    let saved = app.layout_preferences();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();

    app.toggle_zoom();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    assert_eq!(app.zoomed(), Some(a));

    assert_eq!(
        app.layout_preferences(),
        saved,
        "zoom is presentation only, so it cannot leak into the saved layout"
    );
    let mut reopened = App::new();
    reopened.restore_layout(&app.layout_preferences()).unwrap();
    reopened.open_restored_terminals();
    assert_eq!(
        reopened.win.layout.pane_count(),
        3,
        "the split, not the zoom"
    );
    assert_eq!(
        reopened.win.layout.preferences(),
        app.win.layout.preferences()
    );
}

#[test]
fn built_in_layout_replacement_drops_obsolete_pending_shell_reservations() {
    let line = format!(
        "0|terminal||session,answer,system|detail,{}|1",
        shell_token(&crate::shell::executable())
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line)).unwrap();
    assert_eq!(app.win.pending_shells.len(), 1);

    app.choose_layout(0);

    assert!(
        app.win.pending_shells.is_empty(),
        "the replaced layout's reservations are obsolete"
    );
    assert!(app.ws.shells.is_empty(), "a built-in switch spawns nothing");
}

#[test]
fn presets_carry_their_panels_tabs() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let b = app.win.layout.focus();
    app.set_kind_in(b, Kind::Detail);
    app.add_session_tab(b);
    open_terminal(&mut app, b);
    app.set_kind_in(a, Kind::Wall);
    let body = app.current_layout_preferences();
    let tabs = tab_tokens(&app, b);
    let old_ids = app.pane_terminals(b);
    app.layout_presets.push(("Tabs".to_owned(), body.clone()));

    app.choose_layout(0);
    assert_eq!(app.win.layout.pane_count(), 1);
    assert!(app.detached_terminals().is_empty());
    assert_eq!(app.ws.shells.len(), 2);
    assert!(old_ids
        .iter()
        .all(|&shell| app.win.shell_placement_count(shell) == 1));

    app.choose_layout(4);
    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.current_layout_preferences(), body);
    assert_eq!(
        tab_tokens(&app, b),
        tabs,
        "the preset brings its terminals back"
    );
    assert_eq!(
        app.pane_terminals(b),
        old_ids,
        "the preset reuses its live terminals instead of spawning duplicates"
    );
    assert_eq!(app.ws.shells.len(), 2);
    assert!(app.detached_terminals().is_empty());

    let mut reopened = App::new();
    reopened.restore_layout(&app.layout_preferences()).unwrap();
    reopened.open_restored_terminals();
    assert_eq!(reopened.current_layout_preferences(), body);
    assert_eq!(reopened.layout_presets.len(), 1);
}

#[test]
fn terminal_names_stay_unique_and_preserved_across_layout_switches() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let first = app.focused_shell_id();
    let base = app.terminal_title(first).unwrap();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let second = app.focused_shell_id();
    assert_eq!(app.terminal_title(second), Some(format!("{base}-2")));
    let alpha = app.current_layout_preferences();
    app.layout_presets
        .push(("Alpha names".to_owned(), alpha.clone()));

    app.choose_layout(0);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let third = app.focused_shell_id();
    assert_eq!(
        app.terminal_title(third),
        Some(format!("{base}-3")),
        "names hidden in another layout continue to reserve uniqueness"
    );
    assert!(app.rename_shell(third, Some(base.clone())).is_err());
    assert!(app
        .rename_shell(third, Some(format!("{base}-2")))
        .is_err());
    app.rename_shell(third, Some("Visible Only".into())).unwrap();

    app.choose_layout(4);
    assert_eq!(app.terminal_title(first).as_deref(), Some(base.as_str()));
    assert_eq!(
        app.terminal_title(second),
        Some(format!("{base}-2"))
    );
    assert_eq!(app.ws.shells.keys().copied().collect::<Vec<_>>(), [first, second, third]);

    app.choose_layout(0);
    assert_eq!(
        app.terminal_title(third).as_deref(),
        Some("Visible Only")
    );
    assert!(app.rename_shell(third, Some(base.clone())).is_err());
    assert!(app
        .rename_shell(third, Some(format!("{base}-2")))
        .is_err());

    let saved = app.layout_preferences();
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    let restored = reopened.pane_terminals(pane);
    assert_eq!(restored.len(), 1);
    assert_eq!(
        reopened.terminal_title(restored[0]).as_deref(),
        Some("Visible Only")
    );
    reopened.choose_layout(4);
    assert_eq!(reopened.pane_terminals(pane).len(), 2);
    let names: Vec<_> = reopened
        .pane_terminals(pane)
        .into_iter()
        .map(|shell| reopened.terminal_title(shell).unwrap())
        .collect();
    assert_eq!(names, [base.clone(), format!("{base}-2")]);
}

#[test]
fn duplicate_names_in_persisted_layouts_restore_deterministically() {
    let first = crate::shell::executable();
    let second = other_shell();
    let line = format!(
        "0|terminal||session,answer,system|detail,{},{}|2|1:g=1&s=0&t=Duplicate;2:g=2&s=0&t=Duplicate",
        shell_token(&first),
        shell_token(&second)
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line))
        .expect("duplicate persisted names still load deterministically");
    let pending = pane_pending_shells(&app, 0);
    assert_eq!(pending.len(), 2);
    assert_eq!(app.terminal_title(pending[0]).as_deref(), Some("Duplicate"));
    assert_eq!(app.terminal_title(pending[1]).as_deref(), Some("Duplicate-2"));
    app.open_restored_terminals();
    let restored = app.pane_terminals(0);
    assert_eq!(app.terminal_title(restored[0]).as_deref(), Some("Duplicate"));
    assert_eq!(app.terminal_title(restored[1]).as_deref(), Some("Duplicate-2"));
    let saved = app.layout_preferences();
    assert!(saved.contains("t=Duplicate"), "{saved}");
    assert!(saved.contains("t=Duplicate-2"), "{saved}");

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    let restored_again = reopened.pane_terminals(0);
    assert_eq!(reopened.terminal_title(restored_again[0]).as_deref(), Some("Duplicate"));
    assert_eq!(reopened.terminal_title(restored_again[1]).as_deref(), Some("Duplicate-2"));
    assert_eq!(reopened.layout_preferences(), saved);
    assert_eq!(
        reopened.layout_preferences(),
        saved,
        "duplicate resolution is deterministic across saved reloads"
    );

    // A name already used by a detached resource forces the restored slot to
    // take the next unique suffix instead of aliasing it.
    let mut occupied = App::new();
    let pane = occupied.win.layout.focus();
    occupied.try_open_shell(&first).unwrap();
    let old = occupied.focused_shell_id();
    occupied.rename_shell(old, Some("Duplicate".into())).unwrap();
    let single = format!(
        "0|terminal||session,answer,system|detail,{}|1|1:g=1&s=0&t=Duplicate",
        shell_token(&second)
    );
    occupied.restore_layout(&hand_written(&single)).unwrap();
    let pending = pane_pending_shells(&occupied, pane);
    assert_eq!(pending.len(), 1);
    assert_eq!(
        occupied.terminal_title(pending[0]).as_deref(),
        Some("Duplicate-2")
    );
    assert_eq!(
        occupied.terminal_title(old).as_deref(),
        Some("Duplicate")
    );
    occupied.open_restored_terminals();
    assert_eq!(occupied.detached_terminals(), [old]);
    let names: std::collections::HashSet<_> = occupied
        .list_terminals()
        .into_iter()
        .map(|terminal| terminal.title)
        .collect();
    assert_eq!(names.len(), 2, "detached and restored resources stay unique");
}

#[test]
fn legacy_four_field_layouts_still_load() {
    let mut app = App::new();
    let legacy =
        "focus 1\nhorizontal 0.5\npane 0\npane 1\n\n0|session||\n1|detail||answer,system\n";
    app.restore_layout(legacy)
        .expect("an older file still loads");

    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.kind_in(0), Kind::Wall);
    assert_eq!(app.kind_in(1), Kind::Detail);
    assert!(app.tab_is_open(1, Kind::Wall));
    assert!(!app.tab_is_open(1, Kind::Answer));
    assert!(!app.tab_is_open(1, Kind::System));
    assert!(app.ws.shells.is_empty(), "an older file has no terminals");

    // The next save writes the wider line without changing what it means.
    let upgraded = app.layout_preferences();
    assert!(upgraded.lines().all(|line| line.split('|').count() != 4));
    let mut reopened = App::new();
    reopened.restore_layout(&upgraded).unwrap();
    assert_eq!(reopened.layout_preferences(), upgraded);
    assert_eq!(reopened.kind_in(1), Kind::Detail);
    assert!(!reopened.tab_is_open(1, Kind::Answer));
}

#[test]
fn unreadable_tab_entries_fall_back_to_the_older_fields() {
    let mut app = App::new();
    let mixed = "focus 0\nhorizontal 0.5\npane 0\npane 1\n\n0|session|||session,detail|0\n1|detail|||garbage,body|0\n";
    app.restore_layout(mixed)
        .expect("one unreadable strip must not cost the workspace");

    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.kind_in(0), Kind::Wall);
    assert_eq!(app.kind_in(1), Kind::Detail);
    assert!(app.tab_is_open(1, Kind::Wall));
    assert!(app.tab_is_open(1, Kind::Answer));

    // A line that is neither four nor six fields still rejects the file.
    assert!(app
        .restore_layout("focus 0\npane 0\n\n0|session|||\n")
        .is_none());
    assert_eq!(app.win.layout.pane_count(), 2);
}

#[test]
fn repeated_relaunches_neither_duplicate_nor_lose_tabs() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let b = app.win.layout.focus();
    app.set_kind_in(b, Kind::Detail);
    open_terminal(&mut app, b);
    app.add_session_tab(b);
    let expected = (tab_tokens(&app, a), tab_tokens(&app, b));
    let mut saved = app.layout_preferences();

    for cycle in 0..4 {
        let mut next = App::new();
        next.restore_layout(&saved).unwrap();
        next.open_restored_terminals();
        assert_eq!(tab_tokens(&next, a), expected.0, "cycle {cycle}");
        assert_eq!(tab_tokens(&next, b), expected.1, "cycle {cycle}");
        let resaved = next.layout_preferences();
        assert_eq!(resaved, saved, "cycle {cycle} must be idempotent");
        saved = resaved;
    }
}

#[test]
fn panel_tabs_survive_a_relaunch() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let b = app.win.layout.focus();
    app.split_focused(Dir::Vertical);
    let c = app.win.layout.focus();

    // Panel A: [Session] [Detail], Detail active.
    app.set_kind_in(a, Kind::Detail);
    // Panel B: [Detail] [Terminal] [Terminal], the second Terminal active.
    let first = match app.kind_in(b) {
        Kind::Shell(id) => Kind::Shell(id),
        other => panic!("the split shell tab is missing: {other:?}"),
    };
    app.set_kind_in(b, Kind::Detail);
    let second = open_terminal(&mut app, b);
    assert_ne!(first, second);
    // Panel C: [Session] [Detail], Session active.
    app.set_kind_in(c, Kind::Detail);
    app.set_kind_in(c, Kind::Wall);

    let expected: Vec<_> = [a, b, c]
        .into_iter()
        .map(|pane| (tab_tokens(&app, pane), active_token(&app, pane)))
        .collect();
    assert_eq!(
        expected[0],
        (
            // A pane that was never split keeps every default tab open.
            ["session", "detail", "answer", "system", "changes"]
                .map(str::to_owned)
                .to_vec(),
            "detail".to_owned()
        )
    );
    assert_eq!(
        expected[1],
        (
            vec![
                "detail".to_owned(),
                "terminal".to_owned(),
                "terminal".to_owned()
            ],
            "terminal".to_owned()
        ),
        "two terminals and Detail, in strip order"
    );
    assert_eq!(
        expected[2],
        (
            vec![
                "session".to_owned(),
                "detail".to_owned(),
                "terminal".to_owned()
            ],
            "session".to_owned()
        ),
        "an inactive terminal tab still belongs to its pane"
    );

    let saved = app.layout_preferences();
    let mut reopened = App::new();
    reopened
        .restore_layout(&saved)
        .expect("the saved layout loads");
    reopened.open_restored_terminals();

    let actual: Vec<_> = [a, b, c]
        .into_iter()
        .map(|pane| (tab_tokens(&reopened, pane), active_token(&reopened, pane)))
        .collect();
    assert_eq!(actual, expected, "every panel comes back tab for tab");
    assert_eq!(reopened.layout_preferences(), saved);
}

#[test]
fn enter_defaults_to_detach_and_close_needs_selection() {
    let mut app = App::new();
    app.confirm_quit = true;
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
    assert!(app.take_detach_request());
    assert!(!app.quit);
    assert!(!app.confirm_quit);

    app.confirm_quit = true;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), 20);
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
    assert!(app.quit);
    assert!(!app.confirm_quit);
}

#[test]
fn named_presets_round_trip_and_restore_geometry() {
    let mut app = App::new();
    app.choose_layout(1);
    let columns = app.current_layout_preferences();
    app.choose_layout(4);
    app.handle_paste("My columns");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
    app.choose_layout(0);
    let saved = app.layout_preferences();
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    assert_eq!(reopened.layout_preferences(), saved);
    reopened.choose_layout(4);
    assert_eq!(reopened.current_layout_preferences(), columns);
    assert_eq!(reopened.layout_presets.len(), 1);
    for index in 0..4 {
        reopened.choose_layout(index);
        assert_eq!(reopened.win.layout.pane_count(), [1, 2, 2, 3][index]);
    }
}

#[test]
fn layout_preferences_restore_splits_focus_and_panel_tabs() {
    use crate::bsp::Dir;

    let mut original = App::new();
    original.open_prompt_workspace();
    original.split_focused(Dir::Horizontal);
    let focused = original.win.layout.focus();
    original.nudge_focused(1);
    original.set_kind(pane::Kind::Wall);
    original.close_focused_tab();
    original.add_session_tab(focused);
    let saved = original.layout_preferences();

    let dir = crate::temp::TestDir::new("layout");
    let path = dir.join("layout.conf");
    crate::appearance::save_preferences(&path, &saved).unwrap();
    let mut reopened = App::new();
    reopened
        .restore_layout(&std::fs::read_to_string(&path).unwrap())
        .unwrap();
    // Shells are processes, so a restored layout asks for them and this step starts them.
    reopened.open_restored_terminals();
    std::fs::remove_file(path).unwrap();

    assert_eq!(reopened.layout_preferences(), saved);
    assert_eq!(reopened.win.layout.focus(), focused);
    assert_eq!(reopened.kind(), pane::Kind::SessionTab(1));
    assert!(!reopened.tab_is_open(focused, pane::Kind::Wall));
    assert!(reopened.restore_layout("focus 0\npane 1\n").is_none());
    assert_eq!(reopened.layout_preferences(), saved);
    reopened.split_focused(Dir::Vertical);
    assert_ne!(reopened.win.layout.focus(), focused);
    assert_eq!(
        reopened.win.layout.pane_count(),
        original.win.layout.pane_count() + 1
    );
}

/// Pane 0 must be the wall from the first frame and stay that way through every way a session
/// can be reset. This is the bug where the wall vanished and only the panes were left.
#[test]
fn the_wall_pane_survives_a_restart() {
    let mut app = App::new();
    assert_eq!(app.kind_in(0), pane::Kind::Wall, "fresh app shows the wall");
    app.restart_session(Mode::Stress);
    assert_eq!(
        app.kind_in(0),
        pane::Kind::Wall,
        "stress mode keeps the wall"
    );
    app.restart_session(Mode::Live);
    assert_eq!(
        app.kind_in(0),
        pane::Kind::Wall,
        "restart by `r` keeps the wall"
    );
}

#[test]
fn clicking_a_wall_node_updates_the_detail_pane_in_place() {
    use ratatui::backend::TestBackend;

    let mut app = App::new();
    app.restart_session(Mode::Stress);
    assert!(app.ws.shells.is_empty());
    let detail = app
        .win
        .layout
        .split(0, crate::bsp::Dir::Horizontal, 0.62)
        .unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    assert_eq!(app.win.layout.pane_count(), 2);
    let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 34)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    let (event, rect) = app.hits.blocks[0];

    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );

    assert_eq!(app.view().sel, Some(event));
    assert_eq!(app.kind_in(0), pane::Kind::Wall);
    assert_eq!(app.kind_in(detail), pane::Kind::Detail);
    assert_eq!(app.win.layout.focus(), 0);
    let marker = format!("#{} ", app.events()[event].id);
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(terminal.backend().to_string().contains(&marker));
}

#[test]
fn custom_executable_arguments_name_and_launch_directory_round_trip() {
    use crate::pty::ShellOptions;

    let mut app = App::new();
    let pane = app.win.layout.focus();
    let exe = other_shell();
    let directory = crate::temp::TestDir::new("shell-launch-dir");
    #[cfg(windows)]
    let args = vec!["/d".to_owned(), "/q".to_owned()];
    #[cfg(not(windows))]
    let args = vec!["-i".to_owned()];
    let options = ShellOptions {
        args: args.clone(),
        title: Some("Build shell".to_owned()),
        working_directory: Some(directory.path().to_path_buf()),
    };
    app.try_open_shell_with_options(&exe, &options).unwrap();
    let shell = app.focused_shell_id();
    let persisted = app.terminal_options(shell);
    assert_eq!(persisted.args, args);
    assert_eq!(persisted.title.as_deref(), Some("Build shell"));
    assert!(persisted.working_directory.is_some());
    assert_eq!(app.terminal_title(shell).as_deref(), Some("Build shell"));
    assert!(app.tab_is_open(pane, Kind::Shell(shell)));
    // Mixed non-terminal and terminal tabs keep their order and active shell.
    assert_eq!(app.kind_in(pane), Kind::Shell(shell));
    let saved = app.layout_preferences();

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    let restored_tabs = pane_pending_shells(&reopened, pane);
    assert_eq!(restored_tabs.len(), 1);
    let pending = reopened.win.pending_shells.get(&restored_tabs[0]).unwrap();
    assert_eq!(pending.executable.as_deref(), Some(exe.as_path()));
    assert_eq!(pending.options, persisted);
    assert_eq!(
        reopened.terminal_title(restored_tabs[0]).as_deref(),
        Some("Build shell")
    );
    assert_eq!(reopened.layout_preferences(), saved);

    reopened.open_restored_terminals();
    let live = reopened.pane_terminals(pane);
    assert_eq!(live.len(), 1);
    let tab = &reopened.ws.shells[&live[0]];
    assert_eq!(tab.shell_path(), exe.as_path());
    assert_eq!(tab.options().args, args);
    assert_eq!(tab.options(), &persisted);
    assert_eq!(
        reopened.terminal_title(live[0]).as_deref(),
        Some("Build shell")
    );
    assert_eq!(reopened.layout_preferences(), saved);
}

#[test]
fn shared_shell_tabs_restore_as_one_fresh_shell_and_keep_shared_ownership() {
    let mut app = App::new();
    let a = app.win.layout.focus();
    app.split_focused(Dir::Horizontal);
    let b = app.win.layout.focus();
    let _shared = shared_terminal(&mut app);
    let saved = app.layout_preferences();
    assert!(saved.contains("s=1"));

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    let a_shells = open_shell_tabs(&reopened, a);
    let b_shells = open_shell_tabs(&reopened, b);
    assert_eq!(a_shells.len(), 1);
    assert_eq!(
        b_shells.len(),
        2,
        "pane B keeps its owned shell and the shared tab"
    );
    assert!(
        b_shells.contains(&a_shells[0]),
        "saved shared tabs use one identity"
    );
    assert!(reopened.ws.is_shared(a_shells[0]));
    assert!(
        reopened.ws.shells.is_empty(),
        "restore reserves without spawning"
    );
    assert_eq!(reopened.win.pending_shells.len(), 2);
    assert_eq!(reopened.layout_preferences(), saved);

    reopened.open_restored_terminals();
    let restored_shared = a_shells[0];
    assert!(reopened.ws.shells.contains_key(&restored_shared));
    assert!(reopened.ws.is_shared(restored_shared));
    assert_eq!(open_shell_tabs(&reopened, a), [restored_shared]);
    assert!(open_shell_tabs(&reopened, b).contains(&restored_shared));

    // Closing one attachment while the other pane still selects the shared
    // shell keeps one running process; closing the last selected attachment
    // releases it.
    reopened.win.layout.set_focus(b);
    reopened.set_kind_in(b, Kind::Shell(restored_shared));
    reopened.win.layout.set_focus(a);
    reopened.set_kind_in(a, Kind::Shell(restored_shared));
    reopened.close_focused_tab();
    assert!(!open_shell_tabs(&reopened, a).contains(&restored_shared));
    assert!(reopened.ws.shells.contains_key(&restored_shared));
    assert!(open_shell_tabs(&reopened, b).contains(&restored_shared));
    reopened.win.layout.set_focus(b);
    reopened.set_kind_in(b, Kind::Shell(restored_shared));
    reopened.close_focused_tab();
    assert!(!reopened.ws.shells.contains_key(&restored_shared));
}

#[test]
fn closing_a_shell_before_saving_removes_only_that_tab() {
    let default = crate::shell::executable();
    let other = other_shell();
    let line = format!(
        "0|terminal||session,answer,system|detail,{},{}|2",
        shell_token(&default),
        shell_token(&other)
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line)).unwrap();
    assert_eq!(app.win.pending_shells.len(), 2);
    app.close_focused_tab();
    assert_eq!(app.win.pending_shells.len(), 1);
    let saved = app.layout_preferences();
    assert!(saved.contains(&shell_token(&default)));
    assert!(!saved.contains(&shell_token(&other)));

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    let pending = pane_pending_shells(&reopened, 0);
    assert_eq!(pending.len(), 1);
    assert_eq!(
        reopened.win.pending_shells[&pending[0]]
            .executable
            .as_deref(),
        Some(default.as_path())
    );
}

#[test]
fn failed_shell_launch_keeps_its_configuration_and_other_tabs() {
    use crate::pty::ShellOptions;

    let absent = if cfg!(windows) {
        std::path::PathBuf::from("C:/gevh/definitely/not/here/missing.exe")
    } else {
        std::path::PathBuf::from("/gevh/definitely/not/here/missing")
    };
    let line = format!(
        "0|terminal||session,answer,system|detail,{}|1|1:g=0&s=0&a=--flag&t=Custom",
        shell_token(&absent)
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line)).unwrap();
    app.open_restored_terminals();
    let terminal = app.pane_terminals(0)[0];
    let missing = app.missing_shell(terminal).expect("launch failed visibly");
    assert_eq!(missing.path, absent);
    assert_eq!(
        missing.options,
        ShellOptions {
            args: vec!["--flag".into()],
            title: Some("Custom".into()),
            working_directory: None,
        }
    );
    assert_eq!(
        app.terminal_title(terminal).as_deref(),
        Some("Custom unavailable")
    );
    let saved = app.layout_preferences();
    assert!(saved.contains("a=--flag"));
    assert!(saved.contains("t=Custom"));

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    let pending = pane_pending_shells(&reopened, 0);
    assert_eq!(pending.len(), 1);
    assert_eq!(
        reopened.win.pending_shells[&pending[0]].options.args,
        ["--flag"]
    );
    assert_eq!(
        reopened.win.pending_shells[&pending[0]]
            .options
            .title
            .as_deref(),
        Some("Custom")
    );
}

#[test]
fn invalid_and_duplicate_persisted_names_normalize_without_dropping_placements() {
    let shell = crate::shell::executable();
    let line = format!(
        "0|terminal||session,answer,system|detail,{},{},{},{},{}|5|1:g=1&s=0&t=Bad%09Tab%1BName;2:g=2&s=0&t=Bad%09Tab%1BName;3:g=3&s=0&t=deadbeef%3A123;4:g=4&s=0&t=-dash;5:g=5&s=0&t=123",
        shell_token(&shell),
        shell_token(&shell),
        shell_token(&shell),
        shell_token(&shell),
        shell_token(&shell),
    );
    let mut app = App::new();
    app.restore_layout(&hand_written(&line))
        .expect("invalid persisted names still load deterministically");
    let pending = pane_pending_shells(&app, 0);
    assert_eq!(pending.len(), 5, "no terminal placement may be dropped");
    let names: Vec<String> = pending
        .iter()
        .map(|id| app.terminal_title(*id).unwrap())
        .collect();
    for name in &names {
        assert!(!name.is_empty());
        assert!(!name.chars().any(char::is_control), "{name:?}");
        assert!(!name.contains(':'), "{name:?}");
        assert!(!name.starts_with('-'), "{name:?}");
        assert!(
            !name.bytes().all(|byte| byte.is_ascii_digit()),
            "numeric-only name {name:?}"
        );
    }
    let unique: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "normalized names stay unique: {names:?}");
    let saved = app.layout_preferences();
    assert!(!saved.contains("%09"), "{saved}");
    assert!(!saved.contains("%1B"), "{saved}");

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    let reopened_pending = pane_pending_shells(&reopened, 0);
    assert_eq!(reopened_pending.len(), 5, "placements survive resave/reload");
    let reopened_names: Vec<String> = reopened_pending
        .iter()
        .map(|id| reopened.terminal_title(*id).unwrap())
        .collect();
    assert_eq!(reopened_names, names, "normalization is deterministic");
    assert_eq!(reopened.layout_preferences(), saved);
}
