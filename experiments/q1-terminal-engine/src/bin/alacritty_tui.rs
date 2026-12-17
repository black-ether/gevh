//! Interactive Alacritty + portable-pty + Ratatui prototype, plus a scripted
//! ConPTY self-test. This binary never touches gevh's production terminal.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color as VteColor, NamedColor};
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};

use q1_terminal_engine::alacritty_engine::AlacrittyEngine;
use q1_terminal_engine::input::{encode_key, InputModes};

#[derive(Default)]
struct Options {
    self_test: bool,
    shell: Option<PathBuf>,
    copy_sink: Option<PathBuf>,
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--self-test" => options.self_test = true,
            "--shell" => {
                options.shell = Some(PathBuf::from(args.next().ok_or("--shell requires a path")?));
            }
            "--copy-sink" => {
                options.copy_sink = Some(PathBuf::from(
                    args.next().ok_or("--copy-sink requires a path")?,
                ));
            }
            "--help" | "-h" => {
                println!(
                    "q1 alacritty_terminal prototype\n\n\
                     USAGE:\n  alacritty_tui [--shell PATH] [--copy-sink FILE]\n  \
                     alacritty_tui --self-test [--shell PATH] [--copy-sink FILE]\n\n\
                     Keys: Ctrl+Shift+Q quit, Ctrl+Shift+C copy selection,\n\
                     Shift+drag (or drag without child mouse tracking) select,\n\
                     wheel scroll/forward according to terminal modes."
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(options)
}

fn default_shell() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(comspec) = std::env::var("ComSpec") {
            if !comspec.is_empty() {
                return PathBuf::from(comspec);
            }
        }
        PathBuf::from("cmd.exe")
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/bin/sh"))
    }
}

struct Session {
    engine: Arc<Mutex<AlacrittyEngine>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_session(shell: &Path, rows: u16, cols: u16, history: usize) -> io::Result<Session> {
    let pty = portable_pty::native_pty_system();
    let size = PtySize {
        rows: rows.max(1),
        cols: cols.max(2),
        pixel_width: 0,
        pixel_height: 0,
    };
    let pair = pty.openpty(size).map_err(io::Error::other)?;
    let mut command = CommandBuilder::new(shell);
    let name = shell
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.starts_with("powershell") || name == "pwsh" {
        command.args(["-NoLogo", "-NoProfile"]);
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    if let Ok(cwd) = std::env::current_dir() {
        command.cwd(cwd);
    }
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(io::Error::other)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
    let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(
        pair.master.take_writer().map_err(io::Error::other)?,
    ));
    let engine = Arc::new(Mutex::new(AlacrittyEngine::with_history(
        rows, cols, history,
    )));
    let engine_thread = Arc::clone(&engine);
    let writer_thread = Arc::clone(&writer);
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let replies = {
                        let Ok(mut engine) = engine_thread.lock() else {
                            break;
                        };
                        engine.feed(&buf[..n]);
                        engine.take_replies()
                    };
                    if !replies.is_empty() {
                        if let Ok(mut writer) = writer_thread.lock() {
                            if writer
                                .write_all(&replies)
                                .and_then(|()| writer.flush())
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
    });
    Ok(Session {
        engine,
        writer,
        master: pair.master,
        child,
    })
}

impl Session {
    fn write_bytes(&self, bytes: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    fn send_line(&self, line: &str) {
        self.write_bytes(line.as_bytes());
        self.write_bytes(b"\r\n");
    }

    fn resize(&self, cols: u16, rows: u16) {
        if let Ok(mut engine) = self.engine.lock() {
            engine.resize(cols, rows);
        }
        let _ = self.master.resize(PtySize {
            rows: rows.max(1),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    fn wait_until(
        &self,
        timeout: Duration,
        mut predicate: impl FnMut(&mut AlacrittyEngine) -> bool,
    ) -> bool {
        let start = Instant::now();
        loop {
            {
                let Ok(mut engine) = self.engine.lock() else {
                    return false;
                };
                if predicate(&mut engine) {
                    return true;
                }
            }
            if start.elapsed() >= timeout {
                return false;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
}

fn to_ratatui_color(c: VteColor, background: bool) -> Color {
    match c {
        VteColor::Named(NamedColor::Foreground | NamedColor::Background) => Color::Reset,
        VteColor::Named(named) => {
            let index = match named {
                NamedColor::Black => 0,
                NamedColor::Red => 1,
                NamedColor::Green => 2,
                NamedColor::Yellow => 3,
                NamedColor::Blue => 4,
                NamedColor::Magenta => 5,
                NamedColor::Cyan => 6,
                NamedColor::White => 7,
                NamedColor::BrightBlack => 8,
                NamedColor::BrightRed => 9,
                NamedColor::BrightGreen => 10,
                NamedColor::BrightYellow => 11,
                NamedColor::BrightBlue => 12,
                NamedColor::BrightMagenta => 13,
                NamedColor::BrightCyan => 14,
                NamedColor::BrightWhite => 15,
                _ => {
                    return if background {
                        Color::Reset
                    } else {
                        Color::Reset
                    };
                }
            };
            Color::Indexed(index)
        }
        VteColor::Indexed(i) => Color::Indexed(i),
        VteColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

fn draw_ui(f: &mut Frame, engine: &AlacrittyEngine, status: &str) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(ratatui::layout::Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(area);
    let term_area = chunks[0];
    let status_area = chunks[1];
    f.buffer_mut()
        .set_style(term_area, Style::new().fg(Color::Reset).bg(Color::Reset));

    let content = engine.term().renderable_content();
    let grid = engine.term().grid();
    let display_offset = content.display_offset;
    let rows = (term_area.height as usize).min(engine.rows);
    let cols = (term_area.width as usize).min(engine.cols);
    let selection = content.selection;

    for r in 0..rows {
        let line = Line(r as i32 - display_offset as i32);
        let row = &grid[line];
        let mut x = 0usize;
        while x < cols {
            let cell = &row[Column(x)];
            let flags = cell.flags;
            let spacer =
                flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
            if spacer {
                x += 1;
                continue;
            }
            let point = Point::new(line, Column(x));
            let selected = selection.is_some_and(|sel| {
                sel.contains(point)
                    || (flags.contains(Flags::WIDE_CHAR)
                        && x + 1 < cols
                        && sel.contains(Point::new(line, Column(x + 1))))
            });
            let mut style = Style::new()
                .fg(to_ratatui_color(cell.fg, false))
                .bg(to_ratatui_color(cell.bg, true));
            if flags.contains(Flags::BOLD) {
                style = style.add_modifier(Modifier::BOLD);
            }
            if flags.contains(Flags::DIM) {
                style = style.add_modifier(Modifier::DIM);
            }
            if flags.contains(Flags::ITALIC) {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if flags.intersects(Flags::ALL_UNDERLINES) {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            if flags.contains(Flags::INVERSE) {
                style = style.add_modifier(Modifier::REVERSED);
            }
            if selected {
                style = style.add_modifier(Modifier::REVERSED);
            }
            let wide = flags.contains(Flags::WIDE_CHAR);
            if wide && x + 1 >= cols {
                x += 1;
                continue;
            }
            let mut symbol = String::new();
            symbol.push(cell.c);
            if let Some(zw) = cell.zerowidth() {
                for c in zw {
                    symbol.push(*c);
                }
            }
            f.buffer_mut().set_stringn(
                term_area.x + x as u16,
                term_area.y + r as u16,
                &symbol,
                if wide { 2 } else { 1 },
                style,
            );
            x += if wide { 2 } else { 1 };
        }
    }
    if display_offset == 0 && content.mode.contains(TermMode::SHOW_CURSOR) {
        let point = content.cursor.point;
        if point.line.0 >= 0 && (point.line.0 as usize) < rows && point.column.0 < cols {
            f.set_cursor_position((
                term_area.x + point.column.0 as u16,
                term_area.y + point.line.0 as u16,
            ));
        }
    }
    let status_text = format!(
        " {status} | scroll {}/{}",
        content.display_offset,
        engine.history_size()
    );
    f.render_widget(
        Paragraph::new(status_text).style(Style::new().fg(Color::White).bg(Color::DarkGray)),
        status_area,
    );
}

fn clipboard_copy(text: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::process::{Command, Stdio};
        let mut child = Command::new("clip")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let status = child.wait()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("clip exited with {status}")))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err(io::Error::other(
            "prototype clipboard copy is implemented for Windows only",
        ))
    }
}

fn copy_selection(
    engine: &mut AlacrittyEngine,
    copy_sink: Option<&Path>,
) -> Result<Option<usize>, String> {
    let Some(text) = engine.selection_to_string() else {
        return Ok(None);
    };
    let bytes = text.len();
    if let Some(path) = copy_sink {
        std::fs::write(path, text.as_bytes()).map_err(|e| e.to_string())?;
    } else {
        clipboard_copy(&text).map_err(|e| e.to_string())?;
    }
    Ok(Some(bytes))
}

fn run_interactive(options: Options) -> Result<(), Box<dyn std::error::Error>> {
    let shell = options.shell.clone().unwrap_or_else(default_shell);
    let (cols, rows) = crossterm::terminal::size()?;
    let term_rows = rows.saturating_sub(1).max(1);
    let session = spawn_session(&shell, term_rows, cols.max(2), 2000)?;
    let engine = Arc::clone(&session.engine);

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut status = format!(
        "alacritty_terminal prototype | {}x{} | Ctrl+Shift+Q quit | Ctrl+Shift+C copy | Shift+drag select | wheel scroll",
        cols, term_rows
    );
    let mut selecting = false;
    let mut redraw = true;

    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        loop {
            if event::poll(Duration::from_millis(16))? {
                match event::read()? {
                    Event::Key(key)
                        if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                    {
                        let quit = key.modifiers.contains(KeyModifiers::CONTROL)
                            && key.modifiers.contains(KeyModifiers::SHIFT)
                            && matches!(key.code, KeyCode::Char('q' | 'Q'));
                        if quit {
                            break;
                        }
                        let copy = key.modifiers.contains(KeyModifiers::CONTROL)
                            && key.modifiers.contains(KeyModifiers::SHIFT)
                            && matches!(key.code, KeyCode::Char('c' | 'C'));
                        if copy {
                            let mut guard = engine.lock().unwrap();
                            match copy_selection(&mut guard, options.copy_sink.as_deref()) {
                                Ok(Some(bytes)) => status = format!("copied {bytes} bytes"),
                                Ok(None) => status = "no selection to copy".to_owned(),
                                Err(e) => status = format!("copy failed: {e}"),
                            }
                            redraw = true;
                            continue;
                        }
                        let (modes, bytes) = {
                            let mut guard = engine.lock().unwrap();
                            let modes = InputModes::from_term_mode(guard.modes());
                            guard.scroll_to_offset(0);
                            (modes, encode_key(key, modes))
                        };
                        let _ = modes;
                        session.write_bytes(&bytes);
                        redraw = true;
                    }
                    Event::Paste(text) => {
                        let modes = {
                            let guard = engine.lock().unwrap();
                            InputModes::from_term_mode(guard.modes())
                        };
                        session.write_bytes(&modes.paste(&text));
                        redraw = true;
                    }
                    Event::Mouse(m) => {
                        let (cols, rows) = {
                            let guard = engine.lock().unwrap();
                            (guard.cols, guard.rows)
                        };
                        if (m.column as usize) < cols && (m.row as usize) < rows {
                            let x = m.column as usize;
                            let y = m.row as usize;
                            let shift = m.modifiers.contains(KeyModifiers::SHIFT);
                            let (modes, point, display_offset) = {
                                let guard = engine.lock().unwrap();
                                let modes = InputModes::from_term_mode(guard.modes());
                                let point = guard.viewport_point(y, x);
                                (modes, point, guard.display_offset())
                            };
                            let tracking = modes.any_mouse_tracking();
                            match m.kind {
                                MouseEventKind::Down(MouseButton::Left) if shift || !tracking => {
                                    let mut guard = engine.lock().unwrap();
                                    guard.begin_selection(point);
                                    selecting = true;
                                    status = format!(
                                        "selecting at line {} col {} (offset {})",
                                        point.line.0, point.column.0, display_offset
                                    );
                                    redraw = true;
                                }
                                MouseEventKind::Drag(MouseButton::Left) if selecting => {
                                    let mut guard = engine.lock().unwrap();
                                    guard.update_selection(point);
                                    redraw = true;
                                }
                                MouseEventKind::Up(MouseButton::Left) if selecting => {
                                    let mut guard = engine.lock().unwrap();
                                    guard.update_selection(point);
                                    selecting = false;
                                    let bytes =
                                        guard.selection_to_string().map(|s| s.len()).unwrap_or(0);
                                    status = format!("selected {bytes} bytes; Ctrl+Shift+C copies");
                                    redraw = true;
                                }
                                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                                    if tracking && !shift =>
                                {
                                    if let Some(bytes) =
                                        modes.mouse(m.kind, m.modifiers, x as u16, y as u16)
                                    {
                                        session.write_bytes(&bytes);
                                    }
                                }
                                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                                    if !tracking =>
                                {
                                    if modes.alt_screen && modes.alternate_scroll {
                                        if let Some(bytes) =
                                            modes.wheel_key(m.kind == MouseEventKind::ScrollUp)
                                        {
                                            session.write_bytes(&bytes);
                                        }
                                    } else {
                                        let delta = if m.kind == MouseEventKind::ScrollUp {
                                            3
                                        } else {
                                            -3
                                        };
                                        let mut guard = engine.lock().unwrap();
                                        guard.scroll_display(delta);
                                    }
                                    redraw = true;
                                }
                                _ if tracking && !shift => {
                                    if let Some(bytes) =
                                        modes.mouse(m.kind, m.modifiers, x as u16, y as u16)
                                    {
                                        session.write_bytes(&bytes);
                                    }
                                    redraw = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    Event::Resize(cols, rows) => {
                        let term_rows = rows.saturating_sub(1).max(1);
                        session.resize(cols.max(2), term_rows);
                        redraw = true;
                    }
                    _ => {}
                }
            }
            if redraw {
                let status_now = status.clone();
                let guard = engine.lock().unwrap();
                terminal.draw(|f| draw_ui(f, &guard, &status_now))?;
                redraw = false;
            }
        }
        Ok(())
    })();

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen
    )?;
    terminal.show_cursor()?;
    result
}

fn check(failed: &mut Vec<String>, name: &str, ok: bool, detail: String) {
    if ok {
        println!("PASS {name}: {detail}");
    } else {
        println!("FAIL {name}: {detail}");
        failed.push(name.to_owned());
    }
}

fn run_self_test(options: Options) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    let shell = options
        .shell
        .clone()
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    #[cfg(not(windows))]
    let shell = options.shell.clone().unwrap_or_else(default_shell);
    let mut failed = Vec::new();

    // 1. Interactive shell, scrollback, selection, scrolling, live output, copy.
    {
        let session = spawn_session(&shell, 24, 80, 2000)?;
        let ready = session.wait_until(Duration::from_secs(15), |engine| {
            engine.timeline_texts().iter().any(|text| !text.is_empty())
        });
        check(
            &mut failed,
            "conpty_shell_started",
            ready,
            format!("shell={} initial output seen={ready}", shell.display()),
        );
        session.send_line(r#"1..120 | % { Write-Host ("LINE-{0:D3}" -f $_) }"#);
        let lines_seen = session.wait_until(Duration::from_secs(25), |engine| {
            engine.find_absolute("LINE-120").is_some()
        });
        check(
            &mut failed,
            "interactive_output_scrollback",
            lines_seen,
            format!(
                "LINE-120 seen={lines_seen} history_rows={}",
                session.engine.lock().unwrap().history_size()
            ),
        );
        session.send_line(r#"Write-Host ("READY-" + "ONE")"#);
        let marker = session.wait_until(Duration::from_secs(10), |engine| {
            engine.find_absolute("READY-ONE").is_some()
        });
        check(
            &mut failed,
            "shell_command_roundtrip",
            marker,
            format!("READY-ONE seen={marker}"),
        );

        let mut engine = session.engine.lock().unwrap();
        let start = engine.find_absolute("LINE-002");
        let end = engine.find_absolute("LINE-098");
        check(
            &mut failed,
            "selection_endpoints_in_scrollback",
            start.is_some() && end.is_some(),
            format!(
                "start={start:?} end={end:?} history={}",
                engine.history_size()
            ),
        );
        let expected_lines = 97usize;
        let base_selection = if let (Some((sl, sc)), Some((el, ec))) = (start, end) {
            engine.select_simple(
                Point::new(Line(sl), Column(sc)),
                Point::new(Line(el), Column(ec + "LINE-098".len() - 1)),
            );
            engine.selection_to_string()
        } else {
            None
        };
        let selected_lines: Vec<&str> = base_selection
            .as_deref()
            .map(|s| s.lines().collect())
            .unwrap_or_default();
        let selection_ok = selected_lines.len() == expected_lines
            && selected_lines.first() == Some(&"LINE-002")
            && selected_lines.last() == Some(&"LINE-098")
            && selected_lines.contains(&"LINE-050");
        check(
            &mut failed,
            "multi_viewport_selection",
            selection_ok,
            format!(
                "lines={} first={:?} last={:?} bytes={:?}",
                selected_lines.len(),
                selected_lines.first(),
                selected_lines.last(),
                base_selection.as_ref().map(|s| s.len())
            ),
        );

        engine.scroll_display(15);
        let offset_up = engine.display_offset();
        let scroll_text = engine.selection_to_string();
        engine.scroll_display(-15);
        let offset_back = engine.display_offset();
        check(
            &mut failed,
            "selection_preserved_during_scrolling",
            offset_up == 15
                && offset_back == 0
                && scroll_text == base_selection
                && engine.selection_to_string() == base_selection,
            format!(
                "offset_up={offset_up} offset_back={offset_back} text_unchanged={}",
                scroll_text == base_selection
            ),
        );

        drop(engine);
        session.send_line(r#"121..140 | % { Write-Host ("LINE-{0:D3}" -f $_) }"#);
        let more_lines = session.wait_until(Duration::from_secs(20), |engine| {
            engine.find_absolute("LINE-140").is_some()
        });
        let mut engine = session.engine.lock().unwrap();
        let after_new_output = engine.selection_to_string();
        check(
            &mut failed,
            "selection_preserved_during_live_output",
            more_lines && after_new_output == base_selection,
            format!(
                "LINE-140 seen={more_lines} text_unchanged={}",
                after_new_output == base_selection
            ),
        );

        let copy_path = options.copy_sink.clone().unwrap_or_else(|| {
            std::env::temp_dir().join(format!("q1-copy-{}.txt", std::process::id()))
        });
        let copied = copy_selection(&mut engine, Some(&copy_path));
        let copied_text = std::fs::read_to_string(&copy_path).unwrap_or_default();
        check(
            &mut failed,
            "copy_full_selected_text",
            copied.as_ref().ok().copied().flatten() == base_selection.as_ref().map(String::len)
                && Some(copied_text.as_str()) == base_selection.as_deref(),
            format!(
                "sink={} bytes={:?} equal={}",
                copy_path.display(),
                copied
                    .as_ref()
                    .map(|v| v.as_ref().map(|_| copied_text.len())),
                Some(copied_text.as_str()) == base_selection.as_deref()
            ),
        );
        if options.copy_sink.is_none() {
            let _ = std::fs::remove_file(&copy_path);
        }
    }

    // 2. ConPTY child resize: a quiet child isolates PTY shrink from shell repaint.
    #[cfg(windows)]
    let quiet_name = "quiet_probe.exe";
    #[cfg(not(windows))]
    let quiet_name = "quiet_probe";
    let quiet = std::env::current_exe()?
        .parent()
        .ok_or("missing executable parent")?
        .join(quiet_name);
    {
        let session = spawn_session(&quiet, 24, 80, 2000)?;
        let lines_seen = session.wait_until(Duration::from_secs(10), |engine| {
            engine.find_absolute("PROBE-060").is_some()
        });
        let mut engine = session.engine.lock().unwrap();
        let s = engine.find_absolute("PROBE-005");
        let e = engine.find_absolute("PROBE-040");
        let base = if let (Some((sl, sc)), Some((el, ec))) = (s, e) {
            engine.select_simple(
                Point::new(Line(sl), Column(sc)),
                Point::new(Line(el), Column(ec + "PROBE-040".len() - 1)),
            );
            engine.selection_to_string()
        } else {
            None
        };
        drop(engine);

        session.resize(80, 16);
        thread::sleep(Duration::from_millis(250));
        let (shorter, shrink_dims_ok) = {
            let engine = session.engine.lock().unwrap();
            let snapshot = engine.snapshot();
            (
                engine.selection_to_string(),
                engine.cols == 80
                    && engine.rows == 16
                    && snapshot.rows.len() == 16
                    && snapshot.rows.iter().all(|r| r.cells.len() == 80),
            )
        };
        check(
            &mut failed,
            "selection_preserved_across_conpty_row_shrink",
            lines_seen && shrink_dims_ok && base.is_some() && base == shorter,
            format!(
                "lines_seen={lines_seen} dims_ok={shrink_dims_ok} before={:?} shorter={:?}",
                base.as_ref().map(|s| s.lines().count()),
                shorter.as_ref().map(|s| s.lines().count())
            ),
        );

        let had_selection = session.engine.lock().unwrap().has_selection();
        session.resize(60, 16);
        thread::sleep(Duration::from_millis(300));
        let (cols, rows, has_after, snapshot_ok) = {
            let engine = session.engine.lock().unwrap();
            let snapshot = engine.snapshot();
            (
                engine.cols,
                engine.rows,
                engine.has_selection(),
                snapshot.rows.len() == 16 && snapshot.rows.iter().all(|r| r.cells.len() == 60),
            )
        };
        check(
            &mut failed,
            "conpty_resize_columns_clear_selection",
            cols == 60 && rows == 16 && snapshot_ok && had_selection && !has_after,
            format!(
                "dims={cols}x{rows} snapshot_ok={snapshot_ok} column_resize_cleared_selection={}",
                had_selection && !has_after
            ),
        );
    }

    // 2b. Interactive shell survives a PTY resize.
    {
        let session = spawn_session(&shell, 24, 80, 2000)?;
        let ready = session.wait_until(Duration::from_secs(15), |engine| {
            engine.timeline_texts().iter().any(|text| !text.is_empty())
        });
        session.resize(60, 12);
        thread::sleep(Duration::from_millis(500));
        let (cols, rows, snapshot_ok) = {
            let engine = session.engine.lock().unwrap();
            let snapshot = engine.snapshot();
            (
                engine.cols,
                engine.rows,
                snapshot.rows.len() == 12 && snapshot.rows.iter().all(|r| r.cells.len() == 60),
            )
        };
        check(
            &mut failed,
            "shell_survives_resize",
            ready && cols == 60 && rows == 12 && snapshot_ok,
            format!("ready={ready} dims={cols}x{rows} snapshot_ok={snapshot_ok}"),
        );
    }

    // 3. ConPTY child emitting alternate-screen and input-mode sequences.
    #[cfg(windows)]
    let probe_name = "escape_probe.exe";
    #[cfg(not(windows))]
    let probe_name = "escape_probe";
    let probe = std::env::current_exe()?
        .parent()
        .ok_or("missing executable parent")?
        .join(probe_name);
    {
        let session = spawn_session(&probe, 6, 40, 200)?;
        let modes_active = session.wait_until(Duration::from_secs(5), |engine| {
            let m = engine.modes();
            m.contains(TermMode::ALT_SCREEN)
                && m.contains(TermMode::APP_CURSOR)
                && m.contains(TermMode::MOUSE_REPORT_CLICK)
                && m.contains(TermMode::SGR_MOUSE)
                && m.contains(TermMode::BRACKETED_PASTE)
        });
        let alt_marker_seen = modes_active
            && session.wait_until(Duration::from_millis(900), |engine| {
                engine.modes().contains(TermMode::ALT_SCREEN)
                    && engine.find_absolute("ALT-MARK").is_some()
            });
        let mut alt_input_modes_ok = false;
        if modes_active {
            let engine = session.engine.lock().unwrap();
            let input = InputModes::from_term_mode(engine.modes());
            let up = encode_key(
                crossterm::event::KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
                input,
            );
            let mouse = input.mouse(
                MouseEventKind::Down(MouseButton::Left),
                KeyModifiers::NONE,
                0,
                0,
            );
            alt_input_modes_ok = up == b"\x1bOA"
                && input.paste("a\nb") == b"\x1b[200~a\nb\x1b[201~"
                && mouse.as_deref() == Some(&b"\x1b[<0;1;1M"[..]);
        }
        let modes_cleared = session.wait_until(Duration::from_secs(5), |engine| {
            let m = engine.modes();
            !m.contains(TermMode::ALT_SCREEN)
                && !m.contains(TermMode::APP_CURSOR)
                && !m.contains(TermMode::MOUSE_REPORT_CLICK)
                && engine.find_absolute("DONE-ALT").is_some()
        });
        check(
            &mut failed,
            "alternate_screen_and_input_modes",
            modes_active && alt_marker_seen && alt_input_modes_ok && modes_cleared,
            format!(
                "probe={} modes_active={modes_active} alt_marker={alt_marker_seen} input_modes={alt_input_modes_ok} cleared={modes_cleared}",
                probe.display()
            ),
        );
    }

    // 4. Presentation layer smoke test without a physical terminal.
    {
        let mut engine = AlacrittyEngine::with_history(5, 30, 10);
        engine.feed("\x1b[1;32mHELLO\x1b[0m 界\r\nsecond line".as_bytes());
        let backend = ratatui::backend::TestBackend::new(30, 6);
        let mut terminal = Terminal::new(backend)?;
        terminal.draw(|f| draw_ui(f, &engine, "status ok"))?;
        let buffer = terminal.backend().buffer();
        let mut rendered = String::new();
        for y in 0..6u16 {
            for x in 0..30u16 {
                rendered.push_str(buffer[(x, y)].symbol());
            }
            rendered.push('\n');
        }
        let ok = rendered.contains("HELLO")
            && rendered.contains("second line")
            && rendered.contains("status ok");
        check(
            &mut failed,
            "ratatui_render_smoke",
            ok,
            format!("rendered={rendered:?}"),
        );
    }

    if failed.is_empty() {
        println!("SELFTEST PASS");
        Ok(())
    } else {
        Err(format!("SELFTEST FAILED: {}", failed.join(", ")).into())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = parse_options().map_err(io::Error::other)?;
    if options.self_test {
        run_self_test(options)
    } else {
        run_interactive(options)
    }
}
