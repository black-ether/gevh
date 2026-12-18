//! Data & Storage settings page, confirmation and background inspection tests.

use super::*;
use crate::app::StorageScanState;
use crate::storage::StorageRoots;
use crate::temp::{RuntimeDir, TestDir, ARTIFACT_MARKER};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::time::{Duration, Instant};

fn render_text(app: &mut App, width: u16, height: u16) -> String {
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

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
}

fn open_storage_page(app: &mut App) {
    press(app, KeyCode::F(12));
    for _ in 0..4 {
        press(app, KeyCode::Tab);
    }
    assert_eq!(app.settings_page, SettingsPage::DataStorage);
}

fn wait_for_scan(app: &mut App) -> crate::storage::StorageReport {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.tick();
        if let StorageScanState::Ready(report) = &app.storage_page.scan {
            return (**report).clone();
        }
        assert!(
            Instant::now() < deadline,
            "storage scan did not finish: {:?}",
            app.storage_page.scan
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_cleanup(app: &mut App) -> crate::storage::CleanupReport {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.tick();
        if !app.storage_page.cleaning {
            return app
                .storage_page
                .last_cleanup
                .clone()
                .expect("cleanup finished without a report");
        }
        assert!(Instant::now() < deadline, "cleanup did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn write_file(path: &std::path::Path, len: usize) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, vec![b'x'; len]).unwrap();
}

fn click(app: &mut App, rect: ratatui::layout::Rect) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        24,
    );
}

#[test]
fn data_storage_page_shows_accounting_and_scans_only_on_open_or_refresh() {
    let base = TestDir::new("storage-page");
    let roots = StorageRoots::for_test(base.path());
    write_file(
        &roots.ai_sessions.as_ref().unwrap().join("a/events.jsonl"),
        100,
    );
    write_file(
        &roots
            .terminal_recordings
            .as_ref()
            .unwrap()
            .join("one.jsonl"),
        30,
    );
    write_file(&roots.temp.gev_owner.join("scratch/data.bin"), 50);
    write_file(&roots.temp.tests.join("unknown/data.bin"), 20);

    let mut app = App::new();
    app.storage_roots_override = Some(roots.clone());
    assert!(matches!(app.storage_page.scan, StorageScanState::Idle));
    let _ = render_text(&mut app, 140, 24);
    assert!(
        matches!(app.storage_page.scan, StorageScanState::Idle),
        "rendering must not start filesystem inspection"
    );

    open_storage_page(&mut app);
    let report = wait_for_scan(&mut app);
    assert_eq!(report.ai_sessions.usage.bytes, 100);
    assert_eq!(report.terminal_recordings.usage.bytes, 30);
    assert_eq!(report.gev_scratch.usage.bytes, 50);
    assert_eq!(report.gevh_scratch.usage.bytes, 20);
    assert_eq!(report.preview.skipped, 1);

    let text = render_text(&mut app, 140, 24);
    assert!(text.contains("Settings / Data & Storage"), "{text}");
    assert!(
        text.contains(&roots.data_root.as_ref().unwrap().display().to_string()),
        "{text}"
    );
    assert!(text.contains("AI session recordings"), "{text}");
    assert!(text.contains("100 B"), "{text}");
    assert!(text.contains("Terminal recordings"), "{text}");
    assert!(text.contains("30 B"), "{text}");
    assert!(text.contains("gev scratch (read-only)"), "{text}");
    assert!(text.contains("50 B"), "{text}");
    assert!(text.contains("20 B"), "{text}");
    assert!(text.contains("10 days"), "{text}");
    assert!(text.contains("Reclaimable"), "{text}");
    assert!(text.contains("skipped 1"), "{text}");
    assert!(text.contains("[r] Refresh"), "{text}");
    assert!(text.contains("[c] Clean Data"), "{text}");

    // Explicit keyboard refresh rescans; rendering alone did not.
    write_file(
        &roots
            .terminal_recordings
            .as_ref()
            .unwrap()
            .join("two.jsonl"),
        70,
    );
    press(&mut app, KeyCode::Char('r'));
    let report = wait_for_scan(&mut app);
    assert_eq!(report.terminal_recordings.usage.bytes, 100);
    let text = render_text(&mut app, 140, 24);
    assert!(text.contains("100 B"), "{text}");
}

#[test]
fn clean_data_preview_requires_confirmation_and_preserves_other_items() {
    let base = TestDir::new("storage-confirm");
    let roots = StorageRoots::for_test(base.path());
    std::fs::create_dir_all(&roots.temp.tests).unwrap();
    std::fs::create_dir_all(&roots.temp.runtime).unwrap();

    let inactive_tests = TestDir::test_in(&roots.temp.tests, "inactive");
    write_file(&inactive_tests.join("fixture.txt"), 12);
    let inactive_tests_path = inactive_tests.abandon();
    let inactive_runtime = RuntimeDir::test_in(&roots.temp.runtime, "inactive");
    write_file(&inactive_runtime.join("runtime.bin"), 8);
    let inactive_runtime_path = inactive_runtime.abandon();

    let active = TestDir::test_in(&roots.temp.tests, "active");
    write_file(&active.join("live.txt"), 6);
    let retained = TestDir::test_in(&roots.temp.tests, "retained");
    write_file(&retained.join("keep.txt"), 5);
    let retained_path = retained.retain().unwrap();
    let unknown = roots.temp.tests.join("experiment");
    write_file(&unknown.join("notes.txt"), 4);
    let gev_read_only = roots.temp.gev_owner.join("scratch");
    write_file(&gev_read_only.join("keep.bin"), 9);

    let mut app = App::new();
    app.storage_roots_override = Some(roots.clone());
    open_storage_page(&mut app);
    let report = wait_for_scan(&mut app);
    assert_eq!(report.preview.candidates, 2, "{report:?}");
    assert_eq!(report.preview.skipped, 3, "{report:?}");
    let text = render_text(&mut app, 140, 24);
    assert!(text.contains("Reclaimable"), "{text}");
    assert!(text.contains("2 artifacts"), "{text}");

    // Clean Data opens a confirmation preview without deleting anything.
    press(&mut app, KeyCode::Char('c'));
    assert!(app.storage_page.confirming.is_some());
    assert!(inactive_tests_path.exists() && inactive_runtime_path.exists());
    let text = render_text(&mut app, 140, 24);
    assert!(text.contains("Confirm cleanup"), "{text}");
    assert!(text.contains("[Enter/Y] Delete"), "{text}");
    assert!(text.contains("[N/Esc] Cancel"), "{text}");

    // Escape cancels the confirmation and keeps the settings page open.
    press(&mut app, KeyCode::Esc);
    assert!(app.storage_page.confirming.is_none());
    assert!(app.settings_open);
    assert!(inactive_tests_path.exists() && inactive_runtime_path.exists());

    // N also cancels.
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('n'));
    assert!(app.storage_page.confirming.is_none());
    assert!(inactive_tests_path.exists());

    // Enter confirms and deletes only the two verified inactive artifacts.
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Enter);
    let cleanup = wait_for_cleanup(&mut app);
    assert_eq!(cleanup.removed, 2, "{cleanup:?}");
    assert!(cleanup.reclaimed_bytes > 0);
    assert_eq!(cleanup.skipped, 3, "{cleanup:?}");
    assert!(!inactive_tests_path.exists());
    assert!(!inactive_runtime_path.exists());
    assert!(active.path().exists(), "active artifact must be preserved");
    assert!(
        retained_path.exists(),
        "retained artifact must be preserved"
    );
    assert!(unknown.exists(), "unknown directory must be preserved");
    assert!(
        gev_read_only.join("keep.bin").exists(),
        "gev scratch is read-only"
    );

    let text = render_text(&mut app, 140, 24);
    assert!(text.contains("Removed 2"), "{text}");
    assert!(text.contains("reclaimed"), "{text}");
    assert!(text.contains("skipped 3"), "{text}");
    drop(active);
}

#[test]
fn clean_data_mouse_controls_preview_confirm_cancel_and_refresh() {
    let base = TestDir::new("storage-mouse");
    let roots = StorageRoots::for_test(base.path());
    std::fs::create_dir_all(&roots.temp.tests).unwrap();
    let inactive = TestDir::test_in(&roots.temp.tests, "mouse-inactive");
    write_file(&inactive.join("data.bin"), 10);
    let inactive_path = inactive.abandon();

    let mut app = App::new();
    app.storage_roots_override = Some(roots.clone());
    open_storage_page(&mut app);
    wait_for_scan(&mut app);
    let _ = render_text(&mut app, 140, 24);
    let clean = app
        .hits
        .storage_buttons
        .iter()
        .find(|(action, _)| *action == StorageButton::Clean)
        .map(|(_, rect)| *rect)
        .expect("Clean Data button hit rect");
    click(&mut app, clean);
    assert!(app.storage_page.confirming.is_some());
    assert!(inactive_path.exists());

    let _ = render_text(&mut app, 140, 24);
    let cancel = app
        .hits
        .storage_buttons
        .iter()
        .find(|(action, _)| *action == StorageButton::Cancel)
        .map(|(_, rect)| *rect)
        .expect("Cancel button hit rect");
    click(&mut app, cancel);
    assert!(app.storage_page.confirming.is_none());
    assert!(inactive_path.exists());

    let _ = render_text(&mut app, 140, 24);
    let clean = app
        .hits
        .storage_buttons
        .iter()
        .find(|(action, _)| *action == StorageButton::Clean)
        .map(|(_, rect)| *rect)
        .unwrap();
    click(&mut app, clean);
    let _ = render_text(&mut app, 140, 24);
    let confirm = app
        .hits
        .storage_buttons
        .iter()
        .find(|(action, _)| *action == StorageButton::Confirm)
        .map(|(_, rect)| *rect)
        .expect("Confirm button hit rect");
    click(&mut app, confirm);
    let report = wait_for_cleanup(&mut app);
    assert_eq!(report.removed, 1, "{report:?}");
    assert!(!inactive_path.exists());

    // Mouse refresh rescans newly created scratch.
    let later = RuntimeDir::test_in(&roots.temp.runtime, "mouse-later");
    write_file(&later.join("later.bin"), 11);
    let later_path = later.abandon();
    let direct = crate::storage::preview_cleanup(&roots);
    assert_eq!(
        direct.candidates, 1,
        "new artifact must be eligible: {direct:?}"
    );
    let _ = render_text(&mut app, 140, 24);
    let refresh = app
        .hits
        .storage_buttons
        .iter()
        .find(|(action, _)| *action == StorageButton::Refresh)
        .map(|(_, rect)| *rect)
        .expect("Refresh button hit rect");
    click(&mut app, refresh);
    let report = wait_for_scan(&mut app);
    assert_eq!(report.preview.candidates, 1, "{report:?}");
    assert!(later_path.exists());
}

#[test]
fn storage_page_surfaces_scan_failure_notes() {
    let base = TestDir::new("storage-errors");
    let roots = StorageRoots::for_test(base.path());
    std::fs::create_dir_all(&roots.temp.gevh_owner).unwrap();
    // A plain file where the tests root should be is rejected, not traversed.
    std::fs::write(&roots.temp.tests, b"not a directory").unwrap();
    let mut app = App::new();
    app.storage_roots_override = Some(roots);
    open_storage_page(&mut app);
    let report = wait_for_scan(&mut app);
    assert_eq!(report.preview.candidates, 0);
    assert!(!report.preview.errors.is_empty());
    let text = render_text(&mut app, 160, 24);
    assert!(text.contains("Note:"), "{text}");

    // A malformed lock-bearing marker directory is skipped and reported.
    let base = TestDir::new("storage-bad-lock");
    let roots = StorageRoots::for_test(base.path());
    let artifact = TestDir::test_in(&roots.temp.tests, "bad-lock");
    let path = artifact.abandon();
    std::fs::remove_file(path.join(crate::temp::ARTIFACT_LOCK)).unwrap();
    let mut app = App::new();
    app.storage_roots_override = Some(roots);
    open_storage_page(&mut app);
    let report = wait_for_scan(&mut app);
    assert_eq!(report.preview.candidates, 0);
    assert_eq!(report.preview.skipped, 1);
    let text = render_text(&mut app, 160, 24);
    assert!(text.contains("missing lifecycle lock"), "{text}");
    assert!(path.join(ARTIFACT_MARKER).exists());
}
