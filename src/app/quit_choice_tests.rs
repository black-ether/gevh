//! Quit choice: Detach (default focus), Close and Cancel.

use super::*;
use ratatui::{backend::TestBackend, Terminal};
use std::time::{Duration, Instant};

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 30);
}

fn ctrl_c(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), 30);
}

fn quit_chord(app: &mut App) {
    app.handle_key(
        KeyEvent::new(
            KeyCode::Char('Q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ),
        30,
    );
}

fn draw(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    terminal.backend().to_string()
}

fn click_button(app: &mut App, choice: QuitChoice) {
    let rect = app
        .hits
        .quit_buttons
        .iter()
        .find(|(button, _)| *button == choice)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("missing {choice:?} quit button"));
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x + rect.width / 2,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        30,
    );
}

fn open_quit(app: &mut App) {
    quit_chord(app);
}

fn wait_quiet(app: &mut App, shell: ShellId) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut idle = Instant::now();
    loop {
        if app.pump_shells() {
            idle = Instant::now();
        }
        let text = app.ws.shells[&shell]
            .screen_snapshot()
            .lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !text.trim().is_empty() && idle.elapsed() >= Duration::from_millis(200) {
            return;
        }
        assert!(Instant::now() < deadline, "shell never settled:\n{text}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn quit_choice_defaults_to_detach_and_cancel_is_a_noop() {
    let mut app = App::new();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);

    ctrl_c(&mut app);
    assert!(!app.confirm_quit, "Ctrl+C reaches the focused terminal");
    assert!(!app.quit);
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());

    open_quit(&mut app);
    assert!(app.confirm_quit);
    assert_eq!(app.quit_focus, QuitChoice::Detach);
    assert!(!app.quit);
    assert!(!app.detach_requested);

    let screen = draw(&mut app);
    assert!(screen.contains("Detach"), "{screen}");
    assert!(screen.contains("Close"), "{screen}");
    assert!(screen.contains("Cancel"), "{screen}");
    assert_eq!(app.hits.quit_buttons.len(), 3);

    // Esc cancels without touching the running terminal.
    key(&mut app, KeyCode::Esc);
    assert!(!app.confirm_quit);
    assert!(!app.quit);
    assert!(!app.detach_requested);
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());

    // Mouse Cancel is also a no-op.
    open_quit(&mut app);
    draw(&mut app);
    click_button(&mut app, QuitChoice::Cancel);
    assert!(!app.confirm_quit);
    assert!(!app.quit);
    assert!(!app.detach_requested);
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());

    // Focus cycles Detach -> Close -> Cancel -> Detach.
    open_quit(&mut app);
    key(&mut app, KeyCode::Right);
    assert_eq!(app.quit_focus, QuitChoice::Close);
    key(&mut app, KeyCode::Right);
    assert_eq!(app.quit_focus, QuitChoice::Cancel);
    key(&mut app, KeyCode::Right);
    assert_eq!(app.quit_focus, QuitChoice::Detach);
    key(&mut app, KeyCode::Left);
    assert_eq!(app.quit_focus, QuitChoice::Cancel);
    key(&mut app, KeyCode::Esc);
}

#[test]
fn detach_is_default_and_close_stops_panes_with_existing_semantics() {
    let mut app = App::new();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_quiet(&mut app, shell);

    // Detach is the default focus: Enter exits the viewer but keeps the shell.
    open_quit(&mut app);
    key(&mut app, KeyCode::Enter);
    assert!(!app.confirm_quit);
    assert!(!app.quit);
    assert!(app.take_detach_request());
    assert!(!app.take_detach_request());
    assert!(app.ws.shells.contains_key(&shell));
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());

    // Close selected by mouse terminates the shell and quits.
    open_quit(&mut app);
    draw(&mut app);
    click_button(&mut app, QuitChoice::Close);
    assert!(app.quit);
    assert!(!app.confirm_quit);
    assert!(app.ws.shells.is_empty());
    assert!(app.detached_terminals().is_empty());
}
