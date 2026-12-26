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
use super::identity::{
    InstanceId, QualifiedTerminalId, TerminalReference, TerminalReferenceError, TerminalSelector,
};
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
  gevh terminal capture <name> [--json]
  gevh terminal capture <instance_prefix>:<name> [--json]
  gevh terminal capture <instance_prefix>:<shell_id> [--json]

`list` discovers running instances and prints every existing terminal inventory.
The human-readable list shows terminal names first, retaining an abbreviated
instance-prefix plus shell id; prefixes start at eight characters and extend
when needed to distinguish running instances.
`capture` accepts a terminal name, an instance-qualified name, or the full or
abbreviated canonical qualified terminal id. Names are resolved against
verified instance inventories; an ambiguous name or an unresolved name during
incomplete discovery is rejected explicitly. Terminal names cannot contain
control characters or reserved selector syntax (`:`), cannot be numeric-only,
and cannot start with `-`. Plain capture prints the live visible screen as
UTF-8 text (one physical row per line).
`--json` prints the structured inventory or capture result with canonical full
qualified identifiers.
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalCommand {
    Help,
    List {
        json: bool,
    },
    Capture {
        terminal: TerminalSelector,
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
                                "`terminal capture` accepts exactly one terminal selector",
                            ));
                        }
                        let parsed = TerminalSelector::parse(value).map_err(|error| {
                            let message = match error {
                                super::identity::TerminalSelectorError::BareNumericId(_) => {
                                    error.to_string()
                                }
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
                                super::identity::TerminalSelectorError::EmptyName => {
                                    error.to_string()
                                }
                            };
                            CliParseError::new(message)
                        })?;
                        terminal = Some(parsed);
                    }
                }
            }
            let terminal = terminal.ok_or_else(|| {
                CliParseError::new(
                    "`terminal capture` requires <name>, <instance_prefix>:<name>, or <instance_prefix>:<shell_id>",
                )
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
    let prefixes = if json {
        std::collections::HashMap::new()
    } else {
        instance_prefixes(&live)
    };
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
            let prefix = prefixes
                .get(terminal.qualified_id.instance_id())
                .map(String::as_str)
                .unwrap_or(terminal.qualified_id.instance_id().as_str());
            if let Err(error) = writeln!(
                out,
                "{}\t{}:{}\t{}\t{}\t{}",
                sanitize_human_field(&summary.title),
                prefix,
                summary.id,
                status_name(summary.status),
                dimensions_text(summary.dimensions),
                placement_text(summary.placement)
            ) {
                let _ = writeln!(err, "gevh: cannot write output: {error}");
                return EXIT_REQUEST;
            }
        }
    }

    let any_timeout = matches!(discovery_incomplete, Some(DiscoveryIncomplete::Deadline { .. }))
        || failures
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
        if kind == FailureKind::Timeout {
            (
                EXIT_TIMEOUT,
                format!(
                    "terminal name `{name}` cannot be resolved safely because inventory is incomplete (timeout): {error}"
                ),
            )
        } else {
            (
                EXIT_REQUEST,
                format!(
                    "terminal name `{name}` cannot be resolved because inventory request failed ({}): {error}",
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

fn capture_resolved<W: Write, E: Write>(
    instance: &DiscoveredInstance,
    target: &QualifiedTerminalId,
    config: &CliConfig,
    json: bool,
    discovery_incomplete: Option<DiscoveryIncomplete>,
    out: &mut W,
    err: &mut E,
) -> i32 {
    match request_capture(instance, target, config.capture_timeout) {
        Ok(capture) => write_capture(capture, json, discovery_incomplete, out, err),
        Err(error) => {
            let kind = classify_client_error(&error);
            let _ = writeln!(
                err,
                "gevh: cannot capture terminal {target}: {}: {error}",
                kind.as_str()
            );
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
    match selector {
        TerminalSelector::Id(target) => {
            let instance =
                match resolve_terminal_instance(&discovery.live, target, discovery_incomplete) {
                    InstanceResolution::Resolved(instance) => instance,
                    other => {
                        return write_instance_resolution_error(
                            err,
                            &target.to_string(),
                            target.instance_prefix(),
                            other,
                        )
                    }
                };
            let qualified = target.resolve(instance.instance_id());
            capture_resolved(
                instance,
                &qualified,
                config,
                json,
                discovery_incomplete,
                out,
                err,
            )
        }
        TerminalSelector::Name {
            instance_prefix: Some(prefix),
            name,
        } => {
            let is_full = prefix.len() == super::identity::INSTANCE_ID_LEN;
            let instance = match resolve_instance_prefix(
                &discovery.live,
                prefix,
                is_full,
                discovery_incomplete,
            ) {
                InstanceResolution::Resolved(instance) => instance,
                other => {
                    return write_instance_resolution_error(
                        err,
                        &selector.to_string(),
                        prefix,
                        other,
                    )
                }
            };
            match resolve_qualified_name(instance, name, config) {
                Ok(target) => capture_resolved(
                    instance,
                    &target,
                    config,
                    json,
                    discovery_incomplete,
                    out,
                    err,
                ),
                Err((code, message)) => {
                    let _ = writeln!(err, "gevh: {message}");
                    code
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
                return incomplete_exit(incomplete);
            }
            if discovery.live.is_empty() {
                let _ = writeln!(err, "gevh: terminal name `{name}` does not exist");
                return EXIT_STALE;
            }
            let aggregate_deadline = Instant::now()
                .checked_add(config.inventory_aggregate_timeout)
                .unwrap_or_else(Instant::now);
            let mut matches: Vec<(usize, QualifiedTerminalId)> = Vec::new();
            let mut failures = Vec::new();
            for (index, instance) in discovery.live.iter().enumerate() {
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
                            message: error.to_string(),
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
                return if failures
                    .iter()
                    .any(|failure| failure.kind == FailureKind::Timeout)
                {
                    EXIT_TIMEOUT
                } else {
                    EXIT_REQUEST
                };
            }
            match matches.len() {
                0 => {
                    let _ = writeln!(err, "gevh: terminal name `{name}` does not exist");
                    EXIT_STALE
                }
                1 => {
                    let (index, target) = &matches[0];
                    capture_resolved(
                        &discovery.live[*index],
                        target,
                        config,
                        json,
                        discovery_incomplete,
                        out,
                        err,
                    )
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
                    EXIT_USAGE
                }
            }
        }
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
}
