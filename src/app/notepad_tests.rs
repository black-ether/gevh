//! Q4-P6g.1: Notepad editor, empty-pane fallback and input routing.

use super::*;
use crate::bsp::Dir;
use ratatui::{backend::TestBackend, Terminal};

fn draw_text(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, modifiers), 20);
}

fn press(app: &mut App, code: KeyCode) {
    key(app, code, KeyModifiers::NONE);
}

fn ctrl(app: &mut App, character: char) {
    key(
        app,
        KeyCode::Char(character),
        KeyModifiers::CONTROL,
    );
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        20,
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

fn notepad_area(app: &App, pane: crate::bsp::PaneId) -> Rect {
    app.hits
        .notepad_areas
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, area)| *area)
        .expect("drawn Notepad editor area")
}

#[test]
fn empty_pane_presents_blank_notepad_and_promotes_on_first_edit() {
    let mut app = App::from_session(super::test_support::imported_session());
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());

    let rendered = draw_text(&mut app, 80, 24);
    assert!(rendered.contains("Notepad"), "{rendered}");
    assert!(rendered.contains("No active sessions"), "{rendered}");
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));

    // Navigation, selection and clipboard chords on the untouched fallback do
    // not promote it or change the pane's tab strip.
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    ctrl(&mut app, 'a');
    ctrl(&mut app, 'c');
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert!(!app.confirm_quit);

    press(&mut app, KeyCode::Char('x'));
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    let strip = app.win.tab_strip(pane).unwrap();
    assert_eq!(strip.tabs().len(), 1);
    assert_eq!(strip.tabs()[0].kind(), TabKind::Notepad);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("x"));
    let rendered = draw_text(&mut app, 80, 24);
    assert!(rendered.contains("unsaved"), "{rendered}");
    assert!(rendered.contains("Notepad*"), "{rendered}");
}

#[test]
fn untouched_fallback_is_replaced_while_edited_note_is_preserved() {
    let mut app = App::from_session(super::test_support::imported_session());
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);

    // An untouched fallback is replaced by another resource without creating a note.
    app.set_kind_in(pane, pane::Kind::Detail);
    assert_eq!(app.kind_in(pane), pane::Kind::Detail);
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 1);
    assert!(app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .all(|tab| tab.kind() == TabKind::Detail));

    // A promoted note survives opening other resources and is not overwritten.
    empty_pane(&mut app, pane);
    app.handle_paste("draft prompt\n  keep exact spacing");
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    let note_tab = app.tab_id_for_kind(pane, pane::Kind::Notepad).unwrap();
    app.set_kind_in(pane, pane::Kind::Detail);
    assert_eq!(app.kind_in(pane), pane::Kind::Detail);
    assert!(app.tab_is_open(pane, pane::Kind::Notepad));
    app.set_kind_in(pane, pane::Kind::Wall);
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
    app.activate_tab(pane, note_tab);
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("draft prompt\n  keep exact spacing")
    );
}

#[test]
fn closing_last_tab_returns_to_blank_fallback_and_discards_after_confirmation() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);

    // A clean Notepad tab closes directly and returns to the blank fallback.
    app.set_kind_in(pane, pane::Kind::Notepad);
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert!(app.pending_discard.is_none());
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));

    // A nonempty note requires confirmation; cancelling keeps it, confirming
    // closes the final tab back to a fresh blank fallback.
    app.handle_paste("unsaved text");
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.pending_discard.is_some());
    assert_eq!(app.focused_notepad_text().as_deref(), Some("unsaved text"));
    press(&mut app, KeyCode::Esc);
    assert!(app.pending_discard.is_none());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);

    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    press(&mut app, KeyCode::Char('y'));
    assert!(app.pending_discard.is_none());
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));
}

#[test]
fn notepad_tabs_are_independent_and_open_through_resource_interface() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let notepad_index = app
        .tab_types()
        .iter()
        .position(|(label, kind)| *label == "Notepad" && *kind == Some(pane::Kind::Notepad))
        .expect("Notepad in tab resource menu");

    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    app.choose_tab_type(notepad_index);
    assert!(app.note_menu.is_some(), "Notepad entry opens the unified picker");
    app.choose_note_menu(0);
    app.handle_paste("first note");
    let first = app.win.tab_strip(pane).unwrap().active_tab().unwrap().id();

    // Additional tabs are created through the Plus/creation path; the selected
    // Notepad tab still owns an independent document.
    let second = app.add_notepad_tab(pane);
    assert_ne!(second, first);
    app.handle_paste("second note");
    let second = app.win.tab_strip(pane).unwrap().active_tab().unwrap().id();

    let notes: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .filter(|tab| tab.kind() == TabKind::Notepad)
        .map(|tab| tab.id())
        .collect();
    assert_eq!(notes.len(), 2);
    assert!(notes.contains(&first) && notes.contains(&second));

    app.activate_tab(pane, first);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("first note"));
    app.activate_tab(pane, second);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("second note"));

    // Tab cycling follows explicit tab identities even with two Notepad tabs.
    app.activate_tab(pane, first);
    key(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
    assert_ne!(app.win.tab_strip(pane).unwrap().active_tab().unwrap().id(), first);
}

#[test]
fn multiline_unicode_indentation_and_cursor_editing_are_lossless() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let prompt = "  # Prompt\n\tindent\tkept\n\né 世界 🌍";
    app.handle_paste(prompt);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(prompt));

    // Enter and backspace preserve multiline content and logical newlines.
    press(&mut app, KeyCode::End);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('!'));
    assert_eq!(app.focused_notepad_text().as_deref(), Some(&*format!("{prompt}\n!")));
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(prompt));

    // Grapheme-safe movement and deletion keep combining marks and emoji whole.
    let second = app.add_notepad_tab(pane);
    app.activate_tab(pane, second);
    app.handle_paste("a😀e\u{301}b");
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("a😀e\u{301}"));
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("a😀"));
}

#[test]
fn wrapped_text_and_vertical_scrolling_keep_logical_document() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let long = (0..45)
        .map(|i| format!("line-{i:02} {}", "x".repeat(40)))
        .collect::<Vec<_>>()
        .join("\n");
    app.handle_paste(&long);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(long.as_str()));

    let wrapped = crate::app::wrap_text("0123456789abcdef", 5);
    assert!(wrapped.len() > 1);
    let rejoined: String = wrapped
        .iter()
        .map(|line| &"0123456789abcdef"[line.start..line.end])
        .collect();
    assert_eq!(rejoined, "0123456789abcdef");

    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    let rendered = draw_text(&mut app, 42, 18);
    assert!(rendered.contains("line-00"), "{rendered}");
    let area = notepad_area(&app, pane);
    let tab_id = app.tab_id_for_kind(pane, pane::Kind::Notepad).unwrap();

    // Page/End navigation keeps the cursor visible and scrolls wrapped rows.
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    let rendered = draw_text(&mut app, 42, 18);
    assert!(rendered.contains("line-44"), "{rendered}");
    assert!(app.win.notepads.get(&tab_id).unwrap().scroll() > 0);

    // Mouse wheel scrolls the viewport without changing the logical text.
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    draw_text(&mut app, 42, 18);
    let before = app.win.notepads.get(&tab_id).unwrap().scroll();
    mouse(
        &mut app,
        MouseEventKind::ScrollDown,
        area.x + 1,
        area.y + 1,
    );
    let after = app.win.notepads.get(&tab_id).unwrap().scroll();
    assert!(after > before);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(long.as_str()));
}

#[test]
fn selection_clipboard_cut_paste_and_mouse_selection_are_independent() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let text = "alpha\nbeta\ngamma";
    app.handle_paste(text);

    ctrl(&mut app, 'a');
    assert_eq!(
        app.focused_notepad_selected_text().as_deref(),
        Some(text)
    );
    ctrl(&mut app, 'c');
    assert_eq!(app.take_clipboard_copy().as_deref(), Some(text));
    assert!(!app.confirm_quit);
    assert!(app.selection.is_none());

    // Shift+navigation extends selection using logical grapheme positions.
    press(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    assert_eq!(app.focused_notepad_selected_text().as_deref(), Some("al"));

    // Cut removes the selection and queues the exact text; paste inserts at cursor.
    ctrl(&mut app, 'x');
    assert_eq!(app.take_clipboard_copy().as_deref(), Some("al"));
    assert_eq!(app.focused_notepad_text().as_deref(), Some("pha\nbeta\ngamma"));
    ctrl(&mut app, 'v');
    assert!(!app.confirm_quit);
    app.handle_paste("X\nY");
    assert_eq!(app.focused_notepad_text().as_deref(), Some("X\nYpha\nbeta\ngamma"));

    // Mouse drag selects logical document positions without using rendered selection.
    empty_pane(&mut app, pane);
    app.handle_paste("alpha\nbeta\ngamma");
    draw_text(&mut app, 80, 24);
    let area = notepad_area(&app, pane);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), area.x + 1, area.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), area.x + 3, area.y + 1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), area.x + 3, area.y + 1);
    assert_eq!(
        app.focused_notepad_selected_text().as_deref(),
        Some("lpha\nbet")
    );
    assert!(app.selection.is_none());
    ctrl(&mut app, 'c');
    assert_eq!(
        app.take_clipboard_copy().as_deref(),
        Some("lpha\nbet")
    );
}

#[test]
fn undo_redo_restore_text_and_clear_redo_on_new_edit() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("abc");
    let tab_id = app.tab_id_for_kind(pane, pane::Kind::Notepad).unwrap();

    ctrl(&mut app, 'z');
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert!(app.win.tab_strip(pane).unwrap().contains(tab_id));
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("abc"));

    press(&mut app, KeyCode::Char('d'));
    assert_eq!(app.focused_notepad_text().as_deref(), Some("abcd"));
    ctrl(&mut app, 'z');
    ctrl(&mut app, 'z');
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("abc"));
    press(&mut app, KeyCode::Char('!'));
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("abc!"));
}

#[test]
fn notepad_input_routing_keeps_printables_and_management_shortcuts() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    for c in "oaetsrjkp ".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("oaetsrjkp ")
    );
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert!(!app.confirm_quit);

    ctrl(&mut app, 'a');
    ctrl(&mut app, 'c');
    assert_eq!(
        app.take_clipboard_copy().as_deref(),
        Some("oaetsrjkp ")
    );
    assert!(!app.confirm_quit);
    press(&mut app, KeyCode::End);
    ctrl(&mut app, 'v');
    assert!(!app.confirm_quit);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("oaetsrjkp "));

    // Pane/tab management shortcuts still reach the application layer.
    let note = app.tab_id_for_kind(pane, pane::Kind::Notepad).unwrap();
    app.set_kind_in(pane, pane::Kind::Detail);
    app.activate_tab(pane, note);
    key(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
    assert_ne!(app.kind_in(pane), pane::Kind::Notepad);
    app.activate_tab(pane, note);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.confirm_quit, "Ctrl-W on the last pane still requests quit");
    assert!(!app.quit);
    press(&mut app, KeyCode::Esc);
    assert!(!app.confirm_quit);
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);

    key(&mut app, KeyCode::Char('g'), KeyModifiers::CONTROL);
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
    app.activate_tab(pane, note);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
    assert!(app.tab_is_open(pane, pane::Kind::Notepad));
}

#[test]
fn unsaved_notes_are_protected_on_tab_pane_and_quit() {
    let mut app = App::from_session(super::test_support::imported_session());
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    app.win.tabs.insert(right, TabStrip::new());
    app.win.layout.set_focus(right);
    app.handle_paste("keep this prompt");
    assert_eq!(app.kind_in(right), pane::Kind::Notepad);

    // Closing the pane is blocked until confirmed.
    app.close_focused_pane();
    assert!(matches!(
        app.pending_discard,
        Some(PendingDiscard::ClosePane { pane }) if pane == right
    ));
    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("keep this prompt"));
    press(&mut app, KeyCode::Char('n'));
    assert!(app.pending_discard.is_none());
    assert_eq!(app.win.layout.pane_count(), 2);

    app.close_focused_pane();
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.win.layout.pane_count(), 1);
    assert_eq!(app.unsaved_notepad_count(), 0);

    // A dirty note in another tab is still reported when quitting from Session.
    app.win.layout.set_focus(left);
    app.set_kind_in(left, pane::Kind::Notepad);
    app.handle_paste("remember me");
    let note = app.tab_id_for_kind(left, pane::Kind::Notepad).unwrap();
    app.set_kind_in(left, pane::Kind::Wall);
    key(
        &mut app,
        KeyCode::Char('Q'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert!(app.confirm_quit);
    let dialog = draw_text(&mut app, 100, 24);
    assert!(dialog.contains("unsaved note"), "{dialog}");
    press(&mut app, KeyCode::Char('n'));
    assert!(!app.confirm_quit);
    assert!(app.win.tab_strip(left).unwrap().contains(note));
    app.activate_tab(left, note);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("remember me"));
}
