//! Q4-P6g.2: persistent Notepad identity, storage, saving, conflicts,
//! restoration and lifecycle protection.

use super::*;
use crate::bsp::Dir;
use crate::temp::TestDir;
use ratatui::{backend::TestBackend, Terminal};
use std::time::Duration;

fn app_with_notes(notes: &std::path::Path) -> App {
    let mut app = App::new();
    app.configure_notes_directory(notes.to_path_buf());
    app
}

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

fn ctrl(app: &mut App, character: char) {
    key(app, KeyCode::Char(character), KeyModifiers::CONTROL);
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

fn focused_note_tab(app: &App) -> TabId {
    let pane = app.win.layout.focus();
    app.effective_tab_id(pane)
        .filter(|_| app.kind_in(pane) == pane::Kind::Notepad)
        .expect("focused Notepad tab")
}

fn focused_note_id(app: &App) -> NoteId {
    app.win
        .notepads
        .get(&focused_note_tab(app))
        .and_then(|doc| doc.note_id())
        .cloned()
        .expect("persistent note id")
}

fn note_file(notes: &std::path::Path, id: &NoteId) -> std::path::PathBuf {
    notes.join(format!("{}.txt", id.as_str()))
}

fn meta_file(notes: &std::path::Path, id: &NoteId) -> std::path::PathBuf {
    notes.join(format!("{}.meta", id.as_str()))
}

fn saved_text_files(notes: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(notes) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("txt"))
        .collect()
}

fn blocked_notes_path(dir: &TestDir) -> std::path::PathBuf {
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "not a directory").unwrap();
    blocker.join("notes")
}

fn rename_open_note(app: &mut App, title: &str) {
    key(app, KeyCode::F(2), KeyModifiers::NONE);
    assert!(app.note_rename.is_some());
    let prompt = app.note_rename.as_mut().unwrap();
    prompt.input.text.clear();
    prompt.input.cursor = 0;
    app.handle_paste(title);
    key(app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.note_rename.is_none());
}

#[test]
fn document_identity_is_stable_independent_of_title_and_layout() {
    let dir = TestDir::new("note-identity");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("first body");
    let id = focused_note_id(&app);
    assert!(
        id.as_str().len() >= 16,
        "identity is a stable filename-safe token"
    );
    let tab = focused_note_tab(&app);

    rename_open_note(&mut app, "Renamed plan");
    assert_eq!(focused_note_id(&app), id, "rename keeps identity");
    assert_eq!(
        app.notepad_tab_title(tab).as_deref(),
        Some("Renamed plan")
    );
    ctrl(&mut app, 's');
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "first body"
    );
    assert!(meta_file(&notes, &id).is_file());

    // A second note has a distinct id, and a layout restore keeps the first id.
    let second = app.add_notepad_tab(pane);
    app.activate_tab(pane, second);
    app.handle_paste("second body");
    assert_ne!(focused_note_id(&app), id);
    ctrl(&mut app, 's');
    app.activate_tab(pane, tab);
    let saved = app.layout_preferences();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&saved).unwrap();
    assert_eq!(reopened.win.layout.focus(), pane);
    assert_eq!(reopened.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some("first body"));
    assert_eq!(focused_note_id(&reopened), id);
    assert_eq!(
        reopened
            .notepad_tab_title(focused_note_tab(&reopened))
            .as_deref(),
        Some("Renamed plan")
    );
}

#[test]
fn exact_utf8_content_round_trips_through_text_file_not_layout() {
    let dir = TestDir::new("note-utf8");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    let body = "  # Prompt\n\tindent\twith tabs\n\nblank lines above\né 世界 🌍\n\t\nlast line";
    app.handle_paste(body);
    let id = focused_note_id(&app);
    ctrl(&mut app, 's');
    assert_eq!(
        std::fs::read(note_file(&notes, &id)).unwrap(),
        body.as_bytes(),
        "file bytes preserve exact logical UTF-8 content"
    );
    let layout = app.layout_preferences();
    assert!(layout.contains(&format!("notepad@{}", id.as_str())));
    assert!(!layout.contains("indent\twith tabs"), "{layout}");
    assert!(!layout.contains("blank lines above"), "{layout}");

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some(body));
}

#[test]
fn debounced_autosave_explicit_save_and_dirty_transitions() {
    let dir = TestDir::new("note-save");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("one");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());
    assert!(
        !note_file(&notes, &id).exists(),
        "autosave is debounced, not immediate"
    );
    app.tick();
    assert!(!note_file(&notes, &id).exists());
    std::thread::sleep(Duration::from_millis(850));
    app.tick();
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "one"
    );
    assert!(!app.win.notepads.get(&tab).unwrap().is_dirty());

    // Undo/redo participate in persistence and saved-state tracking.
    app.handle_paste(" two");
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());
    ctrl(&mut app, 'z');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("one"));
    assert!(
        !app.win.notepads.get(&tab).unwrap().is_dirty(),
        "undo back to saved content clears dirty"
    );
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("one two"));
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());

    // Ctrl+S writes immediately without waiting for the debounce timer.
    ctrl(&mut app, 's');
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "one two"
    );
    assert!(!app.win.notepads.get(&tab).unwrap().is_dirty());
}

#[test]
fn save_failure_preserves_memory_and_recovers_on_retry() {
    let dir = TestDir::new("note-failure");
    let mut app = App::new();
    app.configure_notes_directory(blocked_notes_path(&dir));
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("keep in memory");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("keep in memory")
    );
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());
    assert!(app.win.notepads.get(&tab).unwrap().document().save_error.is_some());
    assert!(
        app.feedback.as_deref().is_some_and(|feedback| feedback.contains("Cannot save note")),
        "{:?}",
        app.feedback
    );
    let rendered = draw_text(&mut app, 100, 24);
    assert!(rendered.contains("save failed"), "{rendered}");

    // Closing is protected while the failure is pending.
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.pending_discard.is_some());
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("keep in memory"));

    let good = dir.join("notes");
    app.configure_notes_directory(good.clone());
    ctrl(&mut app, 's');
    assert!(!app.win.notepads.get(&tab).unwrap().is_dirty());
    assert_eq!(
        std::fs::read_to_string(note_file(&good, &id)).unwrap(),
        "keep in memory"
    );
    assert!(app.win.notepads.get(&tab).unwrap().document().save_error.is_none());
}

#[test]
fn external_modification_conflict_preserves_both_copies_and_recovers() {
    let dir = TestDir::new("note-conflict");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    let path = note_file(&notes, &id);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1");

    std::fs::write(&path, "external agent edit").unwrap();
    app.handle_paste(" + local edit");
    ctrl(&mut app, 's');
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "external agent edit",
        "external file is preserved"
    );
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("v1 + local edit"),
        "in-memory edit is preserved"
    );
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());
    assert!(app.win.notepads.get(&tab).unwrap().document().conflict);
    let rendered = draw_text(&mut app, 110, 24);
    assert!(rendered.contains("external change"), "{rendered}");
    assert!(app.note_conflict.is_some(), "explicit save offers conflict recovery");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.note_conflict.is_none());
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("v1 + local edit")
    );

    // Restoring the external file to the recorded baseline allows a retry.
    std::fs::write(&path, "v1").unwrap();
    ctrl(&mut app, 's');
    assert!(!app.win.notepads.get(&tab).unwrap().is_dirty());
    assert!(!app.win.notepads.get(&tab).unwrap().document().conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local edit");
}

#[test]
fn close_and_reopen_notes_reuses_open_document_and_titles() {
    let dir = TestDir::new("note-reopen");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("alpha body");
    let alpha_id = focused_note_id(&app);
    rename_open_note(&mut app, "Alpha");
    ctrl(&mut app, 's');

    let second = app.add_notepad_tab(pane);
    app.activate_tab(pane, second);
    app.handle_paste("beta body");
    let beta_id = focused_note_id(&app);
    rename_open_note(&mut app, "Beta");
    ctrl(&mut app, 's');

    // Clean saved tabs close their views without discarding the saved files.
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.pending_discard.is_none());
    let strip_notes: Vec<TabId> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .filter(|tab| tab.kind() == TabKind::Notepad)
        .map(|tab| tab.id())
        .collect();
    assert_eq!(strip_notes.len(), 1);
    app.activate_tab(pane, strip_notes[0]);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.pending_discard.is_none());
    assert!(app.tab_id_for_kind(pane, pane::Kind::Notepad).is_none());
    assert!(note_file(&notes, &alpha_id).is_file());
    assert!(note_file(&notes, &beta_id).is_file());

    // Reopen through the unified Notepad entry: tab menu -> 6 Notepad -> picker.
    app.win.layout.set_focus(pane);
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    key(&mut app, KeyCode::Char('6'), KeyModifiers::NONE);
    assert!(app.note_menu.is_some());
    let index = app
        .saved_notes()
        .iter()
        .position(|note| note.id == alpha_id)
        .expect("Alpha listed")
        + 1;
    for _ in 0..index {
        key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("alpha body"));
    assert_eq!(focused_note_id(&app), alpha_id);
    assert_eq!(
        app.notepad_tab_title(focused_note_tab(&app)).as_deref(),
        Some("Alpha")
    );
    let opened = focused_note_tab(&app);

    // Reopening the same document reuses its authoritative tab instead of cloning it.
    app.win.layout.set_focus(pane);
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    let reused = app.open_saved_note(pane, alpha_id.clone()).unwrap();
    assert_eq!(reused, opened);
    let count = app
        .win
        .notepads
        .values()
        .filter(|doc| doc.note_id() == Some(&alpha_id))
        .count();
    assert_eq!(count, 1, "only one editable copy of a note");
}

#[test]
fn title_change_keeps_identity_and_persists_metadata() {
    let dir = TestDir::new("note-rename");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let id = focused_note_id(&app);
    ctrl(&mut app, 's');
    rename_open_note(&mut app, "Release checklist");
    assert_eq!(focused_note_id(&app), id);
    assert_eq!(
        app.notepad_tab_title(focused_note_tab(&app)).as_deref(),
        Some("Release checklist")
    );
    let meta = std::fs::read_to_string(meta_file(&notes, &id)).unwrap();
    assert!(meta.contains("title=Release checklist"), "{meta}");

    let saved = app.layout_preferences();
    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&saved).unwrap();
    assert_eq!(focused_note_id(&reopened), id);
    assert_eq!(
        reopened
            .notepad_tab_title(focused_note_tab(&reopened))
            .as_deref(),
        Some("Release checklist")
    );
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some("body"));
}

#[test]
fn multiple_notes_have_independent_files_and_content() {
    let dir = TestDir::new("note-multiple");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    let first = app.add_notepad_tab(pane);
    app.handle_paste("first");
    let first_id = focused_note_id(&app);
    ctrl(&mut app, 's');
    let second = app.add_notepad_tab(pane);
    app.handle_paste("second");
    let second_id = focused_note_id(&app);
    ctrl(&mut app, 's');
    assert_ne!(first_id, second_id);
    assert_eq!(std::fs::read_to_string(note_file(&notes, &first_id)).unwrap(), "first");
    assert_eq!(std::fs::read_to_string(note_file(&notes, &second_id)).unwrap(), "second");
    app.activate_tab(pane, first);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("first"));
    app.activate_tab(pane, second);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("second"));
}

#[test]
fn layout_round_trip_mixed_resources_restores_note_without_text_in_layout() {
    let dir = TestDir::new("note-layout");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane0 = app.win.layout.focus();
    let body = (0..40)
        .map(|i| format!("line-{i:02}\tsecret body"))
        .collect::<Vec<_>>()
        .join("\n");
    let note_tab = app.add_notepad_tab(pane0);
    app.handle_paste(&body);
    let id = focused_note_id(&app);
    rename_open_note(&mut app, "Round trip");
    ctrl(&mut app, 's');
    app.win
        .notepads
        .get_mut(&note_tab)
        .unwrap()
        .set_presentation("line-10".len(), 0);
    app.scroll_notepad(pane0, 5, 10);
    let scroll = app.win.notepads.get(&note_tab).unwrap().scroll();
    assert!(scroll > 0);
    let cursor = app.win.notepads.get(&note_tab).unwrap().cursor();

    let pane1 = app.win.layout.split(pane0, Dir::Horizontal, 0.5).unwrap();
    app.win.tabs.insert(pane1, TabStrip::new());
    app.win.layout.set_focus(pane1);
    app.set_kind_in(pane1, pane::Kind::Detail);
    app.win.layout.set_focus(pane0);
    app.activate_tab(pane0, note_tab);
    let saved = app.layout_preferences();
    assert!(saved.contains("notepad@"), "{saved}");
    assert!(saved.contains("Round trip"), "{saved}");
    assert!(!saved.contains("secret body"), "note text stays outside layout.conf");

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&saved).unwrap();
    assert_eq!(reopened.win.layout.focus(), pane0);
    assert_eq!(reopened.kind_in(pane0), pane::Kind::Notepad);
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some(body.as_str()));
    assert_eq!(focused_note_id(&reopened), id);
    assert_eq!(
        reopened
            .notepad_tab_title(focused_note_tab(&reopened))
            .as_deref(),
        Some("Round trip")
    );
    let restored_tab = focused_note_tab(&reopened);
    assert_eq!(reopened.win.notepads.get(&restored_tab).unwrap().cursor(), cursor);
    assert_eq!(reopened.win.notepads.get(&restored_tab).unwrap().scroll(), scroll);
    assert_eq!(reopened.kind_in(pane1), pane::Kind::Detail);
    assert_eq!(reopened.layout_preferences(), saved);
}

#[test]
fn missing_and_unreadable_note_files_do_not_block_restore_or_create_files() {
    let dir = TestDir::new("note-missing");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("missing body");
    let missing_id = focused_note_id(&app);
    rename_open_note(&mut app, "Missing note");
    ctrl(&mut app, 's');

    let unreadable_tab = app.add_notepad_tab(pane);
    app.activate_tab(pane, unreadable_tab);
    app.handle_paste("unreadable body");
    let unreadable_id = focused_note_id(&app);
    rename_open_note(&mut app, "Unreadable note");
    ctrl(&mut app, 's');
    let detail_pane = app.win.layout.split(pane, Dir::Horizontal, 0.5).unwrap();
    app.win.tabs.insert(detail_pane, TabStrip::new());
    app.win.layout.set_focus(detail_pane);
    app.set_kind_in(detail_pane, pane::Kind::Detail);
    app.win.layout.set_focus(pane);
    let saved = app.layout_preferences();

    std::fs::remove_file(note_file(&notes, &missing_id)).unwrap();
    std::fs::write(note_file(&notes, &unreadable_id), [0xff, 0xfe, 0xfd]).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&saved).expect("layout still restores");
    assert_eq!(reopened.kind_in(pane), pane::Kind::Notepad);
    let docs: Vec<_> = reopened
        .win
        .notepads
        .values()
        .filter(|doc| doc.note_id().is_some())
        .collect();
    assert_eq!(docs.len(), 2);
    let missing_doc = docs
        .iter()
        .find(|doc| doc.note_id() == Some(&missing_id))
        .expect("missing note restored");
    let invalid_doc = docs
        .iter()
        .find(|doc| doc.note_id() == Some(&unreadable_id))
        .expect("invalid note restored");
    assert!(missing_doc.document().missing);
    assert_eq!(missing_doc.document().availability, NoteAvailability::Missing);
    assert!(!invalid_doc.document().missing);
    assert_eq!(
        invalid_doc.document().availability,
        NoteAvailability::InvalidUtf8
    );
    assert!(docs.iter().all(|doc| doc.text().is_empty()));
    assert_eq!(reopened.kind_in(detail_pane), pane::Kind::Detail);
    reopened.flush_all_notes().unwrap();
    // Explicit save of an untouched restored-missing document also refuses to
    // silently create an empty replacement file.
    let missing_tab = reopened
        .win
        .notepads
        .iter()
        .find_map(|(&tab, doc)| (doc.note_id() == Some(&missing_id)).then_some(tab))
        .unwrap();
    reopened.win.layout.set_focus(pane);
    reopened.activate_tab(pane, missing_tab);
    ctrl(&mut reopened, 's');
    assert!(
        !note_file(&notes, &missing_id).exists(),
        "restore must not recreate a missing saved file"
    );
    assert_eq!(
        std::fs::read(note_file(&notes, &unreadable_id)).unwrap(),
        [0xff, 0xfe, 0xfd]
    );
}

#[test]
fn layout_and_preset_replacement_flushes_and_never_deletes_notes() {
    let dir = TestDir::new("note-replace");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("survives replacement");
    let id = focused_note_id(&app);
    app.layout_presets.push((
        "Original".into(),
        app.current_layout_preferences(),
    ));

    app.choose_layout(0);
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
    assert!(app.win.notepads.is_empty());
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "survives replacement"
    );
    assert!(app.open_saved_note(pane, id.clone()).is_some());

    // Failure to flush prevents silent replacement and preserves both memory and layout.
    let blocked = blocked_notes_path(&dir);
    let mut blocked_app = App::new();
    blocked_app.configure_notes_directory(blocked);
    let pane = blocked_app.win.layout.focus();
    empty_pane(&mut blocked_app, pane);
    blocked_app.handle_paste("must not vanish");
    let before = blocked_app.layout_preferences();
    let preset_index = blocked_app.layout_presets.len() + 4;
    blocked_app.choose_layout(0);
    assert_eq!(blocked_app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(
        blocked_app.focused_notepad_text().as_deref(),
        Some("must not vanish")
    );
    assert!(
        blocked_app
            .feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("Cannot replace layout")),
        "{:?}",
        blocked_app.feedback
    );
    assert_eq!(blocked_app.layout_preferences(), before);
    blocked_app.layout_presets.push(("Keep".into(), before.clone()));
    let _ = preset_index;
    blocked_app.choose_layout(4);
    assert_eq!(
        blocked_app.focused_notepad_text().as_deref(),
        Some("must not vanish")
    );
}

#[test]
fn shutdown_flushes_notes_and_requires_explicit_confirmation_on_failure() {
    let dir = TestDir::new("note-shutdown");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("pending at shutdown");
    let id = focused_note_id(&app);
    app.confirm_quit = true;
    app.accept_quit_confirmation();
    assert!(app.quit);
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "pending at shutdown"
    );

    let mut failing = App::new();
    failing.configure_notes_directory(blocked_notes_path(&dir));
    let pane = failing.win.layout.focus();
    empty_pane(&mut failing, pane);
    failing.handle_paste("cannot save at quit");
    failing.confirm_quit = true;
    failing.accept_quit_confirmation();
    assert!(!failing.quit, "failed flush must not quit silently");
    assert!(failing.confirm_quit);
    assert_eq!(
        failing.focused_notepad_text().as_deref(),
        Some("cannot save at quit")
    );
    assert!(failing
        .feedback
        .as_deref()
        .is_some_and(|feedback| feedback.contains("Cannot save notes at quit")));
    // A second explicit confirmation discards the unsaved in-memory copy.
    failing.accept_quit_confirmation();
    assert!(failing.quit);
}

#[test]
fn untouched_empty_pane_fallback_creates_no_persistent_file() {
    let dir = TestDir::new("note-fallback");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Home, KeyModifiers::NONE);
    ctrl(&mut app, 'a');
    ctrl(&mut app, 's');
    app.flush_all_notes().unwrap();
    draw_text(&mut app, 80, 24);
    std::thread::sleep(Duration::from_millis(800));
    app.tick();
    assert!(saved_text_files(&notes).is_empty());
    assert!(!notes.exists(), "no note directory/file for an untouched fallback");
    let saved = app.layout_preferences();
    assert!(!saved.contains("notepad@"), "{saved}");
    assert!(saved.contains("empty"), "{saved}");
}

#[test]
fn shell_and_empty_pane_restoration_remain_compatible_with_notes() {
    let dir = TestDir::new("note-compat");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("with shell and empty pane");
    let id = focused_note_id(&app);
    ctrl(&mut app, 's');
    let saved = app.layout_preferences();
    assert!(saved.contains(&format!("notepad@{}", id.as_str())));

    // Legacy shell token plus a Notepad tab in the same pane line.
    let line = format!(
        "0|terminal||session,answer,system|detail,terminal,notepad@{}|1||2:t=Compat&c=0&s=0",
        id.as_str()
    );
    let mut mixed = app_with_notes(&notes);
    mixed
        .restore_layout(&format!("focus 0\npane 0\n\n{line}"))
        .expect("mixed legacy shell and note layout loads");
    assert_eq!(mixed.kind_in(0), pane::Kind::Shell(
        mixed
            .win
            .tab_strip(0)
            .unwrap()
            .tabs()
            .iter()
            .find_map(|tab| match tab.kind() {
                TabKind::Shell(shell) => Some(shell),
                _ => None,
            })
            .expect("shell slot restored"),
    ));
    assert_eq!(
        mixed
            .win
            .tab_strip(0)
            .unwrap()
            .tabs()
            .iter()
            .filter(|tab| tab.kind() == TabKind::Notepad)
            .count(),
        1
    );
    let note_tab = mixed
        .win
        .tab_strip(0)
        .unwrap()
        .tabs()
        .iter()
        .find(|tab| tab.kind() == TabKind::Notepad)
        .unwrap()
        .id();
    assert_eq!(
        mixed.win.notepads.get(&note_tab).unwrap().text(),
        "with shell and empty pane"
    );

    // An explicit empty pane still restores as an empty fallback.
    let mut empty_app = app_with_notes(&notes);
    let pane = empty_app.win.layout.focus();
    empty_pane(&mut empty_app, pane);
    let saved_empty = empty_app.layout_preferences();
    let mut restored_empty = app_with_notes(&notes);
    restored_empty.restore_layout(&saved_empty).unwrap();
    assert_eq!(restored_empty.kind_in(pane), pane::Kind::Empty);
    assert!(restored_empty.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert!(!note_file(&notes, &id).exists() || restored_empty.win.notepads.is_empty());
}
