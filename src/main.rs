//! gevh, a visual prototype of the Session.
//!
//! Not wired into gev / gev-editor / gev-ai. Fake data only (`src/data.rs`).
//! Run: `cargo run --release` from the crate directory.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind,
};
use crossterm::execute;
use ratatui::Terminal;

use gevh::{
    draw, preferences_path, save_preferences, seed_workspace, start_metrics, App, Mode,
    SettingsPage,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "gevh — Session prototype\n\n\
             USAGE:\n  cargo run --release              live session\n  \
             cargo run --release -- --stress  5,000 bricks\n\n\
             Then use the keys shown on screen (Ctrl+C to quit).\n\n\
             Headless render bench: cargo run --release --bin bench"
        );
        return Ok(());
    }
    let stress = std::env::args().any(|a| a == "--stress" || a == "-s");
    let no_osc8 = std::env::args().any(|a| a == "--no-osc8");
    // Fail with a sentence rather than a panic when stdout is not a terminal (e.g. piped).
    if !std::io::IsTerminal::is_terminal(&io::stdout()) {
        eprintln!("gevh needs a real terminal on stdout; run it directly, not piped.");
        return Ok(());
    }

    // Standard alt-screen init: raw mode, alternate screen and a panic hook that restores the
    // terminal. (An inline viewport was tried first; it needs a cursor-position query, which is
    // one more thing to go wrong inside multiplexers and test harnesses, for no visual gain.)
    execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste,)?;
    let mut terminal = ratatui::init();

    // Real files so the detail pane's file:// link has somewhere to go.
    let workspace = seed_workspace();
    let mut app = App::new();
    let preferences = preferences_path();
    let shortcut_preferences = preferences
        .as_ref()
        .map(|path| path.with_file_name("shortcuts.conf"));
    let layout_preferences = preferences
        .as_ref()
        .map(|path| path.with_file_name("layout.conf"));
    if let Some(saved) = preferences.as_ref().and_then(|path| {
        std::fs::read_to_string(path)
            .or_else(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    let config_dir = path.parent().and_then(std::path::Path::parent);
                    config_dir.map_or(Err(error), |dir| {
                        std::fs::read_to_string(dir.join("gev-pro").join("appearance.conf"))
                    })
                } else {
                    Err(error)
                }
            })
            .ok()
    }) {
        app.restore_appearance(&saved);
    }
    app.osc8 = !no_osc8;
    app.status_msg = format!("demo files in {}", workspace.display());
    if let Some(path) = &shortcut_preferences {
        match load_or_create_preferences(path, &app.shortcuts.preferences()) {
            Ok(saved) => app.shortcuts.restore_preferences(&saved),
            Err(error) => app.status_msg = format!("Could not load shortcuts: {error}"),
        }
    }
    if stress {
        app.restart_session(Mode::Stress);
    }
    if terminal
        .size()
        .is_ok_and(|size| size.width >= 76 && size.height >= 24)
    {
        app.open_prompt_workspace();
    }
    if let Some(path) = &layout_preferences {
        match load_or_create_preferences(path, &app.layout_preferences()) {
            Ok(saved) => {
                if app.restore_layout(&saved).is_none() {
                    app.status_msg = "Invalid layout.conf; using the default layout".to_owned();
                }
            }
            Err(error) => app.status_msg = format!("Could not load layout: {error}"),
        }
    }

    let res = run(
        &mut terminal,
        &mut app,
        preferences.as_deref(),
        shortcut_preferences.as_deref(),
        layout_preferences.as_deref(),
    );

    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)?;
    ratatui::restore();
    res
}

fn load_or_create_preferences(path: &std::path::Path, defaults: &str) -> io::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(saved) if saved.trim().is_empty() => {
            save_preferences(path, defaults)?;
            Ok(defaults.to_owned())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(path.parent().expect("preferences path has a parent"))?;
            match std::fs::File::create_new(path) {
                Ok(mut file) => {
                    file.write_all(defaults.as_bytes())?;
                    Ok(defaults.to_owned())
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    std::fs::read_to_string(path)
                }
                Err(error) => Err(error),
            }
        }
        result => result,
    }
}

#[cfg(test)]
#[test]
fn first_launch_creates_the_shortcut_file_and_later_launches_preserve_it() -> io::Result<()> {
    let directory = std::env::temp_dir().join(format!("gevh-first-launch-{}", std::process::id()));
    let path = directory.join("shortcuts.conf");
    let defaults = App::new().shortcuts.preferences();
    assert!(defaults.contains("Ctrl+c = Ctrl+c\n"));
    assert_eq!(load_or_create_preferences(&path, &defaults)?, defaults);
    assert_eq!(std::fs::read_to_string(&path)?, defaults);
    std::fs::write(&path, "")?;
    assert_eq!(load_or_create_preferences(&path, &defaults)?, defaults);
    assert_eq!(std::fs::read_to_string(&path)?, defaults);
    std::fs::write(&path, "Ctrl+c = F6\n")?;
    assert_eq!(
        load_or_create_preferences(&path, &defaults)?,
        "Ctrl+c = F6\n"
    );
    std::fs::remove_file(path)?;
    std::fs::remove_dir(directory)
}

fn run<B: ratatui::backend::Backend + io::Write>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    preferences: Option<&std::path::Path>,
    shortcut_preferences: Option<&std::path::Path>,
    layout_preferences: Option<&std::path::Path>,
) -> Result<(), Box<dyn std::error::Error>>
where
    B::Error: std::error::Error + 'static,
{
    let samples = start_metrics();
    let refresh_interval = Duration::from_millis(250);
    let mut next_refresh = Instant::now();
    // How often to look for pty output while a real shell tab is open.
    let poll_real = Duration::from_millis(16);
    // Draw only when something actually changed. A real pty makes the loop poll every 16 ms; if we
    // painted unconditionally, that would be ~60 full frames a second forever, which floods the
    // host terminal and makes the hardware cursor appear to stutter. Same rule the idle wall
    // already followed, applied to the whole loop.
    let mut dirty = true;
    let mut saved_layout = layout_preferences.map(|_| app.layout_preferences());
    while !app.quit {
        let now = Instant::now();
        if now >= next_refresh {
            next_refresh = now + refresh_interval;
            if let Ok(sample) = samples.try_recv() {
                dirty |= app.system_metrics != sample;
                app.system_metrics = sample;
            }
        }
        if dirty {
            let t0 = Instant::now();
            terminal.draw(|f| draw(f, app))?;
            app.note_frame(t0.elapsed());
            dirty = false;
            if let Some(text) = app.take_selection_copy() {
                use crossterm::clipboard::CopyToClipboard;
                if let Err(error) = crossterm::execute!(
                    terminal.backend_mut(),
                    CopyToClipboard::to_clipboard_from(text)
                ) {
                    app.status_msg = format!("Could not send clipboard copy: {error}");
                    dirty = true;
                }
            }
            // ratatui strips escape sequences from cells. Attach the hyperlink after drawing.
            if app.osc8 {
                for link in &app.hits.file_links {
                    write!(
                        terminal.backend_mut(),
                        "\x1b[{};{}H\x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\",
                        link.rect.y + 1,
                        link.rect.x + 1,
                        link.url,
                        link.text
                    )?;
                    ratatui::backend::Backend::flush(terminal.backend_mut())?;
                }
            }
        }

        // A real PTY can produce output at any moment, so poll it between scheduled updates.
        let until_refresh = next_refresh.saturating_duration_since(Instant::now());
        let poll_for = app
            .next_wakeup()
            .unwrap_or(until_refresh)
            .min(until_refresh);
        let poll_for = if app.shells.is_empty() {
            poll_for
        } else {
            poll_for.min(poll_real)
        };
        let input_ready = event::poll(poll_for)?;
        // Advance before input so a newly submitted prompt gets its full response delay.
        dirty |= app.tick();
        if input_ready {
            let ev = event::read()?;
            // Save divider changes on mouse release, and skip events that only move the pointer.
            let check_layout = match &ev {
                Event::Key(key) => key.kind == KeyEventKind::Press,
                Event::Mouse(mouse) => !matches!(
                    mouse.kind,
                    event::MouseEventKind::Moved | event::MouseEventKind::Drag(_)
                ),
                Event::Paste(_) => true,
                _ => false,
            };
            let h = app.hits.wall.height.max(1);
            match ev {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    let before = app.settings_open.then(|| app.appearance_preferences());
                    let shortcuts_before = shortcut_preferences
                        .filter(|_| {
                            app.settings_open && app.settings_page == SettingsPage::Shortcuts
                        })
                        .map(|path| (path, app.shortcuts.preferences()));
                    app.handle_key(k, h);
                    if let (Some(before), Some(path)) = (before, preferences) {
                        let after = app.appearance_preferences();
                        if before != after {
                            if let Err(error) = save_preferences(path, &after) {
                                app.status_msg = format!("Could not save appearance: {error}");
                            }
                        }
                    }
                    if let Some((path, before)) = shortcuts_before {
                        let after = app.shortcuts.preferences();
                        if before != after {
                            if let Err(error) = save_preferences(path, &after) {
                                app.status_msg = format!("Could not save shortcuts: {error}");
                            }
                        }
                    }
                    dirty = true;
                }
                Event::Mouse(m) => {
                    // Mouse events do not always change something that `tick` can see: grabbing a
                    // divider mutates the layout tree, and a move with no drag changes nothing at
                    // all. Repaint for presses/drags/resizes, ignore bare movement.
                    let structural = !matches!(m.kind, event::MouseEventKind::Moved);
                    app.handle_mouse(m, h);
                    dirty |= structural;
                }
                Event::Paste(text) => {
                    app.handle_paste(&text);
                    dirty = true;
                }
                Event::Resize(_, _) => {
                    app.clear_text_selection();
                    app.flow.width = 0; // force re-flow
                    dirty = true;
                }
                _ => {}
            }
            if let (true, Some(path), Some(saved)) =
                (check_layout, layout_preferences, &mut saved_layout)
            {
                let current = app.layout_preferences();
                if current != *saved {
                    match save_preferences(path, &current) {
                        Ok(()) => *saved = current,
                        Err(error) => app.status_msg = format!("Could not save layout: {error}"),
                    }
                }
            }
            let _ = io::stdout().flush();
        }
    }
    Ok(())
}
