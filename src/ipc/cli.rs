//! Short-lived `gevh terminal ...` CLI parsing, discovery, IPC requests and
//! output formatting. Commands run before interactive terminal initialization.

use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Once};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::attach::{self, AttachConnection, AttachEnd};
use super::client::{
    read_event_stream, read_frame_stream, request_capture, request_capture_status, request_input,
    request_kill, request_list, request_list_status, request_new_terminal, request_recording,
    request_resize, request_stop, subscribe_events, subscribe_frames, ClientError, EventStreamRead,
    InputRequestError, DEFAULT_CLIENT_TIMEOUT, DISCOVERY_PROBE_TIMEOUT,
};
use super::discovery::{
    discover_instances, discover_instances_in, DiscoveredInstance, DiscoveryError,
    DiscoveryIncomplete,
};
use super::identity::{
    InstanceId, QualifiedTerminalId, TerminalReference, TerminalReferenceError, TerminalSelector,
};
use super::protocol::{
    RemoteServerStopped, RemoteTerminal, RemoteTerminalCapture, RemoteTerminalCreated,
    RemoteTerminalInput, RemoteTerminalKilled, RemoteTerminalResized, WireError, WireErrorCode,
};
use super::transcript::{read_recording, timestamp_rfc3339, TranscriptError};
use crate::{
    validate_terminal_geometry, TerminalCapture, TerminalCreateOptions, TerminalDimensions,
    TerminalExit, TerminalInputAction, TerminalInputOutcome, TerminalKey, TerminalPlacement,
    TerminalRecordingState, TerminalStatus, TerminalSummary, DEFAULT_TERMINAL_COLUMNS,
    DEFAULT_TERMINAL_ROWS, MAX_TERMINAL_COLUMNS, MAX_TERMINAL_ROWS,
};

pub const EXIT_OK: i32 = 0;
/// Invalid command line or malformed terminal identifier.
pub const EXIT_USAGE: i32 = 2;
/// Discovery completed and no running gevh instance exists.
pub const EXIT_NO_INSTANCES: i32 = 3;
/// A live instance reported an empty terminal inventory.
pub const EXIT_NO_TERMINALS: i32 = 4;
/// The terminal exists as an unavailable placeholder (failed start).
pub const EXIT_UNAVAILABLE: i32 = 5;
/// A qualified terminal or instance identity is stale/unknown.
pub const EXIT_STALE: i32 = 6;
/// Discovery could not run because of an I/O or runtime-root failure.
pub const EXIT_DISCOVERY: i32 = 7;
/// Discovery or a request exceeded its deadline; partial results may be shown.
pub const EXIT_TIMEOUT: i32 = 8;
/// Other local IPC request/protocol or capture failure.
pub const EXIT_REQUEST: i32 = 9;
/// Terminal input was rejected before delivery (validation, queue full or exited).
pub const EXIT_INPUT_REJECTED: i32 = 10;
/// Terminal input was cancelled before delivery.
pub const EXIT_INPUT_CANCELLED: i32 = 11;
/// Terminal input delivery failed or was only partially written.
pub const EXIT_INPUT_FAILED: i32 = 12;
/// Terminal input delivery outcome is unknown; never automatically retried.
pub const EXIT_INPUT_UNKNOWN: i32 = 13;
/// Terminal transcript recording file is missing or absent.
pub const EXIT_RECORDING_MISSING: i32 = 14;
/// Terminal recording is disabled because input and output capture are off.
pub const EXIT_RECORDING_DISABLED: i32 = 15;
/// Terminal recording failed and has no usable transcript.
pub const EXIT_RECORDING_FAILED: i32 = 16;

/// Default rendered-line bound for `terminal transcript`; `--tail 0` shows all.
pub const TRANSCRIPT_DEFAULT_TAIL_LINES: usize = 2_000;

/// Aggregate bound for all per-instance inventory requests issued by `list`.
pub const INVENTORY_AGGREGATE_TIMEOUT: Duration = DEFAULT_CLIENT_TIMEOUT;
/// Per-instance bound within the aggregate inventory deadline.
pub const INVENTORY_INSTANCE_TIMEOUT: Duration = Duration::from_millis(500);

const WAIT_DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(75);
const AUTO_START_TIMEOUT: Duration = Duration::from_secs(5);
const AUTO_START_LOCK_TIMEOUT: Duration = Duration::from_secs(6);
const AUTO_START_LOCK_RETRY: Duration = Duration::from_millis(25);
const AUTO_START_POLL: Duration = Duration::from_millis(25);
const AUTO_START_KILL_WAIT: Duration = Duration::from_millis(500);
const AUTO_START_LOCK_FILE: &str = "headless-autostart.lock";
const HEADLESS_LOG_FILE: &str = "headless-server.log";

#[cfg(unix)]
extern "C" {
    fn setsid() -> i32;
}

const TERMINAL_HELP: &str = "\
gevh terminal — access and control terminals of running gevh instances

USAGE:
  gevh terminal list [--json]
  gevh terminal capture <selector> [--wait <seconds>] [--json]
  gevh terminal run <selector> <text> [--wait <seconds>] [--json]
  gevh terminal send <selector> <text> [--json]
  gevh terminal key <selector> <key> [--json]
  gevh terminal new [--name <name>] [--cwd <dir>] [--cols <n>] [--rows <n>] [--no-auto-start] [--json] [-- <argv>...]
  gevh terminal kill <selector> [--json]
  gevh terminal resize <selector> --cols <n> --rows <n> [--json]
  gevh terminal transcript <selector> [--tail <lines>] [--json]
  gevh terminal wait <selector> [--pattern <text>] [--timeout <seconds>] [--json]
  gevh terminal events [--instance <prefix>]
  gevh terminal frames <selector> [--instance <prefix>]
  gevh attach [<selector>] [--instance <prefix>]
  gevh terminal server stop [<selector>] [--json]

`list` discovers running instances and prints every existing terminal inventory.
The human-readable list shows terminal names first, retaining an abbreviated
instance-prefix plus shell id; prefixes start at eight characters and extend
when needed to distinguish running instances. Headless instances append a
`headless` marker to their list rows (and appear in JSON instance metadata).
A <selector> is a terminal name, an instance-qualified name, or the full or
abbreviated canonical qualified terminal id. Names are resolved against
verified instance inventories; an ambiguous name or an unresolved name during
incomplete discovery is rejected explicitly. Terminal names cannot contain
control characters or reserved selector syntax (`:`), cannot be numeric-only,
and cannot start with `-`. A selector is resolved once per operation; delayed
capture and input target that canonical terminal identity even if its name
changes.
`capture` prints the live visible screen as UTF-8 text. Plain capture trims
trailing row spaces and outer blank rows while preserving internal blank rows,
indentation and spacing. `--wait` delays the capture without holding an IPC
connection. `--json` preserves physical rows, dimensions, cursor and alternate
state with canonical full qualified identifiers.
`run` submits text followed by Enter; `send` submits text without an extra
Enter; `key` sends Enter, Escape, Tab, Backspace, Delete, Up, Down, Left,
Right, Home, End, PageUp, PageDown or Ctrl+C. Input delivery is confirmed
before success is reported (not command completion). `run --wait` waits after
confirmed delivery and then prints the same capture as `capture`.
`new` creates a detached terminal in a running instance without changing tab
placement or focus. Without argv it starts the default shell; with `-- <argv>`
it executes argv[0] directly with argv[1..] as arguments and no shell wrapping.
`--name` uses the terminal-name rules and rejects collisions; omitted names use
automatic unique naming. `--cwd` must be an existing directory. Geometry
defaults to 160x48 and must be non-zero within 4096x2048 and 2M cells. Creating
a terminal requires exactly one running instance; multiple instances are
rejected as ambiguous. When discovery is complete and no instance is running,
`new` auto-starts a detached headless server, waits up to about five seconds
for it to become discoverable, notes the auto-started instance id on stderr
(keeping stdout receipt clean), and then creates the terminal. `--no-auto-start`
disables this and restores the exit-3 no-instance behavior. Other commands
never auto-start. The headless server log is appended to
`<runtime-root>/headless-server.log`. `kill` resolves one selector and
terminates that terminal (or dismisses an exited/unavailable entry) without
confirmation; its receipt names the canonical terminal id.
`resize` resolves one selector and resizes its terminal to the requested
geometry through the normal PTY/emulator resize path. `--cols` and `--rows`
are both required and use the same non-zero 4096x2048 / 2M-cell bounds as
`new`; a later attach or TUI viewport change still wins, as before. It never
auto-starts a server. Plain output is one line naming the terminal and the
previous and new dimensions; `--json` includes the selector, previous and new
dimensions. Its exit codes mirror `kill` (3 no running instance, 6 stale or
unknown selector, 0 success).
`transcript` resolves one selector and reads that terminal's recording file
locally (the IPC request returns only recording id, path and state). Plain
output decodes output bytes lossily in record order, shows input as
`[input:<origin>] <text>`, resize as `[resize <cols>x<rows>]`, and recording
loss as `[recording gap: <dropped_events> events, <dropped_bytes> bytes]`.
By default only the last 2,000 rendered lines are shown; `--tail <lines>`
changes the bound and `--tail 0` shows the whole recording. When anything is
omitted, plain output begins with a marker line
`[transcript truncated: showing last <shown> of <total> lines]`; no marker is
printed when nothing is omitted, including when a record is split mid-record.
`--json` emits one object with recording id, state, complete flag, `truncated`,
`total_lines`, `shown_lines` and bounded records (seq, timestamp, kind, origin
where present, decoded text) with no base64. `--tail 0` shows everything and
never reports truncation. A partial final line from a live writer is skipped,
not an error. Missing, disabled or
failed recordings exit distinctly (14, 15, 16) with a clear error and no empty
success. `transcript` never auto-starts a server and also works for an
exited-but-retained terminal while its selector still resolves.
Recordings contain raw terminal input (including typed passwords) and raw
output with no secrets filter; treat recording files like shell history.
`wait` resolves one selector once to its canonical terminal identity, then
polls until that terminal exits (or, with `--pattern <text>`, until the current
visible screen contains `<text>` as a plain case-sensitive substring). It never
auto-starts a server or creates anything. `--timeout <seconds>` defaults to 300
and must be a finite nonnegative number; `--timeout 0` checks once without
waiting. A timeout exits 8 and writes no stdout receipt. On exit the receipt is
`<qualified_id>\texited\t<code>` (for Unix signal death the code is
128+signal and a fourth field notes the signal) and the process exits with the
terminal's code. With `--pattern`, a match exits 0 with a
`<qualified_id>\tmatched\t<pattern>` receipt; if the terminal exits before a
match, exit 6 with an exit receipt showing its code. `--json` prints a
structured receipt including `waited_ms`. Pattern polling inspects only the
current screen: text that scrolls off between polls can be missed, so this waits
for persistent states (READY, a prompt, Finished), not transient output. If the
terminal is dismissed/removed mid-wait the command exits 6; if the server stops
it exits 5, never hanging or reporting success.
`events` streams one running instance's terminal lifecycle events as NDJSON
(one JSON object per line, flushed per event) until Ctrl+C, client disconnect,
or a final `server_stopping` event. It never auto-starts a server or creates
terminals; with no running instance it exits 3, and with multiple instances it
rejects the ambiguity unless `--instance <prefix>` selects one by unique
instance-id prefix. The first line is a `subscribed` event carrying the current
terminal snapshot; later v1 events are `terminal_created`, `terminal_exited`,
`terminal_removed`, `server_stopping`, plus `lagged` just before a slow
subscriber is disconnected. Event output does not include terminal output or
input streams.
`frames` streams full live screen snapshots as NDJSON. It selects an instance
like `events` and a terminal like `capture`. The stream begins with
`subscribed` and the current `frame`, then emits frames on changes. Sequence
gaps indicate skipped frames. A final frame and `terminal_exited`, a
`server_stopping` notice, or Ctrl+C ends the command with exit 0.
`gevh attach` opens a running headless workspace with one viewer. The latest
resize sets the workspace size. Attach never starts an instance. Add a
selector to view one terminal. Press Ctrl+] to detach. Headless settings,
shortcuts and layout load from persisted stores, and changes persist.
`server stop` stops one running gevh instance after terminating all terminals it
owns and removing its IPC descriptor. With no selector it requires exactly one
running instance and rejects multiple instances as ambiguous, naming them; a
selector is an instance id/prefix or a terminal selector naming the owning
instance. `--json` prints an instance receipt.
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalCommand {
    Help,
    List {
        json: bool,
    },
    Capture {
        terminal: TerminalSelector,
        wait: Option<Duration>,
        json: bool,
    },
    Run {
        terminal: TerminalSelector,
        text: String,
        wait: Option<Duration>,
        json: bool,
    },
    Send {
        terminal: TerminalSelector,
        text: String,
        json: bool,
    },
    Key {
        terminal: TerminalSelector,
        key: TerminalKey,
        json: bool,
    },
    New {
        name: Option<String>,
        cwd: Option<PathBuf>,
        columns: u16,
        rows: u16,
        argv: Vec<String>,
        auto_start: bool,
        json: bool,
    },
    Kill {
        terminal: TerminalSelector,
        json: bool,
    },
    Resize {
        terminal: TerminalSelector,
        columns: u16,
        rows: u16,
        json: bool,
    },
    Transcript {
        terminal: TerminalSelector,
        tail: usize,
        json: bool,
    },
    Wait {
        terminal: TerminalSelector,
        pattern: Option<String>,
        timeout: Duration,
        json: bool,
    },
    Events {
        instance: Option<String>,
    },
    Frames {
        terminal: TerminalSelector,
        instance: Option<String>,
    },
    ServerStop {
        selector: Option<String>,
        json: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliParseError {
    pub message: String,
}

impl CliParseError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CliParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CliParseError {}

fn arg_text(arg: &OsString) -> Result<&str, CliParseError> {
    arg.to_str()
        .ok_or_else(|| CliParseError::new("arguments must be valid UTF-8"))
}

fn parse_wait_seconds(value: &str) -> Result<Duration, CliParseError> {
    let seconds: f64 = value.parse().map_err(|_| {
        CliParseError::new(format!(
            "invalid --wait duration `{value}`; expected a finite nonnegative number of seconds"
        ))
    })?;
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(CliParseError::new(format!(
            "invalid --wait duration `{value}`; expected a finite nonnegative number of seconds"
        )));
    }
    if seconds == 0.0 {
        return Ok(Duration::ZERO);
    }
    Duration::try_from_secs_f64(seconds).map_err(|_| {
        CliParseError::new(format!(
            "invalid --wait duration `{value}`; duration is out of range"
        ))
    })
}

fn parse_key(value: &str) -> Result<TerminalKey, CliParseError> {
    let normalized = value.trim().to_ascii_lowercase();
    let key = match normalized.as_str() {
        "enter" | "return" => TerminalKey::Enter,
        "escape" | "esc" => TerminalKey::Escape,
        "tab" => TerminalKey::Tab,
        "backspace" | "back" => TerminalKey::Backspace,
        "delete" | "del" => TerminalKey::Delete,
        "up" | "arrowup" | "uparrow" => TerminalKey::Up,
        "down" | "arrowdown" | "downarrow" => TerminalKey::Down,
        "left" | "arrowleft" | "leftarrow" => TerminalKey::Left,
        "right" | "arrowright" | "rightarrow" => TerminalKey::Right,
        "home" => TerminalKey::Home,
        "end" => TerminalKey::End,
        "pageup" | "page-up" | "pgup" => TerminalKey::PageUp,
        "pagedown" | "page-down" | "pgdn" => TerminalKey::PageDown,
        "ctrl+c" | "ctrl-c" | "ctrl_c" | "ctrlc" | "^c" => TerminalKey::CtrlC,
        _ => {
            return Err(CliParseError::new(format!(
                "unsupported key `{value}`; expected Enter, Escape, Tab, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, or Ctrl+C"
            )))
        }
    };
    Ok(key)
}

fn parse_terminal_selector(value: &str, command: &str) -> Result<TerminalSelector, CliParseError> {
    TerminalSelector::parse(value).map_err(|error| {
        let message = match error {
            super::identity::TerminalSelectorError::BareNumericId(_) => error.to_string(),
            super::identity::TerminalSelectorError::Reference(
                TerminalReferenceError::Malformed,
            ) => format!(
                "invalid qualified terminal reference `{value}`; expected <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>"
            ),
            super::identity::TerminalSelectorError::Reference(
                TerminalReferenceError::InvalidPrefixLength,
            ) => format!(
                "invalid qualified terminal reference `{value}`; {error}"
            ),
            super::identity::TerminalSelectorError::EmptyName => error.to_string(),
        };
        let _ = command;
        CliParseError::new(message)
    })
}

fn parse_input_command(
    command: &str,
    rest: &[OsString],
    allow_wait: bool,
    requires_key: bool,
) -> Result<TerminalCommand, CliParseError> {
    let mut json = false;
    let mut wait = None;
    let mut positionals: Vec<&str> = Vec::new();
    let mut literal_positionals = false;
    let mut index = 0usize;
    while index < rest.len() {
        let text = arg_text(&rest[index])?;
        index += 1;
        if !literal_positionals {
            if text == "--" {
                literal_positionals = true;
                continue;
            }
            if matches!(text, "--help" | "-h") {
                return Ok(TerminalCommand::Help);
            }
            if text == "--json" {
                if json {
                    return Err(CliParseError::new(format!(
                        "duplicate option `--json` for `terminal {command}`"
                    )));
                }
                json = true;
                continue;
            }
            if text == "--wait" {
                if !allow_wait {
                    return Err(CliParseError::new(
                        "`--wait` is only supported for `terminal capture` and `terminal run`",
                    ));
                }
                if wait.is_some() {
                    return Err(CliParseError::new("duplicate option `--wait`"));
                }
                let value = rest
                    .get(index)
                    .ok_or_else(|| CliParseError::new("`--wait` requires a duration in seconds"))?;
                index += 1;
                wait = Some(parse_wait_seconds(arg_text(value)?)?);
                continue;
            }
            if let Some(value) = text.strip_prefix("--wait=") {
                if !allow_wait {
                    return Err(CliParseError::new(
                        "`--wait` is only supported for `terminal capture` and `terminal run`",
                    ));
                }
                if wait.is_some() {
                    return Err(CliParseError::new("duplicate option `--wait`"));
                }
                wait = Some(parse_wait_seconds(value)?);
                continue;
            }
            if text.starts_with("--") {
                return Err(CliParseError::new(format!(
                    "unexpected option `{text}` for `terminal {command}`"
                )));
            }
        }
        positionals.push(text);
    }
    if positionals.len() > 2 {
        return Err(CliParseError::new(format!(
            "`terminal {command}` accepts a selector and exactly one {}",
            if requires_key { "key" } else { "text" }
        )));
    }
    let selector_text = positionals.first().ok_or_else(|| {
        CliParseError::new(format!("`terminal {command}` requires a terminal selector"))
    })?;
    let terminal = parse_terminal_selector(selector_text, command)?;
    let payload = positionals.get(1).ok_or_else(|| {
        CliParseError::new(if requires_key {
            format!("`terminal {command}` requires <key>")
        } else {
            format!("`terminal {command}` requires <text>")
        })
    })?;
    if requires_key {
        let key = parse_key(payload)?;
        Ok(TerminalCommand::Key {
            terminal,
            key,
            json,
        })
    } else if command == "run" {
        Ok(TerminalCommand::Run {
            terminal,
            text: (*payload).to_owned(),
            wait,
            json,
        })
    } else {
        Ok(TerminalCommand::Send {
            terminal,
            text: (*payload).to_owned(),
            json,
        })
    }
}

fn parse_dimension(value: &str, option: &str, max: u16) -> Result<u16, CliParseError> {
    let parsed: u32 = value.parse().map_err(|_| {
        CliParseError::new(format!(
            "invalid --{option} value `{value}`; expected an integer between 1 and {max}"
        ))
    })?;
    if parsed == 0 || parsed > u32::from(max) {
        return Err(CliParseError::new(format!(
            "invalid --{option} value `{value}`; expected an integer between 1 and {max}"
        )));
    }
    Ok(parsed as u16)
}

fn parse_new_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let mut name: Option<String> = None;
    let mut cwd: Option<PathBuf> = None;
    let mut columns: Option<u16> = None;
    let mut rows: Option<u16> = None;
    let mut auto_start = true;
    let mut json = false;
    let mut argv = Vec::new();
    let mut literal = false;
    let mut index = 0usize;
    while index < rest.len() {
        let text = arg_text(&rest[index])?;
        index += 1;
        if literal {
            argv.push(text.to_owned());
            continue;
        }
        if text == "--" {
            literal = true;
            continue;
        }
        if matches!(text, "--help" | "-h") {
            return Ok(TerminalCommand::Help);
        }
        if text == "--json" {
            if json {
                return Err(CliParseError::new(
                    "duplicate option `--json` for `terminal new`",
                ));
            }
            json = true;
            continue;
        }
        if text == "--no-auto-start" {
            if !auto_start {
                return Err(CliParseError::new(
                    "duplicate option `--no-auto-start` for `terminal new`",
                ));
            }
            auto_start = false;
            continue;
        }
        if text == "--name" || text.starts_with("--name=") {
            if name.is_some() {
                return Err(CliParseError::new("duplicate option `--name`"));
            }
            let value = if let Some(value) = text.strip_prefix("--name=") {
                value.to_owned()
            } else {
                let next = rest
                    .get(index)
                    .ok_or_else(|| CliParseError::new("`--name` requires a value"))?;
                let value = arg_text(next)?;
                if value.starts_with("--") {
                    return Err(CliParseError::new("`--name` requires a value"));
                }
                index += 1;
                value.to_owned()
            };
            let trimmed = value.trim().to_owned();
            crate::App::validate_terminal_name(&trimmed).map_err(|reason| {
                CliParseError::new(format!("invalid --name `{value}`: {reason}"))
            })?;
            name = Some(trimmed);
            continue;
        }
        if text == "--cwd" || text.starts_with("--cwd=") {
            if cwd.is_some() {
                return Err(CliParseError::new("duplicate option `--cwd`"));
            }
            let value = if let Some(value) = text.strip_prefix("--cwd=") {
                value.to_owned()
            } else {
                let next = rest
                    .get(index)
                    .ok_or_else(|| CliParseError::new("`--cwd` requires a directory"))?;
                let value = arg_text(next)?;
                if value.starts_with("--") {
                    return Err(CliParseError::new("`--cwd` requires a directory"));
                }
                index += 1;
                value.to_owned()
            };
            if value.is_empty() {
                return Err(CliParseError::new("`--cwd` requires a non-empty directory"));
            }
            cwd = Some(PathBuf::from(value));
            continue;
        }
        if text == "--cols" || text.starts_with("--cols=") {
            if columns.is_some() {
                return Err(CliParseError::new("duplicate option `--cols`"));
            }
            let value = if let Some(value) = text.strip_prefix("--cols=") {
                value.to_owned()
            } else {
                let next = rest
                    .get(index)
                    .ok_or_else(|| CliParseError::new("`--cols` requires a value"))?;
                let value = arg_text(next)?;
                if value.starts_with("--") {
                    return Err(CliParseError::new("`--cols` requires a value"));
                }
                index += 1;
                value.to_owned()
            };
            columns = Some(parse_dimension(&value, "cols", MAX_TERMINAL_COLUMNS)?);
            continue;
        }
        if text == "--rows" || text.starts_with("--rows=") {
            if rows.is_some() {
                return Err(CliParseError::new("duplicate option `--rows`"));
            }
            let value = if let Some(value) = text.strip_prefix("--rows=") {
                value.to_owned()
            } else {
                let next = rest
                    .get(index)
                    .ok_or_else(|| CliParseError::new("`--rows` requires a value"))?;
                let value = arg_text(next)?;
                if value.starts_with("--") {
                    return Err(CliParseError::new("`--rows` requires a value"));
                }
                index += 1;
                value.to_owned()
            };
            rows = Some(parse_dimension(&value, "rows", MAX_TERMINAL_ROWS)?);
            continue;
        }
        if text.starts_with('-') && text != "-" {
            return Err(CliParseError::new(format!(
                "unexpected option `{text}` for `terminal new`"
            )));
        }
        return Err(CliParseError::new(format!(
            "unexpected argument `{text}` for `terminal new`; put program arguments after `--`"
        )));
    }
    let columns = columns.unwrap_or(DEFAULT_TERMINAL_COLUMNS);
    let rows = rows.unwrap_or(DEFAULT_TERMINAL_ROWS);
    validate_terminal_geometry(columns, rows).map_err(|reason| {
        CliParseError::new(format!(
            "invalid terminal geometry {columns}x{rows}: {reason}"
        ))
    })?;
    Ok(TerminalCommand::New {
        name,
        cwd,
        columns,
        rows,
        argv,
        auto_start,
        json,
    })
}

fn parse_kill_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let mut json = false;
    let mut terminal: Option<TerminalSelector> = None;
    let mut literal = false;
    let mut index = 0usize;
    while index < rest.len() {
        let value = arg_text(&rest[index])?;
        index += 1;
        if !literal {
            if value == "--" {
                literal = true;
                continue;
            }
            if value == "--json" {
                if json {
                    return Err(CliParseError::new(
                        "duplicate option `--json` for `terminal kill`",
                    ));
                }
                json = true;
                continue;
            }
            if matches!(value, "--help" | "-h") {
                return Ok(TerminalCommand::Help);
            }
            if value.starts_with('-') && value != "-" {
                return Err(CliParseError::new(format!(
                    "unexpected option `{value}` for `terminal kill`"
                )));
            }
        }
        if terminal.is_some() {
            return Err(CliParseError::new(
                "`terminal kill` accepts exactly one terminal selector",
            ));
        }
        terminal = Some(parse_terminal_selector(value, "kill")?);
    }
    let terminal = terminal.ok_or_else(|| {
        CliParseError::new(
            "`terminal kill` requires <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>",
        )
    })?;
    Ok(TerminalCommand::Kill { terminal, json })
}

fn parse_resize_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let mut json = false;
    let mut columns: Option<u16> = None;
    let mut rows: Option<u16> = None;
    let mut terminal: Option<TerminalSelector> = None;
    let mut literal = false;
    let mut index = 0usize;
    while index < rest.len() {
        let value = arg_text(&rest[index])?;
        index += 1;
        if !literal {
            if value == "--" {
                literal = true;
                continue;
            }
            if matches!(value, "--help" | "-h") {
                return Ok(TerminalCommand::Help);
            }
            if value == "--json" {
                if json {
                    return Err(CliParseError::new(
                        "duplicate option `--json` for `terminal resize`",
                    ));
                }
                json = true;
                continue;
            }
            if value == "--cols" || value.starts_with("--cols=") {
                if columns.is_some() {
                    return Err(CliParseError::new("duplicate option `--cols`"));
                }
                let raw = if let Some(raw) = value.strip_prefix("--cols=") {
                    raw.to_owned()
                } else {
                    let next = rest
                        .get(index)
                        .ok_or_else(|| CliParseError::new("`--cols` requires a value"))?;
                    let raw = arg_text(next)?;
                    if raw.starts_with("--") {
                        return Err(CliParseError::new("`--cols` requires a value"));
                    }
                    index += 1;
                    raw.to_owned()
                };
                columns = Some(parse_dimension(&raw, "cols", MAX_TERMINAL_COLUMNS)?);
                continue;
            }
            if value == "--rows" || value.starts_with("--rows=") {
                if rows.is_some() {
                    return Err(CliParseError::new("duplicate option `--rows`"));
                }
                let raw = if let Some(raw) = value.strip_prefix("--rows=") {
                    raw.to_owned()
                } else {
                    let next = rest
                        .get(index)
                        .ok_or_else(|| CliParseError::new("`--rows` requires a value"))?;
                    let raw = arg_text(next)?;
                    if raw.starts_with("--") {
                        return Err(CliParseError::new("`--rows` requires a value"));
                    }
                    index += 1;
                    raw.to_owned()
                };
                rows = Some(parse_dimension(&raw, "rows", MAX_TERMINAL_ROWS)?);
                continue;
            }
            if value.starts_with('-') && value != "-" {
                return Err(CliParseError::new(format!(
                    "unexpected option `{value}` for `terminal resize`"
                )));
            }
        }
        if terminal.is_some() {
            return Err(CliParseError::new(
                "`terminal resize` accepts exactly one terminal selector",
            ));
        }
        terminal = Some(parse_terminal_selector(value, "resize")?);
    }
    let terminal = terminal.ok_or_else(|| {
        CliParseError::new(
            "`terminal resize` requires <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>",
        )
    })?;
    let columns =
        columns.ok_or_else(|| CliParseError::new("`terminal resize` requires --cols <n>"))?;
    let rows = rows.ok_or_else(|| CliParseError::new("`terminal resize` requires --rows <n>"))?;
    validate_terminal_geometry(columns, rows).map_err(|reason| {
        CliParseError::new(format!(
            "invalid terminal geometry {columns}x{rows}: {reason}"
        ))
    })?;
    Ok(TerminalCommand::Resize {
        terminal,
        columns,
        rows,
        json,
    })
}

fn parse_tail_lines(value: &str) -> Result<usize, CliParseError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CliParseError::new(format!(
            "invalid --tail value `{value}`; expected a nonnegative integer number of lines"
        )));
    }
    value.parse::<usize>().map_err(|_| {
        CliParseError::new(format!(
            "invalid --tail value `{value}`; line count is out of range"
        ))
    })
}

fn parse_transcript_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let mut json = false;
    let mut tail: Option<usize> = None;
    let mut terminal: Option<TerminalSelector> = None;
    let mut literal = false;
    let mut index = 0usize;
    while index < rest.len() {
        let value = arg_text(&rest[index])?;
        index += 1;
        if !literal {
            if value == "--" {
                literal = true;
                continue;
            }
            if matches!(value, "--help" | "-h") {
                return Ok(TerminalCommand::Help);
            }
            if value == "--json" {
                if json {
                    return Err(CliParseError::new(
                        "duplicate option `--json` for `terminal transcript`",
                    ));
                }
                json = true;
                continue;
            }
            if value == "--tail" || value.starts_with("--tail=") {
                if tail.is_some() {
                    return Err(CliParseError::new("duplicate option `--tail`"));
                }
                let raw = if let Some(raw) = value.strip_prefix("--tail=") {
                    raw.to_owned()
                } else {
                    let next = rest
                        .get(index)
                        .ok_or_else(|| CliParseError::new("`--tail` requires a line count"))?;
                    let raw = arg_text(next)?;
                    if raw.starts_with("--") {
                        return Err(CliParseError::new("`--tail` requires a line count"));
                    }
                    index += 1;
                    raw.to_owned()
                };
                tail = Some(parse_tail_lines(&raw)?);
                continue;
            }
            if value.starts_with('-') && value != "-" {
                return Err(CliParseError::new(format!(
                    "unexpected option `{value}` for `terminal transcript`"
                )));
            }
        }
        if terminal.is_some() {
            return Err(CliParseError::new(
                "`terminal transcript` accepts exactly one terminal selector",
            ));
        }
        terminal = Some(parse_terminal_selector(value, "transcript")?);
    }
    let terminal = terminal.ok_or_else(|| {
        CliParseError::new(
            "`terminal transcript` requires <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>",
        )
    })?;
    Ok(TerminalCommand::Transcript {
        terminal,
        tail: tail.unwrap_or(TRANSCRIPT_DEFAULT_TAIL_LINES),
        json,
    })
}

fn parse_timeout_seconds(value: &str) -> Result<Duration, CliParseError> {
    let seconds: f64 = value.parse().map_err(|_| {
        CliParseError::new(format!(
            "invalid --timeout duration `{value}`; expected a finite nonnegative number of seconds"
        ))
    })?;
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(CliParseError::new(format!(
            "invalid --timeout duration `{value}`; expected a finite nonnegative number of seconds"
        )));
    }
    if seconds == 0.0 {
        return Ok(Duration::ZERO);
    }
    Duration::try_from_secs_f64(seconds).map_err(|_| {
        CliParseError::new(format!(
            "invalid --timeout duration `{value}`; duration is out of range"
        ))
    })
}

fn parse_wait_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let mut json = false;
    let mut pattern: Option<String> = None;
    let mut timeout: Option<Duration> = None;
    let mut terminal: Option<TerminalSelector> = None;
    let mut literal = false;
    let mut index = 0usize;
    while index < rest.len() {
        let value = arg_text(&rest[index])?;
        index += 1;
        if !literal {
            if value == "--" {
                literal = true;
                continue;
            }
            if matches!(value, "--help" | "-h") {
                return Ok(TerminalCommand::Help);
            }
            if value == "--json" {
                if json {
                    return Err(CliParseError::new(
                        "duplicate option `--json` for `terminal wait`",
                    ));
                }
                json = true;
                continue;
            }
            if value == "--pattern" || value.starts_with("--pattern=") {
                if pattern.is_some() {
                    return Err(CliParseError::new("duplicate option `--pattern`"));
                }
                let text = if let Some(text) = value.strip_prefix("--pattern=") {
                    text.to_owned()
                } else {
                    let next = rest
                        .get(index)
                        .ok_or_else(|| CliParseError::new("`--pattern` requires text"))?;
                    index += 1;
                    arg_text(next)?.to_owned()
                };
                pattern = Some(text);
                continue;
            }
            if value == "--timeout" || value.starts_with("--timeout=") {
                if timeout.is_some() {
                    return Err(CliParseError::new("duplicate option `--timeout`"));
                }
                let seconds = if let Some(seconds) = value.strip_prefix("--timeout=") {
                    seconds
                } else {
                    let next = rest.get(index).ok_or_else(|| {
                        CliParseError::new("`--timeout` requires a duration in seconds")
                    })?;
                    index += 1;
                    arg_text(next)?
                };
                timeout = Some(parse_timeout_seconds(seconds)?);
                continue;
            }
            if value.starts_with('-') && value != "-" {
                return Err(CliParseError::new(format!(
                    "unexpected option `{value}` for `terminal wait`"
                )));
            }
        }
        if terminal.is_some() {
            return Err(CliParseError::new(
                "`terminal wait` accepts exactly one terminal selector",
            ));
        }
        terminal = Some(parse_terminal_selector(value, "wait")?);
    }
    let terminal = terminal.ok_or_else(|| {
        CliParseError::new(
            "`terminal wait` requires <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>",
        )
    })?;
    Ok(TerminalCommand::Wait {
        terminal,
        pattern,
        timeout: timeout.unwrap_or(WAIT_DEFAULT_TIMEOUT),
        json,
    })
}

fn is_instance_selector_text(text: &str) -> bool {
    let min = super::identity::MIN_INSTANCE_PREFIX_LEN;
    let max = super::identity::INSTANCE_ID_LEN;
    (min..=max).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn parse_server_stop_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let mut json = false;
    let mut selector: Option<String> = None;
    let mut literal = false;
    let mut index = 0usize;
    while index < rest.len() {
        let value = arg_text(&rest[index])?;
        index += 1;
        if !literal {
            if value == "--" {
                literal = true;
                continue;
            }
            if value == "--json" {
                if json {
                    return Err(CliParseError::new(
                        "duplicate option `--json` for `terminal server stop`",
                    ));
                }
                json = true;
                continue;
            }
            if matches!(value, "--help" | "-h") {
                return Ok(TerminalCommand::Help);
            }
            if value.starts_with('-') && value != "-" {
                return Err(CliParseError::new(format!(
                    "unexpected option `{value}` for `terminal server stop`"
                )));
            }
        }
        if selector.is_some() {
            return Err(CliParseError::new(
                "`terminal server stop` accepts at most one selector",
            ));
        }
        if value.is_empty() {
            return Err(CliParseError::new(
                "`terminal server stop` selector must not be empty",
            ));
        }
        if !is_instance_selector_text(value) {
            parse_terminal_selector(value, "server stop")?;
        }
        selector = Some(value.to_owned());
    }
    Ok(TerminalCommand::ServerStop { selector, json })
}

struct SubscriptionArgs {
    terminal: Option<TerminalSelector>,
    instance: Option<String>,
}

fn parse_subscription_args(
    rest: &[OsString],
    command: &str,
) -> Result<Option<SubscriptionArgs>, CliParseError> {
    let label = if command == "attach" {
        command.to_owned()
    } else {
        format!("terminal {command}")
    };
    let mut instance: Option<String> = None;
    let mut terminal = None;
    let mut index = 0usize;
    while index < rest.len() {
        let value = arg_text(&rest[index])?;
        index += 1;
        if matches!(value, "--help" | "-h") {
            return Ok(None);
        }
        if value == "--instance" || value.starts_with("--instance=") {
            if instance.is_some() {
                return Err(CliParseError::new("duplicate option `--instance`"));
            }
            let prefix = if let Some(prefix) = value.strip_prefix("--instance=") {
                prefix.to_owned()
            } else {
                let next = rest
                    .get(index)
                    .ok_or_else(|| CliParseError::new("`--instance` requires an id prefix"))?;
                index += 1;
                arg_text(next)?.to_owned()
            };
            if !is_instance_selector_text(&prefix) {
                return Err(CliParseError::new(format!(
                    "invalid --instance prefix `{prefix}`; expected 8 to 32 lowercase hexadecimal characters"
                )));
            }
            instance = Some(prefix);
            continue;
        }
        if value.starts_with('-') && value != "-" {
            return Err(CliParseError::new(format!(
                "unexpected option `{value}` for `{label}`"
            )));
        }
        if command != "events" && terminal.is_none() {
            terminal = Some(parse_terminal_selector(value, command)?);
            continue;
        }
        return Err(CliParseError::new(format!(
            "unexpected argument `{value}` for `{label}`"
        )));
    }
    if !matches!(command, "events" | "attach") && terminal.is_none() {
        return Err(CliParseError::new(format!("`{label}` requires a selector")));
    }
    Ok(Some(SubscriptionArgs { terminal, instance }))
}

fn parse_subscription_command(
    rest: &[OsString],
    command: &str,
) -> Result<TerminalCommand, CliParseError> {
    Ok(match parse_subscription_args(rest, command)? {
        None => TerminalCommand::Help,
        Some(SubscriptionArgs {
            terminal: Some(terminal),
            instance,
        }) => TerminalCommand::Frames { terminal, instance },
        Some(SubscriptionArgs {
            terminal: None,
            instance,
        }) => TerminalCommand::Events { instance },
    })
}

fn parse_server_command(rest: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let Some((subcommand, tail)) = rest.split_first() else {
        return Err(CliParseError::new(
            "expected subcommand `stop` for `terminal server`; see `gevh terminal --help`",
        ));
    };
    match arg_text(subcommand)? {
        "help" | "--help" | "-h" => Ok(TerminalCommand::Help),
        "stop" => parse_server_stop_command(tail),
        other => Err(CliParseError::new(format!(
            "unknown terminal server subcommand `{other}`; expected `stop`"
        ))),
    }
}

/// Parse arguments after the leading `terminal` word.
pub fn parse_terminal_command(args: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let Some((subcommand, rest)) = args.split_first() else {
        return Err(CliParseError::new(
            "expected subcommand `list`, `capture`, `run`, `send`, `key`, `new`, `kill`, `resize`, `transcript`, `wait`, `events`, `frames` or `server`; see `gevh terminal --help`",
        ));
    };
    match arg_text(subcommand)? {
        "help" | "--help" | "-h" => Ok(TerminalCommand::Help),
        "list" => {
            let mut json = false;
            for arg in rest {
                match arg_text(arg)? {
                    "--json" if !json => json = true,
                    "--help" | "-h" => return Ok(TerminalCommand::Help),
                    other => {
                        return Err(CliParseError::new(format!(
                            "unexpected argument `{other}` for `terminal list`"
                        )))
                    }
                }
            }
            Ok(TerminalCommand::List { json })
        }
        "capture" => {
            let mut json = false;
            let mut wait = None;
            let mut terminal = None;
            let mut literal_positionals = false;
            let mut index = 0usize;
            while index < rest.len() {
                let value = arg_text(&rest[index])?;
                index += 1;
                if !literal_positionals {
                    if value == "--" {
                        literal_positionals = true;
                        continue;
                    }
                    if value == "--json" {
                        if json {
                            return Err(CliParseError::new(
                                "duplicate option `--json` for `terminal capture`",
                            ));
                        }
                        json = true;
                        continue;
                    }
                    if matches!(value, "--help" | "-h") {
                        return Ok(TerminalCommand::Help);
                    }
                    if value == "--wait" {
                        if wait.is_some() {
                            return Err(CliParseError::new("duplicate option `--wait`"));
                        }
                        let seconds = rest.get(index).ok_or_else(|| {
                            CliParseError::new("`--wait` requires a duration in seconds")
                        })?;
                        index += 1;
                        wait = Some(parse_wait_seconds(arg_text(seconds)?)?);
                        continue;
                    }
                    if let Some(seconds) = value.strip_prefix("--wait=") {
                        if wait.is_some() {
                            return Err(CliParseError::new("duplicate option `--wait`"));
                        }
                        wait = Some(parse_wait_seconds(seconds)?);
                        continue;
                    }
                    if value.starts_with('-') && value != "-" {
                        return Err(CliParseError::new(format!(
                            "unexpected option `{value}` for `terminal capture`"
                        )));
                    }
                }
                if terminal.is_some() {
                    return Err(CliParseError::new(
                        "`terminal capture` accepts exactly one terminal selector",
                    ));
                }
                terminal = Some(parse_terminal_selector(value, "capture")?);
            }
            let terminal = terminal.ok_or_else(|| {
                CliParseError::new(
                    "`terminal capture` requires <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>",
                )
            })?;
            Ok(TerminalCommand::Capture {
                terminal,
                wait,
                json,
            })
        }
        "run" => parse_input_command("run", rest, true, false),
        "send" => parse_input_command("send", rest, false, false),
        "key" => parse_input_command("key", rest, false, true),
        "new" => parse_new_command(rest),
        "kill" => parse_kill_command(rest),
        "resize" => parse_resize_command(rest),
        "transcript" => parse_transcript_command(rest),
        "wait" => parse_wait_command(rest),
        command @ ("events" | "frames") => parse_subscription_command(rest, command),
        "server" => parse_server_command(rest),
        other => Err(CliParseError::new(format!(
            "unknown terminal subcommand `{other}`; expected `list`, `capture`, `run`, `send`, `key`, `new`, `kill`, `resize`, `transcript`, `wait`, `events`, `frames` or `server`"
        ))),
    }
}

#[cfg(test)]
pub(crate) trait TestAutoStartProcess {
    fn id(&self) -> u32;
    fn try_wait(&mut self) -> io::Result<Option<String>>;
    fn kill(&mut self) -> io::Result<()>;
}

#[cfg(test)]
type TestAutoStartSpawnFn =
    dyn Fn(&Path, &Path) -> io::Result<Box<dyn TestAutoStartProcess>> + Send + Sync;

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TestAutoStartSpawn(pub(crate) Arc<TestAutoStartSpawnFn>);

#[cfg(test)]
impl std::fmt::Debug for TestAutoStartSpawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TestAutoStartSpawn")
    }
}

#[derive(Clone, Debug)]
pub struct CliConfig {
    /// Explicit runtime root, used by tests; `None` resolves the environment
    /// runtime root exactly like the interactive application.
    pub runtime_root: Option<PathBuf>,
    pub discovery_timeout: Duration,
    pub inventory_aggregate_timeout: Duration,
    pub inventory_instance_timeout: Duration,
    pub capture_timeout: Duration,
    #[cfg(test)]
    pub(crate) auto_start_spawn: Option<TestAutoStartSpawn>,
    #[cfg(test)]
    pub(crate) auto_start_timeout: Option<Duration>,
    #[cfg(test)]
    pub(crate) auto_start_lock_timeout: Option<Duration>,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            runtime_root: None,
            discovery_timeout: DISCOVERY_PROBE_TIMEOUT,
            inventory_aggregate_timeout: INVENTORY_AGGREGATE_TIMEOUT,
            inventory_instance_timeout: INVENTORY_INSTANCE_TIMEOUT,
            capture_timeout: DEFAULT_CLIENT_TIMEOUT,
            #[cfg(test)]
            auto_start_spawn: None,
            #[cfg(test)]
            auto_start_timeout: None,
            #[cfg(test)]
            auto_start_lock_timeout: None,
        }
    }
}

impl CliConfig {
    fn discover(&self) -> Result<super::discovery::DiscoveryOutcome, DiscoveryError> {
        match &self.runtime_root {
            Some(root) => discover_instances_in(root, self.discovery_timeout),
            None => discover_instances(self.discovery_timeout),
        }
    }
}

pub fn terminal_help() -> &'static str {
    TERMINAL_HELP
}

/// Run a terminal CLI invocation, writing results to stdout and diagnostics to
/// stderr, and return the process exit status.
pub fn run_terminal_cli(args: &[OsString]) -> i32 {
    let stdout = io::stdout();
    let stderr = io::stderr();
    let mut out = stdout.lock();
    let mut err = stderr.lock();
    let config = CliConfig::default();
    let code = run_terminal_cli_with(args, &config, &mut out, &mut err);
    let _ = out.flush();
    let _ = err.flush();
    code
}

pub fn run_terminal_cli_with<W: Write, E: Write>(
    args: &[OsString],
    config: &CliConfig,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let command = match parse_terminal_command(args) {
        Ok(command) => command,
        Err(error) => {
            let _ = writeln!(err, "gevh: {error}");
            return EXIT_USAGE;
        }
    };
    match command {
        TerminalCommand::Help => {
            if out.write_all(TERMINAL_HELP.as_bytes()).is_err() {
                return EXIT_REQUEST;
            }
            EXIT_OK
        }
        TerminalCommand::List { json } => run_list(config, json, out, err),
        TerminalCommand::Capture {
            terminal,
            wait,
            json,
        } => run_capture(config, &terminal, wait, json, out, err),
        TerminalCommand::Run {
            terminal,
            text,
            wait,
            json,
        } => run_input(
            config,
            &terminal,
            TerminalInputAction::Run { text },
            wait,
            json,
            out,
            err,
        ),
        TerminalCommand::Send {
            terminal,
            text,
            json,
        } => run_input(
            config,
            &terminal,
            TerminalInputAction::Send { text },
            None,
            json,
            out,
            err,
        ),
        TerminalCommand::Key {
            terminal,
            key,
            json,
        } => run_input(
            config,
            &terminal,
            TerminalInputAction::Key { key },
            None,
            json,
            out,
            err,
        ),
        TerminalCommand::New {
            name,
            cwd,
            columns,
            rows,
            argv,
            auto_start,
            json,
        } => run_new(
            config, name, cwd, columns, rows, argv, auto_start, json, out, err,
        ),
        TerminalCommand::Kill { terminal, json } => run_kill(config, &terminal, json, out, err),
        TerminalCommand::Resize {
            terminal,
            columns,
            rows,
            json,
        } => run_resize(config, &terminal, columns, rows, json, out, err),
        TerminalCommand::Transcript {
            terminal,
            tail,
            json,
        } => run_transcript(config, &terminal, tail, json, out, err),
        TerminalCommand::Wait {
            terminal,
            pattern,
            timeout,
            json,
        } => run_wait(
            config,
            &terminal,
            pattern.as_deref(),
            timeout,
            json,
            out,
            err,
        ),
        TerminalCommand::Events { instance } => run_events(config, instance.as_deref(), out, err),
        TerminalCommand::Frames { terminal, instance } => {
            run_frames(config, &terminal, instance.as_deref(), out, err)
        }
        TerminalCommand::ServerStop { selector, json } => {
            run_server_stop(config, selector.as_deref(), json, out, err)
        }
    }
}

#[derive(Serialize)]
struct DimensionsJson {
    columns: u16,
    rows: u16,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PlacementJson {
    Attached { placements: usize },
    Detached,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Serialize)]
struct TerminalJson {
    id: String,
    instance_id: String,
    title: String,
    status: &'static str,
    dimensions: Option<DimensionsJson>,
    placement: PlacementJson,
    #[serde(skip_serializing_if = "is_false")]
    headless: bool,
    exit_code: Option<u32>,
    exit_signal: Option<String>,
    exited_at: Option<String>,
}

#[derive(Serialize)]
struct CursorJson {
    column: u16,
    row: u16,
    visible: bool,
}

#[derive(Serialize)]
struct RowJson {
    text: String,
    wrapped: bool,
}

#[derive(Serialize, Clone, Debug)]
struct IncompleteJson {
    reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    unchecked: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instances: Option<usize>,
}

impl From<DiscoveryIncomplete> for IncompleteJson {
    fn from(value: DiscoveryIncomplete) -> Self {
        match value {
            DiscoveryIncomplete::Deadline { unchecked } => Self {
                reason: "deadline",
                unchecked: Some(unchecked),
                instances: None,
            },
            DiscoveryIncomplete::Unavailable { count } => Self {
                reason: "unavailable",
                unchecked: None,
                instances: Some(count),
            },
        }
    }
}

#[derive(Serialize)]
struct FailedInstanceJson {
    instance_id: String,
    kind: &'static str,
    message: String,
}

#[derive(Serialize)]
struct ListedInstanceJson {
    instance_id: String,
    headless: bool,
}

#[derive(Serialize)]
struct ListJson {
    terminals: Vec<TerminalJson>,
    incomplete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_incomplete: Option<IncompleteJson>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failed_instances: Vec<FailedInstanceJson>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    instances: Vec<ListedInstanceJson>,
}

#[derive(Serialize)]
struct CaptureJson {
    instance_id: String,
    id: String,
    terminal: TerminalJson,
    cursor: CursorJson,
    alternate: bool,
    rows: Vec<RowJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_incomplete: Option<IncompleteJson>,
}

fn status_name(status: TerminalStatus) -> &'static str {
    match status {
        TerminalStatus::Running => "running",
        TerminalStatus::Exited => "exited",
        TerminalStatus::Unavailable => "unavailable",
    }
}

fn placement_json(placement: TerminalPlacement) -> PlacementJson {
    match placement {
        TerminalPlacement::Attached { placements } => PlacementJson::Attached { placements },
        TerminalPlacement::Detached => PlacementJson::Detached,
    }
}

fn terminal_json(
    qualified: &QualifiedTerminalId,
    summary: &TerminalSummary,
    headless: bool,
) -> TerminalJson {
    TerminalJson {
        id: qualified.to_string(),
        instance_id: qualified.instance_id().to_string(),
        title: summary.title.clone(),
        status: status_name(summary.status),
        dimensions: summary.dimensions.map(|dimensions| DimensionsJson {
            columns: dimensions.columns,
            rows: dimensions.rows,
        }),
        placement: placement_json(summary.placement),
        headless,
        exit_code: summary.exit.as_ref().map(TerminalExit::effective_code),
        exit_signal: summary
            .exit
            .as_ref()
            .and_then(|exit| exit.signal.as_ref())
            .map(|signal| signal.label()),
        exited_at: summary.exit.as_ref().map(|exit| exit.exited_at.clone()),
    }
}

fn remote_terminal_json(terminal: &RemoteTerminal, headless: bool) -> TerminalJson {
    terminal_json(&terminal.qualified_id, &terminal.summary, headless)
}

fn placement_text(placement: TerminalPlacement) -> String {
    match placement {
        TerminalPlacement::Attached { placements } => format!("attached({placements})"),
        TerminalPlacement::Detached => "detached".to_owned(),
    }
}

fn dimensions_text(dimensions: Option<TerminalDimensions>) -> String {
    match dimensions {
        Some(dimensions) => format!("{}x{}", dimensions.columns, dimensions.rows),
        None => "-".to_owned(),
    }
}

fn sanitize_human_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() {
            out.extend(character.escape_default());
        } else {
            out.push(character);
        }
    }
    out
}

fn write_json<W: Write, T: Serialize>(out: &mut W, value: &T) -> io::Result<()> {
    serde_json::to_writer(&mut *out, value).map_err(io::Error::other)?;
    out.write_all(b"\n")
}

fn write_incomplete_line<E: Write>(err: &mut E, incomplete: DiscoveryIncomplete) {
    let _ = writeln!(err, "gevh: discovery incomplete: {incomplete}");
}

fn discover_for_cli(
    config: &CliConfig,
    err: &mut impl Write,
) -> Result<super::discovery::DiscoveryOutcome, i32> {
    config.discover().map_err(|error| {
        let _ = writeln!(err, "gevh: discovery failed: {error}");
        match error {
            DiscoveryError::Deadline => EXIT_TIMEOUT,
            DiscoveryError::Io(_)
            | DiscoveryError::InvalidRuntimeRoot(_)
            | DiscoveryError::TooManyEntries { .. } => EXIT_DISCOVERY,
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailureKind {
    Timeout,
    Busy,
    Reset,
    Unavailable,
    Request,
}

impl FailureKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Busy => "busy",
            Self::Reset => "connection_reset",
            Self::Unavailable => "unavailable",
            Self::Request => "request_failed",
        }
    }
}

fn io_is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

fn io_is_reset(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::NotConnected
    )
}

fn classify_client_error(error: &ClientError) -> FailureKind {
    match error {
        ClientError::Protocol(wire) | ClientError::Operation(wire)
            if wire.code == WireErrorCode::Busy =>
        {
            FailureKind::Busy
        }
        ClientError::Io(error) if io_is_timeout(error) => FailureKind::Timeout,
        ClientError::Io(error) if io_is_reset(error) => FailureKind::Reset,
        ClientError::Io(_) => FailureKind::Unavailable,
        ClientError::Protocol(_) | ClientError::Operation(_) => FailureKind::Request,
    }
}

struct InstanceFailure {
    instance_id: String,
    kind: FailureKind,
    message: String,
}

fn classify_list_error(error: &ClientError) -> FailureKind {
    classify_client_error(error)
}

fn client_error_detail(error: &ClientError, kind: FailureKind) -> String {
    match error {
        ClientError::Protocol(wire) | ClientError::Operation(wire)
            if wire.code.name() == kind.as_str() =>
        {
            wire.message.clone()
        }
        _ => error.to_string(),
    }
}

fn incomplete_exit(incomplete: DiscoveryIncomplete) -> i32 {
    match incomplete {
        DiscoveryIncomplete::Deadline { .. } => EXIT_TIMEOUT,
        DiscoveryIncomplete::Unavailable { .. } => EXIT_REQUEST,
    }
}

/// Shortest instance-id prefixes that distinguish every discovered live
/// instance, never shorter than the default eight characters.
fn instance_prefixes(live: &[DiscoveredInstance]) -> std::collections::HashMap<InstanceId, String> {
    use super::identity::MIN_INSTANCE_PREFIX_LEN;
    use std::collections::HashMap;

    let mut prefixes = HashMap::new();
    for (index, instance) in live.iter().enumerate() {
        let id = instance.instance_id();
        let text = id.as_str();
        let minimum = MIN_INSTANCE_PREFIX_LEN.min(text.len());
        let mut length = minimum;
        for (other_index, other) in live.iter().enumerate() {
            if other_index == index {
                continue;
            }
            let other_id = other.instance_id();
            let common = text
                .bytes()
                .zip(other_id.as_str().bytes())
                .take_while(|(left, right)| left == right)
                .count();
            if common >= length {
                length = (common + 1).min(text.len());
            }
        }
        length = length.max(minimum).min(text.len());
        prefixes
            .entry(id.clone())
            .or_insert_with(|| text[..length].to_owned());
    }
    prefixes
}

fn run_list<W: Write, E: Write>(config: &CliConfig, json: bool, out: &mut W, err: &mut E) -> i32 {
    let discovery = match discover_for_cli(config, err) {
        Ok(discovery) => discovery,
        Err(code) => return code,
    };
    let discovery_incomplete = discovery.incomplete;
    if let Some(incomplete) = discovery_incomplete {
        write_incomplete_line(err, incomplete);
    }
    let live = discovery.live;
    if live.is_empty() && discovery_incomplete.is_none() {
        if json {
            let output = ListJson {
                terminals: Vec::new(),
                incomplete: false,
                discovery_incomplete: None,
                failed_instances: Vec::new(),
                instances: Vec::new(),
            };
            if let Err(error) = write_json(out, &output) {
                let _ = writeln!(err, "gevh: cannot write output: {error}");
                return EXIT_REQUEST;
            }
        }
        let _ = writeln!(err, "gevh: no running gevh instances");
        return EXIT_NO_INSTANCES;
    }

    let aggregate_deadline = Instant::now()
        .checked_add(config.inventory_aggregate_timeout)
        .unwrap_or_else(Instant::now);
    let mut terminals = Vec::new();
    let mut failures = Vec::new();
    for instance in &live {
        let now = Instant::now();
        if now >= aggregate_deadline {
            failures.push(InstanceFailure {
                instance_id: instance.instance_id().to_string(),
                kind: FailureKind::Timeout,
                message: "aggregate inventory deadline exceeded".to_owned(),
            });
            continue;
        }
        let timeout = aggregate_deadline
            .saturating_duration_since(now)
            .min(config.inventory_instance_timeout);
        match request_list_status(instance, timeout) {
            Ok(list) => terminals.extend(list.terminals),
            Err(error) => {
                let kind = classify_list_error(&error);
                failures.push(InstanceFailure {
                    instance_id: instance.instance_id().to_string(),
                    kind,
                    message: client_error_detail(&error, kind),
                });
            }
        }
    }
    terminals.sort_by(|a, b| a.qualified_id.cmp(&b.qualified_id));
    for failure in &failures {
        let _ = writeln!(
            err,
            "gevh: instance {}: {}: {}",
            failure.instance_id,
            failure.kind.as_str(),
            failure.message
        );
    }

    let incomplete = discovery_incomplete.is_some() || !failures.is_empty();
    let headless_ids: std::collections::HashSet<InstanceId> = live
        .iter()
        .filter(|instance| instance.is_headless())
        .map(|instance| instance.instance_id().clone())
        .collect();
    let any_headless = !headless_ids.is_empty();
    let prefixes = if json {
        std::collections::HashMap::new()
    } else {
        instance_prefixes(&live)
    };
    if json {
        let output = ListJson {
            terminals: terminals
                .iter()
                .map(|terminal| {
                    remote_terminal_json(
                        terminal,
                        headless_ids.contains(terminal.qualified_id.instance_id()),
                    )
                })
                .collect::<Vec<_>>(),
            incomplete,
            discovery_incomplete: discovery_incomplete.map(Into::into),
            failed_instances: failures
                .iter()
                .map(|failure| FailedInstanceJson {
                    instance_id: failure.instance_id.clone(),
                    kind: failure.kind.as_str(),
                    message: failure.message.clone(),
                })
                .collect(),
            instances: if any_headless {
                live.iter()
                    .map(|instance| ListedInstanceJson {
                        instance_id: instance.instance_id().to_string(),
                        headless: instance.is_headless(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
    } else {
        for terminal in &terminals {
            let summary = &terminal.summary;
            let prefix = prefixes
                .get(terminal.qualified_id.instance_id())
                .map(String::as_str)
                .unwrap_or(terminal.qualified_id.instance_id().as_str());
            let headless = headless_ids.contains(terminal.qualified_id.instance_id());
            let marker = if headless { "\theadless" } else { "" };
            if let Err(error) = writeln!(
                out,
                "{}\t{}:{}\t{}\t{}\t{}{}",
                sanitize_human_field(&summary.title),
                prefix,
                summary.id,
                status_name(summary.status),
                dimensions_text(summary.dimensions),
                placement_text(summary.placement),
                marker
            ) {
                let _ = writeln!(err, "gevh: cannot write output: {error}");
                return EXIT_REQUEST;
            }
        }
    }

    let any_timeout = matches!(
        discovery_incomplete,
        Some(DiscoveryIncomplete::Deadline { .. })
    ) || failures
        .iter()
        .any(|failure| failure.kind == FailureKind::Timeout);
    let any_incomplete = discovery_incomplete.is_some() || !failures.is_empty();
    if terminals.is_empty() {
        if any_timeout {
            return EXIT_TIMEOUT;
        }
        if any_incomplete {
            return EXIT_REQUEST;
        }
        if !json && any_headless {
            for instance in &live {
                if instance.is_headless() {
                    if let Err(error) = writeln!(out, "headless\t{}", instance.instance_id()) {
                        let _ = writeln!(err, "gevh: cannot write output: {error}");
                        return EXIT_REQUEST;
                    }
                }
            }
        }
        let _ = writeln!(err, "gevh: no terminals");
        return EXIT_NO_TERMINALS;
    }
    if any_timeout {
        EXIT_TIMEOUT
    } else if any_incomplete {
        EXIT_REQUEST
    } else {
        EXIT_OK
    }
}

fn wire_failure_exit(error: &WireError) -> i32 {
    match error.code {
        WireErrorCode::UnavailableTerminal => EXIT_UNAVAILABLE,
        WireErrorCode::UnknownTerminal | WireErrorCode::InstanceMismatch => EXIT_STALE,
        WireErrorCode::ExitedTerminal | WireErrorCode::InputRejected => EXIT_INPUT_REJECTED,
        WireErrorCode::InvalidName
        | WireErrorCode::NameConflict
        | WireErrorCode::InvalidWorkingDirectory
        | WireErrorCode::InvalidGeometry => EXIT_USAGE,
        _ => EXIT_REQUEST,
    }
}

enum InstanceResolution<'a> {
    Resolved(&'a DiscoveredInstance),
    Ambiguous(Vec<&'a DiscoveredInstance>),
    IncompleteUnsafe(DiscoveryIncomplete),
    NotFound {
        incomplete: Option<DiscoveryIncomplete>,
    },
}

fn resolve_instance_prefix<'a>(
    live: &'a [DiscoveredInstance],
    prefix: &str,
    is_full_instance_id: bool,
    discovery_incomplete: Option<DiscoveryIncomplete>,
) -> InstanceResolution<'a> {
    let matches: Vec<&DiscoveredInstance> = live
        .iter()
        .filter(|instance| instance.instance_id().as_str().starts_with(prefix))
        .collect();
    match matches.len() {
        0 => InstanceResolution::NotFound {
            incomplete: discovery_incomplete,
        },
        1 => {
            if let Some(incomplete) = discovery_incomplete.filter(|_| !is_full_instance_id) {
                InstanceResolution::IncompleteUnsafe(incomplete)
            } else {
                InstanceResolution::Resolved(matches[0])
            }
        }
        _ => InstanceResolution::Ambiguous(matches),
    }
}

fn resolve_terminal_instance<'a>(
    live: &'a [DiscoveredInstance],
    target: &TerminalReference,
    discovery_incomplete: Option<DiscoveryIncomplete>,
) -> InstanceResolution<'a> {
    resolve_instance_prefix(
        live,
        target.instance_prefix(),
        target.is_full_instance_id(),
        discovery_incomplete,
    )
}

fn write_instance_resolution_error(
    err: &mut impl Write,
    label: &str,
    prefix: &str,
    resolution: InstanceResolution<'_>,
) -> i32 {
    match resolution {
        InstanceResolution::Resolved(_) => unreachable!("resolved instance has no error"),
        InstanceResolution::Ambiguous(matches) => {
            let ids = matches
                .iter()
                .map(|instance| instance.instance_id().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                err,
                "gevh: instance prefix `{prefix}` is ambiguous; matches {} running instances ({ids})",
                matches.len()
            );
            EXIT_USAGE
        }
        InstanceResolution::IncompleteUnsafe(incomplete) => {
            let _ = writeln!(
                err,
                "gevh: terminal {label} cannot be resolved safely while discovery is incomplete ({incomplete}); uniqueness cannot be established"
            );
            incomplete_exit(incomplete)
        }
        InstanceResolution::NotFound {
            incomplete: Some(DiscoveryIncomplete::Deadline { .. }),
        } => {
            let _ = writeln!(
                err,
                "gevh: terminal {label} could not be resolved before the discovery deadline"
            );
            EXIT_TIMEOUT
        }
        InstanceResolution::NotFound {
            incomplete: Some(incomplete),
        } => {
            let _ = writeln!(
                err,
                "gevh: terminal {label} could not be resolved because discovery was incomplete ({incomplete})"
            );
            incomplete_exit(incomplete)
        }
        InstanceResolution::NotFound { incomplete: None } => {
            let _ = writeln!(
                err,
                "gevh: terminal {label} references a stale or unknown gevh instance"
            );
            EXIT_STALE
        }
    }
}

fn resolve_qualified_name(
    instance: &DiscoveredInstance,
    name: &str,
    config: &CliConfig,
) -> Result<QualifiedTerminalId, (i32, String)> {
    let list = request_list(instance, config.inventory_instance_timeout).map_err(|error| {
        let kind = classify_client_error(&error);
        let detail = client_error_detail(&error, kind);
        if kind == FailureKind::Timeout {
            (
                EXIT_TIMEOUT,
                format!(
                    "terminal name `{name}` cannot be resolved safely because inventory is incomplete (timeout): {detail}"
                ),
            )
        } else {
            (
                EXIT_REQUEST,
                format!(
                    "terminal name `{name}` cannot be resolved because inventory request failed ({}): {detail}",
                    kind.as_str()
                ),
            )
        }
    })?;
    let mut matches: Vec<QualifiedTerminalId> = list
        .terminals
        .into_iter()
        .filter(|terminal| terminal.summary.title == name)
        .map(|terminal| terminal.qualified_id)
        .collect();
    match matches.len() {
        0 => Err((
            EXIT_STALE,
            format!(
                "terminal name `{name}` does not exist in instance {}",
                instance.instance_id()
            ),
        )),
        1 => Ok(matches.remove(0)),
        _ => {
            let ids = matches
                .iter()
                .map(QualifiedTerminalId::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            Err((
                EXIT_USAGE,
                format!(
                    "terminal name `{name}` is ambiguous in instance {}; matches {} terminals ({ids})",
                    instance.instance_id(),
                    matches.len()
                ),
            ))
        }
    }
}

struct ResolvedTarget {
    instance: DiscoveredInstance,
    target: QualifiedTerminalId,
    discovery_incomplete: Option<DiscoveryIncomplete>,
}

fn resolve_terminal_selector<E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    err: &mut E,
) -> Result<ResolvedTarget, i32> {
    let discovery = discover_for_cli(config, err)?;
    let discovery_incomplete = discovery.incomplete;
    if let Some(incomplete) = discovery_incomplete {
        write_incomplete_line(err, incomplete);
    }
    resolve_terminal_in(config, selector, &discovery.live, discovery_incomplete, err)
}

fn resolve_terminal_in<E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    live: &[DiscoveredInstance],
    discovery_incomplete: Option<DiscoveryIncomplete>,
    err: &mut E,
) -> Result<ResolvedTarget, i32> {
    if discovery_incomplete.is_none() && live.is_empty() {
        let _ = writeln!(err, "gevh: no running gevh instances");
        return Err(EXIT_NO_INSTANCES);
    }
    match selector {
        TerminalSelector::Id(target) => {
            let instance = match resolve_terminal_instance(live, target, discovery_incomplete) {
                InstanceResolution::Resolved(instance) => instance,
                other => {
                    return Err(write_instance_resolution_error(
                        err,
                        &target.to_string(),
                        target.instance_prefix(),
                        other,
                    ))
                }
            };
            let qualified = target.resolve(instance.instance_id());
            Ok(ResolvedTarget {
                instance: instance.clone(),
                target: qualified,
                discovery_incomplete,
            })
        }
        TerminalSelector::Name {
            instance_prefix: Some(prefix),
            name,
        } => {
            let is_full = prefix.len() == super::identity::INSTANCE_ID_LEN;
            let instance =
                match resolve_instance_prefix(live, prefix, is_full, discovery_incomplete) {
                    InstanceResolution::Resolved(instance) => instance,
                    other => {
                        return Err(write_instance_resolution_error(
                            err,
                            &selector.to_string(),
                            prefix,
                            other,
                        ))
                    }
                };
            match resolve_qualified_name(instance, name, config) {
                Ok(target) => Ok(ResolvedTarget {
                    instance: instance.clone(),
                    target,
                    discovery_incomplete,
                }),
                Err((code, message)) => {
                    let _ = writeln!(err, "gevh: {message}");
                    Err(code)
                }
            }
        }
        TerminalSelector::Name {
            instance_prefix: None,
            name,
        } => {
            if let Some(incomplete) = discovery_incomplete {
                let _ = writeln!(
                    err,
                    "gevh: terminal name `{name}` cannot be resolved safely while discovery is incomplete ({incomplete}); uniqueness cannot be established"
                );
                return Err(incomplete_exit(incomplete));
            }
            let aggregate_deadline = Instant::now()
                .checked_add(config.inventory_aggregate_timeout)
                .unwrap_or_else(Instant::now);
            let mut matches: Vec<(usize, QualifiedTerminalId)> = Vec::new();
            let mut failures = Vec::new();
            for (index, instance) in live.iter().enumerate() {
                let now = Instant::now();
                if now >= aggregate_deadline {
                    failures.push(InstanceFailure {
                        instance_id: instance.instance_id().to_string(),
                        kind: FailureKind::Timeout,
                        message: "aggregate inventory deadline exceeded".to_owned(),
                    });
                    continue;
                }
                let timeout = aggregate_deadline
                    .saturating_duration_since(now)
                    .min(config.inventory_instance_timeout);
                match request_list(instance, timeout) {
                    Ok(list) => {
                        for terminal in list.terminals {
                            if terminal.summary.title == *name {
                                matches.push((index, terminal.qualified_id));
                            }
                        }
                    }
                    Err(error) => {
                        let kind = classify_list_error(&error);
                        failures.push(InstanceFailure {
                            instance_id: instance.instance_id().to_string(),
                            kind,
                            message: client_error_detail(&error, kind),
                        });
                    }
                }
            }
            for failure in &failures {
                let _ = writeln!(
                    err,
                    "gevh: instance {}: {}: {}",
                    failure.instance_id,
                    failure.kind.as_str(),
                    failure.message
                );
            }
            if !failures.is_empty() {
                let _ = writeln!(
                    err,
                    "gevh: terminal name `{name}` cannot be resolved safely because inventory is incomplete; uniqueness cannot be established"
                );
                return Err(
                    if failures
                        .iter()
                        .any(|failure| failure.kind == FailureKind::Timeout)
                    {
                        EXIT_TIMEOUT
                    } else {
                        EXIT_REQUEST
                    },
                );
            }
            match matches.len() {
                0 => {
                    let _ = writeln!(err, "gevh: terminal name `{name}` does not exist");
                    Err(EXIT_STALE)
                }
                1 => {
                    let (index, target) = &matches[0];
                    Ok(ResolvedTarget {
                        instance: live[*index].clone(),
                        target: target.clone(),
                        discovery_incomplete,
                    })
                }
                _ => {
                    let ids = matches
                        .iter()
                        .map(|(_, target)| target.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let _ = writeln!(
                        err,
                        "gevh: terminal name `{name}` is ambiguous; matches {} terminals ({ids}); use <instance_prefix>:<name>",
                        matches.len()
                    );
                    Err(EXIT_USAGE)
                }
            }
        }
    }
}

fn sleep_wait(wait: Duration) {
    if !wait.is_zero() {
        std::thread::sleep(wait);
    }
}

struct CaptureRequest<'a> {
    config: &'a CliConfig,
    json: bool,
    discovery_incomplete: Option<DiscoveryIncomplete>,
    after_confirmed_input: bool,
}

fn capture_resolved<W: Write, E: Write>(
    instance: &DiscoveredInstance,
    target: &QualifiedTerminalId,
    request: CaptureRequest<'_>,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let CaptureRequest {
        config,
        json,
        discovery_incomplete,
        after_confirmed_input,
    } = request;
    match request_capture(instance, target, config.capture_timeout) {
        Ok(capture) => write_capture(capture, json, discovery_incomplete, out, err),
        Err(error) => {
            let kind = classify_client_error(&error);
            let detail = client_error_detail(&error, kind);
            if after_confirmed_input {
                let _ = writeln!(
                    err,
                    "gevh: input to terminal {target} was confirmed, but delayed capture failed: {}: {detail}",
                    kind.as_str()
                );
            } else {
                let _ = writeln!(
                    err,
                    "gevh: cannot capture terminal {target}: {}: {detail}",
                    kind.as_str()
                );
            }
            match &error {
                ClientError::Io(_) if kind == FailureKind::Timeout => EXIT_TIMEOUT,
                ClientError::Io(_) => EXIT_REQUEST,
                ClientError::Operation(wire) => wire_failure_exit(wire),
                ClientError::Protocol(wire) => wire_failure_exit(wire),
            }
        }
    }
}

fn run_capture<W: Write, E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    wait: Option<Duration>,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let resolved = match resolve_terminal_selector(config, selector, err) {
        Ok(resolved) => resolved,
        Err(code) => return code,
    };
    if let Some(wait) = wait {
        sleep_wait(wait);
    }
    capture_resolved(
        &resolved.instance,
        &resolved.target,
        CaptureRequest {
            config,
            json,
            discovery_incomplete: resolved.discovery_incomplete,
            after_confirmed_input: false,
        },
        out,
        err,
    )
}

const SERVER_STOP_SETTLE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Serialize)]
struct StoppedJson {
    instance_id: String,
}

fn write_stopped_receipt<W: Write, E: Write>(
    stopped: &RemoteServerStopped,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    if json {
        let output = StoppedJson {
            instance_id: stopped.instance_id.to_string(),
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
        return EXIT_OK;
    }
    if let Err(error) = writeln!(out, "{}", stopped.instance_id) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    EXIT_OK
}

fn wait_for_descriptor_removal(instance: &DiscoveredInstance, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match super::discovery::read_instance_descriptor(instance.directory()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
            Err(_) => return true,
            Ok(_) => {}
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn run_server_stop<W: Write, E: Write>(
    config: &CliConfig,
    selector: Option<&str>,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let discovery = match discover_for_cli(config, err) {
        Ok(discovery) => discovery,
        Err(code) => return code,
    };
    let discovery_incomplete = discovery.incomplete;
    if let Some(incomplete) = discovery_incomplete {
        write_incomplete_line(err, incomplete);
    }
    let instance = match selector {
        None => {
            if discovery.live.is_empty() {
                if let Some(incomplete) = discovery_incomplete {
                    let _ = writeln!(
                        err,
                        "gevh: no running gevh instance could be confirmed because discovery was incomplete ({incomplete})"
                    );
                    return incomplete_exit(incomplete);
                }
                let _ = writeln!(err, "gevh: no running gevh instances");
                return EXIT_NO_INSTANCES;
            }
            if discovery.live.len() > 1 {
                let ids = discovery
                    .live
                    .iter()
                    .map(|instance| instance.instance_id().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(
                    err,
                    "gevh: terminal server stop is ambiguous; matches {} running instances ({ids})",
                    discovery.live.len()
                );
                return EXIT_USAGE;
            }
            if let Some(incomplete) = discovery_incomplete {
                let _ = writeln!(
                    err,
                    "gevh: terminal server stop cannot target an instance safely while discovery is incomplete ({incomplete}); uniqueness cannot be established"
                );
                return incomplete_exit(incomplete);
            }
            discovery.live[0].clone()
        }
        Some(selector) if is_instance_selector_text(selector) => {
            let is_full = selector.len() == super::identity::INSTANCE_ID_LEN;
            match resolve_instance_prefix(&discovery.live, selector, is_full, discovery_incomplete)
            {
                InstanceResolution::Resolved(instance) => instance.clone(),
                other => {
                    return write_instance_resolution_error(err, "server stop", selector, other)
                }
            }
        }
        Some(selector) => {
            let terminal_selector = match TerminalSelector::parse(selector) {
                Ok(selector) => selector,
                Err(_) => {
                    let _ = writeln!(
                        err,
                        "gevh: invalid selector `{selector}` for `terminal server stop`"
                    );
                    return EXIT_USAGE;
                }
            };
            match resolve_terminal_selector(config, &terminal_selector, err) {
                Ok(resolved) => resolved.instance,
                Err(code) => return code,
            }
        }
    };
    match request_stop(&instance, config.capture_timeout) {
        Ok(stopped) => {
            if !wait_for_descriptor_removal(&instance, SERVER_STOP_SETTLE_TIMEOUT) {
                let _ = writeln!(
                    err,
                    "gevh: stopped instance {} but its IPC descriptor was not removed before the deadline",
                    stopped.instance_id
                );
                return EXIT_TIMEOUT;
            }
            write_stopped_receipt(&stopped, json, out, err)
        }
        Err(error) => {
            let kind = classify_client_error(&error);
            let detail = client_error_detail(&error, kind);
            match &error {
                ClientError::Operation(wire) | ClientError::Protocol(wire) => {
                    let _ = writeln!(
                        err,
                        "gevh: cannot stop server {}: {}: {}",
                        instance.instance_id(),
                        wire.code.name(),
                        wire.message
                    );
                    wire_failure_exit(wire)
                }
                ClientError::Io(_) => {
                    let code = if kind == FailureKind::Timeout {
                        EXIT_TIMEOUT
                    } else {
                        EXIT_REQUEST
                    };
                    let _ = writeln!(
                        err,
                        "gevh: cannot stop server {}: {}: {detail}",
                        instance.instance_id(),
                        kind.as_str()
                    );
                    code
                }
            }
        }
    }
}

pub(super) mod events_interrupt {
    use super::{AtomicBool, Once, Ordering};

    static REQUESTED: AtomicBool = AtomicBool::new(false);
    static INSTALLED: Once = Once::new();

    pub(in crate::ipc) fn install() {
        INSTALLED.call_once(platform::install);
    }

    pub(in crate::ipc) fn requested() -> bool {
        REQUESTED.load(Ordering::SeqCst)
    }

    #[cfg(unix)]
    mod platform {
        use super::REQUESTED;
        use std::os::raw::c_int;
        use std::sync::atomic::Ordering;

        extern "C" fn handle(_signal: c_int) {
            REQUESTED.store(true, Ordering::SeqCst);
        }

        extern "C" {
            fn signal(signal: c_int, handler: usize) -> usize;
        }

        pub(super) fn install() {
            // SIGINT (2) and SIGTERM (15) on Unix.
            unsafe {
                signal(2, handle as *const () as usize);
                signal(15, handle as *const () as usize);
            }
        }
    }

    #[cfg(windows)]
    mod platform {
        use super::REQUESTED;
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::System::Console::{
            SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT,
        };

        unsafe extern "system" fn handle(event: u32) -> i32 {
            if event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT {
                REQUESTED.store(true, Ordering::SeqCst);
                1
            } else {
                0
            }
        }

        pub(super) fn install() {
            unsafe {
                let _ = SetConsoleCtrlHandler(Some(handle), 1);
            }
        }
    }

    #[cfg(not(any(unix, windows)))]
    mod platform {
        pub(super) fn install() {}
    }
}

fn resolve_subscription_instance<E: Write>(
    config: &CliConfig,
    instance_prefix: Option<&str>,
    command: &str,
    err: &mut E,
) -> Result<DiscoveredInstance, i32> {
    let discovery = discover_for_cli(config, err)?;
    let discovery_incomplete = discovery.incomplete;
    if let Some(incomplete) = discovery_incomplete {
        write_incomplete_line(err, incomplete);
    }
    if command != "events" && discovery.live.is_empty() && discovery_incomplete.is_none() {
        let _ = writeln!(err, "gevh: no running gevh instances");
        return Err(EXIT_NO_INSTANCES);
    }
    if let Some(prefix) = instance_prefix {
        let is_full = prefix.len() == super::identity::INSTANCE_ID_LEN;
        match resolve_instance_prefix(&discovery.live, prefix, is_full, discovery_incomplete) {
            InstanceResolution::Resolved(instance) => Ok(instance.clone()),
            other => Err(write_instance_resolution_error(err, command, prefix, other)),
        }
    } else {
        let label = if command == "attach" {
            command.to_owned()
        } else {
            format!("terminal {command}")
        };
        if discovery.live.is_empty() {
            if let Some(incomplete) = discovery_incomplete {
                let _ = writeln!(
                    err,
                    "gevh: no running gevh instance could be confirmed because discovery was incomplete ({incomplete})"
                );
                return Err(incomplete_exit(incomplete));
            }
            let _ = writeln!(err, "gevh: no running gevh instances");
            return Err(EXIT_NO_INSTANCES);
        }
        if discovery.live.len() > 1 {
            let ids = discovery
                .live
                .iter()
                .map(|instance| instance.instance_id().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                err,
                "gevh: {label} is ambiguous; matches {} running instances ({ids}); use --instance <prefix>",
                discovery.live.len()
            );
            return Err(EXIT_USAGE);
        }
        if let Some(incomplete) = discovery_incomplete {
            let _ = writeln!(
                err,
                "gevh: {label} cannot target an instance safely while discovery is incomplete ({incomplete}); uniqueness cannot be established"
            );
            return Err(incomplete_exit(incomplete));
        }
        Ok(discovery.live[0].clone())
    }
}

fn run_events<W: Write, E: Write>(
    config: &CliConfig,
    instance_prefix: Option<&str>,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let instance = match resolve_subscription_instance(config, instance_prefix, "events", err) {
        Ok(instance) => instance,
        Err(code) => return code,
    };
    run_subscription(&instance, None, config.capture_timeout, out, err)
}

fn run_frames<W: Write, E: Write>(
    config: &CliConfig,
    terminal: &TerminalSelector,
    instance_prefix: Option<&str>,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let (instance, target) =
        match resolve_screen_target(config, terminal, instance_prefix, "frames", err) {
            Ok(target) => target,
            Err(code) => return code,
        };
    run_subscription(&instance, Some(&target), config.capture_timeout, out, err)
}

fn resolve_screen_target(
    config: &CliConfig,
    terminal: &TerminalSelector,
    instance_prefix: Option<&str>,
    command: &str,
    err: &mut impl Write,
) -> Result<(DiscoveredInstance, QualifiedTerminalId), i32> {
    let instance = resolve_subscription_instance(config, instance_prefix, command, err)?;
    let resolved =
        resolve_terminal_in(config, terminal, std::slice::from_ref(&instance), None, err)?;
    Ok((instance, resolved.target))
}

const ATTACH_HELP: &str = "\
Usage: gevh attach [--instance <prefix>]
       gevh attach <selector> [--instance <prefix>]

Open the fullscreen workspace of a running headless instance, or supply a
selector to open a single running terminal. Attach sends keyboard, mouse and
paste input. A workspace accepts one viewer, and the latest resize sets its
size. Press Ctrl+] to detach and leave the workspace running at that size.
Attach never starts an instance. Headless settings, shortcuts and layout load
from persisted stores, and changes made while attached persist.
";

fn resolve_workspace_instance(
    config: &CliConfig,
    prefix: Option<&str>,
    err: &mut impl Write,
) -> Result<DiscoveredInstance, i32> {
    let discovery = discover_for_cli(config, err)?;
    if let Some(incomplete) = discovery.incomplete {
        write_incomplete_line(err, incomplete);
        return Err(incomplete_exit(incomplete));
    }
    let headless: Vec<_> = discovery
        .live
        .iter()
        .filter(|instance| instance.is_headless())
        .collect();
    if let Some(prefix) = prefix.filter(|_| !discovery.live.is_empty()) {
        match resolve_instance_prefix(&discovery.live, prefix, false, None) {
            InstanceResolution::Resolved(instance) if instance.is_headless() => {
                return Ok(instance.clone())
            }
            InstanceResolution::Resolved(instance) => {
                let _ = writeln!(
                    err,
                    "gevh: workspace attach needs a headless instance; {} runs a TUI",
                    instance.instance_id()
                );
                return Err(EXIT_USAGE);
            }
            InstanceResolution::NotFound { .. } if headless.is_empty() => {}
            other => {
                return Err(write_instance_resolution_error(
                    err, "attach", prefix, other,
                ))
            }
        }
    }
    match headless.as_slice() {
        [] => {
            let _ = writeln!(
                err,
                "gevh: workspace attach needs a running headless instance"
            );
            Err(EXIT_NO_INSTANCES)
        }
        [instance] => Ok((*instance).clone()),
        _ => {
            let ids = headless
                .iter()
                .map(|instance| instance.instance_id().as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                err,
                "gevh: workspace attach matches multiple headless instances ({ids}); use --instance <prefix>"
            );
            Err(EXIT_USAGE)
        }
    }
}

pub fn run_attach_cli(args: &[OsString]) -> i32 {
    run_attach_cli_with(
        args,
        &CliConfig::default(),
        &mut io::stdout(),
        &mut io::stderr(),
    )
}

pub(crate) fn run_attach_cli_with(
    args: &[OsString],
    config: &CliConfig,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    let (terminal, prefix) = match parse_subscription_args(args, "attach") {
        Ok(Some(args)) => (args.terminal, args.instance),
        Ok(None) => {
            return if out.write_all(ATTACH_HELP.as_bytes()).is_ok() {
                EXIT_OK
            } else {
                EXIT_REQUEST
            }
        }
        Err(error) => {
            let _ = writeln!(err, "gevh: {error}");
            return EXIT_USAGE;
        }
    };
    let Some(terminal) = terminal else {
        let instance = match resolve_workspace_instance(config, prefix.as_deref(), err) {
            Ok(instance) => instance,
            Err(code) => return code,
        };
        return report_attach_outcome(
            super::workspace::view::run(&instance, config.capture_timeout, err),
            instance.instance_id(),
            err,
        );
    };
    let (instance, target) =
        match resolve_screen_target(config, &terminal, prefix.as_deref(), "attach", err) {
            Ok(target) => target,
            Err(code) => return code,
        };
    let mut connection = match AttachConnection::connect(&instance, &target, config.capture_timeout)
    {
        Ok(connection) => connection,
        Err(error) => {
            let _ = writeln!(err, "gevh: cannot attach to {target}: {error}");
            return if let Some(wire) = error.wire_error() {
                wire_failure_exit(wire)
            } else if classify_client_error(&error) == FailureKind::Timeout {
                EXIT_TIMEOUT
            } else {
                EXIT_REQUEST
            };
        }
    };
    report_attach_outcome(
        attach::view::run(&mut connection, err),
        instance.instance_id(),
        err,
    )
}

pub(crate) fn report_attach_outcome(
    outcome: Result<Option<AttachEnd>, ClientError>,
    instance: &InstanceId,
    err: &mut impl Write,
) -> i32 {
    match outcome {
        Ok(None) => EXIT_OK,
        Ok(Some(AttachEnd::Exited { code, signal })) => {
            let _ = writeln!(
                err,
                "gevh: terminal exited with code {code}{}",
                signal.map_or_else(String::new, |signal| format!(" (signal {signal})"))
            );
            EXIT_OK
        }
        Ok(Some(AttachEnd::Stopping)) => {
            let _ = writeln!(err, "gevh: server stopping");
            EXIT_OK
        }
        Ok(Some(AttachEnd::Detached)) => EXIT_OK,
        Ok(Some(AttachEnd::Error(error))) | Err(error) => {
            if matches!(&error, ClientError::Io(error) if io_is_reset(error)) {
                let _ = writeln!(
                    err,
                    "gevh: attach connection to instance {instance} closed unexpectedly"
                );
                return EXIT_UNAVAILABLE;
            }
            let _ = writeln!(err, "gevh: attach: {error}");
            error.wire_error().map_or(EXIT_REQUEST, wire_failure_exit)
        }
    }
}

fn write_ndjson(out: &mut impl Write, body: &[u8]) -> io::Result<()> {
    out.write_all(body)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn run_subscription(
    instance: &DiscoveredInstance,
    terminal: Option<&QualifiedTerminalId>,
    timeout: Duration,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    events_interrupt::install();
    let subscribe_result = match terminal {
        Some(terminal) => subscribe_frames(instance, terminal, timeout),
        None => subscribe_events(instance, timeout),
    };
    if events_interrupt::requested() {
        return EXIT_OK;
    }
    let subscription = match subscribe_result {
        Ok(subscription) => subscription,
        Err(error) => {
            let kind = classify_client_error(&error);
            let detail = client_error_detail(&error, kind);
            return match &error {
                ClientError::Protocol(wire) | ClientError::Operation(wire) => {
                    let _ = writeln!(
                        err,
                        "gevh: cannot subscribe to instance {}: {}: {}",
                        instance.instance_id(),
                        wire.code.name(),
                        wire.message
                    );
                    wire_failure_exit(wire)
                }
                ClientError::Io(_) => {
                    let code = if kind == FailureKind::Timeout {
                        EXIT_TIMEOUT
                    } else {
                        EXIT_REQUEST
                    };
                    let _ = writeln!(
                        err,
                        "gevh: cannot subscribe to instance {}: {}: {detail}",
                        instance.instance_id(),
                        kind.as_str()
                    );
                    code
                }
            };
        }
    };
    let (stream, instance_id, first_body) = subscription.into_parts();
    if let Err(error) = write_ndjson(out, &first_body) {
        stream.cancel();
        if error.kind() == io::ErrorKind::BrokenPipe {
            return EXIT_OK;
        }
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    // Slow stdout applies backpressure to the socket and keeps at most one
    // complete message here in addition to the reader's current message.
    let (tx, rx) = mpsc::sync_channel(1);
    let reader_stream = Arc::clone(&stream);
    let reader_instance = instance_id.clone();
    let screen = terminal.is_some();
    let read_message = if screen {
        read_frame_stream
    } else {
        read_event_stream
    };
    let reader = std::thread::spawn(move || {
        let wait = Duration::from_secs(24 * 60 * 60);
        loop {
            let message = read_message(&reader_stream, &reader_instance, wait);
            let last = !matches!(message, EventStreamRead::Event { .. });
            if tx.send(message).is_err() || last {
                break;
            }
        }
        reader_stream.cancel();
    });
    let mut lagged_dropped: Option<u64> = None;
    let code = loop {
        if events_interrupt::requested() {
            break EXIT_OK;
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(EventStreamRead::Event { event_type, body }) => {
                if let Err(error) = write_ndjson(out, &body) {
                    if error.kind() == io::ErrorKind::BrokenPipe {
                        break EXIT_OK;
                    }
                    let _ = writeln!(err, "gevh: cannot write output: {error}");
                    break EXIT_REQUEST;
                }
                if event_type == "server_stopping" || (screen && event_type == "terminal_exited") {
                    break EXIT_OK;
                }
                if !screen && event_type == "lagged" {
                    lagged_dropped = serde_json::from_slice::<serde_json::Value>(&body)
                        .ok()
                        .and_then(|value| value.get("dropped").and_then(serde_json::Value::as_u64));
                }
            }
            Ok(EventStreamRead::Error(error)) => match &error {
                ClientError::Io(io_error) if io_is_reset(io_error) => break EXIT_UNAVAILABLE,
                ClientError::Protocol(wire) | ClientError::Operation(wire) if screen => {
                    let _ = writeln!(
                        err,
                        "gevh: frame stream failed: {}: {}",
                        wire.code.name(),
                        wire.message
                    );
                    break wire_failure_exit(wire);
                }
                _ => {
                    let kind = if screen { "frame" } else { "event" };
                    let _ = writeln!(err, "gevh: {kind} stream failed: {error}");
                    break EXIT_REQUEST;
                }
            },
            Ok(EventStreamRead::Closed) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                break EXIT_UNAVAILABLE
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        }
    };
    drop(rx);
    stream.cancel();
    let _ = reader.join();
    if events_interrupt::requested() {
        return EXIT_OK;
    }
    if code != EXIT_UNAVAILABLE {
        return code;
    }
    if let Some(dropped) = lagged_dropped {
        let _ = writeln!(
            err,
            "gevh: event subscription to instance {instance_id} was disconnected after lagging (dropped {dropped} events)"
        );
        return EXIT_UNAVAILABLE;
    }
    if screen {
        let _ = writeln!(err, "gevh: frame subscription to instance {instance_id} closed without a terminal_exited or server_stopping notice");
    } else {
        let _ = writeln!(
            err,
            "gevh: instance {instance_id} stopped without a server_stopping event"
        );
    }
    EXIT_UNAVAILABLE
}

#[derive(Serialize)]
struct CreatedJson {
    instance_id: String,
    id: String,
    name: String,
}

fn write_created_receipt<W: Write, E: Write>(
    remote: &RemoteTerminalCreated,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    if json {
        let output = CreatedJson {
            instance_id: remote.instance_id.to_string(),
            id: remote.qualified_id.to_string(),
            name: remote.name.clone(),
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
        return EXIT_OK;
    }
    if let Err(error) = writeln!(
        out,
        "{}\t{}",
        remote.qualified_id,
        sanitize_human_field(&remote.name)
    ) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    EXIT_OK
}

fn auto_start_timeout(config: &CliConfig) -> Duration {
    #[cfg(not(test))]
    let _ = config;
    #[cfg(test)]
    if let Some(timeout) = config.auto_start_timeout {
        return timeout;
    }
    AUTO_START_TIMEOUT
}

fn auto_start_lock_timeout(config: &CliConfig) -> Duration {
    #[cfg(not(test))]
    let _ = config;
    #[cfg(test)]
    if let Some(timeout) = config.auto_start_lock_timeout {
        return timeout;
    }
    AUTO_START_LOCK_TIMEOUT
}

fn configured_runtime_root(config: &CliConfig) -> PathBuf {
    let root = match &config.runtime_root {
        Some(root) => root.clone(),
        None => crate::temp::runtime_root(),
    };
    std::path::absolute(&root).unwrap_or(root)
}

fn open_autostart_lock(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        match crate::ipc::create_owned_file_new(path, true, true) {
            Ok(file) => return Ok(file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

struct AutoStartLock {
    _file: File,
}

impl AutoStartLock {
    fn acquire(path: &Path, timeout: Duration) -> io::Result<Self> {
        let file = open_autostart_lock(path)?;
        let deadline = Instant::now()
            .checked_add(timeout)
            .unwrap_or_else(Instant::now);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("timed out waiting for auto-start lock {}", path.display()),
                        ));
                    }
                    let sleep = AUTO_START_LOCK_RETRY.min(deadline.saturating_duration_since(now));
                    std::thread::sleep(sleep);
                }
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
    }
}

fn open_headless_log(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(windows)]
mod windows_spawn {
    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::mem::{size_of, size_of_val};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{
        CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
        InitializeProcThreadAttributeList, TerminateProcess, UpdateProcThreadAttribute,
        WaitForSingleObject, CREATE_NO_WINDOW, DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT,
        LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    pub(super) struct WindowsChild {
        handle: HANDLE,
        pid: u32,
    }

    impl WindowsChild {
        pub(super) fn id(&self) -> u32 {
            self.pid
        }

        pub(super) fn try_wait(&mut self) -> io::Result<Option<String>> {
            let result = unsafe { WaitForSingleObject(self.handle, 0) };
            if result == WAIT_TIMEOUT {
                return Ok(None);
            }
            if result != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            let mut code = 0u32;
            if unsafe { GetExitCodeProcess(self.handle, &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(format!("exit code {code}")))
        }

        pub(super) fn kill(&mut self) -> io::Result<()> {
            if unsafe { TerminateProcess(self.handle, 1) } == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(5) || self.try_wait()?.is_none() {
                    return Err(error);
                }
            }
            Ok(())
        }
    }

    impl Drop for WindowsChild {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }

    struct AttributeList {
        storage: Vec<usize>,
    }

    impl AttributeList {
        fn new(handles: &[HANDLE]) -> io::Result<Self> {
            let mut size = 0usize;
            unsafe {
                InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            }
            if size == 0 {
                return Err(io::Error::last_os_error());
            }
            let words = size.div_ceil(size_of::<usize>());
            let mut storage = vec![0usize; words];
            let pointer = storage.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if unsafe { InitializeProcThreadAttributeList(pointer, 1, 0, &mut size) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let list = Self { storage };
            let updated = unsafe {
                UpdateProcThreadAttribute(
                    list.as_ptr(),
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr() as *const c_void,
                    size_of_val(handles),
                    null_mut(),
                    null(),
                )
            };
            if updated == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(list)
        }

        fn as_ptr(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            self.storage.as_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
        }
    }

    impl Drop for AttributeList {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(
                    self.storage.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
                );
            }
        }
    }

    pub(super) fn spawn(exe: &Path, cwd: &Path, log: &File) -> io::Result<WindowsChild> {
        let nul = OpenOptions::new().read(true).open(r"\\.\NUL")?;
        let err_log = log.try_clone()?;
        let handles = [
            nul.as_raw_handle() as HANDLE,
            log.as_raw_handle() as HANDLE,
            err_log.as_raw_handle() as HANDLE,
        ];
        for handle in handles {
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let attributes = AttributeList::new(&handles)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = attributes.as_ptr();

        let exe_wide: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut command_line: Vec<u16> = Vec::new();
        command_line.push(b'"' as u16);
        command_line.extend(exe.as_os_str().encode_wide());
        command_line.push(b'"' as u16);
        command_line.push(b' ' as u16);
        command_line.extend("--headless".encode_utf16());
        command_line.push(0);
        let cwd_wide: Vec<u16> = cwd.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut info = PROCESS_INFORMATION::default();
        let created = unsafe {
            CreateProcessW(
                exe_wide.as_ptr(),
                command_line.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_NO_WINDOW | DETACHED_PROCESS | EXTENDED_STARTUPINFO_PRESENT,
                null(),
                cwd_wide.as_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            CloseHandle(info.hThread);
        }
        Ok(WindowsChild {
            handle: info.hProcess,
            pid: info.dwProcessId,
        })
    }
}

enum ServerProcess {
    #[cfg(unix)]
    Child(Child),
    #[cfg(windows)]
    Child(windows_spawn::WindowsChild),
    #[cfg(test)]
    Test(Box<dyn TestAutoStartProcess>),
}

impl ServerProcess {
    fn id(&self) -> u32 {
        match self {
            #[cfg(unix)]
            Self::Child(child) => child.id(),
            #[cfg(windows)]
            Self::Child(child) => child.id(),
            #[cfg(test)]
            Self::Test(process) => process.id(),
        }
    }

    fn try_wait(&mut self) -> io::Result<Option<String>> {
        match self {
            #[cfg(unix)]
            Self::Child(child) => child
                .try_wait()
                .map(|status| status.map(|status| status.to_string())),
            #[cfg(windows)]
            Self::Child(child) => child.try_wait(),
            #[cfg(test)]
            Self::Test(process) => process.try_wait(),
        }
    }

    fn kill(&mut self) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Self::Child(child) => child.kill(),
            #[cfg(windows)]
            Self::Child(child) => child.kill(),
            #[cfg(test)]
            Self::Test(process) => process.kill(),
        }
    }
}

fn spawn_detached_headless(
    config: &CliConfig,
    root: &Path,
    log_path: &Path,
) -> io::Result<ServerProcess> {
    let mut log = open_headless_log(log_path)?;
    let _ = root;
    #[cfg(not(test))]
    let _ = config;
    let header = format!(
        "gevh: auto-starting headless server (client pid {})\n",
        std::process::id()
    );
    log.write_all(header.as_bytes())?;
    #[cfg(test)]
    if let Some(hook) = &config.auto_start_spawn {
        let result = hook.0(root, log_path);
        if let Err(error) = &result {
            let _ = writeln!(log, "gevh: auto-start spawn failed: {error}");
        }
        return result.map(ServerProcess::Test);
    }
    let exe = std::env::current_exe()?;
    let cwd = std::env::current_dir()?;
    #[cfg(windows)]
    let result = windows_spawn::spawn(&exe, &cwd, &log).map(ServerProcess::Child);
    #[cfg(unix)]
    let result = {
        use std::os::unix::process::CommandExt;
        let stdout = log.try_clone()?;
        let stderr = log.try_clone()?;
        let mut command = Command::new(&exe);
        command.arg("--headless");
        command.current_dir(cwd);
        command.stdin(Stdio::null());
        command.stdout(Stdio::from(stdout));
        command.stderr(Stdio::from(stderr));
        unsafe {
            command.pre_exec(|| {
                if setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn().map(ServerProcess::Child)
    };
    match result {
        Ok(child) => Ok(child),
        Err(error) => {
            let _ = writeln!(log, "gevh: auto-start spawn failed: {error}");
            Err(error)
        }
    }
}

fn wait_for_process_exit(process: &mut ServerProcess, timeout: Duration) -> bool {
    let deadline = Instant::now()
        .checked_add(timeout)
        .unwrap_or_else(Instant::now);
    loop {
        match process.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(_) => {}
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10).min(deadline.saturating_duration_since(now)));
    }
}

fn terminate_spawned_process(process: &mut ServerProcess) {
    let _ = process.kill();
    let _ = wait_for_process_exit(process, AUTO_START_KILL_WAIT);
}

fn write_auto_start_timeout_error<E: Write>(
    process: &mut ServerProcess,
    pid: u32,
    timeout: Duration,
    log_path: &Path,
    last_incomplete: Option<DiscoveryIncomplete>,
    last_discovery_error: Option<&str>,
    err: &mut E,
) -> i32 {
    let mut detail = String::new();
    if let Some(incomplete) = last_incomplete {
        detail.push_str(&format!("; discovery remained incomplete: {incomplete}"));
    }
    if let Some(error) = last_discovery_error {
        detail.push_str(&format!("; last discovery error: {error}"));
    }
    if let Ok(Some(status)) = process.try_wait() {
        let _ = writeln!(
            err,
            "gevh: auto-started headless server (pid {pid}) exited during startup ({status}){detail}; log: {}",
            log_path.display()
        );
        return EXIT_REQUEST;
    }
    let kill_result = process.kill();
    let exited_after_kill =
        kill_result.is_ok() && wait_for_process_exit(process, AUTO_START_KILL_WAIT);
    if exited_after_kill {
        let _ = writeln!(
            err,
            "gevh: auto-started headless server (pid {pid}) did not become ready within {:.1}s and was terminated{detail}; log: {}",
            timeout.as_secs_f64(),
            log_path.display()
        );
        return EXIT_TIMEOUT;
    }
    match process.try_wait() {
        Ok(Some(status)) => {
            let _ = writeln!(
                err,
                "gevh: auto-started headless server (pid {pid}) exited during startup ({status}){detail}; log: {}",
                log_path.display()
            );
            EXIT_REQUEST
        }
        Ok(None) => {
            let kill_detail = match kill_result {
                Ok(()) => String::new(),
                Err(error) => format!("; termination failed: {error}"),
            };
            let _ = writeln!(
                err,
                "gevh: auto-started headless server (pid {pid}) did not become ready within {:.1}s and is still running unresponsive{kill_detail}{detail}; log: {}",
                timeout.as_secs_f64(),
                log_path.display()
            );
            EXIT_TIMEOUT
        }
        Err(error) => {
            let _ = writeln!(
                err,
                "gevh: auto-started headless server (pid {pid}) did not become ready within {:.1}s and its process state could not be confirmed ({error}){detail}; log: {}",
                timeout.as_secs_f64(),
                log_path.display()
            );
            EXIT_TIMEOUT
        }
    }
}

fn wait_for_auto_started_server<E: Write>(
    config: &CliConfig,
    root: &Path,
    log_path: &Path,
    process: &mut ServerProcess,
    label: &str,
    err: &mut E,
) -> Result<DiscoveredInstance, i32> {
    let timeout = auto_start_timeout(config);
    let deadline = Instant::now()
        .checked_add(timeout)
        .unwrap_or_else(Instant::now);
    let pid = process.id();
    let mut last_incomplete = None;
    let mut last_discovery_error: Option<String> = None;
    loop {
        match process.try_wait() {
            Ok(Some(status)) => {
                let _ = writeln!(
                    err,
                    "gevh: auto-started headless server (pid {pid}) exited during startup ({status}); log: {}",
                    log_path.display()
                );
                return Err(EXIT_REQUEST);
            }
            Ok(None) => {}
            Err(error) => {
                terminate_spawned_process(process);
                let _ = writeln!(
                    err,
                    "gevh: cannot monitor auto-started headless server (pid {pid}): {error}; log: {}",
                    log_path.display()
                );
                return Err(EXIT_REQUEST);
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(write_auto_start_timeout_error(
                process,
                pid,
                timeout,
                log_path,
                last_incomplete,
                last_discovery_error.as_deref(),
                err,
            ));
        }
        let remaining = deadline.saturating_duration_since(now);
        let probe_timeout = config.discovery_timeout.min(remaining);
        match discover_instances_in(root, probe_timeout) {
            Ok(outcome) => {
                last_incomplete = outcome.incomplete;
                if outcome.incomplete.is_none() {
                    if let Some(instance) = outcome
                        .live
                        .iter()
                        .find(|instance| instance.descriptor().pid == pid)
                    {
                        if outcome.live.len() > 1 {
                            write_auto_start_ambiguous_error(&outcome.live, label, err);
                            terminate_spawned_process(process);
                            return Err(EXIT_USAGE);
                        }
                        match process.try_wait() {
                            Ok(Some(status)) => {
                                let _ = writeln!(
                                    err,
                                    "gevh: auto-started headless server (pid {pid}) exited during startup ({status}); log: {}",
                                    log_path.display()
                                );
                                return Err(EXIT_REQUEST);
                            }
                            Ok(None) => return Ok(instance.clone()),
                            Err(error) => {
                                terminate_spawned_process(process);
                                let _ = writeln!(
                                    err,
                                    "gevh: cannot monitor auto-started headless server (pid {pid}): {error}; log: {}",
                                    log_path.display()
                                );
                                return Err(EXIT_REQUEST);
                            }
                        }
                    }
                }
            }
            Err(DiscoveryError::Deadline) => {}
            Err(error) => last_discovery_error = Some(error.to_string()),
        }
        let now = Instant::now();
        if now >= deadline {
            continue;
        }
        let sleep = AUTO_START_POLL.min(deadline.saturating_duration_since(now));
        std::thread::sleep(sleep);
    }
}

fn write_auto_start_ambiguous_error<E: Write>(
    live: &[DiscoveredInstance],
    label: &str,
    err: &mut E,
) {
    let ids = live
        .iter()
        .map(|instance| instance.instance_id().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let _ = writeln!(
        err,
        "gevh: {label} is ambiguous; matches {} running instances ({ids})",
        live.len()
    );
}

fn write_new_ambiguous_error<E: Write>(live: &[DiscoveredInstance], err: &mut E) {
    write_auto_start_ambiguous_error(live, "terminal new", err);
}

fn auto_start_headless<E: Write>(
    config: &CliConfig,
    label: &str,
    err: &mut E,
) -> Result<(DiscoveredInstance, bool), i32> {
    let root = configured_runtime_root(config);
    if let Err(error) = super::server::prepare_runtime_root(&root) {
        let _ = writeln!(
            err,
            "gevh: cannot auto-start headless server: cannot prepare runtime root {}: {error}",
            root.display()
        );
        return Err(EXIT_DISCOVERY);
    }
    let lock_path = root.join(AUTO_START_LOCK_FILE);
    let _lock = match AutoStartLock::acquire(&lock_path, auto_start_lock_timeout(config)) {
        Ok(lock) => lock,
        Err(error) => {
            let _ = writeln!(
                err,
                "gevh: cannot auto-start headless server: cannot acquire lock {}: {error}",
                lock_path.display()
            );
            return Err(if error.kind() == io::ErrorKind::TimedOut {
                EXIT_TIMEOUT
            } else {
                EXIT_REQUEST
            });
        }
    };
    let discovery = discover_for_cli(config, err)?;
    if let Some(incomplete) = discovery.incomplete {
        write_incomplete_line(err, incomplete);
    }
    if discovery.live.len() > 1 {
        write_new_ambiguous_error(&discovery.live, err);
        return Err(EXIT_USAGE);
    }
    if let Some(incomplete) = discovery.incomplete {
        if discovery.live.is_empty() {
            let _ = writeln!(
                err,
                "gevh: no running gevh instance could be confirmed because discovery was incomplete ({incomplete})"
            );
        } else {
            let _ = writeln!(
                err,
                "gevh: terminal new cannot target an instance safely while discovery is incomplete ({incomplete}); uniqueness cannot be established"
            );
        }
        return Err(incomplete_exit(incomplete));
    }
    if let Some(instance) = discovery.live.first() {
        return Ok((instance.clone(), false));
    }
    let log_path = root.join(HEADLESS_LOG_FILE);
    let mut process = match spawn_detached_headless(config, &root, &log_path) {
        Ok(process) => process,
        Err(error) => {
            let _ = writeln!(
                err,
                "gevh: cannot auto-start headless server: spawn failed: {error}; log: {}",
                log_path.display()
            );
            return Err(EXIT_REQUEST);
        }
    };
    let instance = wait_for_auto_started_server(config, &root, &log_path, &mut process, label, err)?;
    drop(process);
    Ok((instance, true))
}

pub(crate) fn ensure_default_workspace_server<E: Write>(
    config: &CliConfig,
    err: &mut E,
) -> Result<DiscoveredInstance, i32> {
    let (instance, spawned) = auto_start_headless(config, "gevh", err)?;
    if spawned {
        let log_path = configured_runtime_root(config).join(HEADLESS_LOG_FILE);
        let _ = writeln!(
            err,
            "gevh: auto-started headless server {} (log: {})",
            instance.instance_id(),
            log_path.display()
        );
    }
    Ok(instance)
}

/// Launch the default persistent workspace: ensure a headless server exists
/// (auto-starting one with the shared auto-start mechanism when absent), then
/// attach its workspace viewer.
pub fn run_default_workspace() -> i32 {
    let config = CliConfig::default();
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let instance = match ensure_default_workspace_server(&config, &mut err) {
        Ok(instance) => instance,
        Err(code) => return code,
    };
    let outcome = super::workspace::view::run(&instance, config.capture_timeout, &mut err);
    let code = report_attach_outcome(outcome, instance.instance_id(), &mut err);
    let _ = err.flush();
    code
}

#[allow(clippy::too_many_arguments)]
fn run_new<W: Write, E: Write>(
    config: &CliConfig,
    name: Option<String>,
    cwd: Option<PathBuf>,
    columns: u16,
    rows: u16,
    argv: Vec<String>,
    auto_start: bool,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let discovery = match discover_for_cli(config, err) {
        Ok(discovery) => discovery,
        Err(code) => return code,
    };
    let discovery_incomplete = discovery.incomplete;
    if let Some(incomplete) = discovery_incomplete {
        write_incomplete_line(err, incomplete);
    }
    let auto_started_instance = if discovery.live.is_empty() {
        if let Some(incomplete) = discovery_incomplete {
            let _ = writeln!(
                err,
                "gevh: no running gevh instance could be confirmed because discovery was incomplete ({incomplete})"
            );
            return incomplete_exit(incomplete);
        }
        if !auto_start {
            let _ = writeln!(err, "gevh: no running gevh instances");
            return EXIT_NO_INSTANCES;
        }
        match auto_start_headless(config, "terminal new", err) {
            Ok((instance, spawned)) => {
                if spawned {
                    let log_path = configured_runtime_root(config).join(HEADLESS_LOG_FILE);
                    let _ = writeln!(
                        err,
                        "gevh: auto-started headless server {} (log: {})",
                        instance.instance_id(),
                        log_path.display()
                    );
                }
                Some(instance)
            }
            Err(code) => return code,
        }
    } else {
        None
    };
    let live: &[DiscoveredInstance] = match auto_started_instance.as_ref() {
        Some(instance) => std::slice::from_ref(instance),
        None => &discovery.live,
    };
    if live.len() > 1 {
        write_new_ambiguous_error(live, err);
        return EXIT_USAGE;
    }
    if let Some(incomplete) = discovery_incomplete {
        let _ = writeln!(
            err,
            "gevh: terminal new cannot target an instance safely while discovery is incomplete ({incomplete}); uniqueness cannot be established"
        );
        return incomplete_exit(incomplete);
    }
    let instance = &live[0];
    let options = TerminalCreateOptions {
        name,
        working_directory: cwd,
        columns,
        rows,
        argv,
    };
    match request_new_terminal(instance, &options, config.capture_timeout) {
        Ok(created) => write_created_receipt(&created, json, out, err),
        Err(error) => {
            let kind = classify_client_error(&error);
            let detail = client_error_detail(&error, kind);
            match &error {
                ClientError::Operation(wire) | ClientError::Protocol(wire) => {
                    let _ = writeln!(
                        err,
                        "gevh: cannot create terminal: {}: {}",
                        wire.code.name(),
                        wire.message
                    );
                    wire_failure_exit(wire)
                }
                ClientError::Io(_) => {
                    let code = if kind == FailureKind::Timeout {
                        EXIT_TIMEOUT
                    } else {
                        EXIT_REQUEST
                    };
                    let _ = writeln!(
                        err,
                        "gevh: cannot create terminal: {}: {detail}",
                        kind.as_str()
                    );
                    code
                }
            }
        }
    }
}

#[derive(Serialize)]
struct KilledJson {
    instance_id: String,
    id: String,
}

fn write_killed_receipt<W: Write, E: Write>(
    remote: &RemoteTerminalKilled,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    if json {
        let output = KilledJson {
            instance_id: remote.instance_id.to_string(),
            id: remote.qualified_id.to_string(),
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
        return EXIT_OK;
    }
    if let Err(error) = writeln!(out, "{}", remote.qualified_id) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    EXIT_OK
}

fn run_kill<W: Write, E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let resolved = match resolve_terminal_selector(config, selector, err) {
        Ok(resolved) => resolved,
        Err(code) => return code,
    };
    match request_kill(&resolved.instance, &resolved.target, config.capture_timeout) {
        Ok(killed) => write_killed_receipt(&killed, json, out, err),
        Err(error) => {
            let kind = classify_client_error(&error);
            let detail = client_error_detail(&error, kind);
            match &error {
                ClientError::Operation(wire) | ClientError::Protocol(wire) => {
                    let _ = writeln!(
                        err,
                        "gevh: cannot kill terminal {}: {}: {}",
                        resolved.target,
                        wire.code.name(),
                        wire.message
                    );
                    wire_failure_exit(wire)
                }
                ClientError::Io(_) => {
                    let code = if kind == FailureKind::Timeout {
                        EXIT_TIMEOUT
                    } else {
                        EXIT_REQUEST
                    };
                    let _ = writeln!(
                        err,
                        "gevh: cannot kill terminal {}: {}: {detail}",
                        resolved.target,
                        kind.as_str()
                    );
                    code
                }
            }
        }
    }
}

#[derive(Serialize)]
struct ResizedJson {
    instance_id: String,
    id: String,
    selector: String,
    previous: DimensionsJson,
    dimensions: DimensionsJson,
    #[serde(rename = "new")]
    new_dimensions: DimensionsJson,
}

fn dimensions_json(dimensions: TerminalDimensions) -> DimensionsJson {
    DimensionsJson {
        columns: dimensions.columns,
        rows: dimensions.rows,
    }
}

fn write_resized_receipt<W: Write, E: Write>(
    remote: &RemoteTerminalResized,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    if json {
        let output = ResizedJson {
            instance_id: remote.instance_id.to_string(),
            id: remote.qualified_id.to_string(),
            selector: remote.qualified_id.to_string(),
            previous: dimensions_json(remote.previous),
            dimensions: dimensions_json(remote.dimensions),
            new_dimensions: dimensions_json(remote.dimensions),
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
        return EXIT_OK;
    }
    if let Err(error) = writeln!(
        out,
        "{}\t{}x{}\t{}x{}",
        remote.qualified_id,
        remote.previous.columns,
        remote.previous.rows,
        remote.dimensions.columns,
        remote.dimensions.rows
    ) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    EXIT_OK
}

fn run_resize<W: Write, E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    columns: u16,
    rows: u16,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let resolved = match resolve_terminal_selector(config, selector, err) {
        Ok(resolved) => resolved,
        Err(code) => return code,
    };
    match request_resize(
        &resolved.instance,
        &resolved.target,
        columns,
        rows,
        config.capture_timeout,
    ) {
        Ok(resized) => write_resized_receipt(&resized, json, out, err),
        Err(error) => {
            let kind = classify_client_error(&error);
            let detail = client_error_detail(&error, kind);
            match &error {
                ClientError::Operation(wire) | ClientError::Protocol(wire) => {
                    let _ = writeln!(
                        err,
                        "gevh: cannot resize terminal {}: {}: {}",
                        resolved.target,
                        wire.code.name(),
                        wire.message
                    );
                    wire_failure_exit(wire)
                }
                ClientError::Io(_) => {
                    let code = if kind == FailureKind::Timeout {
                        EXIT_TIMEOUT
                    } else {
                        EXIT_REQUEST
                    };
                    let _ = writeln!(
                        err,
                        "gevh: cannot resize terminal {}: {}: {detail}",
                        resolved.target,
                        kind.as_str()
                    );
                    code
                }
            }
        }
    }
}

fn recording_state_name(state: TerminalRecordingState) -> &'static str {
    match state {
        TerminalRecordingState::Active => "active",
        TerminalRecordingState::Complete => "complete",
        TerminalRecordingState::Incomplete => "incomplete",
        TerminalRecordingState::Failed => "failed",
        TerminalRecordingState::Disabled => "disabled",
        TerminalRecordingState::Missing => "missing",
    }
}

#[derive(Serialize)]
struct TranscriptRecordJson {
    seq: u64,
    timestamp: String,
    timestamp_unix_ms: u64,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    columns: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rows: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dropped_events: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dropped_bytes: Option<u64>,
}

#[derive(Serialize)]
struct TranscriptJson {
    instance_id: String,
    id: String,
    recording_id: String,
    path: String,
    state: &'static str,
    complete: bool,
    truncated: bool,
    total_lines: usize,
    shown_lines: usize,
    records: Vec<TranscriptRecordJson>,
}

fn run_transcript<W: Write, E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    tail: usize,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let resolved = match resolve_terminal_selector(config, selector, err) {
        Ok(resolved) => resolved,
        Err(code) => return code,
    };
    let recording =
        match request_recording(&resolved.instance, &resolved.target, config.capture_timeout) {
            Ok(recording) => recording,
            Err(error) => {
                let kind = classify_client_error(&error);
                let detail = client_error_detail(&error, kind);
                match &error {
                    ClientError::Operation(wire) | ClientError::Protocol(wire) => {
                        let _ = writeln!(
                            err,
                            "gevh: cannot read recording metadata for terminal {}: {}: {}",
                            resolved.target,
                            wire.code.name(),
                            wire.message
                        );
                        return wire_failure_exit(wire);
                    }
                    ClientError::Io(_) => {
                        let code = if kind == FailureKind::Timeout {
                            EXIT_TIMEOUT
                        } else {
                            EXIT_REQUEST
                        };
                        let _ = writeln!(
                            err,
                            "gevh: cannot read recording metadata for terminal {}: {}: {detail}",
                            resolved.target,
                            kind.as_str()
                        );
                        return code;
                    }
                }
            }
        };
    match recording.state {
        TerminalRecordingState::Missing => {
            let _ = writeln!(
                err,
                "gevh: terminal {selector} ({}) has no recording file",
                resolved.target
            );
            return EXIT_RECORDING_MISSING;
        }
        TerminalRecordingState::Disabled => {
            let _ = writeln!(
                err,
                "gevh: terminal {selector} ({}) recording is disabled (input and output capture are off)",
                resolved.target
            );
            return EXIT_RECORDING_DISABLED;
        }
        TerminalRecordingState::Failed => {
            let _ = writeln!(
                err,
                "gevh: terminal {selector} ({}) recording failed; no usable transcript",
                resolved.target
            );
            return EXIT_RECORDING_FAILED;
        }
        TerminalRecordingState::Active
        | TerminalRecordingState::Complete
        | TerminalRecordingState::Incomplete => {}
    }
    let Some(path) = recording.path.clone() else {
        let _ = writeln!(
            err,
            "gevh: terminal {selector} ({}) has no recording file path",
            resolved.target
        );
        return EXIT_RECORDING_MISSING;
    };
    let Some(recording_id) = recording.recording_id.clone() else {
        let _ = writeln!(
            err,
            "gevh: terminal {selector} ({}) has no recording id",
            resolved.target
        );
        return EXIT_RECORDING_MISSING;
    };
    let rendered = match read_recording(&path, tail) {
        Ok(rendered) => rendered,
        Err(TranscriptError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            let _ = writeln!(
                err,
                "gevh: terminal {selector} ({}) recording file is missing: {}",
                resolved.target,
                path.display()
            );
            return EXIT_RECORDING_MISSING;
        }
        Err(error) => {
            let _ = writeln!(
                err,
                "gevh: cannot read recording {} for terminal {}: {error}",
                path.display(),
                resolved.target
            );
            return EXIT_REQUEST;
        }
    };
    let complete = rendered
        .end_complete
        .unwrap_or(recording.state == TerminalRecordingState::Complete);
    if json {
        let output = TranscriptJson {
            instance_id: recording.instance_id.to_string(),
            id: recording.qualified_id.to_string(),
            recording_id,
            path: path.to_string_lossy().into_owned(),
            state: recording_state_name(recording.state),
            complete,
            truncated: rendered.truncated,
            total_lines: rendered.total_lines,
            shown_lines: rendered.shown_lines,
            records: rendered
                .records
                .into_iter()
                .map(|record| TranscriptRecordJson {
                    seq: record.seq,
                    timestamp: timestamp_rfc3339(record.timestamp_unix_ms),
                    timestamp_unix_ms: record.timestamp_unix_ms,
                    kind: record.kind,
                    origin: record.origin,
                    text: record.text,
                    columns: record.columns,
                    rows: record.rows,
                    dropped_events: record.dropped_events,
                    dropped_bytes: record.dropped_bytes,
                })
                .collect(),
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
        return EXIT_OK;
    }
    if let Err(error) = out.write_all(rendered.plain_output().as_bytes()) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    EXIT_OK
}

#[derive(Serialize)]
struct WaitExitJson {
    id: String,
    status: &'static str,
    exit_code: Option<u32>,
    exit_signal: Option<String>,
    exited_at: Option<String>,
    waited_ms: u64,
}

#[derive(Serialize)]
struct WaitMatchedJson {
    id: String,
    status: &'static str,
    pattern: String,
    waited_ms: u64,
}

fn wait_duration_text(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{}s", duration.as_secs_f64())
    }
}

fn write_wait_timeout<E: Write>(
    err: &mut E,
    selector: &TerminalSelector,
    timeout: Duration,
    pattern: Option<&str>,
) -> i32 {
    let pattern = pattern
        .map(|pattern| format!(" and pattern {pattern:?}"))
        .unwrap_or_default();
    let _ = writeln!(
        err,
        "gevh: wait timeout after {} for terminal `{selector}`{pattern}",
        wait_duration_text(timeout)
    );
    EXIT_TIMEOUT
}

/// Write the exit receipt on stdout. Returns the process exit code to use when
/// the caller is propagating the terminal's exit, or a write failure marker.
fn write_wait_exit_receipt<W: Write, E: Write>(
    target: &QualifiedTerminalId,
    exit: Option<&TerminalExit>,
    json: bool,
    waited_ms: u64,
    out: &mut W,
    err: &mut E,
) -> Result<i32, ()> {
    let process_code = match exit {
        Some(exit) => exit.effective_code() as i32,
        None => {
            let _ = writeln!(
                err,
                "gevh: terminal {target} exited but its exit code is unknown (server does not report structured exit status)"
            );
            EXIT_REQUEST
        }
    };
    if json {
        let output = WaitExitJson {
            id: target.to_string(),
            status: "exited",
            exit_code: exit.map(TerminalExit::effective_code),
            exit_signal: exit
                .and_then(|exit| exit.signal.as_ref())
                .map(|signal| signal.label()),
            exited_at: exit.map(|exit| exit.exited_at.clone()),
            waited_ms,
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return Err(());
        }
        return Ok(process_code);
    }
    let result = match exit {
        Some(exit) if exit.signal.is_some() => {
            let signal = exit
                .signal
                .as_ref()
                .map(|signal| sanitize_human_field(&signal.label()))
                .unwrap_or_default();
            writeln!(
                out,
                "{target}\texited\t{}\tsignal {signal}",
                exit.effective_code()
            )
        }
        Some(exit) => writeln!(out, "{target}\texited\t{}", exit.effective_code()),
        None => writeln!(out, "{target}\texited\tunknown"),
    };
    if let Err(error) = result {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return Err(());
    }
    Ok(process_code)
}

fn write_wait_match_receipt<W: Write, E: Write>(
    target: &QualifiedTerminalId,
    pattern: &str,
    json: bool,
    waited_ms: u64,
    out: &mut W,
    err: &mut E,
) -> Result<(), ()> {
    if json {
        let output = WaitMatchedJson {
            id: target.to_string(),
            status: "matched",
            pattern: pattern.to_owned(),
            waited_ms,
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return Err(());
        }
        return Ok(());
    }
    if let Err(error) = writeln!(out, "{target}\tmatched\t{}", sanitize_human_field(pattern)) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return Err(());
    }
    Ok(())
}

fn write_wait_request_error<E: Write>(
    err: &mut E,
    selector: &TerminalSelector,
    target: &QualifiedTerminalId,
    error: &ClientError,
) -> i32 {
    let kind = classify_client_error(error);
    let detail = client_error_detail(error, kind);
    match error {
        ClientError::Io(_) => {
            let _ = writeln!(
                err,
                "gevh: terminal {selector} ({target}) is unavailable while waiting: server stopped or request failed ({}): {detail}",
                kind.as_str()
            );
            EXIT_UNAVAILABLE
        }
        ClientError::Operation(wire) | ClientError::Protocol(wire) => match wire.code {
            WireErrorCode::UnknownTerminal | WireErrorCode::InstanceMismatch => {
                let _ = writeln!(
                    err,
                    "gevh: terminal {selector} ({target}) is stale while waiting: {}: {}",
                    wire.code.name(),
                    wire.message
                );
                EXIT_STALE
            }
            WireErrorCode::UnavailableTerminal => {
                let _ = writeln!(
                    err,
                    "gevh: terminal {selector} ({target}) is unavailable while waiting: {}",
                    wire.message
                );
                EXIT_UNAVAILABLE
            }
            _ => {
                let _ = writeln!(
                    err,
                    "gevh: cannot poll terminal {selector} ({target}) while waiting: {}: {}",
                    wire.code.name(),
                    wire.message
                );
                wire_failure_exit(wire)
            }
        },
    }
}

fn run_wait<W: Write, E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    pattern: Option<&str>,
    timeout: Duration,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let resolved = match resolve_terminal_selector(config, selector, err) {
        Ok(resolved) => resolved,
        Err(code) => return code,
    };
    let started = Instant::now();
    let deadline = started.checked_add(timeout);
    loop {
        if let Some(pattern) = pattern {
            match request_capture_status(
                &resolved.instance,
                &resolved.target,
                config.capture_timeout,
            ) {
                Ok(capture) => {
                    let screen = capture
                        .capture
                        .rows
                        .iter()
                        .map(|row| row.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if screen.contains(pattern) {
                        let waited_ms = started.elapsed().as_millis() as u64;
                        return match write_wait_match_receipt(
                            &resolved.target,
                            pattern,
                            json,
                            waited_ms,
                            out,
                            err,
                        ) {
                            Ok(()) => EXIT_OK,
                            Err(()) => EXIT_REQUEST,
                        };
                    }
                    match capture.capture.terminal.status {
                        TerminalStatus::Exited => {
                            let waited_ms = started.elapsed().as_millis() as u64;
                            let receipt = write_wait_exit_receipt(
                                &resolved.target,
                                capture.capture.terminal.exit.as_ref(),
                                json,
                                waited_ms,
                                out,
                                err,
                            );
                            let _ = writeln!(
                                err,
                                "gevh: terminal {selector} exited before pattern `{}` matched",
                                sanitize_human_field(pattern)
                            );
                            return match receipt {
                                Ok(_) => EXIT_STALE,
                                Err(()) => EXIT_REQUEST,
                            };
                        }
                        TerminalStatus::Unavailable => {
                            let _ = writeln!(
                                err,
                                "gevh: terminal {selector} ({}) is unavailable while waiting",
                                resolved.target
                            );
                            return EXIT_UNAVAILABLE;
                        }
                        TerminalStatus::Running => {}
                    }
                }
                Err(error) => {
                    return write_wait_request_error(err, selector, &resolved.target, &error);
                }
            }
        } else {
            match request_list_status(&resolved.instance, config.capture_timeout) {
                Ok(list) => {
                    let Some(terminal) = list
                        .terminals
                        .into_iter()
                        .find(|terminal| terminal.qualified_id == resolved.target)
                    else {
                        let _ = writeln!(
                            err,
                            "gevh: terminal {selector} ({}) is stale: it was dismissed or removed while waiting",
                            resolved.target
                        );
                        return EXIT_STALE;
                    };
                    match terminal.summary.status {
                        TerminalStatus::Exited => {
                            let waited_ms = started.elapsed().as_millis() as u64;
                            return match write_wait_exit_receipt(
                                &resolved.target,
                                terminal.summary.exit.as_ref(),
                                json,
                                waited_ms,
                                out,
                                err,
                            ) {
                                Ok(code) => code,
                                Err(()) => EXIT_REQUEST,
                            };
                        }
                        TerminalStatus::Unavailable => {
                            let _ = writeln!(
                                err,
                                "gevh: terminal {selector} ({}) is unavailable while waiting",
                                resolved.target
                            );
                            return EXIT_UNAVAILABLE;
                        }
                        TerminalStatus::Running => {}
                    }
                }
                Err(error) => {
                    return write_wait_request_error(err, selector, &resolved.target, &error);
                }
            }
        }
        let now = Instant::now();
        if let Some(deadline) = deadline {
            if now >= deadline {
                return write_wait_timeout(err, selector, timeout, pattern);
            }
            let sleep = WAIT_POLL_INTERVAL.min(deadline.saturating_duration_since(now));
            std::thread::sleep(sleep);
        } else {
            std::thread::sleep(WAIT_POLL_INTERVAL);
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum InputOutcomeJson {
    Confirmed {
        bytes: usize,
    },
    Rejected {
        reason: String,
    },
    Cancelled,
    Failed {
        written: usize,
        total: usize,
        reason: String,
    },
    Unknown {
        reason: String,
    },
}

impl From<&TerminalInputOutcome> for InputOutcomeJson {
    fn from(outcome: &TerminalInputOutcome) -> Self {
        match outcome {
            TerminalInputOutcome::Confirmed { bytes } => Self::Confirmed { bytes: *bytes },
            TerminalInputOutcome::Rejected { reason } => Self::Rejected {
                reason: reason.clone(),
            },
            TerminalInputOutcome::Cancelled => Self::Cancelled,
            TerminalInputOutcome::Failed {
                written,
                total,
                reason,
            } => Self::Failed {
                written: *written,
                total: *total,
                reason: reason.clone(),
            },
            TerminalInputOutcome::Unknown { reason } => Self::Unknown {
                reason: reason.clone(),
            },
        }
    }
}

#[derive(Serialize)]
struct InputJson {
    instance_id: String,
    id: String,
    outcome: InputOutcomeJson,
}

fn write_input_receipt<W: Write, E: Write>(
    remote: &RemoteTerminalInput,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    if !json {
        return EXIT_OK;
    }
    let output = InputJson {
        instance_id: remote.instance_id.to_string(),
        id: remote.qualified_id.to_string(),
        outcome: InputOutcomeJson::from(&remote.outcome),
    };
    if let Err(error) = write_json(out, &output) {
        let _ = writeln!(err, "gevh: cannot write output: {error}");
        return EXIT_REQUEST;
    }
    EXIT_OK
}

fn write_input_outcome_error<E: Write>(
    err: &mut E,
    target: &QualifiedTerminalId,
    outcome: &TerminalInputOutcome,
) -> i32 {
    match outcome {
        TerminalInputOutcome::Confirmed { .. } => EXIT_OK,
        TerminalInputOutcome::Rejected { reason } => {
            let _ = writeln!(err, "gevh: terminal {target} rejected input: {reason}");
            EXIT_INPUT_REJECTED
        }
        TerminalInputOutcome::Cancelled => {
            let _ = writeln!(
                err,
                "gevh: terminal {target} input was cancelled before delivery"
            );
            EXIT_INPUT_CANCELLED
        }
        TerminalInputOutcome::Failed {
            written,
            total,
            reason,
        } => {
            let _ = writeln!(
                err,
                "gevh: terminal {target} input delivery failed: {written} of {total} bytes delivered ({reason})"
            );
            EXIT_INPUT_FAILED
        }
        TerminalInputOutcome::Unknown { reason } => {
            let _ = writeln!(
                err,
                "gevh: terminal {target} input delivery outcome unknown (not retried): {reason}"
            );
            EXIT_INPUT_UNKNOWN
        }
    }
}

fn write_input_request_error<E: Write>(
    err: &mut E,
    target: &QualifiedTerminalId,
    error: &InputRequestError,
) -> i32 {
    if error.is_unknown() {
        let client = error.client_error();
        let kind = classify_client_error(client);
        let detail = client_error_detail(client, kind);
        let _ = writeln!(
            err,
            "gevh: terminal {target} input delivery outcome unknown (not retried): {}: {detail}",
            kind.as_str()
        );
        return EXIT_INPUT_UNKNOWN;
    }
    let client = error.client_error();
    if let Some(wire) = client.wire_error() {
        match wire.code {
            WireErrorCode::ExitedTerminal | WireErrorCode::InputRejected => {
                let _ = writeln!(
                    err,
                    "gevh: terminal {target} rejected input: {}",
                    wire.message
                );
                return EXIT_INPUT_REJECTED;
            }
            WireErrorCode::UnavailableTerminal => {
                let _ = writeln!(
                    err,
                    "gevh: cannot submit input to terminal {target}: unavailable_terminal: {}",
                    wire.message
                );
                return EXIT_UNAVAILABLE;
            }
            WireErrorCode::UnknownTerminal | WireErrorCode::InstanceMismatch => {
                let _ = writeln!(
                    err,
                    "gevh: cannot submit input to terminal {target}: stale: {}",
                    wire.message
                );
                return EXIT_STALE;
            }
            _ => {}
        }
    }
    let kind = classify_client_error(client);
    let detail = client_error_detail(client, kind);
    let _ = writeln!(
        err,
        "gevh: cannot submit input to terminal {target}: {}: {detail}",
        kind.as_str()
    );
    match client {
        ClientError::Io(_) if kind == FailureKind::Timeout => EXIT_TIMEOUT,
        ClientError::Io(_) => EXIT_REQUEST,
        ClientError::Operation(wire) | ClientError::Protocol(wire) => wire_failure_exit(wire),
    }
}

fn run_input<W: Write, E: Write>(
    config: &CliConfig,
    selector: &TerminalSelector,
    action: TerminalInputAction,
    wait: Option<Duration>,
    json: bool,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let resolved = match resolve_terminal_selector(config, selector, err) {
        Ok(resolved) => resolved,
        Err(code) => return code,
    };
    let receipt = match request_input(
        &resolved.instance,
        &resolved.target,
        action,
        config.capture_timeout,
    ) {
        Ok(receipt) => receipt,
        Err(error) => return write_input_request_error(err, &resolved.target, &error),
    };
    match &receipt.outcome {
        TerminalInputOutcome::Confirmed { .. } => {
            if let Some(wait) = wait {
                sleep_wait(wait);
                capture_resolved(
                    &resolved.instance,
                    &resolved.target,
                    CaptureRequest {
                        config,
                        json,
                        discovery_incomplete: resolved.discovery_incomplete,
                        after_confirmed_input: true,
                    },
                    out,
                    err,
                )
            } else {
                write_input_receipt(&receipt, json, out, err)
            }
        }
        outcome => write_input_outcome_error(err, &resolved.target, outcome),
    }
}

fn write_capture<W: Write, E: Write>(
    remote: RemoteTerminalCapture,
    json: bool,
    discovery_incomplete: Option<DiscoveryIncomplete>,
    out: &mut W,
    err: &mut E,
) -> i32 {
    if json {
        let capture = &remote.capture;
        let output = CaptureJson {
            instance_id: remote.instance_id.to_string(),
            id: remote.qualified_id.to_string(),
            terminal: capture_json_terminal(&remote.qualified_id, &remote.capture),
            cursor: CursorJson {
                column: capture.cursor.column,
                row: capture.cursor.row,
                visible: capture.cursor.visible,
            },
            alternate: capture.alternate,
            rows: capture
                .rows
                .iter()
                .map(|row| RowJson {
                    text: row.text.clone(),
                    wrapped: row.wrapped,
                })
                .collect(),
            discovery_incomplete: discovery_incomplete.map(Into::into),
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
        return EXIT_OK;
    }
    let rows: Vec<&str> = remote
        .capture
        .rows
        .iter()
        .map(|row| row.text.trim_end_matches([' ', '\t']))
        .collect();
    let start = rows
        .iter()
        .position(|row| !row.is_empty())
        .unwrap_or(rows.len());
    let end = rows
        .iter()
        .rposition(|row| !row.is_empty())
        .map(|index| index + 1)
        .unwrap_or(start);
    for row in &rows[start..end] {
        if let Err(error) = out
            .write_all(row.as_bytes())
            .and_then(|_| out.write_all(b"\n"))
        {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
    }
    EXIT_OK
}

fn capture_json_terminal(
    qualified: &QualifiedTerminalId,
    capture: &TerminalCapture,
) -> TerminalJson {
    terminal_json(qualified, &capture.terminal, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_instance(id: &str, endpoint: &str) -> DiscoveredInstance {
        let instance_id = InstanceId::parse(id).expect("valid test instance id");
        let descriptor = super::super::discovery::InstanceDescriptor {
            format: super::super::discovery::DESCRIPTOR_FORMAT.to_owned(),
            protocol_version: super::super::protocol::PROTOCOL_VERSION,
            instance_id,
            pid: 1,
            endpoint: endpoint.to_owned(),
            headless: false,
        };
        DiscoveredInstance::new(PathBuf::from("fake-runtime"), descriptor)
    }

    #[test]
    fn human_prefixes_extend_only_for_colliding_instances() {
        let single = vec![fake_instance("0123456789abcdef0123456789abcdef", "s")];
        let prefixes = instance_prefixes(&single);
        assert_eq!(prefixes[single[0].instance_id()], "01234567");
        let live = vec![
            fake_instance("0123456789abcdef0123456789abcdef", "a"),
            fake_instance("01234567ffffffffffffffffffffffff", "b"),
            fake_instance("fedcba9876543210fedcba9876543210", "c"),
        ];
        let prefixes = instance_prefixes(&live);
        assert_eq!(
            prefixes[live[0].instance_id()],
            "012345678",
            "collision extends past the shared eight characters"
        );
        assert_eq!(prefixes[live[1].instance_id()], "01234567f");
        assert_eq!(
            prefixes[live[2].instance_id()],
            "fedcba98",
            "unrelated instances keep the eight-character default"
        );

        let nested = vec![
            fake_instance("0123456789abcdef0123456789abcdef", "a"),
            fake_instance("01234567890bcdef0123456789abcdef", "b"),
        ];
        let prefixes = instance_prefixes(&nested);
        assert_eq!(prefixes[nested[0].instance_id()], "0123456789a");
        assert_eq!(prefixes[nested[1].instance_id()], "01234567890");
    }

    #[test]
    fn capture_reference_resolution_handles_full_unique_ambiguous_and_incomplete() {
        let id_a = "0123456789abcdef0123456789abcdef";
        let id_b = "01234567ffffffffffffffffffffffff";
        let id_c = "fedcba9876543210fedcba9876543210";
        let live = vec![
            fake_instance(id_a, "a"),
            fake_instance(id_b, "b"),
            fake_instance(id_c, "c"),
        ];
        let incomplete = Some(DiscoveryIncomplete::Deadline { unchecked: 1 });
        let resolve = |text: &str, incomplete| {
            resolve_terminal_instance(&live, &TerminalReference::parse(text).unwrap(), incomplete)
        };

        assert!(matches!(
            resolve("01234567:0", None),
            InstanceResolution::Ambiguous(matches) if matches.len() == 2
        ));
        assert!(matches!(
            resolve("012345678:0", None),
            InstanceResolution::Resolved(instance) if instance.instance_id().as_str() == id_a
        ));
        assert!(matches!(
            resolve("fedcba98:0", None),
            InstanceResolution::Resolved(instance) if instance.instance_id().as_str() == id_c
        ));
        assert!(matches!(
            resolve(&format!("{id_b}:0"), None),
            InstanceResolution::Resolved(instance) if instance.instance_id().as_str() == id_b
        ));
        assert!(matches!(
            resolve("fedcba98:0", incomplete),
            InstanceResolution::IncompleteUnsafe(DiscoveryIncomplete::Deadline { .. })
        ));
        assert!(matches!(
            resolve(&format!("{id_a}:0"), incomplete),
            InstanceResolution::Resolved(instance) if instance.instance_id().as_str() == id_a
        ));
        assert!(matches!(
            resolve("00000000:0", None),
            InstanceResolution::NotFound { incomplete: None }
        ));
        assert!(matches!(
            resolve("00000000:0", incomplete),
            InstanceResolution::NotFound {
                incomplete: Some(DiscoveryIncomplete::Deadline { .. })
            }
        ));
        assert!(TerminalReference::parse("0123456:0").is_err());
        assert!(TerminalReference::parse("01234567:00").is_err());
        assert!(TerminalReference::parse("12345678").is_err());
    }
    #[test]
    fn selector_parsing_accepts_names_and_preserves_qualified_id_forms() {
        assert_eq!(
            TerminalSelector::parse("bash-2").unwrap(),
            TerminalSelector::Name {
                instance_prefix: None,
                name: "bash-2".into()
            }
        );
        assert_eq!(
            TerminalSelector::parse("Build shell").unwrap(),
            TerminalSelector::Name {
                instance_prefix: None,
                name: "Build shell".into()
            }
        );
        assert_eq!(
            TerminalSelector::parse("01234567:bash-2").unwrap(),
            TerminalSelector::Name {
                instance_prefix: Some("01234567".into()),
                name: "bash-2".into()
            }
        );
        assert!(matches!(
            TerminalSelector::parse("01234567:7").unwrap(),
            TerminalSelector::Id(reference) if reference.shell_id() == crate::ShellId::parse_decimal("7").unwrap()
        ));
        assert!(matches!(
            TerminalSelector::parse("0123456789abcdef0123456789abcdef:7").unwrap(),
            TerminalSelector::Id(reference) if reference.is_full_instance_id()
        ));
        assert!(matches!(
            TerminalSelector::parse("12345"),
            Err(super::super::identity::TerminalSelectorError::BareNumericId(_))
        ));
        assert!(TerminalSelector::parse("0123456:7").is_err());
        assert!(TerminalSelector::parse("0123456:bash").is_err());
        assert!(TerminalSelector::parse("01234567:00").is_err());
        assert!(TerminalSelector::parse("01234567:").is_err());
        assert!(TerminalSelector::parse("01234567:a:b").is_err());
        assert!(TerminalSelector::parse("0123456789ABCDEF0123456789abcdef:7").is_err());
    }

    #[test]
    fn human_inventory_fields_escape_controls_and_transport_failures_are_distinct() {
        let sanitized = sanitize_human_field("Bad\tTab\nLine\u{1b}[31mName");
        assert!(!sanitized.chars().any(char::is_control), "{sanitized:?}");
        assert!(sanitized.contains("\\t"), "{sanitized:?}");
        assert!(sanitized.contains("\\n"), "{sanitized:?}");
        assert!(!sanitized.contains('\t'), "{sanitized:?}");
        assert!(!sanitized.contains('\u{1b}'), "{sanitized:?}");

        let busy = ClientError::Protocol(WireError::new(WireErrorCode::Busy, "busy"));
        assert_eq!(classify_client_error(&busy), FailureKind::Busy);
        assert_eq!(
            classify_client_error(&ClientError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "deadline"
            ))),
            FailureKind::Timeout
        );
        assert_eq!(
            classify_client_error(&ClientError::Io(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "reset"
            ))),
            FailureKind::Reset
        );
        assert_eq!(
            classify_client_error(&ClientError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                "missing endpoint"
            ))),
            FailureKind::Unavailable
        );
    }

    #[test]
    fn server_stop_parsing_is_strict_and_accepts_instance_or_terminal_selectors() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<OsString>>();
        assert_eq!(
            parse_terminal_command(&args(&["server", "stop"])).unwrap(),
            TerminalCommand::ServerStop {
                selector: None,
                json: false,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["server", "stop", "--json", "01234567"])).unwrap(),
            TerminalCommand::ServerStop {
                selector: Some("01234567".into()),
                json: true,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["server", "stop", "--", "smoke"])).unwrap(),
            TerminalCommand::ServerStop {
                selector: Some("smoke".into()),
                json: false,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["server", "--help"])).unwrap(),
            TerminalCommand::Help
        );
        for invalid in [
            vec!["server"],
            vec!["server", "bogus"],
            vec!["server", "stop", "--bad"],
            vec!["server", "stop", "--json", "--json"],
            vec!["server", "stop", "one", "two"],
            vec!["server", "stop", "0123456"],
            vec!["server", "stop", "01234567:"],
            vec!["server", "stop", "-bad"],
            vec!["server", "stop", ""],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "expected parse failure for {invalid:?}"
            );
        }
    }

    #[test]
    fn new_and_kill_parsing_is_strict_and_validates_fields() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<OsString>>();
        assert_eq!(
            parse_terminal_command(&args(&["new"])).unwrap(),
            TerminalCommand::New {
                name: None,
                cwd: None,
                columns: 160,
                rows: 48,
                argv: Vec::new(),
                auto_start: true,
                json: false,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&[
                "new",
                "--name=smoke",
                "--cwd",
                "work dir",
                "--cols=120",
                "--rows",
                "40",
                "--json",
                "--",
                "prog",
                "--name",
                "literal",
                "--help",
            ]))
            .unwrap(),
            TerminalCommand::New {
                name: Some("smoke".into()),
                cwd: Some(PathBuf::from("work dir")),
                columns: 120,
                rows: 40,
                argv: vec![
                    "prog".into(),
                    "--name".into(),
                    "literal".into(),
                    "--help".into()
                ],
                auto_start: true,
                json: true,
            }
        );
        assert!(parse_terminal_command(&args(&[
            "new", "--name", "trimmed", "--cols", "1024", "--rows", "2048"
        ]))
        .is_ok());
        assert_eq!(
            parse_terminal_command(&args(&["kill", "smoke", "--json"])).unwrap(),
            TerminalCommand::Kill {
                terminal: TerminalSelector::parse("smoke").unwrap(),
                json: true,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["kill", "--json", "smoke"])).unwrap(),
            TerminalCommand::Kill {
                terminal: TerminalSelector::parse("smoke").unwrap(),
                json: true,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["new", "--no-auto-start"])).unwrap(),
            TerminalCommand::New {
                name: None,
                cwd: None,
                columns: 160,
                rows: 48,
                argv: Vec::new(),
                auto_start: false,
                json: false,
            }
        );
        for invalid in [
            vec!["new", "--no-auto-start", "--no-auto-start"],
            vec!["new", "--no-auto-start=true"],
            vec!["new", "--name"],
            vec!["new", "--name", "one", "--name=two"],
            vec!["new", "--name", ""],
            vec!["new", "--name", "bad:name"],
            vec!["new", "--name", "123"],
            vec!["new", "--name", "-dash"],
            vec!["new", "--name", "--json"],
            vec!["new", "--cwd"],
            vec!["new", "--cwd="],
            vec!["new", "--cwd", "one", "--cwd", "two"],
            vec!["new", "--cwd", "--json"],
            vec!["new", "--cols", "0"],
            vec!["new", "--cols", "4097"],
            vec!["new", "--cols", "abc"],
            vec!["new", "--cols"],
            vec!["new", "--cols=120", "--cols", "130"],
            vec!["new", "--rows", "0"],
            vec!["new", "--rows", "2049"],
            vec!["new", "--rows"],
            vec!["new", "--cols", "4096", "--rows", "513"],
            vec!["new", "--cols", "1025", "--rows", "2048"],
            vec!["new", "--json", "--json"],
            vec!["new", "--bad"],
            vec!["new", "positional"],
            vec!["kill"],
            vec!["kill", "one", "two"],
            vec!["kill", "one", "--json", "--json"],
            vec!["kill", "one", "--bad"],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "expected parse failure for {invalid:?}"
            );
        }
    }
}

#[cfg(test)]
mod presentation_cleanup_tests {
    use super::*;
    use crate::{TerminalCursor, TerminalScreenRow};

    fn synthetic_capture() -> RemoteTerminalCapture {
        let instance_id = InstanceId::parse("0123456789abcdef0123456789abcdef").unwrap();
        let shell = crate::ShellId::parse_decimal("0").unwrap();
        let qualified = QualifiedTerminalId::new(instance_id.clone(), shell);
        RemoteTerminalCapture {
            instance_id,
            qualified_id: qualified.clone(),
            capture: TerminalCapture {
                terminal: TerminalSummary {
                    id: shell,
                    title: "shell".into(),
                    status: TerminalStatus::Running,
                    dimensions: Some(TerminalDimensions {
                        columns: 20,
                        rows: 6,
                    }),
                    placement: TerminalPlacement::Detached,
                    exit: None,
                },
                cursor: TerminalCursor {
                    column: 7,
                    row: 3,
                    visible: true,
                },
                alternate: false,
                rows: vec![
                    TerminalScreenRow {
                        text: "   ".into(),
                        wrapped: false,
                    },
                    TerminalScreenRow {
                        text: String::new(),
                        wrapped: false,
                    },
                    TerminalScreenRow {
                        text: "  indented   ".into(),
                        wrapped: false,
                    },
                    TerminalScreenRow {
                        text: "a  b   ".into(),
                        wrapped: false,
                    },
                    TerminalScreenRow {
                        text: String::new(),
                        wrapped: false,
                    },
                    TerminalScreenRow {
                        text: "tail \t".into(),
                        wrapped: true,
                    },
                ],
            },
        }
    }

    #[test]
    fn plain_capture_cleanup_preserves_internal_rows_and_json_is_unchanged() {
        let remote = synthetic_capture();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = write_capture(remote.clone(), false, None, &mut out, &mut err);
        assert_eq!(code, EXIT_OK, "{}", String::from_utf8_lossy(&err));
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "  indented\na  b\n\ntail\n"
        );

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = write_capture(remote, true, None, &mut out, &mut err);
        assert_eq!(code, EXIT_OK, "{}", String::from_utf8_lossy(&err));
        let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json["terminal"]["dimensions"]["columns"], 20);
        assert_eq!(json["terminal"]["dimensions"]["rows"], 6);
        assert_eq!(json["cursor"]["column"], 7);
        assert_eq!(json["cursor"]["row"], 3);
        assert_eq!(json["alternate"], false);
        let rows = json["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0]["text"], "   ");
        assert_eq!(rows[1]["text"], "");
        assert_eq!(rows[2]["text"], "  indented   ");
        assert_eq!(rows[5]["text"], "tail \t");
        assert_eq!(rows[5]["wrapped"], true);
    }

    #[test]
    fn input_outcome_and_transport_failure_classifications_are_distinct() {
        let instance_id = InstanceId::parse("0123456789abcdef0123456789abcdef").unwrap();
        let target = QualifiedTerminalId::new(
            instance_id.clone(),
            crate::ShellId::parse_decimal("3").unwrap(),
        );
        let mut err = Vec::new();
        let cases = [
            (
                TerminalInputOutcome::Rejected {
                    reason: "queue full".into(),
                },
                EXIT_INPUT_REJECTED,
                "rejected input",
            ),
            (
                TerminalInputOutcome::Cancelled,
                EXIT_INPUT_CANCELLED,
                "cancelled",
            ),
            (
                TerminalInputOutcome::Failed {
                    written: 1,
                    total: 4,
                    reason: "BrokenPipe".into(),
                },
                EXIT_INPUT_FAILED,
                "delivery failed",
            ),
            (
                TerminalInputOutcome::Unknown {
                    reason: "closed in flight".into(),
                },
                EXIT_INPUT_UNKNOWN,
                "outcome unknown",
            ),
        ];
        for (outcome, expected_code, expected_text) in cases {
            err.clear();
            assert_eq!(
                write_input_outcome_error(&mut err, &target, &outcome),
                expected_code
            );
            let text = String::from_utf8_lossy(&err);
            assert!(text.contains(expected_text), "{outcome:?}: {text}");
        }
        assert_eq!(
            write_input_outcome_error(
                &mut err,
                &target,
                &TerminalInputOutcome::Confirmed { bytes: 1 }
            ),
            EXIT_OK
        );

        let unknown = InputRequestError::Unknown(ClientError::Io(io::Error::new(
            io::ErrorKind::ConnectionReset,
            "reset after write",
        )));
        let mut err = Vec::new();
        assert_eq!(
            write_input_request_error(&mut err, &target, &unknown),
            EXIT_INPUT_UNKNOWN
        );
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("outcome unknown"), "{text}");
        assert!(text.contains("not retried"), "{text}");

        let exited = InputRequestError::NotDelivered(ClientError::Protocol(WireError::new(
            WireErrorCode::ExitedTerminal,
            "terminal 3 has exited",
        )));
        let mut err = Vec::new();
        assert_eq!(
            write_input_request_error(&mut err, &target, &exited),
            EXIT_INPUT_REJECTED
        );
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("rejected input"), "{text}");
        assert!(text.contains("exited"), "{text}");

        let busy = ClientError::Protocol(WireError::new(
            WireErrorCode::Busy,
            "server connection limit reached",
        ));
        assert_eq!(
            client_error_detail(&busy, FailureKind::Busy),
            "server connection limit reached",
            "wire code prefix is not duplicated when the failure kind already matches"
        );
    }
}

#[cfg(test)]
mod wait_tests {
    use super::*;
    use crate::{TerminalExit, TerminalSignal};

    fn shell(id: u64) -> crate::ShellId {
        crate::ShellId::parse_decimal(&id.to_string()).expect("valid shell id")
    }

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn wait_parsing_is_strict_and_defaults_timeout() {
        assert_eq!(
            parse_terminal_command(&args(&["wait", "build"])).unwrap(),
            TerminalCommand::Wait {
                terminal: TerminalSelector::parse("build").unwrap(),
                pattern: None,
                timeout: WAIT_DEFAULT_TIMEOUT,
                json: false,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&[
                "wait",
                "--json",
                "01234567:smoke",
                "--pattern",
                "Finished",
                "--timeout=0",
            ]))
            .unwrap(),
            TerminalCommand::Wait {
                terminal: TerminalSelector::parse("01234567:smoke").unwrap(),
                pattern: Some("Finished".into()),
                timeout: Duration::ZERO,
                json: true,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["wait", "--pattern=--flag", "build"])).unwrap(),
            TerminalCommand::Wait {
                terminal: TerminalSelector::parse("build").unwrap(),
                pattern: Some("--flag".into()),
                timeout: WAIT_DEFAULT_TIMEOUT,
                json: false,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["wait", "--help"])).unwrap(),
            TerminalCommand::Help
        );
        for invalid in [
            vec!["wait"],
            vec!["wait", "one", "two"],
            vec!["wait", "one", "--json", "--json"],
            vec!["wait", "one", "--pattern"],
            vec!["wait", "one", "--pattern", "a", "--pattern", "b"],
            vec!["wait", "one", "--timeout"],
            vec!["wait", "one", "--timeout", "-1"],
            vec!["wait", "one", "--timeout", "nan"],
            vec!["wait", "one", "--timeout", "inf"],
            vec!["wait", "one", "--timeout", "not-a-number"],
            vec!["wait", "one", "--timeout", "1e300"],
            vec!["wait", "one", "--timeout", "1", "--timeout", "2"],
            vec!["wait", "one", "--bad"],
            vec!["wait", "0123456:7"],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "expected parse failure for {invalid:?}"
            );
        }
    }

    #[test]
    fn list_json_exit_fields_are_null_for_running_and_unknown_old_servers() {
        let instance_id = InstanceId::parse("0123456789abcdef0123456789abcdef").unwrap();
        let base = |id| TerminalSummary {
            id: shell(id),
            title: format!("t{id}"),
            status: TerminalStatus::Running,
            dimensions: Some(TerminalDimensions {
                columns: 80,
                rows: 24,
            }),
            placement: TerminalPlacement::Detached,
            exit: None,
        };
        let running = base(0);
        let exited = TerminalSummary {
            id: shell(1),
            title: "done".into(),
            status: TerminalStatus::Exited,
            dimensions: running.dimensions,
            placement: TerminalPlacement::Detached,
            exit: Some(TerminalExit {
                code: 7,
                signal: None,
                exited_at: "2026-01-02T03:04:05.678Z".into(),
            }),
        };
        let legacy = TerminalSummary {
            id: shell(2),
            title: "legacy".into(),
            status: TerminalStatus::Exited,
            dimensions: running.dimensions,
            placement: TerminalPlacement::Detached,
            exit: None,
        };
        let running_json = serde_json::to_value(terminal_json(
            &QualifiedTerminalId::new(instance_id.clone(), shell(0)),
            &running,
            false,
        ))
        .unwrap();
        assert!(running_json["exit_code"].is_null());
        assert!(running_json["exit_signal"].is_null());
        assert!(running_json["exited_at"].is_null());
        let exited_json = serde_json::to_value(terminal_json(
            &QualifiedTerminalId::new(instance_id.clone(), shell(1)),
            &exited,
            false,
        ))
        .unwrap();
        assert_eq!(exited_json["exit_code"], 7);
        assert!(exited_json["exit_signal"].is_null());
        assert_eq!(exited_json["exited_at"], "2026-01-02T03:04:05.678Z");
        let legacy_json = serde_json::to_value(terminal_json(
            &QualifiedTerminalId::new(instance_id.clone(), shell(2)),
            &legacy,
            false,
        ))
        .unwrap();
        assert_eq!(legacy_json["status"], "exited");
        assert!(
            legacy_json["exit_code"].is_null(),
            "old server exit code must stay unknown: {legacy_json}"
        );
        assert!(legacy_json["exit_signal"].is_null());
        assert!(legacy_json["exited_at"].is_null());

        let signaled = TerminalSummary {
            id: shell(3),
            title: "signaled".into(),
            status: TerminalStatus::Exited,
            dimensions: running.dimensions,
            placement: TerminalPlacement::Detached,
            exit: Some(TerminalExit {
                code: 1,
                signal: Some(TerminalSignal {
                    name: "SIGKILL".into(),
                    number: Some(9),
                }),
                exited_at: "2026-01-02T03:04:05.678Z".into(),
            }),
        };
        let signaled_json = serde_json::to_value(terminal_json(
            &QualifiedTerminalId::new(instance_id, shell(3)),
            &signaled,
            false,
        ))
        .unwrap();
        assert_eq!(signaled_json["exit_code"], 137);
        assert_eq!(signaled_json["exit_signal"], "SIGKILL (9)");
    }

    #[test]
    fn wait_receipts_format_signal_unknown_and_pattern_matches() {
        let target = QualifiedTerminalId::new(
            InstanceId::parse("0123456789abcdef0123456789abcdef").unwrap(),
            shell(3),
        );
        let signaled = TerminalExit {
            code: 1,
            signal: Some(TerminalSignal {
                name: "SIGKILL".into(),
                number: Some(9),
            }),
            exited_at: "2026-01-02T03:04:05.678Z".into(),
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = write_wait_exit_receipt(&target, Some(&signaled), false, 42, &mut out, &mut err)
            .unwrap();
        assert_eq!(code, 137);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{target}\texited\t137\tsignal SIGKILL (9)\n")
        );
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = write_wait_exit_receipt(&target, Some(&signaled), true, 42, &mut out, &mut err)
            .unwrap();
        assert_eq!(code, 137);
        let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json["id"], target.to_string());
        assert_eq!(json["status"], "exited");
        assert_eq!(json["exit_code"], 137);
        assert_eq!(json["exit_signal"], "SIGKILL (9)");
        assert_eq!(json["exited_at"], signaled.exited_at);
        assert_eq!(json["waited_ms"], 42);

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = write_wait_exit_receipt(&target, None, false, 1, &mut out, &mut err).unwrap();
        assert_eq!(code, EXIT_REQUEST);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{target}\texited\tunknown\n")
        );
        assert!(String::from_utf8(err).unwrap().contains("unknown"));

        let mut out = Vec::new();
        let mut err = Vec::new();
        write_wait_match_receipt(&target, "Finished", false, 25, &mut out, &mut err).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{target}\tmatched\tFinished\n")
        );
        let mut out = Vec::new();
        let mut err = Vec::new();
        write_wait_match_receipt(&target, "Finished", true, 25, &mut out, &mut err).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json["id"], target.to_string());
        assert_eq!(json["status"], "matched");
        assert_eq!(json["pattern"], "Finished");
        assert_eq!(json["waited_ms"], 25);
    }
}

#[cfg(test)]
mod events_parse_tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn workspace_attach_parse_and_help() {
        let workspace = parse_subscription_args(&args(&["--instance=01234567"]), "attach")
            .unwrap()
            .unwrap();
        assert!(workspace.terminal.is_none());
        assert_eq!(workspace.instance.as_deref(), Some("01234567"));
        let terminal =
            parse_subscription_args(&args(&["shell", "--instance", "01234567"]), "attach")
                .unwrap()
                .unwrap();
        assert_eq!(
            terminal.terminal,
            Some(TerminalSelector::parse("shell").unwrap())
        );
        assert!(parse_subscription_args(&[], "frames").is_err());
        let mut output = Vec::new();
        assert_eq!(
            run_attach_cli_with(
                &args(&["--help"]),
                &CliConfig::default(),
                &mut output,
                &mut Vec::new()
            ),
            EXIT_OK
        );
        let help = String::from_utf8(output).unwrap();
        for expected in [
            "attach [--instance",
            "attach <selector>",
            "persisted stores",
            "changes made while attached persist",
        ] {
            assert!(help.contains(expected));
        }
    }

    #[test]
    fn workspace_attach_resolves_headless_instances_without_starting_one() {
        use crate::ipc::{
            tests::{runtime_root, stalled_probe_artifact},
            AppIpc,
        };

        let (_base, root) = runtime_root("workspace-cli");
        let config = CliConfig {
            runtime_root: Some(root.clone()),
            ..CliConfig::default()
        };
        let cli = |arguments: &[&str]| {
            let mut err = Vec::new();
            let code = run_attach_cli_with(&args(arguments), &config, &mut Vec::new(), &mut err);
            (code, String::from_utf8(err).unwrap())
        };
        for arguments in [&[][..], &["--instance", "01234567"][..]] {
            let (code, err) = cli(arguments);
            assert_eq!(code, EXIT_NO_INSTANCES, "{err}");
            assert!(err.contains("workspace attach needs a running headless"));
        }
        assert!(config.discover().unwrap().live.is_empty());
        let tui = AppIpc::start_in(&root).unwrap();
        assert_eq!(cli(&[]).0, EXIT_NO_INSTANCES);
        let (code, err) = cli(&["--instance", tui.instance_id().as_str()]);
        assert_eq!(code, EXIT_USAGE, "{err}");
        assert!(err.contains("runs a TUI"));
        assert_eq!(tui.active_subscriber_count(), 0);

        let first = AppIpc::start_headless_in(&root).unwrap();
        let instance = resolve_workspace_instance(&config, None, &mut Vec::new()).unwrap();
        assert_eq!(instance.instance_id(), first.instance_id());
        let second = AppIpc::start_headless_in(&root).unwrap();
        let (code, err) = cli(&[]);
        assert_eq!(code, EXIT_USAGE, "{err}");
        for id in [first.instance_id(), second.instance_id()] {
            assert!(err.contains(id.as_str()));
        }
        assert!(!err.contains(tui.instance_id().as_str()));
        let instance = resolve_workspace_instance(
            &config,
            Some(&second.instance_id().as_str()[..8]),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(instance.instance_id(), second.instance_id());

        let _stalled = stalled_probe_artifact(&root, "zzzz-stalled");
        let incomplete = CliConfig {
            discovery_timeout: Duration::from_millis(220),
            ..config
        };
        let mut err = Vec::new();
        assert_eq!(
            run_attach_cli_with(
                &args(&["--instance", second.instance_id().as_str()]),
                &incomplete,
                &mut Vec::new(),
                &mut err,
            ),
            EXIT_TIMEOUT
        );
        assert!(String::from_utf8(err)
            .unwrap()
            .contains("discovery incomplete"));
        assert_eq!(second.active_subscriber_count(), 0);
    }

    #[test]
    fn parse_events_options_and_help() {
        assert_eq!(
            parse_terminal_command(&args(&["events"])).unwrap(),
            TerminalCommand::Events { instance: None }
        );
        assert_eq!(
            parse_terminal_command(&args(&["events", "--instance", "01234567"])).unwrap(),
            TerminalCommand::Events {
                instance: Some("01234567".into())
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&[
                "events",
                "--instance=0123456789abcdef0123456789abcdef"
            ]))
            .unwrap(),
            TerminalCommand::Events {
                instance: Some("0123456789abcdef0123456789abcdef".into())
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["events", "--help"])).unwrap(),
            TerminalCommand::Help
        );
        for invalid in [
            vec!["events", "--instance"],
            vec!["events", "--instance", "short"],
            vec!["events", "--instance", "gggggggg"],
            vec!["events", "--instance", "01234567", "--instance", "89abcdef"],
            vec!["events", "--json"],
            vec!["events", "extra"],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "expected parse failure for {invalid:?}"
            );
        }
        assert!(TERMINAL_HELP.contains("gevh terminal events [--instance <prefix>]"));
        assert!(TERMINAL_HELP.contains("subscribed"));
        assert!(TERMINAL_HELP.contains("terminal_exited"));
        assert!(TERMINAL_HELP.contains("server_stopping"));
    }

    #[test]
    fn parse_screen_frames_options_and_help() {
        for argv in [
            vec!["frames", "shell", "--instance", "01234567"],
            vec!["frames", "--instance=01234567", "shell"],
        ] {
            assert_eq!(
                parse_terminal_command(&args(&argv)).unwrap(),
                TerminalCommand::Frames {
                    terminal: TerminalSelector::parse("shell").unwrap(),
                    instance: Some("01234567".into()),
                }
            );
        }
        for invalid in [
            vec!["frames"],
            vec!["frames", "one", "two"],
            vec!["frames", "shell", "--json"],
            vec!["frames", "shell", "--instance=invalid"],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "{invalid:?}"
            );
        }
        assert_eq!(
            parse_terminal_command(&args(&["frames", "--help"])).unwrap(),
            TerminalCommand::Help
        );
        assert!(TERMINAL_HELP.contains("gevh terminal frames <selector> [--instance <prefix>]"));
    }

    #[test]
    fn resize_and_transcript_parsing_is_strict_and_validates_fields() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<OsString>>();
        assert_eq!(
            parse_terminal_command(&args(&[
                "resize",
                "smoke",
                "--cols",
                "160",
                "--rows=48",
                "--json"
            ]))
            .unwrap(),
            TerminalCommand::Resize {
                terminal: TerminalSelector::parse("smoke").unwrap(),
                columns: 160,
                rows: 48,
                json: true,
            }
        );
        assert!(
            parse_terminal_command(&args(&["resize", "--cols", "1", "--rows", "1", "smoke"]))
                .is_ok()
        );
        for invalid in [
            vec!["resize"],
            vec!["resize", "smoke"],
            vec!["resize", "smoke", "--cols", "80"],
            vec!["resize", "--rows", "24", "smoke"],
            vec!["resize", "smoke", "--cols", "0", "--rows", "24"],
            vec!["resize", "smoke", "--cols", "4097", "--rows", "24"],
            vec!["resize", "smoke", "--cols", "4096", "--rows", "513"],
            vec!["resize", "smoke", "--cols", "abc", "--rows", "24"],
            vec![
                "resize", "smoke", "--cols", "80", "--rows", "24", "--cols", "90",
            ],
            vec![
                "resize", "smoke", "--cols", "80", "--rows", "24", "--json", "--json",
            ],
            vec!["resize", "smoke", "other", "--cols", "80", "--rows", "24"],
            vec!["resize", "smoke", "--cols", "80", "--rows", "24", "--bad"],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "expected parse failure for {invalid:?}"
            );
        }

        assert_eq!(
            parse_terminal_command(&args(&["transcript", "smoke"])).unwrap(),
            TerminalCommand::Transcript {
                terminal: TerminalSelector::parse("smoke").unwrap(),
                tail: TRANSCRIPT_DEFAULT_TAIL_LINES,
                json: false,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["transcript", "--json", "smoke", "--tail=0"])).unwrap(),
            TerminalCommand::Transcript {
                terminal: TerminalSelector::parse("smoke").unwrap(),
                tail: 0,
                json: true,
            }
        );
        assert_eq!(
            parse_terminal_command(&args(&["transcript", "smoke", "--tail", "12"])).unwrap(),
            TerminalCommand::Transcript {
                terminal: TerminalSelector::parse("smoke").unwrap(),
                tail: 12,
                json: false,
            }
        );
        for invalid in [
            vec!["transcript"],
            vec!["transcript", "smoke", "--tail"],
            vec!["transcript", "smoke", "--tail", "-1"],
            vec!["transcript", "smoke", "--tail=abc"],
            vec!["transcript", "smoke", "--tail", "1", "--tail", "2"],
            vec!["transcript", "smoke", "--json", "--json"],
            vec!["transcript", "one", "two"],
            vec!["transcript", "smoke", "--bad"],
        ] {
            assert!(
                parse_terminal_command(&args(&invalid)).is_err(),
                "expected parse failure for {invalid:?}"
            );
        }
        assert_eq!(
            parse_terminal_command(&args(&["resize", "--help"])).unwrap(),
            TerminalCommand::Help
        );
        assert_eq!(
            parse_terminal_command(&args(&["transcript", "--help"])).unwrap(),
            TerminalCommand::Help
        );
        assert!(TERMINAL_HELP
            .contains("gevh terminal resize <selector> --cols <n> --rows <n> [--json]"));
        assert!(
            TERMINAL_HELP.contains("gevh terminal transcript <selector> [--tail <lines>] [--json]")
        );
        assert!(TERMINAL_HELP.contains("2,000"));
        assert!(TERMINAL_HELP.contains("--tail 0"));
        assert!(
            TERMINAL_HELP.contains("[transcript truncated: showing last <shown> of <total> lines]")
        );
        assert!(TERMINAL_HELP.contains("`truncated`"));
        assert!(TERMINAL_HELP.contains("`total_lines`"));
        assert!(TERMINAL_HELP.contains("`shown_lines`"));
        assert!(TERMINAL_HELP.contains("typed passwords"));
        assert!(TERMINAL_HELP.contains("no secrets filter"));
    }
}
