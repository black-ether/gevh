//! Q4-P6i: tab rename, fold arrow, unified Notepad picker, replacement and
//! detached-menu cleanup regressions.

use super::*;
use crate::temp::TestDir;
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

fn alt_w(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT), 10);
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

fn tab_rect(app: &App, pane: crate::bsp::PaneId, kind: pane::Kind) -> Rect {
    let id = app
        .tab_id_for_kind(pane, kind)
        .unwrap_or_else(|| panic!("pane {pane} has no {kind:?} tab"));
    app.hits
        .tabs
        .iter()
        .find(|(tab, owner, _)| *tab == id && *owner == pane)
        .map(|(_, _, rect)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} did not draw {kind:?}"))
}

fn right_click_tab(
    app: &mut App,
    terminal: &mut Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    kind: pane::Kind,
) -> Rect {
    draw(app, terminal);
    let rect = tab_rect(app, pane, kind);
    mouse(app, MouseButton::Right, rect.x, rect.y);
    draw(app, terminal);
    rect
}

fn menu_row_y(app: &App, label_suffix: &str) -> u16 {
    let popup = app.hits.tab_menu.expect("tab menu drawn");
    let rows = app.tab_menu_rows();
    let index = rows
        .iter()
        .position(|row| row.label.ends_with(label_suffix))
        .unwrap_or_else(|| panic!("missing menu row ending {label_suffix:?}: {rows:?}"));
    popup.y + 1 + index as u16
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

fn run_in(app: &mut App, pane: crate::bsp::PaneId, shell: ShellId, command: &str) {
    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, pane::Kind::Shell(shell));
    app.handle_paste(command);
    key(app, KeyCode::Enter);
}

fn rename_prompt(app: &mut App, title: &str) {
    if let Some(prompt) = app.shell_rename.as_mut() {
        prompt.input.text.clear();
        prompt.input.cursor = 0;
    } else if let Some(prompt) = app.note_rename.as_mut() {
        prompt.input.text.clear();
        prompt.input.cursor = 0;
    } else {
        panic!("rename prompt");
    }
    if !title.is_empty() {
        app.handle_paste(title);
    }
    key(app, KeyCode::Enter);
}

fn add_saved_note(app: &mut App, pane: crate::bsp::PaneId, title: &str, body: &str) -> NoteId {
    let tab = app.add_notepad_tab(pane);
    app.activate_tab(pane, tab);
    app.handle_paste(body);
    key(app, KeyCode::F(2));
    assert!(app.note_rename.is_some());
    rename_prompt(app, title);
    assert!(app.note_rename.is_none());
    ctrl(app, 's');
    let id = app
        .win
        .notepads
        .get(&tab)
        .and_then(|doc| doc.note_id())
        .cloned()
        .expect("persistent note id");
    app.win.layout.set_focus(pane);
    app.activate_tab(pane, tab);
    alt_w(app);
    assert!(!app.win.tab_strip(pane).unwrap().contains(tab));
    id
}

#[test]
fn shell_rename_preserves_identity_process_and_persists() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    run_in(&mut app, pane, shell, "echo BEFORE_RENAME");
    wait_for(&mut app, shell, "BEFORE_RENAME");
    let shell_path = app.ws.shells[&shell].shell_path().to_path_buf();
    let args = app.ws.shells[&shell].options().args.clone();
    let working_directory = app.ws.shells[&shell].options().working_directory.clone();

    // Make another tab active so the rename must target the right-clicked shell tab.
    app.set_kind_in(pane, pane::Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Shell(shell));
    let menu = rendered(&terminal);
    assert!(menu.contains("Rename shell"), "{menu}");
    key(&mut app, KeyCode::Char('r'));
    assert!(app.shell_rename.is_some());
    rename_prompt(&mut app, "Build shell");
    assert!(app.shell_rename.is_none());
    assert_eq!(app.terminal_title(shell).as_deref(), Some("Build shell"));
    assert_eq!(app.ws.shells[&shell].shell_path(), shell_path.as_path());
    assert_eq!(app.ws.shells[&shell].options().args, args);
    assert_eq!(
        app.ws.shells[&shell].options().working_directory,
        working_directory
    );
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(screen(&app, shell).contains("BEFORE_RENAME"));

    run_in(&mut app, pane, shell, "echo AFTER_RENAME");
    wait_for(&mut app, shell, "AFTER_RENAME");
    draw(&mut app, &mut terminal);
    assert!(rendered(&terminal).contains("Build shell"));

    let saved = app.layout_preferences();
    assert!(saved.contains("Build shell"), "{saved}");
    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    reopened.open_restored_terminals();
    let restored = reopened.pane_terminals(pane);
    assert_eq!(restored.len(), 1);
    let restored_shell = restored[0];
    assert_eq!(
        reopened.terminal_title(restored_shell).as_deref(),
        Some("Build shell")
    );

    // Clearing the custom name restores the executable-derived default.
    reopened.begin_shell_rename(restored_shell);
    rename_prompt(&mut reopened, "");
    assert!(reopened.shell_rename.is_none());
    let default = reopened.shell_default_title(restored_shell);
    assert_eq!(reopened.terminal_title(restored_shell), default);
    assert_eq!(
        reopened.terminal_title(restored_shell).as_deref(),
        Some(crate::shell::label(&crate::shell::executable()).as_ref())
    );
    let cleared = reopened.layout_preferences();
    assert!(!cleared.contains("Build shell"), "{cleared}");
}

#[test]
fn shell_rename_preserves_shared_identity_and_ownership() {
    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
    let shell = app.insert_shared_shell(tab);
    assert!(app.ws.is_shared(shell));
    let placements = app
        .win
        .tabs
        .values()
        .flat_map(|strip| strip.tabs().iter())
        .filter(|tab| tab.kind() == TabKind::Shell(shell))
        .count();
    assert_eq!(placements, 2, "shared shell has one tab per pane");
    app.begin_shell_rename(shell);
    rename_prompt(&mut app, "Shared shell");
    assert!(app.ws.is_shared(shell));
    assert!(app.ws.shells.contains_key(&shell));
    assert_eq!(app.terminal_title(shell).as_deref(), Some("Shared shell"));
    assert_eq!(
        app.win
            .tabs
            .values()
            .flat_map(|strip| strip.tabs().iter())
            .filter(|tab| tab.kind() == TabKind::Shell(shell))
            .count(),
        2
    );
}

#[test]
fn conflicting_shell_rename_keeps_prompt_and_original_name() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let first = app.focused_shell_id();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let second = app.focused_shell_id();
    app.rename_shell(first, Some("First shell".into())).unwrap();
    app.rename_shell(second, Some("Second shell".into()))
        .unwrap();
    app.begin_shell_rename(second);
    rename_prompt(&mut app, "First shell");
    let prompt = app
        .shell_rename
        .as_ref()
        .expect("conflict keeps prompt open");
    assert!(
        prompt
            .error
            .as_deref()
            .is_some_and(|error| error.contains("already in use")),
        "{:?}",
        prompt.error
    );
    assert_eq!(
        app.terminal_title(second).as_deref(),
        Some("Second shell"),
        "rejected rename leaves the old name in place"
    );
    rename_prompt(&mut app, "Third shell");
    assert!(app.shell_rename.is_none());
    assert_eq!(app.terminal_title(second).as_deref(), Some("Third shell"));
    assert_eq!(app.terminal_title(first).as_deref(), Some("First shell"));
    assert!(app.tab_is_open(pane, pane::Kind::Shell(first)));
}

#[test]
fn renamed_shell_appears_in_notepad_destination_selector() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    app.begin_shell_rename(shell);
    rename_prompt(&mut app, "Build shell");
    let destinations = app.notepad_paste_destinations();
    let destination = destinations
        .iter()
        .find(|destination| destination.shell == shell)
        .expect("running shell destination");
    assert_eq!(destination.label, "Build shell");
    assert_eq!(app.notepad_selected_paste_target(), Some(shell));

    app.add_notepad_tab(pane);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    draw(&mut app, &mut terminal);
    let text = rendered(&terminal);
    assert!(text.contains("To: Build shell"), "{text}");

    app.begin_shell_rename(shell);
    rename_prompt(&mut app, "");
    let default = crate::shell::label(&crate::shell::executable()).into_owned();
    let destinations = app.notepad_paste_destinations();
    assert_eq!(
        destinations
            .iter()
            .find(|destination| destination.shell == shell)
            .unwrap()
            .label,
        default
    );
}

#[test]
fn fold_arrow_sits_on_shell_row_and_expands_from_its_hit_region() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    draw(&mut app, &mut terminal);
    let tab = app.hits.tabs[0].2;
    mouse(&mut app, MouseButton::Right, tab.x, tab.y);
    draw(&mut app, &mut terminal);

    let popup = app.hits.tab_menu.unwrap();
    let rows = app.tab_menu_rows();
    let shell_row = rows
        .iter()
        .position(|row| {
            matches!(row.action, TabMenuAction::Type(index)
                if app.tab_types_in(pane)[index].0 == "Shell")
        })
        .expect("Shell row");
    let notepad_row = rows
        .iter()
        .position(|row| {
            matches!(row.action, TabMenuAction::Type(index)
                if app.tab_types_in(pane)[index].0 == "Notepad")
        })
        .expect("Notepad row");
    let trigger = app
        .hits
        .shell_menu_trigger
        .expect("shell submenu arrow hit target");
    assert_eq!(trigger.y, popup.y + 1 + shell_row as u16);
    assert_ne!(trigger.y, popup.y + 1 + notepad_row as u16);

    let row_text = |terminal: &Terminal<TestBackend>, y: u16| {
        let buffer = terminal.backend().buffer();
        (popup.x..popup.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
    };
    let shell_line = row_text(&terminal, trigger.y);
    assert!(shell_line.contains("Shell"), "{shell_line}");
    assert!(shell_line.contains("▸"), "{shell_line}");
    let notepad_line = row_text(&terminal, popup.y + 1 + notepad_row as u16);
    assert!(!notepad_line.contains("▸"), "{notepad_line}");

    mouse(&mut app, MouseButton::Left, trigger.x + 1, trigger.y);
    draw(&mut app, &mut terminal);
    assert!(app.shell_menu.is_some());
    let (shell_popup, _) = app.hits.shell_menu.expect("detected shells submenu");
    assert_eq!(shell_popup.x, popup.right());
    let expanded = row_text(&terminal, trigger.y);
    assert!(expanded.contains("◀"), "{expanded}");

    mouse(&mut app, MouseButton::Left, trigger.x + 1, trigger.y);
    assert!(app.shell_menu.is_none());
}

#[test]
fn unified_notepad_picker_handles_mouse_keyboard_and_open_note_identity() {
    let dir = TestDir::new("tab-note-picker");
    let notes = dir.join("notes");
    let mut app = App::new();
    app.configure_notes_directory(notes.clone());
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let alpha = add_saved_note(&mut app, pane, "Alpha", "alpha body");
    let beta = add_saved_note(&mut app, pane, "Beta", "beta body");

    // One ordinary tab to be replaced by the picker's selection.
    app.set_kind_in(pane, pane::Kind::Detail);
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Detail);
    let menu = rendered(&terminal);
    assert!(!menu.contains("Notes ("), "{menu}");
    assert!(menu.contains("Notepad"), "{menu}");
    key(&mut app, KeyCode::Char('7'));
    assert!(app.note_menu.is_some());
    draw(&mut app, &mut terminal);
    let picker = rendered(&terminal);
    assert!(picker.contains("New note"), "{picker}");
    assert!(picker.contains("Alpha"), "{picker}");
    assert!(picker.contains("Beta"), "{picker}");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("beta body"));
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 1);
    let beta_tab = focused_note_tab(&app);
    assert_eq!(
        app.win.notepads[&beta_tab].note_id(),
        Some(&beta),
        "selected saved note keeps its identity"
    );

    // Mouse: New note replaces the clicked Note tab in place.
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Notepad);
    key(&mut app, KeyCode::Char('7'));
    draw(&mut app, &mut terminal);
    let (popup, first) = app.hits.note_menu.expect("notepad picker drawn");
    assert_eq!(first, 0);
    mouse(&mut app, MouseButton::Left, popup.x + 1, popup.y + 1);
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 1);
    let fresh_tab = focused_note_tab(&app);
    assert_ne!(app.win.notepads[&fresh_tab].note_id(), Some(&beta));

    // Mouse: selecting a different saved note replaces the clicked tab.
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Notepad);
    key(&mut app, KeyCode::Char('7'));
    draw(&mut app, &mut terminal);
    let (popup, first) = app.hits.note_menu.expect("notepad picker drawn");
    let alpha_entry = app
        .saved_notes()
        .iter()
        .position(|note| note.title == "Alpha")
        .expect("Alpha saved")
        + 1;
    assert_eq!(first, 0);
    mouse(
        &mut app,
        MouseButton::Left,
        popup.x + 1,
        popup.y + 1 + (alpha_entry - first) as u16,
    );
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha body"));
    let alpha_tab = focused_note_tab(&app);
    assert_eq!(app.win.notepads[&alpha_tab].note_id(), Some(&alpha));

    // Activating an already-open note reuses its authoritative tab instead of
    // replacing another tab or creating a duplicate.
    app.add_session_tab(pane);
    let session_tab_id = app.win.tab_strip(pane).unwrap().active_tab().unwrap().id();
    assert_ne!(session_tab_id, alpha_tab);
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::SessionTab(1));
    key(&mut app, KeyCode::Char('7'));
    draw(&mut app, &mut terminal);
    let (popup, first) = app.hits.note_menu.expect("notepad picker drawn");
    let alpha_entry = app
        .saved_notes()
        .iter()
        .position(|note| note.title == "Alpha")
        .expect("Alpha saved")
        + 1;
    mouse(
        &mut app,
        MouseButton::Left,
        popup.x + 1,
        popup.y + 1 + (alpha_entry - first) as u16,
    );
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 2);
    assert_eq!(
        app.win.tab_strip(pane).unwrap().active_tab().unwrap().id(),
        alpha_tab
    );
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha body"));
    assert_eq!(
        app.win
            .notepads
            .values()
            .filter(|doc| doc.note_id() == Some(&alpha))
            .count(),
        1
    );
}

fn focused_note_tab(app: &App) -> TabId {
    let pane = app.win.layout.focus();
    app.effective_tab_id(pane)
        .filter(|_| app.kind_in(pane) == pane::Kind::Notepad)
        .expect("focused Notepad tab")
}

#[test]
fn right_click_replaces_inactive_clicked_tab_in_place_without_duplicates() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.set_kind_in(pane, pane::Kind::Detail);
    app.set_kind_in(pane, pane::Kind::Answer);
    let notepad = app.add_notepad_tab(pane);
    app.activate_tab(pane, notepad);
    let detail_id = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    let answer_id = app.tab_id_for_kind(pane, pane::Kind::Answer).unwrap();
    let before_kinds: Vec<pane::Kind> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.legacy_kind())
        .collect();
    assert_eq!(
        before_kinds,
        [pane::Kind::Detail, pane::Kind::Answer, pane::Kind::Notepad]
    );
    let pane_count = app.win.layout.pane_count();

    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Detail);
    assert_eq!(app.tab_menu_tab, Some(detail_id));
    let y = menu_row_y(&app, "Request");
    let popup = app.hits.tab_menu.unwrap();
    mouse(&mut app, MouseButton::Left, popup.x + 1, y);

    let strip = app.win.tab_strip(pane).unwrap();
    let after: Vec<_> = strip.tabs().iter().map(|tab| *tab).collect();
    assert_eq!(
        after
            .iter()
            .map(|tab| tab.legacy_kind())
            .collect::<Vec<_>>(),
        [pane::Kind::System, pane::Kind::Answer, pane::Kind::Notepad]
    );
    assert_eq!(strip.tabs().len(), before_kinds.len());
    assert_ne!(after[0].id(), detail_id);
    assert!(!strip.contains(detail_id));
    assert_eq!(after[1].id(), answer_id);
    assert_eq!(after[2].id(), notepad);
    assert_eq!(strip.active_tab().unwrap().id(), after[0].id());
    assert_eq!(app.win.layout.pane_count(), pane_count);
    assert_eq!(app.win.layout.focus(), pane);
    let system_id = after[0].id();

    // Selecting the same fixed resource does not create a duplicate tab.
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::System);
    key(&mut app, KeyCode::Char('4'));
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), before_kinds.len());
    assert_eq!(
        strip
            .tabs()
            .iter()
            .filter(|tab| tab.legacy_kind() == pane::Kind::System)
            .count(),
        1
    );
    assert_eq!(strip.tabs()[0].id(), system_id);
}

#[test]
fn plus_button_creates_an_additional_tab() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    draw(&mut app, &mut terminal);
    let before = app.win.tab_strip(pane).unwrap().tabs().len();
    let (id, plus) = app.hits.add_session_tabs[0];
    mouse(&mut app, MouseButton::Left, plus.x, plus.y);
    assert_eq!(id, pane);
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), before + 1);
    assert_eq!(app.kind_in(pane), pane::Kind::SessionTab(1));
    draw(&mut app, &mut terminal);
    let (id, plus) = app.hits.add_session_tabs[0];
    mouse(&mut app, MouseButton::Left, plus.x, plus.y);
    assert_eq!(id, pane);
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), before + 2);
    assert_eq!(app.kind_in(pane), pane::Kind::SessionTab(2));
}

#[test]
fn replacing_running_terminal_tab_detaches_without_terminating() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);
    run_in(&mut app, pane, shell, "echo STILL_ALIVE");
    wait_for(&mut app, shell, "STILL_ALIVE");
    let count_before = app.win.tab_strip(pane).unwrap().tabs().len();
    let index_before = app
        .win
        .tab_strip(pane)
        .unwrap()
        .position(app.effective_tab_id(pane).unwrap())
        .unwrap();

    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Shell(shell));
    key(&mut app, KeyCode::Char('7'));
    assert!(app.note_menu.is_some());
    key(&mut app, KeyCode::Enter);
    assert!(
        app.pending_terminal_replace.is_some(),
        "replacing a running terminal asks for confirmation"
    );
    assert!(!app.tab_is_open(pane, pane::Kind::Notepad));
    assert!(app.win.notepads.is_empty());
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);

    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), count_before);
    assert_eq!(
        strip.tabs()[index_before].kind(),
        TabKind::Notepad,
        "replacement keeps the clicked position"
    );
    assert!(!app.tab_is_open(pane, pane::Kind::Shell(shell)));
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert_eq!(app.detached_terminals(), [shell]);
    assert!(screen(&app, shell).contains("STILL_ALIVE"));
}

#[test]
fn replacing_notepad_flushes_or_retains_on_save_failure_and_conflict() {
    let dir = TestDir::new("tab-replace-note");
    let notes = dir.join("notes");
    let mut app = App::new();
    app.configure_notes_directory(notes.clone());
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let note_tab = app.add_notepad_tab(pane);
    app.handle_paste("keep exact bytes");
    let id = app
        .win
        .notepads
        .get(&note_tab)
        .and_then(|doc| doc.note_id())
        .cloned()
        .unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Notepad);
    key(&mut app, KeyCode::Char('2'));
    assert_eq!(
        std::fs::read_to_string(notes.join(format!("{}.txt", id.as_str()))).unwrap(),
        "keep exact bytes"
    );
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 1);
    assert_eq!(strip.tabs()[0].kind(), TabKind::Detail);
    assert!(!strip.contains(note_tab));

    // Blocked storage: retain the original Notepad tab and report the reason.
    let dir2 = TestDir::new("tab-replace-note-fail");
    let blocker = dir2.join("blocker");
    std::fs::write(&blocker, "not a directory").unwrap();
    let blocked = blocker.join("notes");
    let mut failing = App::new();
    failing.configure_notes_directory(blocked.clone());
    let pane2 = failing.win.layout.focus();
    empty_pane(&mut failing, pane2);
    let old_tab = failing.add_notepad_tab(pane2);
    failing.handle_paste("must keep in memory");
    let old_id = failing
        .win
        .notepads
        .get(&old_tab)
        .and_then(|doc| doc.note_id())
        .cloned()
        .unwrap();
    let mut terminal2 = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut failing, &mut terminal2, pane2, pane::Kind::Notepad);
    key(&mut failing, KeyCode::Char('2'));
    assert_eq!(failing.kind_in(pane2), pane::Kind::Notepad);
    assert_eq!(
        failing.focused_notepad_text().as_deref(),
        Some("must keep in memory")
    );
    assert_eq!(failing.win.tab_strip(pane2).unwrap().tabs().len(), 1);
    assert!(failing.win.tab_strip(pane2).unwrap().contains(old_tab));
    assert!(
        failing
            .feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("Cannot save note")
                || feedback.contains("Cannot replace tab")),
        "{:?}",
        failing.feedback
    );
    assert!(!blocked.join(format!("{}.txt", old_id.as_str())).exists());

    // External modification conflict also blocks replacement and preserves both copies.
    let dir3 = TestDir::new("tab-replace-note-conflict");
    let notes3 = dir3.join("notes");
    let mut conflict = App::new();
    conflict.configure_notes_directory(notes3.clone());
    let pane3 = conflict.win.layout.focus();
    empty_pane(&mut conflict, pane3);
    let conflict_tab = conflict.add_notepad_tab(pane3);
    conflict.handle_paste("v1");
    ctrl(&mut conflict, 's');
    let conflict_id = conflict
        .win
        .notepads
        .get(&conflict_tab)
        .and_then(|doc| doc.note_id())
        .cloned()
        .unwrap();
    let path = notes3.join(format!("{}.txt", conflict_id.as_str()));
    std::fs::write(&path, "external edit").unwrap();
    conflict.handle_paste(" + local");
    let mut terminal3 = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut conflict, &mut terminal3, pane3, pane::Kind::Notepad);
    key(&mut conflict, KeyCode::Char('2'));
    assert_eq!(conflict.kind_in(pane3), pane::Kind::Notepad);
    assert_eq!(
        conflict.focused_notepad_text().as_deref(),
        Some("v1 + local")
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert!(
        conflict
            .feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("external change")),
        "{:?}",
        conflict.feedback
    );
}

#[test]
fn replacing_session_tab_cleans_view_and_preserves_layout_and_other_tabs() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let session = app.current_session_id();
    let view = app.view_id(pane, None).unwrap();
    let session_tab = app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap();
    let detail_id = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    let answer_id = app.tab_id_for_kind(pane, pane::Kind::Answer).unwrap();
    let system_id = app.tab_id_for_kind(pane, pane::Kind::System).unwrap();
    let changes_id = app.tab_id_for_kind(pane, pane::Kind::Changes).unwrap();
    let pane_count = app.win.layout.pane_count();
    let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    right_click_tab(&mut app, &mut terminal, pane, pane::Kind::Wall);
    key(&mut app, KeyCode::Char('7'));
    key(&mut app, KeyCode::Enter);

    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 5);
    assert_eq!(strip.tabs()[0].kind(), TabKind::Notepad);
    assert!(!strip.contains(session_tab));
    assert_eq!(strip.tabs()[1].id(), detail_id);
    assert_eq!(strip.tabs()[2].id(), answer_id);
    assert_eq!(strip.tabs()[3].id(), system_id);
    assert_eq!(strip.tabs()[4].id(), changes_id);
    assert_eq!(strip.active_tab().unwrap().kind(), TabKind::Notepad);
    assert!(!app.win.views.contains(view));
    assert!(app.ws.get(session).is_some());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(app.win.layout.pane_count(), pane_count);
    assert_eq!(app.win.layout.focus(), pane);
}
