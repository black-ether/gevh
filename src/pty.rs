//! A shell backed by a PTY, read through a background thread and parsed by `vt100`.
//!
//! This is the `portable-pty` half of what herdr does. It is **not** as faithful as herdr: herdr
//! embeds `ghostty-vt`, a full terminal model with scrollback and wide-cell correctness. Here the
//! emulator is `vt100`, which handles cursor addressing, colours, alt-screen entry/exit and basic
//! SGR, but not everything a modern shell throws at it. The honest summary is: simple commands,
//! prompts, ANSI colour and most TUIs work; exotic features degrade.

mod input;

use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};

#[derive(Default)]
struct TerminalReplies {
    alternate_scroll: bool,
    bytes: Vec<u8>,
}

impl vt100::Callbacks for TerminalReplies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        prefix: Option<u8>,
        intermediate: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if prefix == Some(b'?')
            && intermediate.is_none()
            && matches!(command, 'h' | 'l')
            && params.contains(&&[1007][..])
        {
            self.alternate_scroll = command == 'h';
        }
        // ConPTY sends CSI 6 n and waits for a cursor report before it accepts keyboard input.
        if prefix.is_none() && intermediate.is_none() && params == [&[6][..]] && command == 'n' {
            let (row, col) = screen.cursor_position();
            let (_, cols) = screen.size();
            let col = col.min(cols.get() - 1);
            let _ = write!(self.bytes, "\x1b[{};{}R", row + 1, col + 1);
        }
    }
}

use std::{
    io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) fn launch_root() -> io::Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let root = std::path::absolute(std::env::temp_dir())?
        .join(format!("gevh-{}-{stamp}", std::process::id()));
    let builder = &mut std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
    builder.create(&root)?;
    Ok(root)
}

// Mirror gev-ai paths::config_dir_with. Avoid injecting an environment
// override when ai.toml may already specify a destination.
fn configured(cmd: &CommandBuilder) -> bool {
    let get = |key: &str| cmd.get_env(key).filter(|v| !v.is_empty());
    if get("GEV_AI_LOG_DIR").is_some() {
        return true;
    }
    let dir = get("GEV_CONFIG_DIR").map(PathBuf::from).or_else(|| {
        get("HOME")
            .or_else(|| get("USERPROFILE"))
            .map(PathBuf::from)
            .or_else(|| {
                let mut home = get("HOMEDRIVE")?.to_owned();
                home.push(get("HOMEPATH")?);
                Some(home.into())
            })
            .map(|h| h.join(".config/gev"))
    });
    let Some(dir) = dir else { return false };
    match std::fs::read_to_string(dir.join("ai.toml")) {
        Ok(text) => text.lines().any(|line| {
            let line = line.trim_start();
            !line.starts_with('#')
                && (line.contains("log_dir") || line.starts_with('"') && line.contains('\\'))
        }),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

pub(crate) fn pane_environment(cmd: &mut CommandBuilder) -> io::Result<Option<PathBuf>> {
    let root = launch_root()?;
    cmd.env("GEVH_PANE_ID", root.file_name().unwrap());
    if configured(cmd) {
        return Ok(None);
    }
    cmd.env("GEV_AI_LOG_DIR", &root);
    Ok(Some(root))
}

pub struct PtyTab {
    pub(crate) recording_root: Option<PathBuf>,
    pub(crate) seen: std::collections::HashSet<PathBuf>,
    pub(crate) owner: Option<crate::bsp::PaneId>,
    /// Title shown in the tab bar, e.g. `sh`.
    pub title: String,
    parser: Arc<Mutex<vt100::Parser<TerminalReplies>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    rx: Receiver<()>,
    /// Last size we resized the pty to, so we only call `resize` when it actually changed.
    size: (u16, u16),
    /// The last mouse event, captured only when wheel diagnostics are enabled.
    pub(crate) last_mouse: Option<MouseTrace>,
    /// Set when the child exits, so the tab can say so instead of looking frozen.
    pub exit: Option<String>,
}

/// Child-side facts about one mouse event, filled only when `GEVH_WHEEL_LOG` is set.
#[derive(Clone)]
pub(crate) struct MouseTrace {
    /// Last size requested from the PTY (columns, rows).
    pub(crate) pty: (u16, u16),
    /// The emulator's own screen size, which the renderer draws.
    pub(crate) screen: (u16, u16),
    /// Host scrollback currently available.
    pub(crate) history: u16,
    /// Host scrollback offset before and after the event.
    pub(crate) offset: (u16, u16),
    pub(crate) tracking: &'static str,
    pub(crate) encoding: &'static str,
    pub(crate) alternate: bool,
    pub(crate) alternate_scroll: bool,
    /// `child-report`, `alternate-scroll`, `host-history` or `host-history-gutter`.
    pub(crate) policy: &'static str,
    pub(crate) report: Vec<u8>,
}

impl PtyTab {
    /// Tab title: the shell's basename, e.g. `sh`, `bash`, `zsh`.
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn spawn(cols: u16, rows: u16, shell: &std::path::Path) -> std::io::Result<Self> {
        let mut command = CommandBuilder::new(shell);
        let root = pane_environment(&mut command)?;
        let mut tab = Self::spawn_command(cols, rows, shell, command)?;
        tab.recording_root = root;
        Ok(tab)
    }

    pub(crate) fn spawn_command(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        mut cmd: CommandBuilder,
    ) -> std::io::Result<Self> {
        let pty = portable_pty::native_pty_system();
        let size = PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty.openpty(size).map_err(io_err)?;

        let title = crate::shell::label(shell).into_owned();

        // Login mode loads Bash profiles and Git for Windows' shell initialization.
        if title.eq_ignore_ascii_case("bash") {
            cmd.args(["--login", "-i"]);
        }
        // Inherit everything, including TERM/COLORTERM, so the shell behaves as it would in the
        // terminal that launched us. portable-pty copies the environment by default; this is
        // explicit so the intent is visible.
        cmd.env(
            "TERM",
            std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into()),
        );
        if let Ok(cwd) = std::env::current_dir() {
            cmd.cwd(cwd);
        }
        // A bash-style prompt string leaks into `sh`, which prints `\w $` literally. Clearing
        // PS1 lets the shell fall back to its own default prompt instead.
        if matches!(title.as_str(), "sh" | "dash" | "ash") {
            cmd.env("PS1", "");
            cmd.env_remove("PROMPT_COMMAND");
        }

        let child = pair.slave.spawn_command(cmd).map_err(io_err)?;
        // The slave must be dropped on this side, or EOF never arrives when the child exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().map_err(io_err)?;
        let writer = Arc::new(Mutex::new(pair.master.take_writer().map_err(io_err)?));

        let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(
            nz(size.rows),
            nz(size.cols),
            2000,
            TerminalReplies::default(),
        )));
        let (tx, rx) = mpsc::sync_channel(1);
        let parser_for_thread = Arc::clone(&parser);
        let writer_for_thread = Arc::clone(&writer);
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let Ok(mut parser) = parser_for_thread.lock() else {
                            break;
                        };
                        parser.process(&buf[..n]);
                        let replies = std::mem::take(&mut parser.callbacks_mut().bytes);
                        drop(parser);
                        if !replies.is_empty() {
                            let Ok(mut writer) = writer_for_thread.lock() else {
                                break;
                            };
                            if writer
                                .write_all(&replies)
                                .and_then(|()| writer.flush())
                                .is_err()
                            {
                                break;
                            }
                        }
                        if matches!(tx.try_send(()), Err(TrySendError::Disconnected(()))) {
                            break;
                        }
                    }
                }
            }
        });

        Ok(Self {
            owner: None,
            recording_root: None,
            seen: Default::default(),
            title,
            parser,
            writer,
            master: pair.master,
            child,
            rx,
            size: (size.cols, size.rows),
            last_mouse: None,
            exit: None,
        })
    }

    /// Ends the shell. Closing a tab must not leave an orphan holding the pty open.
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// True if the child has exited.
    pub fn exited(&mut self) -> bool {
        if self.exit.is_some() {
            return true;
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.exit = Some(format!("exited: {status}"));
                true
            }
            _ => false,
        }
    }

    /// Drains anything the reader thread produced. Returns true if new bytes arrived, which is the
    /// app's cue to redraw. The parser itself is fed by the reader thread, so this only needs to
    /// notice that the *next* frame would look different.
    pub fn pump(&mut self) -> bool {
        self.rx.try_recv().is_ok()
    }

    /// Resize the pty. Cheap when unchanged; this is called every frame.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if self.size == (cols, rows) {
            return;
        }
        if let Ok(mut p) = self.parser.lock() {
            p.set_size(nz(rows), nz(cols));
        }
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        self.size = (cols, rows);
    }

    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.scroll_to(0);
        self.write_bytes(bytes);
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    fn scroll(&mut self, rows: isize) {
        if let Ok(mut parser) = self.parser.lock() {
            let screen = parser.screen_mut();
            screen.set_scrollback(screen.scrollback().saturating_add_signed(rows));
        }
    }

    /// `(scrollback offset, available history)` for the host viewport.
    pub(crate) fn host_offsets(&self) -> (u16, u16) {
        match self.parser.lock() {
            Ok(parser) => {
                let screen = parser.screen();
                (screen.scrollback() as u16, screen.scrollback_len() as u16)
            }
            Err(_) => (0, 0),
        }
    }

    /// `(rows, cols)` of the emulator screen, which may briefly differ from the PTY after resize.
    pub(crate) fn screen_size(&self) -> (u16, u16) {
        match self.parser.lock() {
            Ok(parser) => {
                let (rows, cols) = parser.screen().size();
                (cols.get(), rows.get())
            }
            Err(_) => (0, 0),
        }
    }

    pub fn scroll_to(&mut self, offset: u16) {
        if let Ok(mut parser) = self.parser.lock() {
            parser.screen_mut().set_scrollback(usize::from(offset));
        }
    }

    /// The visible screen as rows of cells, so the renderer can restyle them with the app's own
    /// styles instead of trusting the pty to have drawn a background.
    pub fn screen_snapshot(&self) -> ScreenSnapshot {
        let Ok(parser) = self.parser.lock() else {
            return ScreenSnapshot::default();
        };
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        let mut out = Vec::with_capacity(rows as usize);
        for r in 0..rows {
            let mut line = Vec::with_capacity(cols as usize);
            for c in 0..cols {
                match screen.cell(r, c) {
                    Some(cell) => {
                        let mut text = cell.contents().to_string();
                        if text.is_empty() {
                            text.push(' ');
                        }
                        let mut modifiers = ratatui::style::Modifier::empty();
                        if cell.bold() {
                            modifiers |= ratatui::style::Modifier::BOLD;
                        }
                        if cell.italic() {
                            modifiers |= ratatui::style::Modifier::ITALIC;
                        }
                        if cell.underline() {
                            modifiers |= ratatui::style::Modifier::UNDERLINED;
                        }
                        if cell.inverse() {
                            modifiers |= ratatui::style::Modifier::REVERSED;
                        }
                        line.push(Cell {
                            text,
                            fg: conv(cell.fgcolor()),
                            bg: Some(conv(cell.bgcolor())),
                            modifiers,
                            wide: cell.is_wide(),
                            wide_cont: cell.is_wide_continuation(),
                        });
                    }
                    None => line.push(Cell::blank()),
                }
            }
            out.push(line);
        }
        let cursor = (screen.scrollback() == 0 && !screen.hide_cursor()).then(|| {
            let (row, col) = screen.cursor_position();
            (col.min(cols - 1), row)
        });
        ScreenSnapshot {
            lines: out,
            cursor,
            scrollback: screen.scrollback() as u16,
            history: screen.scrollback_len() as u16,
        }
    }
}

#[derive(Default)]
pub struct ScreenSnapshot {
    pub lines: Vec<Vec<Cell>>,
    pub cursor: Option<(u16, u16)>,
    pub scrollback: u16,
    pub history: u16,
}

impl Drop for PtyTab {
    fn drop(&mut self) {
        self.kill();
    }
}

/// One screen cell, already resolved to a ratatui colour.
#[derive(Clone, Debug)]
pub struct Cell {
    pub text: String,
    pub fg: ratatui::style::Color,
    pub bg: Option<ratatui::style::Color>,
    pub modifiers: ratatui::style::Modifier,
    pub wide: bool,
    pub wide_cont: bool,
}

impl Cell {
    fn blank() -> Self {
        Self {
            text: " ".to_string(),
            fg: ratatui::style::Color::Reset,
            bg: None,
            modifiers: ratatui::style::Modifier::empty(),
            wide: false,
            wide_cont: false,
        }
    }
}

fn conv(c: vt100::Color) -> ratatui::style::Color {
    use ratatui::style::Color as R;
    match c {
        vt100::Color::Default => R::Reset,
        vt100::Color::Idx(i) => match i {
            0 => R::Black,
            1 => R::Red,
            2 => R::Green,
            3 => R::Yellow,
            4 => R::Blue,
            5 => R::Magenta,
            6 => R::Cyan,
            7 => R::Gray,
            8 => R::DarkGray,
            9 => R::LightRed,
            10 => R::LightGreen,
            11 => R::LightYellow,
            12 => R::LightBlue,
            13 => R::LightMagenta,
            14 => R::LightCyan,
            15 => R::White,
            n => R::Indexed(n),
        },
        vt100::Color::Rgb(r, g, b) => R::Rgb(r, g, b),
    }
}

/// vt100 0.18 takes `NonZeroU16` dimensions; rows and cols are already clamped to >= 1.
fn nz(v: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(v.max(1)).expect("clamped to at least 1")
}

fn io_err(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_current_cursor_position_for_a_split_query() {
        let mut parser =
            vt100::Parser::new_with_callbacks(nz(24), nz(80), 0, TerminalReplies::default());
        parser.process(b"\x1b[3;4H\x1b[6");
        assert!(parser.callbacks().bytes.is_empty());
        parser.process(b"n\x1b[1;80Hx\x1b[6n");
        assert_eq!(parser.callbacks().bytes, b"\x1b[3;4R\x1b[1;80R");
    }
}

#[cfg(test)]
mod environment_tests {
    use super::*;
    #[test]
    fn isolated_and_preserves_destinations() {
        let home = launch_root().unwrap();
        let mut command = CommandBuilder::new("shell");
        command.env_remove("GEV_AI_LOG_DIR");
        command.env("GEV_CONFIG_DIR", &home);
        let mut other = command.clone();
        let a = pane_environment(&mut command).unwrap().unwrap();
        let b = pane_environment(&mut other).unwrap().unwrap();
        assert_ne!(a, b);
        assert_eq!(command.get_env("GEVH_PANE_ID"), a.file_name());
        assert_eq!(command.get_env("GEV_AI_LOG_DIR"), Some(a.as_os_str()));
        assert!(pane_environment(&mut command).unwrap().is_none());
        assert_eq!(command.get_env("GEV_AI_LOG_DIR"), Some(a.as_os_str()));
        other.env_remove("GEV_AI_LOG_DIR");
        std::fs::write(home.join("ai.toml"), "log_dir = 'custom'").unwrap();
        assert!(pane_environment(&mut other).unwrap().is_none());
        assert!(other.get_env("GEV_AI_LOG_DIR").is_none());
    }
}
