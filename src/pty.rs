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

pub(crate) use emulator::Cell as ScreenCell;
use emulator::Emulator;
pub(crate) use emulator::{deserialize_frame_color, deserialize_frame_modifiers};
pub(crate) use emulator::{serialize_frame_color, serialize_frame_modifiers};
pub use emulator::{ScreenSnapshot, ScreenText, TextCaptureError};

use std::ffi::{OsStr, OsString};
use std::io::Read;
#[cfg(test)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, Mutex, TryLockError, Weak};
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
mod unix_wait {
    use std::io;
    use std::mem::MaybeUninit;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum WaitOutcome {
        StillRunning,
        Exited,
        Signaled(Option<u32>),
    }

    pub(super) fn peek(pid: u32) -> io::Result<WaitOutcome> {
        loop {
            // Zero on every peek: Darwin leaves the struct untouched when no
            // event is available, and si_pid == 0 means "still running".
            let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if result == -1 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            let info = unsafe { info.assume_init() };
            let (si_pid, si_code, si_status) =
                unsafe { (info.si_pid(), info.si_code, info.si_status()) };
            #[cfg(test)]
            super::unix_wait_hooks::after_waitid();
            if si_pid == 0 {
                return Ok(WaitOutcome::StillRunning);
            }
            return match si_code {
                libc::CLD_EXITED => Ok(WaitOutcome::Exited),
                libc::CLD_KILLED | libc::CLD_DUMPED => {
                    let number = u32::try_from(si_status).ok().filter(|&number| number > 0);
                    Ok(WaitOutcome::Signaled(number))
                }
                // Only exited/killed/dumped count as exit. macOS waitid can
                // report CLD_STOPPED despite WEXITED; stopped/continued/trapped
                // remain running.
                _ => Ok(WaitOutcome::StillRunning),
            };
        }
    }
}

#[cfg(all(test, unix))]
mod unix_wait_hooks {
    use std::cell::RefCell;

    thread_local! {
        static AFTER_WAITID: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    }

    pub(super) fn set_after_waitid(hook: Option<Box<dyn FnMut()>>) {
        AFTER_WAITID.with(|slot| *slot.borrow_mut() = hook);
    }

    pub(super) fn after_waitid() {
        let hook = AFTER_WAITID.with(|slot| slot.borrow_mut().take());
        if let Some(mut hook) = hook {
            hook();
        }
    }
}

#[cfg(unix)]
fn try_reap_unix_child(child: &mut (dyn Child + Send + Sync)) -> io::Result<Option<ObservedExit>> {
    let Some(pid) = child.process_id() else {
        return Ok(None);
    };
    let signal = match unix_wait::peek(pid)? {
        unix_wait::WaitOutcome::StillRunning => return Ok(None),
        unix_wait::WaitOutcome::Exited => ExitSignalObservation::Exited,
        unix_wait::WaitOutcome::Signaled(number) => ExitSignalObservation::Signaled(number),
    };
    // The child is a zombie observed by waitid(WNOWAIT); no other waiter can
    // reap it, so this try_wait cannot race with a fresh exit.
    match child.try_wait()? {
        Some(status) => Ok(Some(ObservedExit { status, signal })),
        None => Ok(None),
    }
}

#[cfg(unix)]
fn terminate_unix_child_impl(
    child: &mut (dyn Child + Send + Sync),
    kill_wait: Option<Duration>,
) -> Option<ObservedExit> {
    let Some(pid) = child.process_id() else {
        return None;
    };
    let started = std::time::Instant::now();
    let _sighup_result = unix_signals::send(pid, unix_signals::SIGHUP);
    let grace_deadline = started + Duration::from_millis(200);
    loop {
        match try_reap_unix_child(child) {
            Ok(Some(exit)) => {
                #[cfg(test)]
                {
                    let elapsed = started.elapsed();
                    if elapsed >= Duration::from_millis(200) {
                        eprintln!(
                            "PtyTab unix kill: pid={pid} phase=sighup sighup={_sighup_result:?} elapsed={elapsed:?} status={}",
                            exit.status
                        );
                    }
                }
                return Some(exit);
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
    let kill_deadline = kill_wait.map(|wait| std::time::Instant::now() + wait);
    loop {
        match try_reap_unix_child(child) {
            Ok(Some(exit)) => {
                #[cfg(test)]
                {
                    let elapsed = started.elapsed();
                    if elapsed >= Duration::from_millis(200) {
                        eprintln!(
                            "PtyTab unix kill: pid={pid} phase=sigkill sighup={_sighup_result:?} sigkill={_kill_result:?} elapsed={elapsed:?} status={}",
                            exit.status
                        );
                    }
                }
                return Some(exit);
            }
            Ok(None)
                if kill_deadline.map_or(true, |deadline| std::time::Instant::now() < deadline) =>
            {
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

#[cfg(unix)]
fn terminate_unix_child(child: &mut (dyn Child + Send + Sync)) -> Option<ObservedExit> {
    terminate_unix_child_impl(child, Some(Duration::from_millis(500)))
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

pub(crate) fn now_utc_rfc3339() -> String {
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

#[cfg(unix)]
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
        16 => Some("SIGSTKFLT"),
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

#[cfg(unix)]
fn terminal_signal_for_number(number: u32) -> TerminalSignal {
    let name = signal_name_for_number(number)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("SIG{number}"));
    TerminalSignal {
        name,
        number: Some(number),
    }
}

#[cfg(unix)]
fn terminal_signal_for_optional_number(number: Option<u32>) -> TerminalSignal {
    match number {
        Some(number) => terminal_signal_for_number(number),
        None => TerminalSignal {
            name: "unknown".to_owned(),
            number: None,
        },
    }
}

#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq)]
enum ExitSignalObservation {
    Exited,
    Signaled(Option<u32>),
}

struct ObservedExit {
    status: ExitStatus,
    #[cfg(unix)]
    signal: ExitSignalObservation,
}

impl ObservedExit {
    #[cfg(not(unix))]
    fn from_status(status: ExitStatus) -> Self {
        Self { status }
    }

    fn legacy_text(&self) -> String {
        format!("exited: {}", self.status)
    }

    fn structured_exit(&self) -> TerminalExit {
        #[cfg(unix)]
        let signal = match &self.signal {
            ExitSignalObservation::Exited => None,
            ExitSignalObservation::Signaled(number) => {
                Some(terminal_signal_for_optional_number(*number))
            }
        };
        #[cfg(not(unix))]
        let signal = {
            let _ = self.status.signal();
            None
        };
        TerminalExit {
            code: self.status.exit_code(),
            signal,
            exited_at: now_utc_rfc3339(),
        }
    }
}

/// A frame producer can read the emulator after the workspace removes the
/// tab. This handle owns no child, reader, PTY master or input resources.
#[derive(Clone)]
pub(crate) struct TerminalFrameSource(Arc<Mutex<Emulator>>);

pub(crate) enum FrameSnapshotError {
    Busy,
    Unavailable,
    TooLarge,
}

impl TerminalFrameSource {
    #[cfg(test)]
    pub(crate) fn for_test(cols: u16, rows: u16) -> (Self, impl Fn(&[u8])) {
        let emulator = Arc::new(Mutex::new(Emulator::new(rows, cols)));
        (Self(Arc::clone(&emulator)), move |bytes| {
            emulator.lock().unwrap().feed(bytes)
        })
    }

    pub(crate) fn snapshot(
        &self,
        previous_revision: Option<u64>,
        max_cells: usize,
        max_text_bytes: usize,
    ) -> Result<Option<(u64, ScreenSnapshot)>, FrameSnapshotError> {
        let emulator = match self.0.try_lock() {
            Ok(emulator) => emulator,
            Err(TryLockError::WouldBlock) => return Err(FrameSnapshotError::Busy),
            Err(TryLockError::Poisoned(_)) => return Err(FrameSnapshotError::Unavailable),
        };
        let revision = emulator.revision();
        if previous_revision == Some(revision) {
            return Ok(None);
        }
        let snapshot = emulator
            .live_snapshot(max_cells, max_text_bytes)
            .ok_or(FrameSnapshotError::TooLarge)?;
        Ok(Some((revision, snapshot)))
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
    local_view_size: Option<(u16, u16)>,
    attach_sizing: Weak<()>,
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
    /// Optional app-owned observer used to retain the termination result when
    /// a running terminal is killed during workspace removal.
    exit_sink: Option<Arc<Mutex<Option<TerminalExit>>>>,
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
    pub(crate) fn master_dimensions(&self) -> (u16, u16) {
        let size = self.master.as_ref().unwrap().get_size().unwrap();
        (size.cols, size.rows)
    }

    #[cfg(test)]
    pub(crate) fn resource_reservation_id(&self) -> u64 {
        self.resources.reservation_id()
    }

    pub(crate) fn reader_finished(&self) -> bool {
        self.reader_thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
    }

    pub(crate) fn frame_source(&self) -> TerminalFrameSource {
        TerminalFrameSource(Arc::clone(&self.emulator))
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
                            match tx.try_send(()) {
                                Ok(()) => crate::activity::notify(),
                                Err(TrySendError::Disconnected(())) => break,
                                Err(TrySendError::Full(())) => {}
                            }
                        }
                    }
                }
                crate::activity::notify();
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
            local_view_size: None,
            attach_sizing: Weak::new(),
            shell: shell_path,
            options: persisted_options,
            exit: None,
            exit_info: None,
            exit_sink: None,
        })
    }

    fn record_exit(&mut self, exit: ObservedExit) {
        if self.exit_info.is_none() {
            self.exit = Some(exit.legacy_text());
            self.exit_info = Some(exit.structured_exit());
        } else if self.exit.is_none() {
            self.exit = Some(exit.legacy_text());
        }
        self.publish_exit_to_sink();
    }

    fn publish_exit_to_sink(&self) {
        if let (Some(sink), Some(exit)) = (&self.exit_sink, &self.exit_info) {
            if let Ok(mut sink) = sink.lock() {
                if sink.is_none() {
                    *sink = Some(exit.clone());
                }
            }
        }
    }

    /// Observe the terminal's existing or eventual termination result in the
    /// supplied sink without changing the existing drop/kill lifecycle.
    pub(crate) fn observe_exit_into(&mut self, sink: Arc<Mutex<Option<TerminalExit>>>) {
        self.exit_sink = Some(sink);
        self.publish_exit_to_sink();
    }

    /// Ends the shell. Closing a tab must not leave an orphan holding the pty open.
    /// Returns the exit status when the process end was actually confirmed.
    fn kill(&mut self) -> Option<String> {
        if let Some(status) = self.exit.clone() {
            return Some(status);
        }
        #[cfg(unix)]
        let exit = {
            // Escalate explicitly instead of relying on a kill helper that
            // discards its error and then blocks in wait(). Keeping the UI
            // bounded matters more than waiting for a child to exit naturally.
            terminate_unix_child(&mut *self.child)
        };
        #[cfg(not(unix))]
        let exit = {
            let _ = self.child.kill();
            self.child.wait().ok().map(ObservedExit::from_status)
        };
        if let Some(exit) = exit {
            self.record_exit(exit);
        }
        self.exit.clone()
    }

    /// True if the child has exited.
    pub fn exited(&mut self) -> bool {
        if self.exit_info.is_some() || self.exit.is_some() {
            return true;
        }
        #[cfg(unix)]
        let exit = try_reap_unix_child(&mut *self.child).ok().flatten();
        #[cfg(not(unix))]
        let exit = self
            .child
            .try_wait()
            .ok()
            .flatten()
            .map(ObservedExit::from_status);
        if let Some(exit) = exit {
            self.record_exit(exit);
            true
        } else {
            false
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
        let resized = self.resize_master(cols, rows).is_ok();
        self.size = (cols, rows);
        if resized {
            self.record_resize(cols, rows);
        }
    }

    pub(crate) fn resize_for_view(&mut self, cols: u16, rows: u16) {
        let previous = self.local_view_size.replace((cols, rows));
        // Remember the local viewport even while clients own the PTY size.
        // After detach, only an actual local viewport change resizes it again.
        if self.attach_sizing.strong_count() == 0 && previous != Some((cols, rows)) {
            self.resize(cols, rows);
        }
    }

    pub(crate) fn attach_sizing(&mut self) -> Arc<()> {
        self.attach_sizing.upgrade().unwrap_or_else(|| {
            let lease = Arc::new(());
            self.attach_sizing = Arc::downgrade(&lease);
            lease
        })
    }

    pub(crate) fn resize_for_attach(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        let cols = cols.max(2);
        if self.size != (cols, rows) {
            self.resize_master(cols, rows)?;
            self.emulator
                .lock()
                .map_err(|_| io::Error::other("terminal emulator is unavailable"))?
                .resize(cols, rows);
            self.size = (cols, rows);
            self.record_resize(cols, rows);
        }
        Ok(())
    }

    fn resize_master(&self, cols: u16, rows: u16) -> io::Result<()> {
        let master = self
            .master
            .as_ref()
            .ok_or_else(|| io::Error::other("terminal PTY is unavailable"))?;
        master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(io::Error::other)
    }

    fn record_resize(&self, cols: u16, rows: u16) {
        if let Some(recorder) = self.terminal_recorder.as_ref() {
            recorder.handle_ref().record_resize(cols, rows);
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

    pub(crate) fn recording_status(&self) -> Option<recording::RecordingStatus> {
        self.terminal_recorder
            .as_ref()
            .map(TerminalRecorder::status)
    }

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
            #[cfg(unix)]
            {
                // Keep startup rollback blocking until the child is reaped,
                // while observing every reap through waitid instead of
                // portable-pty's kill helper (which internally try_waits).
                let _ = terminate_unix_child_impl(&mut *child, None);
            }
            #[cfg(not(unix))]
            {
                let _ = child.kill();
                let _ = child.wait();
            }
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

    #[cfg(unix)]
    fn spawn_unix_script_tab(script: &str) -> PtyTab {
        let shell = Path::new("/bin/sh");
        let mut command = CommandBuilder::new(shell);
        command.args(["-c", script]);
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

    #[cfg(unix)]
    #[test]
    fn unix_real_children_record_os_signal_numbers_and_normal_exit() {
        for (signal_arg, expected_name, expected_number) in [
            ("HUP", "SIGHUP", 1),
            ("KILL", "SIGKILL", 9),
            ("TERM", "SIGTERM", 15),
        ] {
            let mut tab = spawn_unix_script_tab(&format!("kill -{signal_arg} $$"));
            wait_exited(&mut tab);
            let exit = tab
                .exit_info
                .as_ref()
                .unwrap_or_else(|| panic!("signal {signal_arg} missing structured exit"));
            let signal = exit
                .signal
                .as_ref()
                .unwrap_or_else(|| panic!("signal {signal_arg} missing signal metadata"));
            assert_eq!(signal.name, expected_name, "signal {signal_arg}");
            assert_eq!(signal.number, Some(expected_number), "signal {signal_arg}");
            assert_eq!(exit.effective_code(), 128 + expected_number);
            assert!(exit.is_signaled());
            assert_rfc3339(&exit.exited_at);
            assert!(
                tab.exit
                    .as_deref()
                    .is_some_and(|text| text.starts_with("exited:")),
                "legacy display string must remain available: {:?}",
                tab.exit
            );
        }

        let mut normal = spawn_exit_tab(7);
        wait_exited(&mut normal);
        let exit = normal.exit_info.as_ref().expect("normal exit status");
        assert_eq!(exit.code, 7);
        assert!(exit.signal.is_none());
        assert_eq!(exit.effective_code(), 7);
        assert!(!exit.is_signaled());
        assert_rfc3339(&exit.exited_at);
    }

    #[cfg(unix)]
    #[test]
    fn repeated_exit_between_waitid_peek_and_reap_keeps_signal() {
        for iteration in 0..24 {
            let mut tab = spawn_sleep_tab();
            let pid = tab.child.process_id().expect("Unix child pid");
            let hook = move || {
                let _ = unix_signals::send(pid, libc::SIGKILL as i32);
                // Wait until the child is a reapable zombie without reaping it.
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    match unix_wait::peek(pid).expect("peek in race hook") {
                        unix_wait::WaitOutcome::StillRunning => {
                            assert!(Instant::now() < deadline, "child did not become zombie");
                            thread::sleep(Duration::from_millis(1));
                        }
                        _ => break,
                    }
                }
            };
            unix_wait_hooks::set_after_waitid(Some(Box::new(hook)));
            assert!(
                !tab.exited(),
                "iteration {iteration}: peek reported running; child must not be reaped yet"
            );
            unix_wait_hooks::set_after_waitid(None);
            wait_exited(&mut tab);
            let exit = tab
                .exit_info
                .as_ref()
                .unwrap_or_else(|| panic!("iteration {iteration}: missing structured exit"));
            let signal = exit
                .signal
                .as_ref()
                .unwrap_or_else(|| panic!("iteration {iteration}: signal was not recorded"));
            assert_eq!(signal.name, "SIGKILL", "iteration {iteration}");
            assert_eq!(
                signal.number,
                Some(libc::SIGKILL as u32),
                "iteration {iteration}"
            );
            assert_eq!(exit.effective_code(), 128 + libc::SIGKILL as u32);
        }
    }

    #[cfg(unix)]
    #[test]
    fn stopped_child_is_not_reported_exited() {
        let mut tab = spawn_sleep_tab();
        let pid = tab.child.process_id().expect("Unix child pid");
        unix_signals::send(pid, libc::SIGSTOP as i32).expect("send SIGSTOP");
        thread::sleep(Duration::from_millis(120));
        for attempt in 0..5 {
            assert!(
                !tab.exited(),
                "stopped child reported exited at poll {attempt}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        unix_signals::send(pid, libc::SIGCONT as i32).expect("send SIGCONT");
        thread::sleep(Duration::from_millis(60));
        assert!(!tab.exited(), "continued child must still be running");
        unix_signals::send(pid, libc::SIGSTOP as i32).expect("send second SIGSTOP");
        thread::sleep(Duration::from_millis(60));
        assert!(
            !tab.exited(),
            "stopped child must remain running before kill"
        );
        let legacy = tab.kill().expect("kill must confirm stopped child end");
        assert!(legacy.starts_with("exited:"), "{legacy:?}");
        let exit = tab.exit_info.as_ref().expect("kill exit metadata");
        let number = exit.signal.as_ref().and_then(|signal| signal.number);
        // Kill escalation sends SIGHUP first, which stays pending while the
        // child is stopped, then SIGKILL after the grace period. Linux
        // records the death as SIGKILL; Darwin delivers the pending SIGHUP
        // when SIGKILL wakes the child and may record SIGHUP instead. Both
        // are the kernel's truthful terminating signal.
        #[cfg(target_os = "macos")]
        assert!(
            matches!(number, Some(1) | Some(9)),
            "stopped child needs SIGKILL escalation, got signal {number:?}"
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            number,
            Some(libc::SIGKILL as u32),
            "stopped child needs SIGKILL escalation"
        );
        assert!(tab.exited());
    }
}
