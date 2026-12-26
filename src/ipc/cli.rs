//! Short-lived `gevh terminal ...` CLI parsing, discovery, IPC requests and
//! output formatting. Commands run before interactive terminal initialization.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::client::{
    request_capture, request_list, ClientError, DEFAULT_CLIENT_TIMEOUT, DISCOVERY_PROBE_TIMEOUT,
};
use super::discovery::{
    discover_instances, discover_instances_in, DiscoveredInstance, DiscoveryError,
    DiscoveryIncomplete,
};
use super::identity::{QualifiedIdError, QualifiedTerminalId};
use super::protocol::{RemoteTerminal, RemoteTerminalCapture, WireError, WireErrorCode};
use crate::{
    TerminalCapture, TerminalDimensions, TerminalPlacement, TerminalStatus, TerminalSummary,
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

/// Aggregate bound for all per-instance inventory requests issued by `list`.
pub const INVENTORY_AGGREGATE_TIMEOUT: Duration = DEFAULT_CLIENT_TIMEOUT;
/// Per-instance bound within the aggregate inventory deadline.
pub const INVENTORY_INSTANCE_TIMEOUT: Duration = Duration::from_millis(500);

const TERMINAL_HELP: &str = "\
gevh terminal — access terminals of running gevh instances

USAGE:
  gevh terminal list [--json]
  gevh terminal capture <instance_id>:<shell_id> [--json]

`list` discovers running instances and prints every existing terminal inventory.
`capture` resolves the qualified identity to its owning instance and prints the
live visible screen as plain UTF-8 text (one physical row per line).
`--json` prints the structured inventory or capture result.
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalCommand {
    Help,
    List {
        json: bool,
    },
    Capture {
        terminal: QualifiedTerminalId,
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

/// Parse arguments after the leading `terminal` word.
pub fn parse_terminal_command(args: &[OsString]) -> Result<TerminalCommand, CliParseError> {
    let Some((subcommand, rest)) = args.split_first() else {
        return Err(CliParseError::new(
            "expected subcommand `list` or `capture`; see `gevh terminal --help`",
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
            let mut terminal = None;
            for arg in rest {
                match arg_text(arg)? {
                    "--json" if !json => json = true,
                    "--help" | "-h" => return Ok(TerminalCommand::Help),
                    value if value.starts_with('-') => {
                        return Err(CliParseError::new(format!(
                            "unexpected option `{value}` for `terminal capture`"
                        )))
                    }
                    value => {
                        if terminal.is_some() {
                            return Err(CliParseError::new(
                                "`terminal capture` accepts exactly one qualified terminal id",
                            ));
                        }
                        let parsed = QualifiedTerminalId::parse(value).map_err(|error| {
                            CliParseError::new(match error {
                                QualifiedIdError::Malformed if value.bytes().all(|b| b.is_ascii_digit()) => {
                                    format!(
                                        "bare numeric terminal id `{value}` is ambiguous; use <instance_id>:<shell_id>"
                                    )
                                }
                                QualifiedIdError::Malformed => format!(
                                    "invalid qualified terminal id `{value}`; expected <instance_id>:<shell_id>"
                                ),
                                QualifiedIdError::InstanceMismatch => {
                                    "terminal identifier belongs to another instance".to_owned()
                                }
                            })
                        })?;
                        terminal = Some(parsed);
                    }
                }
            }
            let terminal = terminal.ok_or_else(|| {
                CliParseError::new("`terminal capture` requires <instance_id>:<shell_id>")
            })?;
            Ok(TerminalCommand::Capture { terminal, json })
        }
        other => Err(CliParseError::new(format!(
            "unknown terminal subcommand `{other}`; expected `list` or `capture`"
        ))),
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
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            runtime_root: None,
            discovery_timeout: DISCOVERY_PROBE_TIMEOUT,
            inventory_aggregate_timeout: INVENTORY_AGGREGATE_TIMEOUT,
            inventory_instance_timeout: INVENTORY_INSTANCE_TIMEOUT,
            capture_timeout: DEFAULT_CLIENT_TIMEOUT,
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
        TerminalCommand::Capture { terminal, json } => {
            run_capture(config, &terminal, json, out, err)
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

#[derive(Serialize)]
struct TerminalJson {
    id: String,
    instance_id: String,
    title: String,
    status: &'static str,
    dimensions: Option<DimensionsJson>,
    placement: PlacementJson,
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
    unchecked: usize,
}

impl From<DiscoveryIncomplete> for IncompleteJson {
    fn from(value: DiscoveryIncomplete) -> Self {
        match value {
            DiscoveryIncomplete::Deadline { unchecked } => Self {
                reason: "deadline",
                unchecked,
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
struct ListJson {
    terminals: Vec<TerminalJson>,
    incomplete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_incomplete: Option<IncompleteJson>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failed_instances: Vec<FailedInstanceJson>,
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

fn terminal_json(qualified: &QualifiedTerminalId, summary: &TerminalSummary) -> TerminalJson {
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
    }
}

fn remote_terminal_json(terminal: &RemoteTerminal) -> TerminalJson {
    terminal_json(&terminal.qualified_id, &terminal.summary)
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
    Unavailable,
    Request,
}

impl FailureKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Unavailable => "unavailable",
            Self::Request => "request_failed",
        }
    }
}

struct InstanceFailure {
    instance_id: String,
    kind: FailureKind,
    message: String,
}

fn classify_list_error(error: &ClientError) -> FailureKind {
    match error {
        ClientError::Io(error)
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            FailureKind::Timeout
        }
        ClientError::Io(_) => FailureKind::Unavailable,
        ClientError::Protocol(_) | ClientError::Operation(_) => FailureKind::Request,
    }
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
        match request_list(instance, timeout) {
            Ok(list) => terminals.extend(list.terminals),
            Err(error) => {
                let kind = classify_list_error(&error);
                failures.push(InstanceFailure {
                    instance_id: instance.instance_id().to_string(),
                    kind,
                    message: error.to_string(),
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
    if json {
        let output = ListJson {
            terminals: terminals
                .iter()
                .map(remote_terminal_json)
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
        };
        if let Err(error) = write_json(out, &output) {
            let _ = writeln!(err, "gevh: cannot write output: {error}");
            return EXIT_REQUEST;
        }
    } else {
        for terminal in &terminals {
            let summary = &terminal.summary;
            if let Err(error) = writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}",
                terminal.qualified_id,
                summary.title,
                status_name(summary.status),
                dimensions_text(summary.dimensions),
                placement_text(summary.placement)
            ) {
                let _ = writeln!(err, "gevh: cannot write output: {error}");
                return EXIT_REQUEST;
            }
        }
    }

    let any_timeout = discovery_incomplete.is_some()
        || failures
            .iter()
            .any(|failure| failure.kind == FailureKind::Timeout);
    if terminals.is_empty() {
        if any_timeout {
            return EXIT_TIMEOUT;
        }
        if !failures.is_empty() {
            return EXIT_REQUEST;
        }
        let _ = writeln!(err, "gevh: no terminals");
        return EXIT_NO_TERMINALS;
    }
    if any_timeout {
        EXIT_TIMEOUT
    } else if !failures.is_empty() {
        EXIT_REQUEST
    } else {
        EXIT_OK
    }
}

fn wire_failure_exit(error: &WireError) -> i32 {
    match error.code {
        WireErrorCode::UnavailableTerminal => EXIT_UNAVAILABLE,
        WireErrorCode::UnknownTerminal | WireErrorCode::InstanceMismatch => EXIT_STALE,
        _ => EXIT_REQUEST,
    }
}

fn run_capture<W: Write, E: Write>(
    config: &CliConfig,
    target: &QualifiedTerminalId,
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
    let Some(instance) = find_instance(&discovery.live, target) else {
        if discovery_incomplete.is_some() {
            let _ = writeln!(
                err,
                "gevh: terminal {target} could not be resolved before the discovery deadline"
            );
            return EXIT_TIMEOUT;
        }
        let _ = writeln!(
            err,
            "gevh: terminal {target} references a stale or unknown gevh instance"
        );
        return EXIT_STALE;
    };
    match request_capture(instance, target, config.capture_timeout) {
        Ok(capture) => write_capture(capture, json, discovery_incomplete, out, err),
        Err(error) => {
            let _ = writeln!(err, "gevh: cannot capture terminal {target}: {error}");
            match &error {
                ClientError::Io(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    EXIT_TIMEOUT
                }
                ClientError::Io(_) => EXIT_STALE,
                ClientError::Operation(wire) => wire_failure_exit(wire),
                ClientError::Protocol(wire) => wire_failure_exit(wire),
            }
        }
    }
}

fn find_instance<'a>(
    live: &'a [DiscoveredInstance],
    target: &QualifiedTerminalId,
) -> Option<&'a DiscoveredInstance> {
    live.iter()
        .find(|instance| instance.instance_id() == target.instance_id())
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
    for row in &remote.capture.rows {
        if let Err(error) = out
            .write_all(row.text.as_bytes())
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
    terminal_json(qualified, &capture.terminal)
}
