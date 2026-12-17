//! A shell backed by a PTY, read through a background thread and parsed by the
//! terminal emulator boundary in `pty::emulator`.
//!
//! The emulator is replaceable without changing portable-pty transport, process
//! lifecycle, workspace ownership or pane placement. vt100 remains the default
//! backend; the `alacritty` Cargo feature selects the alacritty_terminal backend.

mod emulator;
mod input;

use emulator::Emulator;
pub use emulator::ScreenSnapshot;

use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};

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
    /// Title shown in the tab bar, e.g. `sh`.
    pub title: String,
    emulator: Arc<Mutex<Emulator>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    rx: Receiver<()>,
    /// Last size we resized the pty to, so we only call `resize` when it actually changed.
    size: (u16, u16),
    /// The executable this tab was started with, so a saved tab can be reopened with the same
    /// shell rather than whatever happens to be the default next launch.
    shell: PathBuf,
    /// Set when the child exits, so the tab can say so instead of looking frozen.
    pub exit: Option<String>,
}

impl PtyTab {
    /// Tab title: the shell's basename, e.g. `sh`, `bash`, `zsh`.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The size this tab's pty currently believes it has, in `(cols, rows)`.
    #[cfg(test)]
    pub fn dimensions(&self) -> (u16, u16) {
        self.size
    }

    /// The executable this tab runs. Recorded at spawn so the tab can be persisted by shell.
    pub fn shell_path(&self) -> &std::path::Path {
        &self.shell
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
        let shell_path = shell.to_path_buf();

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

        let emulator = Arc::new(Mutex::new(Emulator::new(size.rows, size.cols)));
        let (tx, rx) = mpsc::sync_channel(1);
        let emulator_for_thread = Arc::clone(&emulator);
        let writer_for_thread = Arc::clone(&writer);
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let Ok(mut emulator) = emulator_for_thread.lock() else {
                            break;
                        };
                        emulator.feed(&buf[..n]);
                        let replies = emulator.take_replies();
                        drop(emulator);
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
            recording_root: None,
            seen: Default::default(),
            title,
            emulator,
            writer,
            master: pair.master,
            child,
            rx,
            size: (size.cols, size.rows),
            shell: shell_path,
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
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.resize(cols, rows);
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

    pub(crate) fn scroll_history(&mut self, rows: isize) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.scroll(rows);
        }
    }

    pub(crate) const fn supports_scrollback_selection(&self) -> bool {
        Emulator::supports_scrollback_selection()
    }

    pub(crate) fn begin_selection(&mut self, row: u16, col: u16) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.begin_selection(row, col);
        }
    }

    pub(crate) fn extend_selection(&mut self, row: u16, col: u16) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.extend_selection(row, col);
        }
    }

    pub(crate) fn finish_selection(&mut self) -> bool {
        self.emulator
            .lock()
            .map(|mut emulator| emulator.finish_selection())
            .unwrap_or(false)
    }

    pub(crate) fn clear_selection(&mut self) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.clear_selection();
        }
    }

    pub(crate) fn has_selection_state(&self) -> bool {
        self.emulator
            .lock()
            .map(|emulator| emulator.has_selection_state())
            .unwrap_or(false)
    }

    pub(crate) fn selection_text(&self) -> Option<String> {
        self.emulator
            .lock()
            .ok()
            .and_then(|emulator| emulator.selection_text())
    }

    pub fn scroll_to(&mut self, offset: u16) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.scroll_to(offset);
        }
    }

    #[cfg(all(test, feature = "alacritty"))]
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.feed(bytes);
        }
    }

    /// The visible screen as rows of cells, so the renderer can restyle them with the app's own
    /// styles instead of trusting the pty to have drawn a background.
    pub fn screen_snapshot(&self) -> ScreenSnapshot {
        self.emulator
            .lock()
            .map(|emulator| emulator.snapshot())
            .unwrap_or_default()
    }
}

impl Drop for PtyTab {
    fn drop(&mut self) {
        self.kill();
    }
}

fn io_err(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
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
