//! A shell backed by a PTY, read through a background thread and parsed by the
//! terminal emulator boundary in `pty::emulator`.
//!
//! The emulator sits behind a narrow boundary without changing portable-pty
//! transport, process lifecycle, workspace ownership or pane placement.
//! Alacritty is the sole terminal emulator backend.

mod delivery;
mod emulator;
mod input;
#[cfg(test)]
mod paste_tests;

#[cfg(test)]
mod resource_tests;

pub(crate) mod recording;
pub(crate) mod retention;

#[cfg(test)]
pub(crate) use delivery::fail_next_input_writer_spawn;
#[cfg(test)]
pub(crate) use delivery::registry_scope;
pub(crate) use delivery::{CloseReport, InputOutcome, InputRejection, InputTicket};
pub(crate) use input::{validate_paste_text, ExternalInputAction, InputKey, PasteRejection};
pub(crate) use recording::{
    CaptureOptions, InputOrigin, RecorderOptions, StartInfo, TerminalRecorder,
};

use emulator::Emulator;
pub use emulator::{ScreenSnapshot, ScreenText, TextCaptureError};

use std::ffi::{OsStr, OsString};
use std::io::Read;
#[cfg(test)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[cfg(test)]
use delivery::write_to_pty;
use delivery::{InputDelivery, TerminalResourceReservation, WorkerToken};

use portable_pty::{Child, CommandBuilder, ExitStatus, MasterPty, PtySize};

use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

/// Test-only temporary fixture root under the gevh-owned test purpose.
/// Managed recording roots are persistent and allocated by
/// [`allocate_managed_launch_root`].
#[cfg(test)]
pub(crate) fn launch_root() -> io::Result<crate::temp::TestDir> {
    crate::temp::TestDir::try_new("launch")
}

pub(crate) use crate::app_data::resolve_home;

/// Canonical default gev recording root: `<home>/.gev/sessions`.
pub(crate) fn sessions_root_for_home(home: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(home)?.join(".gev").join("sessions"))
}

/// Managed launch roots live under `<home>/.gev/sessions/managed`.
pub(crate) fn managed_root_for_home(home: &Path) -> io::Result<PathBuf> {
    Ok(sessions_root_for_home(home)?.join("managed"))
}

/// Gev configuration directory: `GEV_CONFIG_DIR` or `<home>/.config/gev`.
pub(crate) fn config_dir_for_home(home: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(home)?.join(".config").join("gev"))
}

#[cfg(test)]
pub(crate) fn test_home() -> PathBuf {
    std::thread_local! {
        static TEST_HOME: crate::temp::TestDir = crate::temp::TestDir::new("test-home");
    }
    TEST_HOME.with(|home| home.path().to_path_buf())
}

fn command_env(cmd: &CommandBuilder, key: &str) -> Option<OsString> {
    cmd.get_env(key).map(OsStr::to_os_string)
}

// Mirror gev-ai paths::config_dir_with. Avoid injecting an environment
// override when ai.toml may already specify a destination.
fn configured(cmd: &CommandBuilder, home: Option<&Path>) -> bool {
    if command_env(cmd, "GEV_AI_LOG_DIR").is_some_and(|value| !value.is_empty()) {
        return true;
    }
    let default_home = home
        .map(Path::to_path_buf)
        .or_else(|| resolve_home(|key| command_env(cmd, key)));
    let dir = command_env(cmd, "GEV_CONFIG_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| default_home.and_then(|home| config_dir_for_home(&home).ok()));
    let Some(dir) = dir else { return false };
    match std::fs::read_to_string(dir.join("ai.toml")) {
        Ok(text) => text.lines().any(|line| {
            let line = line.trim_start();
            !line.starts_with('#')
                && (line.contains("log_dir") || line.starts_with('"') && line.contains('\\'))
        }),
        // NotFound and NotADirectory both mean "no readable ai.toml here": the
        // latter occurs on Unix when a path component (e.g. HOME) is a plain
        // file, which must not be mistaken for an existing configuration.
        Err(e) => !matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        ),
    }
}

static NEXT_LAUNCH: AtomicU64 = AtomicU64::new(0);

fn next_launch_id() -> String {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let counter = NEXT_LAUNCH.fetch_add(1, Ordering::Relaxed);
    format!("gevh-{}-{stamp}-{counter}", std::process::id())
}

/// Allocate one unique launch directory under the managed root. Creation is
/// exclusive and absolute, and failures are reported instead of falling back
/// to temporary storage.
pub(crate) fn allocate_managed_launch_root(base: &Path) -> io::Result<PathBuf> {
    let base = std::path::absolute(base)?;
    std::fs::create_dir_all(&base)?;
    for _ in 0..64 {
        let root = base.join(next_launch_id());
        let builder = &mut std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
        match builder.create(&root) {
            Ok(()) => return Ok(root),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "cannot create managed recording directory {}: {error}",
                        root.display()
                    ),
                ))
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot allocate a unique managed recording directory",
    ))
}

fn pane_environment_with_home(
    cmd: &mut CommandBuilder,
    home: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    if configured(cmd, home) {
        cmd.env("GEVH_PANE_ID", next_launch_id());
        return Ok(None);
    }
    let home = home.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "cannot resolve a home directory for managed gev recordings",
        )
    })?;
    let base = managed_root_for_home(home)?;
    let root = allocate_managed_launch_root(&base)?;
    let id = root
        .file_name()
        .ok_or_else(|| io::Error::other("managed recording directory has no name"))?;
    cmd.env("GEVH_PANE_ID", id);
    cmd.env("GEV_AI_LOG_DIR", &root);
    Ok(Some(root))
}

pub(crate) fn pane_environment(cmd: &mut CommandBuilder) -> io::Result<Option<PathBuf>> {
    #[cfg(test)]
    let home = Some(test_home());
    #[cfg(not(test))]
    let home = resolve_home(|key| command_env(cmd, key));
    pane_environment_with_home(cmd, home.as_deref())
}

/// Non-environment launch options for a terminal tab. These are persistent
/// configuration, not process state: executable identity stays separate and
/// `working_directory` is the configured launch directory, not the shell's
/// changing current directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShellOptions {
    pub(crate) args: Vec<String>,
    pub(crate) title: Option<String>,
    pub(crate) working_directory: Option<PathBuf>,
}

static NEXT_READER_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_READER_SPAWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn fail_next_reader_spawn() {
    FAIL_NEXT_READER_SPAWN.with(|flag| flag.set(true));
}

#[cfg(test)]
fn take_fail_reader_spawn() -> bool {
    FAIL_NEXT_READER_SPAWN.with(|flag| flag.replace(false))
}

#[cfg(unix)]
mod unix_signals {
    use std::io;

    pub(super) const SIGHUP: i32 = 1;
    pub(super) const SIGKILL: i32 = 9;

    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }

    pub(super) fn send(pid: u32, signal: i32) -> io::Result<()> {
        // SAFETY: kill takes no pointers and operates on the process id.
        let result = unsafe { kill(pid as i32, signal) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(unix)]
fn terminate_unix_child(child: &mut (dyn Child + Send + Sync)) -> Option<ExitStatus> {
    let Some(pid) = child.process_id() else {
        return None;
    };
    let started = std::time::Instant::now();
    let _sighup_result = unix_signals::send(pid, unix_signals::SIGHUP);
    let grace_deadline = started + Duration::from_millis(200);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(test)]
                {
                    let elapsed = started.elapsed();
                    if elapsed >= Duration::from_millis(200) {
                        eprintln!(
                            "PtyTab unix kill: pid={pid} phase=sighup sighup={_sighup_result:?} elapsed={elapsed:?} status={status}"
                        );
                    }
                }
                return Some(status);
            }
            Ok(None) if std::time::Instant::now() < grace_deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => break,
            Err(error) => {
                #[cfg(test)]
                eprintln!(
                    "PtyTab unix kill: pid={pid} phase=grace-wait sighup={_sighup_result:?} elapsed={:?} error={error:?}",
                    started.elapsed()
                );
                let _ = error;
                return None;
            }
        }
    }
    let _kill_result = unix_signals::send(pid, unix_signals::SIGKILL);
    let kill_deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(test)]
                {
                    let elapsed = started.elapsed();
                    if elapsed >= Duration::from_millis(200) {
                        eprintln!(
                            "PtyTab unix kill: pid={pid} phase=sigkill sighup={_sighup_result:?} sigkill={_kill_result:?} elapsed={elapsed:?} status={status}"
                        );
                    }
                }
                return Some(status);
            }
            Ok(None) if std::time::Instant::now() < kill_deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                #[cfg(test)]
                eprintln!(
                    "PtyTab unix kill: pid={pid} phase=sigkill-timeout sighup={_sighup_result:?} sigkill={_kill_result:?} elapsed={:?}",
                    started.elapsed()
                );
                return None;
            }
            Err(error) => {
                #[cfg(test)]
                eprintln!(
                    "PtyTab unix kill: pid={pid} phase=sigkill-wait sighup={_sighup_result:?} sigkill={_kill_result:?} elapsed={:?} error={error:?}",
                    started.elapsed()
                );
                let _ = error;
                return None;
            }
        }
    }
}

/// Signal that ended a Unix terminal process, retaining both the canonical
/// name and the platform signal number when it can be determined. Windows
/// terminals always report `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSignal {
    pub name: String,
    pub number: Option<u32>,
}

impl TerminalSignal {
    /// Human/wire label carrying both name and number when known.
    pub fn label(&self) -> String {
        match self.number {
            Some(number) => format!("{} ({number})", self.name),
            None => self.name.clone(),
        }
    }
}

/// Structured process exit retained from the first observation of a terminal
/// child's status. `code` is the raw `u32` reported by portable-pty; a Unix
/// signal death also carries the signal and its shell-convention `128+signal`
/// effective code via [`TerminalExit::effective_code`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalExit {
    pub code: u32,
    pub signal: Option<TerminalSignal>,
    pub exited_at: String,
}

impl TerminalExit {
    pub fn effective_code(&self) -> u32 {
        self.signal
            .as_ref()
            .and_then(|signal| signal.number)
            .map(|number| 128u32.saturating_add(number))
            .unwrap_or(self.code)
    }

    pub fn is_signaled(&self) -> bool {
        self.signal.is_some()
    }
}

fn now_utc_rfc3339() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let timestamp = time::OffsetDateTime::from_unix_timestamp_nanos(
        i128::try_from(duration.as_nanos()).unwrap_or(0),
    )
    .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        timestamp.year(),
        u8::from(timestamp.month()),
        timestamp.day(),
        timestamp.hour(),
        timestamp.minute(),
        timestamp.second(),
        timestamp.millisecond()
    )
}

#[cfg(any(unix, test))]
fn signal_number_for_name(name: &str) -> Option<u32> {
    match name {
        "SIGHUP" => Some(1),
        "SIGINT" => Some(2),
        "SIGQUIT" => Some(3),
        "SIGILL" => Some(4),
        "SIGTRAP" => Some(5),
        "SIGABRT" => Some(6),
        "SIGBUS" => Some(if cfg!(target_os = "macos") { 10 } else { 7 }),
        "SIGFPE" => Some(8),
        "SIGKILL" => Some(9),
        "SIGUSR1" => Some(if cfg!(target_os = "macos") { 30 } else { 10 }),
        "SIGSEGV" => Some(11),
        "SIGUSR2" => Some(if cfg!(target_os = "macos") { 31 } else { 12 }),
        "SIGPIPE" => Some(13),
        "SIGALRM" => Some(14),
        "SIGTERM" => Some(15),
        "SIGCHLD" => Some(if cfg!(target_os = "macos") { 20 } else { 17 }),
        "SIGCONT" => Some(if cfg!(target_os = "macos") { 19 } else { 18 }),
        "SIGSTOP" => Some(if cfg!(target_os = "macos") { 17 } else { 19 }),
        "SIGTSTP" => Some(if cfg!(target_os = "macos") { 18 } else { 20 }),
        "SIGTTIN" => Some(21),
        "SIGTTOU" => Some(22),
        "SIGURG" => Some(if cfg!(target_os = "macos") { 16 } else { 23 }),
        "SIGXCPU" => Some(24),
        "SIGXFSZ" => Some(25),
        "SIGVTALRM" => Some(26),
        "SIGPROF" => Some(27),
        "SIGWINCH" => Some(28),
        "SIGIO" => Some(if cfg!(target_os = "macos") { 23 } else { 29 }),
        "SIGPWR" => Some(30),
        "SIGSYS" => Some(if cfg!(target_os = "macos") { 12 } else { 31 }),
        _ => None,
    }
}

#[cfg(any(unix, test))]
fn signal_name_for_number(number: u32) -> Option<&'static str> {
    match number {
        1 => Some("SIGHUP"),
        2 => Some("SIGINT"),
        3 => Some("SIGQUIT"),
        4 => Some("SIGILL"),
        5 => Some("SIGTRAP"),
        6 => Some("SIGABRT"),
        7 if !cfg!(target_os = "macos") => Some("SIGBUS"),
        8 => Some("SIGFPE"),
        9 => Some("SIGKILL"),
        10 => Some(if cfg!(target_os = "macos") {
            "SIGBUS"
        } else {
            "SIGUSR1"
        }),
        11 => Some("SIGSEGV"),
        12 => Some(if cfg!(target_os = "macos") {
            "SIGSYS"
        } else {
            "SIGUSR2"
        }),
        13 => Some("SIGPIPE"),
        14 => Some("SIGALRM"),
        15 => Some("SIGTERM"),
        16 if cfg!(target_os = "macos") => Some("SIGURG"),
        17 => Some(if cfg!(target_os = "macos") {
            "SIGSTOP"
        } else {
            "SIGCHLD"
        }),
        18 => Some(if cfg!(target_os = "macos") {
            "SIGTSTP"
        } else {
            "SIGCONT"
        }),
        19 => Some(if cfg!(target_os = "macos") {
            "SIGCONT"
        } else {
            "SIGSTOP"
        }),
        20 => Some(if cfg!(target_os = "macos") {
            "SIGCHLD"
        } else {
            "SIGTSTP"
        }),
        21 => Some("SIGTTIN"),
        22 => Some("SIGTTOU"),
        23 => Some(if cfg!(target_os = "macos") {
            "SIGIO"
        } else {
            "SIGURG"
        }),
        24 => Some("SIGXCPU"),
        25 => Some("SIGXFSZ"),
        26 => Some("SIGVTALRM"),
        27 => Some("SIGPROF"),
        28 => Some("SIGWINCH"),
        29 if !cfg!(target_os = "macos") => Some("SIGIO"),
        30 => Some(if cfg!(target_os = "macos") {
            "SIGUSR1"
        } else {
            "SIGPWR"
        }),
        31 => Some(if cfg!(target_os = "macos") {
            "SIGUSR2"
        } else {
            "SIGSYS"
        }),
        _ => None,
    }
}

#[cfg(any(unix, test))]
fn terminal_signal_for_number(number: u32) -> TerminalSignal {
    let name = signal_name_for_number(number)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("SIG{number}"));
    TerminalSignal {
        name,
        number: Some(number),
    }
}

#[cfg(any(unix, test))]
fn parse_unix_signal(raw: &str) -> TerminalSignal {
    let trimmed = raw.trim();
    // macOS strsignal descriptions carry a numeric suffix such as
    // "Hangup: 1" or "Killed: 9"; the number is authoritative and the
    // canonical name is derived from it.
    if let Some((_, suffix)) = trimmed.rsplit_once(':') {
        let suffix = suffix.trim();
        if !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            if let Ok(number) = suffix.parse::<u32>() {
                return terminal_signal_for_number(number);
            }
        }
    }
    let normalized = trimmed.to_ascii_lowercase();
    let canonical = match normalized.as_str() {
        "hangup" | "sighup" => Some("SIGHUP"),
        "interrupt" | "sigint" => Some("SIGINT"),
        "quit" | "sigquit" => Some("SIGQUIT"),
        "illegal instruction" | "sigill" => Some("SIGILL"),
        "trace/breakpoint trap" | "trace/bpt trap" | "sigtrap" => Some("SIGTRAP"),
        "aborted" | "abort trap" | "abort" | "sigabrt" => Some("SIGABRT"),
        "bus error" | "sigbus" => Some("SIGBUS"),
        "floating point exception" | "sigfpe" => Some("SIGFPE"),
        "killed" | "sigkill" => Some("SIGKILL"),
        "user defined signal 1" | "sigusr1" => Some("SIGUSR1"),
        "segmentation fault" | "sigsegv" => Some("SIGSEGV"),
        "user defined signal 2" | "sigusr2" => Some("SIGUSR2"),
        "broken pipe" | "sigpipe" => Some("SIGPIPE"),
        "alarm clock" | "sigalrm" => Some("SIGALRM"),
        "terminated" | "sigterm" => Some("SIGTERM"),
        "stopped (signal)" | "stopped" | "sigstop" => Some("SIGSTOP"),
        "stopped (tty input)" | "sigttin" => Some("SIGTTIN"),
        "stopped (tty output)" | "sigttou" => Some("SIGTTOU"),
        "suspended" | "sigtstp" => Some("SIGTSTP"),
        "child exited" | "sigchld" => Some("SIGCHLD"),
        "continued" | "sigcont" => Some("SIGCONT"),
        "urgent i/o condition" | "sigurg" => Some("SIGURG"),
        "cpu time limit exceeded" | "sigxcpu" => Some("SIGXCPU"),
        "file size limit exceeded" | "sigxfsz" => Some("SIGXFSZ"),
        "virtual timer expired" | "sigvtalrm" => Some("SIGVTALRM"),
        "profiling timer expired" | "sigprof" => Some("SIGPROF"),
        "window changed" | "sigwinch" => Some("SIGWINCH"),
        "i/o possible" | "sigio" => Some("SIGIO"),
        "power failure" | "sigpwr" => Some("SIGPWR"),
        "bad system call" | "sigsys" => Some("SIGSYS"),
        _ => None,
    };
    if let Some(name) = canonical {
        return TerminalSignal {
            name: name.to_owned(),
            number: signal_number_for_name(name),
        };
    }
    let numeric = trimmed
        .strip_prefix("Signal ")
        .or_else(|| trimmed.strip_prefix("signal "))
        .and_then(|value| value.parse::<u32>().ok());
    if let Some(number) = numeric {
        return terminal_signal_for_number(number);
    }
    let name = trimmed.strip_prefix("SIG").map_or_else(
        || trimmed.to_owned(),
        |suffix| format!("SIG{}", suffix.to_ascii_uppercase()),
    );
    TerminalSignal { name, number: None }
}

fn terminal_exit_from_status(status: &ExitStatus) -> TerminalExit {
    #[cfg(unix)]
    let signal = status.signal().map(parse_unix_signal);
    #[cfg(not(unix))]
    let signal = {
        let _ = status.signal();
        None
    };
    TerminalExit {
        code: status.exit_code(),
        signal,
        exited_at: now_utc_rfc3339(),
    }
}

pub struct PtyTab {
    pub(crate) recording_root: Option<PathBuf>,
    pub(crate) seen: std::collections::HashSet<PathBuf>,
    /// Title shown in the tab bar, e.g. `sh`.
    pub title: String,
    emulator: Arc<Mutex<Emulator>>,
    input: InputDelivery,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Box<dyn Child + Send + Sync>,
    rx: Receiver<()>,
    reader_done: Receiver<()>,
    reader_thread: Option<thread::JoinHandle<()>>,
    reader_token: Option<WorkerToken>,
    resources: TerminalResourceReservation,
    terminal_recorder: Option<TerminalRecorder>,
    recording_feedback_reported: bool,
    /// Last size we resized the pty to, so we only call `resize` when it actually changed.
    size: (u16, u16),
    /// The executable this tab was started with, so a saved tab can be reopened with the same
    /// shell rather than whatever happens to be the default next launch.
    shell: PathBuf,
    /// Persistent launch options (arguments, optional tab name, configured
    /// launch directory) kept separate from the live process and emulator.
    options: ShellOptions,
    /// Set when the child exits, so the tab can say so instead of looking frozen.
    pub exit: Option<String>,
    /// Structured first-observation exit status retained alongside the legacy
    /// display string used by the TUI and recordings.
    pub exit_info: Option<TerminalExit>,
}

impl PtyTab {
    /// Tab title: the shell's basename, e.g. `sh`, `bash`, `zsh`.
    #[cfg(test)]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The size this tab's pty currently believes it has, in `(cols, rows)`.
    pub fn dimensions(&self) -> (u16, u16) {
        self.size
    }

    #[cfg(test)]
    pub(crate) fn resource_reservation_id(&self) -> u64 {
        self.resources.reservation_id()
    }

    #[cfg(test)]
    pub(crate) fn reader_finished(&self) -> bool {
        self.reader_thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
    }

    /// The executable this tab runs. Recorded at spawn so the tab can be persisted by shell.
    pub fn shell_path(&self) -> &std::path::Path {
        &self.shell
    }

    pub(crate) fn options(&self) -> &ShellOptions {
        &self.options
    }

    /// The name the tab strip should show: a configured name overrides the
    /// executable label without changing the shell's actual identity.
    pub(crate) fn tab_title(&self) -> &str {
        self.options.title.as_deref().unwrap_or(&self.title)
    }

    /// Set or clear the configured display name without touching the process,
    /// emulator, executable or launch configuration.
    pub(crate) fn set_tab_title(&mut self, title: Option<String>) {
        self.options.title = title;
    }

    pub(crate) fn spawn_configured_with_options(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        launch: &ShellOptions,
        directory: Option<PathBuf>,
        capture: CaptureOptions,
    ) -> std::io::Result<Self> {
        Self::spawn_with_directory(
            cols,
            rows,
            shell,
            launch,
            directory,
            RecorderOptions {
                capture,
                ..Default::default()
            },
        )
    }

    /// Spawn an explicit argv directly: `shell` is argv[0] and `launch.args`
    /// are argv[1..]. No shell defaults (such as bash login flags) are added.
    pub(crate) fn spawn_direct_with_options(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        launch: &ShellOptions,
        directory: Option<PathBuf>,
        capture: CaptureOptions,
    ) -> std::io::Result<Self> {
        Self::spawn_command_recording(
            cols,
            rows,
            shell,
            CommandBuilder::new(shell),
            Some(launch),
            directory,
            RecorderOptions {
                capture,
                ..Default::default()
            },
            true,
            false,
        )
    }

    fn spawn_with_directory(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        launch: &ShellOptions,
        directory: Option<PathBuf>,
        options: RecorderOptions,
    ) -> std::io::Result<Self> {
        Self::spawn_command_recording(
            cols,
            rows,
            shell,
            CommandBuilder::new(shell),
            Some(launch),
            directory,
            options,
            true,
            true,
        )
    }

    pub(crate) fn spawn_command(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        cmd: CommandBuilder,
    ) -> std::io::Result<Self> {
        Self::spawn_command_recording(
            cols,
            rows,
            shell,
            cmd,
            None,
            recording::terminal_recordings_dir(),
            RecorderOptions::default(),
            false,
            true,
        )
    }

    #[cfg(test)]
    pub(crate) fn spawn_command_with_recording(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        cmd: CommandBuilder,
        directory: Option<PathBuf>,
        options: RecorderOptions,
    ) -> std::io::Result<Self> {
        Self::spawn_command_recording(
            cols, rows, shell, cmd, None, directory, options, false, true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_command_recording(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        cmd: CommandBuilder,
        launch: Option<&ShellOptions>,
        recording_directory: Option<PathBuf>,
        recorder_options: RecorderOptions,
        inject_pane_environment: bool,
        shell_defaults: bool,
    ) -> std::io::Result<Self> {
        let resources = TerminalResourceReservation::acquire_global(2).map_err(io_err)?;
        let result = Self::spawn_command_recording_reserved(
            cols,
            rows,
            shell,
            cmd,
            launch,
            recording_directory,
            recorder_options,
            resources.clone(),
            inject_pane_environment,
            shell_defaults,
        );
        if result.is_err() {
            // Startup rollback cancels worker slots that were reserved but
            // never started. Spawned workers already hold guards; if one is
            // still alive (for example a detached blocked writer), the
            // reservation stays occupied until that worker exits.
            resources.cancel_pending_workers(2);
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_command_recording_reserved(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        mut cmd: CommandBuilder,
        launch: Option<&ShellOptions>,
        recording_directory: Option<PathBuf>,
        recorder_options: RecorderOptions,
        resources: TerminalResourceReservation,
        inject_pane_environment: bool,
        shell_defaults: bool,
    ) -> std::io::Result<Self> {
        // Acquire the terminal reservation before allocating any managed
        // recording root, so resource-limit rejection leaves nothing behind.
        let recording_root = if inject_pane_environment {
            pane_environment(&mut cmd)?
        } else {
            None
        };
        let result = Self::spawn_command_recording_inner(
            cols,
            rows,
            shell,
            cmd,
            launch,
            recording_directory,
            recorder_options,
            resources,
            shell_defaults,
        );
        match result {
            Ok(mut tab) => {
                tab.recording_root = recording_root;
                Ok(tab)
            }
            Err(error) => {
                if let Some(root) = recording_root {
                    let _ = std::fs::remove_dir_all(root);
                }
                Err(error)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_command_recording_inner(
        cols: u16,
        rows: u16,
        shell: &std::path::Path,
        mut cmd: CommandBuilder,
        launch: Option<&ShellOptions>,
        recording_directory: Option<PathBuf>,
        recorder_options: RecorderOptions,
        resources: TerminalResourceReservation,
        shell_defaults: bool,
    ) -> std::io::Result<Self> {
        let pty = portable_pty::native_pty_system();
        let size = PtySize {
            rows: rows.max(1),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty.openpty(size).map_err(io_err)?;

        let title = crate::shell::label(shell).into_owned();
        let shell_path = shell.to_path_buf();

        let default_launch = ShellOptions::default();
        let launch = launch.unwrap_or(&default_launch);
        // Custom arguments replace the default login flags; login mode remains
        // the default for Bash only when no explicit argv was supplied.
        if !launch.args.is_empty() {
            cmd.args(&launch.args);
        } else if shell_defaults && title.eq_ignore_ascii_case("bash") {
            cmd.args(["--login", "-i"]);
        }
        // Inherit everything, including TERM/COLORTERM, so the shell behaves as it would in the
        // terminal that launched us. portable-pty copies the environment by default; this is
        // explicit so the intent is visible.
        cmd.env(
            "TERM",
            std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into()),
        );
        if let Some(directory) = launch.working_directory.as_ref() {
            cmd.cwd(directory);
        } else if let Ok(cwd) = std::env::current_dir() {
            cmd.cwd(cwd);
        }
        // A bash-style prompt string leaks into `sh`, which prints `\w $` literally. Removing
        // PS1 lets the shell fall back to its own default prompt instead; setting it to an
        // empty string would suppress the prompt entirely (dash/sh honour a set-but-empty PS1).
        if matches!(title.as_str(), "sh" | "dash" | "ash") {
            cmd.env_remove("PS1");
            cmd.env_remove("PROMPT_COMMAND");
        }

        let start_info = StartInfo {
            shell_path: shell_path.to_string_lossy().into_owned(),
            shell_title: title.clone(),
            shell_argv: cmd
                .get_argv()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            initial_columns: size.cols,
            initial_rows: size.rows,
            working_directory: cmd.get_cwd().map(|cwd| cwd.to_string_lossy().into_owned()),
        };
        let persisted_options = ShellOptions {
            args: launch.args.clone(),
            title: launch.title.clone(),
            // Record the actual configured launch directory, not the shell's
            // later working directory after user commands.
            working_directory: cmd.get_cwd().map(PathBuf::from),
        };

        let emulator = Arc::new(Mutex::new(Emulator::new(size.rows, size.cols)));
        let terminal_recorder =
            TerminalRecorder::start(recording_directory, start_info, recorder_options);
        let mut recording_guard = StartupRecordingGuard::new(terminal_recorder);
        // The terminal reservation was acquired before starting workers,
        // recorder or child so resource exhaustion cannot leak any of them.
        let writer = pair.master.take_writer().map_err(io_err)?;
        let input =
            InputDelivery::spawn_global(resources.clone(), writer, Arc::clone(&emulator), None)?;
        input.attach_recorder(recording_guard.handle());
        let mut child_guard =
            StartupChildGuard::new(pair.slave.spawn_command(cmd).map_err(io_err)?);
        // The slave must be dropped on this side, or EOF never arrives when the child exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().map_err(io_err)?;
        let (tx, rx) = mpsc::sync_channel(1);
        let (reader_done_tx, reader_done) = mpsc::channel();
        let emulator_for_thread = Arc::clone(&emulator);
        let input_for_thread = input.handle();
        let recorder_for_thread = recording_guard.handle();
        let Some((reader_guard, reader_token)) = resources.claim_worker() else {
            return Err(io::Error::other(
                "terminal resource reservation has no reader slot",
            ));
        };
        #[cfg(test)]
        if take_fail_reader_spawn() {
            drop(reader_guard);
            return Err(io::Error::other("injected reader thread spawn failure"));
        }
        let reader_thread = thread::Builder::new()
            .name(format!(
                "terminal-reader-{}",
                NEXT_READER_ID.fetch_add(1, Ordering::Relaxed)
            ))
            .spawn(move || {
                let _reader_guard = reader_guard;
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            recorder_for_thread.record_output(&buf[..n]);
                            let Ok(mut emulator) = emulator_for_thread.lock() else {
                                break;
                            };
                            emulator.feed(&buf[..n]);
                            let replies = emulator.take_replies();
                            drop(emulator);
                            if !replies.is_empty() {
                                // Queue replies without blocking output processing.
                                // A full reserve drops the reply with feedback rather
                                // than stalling reads behind input delivery.
                                if let Err(InputRejection::QueueFull { .. }) =
                                    input_for_thread.enqueue_protocol_reply(replies)
                                {
                                    input_for_thread.note_feedback(
                                        "Terminal protocol reply dropped · input queue full".into(),
                                    );
                                }
                            }
                            if matches!(tx.try_send(()), Err(TrySendError::Disconnected(()))) {
                                break;
                            }
                        }
                    }
                }
                let _ = reader_done_tx.send(());
            })
            .map_err(|error| io::Error::other(format!("cannot start terminal reader: {error}")))?;

        let child = child_guard.take();
        let terminal_recorder = recording_guard.take();
        Ok(Self {
            recording_root: None,
            seen: Default::default(),
            title,
            emulator,
            input,
            master: Some(pair.master),
            child,
            rx,
            reader_done,
            reader_thread: Some(reader_thread),
            reader_token: Some(reader_token),
            resources,
            terminal_recorder: Some(terminal_recorder),
            recording_feedback_reported: false,
            size: (size.cols, size.rows),
            shell: shell_path,
            options: persisted_options,
            exit: None,
            exit_info: None,
        })
    }

    fn record_exit(&mut self, status: ExitStatus) {
        if self.exit_info.is_none() {
            self.exit = Some(format!("exited: {status}"));
            self.exit_info = Some(terminal_exit_from_status(&status));
        } else if self.exit.is_none() {
            self.exit = Some(format!("exited: {status}"));
        }
    }

    /// Ends the shell. Closing a tab must not leave an orphan holding the pty open.
    /// Returns the exit status when the process end was actually confirmed.
    fn kill(&mut self) -> Option<String> {
        if let Some(status) = self.exit.clone() {
            return Some(status);
        }
        #[cfg(unix)]
        let status = {
            // Escalate explicitly instead of relying on a kill helper that
            // discards its error and then blocks in wait(). Keeping the UI
            // bounded matters more than waiting for a child to exit naturally.
            terminate_unix_child(&mut *self.child)
        };
        #[cfg(not(unix))]
        let status = {
            let _ = self.child.kill();
            self.child.wait().ok()
        };
        if let Some(status) = status {
            self.record_exit(status);
        }
        self.exit.clone()
    }

    /// True if the child has exited.
    pub fn exited(&mut self) -> bool {
        if self.exit_info.is_some() || self.exit.is_some() {
            return true;
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.record_exit(status);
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
        // Alacritty requires at least two columns to hold full-width glyphs;
        // keep the tracked pty dimensions identical to the emulator geometry.
        let cols = cols.max(2);
        let rows = rows.max(1);
        if self.size == (cols, rows) {
            return;
        }
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.resize(cols, rows);
        }
        let resized = self.master.as_ref().is_some_and(|master| {
            master
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .is_ok()
        });
        self.size = (cols, rows);
        if resized {
            if let Some(recorder) = self.terminal_recorder.as_ref() {
                recorder.handle_ref().record_resize(cols, rows);
            }
        }
    }

    fn write(&mut self, origin: InputOrigin, bytes: Vec<u8>) -> Result<(), InputRejection> {
        let result = self.write_bytes(origin, bytes);
        if result.is_ok() {
            self.scroll_to(0);
        }
        result
    }

    fn write_bytes(&mut self, origin: InputOrigin, bytes: Vec<u8>) -> Result<(), InputRejection> {
        if bytes.is_empty() {
            return Ok(());
        }
        let result = self.input.enqueue_bytes(origin, bytes);
        if let Err(rejection) = &result {
            if origin != InputOrigin::Paste {
                self.input
                    .note_feedback(format!("Terminal input rejected · {}", rejection.reason()));
            }
        }
        result
    }

    pub(crate) fn take_input_feedback(&self) -> Option<String> {
        self.input.take_feedback()
    }

    pub(crate) fn close_input(&mut self) -> CloseReport {
        self.input.close()
    }

    #[cfg(test)]
    pub(crate) fn input_status(&self) -> delivery::DeliveryStatus {
        self.input.status()
    }

    #[cfg(test)]
    pub(crate) fn wait_for_input_idle(&self, timeout: Duration) -> bool {
        self.input.wait_until_idle(timeout)
    }

    #[cfg(all(test, unix))]
    pub(crate) fn wait_for_screen_text(&mut self, expected: &str, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            self.pump();
            let text = self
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
            if text.contains(expected) {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(test)]
    pub(crate) fn recording_status(&self) -> Option<recording::RecordingStatus> {
        self.terminal_recorder
            .as_ref()
            .map(TerminalRecorder::status)
    }

    #[cfg(test)]
    pub(crate) fn recording_id(&self) -> Option<&str> {
        self.terminal_recorder
            .as_ref()
            .map(TerminalRecorder::recording_id)
    }

    pub(crate) fn recording_path(&self) -> Option<PathBuf> {
        self.terminal_recorder
            .as_ref()
            .and_then(|recorder| recorder.path().map(std::path::Path::to_path_buf))
    }

    pub(crate) fn set_recording_capture(&self, capture: CaptureOptions) {
        if let Some(recorder) = self.terminal_recorder.as_ref() {
            recorder.handle_ref().set_capture(capture);
        }
    }

    #[cfg(test)]
    pub(crate) fn recording_capture(&self) -> Option<CaptureOptions> {
        self.terminal_recorder
            .as_ref()
            .map(|recorder| recorder.handle_ref().capture())
    }

    pub(crate) fn take_recording_feedback(&mut self) -> Option<String> {
        if self.recording_feedback_reported {
            return None;
        }
        let recorder = self.terminal_recorder.as_ref()?;
        let status = recorder.status();
        let label = match status.state {
            recording::RecordingState::Failed => "failed",
            recording::RecordingState::Incomplete => "incomplete",
            recording::RecordingState::Active | recording::RecordingState::Complete => return None,
        };
        self.recording_feedback_reported = true;
        Some(format!(
            "Terminal recording {label}: {}",
            status.reason.unwrap_or_else(|| "unknown error".into())
        ))
    }

    pub(crate) fn scroll_history(&mut self, rows: isize) {
        if let Ok(mut emulator) = self.emulator.lock() {
            emulator.scroll(rows);
        }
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

    #[cfg(test)]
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

    /// Plain-text capture of the live active screen under one emulator lock.
    /// Trailing blank spaces are trimmed while physical rows are retained;
    /// viewport scrollback, selection and dimensions are untouched. Unavailable
    /// emulator state and oversized captures are returned as errors.
    pub fn capture_text(&self) -> Result<ScreenText, TextCaptureError> {
        self.emulator
            .lock()
            .map_err(|_| TextCaptureError::EmulatorUnavailable)?
            .capture_text()
    }
}

impl Drop for PtyTab {
    fn drop(&mut self) {
        #[cfg(test)]
        let drop_started = std::time::Instant::now();
        // Stop accepting input, cancel queued operations and detach a writer
        // parked in a portable blocking write before touching process state.
        let close_report = self.input.close();
        #[cfg(test)]
        let input_closed = drop_started.elapsed();
        let confirmed_status = self.kill();
        #[cfg(test)]
        let child_reaped = drop_started.elapsed();
        // Close the master before joining the reader so it observes EOF after the
        // child is gone; the recorder then finalizes with every read output queued.
        self.master.take();
        #[cfg(test)]
        let mut reader_wait = Duration::ZERO;
        if let Some(thread) = self.reader_thread.take() {
            // A reader whose descendant keeps the slave open must not freeze
            // the UI either; late output is ignored once the recorder closes.
            #[cfg(test)]
            let reader_started = std::time::Instant::now();
            if self
                .reader_done
                .recv_timeout(Duration::from_millis(500))
                .is_ok()
            {
                let _ = thread.join();
            } else if let Some(token) = self.reader_token.take() {
                // The reservation remains occupied by the detached reader's
                // worker guard until it finally exits and drops the emulator,
                // recorder handle and delivery shared state.
                self.resources.mark_abandoned(token, 0);
            }
            #[cfg(test)]
            {
                reader_wait = reader_started.elapsed();
            }
        }
        #[cfg(test)]
        let recorder_started = std::time::Instant::now();
        if let Some(recorder) = self.terminal_recorder.take() {
            let _ = recorder.finalize_with_input_outcome(
                confirmed_status,
                close_report.unknown_in_flight_origin.is_some(),
            );
        }
        #[cfg(test)]
        {
            let total = drop_started.elapsed();
            if total >= Duration::from_secs(1) {
                let recorder_finalize = recorder_started.elapsed();
                eprintln!(
                    "PtyTab drop phases: input_close={input_closed:?} kill_wait={:?} reader_wait={reader_wait:?} recorder_finalize={recorder_finalize:?} total={total:?}",
                    child_reaped.saturating_sub(input_closed)
                );
            }
        }
    }
}

struct StartupRecordingGuard {
    recorder: Option<TerminalRecorder>,
    path: Option<PathBuf>,
}

impl StartupRecordingGuard {
    fn new(recorder: TerminalRecorder) -> Self {
        let path = recorder.path().map(Path::to_path_buf);
        Self {
            recorder: Some(recorder),
            path,
        }
    }

    fn handle(&self) -> recording::TerminalRecorderHandle {
        self.recorder
            .as_ref()
            .expect("recording guard owns recorder")
            .handle()
    }

    fn take(&mut self) -> TerminalRecorder {
        self.recorder.take().expect("recording guard owns recorder")
    }
}

impl Drop for StartupRecordingGuard {
    fn drop(&mut self) {
        if let Some(recorder) = self.recorder.take() {
            drop(recorder);
            if let Some(path) = &self.path {
                let _ = std::fs::remove_file(path);
                let _ = std::fs::remove_file(recording::recording_lock_path(path));
            }
        }
    }
}

struct StartupChildGuard {
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl StartupChildGuard {
    fn new(child: Box<dyn Child + Send + Sync>) -> Self {
        Self { child: Some(child) }
    }

    fn take(&mut self) -> Box<dyn Child + Send + Sync> {
        self.child.take().expect("child guard owns child")
    }
}

impl Drop for StartupChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn io_err(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

#[cfg(test)]
mod recording_transport_tests {
    use super::*;
    use crate::pty::recording::RecordingState;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::Value;
    use std::time::{Duration, Instant};

    fn temp_dir(label: &str) -> crate::temp::TestDir {
        crate::temp::TestDir::new(label)
    }

    fn start_info() -> StartInfo {
        StartInfo {
            shell_path: "/bin/sh".into(),
            shell_title: "sh".into(),
            shell_argv: vec!["sh".into()],
            initial_columns: 80,
            initial_rows: 24,
            working_directory: None,
        }
    }

    fn read_records(path: &std::path::Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn decode_bytes(record: &Value) -> Vec<u8> {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let text = record["bytes"].as_str().unwrap();
        let bytes = text.as_bytes();
        let mut output = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            let value = |byte: u8| {
                TABLE
                    .iter()
                    .position(|&candidate| candidate == byte)
                    .unwrap() as u32
            };
            let a = value(bytes[i]);
            let b = value(bytes[i + 1]);
            let c = if bytes[i + 2] == b'=' {
                0
            } else {
                value(bytes[i + 2])
            };
            let d = if bytes[i + 3] == b'=' {
                0
            } else {
                value(bytes[i + 3])
            };
            output.push(((a << 2) | (b >> 4)) as u8);
            if bytes[i + 2] != b'=' {
                output.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
            }
            if bytes[i + 3] != b'=' {
                output.push((((c & 0x03) << 6) | d) as u8);
            }
            i += 4;
        }
        output
    }

    struct RecordingWriter {
        data: Vec<u8>,
    }

    impl Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.data.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct PartialThenFail {
        data: Vec<u8>,
        calls: usize,
    }

    impl Write for PartialThenFail {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.calls += 1;
            if self.calls == 1 {
                let count = buf.len().min(3);
                self.data.extend_from_slice(&buf[..count]);
                Ok(count)
            } else {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "partial failure"))
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct FlushFail {
        data: Vec<u8>,
    }

    impl Write for FlushFail {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.data.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("flush failed"))
        }
    }

    struct ZeroWriter;

    impl Write for ZeroWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Ok(0)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn screen_text(tab: &PtyTab) -> String {
        tab.screen_snapshot()
            .lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn write_boundary_records_only_successful_bytes_and_handles_partial_failures() {
        let dir = temp_dir("write-boundary");
        let recorder = TerminalRecorder::start(
            Some(dir.to_path_buf()),
            start_info(),
            RecorderOptions::default(),
        );
        let handle = recorder.handle();
        let path = recorder.path().unwrap().to_path_buf();

        let mut partial = PartialThenFail {
            data: Vec::new(),
            calls: 0,
        };
        let error = write_to_pty(&mut partial, b"abcdef", InputOrigin::Key, &handle).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(partial.data, b"abc");

        let mut zero = ZeroWriter;
        assert_eq!(
            write_to_pty(&mut zero, b"ignored", InputOrigin::Mouse, &handle)
                .unwrap_err()
                .kind(),
            io::ErrorKind::WriteZero
        );

        let mut reply = RecordingWriter { data: Vec::new() };
        write_to_pty(
            &mut reply,
            b"\x1b[1;1R",
            InputOrigin::ProtocolReply,
            &handle,
        )
        .unwrap();
        assert_eq!(reply.data, b"\x1b[1;1R");

        let mut flush_fail = FlushFail { data: Vec::new() };
        assert!(
            write_to_pty(&mut flush_fail, b"flush-bytes", InputOrigin::Paste, &handle,).is_err()
        );
        assert_eq!(flush_fail.data, b"flush-bytes");

        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Complete);
        let records = read_records(&path);
        let inputs: Vec<(String, Vec<u8>)> = records
            .iter()
            .filter(|record| record["kind"] == "input")
            .map(|record| {
                (
                    record["origin"].as_str().unwrap().to_owned(),
                    decode_bytes(record),
                )
            })
            .collect();
        assert_eq!(inputs.len(), 3, "{records:#?}");
        assert_eq!(inputs[0].0, "key");
        assert_eq!(inputs[0].1, b"abc");
        assert_eq!(inputs[1].0, "protocol_reply");
        assert_eq!(inputs[1].1, b"\x1b[1;1R");
        assert_eq!(inputs[2].0, "paste");
        assert_eq!(inputs[2].1, b"flush-bytes");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn recorder_open_failure_does_not_block_pty_writes() {
        let root = temp_dir("open-failure-write");
        let blocker = root.join("blocker");
        std::fs::write(&blocker, b"not a directory").unwrap();
        let recorder = TerminalRecorder::start(
            Some(blocker.join("recordings")),
            start_info(),
            RecorderOptions::default(),
        );
        let handle = recorder.handle();
        let mut writer = RecordingWriter { data: Vec::new() };
        write_to_pty(&mut writer, b"still-delivered", InputOrigin::Key, &handle).unwrap();
        assert_eq!(writer.data, b"still-delivered");
        let status = recorder.finalize(None);
        assert_eq!(status.state, RecordingState::Failed);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bounded_real_pty_recording_round_trips_output_input_resize_and_end() {
        let dir = temp_dir("real-pty");
        let (shell_name, mut command) = if cfg!(windows) {
            let mut cmd = CommandBuilder::new("cmd.exe");
            cmd.args([
                "/d",
                "/c",
                "echo RECORDING_REAL_PTY_OK & ping -n 2 127.0.0.1 >nul",
            ]);
            (std::path::PathBuf::from("cmd.exe"), cmd)
        } else {
            let mut cmd = CommandBuilder::new("/bin/sh");
            cmd.args(["-c", "printf 'RECORDING_REAL_PTY_OK\\n'; sleep 1"]);
            (std::path::PathBuf::from("sh"), cmd)
        };
        command.cwd(std::env::current_dir().unwrap());
        let mut tab = PtyTab::spawn_command_with_recording(
            80,
            24,
            &shell_name,
            command,
            Some(dir.to_path_buf()),
            RecorderOptions::default(),
        )
        .unwrap();
        let id = tab.recording_id().unwrap().to_owned();
        let path = tab.recording_path().unwrap();
        assert_eq!(
            tab.recording_status().unwrap().state,
            RecordingState::Active
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut saw_output = false;
        while Instant::now() < deadline {
            tab.pump();
            let text = screen_text(&tab);
            if text.contains("RECORDING_REAL_PTY_OK") {
                saw_output = true;
                break;
            }
            if tab.exited() && !text.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            saw_output,
            "shell did not print its marker: {}",
            screen_text(&tab)
        );

        tab.paste("recorded-input").unwrap();
        tab.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        tab.resize(100, 30);
        tab.resize(100, 30);
        assert!(
            tab.wait_for_input_idle(Duration::from_secs(5)),
            "recorded PTY inputs did not drain before terminal exit"
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !tab.exited() {
            tab.pump();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(tab.exited(), "PTY command did not exit");
        drop(tab);

        let records = read_records(&path);
        for (index, record) in records.iter().enumerate() {
            assert_eq!(record["version"], recording::FORMAT_VERSION);
            assert_eq!(record["seq"], (index + 1) as u64);
        }
        let start = &records[0];
        assert_eq!(start["kind"], "terminal_start");
        assert_eq!(start["recording_id"], id);
        assert_eq!(start["initial_columns"], 80);
        assert_eq!(start["initial_rows"], 24);
        assert_eq!(
            start["working_directory"],
            std::env::current_dir().unwrap().to_string_lossy().as_ref()
        );
        let mut output = Vec::new();
        let mut inputs = Vec::new();
        let mut resizes = Vec::new();
        let mut gaps = 0;
        let mut terminal_end = None;
        for record in &records {
            match record["kind"].as_str().unwrap() {
                "output" => output.extend(decode_bytes(record)),
                "input" => inputs.push((
                    record["origin"].as_str().unwrap().to_owned(),
                    decode_bytes(record),
                )),
                "resize" => resizes.push((
                    record["columns"].as_u64().unwrap(),
                    record["rows"].as_u64().unwrap(),
                )),
                "recording_gap" => gaps += 1,
                "terminal_end" => terminal_end = Some(record.clone()),
                _ => {}
            }
        }
        assert!(
            String::from_utf8_lossy(&output).contains("RECORDING_REAL_PTY_OK"),
            "{records:#?}"
        );
        assert_eq!(gaps, 0);
        let paste: Vec<&[u8]> = inputs
            .iter()
            .filter(|(origin, _)| origin == "paste")
            .map(|(_, bytes)| bytes.as_slice())
            .collect();
        let key: Vec<&[u8]> = inputs
            .iter()
            .filter(|(origin, _)| origin == "key")
            .map(|(_, bytes)| bytes.as_slice())
            .collect();
        assert_eq!(paste, [b"recorded-input".as_slice()]);
        assert_eq!(key, [b"x".as_slice()]);
        assert!(inputs
            .iter()
            .all(|(origin, _)| matches!(origin.as_str(), "paste" | "key" | "protocol_reply")));
        assert_eq!(resizes, [(100, 30)]);
        assert!(terminal_end.is_some());
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], true);
        assert_eq!(end["terminal_end_confirmed"], true);
        assert_eq!(end["event_count"], (records.len() - 1) as u64);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn terminal_session_continues_when_recording_file_cannot_be_created() {
        let root = temp_dir("terminal-open-failure");
        let blocker = root.join("blocker");
        std::fs::write(&blocker, b"not a directory").unwrap();
        let (shell_name, command) = if cfg!(windows) {
            let mut cmd = CommandBuilder::new("cmd.exe");
            cmd.args(["/d", "/c", "echo RECORDING_FAILURE_TERMINAL_OK"]);
            (std::path::PathBuf::from("cmd.exe"), cmd)
        } else {
            let mut cmd = CommandBuilder::new("/bin/sh");
            cmd.args(["-c", "printf 'RECORDING_FAILURE_TERMINAL_OK\\n'"]);
            (std::path::PathBuf::from("sh"), cmd)
        };
        let mut tab = PtyTab::spawn_command_with_recording(
            80,
            24,
            &shell_name,
            command,
            Some(blocker.join("recordings")),
            RecorderOptions::default(),
        );
        let mut saw_output = false;
        if let Ok(tab) = &mut tab {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                tab.pump();
                if screen_text(tab).contains("RECORDING_FAILURE_TERMINAL_OK") {
                    saw_output = true;
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let status = tab.recording_status().unwrap();
            assert_eq!(status.state, RecordingState::Failed, "{status:?}");
            assert!(status.reason.is_some());
        }
        assert!(
            tab.is_ok(),
            "terminal spawn failed when only recording failed"
        );
        assert!(saw_output, "terminal output stopped after recorder failure");
        drop(tab);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod environment_tests {
    use super::*;
    use std::sync::{Barrier, Mutex};

    fn temp_base(label: &str) -> crate::temp::TestDir {
        crate::temp::TestDir::new(label)
    }

    fn unconfigured_command() -> CommandBuilder {
        let mut command = CommandBuilder::new("shell");
        command.env_remove("GEV_AI_LOG_DIR");
        command.env_remove("GEV_CONFIG_DIR");
        command
    }

    #[test]
    fn home_resolution_matches_gev_priority() {
        let os = |value: &str| Some(OsString::from(value));
        assert_eq!(
            resolve_home(|key| match key {
                "HOME" => os("/home"),
                "USERPROFILE" => os("/profile"),
                "HOMEDRIVE" => os("C:"),
                "HOMEPATH" => os("\\Users\\gev"),
                _ => None,
            }),
            Some(PathBuf::from("/home"))
        );
        assert_eq!(
            resolve_home(|key| match key {
                "HOME" => os(""),
                "USERPROFILE" => os("/profile"),
                "HOMEDRIVE" => os("C:"),
                "HOMEPATH" => os("\\Users\\gev"),
                _ => None,
            }),
            Some(PathBuf::from("/profile"))
        );
        let drive_home = resolve_home(|key| match key {
            "HOME" => None,
            "USERPROFILE" => os(""),
            "HOMEDRIVE" => os("C:"),
            "HOMEPATH" => os("\\Users\\gev"),
            _ => None,
        });
        assert_eq!(drive_home, {
            let mut expected = PathBuf::from("C:");
            expected.push("\\Users\\gev");
            Some(expected)
        });
        assert_eq!(resolve_home(|_| None), None);
    }

    #[test]
    fn managed_root_resolution_is_persistent_and_absolute() {
        let base = temp_base("root");
        let home = base.join("home");
        let mut command = unconfigured_command();
        let root = pane_environment_with_home(&mut command, Some(&home))
            .unwrap()
            .unwrap();
        let expected = std::path::absolute(&home)
            .unwrap()
            .join(".gev")
            .join("sessions")
            .join("managed");
        assert_eq!(root.parent(), Some(expected.as_path()));
        assert!(root.is_absolute());
        assert!(root.is_dir());
        assert!(root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("gevh-")));
        assert_eq!(command.get_env("GEVH_PANE_ID"), root.file_name());
        assert_eq!(command.get_env("GEV_AI_LOG_DIR"), Some(root.as_os_str()));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn concurrent_managed_allocations_are_isolated() {
        let base = temp_base("concurrent");
        let managed = base.join("managed");
        let barrier = Barrier::new(8);
        let roots = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    barrier.wait();
                    let root = allocate_managed_launch_root(&managed).unwrap();
                    assert!(root.is_absolute());
                    assert_eq!(root.parent(), Some(managed.as_path()));
                    assert!(root.is_dir());
                    roots.lock().unwrap().push(root);
                });
            }
        });
        let mut roots = roots.into_inner().unwrap();
        roots.sort();
        roots.dedup();
        assert_eq!(roots.len(), 8);
        assert!(roots
            .iter()
            .all(|root| root.parent() == Some(managed.as_path())));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn explicit_overrides_are_preserved_without_managed_allocation() {
        let base = temp_base("overrides");
        let home = base.join("home");

        let explicit = base.join("explicit-logs");
        std::fs::create_dir_all(&explicit).unwrap();
        let mut command = CommandBuilder::new("shell");
        command.env("GEV_AI_LOG_DIR", &explicit);
        assert!(pane_environment_with_home(&mut command, Some(&home))
            .unwrap()
            .is_none());
        assert_eq!(
            command.get_env("GEV_AI_LOG_DIR"),
            Some(explicit.as_os_str())
        );
        assert!(command.get_env("GEVH_PANE_ID").is_some());
        assert!(!home.join(".gev").exists());

        // An empty GEV_AI_LOG_DIR is unset and receives a managed root.
        let mut empty = unconfigured_command();
        empty.env("GEV_AI_LOG_DIR", "");
        let root = pane_environment_with_home(&mut empty, Some(&home))
            .unwrap()
            .unwrap();
        assert_eq!(empty.get_env("GEV_AI_LOG_DIR"), Some(root.as_os_str()));

        // A configured ai.toml destination is preserved through GEV_CONFIG_DIR.
        let config = base.join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("ai.toml"), "log_dir = 'custom'").unwrap();
        let mut configured = unconfigured_command();
        configured.env("GEV_CONFIG_DIR", &config);
        assert!(pane_environment_with_home(&mut configured, Some(&home))
            .unwrap()
            .is_none());
        assert!(configured.get_env("GEV_AI_LOG_DIR").is_none());

        // Config under the resolved home follows HOME, not GEV_CONFIG_DIR.
        let second_home = base.join("second-home");
        let default_config = second_home.join(".config/gev");
        std::fs::create_dir_all(&default_config).unwrap();
        std::fs::write(default_config.join("ai.toml"), "log_dir = 'custom'").unwrap();
        let mut home_configured = unconfigured_command();
        assert!(
            pane_environment_with_home(&mut home_configured, Some(&second_home))
                .unwrap()
                .is_none()
        );
        assert!(home_configured.get_env("GEV_AI_LOG_DIR").is_none());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn allocation_failure_is_reported_without_managed_or_temp_fallback() {
        let base = temp_base("failure");
        let home_file = base.join("home-file");
        std::fs::write(&home_file, b"not a directory").unwrap();
        let mut command = unconfigured_command();
        let error = pane_environment_with_home(&mut command, Some(&home_file)).unwrap_err();
        assert!(!error.to_string().is_empty());
        assert!(command.get_env("GEV_AI_LOG_DIR").is_none());

        let mut missing_home = unconfigured_command();
        assert!(pane_environment_with_home(&mut missing_home, None).is_err());
        assert!(missing_home.get_env("GEV_AI_LOG_DIR").is_none());
        let _ = std::fs::remove_dir_all(base);
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use portable_pty::CommandBuilder;

    #[test]
    fn capture_text_reports_unavailable_emulator_state_after_lock_poison() {
        let (shell, command) = if cfg!(windows) {
            let mut command = CommandBuilder::new("cmd.exe");
            command.args(["/d", "/c", "exit 0"]);
            (PathBuf::from("cmd.exe"), command)
        } else {
            let mut command = CommandBuilder::new("/bin/sh");
            command.args(["-c", "exit 0"]);
            (PathBuf::from("/bin/sh"), command)
        };
        let tab = PtyTab::spawn_command_with_recording(
            80,
            24,
            &shell,
            command,
            None,
            RecorderOptions::default(),
        )
        .unwrap();
        let emulator = Arc::clone(&tab.emulator);
        let joined = thread::spawn(move || {
            let _guard = emulator.lock().expect("capture test lock");
            panic!("poison emulator for unavailable-state test");
        })
        .join();
        assert!(joined.is_err());
        assert_eq!(
            tab.capture_text(),
            Err(TextCaptureError::EmulatorUnavailable)
        );
    }
}

#[cfg(test)]
mod exit_status_tests {
    use super::*;
    use std::path::Path;
    use std::time::Instant;

    fn spawn_exit_tab(code: u32) -> PtyTab {
        if cfg!(windows) {
            let shell = Path::new("cmd.exe");
            let mut command = CommandBuilder::new(shell);
            command.args(["/d", "/c", &format!("exit {code}")]);
            PtyTab::spawn_command_with_recording(
                80,
                24,
                shell,
                command,
                None,
                RecorderOptions::default(),
            )
            .unwrap()
        } else {
            let shell = Path::new("/bin/sh");
            let mut command = CommandBuilder::new(shell);
            command.args(["-c", &format!("exit {code}")]);
            PtyTab::spawn_command_with_recording(
                80,
                24,
                shell,
                command,
                None,
                RecorderOptions::default(),
            )
            .unwrap()
        }
    }

    fn spawn_sleep_tab() -> PtyTab {
        if cfg!(windows) {
            let shell = Path::new("cmd.exe");
            let mut command = CommandBuilder::new(shell);
            command.args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"]);
            PtyTab::spawn_command_with_recording(
                80,
                24,
                shell,
                command,
                None,
                RecorderOptions::default(),
            )
            .unwrap()
        } else {
            let shell = Path::new("/bin/sh");
            let mut command = CommandBuilder::new(shell);
            command.args(["-c", "sleep 30"]);
            PtyTab::spawn_command_with_recording(
                80,
                24,
                shell,
                command,
                None,
                RecorderOptions::default(),
            )
            .unwrap()
        }
    }

    fn wait_exited(tab: &mut PtyTab) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !tab.exited() {
            assert!(Instant::now() < deadline, "terminal did not exit");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_rfc3339(timestamp: &str) {
        assert!(
            time::OffsetDateTime::parse(timestamp, &time::format_description::well_known::Rfc3339)
                .is_ok(),
            "invalid RFC3339 exit timestamp {timestamp:?}"
        );
    }

    #[test]
    fn natural_exit_retains_structured_code_and_timestamp_for_zero_and_nonzero() {
        for code in [0, 7] {
            let mut tab = spawn_exit_tab(code);
            wait_exited(&mut tab);
            let first = tab
                .exit_info
                .clone()
                .unwrap_or_else(|| panic!("exit {code} missing structured status"));
            assert_eq!(first.code, code);
            assert!(first.signal.is_none());
            assert_eq!(first.effective_code(), code);
            assert!(!first.is_signaled());
            assert_rfc3339(&first.exited_at);
            assert!(
                tab.exit
                    .as_deref()
                    .is_some_and(|text| text.starts_with("exited:")),
                "legacy display string must remain available: {:?}",
                tab.exit
            );
            assert!(tab.exited());
            assert_eq!(
                tab.exit_info.as_ref(),
                Some(&first),
                "first observation must be retained across later polls"
            );
        }
    }

    #[test]
    fn kill_path_records_how_the_terminal_died() {
        let mut tab = spawn_sleep_tab();
        let started = Instant::now();
        let legacy = tab.kill().expect("kill must confirm process end");
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "kill waited too long: {:?}",
            started.elapsed()
        );
        assert!(legacy.starts_with("exited:"), "{legacy:?}");
        let exit = tab
            .exit_info
            .clone()
            .expect("kill path must record structured status");
        assert_rfc3339(&exit.exited_at);
        assert!(tab.exited());
        #[cfg(unix)]
        {
            let signal = exit
                .signal
                .as_ref()
                .expect("Unix signal death must retain signal");
            assert!(signal.name.starts_with("SIG"), "{signal:?}");
            let number = signal.number.expect("known Unix kill signal number");
            assert_eq!(exit.effective_code(), 128 + number);
            assert!(exit.is_signaled());
        }
        #[cfg(not(unix))]
        {
            assert!(exit.signal.is_none());
            assert!(!exit.is_signaled());
        }
    }

    #[test]
    fn unix_signal_parser_handles_linux_and_macos_descriptions() {
        let cases = [
            ("Hangup", "SIGHUP", 1),
            ("Interrupt", "SIGINT", 2),
            ("Quit", "SIGQUIT", 3),
            ("Killed", "SIGKILL", 9),
            ("Segmentation fault", "SIGSEGV", 11),
            ("Broken pipe", "SIGPIPE", 13),
            ("Alarm clock", "SIGALRM", 14),
            ("Terminated", "SIGTERM", 15),
            ("Hangup: 1", "SIGHUP", 1),
            ("Interrupt: 2", "SIGINT", 2),
            ("Quit: 3", "SIGQUIT", 3),
            ("Killed: 9", "SIGKILL", 9),
            ("Segmentation fault: 11", "SIGSEGV", 11),
            ("Broken pipe: 13", "SIGPIPE", 13),
            ("Alarm clock: 14", "SIGALRM", 14),
            ("Terminated: 15", "SIGTERM", 15),
            ("Hangup: 15", "SIGTERM", 15),
            ("Unknown description: 9", "SIGKILL", 9),
            ("Unknown description: 99", "SIG99", 99),
        ];
        for (raw, expected_name, expected_number) in cases {
            let signal = parse_unix_signal(raw);
            assert_eq!(
                signal,
                TerminalSignal {
                    name: expected_name.to_owned(),
                    number: Some(expected_number),
                },
                "raw description {raw:?}"
            );
        }
    }
}
