//! Q4-P6g-C1: Notepad line numbers, scrollbar, navigation, search and settings.

use super::*;
use crate::appearance::tint;
use crate::bsp::Dir;
use ratatui::{backend::TestBackend, Terminal};

fn draw(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    terminal
}

fn key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, modifiers), 20);
}

fn press(app: &mut App, code: KeyCode) {
    key(app, code, KeyModifiers::NONE);
}

fn ctrl(app: &mut App, character: char) {
    key(app, code_char(character), KeyModifiers::CONTROL);
}

fn code_char(character: char) -> KeyCode {
    KeyCode::Char(character)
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

fn click(app: &mut App, column: u16, row: u16) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), column, row);
    mouse(app, MouseEventKind::Up(MouseButton::Left), column, row);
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

fn notepad_doc(app: &App, pane: crate::bsp::PaneId) -> &NotepadDoc {
    match app.kind_in(pane) {
        pane::Kind::Notepad => {
            let tab = app.effective_tab_id(pane).expect("active Notepad tab");
            app.win.notepads.get(&tab).expect("Notepad document")
        }
        pane::Kind::Empty => app.win.empty_notepads.get(&pane).expect("empty Notepad"),
        kind => panic!("not a Notepad pane: {kind:?}"),
    }
}

fn notepad_doc_mut(app: &mut App, pane: crate::bsp::PaneId) -> &mut NotepadDoc {
    match app.kind_in(pane) {
        pane::Kind::Notepad => {
            let tab = app.effective_tab_id(pane).expect("active Notepad tab");
            app.win.notepads.get_mut(&tab).expect("Notepad document")
        }
        pane::Kind::Empty => app
            .win
            .empty_notepads
            .get_mut(&pane)
            .expect("empty Notepad"),
        kind => panic!("not a Notepad pane: {kind:?}"),
    }
}

fn row_string(terminal: &Terminal<TestBackend>, x: u16, y: u16, width: u16) -> String {
    let buffer = terminal.backend().buffer();
    (x..x.saturating_add(width))
        .map(|column| buffer[(column, y)].symbol())
        .collect()
}

fn find_text(
    app: &App,
    terminal: &Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    needle: &str,
) -> Option<(u16, u16)> {
    let area = notepad_area(app, pane);
    let buffer = terminal.backend().buffer();
    for y in area.top()..area.bottom() {
        let mut row = String::new();
        let mut columns = Vec::new();
        for x in area.left()..area.right() {
            let symbol = buffer[(x, y)].symbol();
            row.push_str(symbol);
            for _ in 0..symbol.chars().count().max(1) {
                columns.push(x);
            }
        }
        if let Some(byte_index) = row.find(needle) {
            let char_index = row[..byte_index].chars().count();
            return columns.get(char_index).map(|&x| (x, y));
        }
    }
    None
}

fn cell_bg(terminal: &Terminal<TestBackend>, point: (u16, u16)) -> ratatui::style::Color {
    terminal.backend().buffer()[point].bg
}

fn open_notepad_search(app: &mut App) {
    key(app, KeyCode::Char('f'), KeyModifiers::CONTROL);
}

fn close_active_note_search(app: &mut App) {
    key(app, KeyCode::Esc, KeyModifiers::NONE);
}

#[test]
fn logical_line_numbers_follow_wrapping_sizing_and_content_alignment() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let lines: Vec<String> = (1..=9)
        .map(|number| {
            if number == 1 {
                format!("line-{number} {}", "w".repeat(100))
            } else {
                format!("line-{number}")
            }
        })
        .collect();
    app.handle_paste(&lines.join("\n"));
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    let terminal = draw(&mut app, 44, 18);
    let area = notepad_area(&app, pane);
    assert_eq!(area.x, 4, "one-digit gutter is three cells wide");
    let (line_count, visual_len, numbers) = {
        let doc = notepad_doc_mut(&mut app, pane);
        doc.ensure_layout_for_draw(usize::from(area.width));
        (
            doc.logical_line_count(),
            doc.layout_lines().len(),
            doc.layout_logical_line_numbers().to_vec(),
        )
    };
    assert!(visual_len > 10, "long first line wraps");
    assert_eq!(numbers[0], Some(1));
    assert_eq!(numbers[1], None, "wrapped continuation gets no new number");
    assert_eq!(numbers[2], None);
    assert_eq!(line_count, 9);
    assert_eq!(numbers.iter().filter(|number| number.is_some()).count(), 9);
    assert_eq!(row_string(&terminal, area.x - 3, area.y, 3), " 1 ");
    assert_eq!(row_string(&terminal, area.x - 3, area.y + 1, 3), "   ");

    // Clicking the first content cell maps to document offset 0, not the gutter.
    click(&mut app, area.x, area.y);
    assert_eq!(notepad_doc(&app, pane).cursor(), 0);

    // Ten logical lines widen the gutter and shift the content without moving
    // the logical line numbering onto continuation rows.
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    app.handle_paste("\nline-10\nline-11\nline-12");
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    let terminal = draw(&mut app, 44, 18);
    let wider = notepad_area(&app, pane);
    assert_eq!(wider.x, area.x + 1, "two-digit gutter is four cells wide");
    assert_eq!(row_string(&terminal, wider.x - 4, wider.y, 4), "  1 ");
    let (numbers, count) = {
        let doc = notepad_doc_mut(&mut app, pane);
        doc.ensure_layout_for_draw(usize::from(wider.width));
        (
            doc.layout_logical_line_numbers().to_vec(),
            doc.logical_line_count(),
        )
    };
    assert_eq!(count, 12);
    assert_eq!(numbers.iter().filter(|number| number.is_some()).count(), 12);
    assert_eq!(numbers.last(), Some(&Some(12)));
    assert!(numbers.iter().skip(1).any(|number| number.is_none()));
}

#[test]
fn line_number_visibility_setting_is_persistent_and_global() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("alpha\nbeta");
    let _terminal = draw(&mut app, 44, 18);
    let with_gutter = notepad_area(&app, pane);
    assert!(app.notepad_settings.line_numbers);
    assert_eq!(with_gutter.x, 4);
    assert!(app.layout_preferences().find("line_numbers").is_none());
    assert!(app
        .appearance_preferences()
        .contains("notepad.line_numbers=true\n"));

    let gear = app
        .hits
        .notepad_settings_buttons
        .iter()
        .find(|(candidate, _)| *candidate == pane)
        .map(|(_, rect)| *rect)
        .expect("Notepad settings control");
    click(&mut app, gear.x, gear.y);
    let mut terminal = draw(&mut app, 44, 18);
    assert!(app.notepad_settings_menu.is_some());
    assert!(app.hits.notepad_settings_popup.is_some());
    let screen = row_string(
        &terminal,
        app.hits.notepad_settings_popup.unwrap().x,
        app.hits.notepad_settings_popup.unwrap().y,
        app.hits.notepad_settings_popup.unwrap().width,
    );
    assert!(screen.contains("Notepad settings"), "{screen}");
    press(&mut app, KeyCode::Enter);
    assert!(!app.notepad_settings.line_numbers);
    press(&mut app, KeyCode::Esc);
    assert!(app.notepad_settings_menu.is_none());
    terminal = draw(&mut app, 44, 18);
    let without_gutter = notepad_area(&app, pane);
    assert_eq!(without_gutter.x, 1, "content starts at the pane edge");
    assert_eq!(
        row_string(&terminal, without_gutter.x, without_gutter.y, 5),
        "alpha"
    );
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("notepad.line_numbers=false\n"), "{prefs}");

    let mut restored = App::new();
    restored.restore_appearance(&prefs);
    assert!(!restored.notepad_settings.line_numbers);
    assert!(App::new().notepad_settings.line_numbers);
}

#[test]
fn scrollbar_tracks_wrapped_extent_and_preserves_cursor_and_selection() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let text = (0..30)
        .map(|index| format!("row-{index:02} {}", "x".repeat(36)))
        .collect::<Vec<_>>()
        .join("\n");
    app.handle_paste(&text);
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    let _terminal = draw(&mut app, 40, 14);
    let area = notepad_area(&app, pane);

    // Select text and move to a known cursor position; viewport scrolling must
    // leave both untouched.
    press(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    let selected = app.focused_notepad_selected_text().unwrap();
    let cursor_before = notepad_doc(&app, pane).cursor();
    let bar = app
        .hits
        .notepad_scrollbars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .expect("scrollbar for wrapped document");
    let max_scroll = {
        let doc = notepad_doc_mut(&mut app, pane);
        doc.layout_len(usize::from(area.width)) - usize::from(area.height)
    };
    assert_eq!(usize::from(bar.max_scroll), max_scroll);
    assert_eq!(bar.track.height, area.height);
    assert_eq!(bar.thumb.y, bar.track.y);
    assert!(bar.thumb.height < bar.track.height);

    // Track click jumps toward the end; dragging and wheel scrolling keep the
    // document, cursor and selection intact.
    click(&mut app, bar.track.x, bar.track.bottom() - 1);
    assert!(notepad_doc(&app, pane).scroll() > 0);
    assert_eq!(notepad_doc(&app, pane).cursor(), cursor_before);
    assert_eq!(
        app.focused_notepad_selected_text().as_deref(),
        Some(selected.as_str())
    );
    let _terminal = draw(&mut app, 40, 14);
    let moved = app
        .hits
        .notepad_scrollbars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    assert!(moved.thumb.y > bar.thumb.y);

    // Thumb drag back to the top and track click to the bottom.
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        moved.thumb.x,
        moved.thumb.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        moved.track.x,
        moved.track.y,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        moved.track.x,
        moved.track.y,
    );
    assert_eq!(notepad_doc(&app, pane).scroll(), 0);
    assert_eq!(notepad_doc(&app, pane).cursor(), cursor_before);
    assert_eq!(
        app.focused_notepad_selected_text().as_deref(),
        Some(selected.as_str())
    );

    // Cursor navigation keeps the cursor row visible and updates the thumb.
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    let _terminal = draw(&mut app, 40, 14);
    let at_end = app
        .hits
        .notepad_scrollbars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    assert!(notepad_doc(&app, pane).scroll() > 0);
    assert!(at_end.thumb.y > at_end.track.y);
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    let _terminal = draw(&mut app, 40, 14);
    let at_top = app
        .hits
        .notepad_scrollbars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    assert_eq!(notepad_doc(&app, pane).scroll(), 0);
    assert_eq!(at_top.thumb.y, at_top.track.y);
}

#[test]
fn ctrl_backspace_deletes_words_with_whitespace_punctuation_and_unicode() {
    for (input, expected) in [
        ("alpha beta   ", "alpha "),
        ("alpha,beta", "alpha,"),
        ("alpha...", "alpha"),
        ("   ", ""),
        ("café 世界😀", "café 世界"),
        ("hi 👩\u{200d}👩\u{200d}👧\u{200d}👧", "hi "),
    ] {
        let mut app = App::new();
        let pane = app.win.layout.focus();
        empty_pane(&mut app, pane);
        app.handle_paste(input);
        key(&mut app, KeyCode::Backspace, KeyModifiers::CONTROL);
        assert_eq!(
            app.focused_notepad_text().as_deref(),
            Some(expected),
            "input {input:?}"
        );
    }

    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("alpha,beta");
    key(&mut app, KeyCode::Backspace, KeyModifiers::CONTROL);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha,"));
    key(&mut app, KeyCode::Backspace, KeyModifiers::CONTROL);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha"));
    key(&mut app, KeyCode::Backspace, KeyModifiers::CONTROL);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));
    ctrl(&mut app, 'z');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha"));
    ctrl(&mut app, 'z');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha,"));
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha"));
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some(""));
}

#[test]
fn document_start_end_navigation_selection_and_configurable_shortcuts() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let text = "alpha\nbeta\ngamma";
    app.handle_paste(text);

    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    assert_eq!(notepad_doc(&app, pane).cursor(), text.len());
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    assert_eq!(notepad_doc(&app, pane).cursor(), 0);
    key(&mut app, KeyCode::End, KeyModifiers::SHIFT);
    assert_eq!(
        app.focused_notepad_selected_text().as_deref(),
        Some("alpha")
    );
    key(
        &mut app,
        KeyCode::End,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(app.focused_notepad_selected_text().as_deref(), Some(text));
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    assert_eq!(notepad_doc(&app, pane).cursor(), 0);
    assert!(app.focused_notepad_selected_text().is_none());
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    assert_eq!(notepad_doc(&app, pane).cursor(), text.len());
    key(
        &mut app,
        KeyCode::Home,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(app.focused_notepad_selected_text().as_deref(), Some(text));
    assert_eq!(notepad_doc(&app, pane).cursor(), 0);

    assert!(app
        .shortcuts
        .preferences()
        .contains("Ctrl+Home = Ctrl+Home\n"));
    assert!(app
        .shortcuts
        .preferences()
        .contains("Ctrl+End = Ctrl+End\n"));
    app.shortcuts
        .restore_preferences("Ctrl+Home = Alt+Home\nCtrl+End = Alt+End\n");
    key(&mut app, KeyCode::End, KeyModifiers::ALT);
    assert_eq!(notepad_doc(&app, pane).cursor(), text.len());
    key(&mut app, KeyCode::Home, KeyModifiers::ALT);
    assert_eq!(notepad_doc(&app, pane).cursor(), 0);
    key(
        &mut app,
        KeyCode::End,
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    );
    assert_eq!(app.focused_notepad_selected_text().as_deref(), Some(text));
}

#[test]
fn search_matches_navigates_wraps_highlights_and_uses_mouse_controls() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let long_line = format!("{}目标TOKENé tail", "wrapped prefix ".repeat(16));
    let text = format!("Alpha beta alpha\nsecond ALPHA line\n{long_line}");
    app.handle_paste(&text);

    open_notepad_search(&mut app);
    assert!(notepad_doc(&app, pane).search_focused());
    app.handle_paste("alpha");
    assert_eq!(app.focused_notepad_text().as_deref(), Some(text.as_str()));
    let mut terminal = draw(&mut app, 44, 12);
    let bar = app
        .hits
        .notepad_search_bars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .expect("Notepad search bar");
    let bar_screen = row_string(&terminal, bar.rect.x, bar.rect.y, bar.rect.width);
    assert!(bar_screen.contains("Enter to search"), "{bar_screen}");
    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().matches.len(), 3);
    assert_eq!(notepad_doc(&app, pane).search().selected, 0);
    terminal = draw(&mut app, 44, 12);
    let bar = app
        .hits
        .notepad_search_bars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    let bar_screen = row_string(&terminal, bar.rect.x, bar.rect.y, bar.rect.width);
    assert!(bar_screen.contains("1/3"), "{bar_screen}");

    let palette = app.theme.palette();
    let secondary = tint(palette.accent, palette.raised, 0.72);
    let first = find_text(&app, &terminal, pane, "Alpha").expect("first match visible");
    let second = find_text(&app, &terminal, pane, "alpha").expect("second match visible");
    assert_eq!(cell_bg(&terminal, first), palette.accent);
    assert_eq!(cell_bg(&terminal, second), secondary);

    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().selected, 1);
    key(&mut app, KeyCode::Enter, KeyModifiers::SHIFT);
    assert_eq!(notepad_doc(&app, pane).search().selected, 0);
    key(&mut app, KeyCode::Enter, KeyModifiers::SHIFT);
    assert_eq!(notepad_doc(&app, pane).search().selected, 2);
    draw(&mut app, 44, 12);
    let bar = app
        .hits
        .notepad_search_bars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    let next = bar.next;
    click(&mut app, next.x, next.y);
    assert_eq!(notepad_doc(&app, pane).search().selected, 0);
    let bar = app
        .hits
        .notepad_search_bars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    let prev = bar.prev;
    click(&mut app, prev.x, prev.y);
    assert_eq!(notepad_doc(&app, pane).search().selected, 2);
    assert_eq!(app.focused_notepad_text().as_deref(), Some(text.as_str()));

    // Esc returns input to the editor while keeping the bar and query.
    close_active_note_search(&mut app);
    assert!(!notepad_doc(&app, pane).search_focused());
    assert!(notepad_doc(&app, pane).search_open());
    assert_eq!(
        notepad_doc(&app, pane)
            .search()
            .input
            .text
            .iter()
            .collect::<String>(),
        "alpha"
    );
    press(&mut app, KeyCode::Char('!'));
    let edited = format!("{text}!");
    assert_eq!(app.focused_notepad_text().as_deref(), Some(edited.as_str()));

    // Unicode literal matching in a wrapped long line scrolls into view.
    open_notepad_search(&mut app);
    for _ in 0..5 {
        press(&mut app, KeyCode::Backspace);
    }
    app.handle_paste("目标tokené");
    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().matches.len(), 1);
    assert!(notepad_doc(&app, pane).scroll() > 0);
    terminal = draw(&mut app, 44, 14);
    let point = find_text(&app, &terminal, pane, "TOKENé").expect("wrapped match visible");
    assert_eq!(cell_bg(&terminal, point), palette.accent);

    // Explicit close hides the bar and highlights, but reopening keeps query.
    let bar = app
        .hits
        .notepad_search_bars
        .iter()
        .copied()
        .find(|bar| bar.pane == pane)
        .unwrap();
    click(&mut app, bar.close.x, bar.close.y);
    assert!(!notepad_doc(&app, pane).search_open());
    let _terminal = draw(&mut app, 44, 14);
    assert!(app.hits.notepad_search_bars.is_empty());
    open_notepad_search(&mut app);
    assert_eq!(
        notepad_doc(&app, pane)
            .search()
            .input
            .text
            .iter()
            .collect::<String>(),
        "目标tokené"
    );
}

#[test]
fn search_tracks_edits_undo_redo_without_adding_undo_entries() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("alpha one alpha two alpha");
    open_notepad_search(&mut app);
    app.handle_paste("alpha");
    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().matches.len(), 3);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().selected, 2);
    close_active_note_search(&mut app);

    // Deleting the final word removes one match and clamps the selection.
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Backspace, KeyModifiers::CONTROL);
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("alpha one alpha two ")
    );
    let search = notepad_doc(&app, pane).search();
    assert_eq!(search.matches.len(), 2);
    assert_eq!(search.selected, 1);
    ctrl(&mut app, 'z');
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("alpha one alpha two alpha")
    );
    assert_eq!(notepad_doc(&app, pane).search().matches.len(), 3);
    ctrl(&mut app, 'y');
    assert_eq!(notepad_doc(&app, pane).search().matches.len(), 2);

    // Search navigation itself creates no undo entry: undo reverses the edit.
    let mut fresh = App::new();
    let pane = fresh.win.layout.focus();
    empty_pane(&mut fresh, pane);
    fresh.handle_paste("Gamma gamma");
    open_notepad_search(&mut fresh);
    fresh.handle_paste("gamma");
    press(&mut fresh, KeyCode::Enter);
    press(&mut fresh, KeyCode::Enter);
    assert_eq!(fresh.focused_notepad_text().as_deref(), Some("Gamma gamma"));
    assert_eq!(notepad_doc(&fresh, pane).search().matches.len(), 2);
    close_active_note_search(&mut fresh);
    ctrl(&mut fresh, 'z');
    assert_eq!(fresh.focused_notepad_text().as_deref(), Some(""));
    assert!(notepad_doc(&fresh, pane).search().matches.is_empty());
    ctrl(&mut fresh, 'y');
    assert_eq!(fresh.focused_notepad_text().as_deref(), Some("Gamma gamma"));
    assert_eq!(notepad_doc(&fresh, pane).search().matches.len(), 2);
}

#[test]
fn search_state_is_independent_between_notes() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("first apple apple");
    open_notepad_search(&mut app);
    app.handle_paste("apple");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().selected, 1);
    close_active_note_search(&mut app);

    let second = app.add_notepad_tab(pane);
    app.activate_tab(pane, second);
    app.handle_paste("second banana");
    open_notepad_search(&mut app);
    assert_eq!(
        notepad_doc(&app, pane)
            .search()
            .input
            .text
            .iter()
            .collect::<String>(),
        ""
    );
    assert!(!notepad_doc(&app, pane).search().submitted);
    app.handle_paste("banana");
    press(&mut app, KeyCode::Enter);
    assert_eq!(notepad_doc(&app, pane).search().matches.len(), 1);
    close_active_note_search(&mut app);

    let first = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.id())
        .find(|&tab| tab != second)
        .unwrap();
    app.activate_tab(pane, first);
    open_notepad_search(&mut app);
    let first_search = notepad_doc(&app, pane).search();
    assert_eq!(first_search.input.text.iter().collect::<String>(), "apple");
    assert_eq!(first_search.matches.len(), 2);
    assert_eq!(first_search.selected, 1);
    close_active_note_search(&mut app);

    app.activate_tab(pane, second);
    open_notepad_search(&mut app);
    let second_search = notepad_doc(&app, pane).search();
    assert_eq!(
        second_search.input.text.iter().collect::<String>(),
        "banana"
    );
    assert_eq!(second_search.matches.len(), 1);
    assert_eq!(second_search.selected, 0);
}

#[test]
fn detail_search_shared_bar_still_renders_and_navigates() {
    let mut app = App::from_session(super::test_support::imported_session());
    let wall = app.win.layout.focus();
    let detail = app.win.layout.split(wall, Dir::Horizontal, 0.58).unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    let mut terminal = draw(&mut app, 140, 30);
    app.win.layout.set_focus(detail);
    open_notepad_search(&mut app);
    assert!(app
        .session_search
        .as_ref()
        .is_some_and(|search| search.focused));
    app.handle_paste("user");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let bar = app.hits.search_bar.expect("Detail search bar");
    let screen = row_string(&terminal, bar.rect.x, bar.rect.y, bar.rect.width);
    assert!(
        screen.contains('/') || screen.contains("matches"),
        "{screen}"
    );
    assert_eq!(app.hits.search_bar.unwrap().pane, detail);
}
