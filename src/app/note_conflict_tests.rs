//! Q4-P7b-C3: Notepad conflict recovery, unavailable files and destructive-action guards.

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

fn press(app: &mut App, code: KeyCode) {
    key(app, code, KeyModifiers::NONE);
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
    press(app, KeyCode::F(2));
    assert!(app.note_rename.is_some());
    let prompt = app.note_rename.as_mut().unwrap();
    prompt.input.text.clear();
    prompt.input.cursor = 0;
    app.handle_paste(title);
    press(app, KeyCode::Enter);
    assert!(app.note_rename.is_none());
}

fn split_empty_pane(app: &mut App, from: crate::bsp::PaneId) -> crate::bsp::PaneId {
    let pane = app
        .win
        .layout
        .split(from, Dir::Horizontal, 0.5)
        .expect("split pane");
    app.win.tabs.insert(pane, TabStrip::new());
    app.win.layout.set_focus(pane);
    pane
}

fn open_conflicting_note(
    notes: &std::path::Path,
    external: &str,
) -> (App, TabId, NoteId, std::path::PathBuf) {
    let mut app = app_with_notes(notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    let path = note_file(notes, &id);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1");
    std::fs::write(&path, external).unwrap();
    app.handle_paste(" + local");
    ctrl(&mut app, 's');
    (app, tab, id, path)
}

fn prompt_choice(app: &mut App, character: char) {
    press(app, KeyCode::Char(character));
}

#[test]
fn b4_external_conflict_enters_modal_and_default_cancel_has_no_side_effects() {
    let dir = TestDir::new("b4-conflict-cancel");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert!(app.win.notepads.get(&tab).unwrap().document().conflict);

    // The explicit save enters the conflict modal with Cancel focused by default.
    let rendered = draw_text(&mut app, 100, 24);
    assert!(rendered.contains("Save as new note"), "{rendered}");
    assert!(rendered.contains("Overwrite"), "{rendered}");
    assert!(rendered.contains("Reload"), "{rendered}");
    assert!(rendered.contains("Cancel"), "{rendered}");
    assert_eq!(
        app.note_conflict.as_ref().map(|prompt| prompt.focus),
        Some(NoteConflictChoice::Cancel)
    );

    // Enter on the default Cancel choice must not insert a newline into the editor.
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("v1 + local"),
        "default modal action must be Cancel, not an editor edit"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert!(app.win.notepads.get(&tab).unwrap().document().conflict);
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());
    assert_eq!(focused_note_id(&app), id);
}

#[test]
fn b4_invalid_utf8_existing_file_is_not_missing_or_false_conflict() {
    let dir = TestDir::new("b4-invalid-utf8");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let id = focused_note_id(&app);
    rename_open_note(&mut app, "Broken note");
    ctrl(&mut app, 's');
    let layout = app.layout_preferences();
    std::fs::write(note_file(&notes, &id), [0xff, 0xfe, 0xfd]).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    let tab = focused_note_tab(&reopened);
    let doc = reopened.win.notepads.get(&tab).unwrap();
    assert!(
        !doc.document().missing,
        "an existing invalid-UTF-8 file is not a missing file"
    );
    assert_eq!(
        std::fs::read(note_file(&notes, &id)).unwrap(),
        [0xff, 0xfe, 0xfd]
    );
}

#[test]
fn b4_existing_unreadable_file_is_not_missing() {
    let dir = TestDir::new("b4-unreadable");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let id = focused_note_id(&app);
    ctrl(&mut app, 's');
    let layout = app.layout_preferences();
    std::fs::remove_file(note_file(&notes, &id)).unwrap();
    std::fs::create_dir(note_file(&notes, &id)).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    let tab = focused_note_tab(&reopened);
    let doc = reopened.win.notepads.get(&tab).unwrap();
    assert!(
        !doc.document().missing,
        "an existing unreadable path is not a missing file"
    );
}

#[test]
fn external_modification_save_as_new_preserves_original_and_reopens_both() {
    let dir = TestDir::new("note-save-as-new");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let original_id = focused_note_id(&app);
    rename_open_note(&mut app, "Original note");
    ctrl(&mut app, 's');
    let path = note_file(&notes, &original_id);
    std::fs::write(&path, "external edit").unwrap();
    app.handle_paste(" + local");
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    for _ in 0..5 {
        key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    }
    let selected_before = app.focused_notepad_selected_text();
    assert_eq!(selected_before.as_deref(), Some("local"));
    let cursor_before = app
        .win
        .notepads
        .get(&focused_note_tab(&app))
        .unwrap()
        .cursor();

    ctrl(&mut app, 's');
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 's');
    assert!(app.note_conflict.is_none());

    let tab = focused_note_tab(&app);
    let doc = app.win.notepads.get(&tab).unwrap();
    let new_id = doc.note_id().cloned().expect("new note identity");
    assert_ne!(new_id, original_id);
    assert_eq!(doc.document().title, "Original note (copy)");
    assert_eq!(doc.text(), "v1 + local");
    assert_eq!(doc.cursor(), cursor_before);
    assert_eq!(doc.selected_text().as_deref(), Some("local"));
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &new_id)).unwrap(),
        "v1 + local"
    );
    assert!(meta_file(&notes, &original_id).is_file());
    assert!(meta_file(&notes, &new_id).is_file());
    assert!(std::fs::read_to_string(meta_file(&notes, &new_id))
        .unwrap()
        .contains("Original note (copy)"));
    let listed: Vec<NoteId> = app.saved_notes().into_iter().map(|note| note.id).collect();
    assert!(listed.contains(&original_id));
    assert!(listed.contains(&new_id));

    // The original document remains independently reopenable with its external content.
    let reopened = app
        .open_saved_note(pane, original_id.clone())
        .expect("reopen original note");
    assert_eq!(
        app.win.notepads.get(&reopened).unwrap().text(),
        "external edit"
    );
    assert_eq!(
        app.win.notepads.get(&reopened).unwrap().note_id(),
        Some(&original_id)
    );
    assert_eq!(app.win.notepads.get(&tab).unwrap().text(), "v1 + local");
}

#[test]
fn external_modification_confirmed_overwrite_updates_baseline_and_preserves_identity() {
    let dir = TestDir::new("note-overwrite");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    let title = app.win.notepads.get(&tab).unwrap().document().title.clone();
    prompt_choice(&mut app, 'o');
    let prompt = app.note_conflict.as_ref().expect("confirmation pending");
    assert_eq!(prompt.stage, NoteConflictStage::ConfirmOverwrite);
    assert_eq!(prompt.focus, NoteConflictChoice::Cancel);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_none());
    let doc = app.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.note_id(), Some(&id));
    assert_eq!(doc.document().title, title);
    assert_eq!(doc.text(), "v1 + local");
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
    assert_eq!(doc.document().conflict_kind, NoteConflictKind::None);
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local");
}

#[test]
fn external_modification_confirmed_reload_resets_editor_state() {
    let dir = TestDir::new("note-reload");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    let path = note_file(&notes, &id);
    std::fs::write(&path, "disk v2\nline").unwrap();
    app.handle_paste(" + local");
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    ctrl(&mut app, 'f');
    app.handle_paste("local");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 's');
    assert!(app.note_conflict.is_some());

    prompt_choice(&mut app, 'r');
    let prompt = app
        .note_conflict
        .as_ref()
        .expect("reload confirmation pending");
    assert_eq!(prompt.stage, NoteConflictStage::ConfirmReload);
    assert_eq!(prompt.focus, NoteConflictChoice::Cancel);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));

    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_none());
    let doc = app.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.note_id(), Some(&id));
    assert_eq!(doc.text(), "disk v2\nline");
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
    assert!(doc.selected_text().is_none());
    assert!(!doc.search_open());
    assert!(doc.search().input.text.is_empty());
    assert!(doc.search().matches.is_empty());

    // Incompatible undo/redo history was reset by the reload.
    ctrl(&mut app, 'z');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("disk v2\nline"));
    ctrl(&mut app, 'y');
    assert_eq!(app.focused_notepad_text().as_deref(), Some("disk v2\nline"));
}

#[test]
fn cancel_and_esc_preserve_both_versions_across_choice_and_confirmation() {
    let dir = TestDir::new("note-conflict-cancel-esc");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    for (choice, expect_confirm) in [
        ('o', NoteConflictStage::ConfirmOverwrite),
        ('r', NoteConflictStage::ConfirmReload),
    ] {
        ctrl(&mut app, 's');
        assert!(app.note_conflict.is_some());
        prompt_choice(&mut app, choice);
        assert_eq!(app.note_conflict.as_ref().unwrap().stage, expect_confirm);
        press(&mut app, KeyCode::Esc);
        assert!(app.note_conflict.is_none());
        assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
        let doc = app.win.notepads.get(&tab).unwrap();
        assert!(doc.is_dirty());
        assert!(doc.document().conflict);
        assert_eq!(doc.note_id(), Some(&id));
    }

    ctrl(&mut app, 's');
    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert_eq!(focused_note_id(&app), id);
}

#[test]
fn external_deletion_recreate_requires_confirmation_and_keeps_identity() {
    let dir = TestDir::new("note-delete-recreate");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    let path = note_file(&notes, &id);
    std::fs::remove_file(&path).unwrap();
    app.handle_paste(" + local");
    ctrl(&mut app, 's');

    let prompt = app.note_conflict.as_ref().expect("deletion conflict modal");
    assert_eq!(prompt.conflict_kind, NoteConflictKind::Deleted);
    assert_eq!(prompt.expected_disk, NoteDiskContent::Missing);
    assert!(!prompt.choice_enabled(NoteConflictChoice::Reload));
    assert!(prompt.choice_enabled(NoteConflictChoice::Overwrite));
    let rendered = draw_text(&mut app, 100, 24);
    assert!(rendered.contains("deleted outside gevh"), "{rendered}");
    assert!(rendered.contains("Reload (unavailable)"), "{rendered}");

    // Selecting Overwrite/recreate still requires explicit destructive confirmation.
    prompt_choice(&mut app, 'o');
    assert_eq!(
        app.note_conflict.as_ref().unwrap().stage,
        NoteConflictStage::ConfirmOverwrite
    );
    press(&mut app, KeyCode::Enter);
    assert!(app.note_conflict.is_none());
    assert!(!path.exists(), "default Cancel must not recreate the file");
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));

    ctrl(&mut app, 's');
    prompt_choice(&mut app, 'o');
    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local");
    let doc = app.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.note_id(), Some(&id));
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
    assert!(!doc.document().missing);
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);
}

#[test]
fn external_deletion_save_as_new_preserves_absent_original() {
    let dir = TestDir::new("note-delete-save-as");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let old_id = focused_note_id(&app);
    ctrl(&mut app, 's');
    let path = note_file(&notes, &old_id);
    std::fs::remove_file(&path).unwrap();
    app.handle_paste(" + local");
    ctrl(&mut app, 's');
    assert_eq!(
        app.note_conflict.as_ref().unwrap().conflict_kind,
        NoteConflictKind::Deleted
    );
    prompt_choice(&mut app, 's');
    assert!(app.note_conflict.is_none());
    let new_id = focused_note_id(&app);
    assert_ne!(new_id, old_id);
    assert!(!path.exists(), "original deleted path is not recreated");
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &new_id)).unwrap(),
        "v1 + local"
    );
    let doc = app.win.notepads.get(&focused_note_tab(&app)).unwrap();
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
}

#[test]
fn invalid_utf8_restoration_is_unavailable_and_retry_loads_valid_content() {
    let dir = TestDir::new("note-invalid-utf8-state");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let id = focused_note_id(&app);
    rename_open_note(&mut app, "Broken note");
    ctrl(&mut app, 's');
    let layout = app.layout_preferences();
    let path = note_file(&notes, &id);
    std::fs::write(&path, [0xff, 0xfe, 0xfd]).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    let tab = focused_note_tab(&reopened);
    {
        let doc = reopened.win.notepads.get(&tab).unwrap();
        assert_eq!(doc.document().availability, NoteAvailability::InvalidUtf8);
        assert!(!doc.document().missing);
        assert!(!doc.document().conflict);
        assert_eq!(doc.document().conflict_kind, NoteConflictKind::None);
        assert!(doc.document().load_error.is_some());
        assert!(doc.text().is_empty());
    }
    let rendered = draw_text(&mut reopened, 100, 24);
    assert!(rendered.contains("invalid UTF-8"), "{rendered}");
    assert!(rendered.contains("unavailable"), "{rendered}");
    assert!(!rendered.contains("external change"), "{rendered}");

    // Unavailable documents do not accept edits or turn into empty replacements.
    reopened.handle_paste("typed");
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some(""));
    assert!(reopened
        .feedback
        .as_deref()
        .is_some_and(|feedback| feedback.contains("unavailable")));
    press(&mut reopened, KeyCode::Char('x'));
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some(""));
    assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe, 0xfd]);

    ctrl(&mut reopened, 's');
    let prompt = reopened.note_conflict.as_ref().expect("unavailable dialog");
    assert!(prompt.unavailable);
    assert!(!prompt.choice_enabled(NoteConflictChoice::Overwrite));
    assert!(!prompt
        .all_choices()
        .contains(&NoteConflictChoice::Overwrite));
    assert!(prompt.choice_enabled(NoteConflictChoice::Reload));
    let rendered = draw_text(&mut reopened, 100, 24);
    assert!(rendered.contains("Retry load"), "{rendered}");
    assert!(!rendered.contains("Overwrite"), "{rendered}");
    assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe, 0xfd]);

    // Retrying while the file is still invalid preserves the unavailable state.
    prompt_choice(&mut reopened, 'r');
    assert!(reopened.note_conflict.is_some());
    assert!(reopened
        .note_conflict
        .as_ref()
        .unwrap()
        .error
        .as_deref()
        .is_some_and(|error| error.contains("not valid UTF-8")));
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some(""));
    assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe, 0xfd]);

    std::fs::write(&path, "restored body").unwrap();
    prompt_choice(&mut reopened, 'r');
    assert!(reopened.note_conflict.is_none());
    let doc = reopened.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);
    assert_eq!(doc.text(), "restored body");
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "restored body");
}

#[test]
fn invalid_utf8_unavailable_save_as_new_preserves_original_file() {
    let dir = TestDir::new("note-invalid-save-as");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let old_id = focused_note_id(&app);
    rename_open_note(&mut app, "Broken note");
    ctrl(&mut app, 's');
    let layout = app.layout_preferences();
    let old_path = note_file(&notes, &old_id);
    std::fs::write(&old_path, [0xff, 0xfe, 0xfd]).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    ctrl(&mut reopened, 's');
    assert!(reopened.note_conflict.is_some());
    prompt_choice(&mut reopened, 's');
    assert!(reopened.note_conflict.is_none());
    let new_id = focused_note_id(&reopened);
    assert_ne!(new_id, old_id);
    assert_eq!(std::fs::read(&old_path).unwrap(), [0xff, 0xfe, 0xfd]);
    assert_eq!(
        reopened
            .win
            .notepads
            .get(&focused_note_tab(&reopened))
            .unwrap()
            .document()
            .title,
        "Broken note (copy)"
    );
    assert!(note_file(&notes, &new_id).is_file());
    reopened.handle_paste("new content");
    assert_eq!(
        reopened.focused_notepad_text().as_deref(),
        Some("new content")
    );
}

#[test]
fn existing_unreadable_file_is_unavailable_and_retry_loads_after_repair() {
    let dir = TestDir::new("note-unreadable-retry");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let id = focused_note_id(&app);
    ctrl(&mut app, 's');
    let layout = app.layout_preferences();
    let path = note_file(&notes, &id);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    let tab = focused_note_tab(&reopened);
    let doc = reopened.win.notepads.get(&tab).unwrap();
    assert!(matches!(
        doc.document().availability,
        NoteAvailability::Unreadable(_)
    ));
    assert!(!doc.document().missing);
    assert!(!doc.document().conflict);
    let rendered = draw_text(&mut reopened, 100, 24);
    assert!(rendered.contains("unreadable"), "{rendered}");
    assert!(!rendered.contains("external change"), "{rendered}");

    reopened.handle_paste("blocked");
    assert_eq!(reopened.focused_notepad_text().as_deref(), Some(""));
    ctrl(&mut reopened, 's');
    assert!(reopened
        .note_conflict
        .as_ref()
        .is_some_and(|p| p.unavailable));
    assert!(!reopened
        .note_conflict
        .as_ref()
        .unwrap()
        .choice_enabled(NoteConflictChoice::Overwrite));
    prompt_choice(&mut reopened, 'r');
    assert!(reopened.note_conflict.is_some());
    assert!(path.is_dir(), "original unreadable path is preserved");

    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, "repaired body").unwrap();
    prompt_choice(&mut reopened, 'r');
    assert!(reopened.note_conflict.is_none());
    let doc = reopened.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);
    assert_eq!(doc.text(), "repaired body");
    assert!(!doc.is_dirty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "repaired body");
}

#[test]
fn existing_unreadable_file_save_as_new_preserves_original_path() {
    let dir = TestDir::new("note-unreadable-save-as");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("body");
    let old_id = focused_note_id(&app);
    ctrl(&mut app, 's');
    let layout = app.layout_preferences();
    let old_path = note_file(&notes, &old_id);
    std::fs::remove_file(&old_path).unwrap();
    std::fs::create_dir(&old_path).unwrap();

    let mut reopened = app_with_notes(&notes);
    reopened.restore_layout(&layout).unwrap();
    ctrl(&mut reopened, 's');
    assert!(reopened
        .note_conflict
        .as_ref()
        .is_some_and(|p| p.unavailable));
    assert!(!reopened
        .note_conflict
        .as_ref()
        .unwrap()
        .choice_enabled(NoteConflictChoice::Overwrite));
    prompt_choice(&mut reopened, 's');
    assert!(reopened.note_conflict.is_none());
    let new_id = focused_note_id(&reopened);
    assert_ne!(new_id, old_id);
    assert!(old_path.is_dir(), "original unreadable path is preserved");
    assert!(note_file(&notes, &new_id).is_file());
    assert_eq!(
        reopened
            .win
            .notepads
            .get(&focused_note_tab(&reopened))
            .unwrap()
            .document()
            .availability,
        NoteAvailability::Loaded
    );
}

#[test]
fn failed_reload_preserves_unsaved_edits() {
    let dir = TestDir::new("note-reload-fail");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    prompt_choice(&mut app, 'r');
    assert_eq!(
        app.note_conflict.as_ref().unwrap().stage,
        NoteConflictStage::ConfirmReload
    );
    std::fs::write(&path, [0xff, 0xfe, 0xfd]).unwrap();
    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_some());
    let prompt = app.note_conflict.as_ref().unwrap();
    assert_eq!(prompt.stage, NoteConflictStage::Choose);
    assert_eq!(prompt.focus, NoteConflictChoice::Cancel);
    assert!(prompt
        .error
        .as_deref()
        .is_some_and(|error| error.contains("not valid UTF-8")));
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    let doc = app.win.notepads.get(&tab).unwrap();
    assert!(doc.is_dirty());
    assert!(doc.document().conflict);
    assert_eq!(doc.note_id(), Some(&id));
    assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe, 0xfd]);
}

#[test]
fn failed_save_as_new_preserves_original_identity_and_content() {
    let dir = TestDir::new("note-save-as-fail");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    app.configure_notes_directory(blocked_notes_path(&dir));
    prompt_choice(&mut app, 's');
    assert!(app.note_conflict.is_some());
    assert!(app
        .note_conflict
        .as_ref()
        .unwrap()
        .error
        .as_deref()
        .is_some_and(|error| error.contains("Cannot save as new note")));
    let doc = app.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.note_id(), Some(&id));
    assert_eq!(doc.text(), "v1 + local");
    assert!(doc.is_dirty());
    assert!(doc.document().conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert_eq!(saved_text_files(&notes).len(), 1);
}

#[test]
fn failed_overwrite_preserves_dirty_state_and_external_file() {
    let dir = TestDir::new("note-overwrite-fail");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    let meta = meta_file(&notes, &id);
    std::fs::remove_file(&meta).unwrap();
    std::fs::create_dir(&meta).unwrap();
    prompt_choice(&mut app, 'o');
    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_some());
    let prompt = app.note_conflict.as_ref().unwrap();
    assert_eq!(prompt.stage, NoteConflictStage::Choose);
    assert!(prompt
        .error
        .as_deref()
        .is_some_and(|error| error.contains("Cannot save note metadata")));
    let doc = app.win.notepads.get(&tab).unwrap();
    assert_eq!(doc.note_id(), Some(&id));
    assert_eq!(doc.text(), "v1 + local");
    assert!(doc.is_dirty());
    assert!(doc.document().conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
}

#[test]
fn external_change_while_overwrite_confirmation_pending_requires_renewed_decision() {
    let dir = TestDir::new("note-overwrite-race");
    let notes = dir.join("notes");
    let (mut app, tab, _id, path) = open_conflicting_note(&notes, "external1");
    std::fs::write(&path, "external2").unwrap();
    prompt_choice(&mut app, 'o');
    let prompt = app.note_conflict.as_ref().unwrap();
    assert_eq!(prompt.stage, NoteConflictStage::Choose);
    assert_eq!(prompt.focus, NoteConflictChoice::Cancel);
    assert!(prompt
        .notice
        .as_deref()
        .is_some_and(|notice| notice.contains("changed again")));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external2");

    prompt_choice(&mut app, 'o');
    assert_eq!(
        app.note_conflict.as_ref().unwrap().stage,
        NoteConflictStage::ConfirmOverwrite
    );
    std::fs::write(&path, "external3").unwrap();
    prompt_choice(&mut app, 'y');
    let prompt = app.note_conflict.as_ref().unwrap();
    assert_eq!(prompt.stage, NoteConflictStage::Choose);
    assert!(prompt
        .notice
        .as_deref()
        .is_some_and(|notice| notice.contains("changed again")));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external3");
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    assert!(app.win.notepads.get(&tab).unwrap().is_dirty());

    prompt_choice(&mut app, 'o');
    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local");
    assert!(!app.win.notepads.get(&tab).unwrap().is_dirty());
}

#[test]
fn autosave_conflict_keeps_dirty_without_modal_and_explicit_save_opens_resolution() {
    let dir = TestDir::new("note-autosave-conflict");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("v1");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    let path = note_file(&notes, &id);
    std::fs::write(&path, "external edit").unwrap();
    app.handle_paste(" + local");
    std::thread::sleep(Duration::from_millis(850));
    app.tick();
    assert!(
        app.note_conflict.is_none(),
        "autosave must not open a modal"
    );
    let doc = app.win.notepads.get(&tab).unwrap();
    assert!(doc.is_dirty());
    assert!(doc.document().conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    let rendered = draw_text(&mut app, 100, 24);
    assert!(rendered.contains("external change"), "{rendered}");

    // Further typing and another autosave pass still do not interrupt with a modal.
    app.handle_paste(" more");
    std::thread::sleep(Duration::from_millis(850));
    app.tick();
    assert!(app.note_conflict.is_none());
    assert_eq!(
        app.focused_notepad_text().as_deref(),
        Some("v1 + local more")
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    ctrl(&mut app, 's');
    assert!(app.note_conflict.is_some());
    assert!(!app.note_conflict.as_ref().unwrap().unavailable);
}

#[test]
fn ordinary_autosave_and_explicit_save_behavior_is_unchanged() {
    let dir = TestDir::new("note-ordinary-save");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("one");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    assert!(!note_file(&notes, &id).exists());
    std::thread::sleep(Duration::from_millis(850));
    app.tick();
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "one"
    );
    assert!(!app.win.notepads.get(&tab).unwrap().is_dirty());
    assert!(app.note_conflict.is_none());

    app.handle_paste(" two");
    ctrl(&mut app, 's');
    assert_eq!(
        std::fs::read_to_string(note_file(&notes, &id)).unwrap(),
        "one two"
    );
    let doc = app.win.notepads.get(&tab).unwrap();
    assert!(!doc.is_dirty());
    assert!(!doc.document().conflict);
    assert_eq!(doc.document().availability, NoteAvailability::Loaded);
    assert!(app.note_conflict.is_none());
}

#[test]
fn ordinary_save_failure_is_not_an_external_conflict() {
    let dir = TestDir::new("note-io-failure-distinct");
    let mut app = App::new();
    app.configure_notes_directory(blocked_notes_path(&dir));
    let pane = app.win.layout.focus();
    empty_pane(&mut app, pane);
    app.handle_paste("keep");
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    assert!(app.note_conflict.is_none());
    let doc = app.win.notepads.get(&tab).unwrap();
    assert!(doc.is_dirty());
    assert!(!doc.document().conflict);
    assert_eq!(doc.document().conflict_kind, NoteConflictKind::None);
    assert!(doc.document().save_error.is_some());
}

#[test]
fn tab_close_conflict_cancel_preserves_and_save_as_new_closes_after_persisting() {
    let dir = TestDir::new("note-close-conflict");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    press(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.pending_discard.is_some());
    let prompt = app.note_conflict.as_ref().expect("close conflict prompt");
    assert!(prompt.continuation.is_some());
    assert!(prompt.choice_enabled(NoteConflictChoice::Discard));
    assert!(app
        .win
        .tab_strip(app.win.layout.focus())
        .unwrap()
        .contains(tab));

    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert!(app.pending_discard.is_none());
    assert!(app
        .win
        .tab_strip(app.win.layout.focus())
        .unwrap()
        .contains(tab));
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 's');
    assert!(app.note_conflict.is_none());
    assert!(app.pending_discard.is_none());
    assert!(!app
        .win
        .tab_strip(app.win.layout.focus())
        .unwrap()
        .contains(tab));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    let new_files: Vec<_> = saved_text_files(&notes)
        .into_iter()
        .filter(|file| file != &path)
        .collect();
    assert_eq!(new_files.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&new_files[0]).unwrap(),
        "v1 + local"
    );
    assert_ne!(
        new_files[0].file_stem().and_then(|stem| stem.to_str()),
        Some(id.as_str())
    );
}

#[test]
fn discard_option_in_destructive_conflict_proceeds_only_after_explicit_choice() {
    let dir = TestDir::new("note-close-discard");
    let notes = dir.join("notes");
    let (mut app, tab, id, path) = open_conflicting_note(&notes, "external edit");
    press(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 'd');
    assert!(app.note_conflict.is_none());
    assert!(!app
        .win
        .tab_strip(app.win.layout.focus())
        .unwrap()
        .contains(tab));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    assert_eq!(saved_text_files(&notes).len(), 1);
    assert_eq!(saved_text_files(&notes)[0], path);
    let _ = id;
}

#[test]
fn pane_close_conflict_prompts_cancel_preserves_and_overwrite_recovers() {
    let dir = TestDir::new("note-pane-close-conflict");
    let notes = dir.join("notes");
    let mut app = app_with_notes(&notes);
    let left = app.win.layout.focus();
    empty_pane(&mut app, left);
    let right = split_empty_pane(&mut app, left);
    app.handle_paste("v1");
    let id = focused_note_id(&app);
    let tab = focused_note_tab(&app);
    ctrl(&mut app, 's');
    let path = note_file(&notes, &id);
    std::fs::write(&path, "external edit").unwrap();
    app.handle_paste(" + local");
    app.close_focused_pane();
    assert!(app.note_conflict.is_some());
    assert!(app.pending_discard.is_some());
    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));

    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert!(app.pending_discard.is_none());
    assert_eq!(app.win.layout.pane_count(), 2);
    assert!(app.win.tab_strip(right).unwrap().contains(tab));

    app.close_focused_pane();
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 'o');
    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_none());
    assert!(app.pending_discard.is_none());
    assert_eq!(app.win.layout.pane_count(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local");
}

#[test]
fn tab_replacement_conflict_prompts_cancel_preserves_and_recovers() {
    let dir = TestDir::new("note-replace-conflict");
    let notes = dir.join("notes");
    let (mut app, tab, _id, path) = open_conflicting_note(&notes, "external edit");
    let pane = app.win.layout.focus();
    let target = app.win.tab_strip(pane).unwrap().tab(tab).unwrap();
    let pending = app
        .begin_tab_replacement(
            pane,
            target,
            ReplacementDestination::Kind(pane::Kind::Detail),
        )
        .unwrap();
    assert!(pending.is_none());
    assert!(app.note_conflict.is_some());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));

    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    let target = app.win.tab_strip(pane).unwrap().tab(tab).unwrap();
    app.begin_tab_replacement(
        pane,
        target,
        ReplacementDestination::Kind(pane::Kind::Detail),
    )
    .unwrap();
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 's');
    assert!(app.note_conflict.is_none());
    assert_eq!(app.kind_in(pane), pane::Kind::Detail);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    let new_files: Vec<_> = saved_text_files(&notes)
        .into_iter()
        .filter(|file| file != &path)
        .collect();
    assert_eq!(new_files.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&new_files[0]).unwrap(),
        "v1 + local"
    );
}

#[test]
fn layout_restore_conflict_prompts_cancel_preserves_and_recovers() {
    let dir = TestDir::new("note-layout-conflict");
    let notes = dir.join("notes");
    let (mut app, _tab, _id, path) = open_conflicting_note(&notes, "external edit");
    press(&mut app, KeyCode::Esc);
    let pane = app.win.layout.focus();
    let target_layout = App::new().layout_preferences();
    assert!(app.restore_layout(&target_layout).is_none());
    assert!(app.note_conflict.is_some());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));

    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    assert!(app.restore_layout(&target_layout).is_none());
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 'o');
    prompt_choice(&mut app, 'y');
    assert!(app.note_conflict.is_none());
    assert_ne!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local");
}

#[test]
fn built_in_layout_and_preset_conflict_preserve_workspace_and_recover() {
    let dir = TestDir::new("note-builtin-layout-conflict");
    let notes = dir.join("notes");
    let (mut app, _tab, _id, path) = open_conflicting_note(&notes, "external edit");
    press(&mut app, KeyCode::Esc);
    let pane = app.win.layout.focus();
    app.choose_layout(0);
    assert!(app.note_conflict.is_some());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert_eq!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    app.choose_layout(0);
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 's');
    assert!(app.note_conflict.is_none());
    assert_ne!(app.kind_in(pane), pane::Kind::Notepad);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    let new_files: Vec<_> = saved_text_files(&notes)
        .into_iter()
        .filter(|file| file != &path)
        .collect();
    assert_eq!(new_files.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&new_files[0]).unwrap(),
        "v1 + local"
    );

    // Preset restoration uses the same conflict prompt and preserves presets.
    let dir2 = TestDir::new("note-preset-conflict");
    let notes2 = dir2.join("notes");
    let (mut app2, _tab2, _id2, path2) = open_conflicting_note(&notes2, "external preset edit");
    press(&mut app2, KeyCode::Esc);
    let pane2 = app2.win.layout.focus();
    app2.layout_presets
        .push(("Other".into(), App::new().layout_preferences()));
    app2.choose_layout(4);
    assert!(app2.note_conflict.is_some());
    press(&mut app2, KeyCode::Esc);
    assert!(app2.note_conflict.is_none());
    assert_eq!(app2.kind_in(pane2), pane::Kind::Notepad);
    assert_eq!(app2.layout_presets.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&path2).unwrap(),
        "external preset edit"
    );

    app2.choose_layout(4);
    assert!(app2.note_conflict.is_some());
    prompt_choice(&mut app2, 'r');
    prompt_choice(&mut app2, 'y');
    assert!(app2.note_conflict.is_none());
    assert_ne!(app2.kind_in(pane2), pane::Kind::Notepad);
    assert_eq!(app2.layout_presets.len(), 1);
    assert_eq!(app2.layout_presets[0].0, "Other");
    assert_eq!(
        std::fs::read_to_string(&path2).unwrap(),
        "external preset edit"
    );
}

#[test]
fn quit_conflict_prompts_cancel_preserves_and_save_as_new_quits() {
    let dir = TestDir::new("note-quit-conflict");
    let notes = dir.join("notes");
    let (mut app, tab, _id, path) = open_conflicting_note(&notes, "external edit");
    app.confirm_quit = true;
    app.accept_quit_confirmation();
    assert!(!app.quit);
    assert!(app.confirm_quit);
    assert!(app.note_conflict.is_some());
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));

    press(&mut app, KeyCode::Esc);
    assert!(app.note_conflict.is_none());
    assert!(!app.confirm_quit);
    assert!(!app.quit);
    assert!(app
        .win
        .tab_strip(app.win.layout.focus())
        .unwrap()
        .contains(tab));
    assert_eq!(app.focused_notepad_text().as_deref(), Some("v1 + local"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    app.confirm_quit = true;
    app.accept_quit_confirmation();
    assert!(app.note_conflict.is_some());
    prompt_choice(&mut app, 's');
    assert!(app.quit);
    assert!(app.note_conflict.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    let new_files: Vec<_> = saved_text_files(&notes)
        .into_iter()
        .filter(|file| file != &path)
        .collect();
    assert_eq!(new_files.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&new_files[0]).unwrap(),
        "v1 + local"
    );
}

#[test]
fn conflict_modal_mouse_buttons_cancel_and_confirm() {
    let dir = TestDir::new("note-conflict-mouse");
    let notes = dir.join("notes");
    let (mut app, _tab, _id, path) = open_conflicting_note(&notes, "external edit");
    draw_text(&mut app, 100, 24);
    let cancel = app
        .hits
        .note_conflict_buttons
        .iter()
        .find(|(choice, _)| *choice == NoteConflictChoice::Cancel)
        .map(|(_, rect)| *rect)
        .expect("Cancel button hit rect");
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: cancel.x + 1,
            row: cancel.y,
            modifiers: KeyModifiers::NONE,
        },
        20,
    );
    assert!(app.note_conflict.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");

    ctrl(&mut app, 's');
    draw_text(&mut app, 100, 24);
    let overwrite = app
        .hits
        .note_conflict_buttons
        .iter()
        .find(|(choice, _)| *choice == NoteConflictChoice::Overwrite)
        .map(|(_, rect)| *rect)
        .expect("Overwrite button hit rect");
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: overwrite.x + 1,
            row: overwrite.y,
            modifiers: KeyModifiers::NONE,
        },
        20,
    );
    assert_eq!(
        app.note_conflict.as_ref().unwrap().stage,
        NoteConflictStage::ConfirmOverwrite
    );
    draw_text(&mut app, 100, 24);
    let confirm = app
        .hits
        .note_conflict_buttons
        .iter()
        .find(|(choice, _)| *choice == NoteConflictChoice::Overwrite)
        .map(|(_, rect)| *rect)
        .expect("Confirm Overwrite button hit rect");
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: confirm.x + 1,
            row: confirm.y,
            modifiers: KeyModifiers::NONE,
        },
        20,
    );
    assert!(app.note_conflict.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "v1 + local");
}
