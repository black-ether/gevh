use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gevh::{draw, App, SettingsPage, Size};
use ratatui::{backend::CrosstermBackend, layout::Rect, Terminal, TerminalOptions, Viewport};

#[test]
fn duration_selection_diffs_do_not_leak_attributes_in_conpty() {
    // This test runs in its own process so NO_COLOR cannot mask the SGR sequences.
    crossterm::style::force_color_output(true);
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.open_prompt_workspace();
    app.restore_appearance("color_profile=Duration");
    let mut bytes = Vec::new();
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(&mut bytes),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 110, 28)),
        },
    )
    .unwrap();
    let toggle = KeyEvent::new(KeyCode::Char('8'), KeyModifiers::NONE);
    for size in Size::ALL {
        app.set_wall_size(size);
        for _ in 0..2 {
            // Move between a brick and a model dot on the same terminal.
            for index in [1, 6] {
                app.select_wall(Some(index));
                terminal.draw(|f| draw(f, &mut app)).unwrap();
            }
            app.settings_open = true;
            app.settings_page = SettingsPage::Session;
            app.handle_key(toggle, 8);
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            app.settings_open = false;
            terminal.draw(|f| draw(f, &mut app)).unwrap();
        }
        terminal.resize(Rect::new(0, 0, 97, 24)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        terminal.resize(Rect::new(0, 0, 110, 28)).unwrap();
    }
    drop(terminal);
    let ansi = String::from_utf8(bytes).unwrap();
    assert!(ansi.contains("\x1b[4m") && ansi.contains("\x1b[24m"));
    assert!(ansi.contains("38;2;") && ansi.contains("48;2;"));
    assert!(ansi.contains("48;2;248;248;249m")); // Slate's neutral Duration fill.
    assert!(!ansi.contains("\x1b[8m"));
    // ConPTY reads the parameters of 58;2;8;9;13 and 58;5;15 as
    // independent attributes, including conceal (8) and blink (5).
    assert!(!ansi.contains("\x1b[58;"));
}
