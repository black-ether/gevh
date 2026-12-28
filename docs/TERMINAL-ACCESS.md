# Terminal access from the CLI

External programs — including AI agents — can discover, inspect and control
the terminals of a running gevh instance through the `gevh terminal`
subcommands. No harness-specific plugin is required; anything that can run a
command and read its output can use them.

```sh
gevh --headless
gevh terminal list [--json]
gevh terminal capture <selector> [--wait <seconds>] [--json]
gevh terminal run <selector> <text> [--wait <seconds>] [--json]
gevh terminal send <selector> <text> [--json]
gevh terminal key <selector> <key> [--json]
gevh terminal new [--name <name>] [--cwd <dir>] [--cols <n>] [--rows <n>] [--no-auto-start] [--json] [-- <argv>...]
gevh terminal kill <selector> [--json]
gevh terminal wait <selector> [--pattern <text>] [--timeout <seconds>] [--json]
gevh terminal server stop [<selector>] [--json]
```

These commands are short-lived clients of a running gevh instance and never
start the TUI. Use `gevh --headless` to start a terminal server without a
window; a TUI instance is not required. `terminal new` is the one exception
that can start a server for you: from a cold start it auto-starts a detached
headless server (see below). Every other terminal command, including `list`,
`capture`, `run`, `send`, `key`, `kill`, `wait` and `server stop`, never spawns
a server; `wait` in particular confirms no running instance with exit code 3
and never creates a terminal or server.

## Headless server

`gevh --headless` runs the same `App` and `AppIpc` endpoint as the TUI with no
ratatui, host input, mouse capture or bracketed paste, and works when stdin or
stdout is piped or detached. It prints one startup line naming the instance
id (`gevh headless instance <id>`) and then stays quiet. Startup skips the
demo workspace, saved layout and restored terminals, the prompt workspace and
appearance/shortcut preferences, so it starts with zero terminals; terminals
arrive only through `terminal new`. Terminal-owned session monitoring remains
enabled, while global Codex monitoring stays off. `--watch-codex` and TUI-only
configurations (`--gev`, `--session`, `--stress`, `--export-transcript`,
`--output`, `--no-osc8`) are rejected when combined with `--headless`.
Multiple headless instances may run alongside a TUI or another headless
instance; there is no single-instance lock.

A headless instance appears through the existing IPC descriptor mechanism
with an additive `headless` descriptor marker. `terminal list` marks its rows
by appending a `headless` field (and shows a `headless` instance line when it
has no terminals); `list --json` adds `"headless": true` to its terminal
entries and an additive `instances` array with `instance_id` and `headless`.
Non-headless descriptors and output keep their previous shape. Existing
clients continue to use the v1 protocol; a new client talking to an older
server receives the structured `unknown_operation` error for `server stop`.

`gevh terminal server stop` stops one running instance, including a TUI
instance. With no selector it requires exactly one live instance and rejects
multiple instances as ambiguous, naming them. A selector is an instance id
or unique prefix (at least eight hex characters), or a terminal selector
whose owning instance is stopped. Stop terminates every owned terminal,
resolves pending input as cancelled or unknown under the existing delivery
rules, removes the IPC descriptor, and exits 0. Unix headless instances also
perform this cleanup on SIGINT or SIGTERM; Windows handles console Ctrl+C (and
Ctrl+Break).

## Auto-start from `terminal new`

When `terminal new` runs and discovery is complete with zero live instances, it
starts a headless server itself: it spawns the current `gevh` executable with
`--headless` detached from the launcher, waits a bounded five seconds for that
server to be discoverable and probe-verified, notes the auto-started instance
id on stderr (stdout receipts stay machine-clean in plain and `--json` form),
and then creates the terminal exactly as if the server had already been
running. The server is an ordinary headless instance: it is marked headless by
`list`, stops cleanly with `gevh terminal server stop`, has no idle auto-exit,
and its terminals survive the launching shell closing.

Auto-start is opt-out: `gevh terminal new --no-auto-start ...` restores the
previous behavior exactly and exits 3 with no server running. Incomplete
discovery never auto-starts because uniqueness cannot be established, and
multiple live instances remain ambiguous rather than starting another server.

Concurrent cold-start `terminal new` calls serialize spawn and readiness under
an OS file lock (`headless-autostart.lock` in the runtime root; `File::try_lock`
with bounded retry). The lock holder re-runs discovery after acquiring the lock
and after spawning, and a later waiter re-discovers the winner's server instead
of spawning a second. Lock release follows OS file-lock semantics, so a crashed
holder cannot wedge future auto-starts. Server stdin is null, stdout and stderr
are appended to `<runtime-root>/headless-server.log` (the log is never
truncated across starts), the server inherits the client's working directory
and environment, and it is detached (Windows `CREATE_NO_WINDOW |
DETACHED_PROCESS`; Unix new session/process group) so closing the launcher
shell or pressing Ctrl+C there does not kill it.

Auto-start failures are structured and non-zero, create no terminal, and name
the log path. If the server exits during startup or exceeds the readiness
timeout, the command terminates the server it spawned; if an unresponsive child
still remains alive, the error names its pid instead of silently orphaning it.

The same-user trust boundary below is unchanged by headless mode or auto-start.

## Selectors

A `<selector>` is a terminal name, an instance-qualified name, or the full or
abbreviated canonical qualified terminal id shown by `list`. Names are
resolved against verified instance inventories; an ambiguous name, or an
unresolved name during incomplete discovery, is rejected explicitly rather
than guessed. Terminal names cannot contain control characters or `:`,
cannot be numeric-only, and cannot start with `-`. A selector is resolved
once per operation, so delayed capture and input target that canonical
terminal identity even if its name changes meanwhile.

## Commands

- `list` discovers running instances and prints every existing terminal
  inventory. The human-readable list shows terminal names first, retaining
  an abbreviated instance prefix plus shell id; prefixes start at eight
  characters and extend when needed to distinguish running instances. Plain
  output keeps its existing columns; `list --json` adds `exit_code`,
  `exit_signal` and `exited_at` to every terminal object (`null` while running
  or unavailable, populated once exited). `exit_code` is the effective code:
  the process exit code, or `128+signal` for a Unix signal death. `exit_signal`
  still identifies a signal death as the canonical signal name and number, for
  example `"SIGKILL (9)"`, and `exited_at` is an RFC3339 UTC observation
  timestamp. Windows reports `exit_signal: null`.
  A new client talking to an older server falls back to the old list shape and
  reports exited terminals with null exit fields (exit code unknown) instead of
  inventing a value; old clients keep working against a new server because the
  legacy list/capture wire responses are unchanged and structured exit travels
  on additive `list_status`/`capture_status` operations.
- `capture` prints the live visible screen as UTF-8 text — the parsed
  screen as rendered, not raw PTY output and not scrollback. Plain capture
  trims trailing row spaces and outer blank rows while preserving internal
  blank rows, indentation and spacing. `--wait` delays the capture without
  holding a connection. `--json` preserves physical rows, dimensions,
  cursor and alternate-screen state with canonical full qualified
  identifiers. A capture reflects output the terminal has parsed up to that
  moment; it does not promise the process has finished writing.
- `run` submits text followed by Enter; `send` submits text without an
  extra Enter; `key` sends Enter, Escape, Tab, Backspace, Delete, Up, Down,
  Left, Right, Home, End, PageUp, PageDown or Ctrl+C. Input delivery is
  confirmed before success is reported — that confirms delivery, not
  command completion. `run --wait` waits after confirmed delivery and then
  prints the same capture as `capture`.
- `new` creates a detached terminal in a running instance without changing
  tab placement or focus. Without argv it starts the default shell; with
  `-- <argv>` it executes `argv[0]` directly with the remaining arguments
  and no shell wrapping. `--name` uses the terminal-name rules and rejects
  collisions; omitted names use automatic unique naming. `--cwd` must be an
  existing directory. Geometry defaults to 160x48 and must be non-zero
  within 4096x2048 and 2M cells. Creating a terminal requires exactly one
  running instance; multiple instances are rejected as ambiguous. With no
  running instance and complete discovery, `new` auto-starts a detached
  headless server first (noted on stderr, never stdout); `--no-auto-start`
  disables this and restores exit code 3.
- `kill` resolves one selector and terminates that terminal (or dismisses
  an exited/unavailable entry) without confirmation; its receipt names the
  canonical terminal id.
- `wait` resolves one selector once to canonical identity (using the same
  selector, ambiguity, incomplete-discovery and stale/unavailable rules as
  `capture`/`kill`), then polls the existing server every ~75ms without holding
  an IPC connection or subscribing to events. It never auto-starts a server and
  never creates a terminal. An already-exited terminal returns immediately;
  when discovery is complete with no running instance `wait` exits 3. The
  default timeout is 300 seconds; `--timeout <seconds>` accepts a finite
  nonnegative number and `--timeout 0` checks once without waiting. On timeout
  `wait` writes no stdout receipt, names the selector and timeout on stderr,
  and exits 8. On exit the plain stdout receipt is
  `<qualified_id>\texited\t<code>` and the command's process exit code is the
  terminal's exit code; a Unix signal death uses the shell convention
  `128+signal` for `<code>` and appends `\tsignal <name> (<number>)` to the
  receipt. `--json` prints `id`, `status` (`"exited"`), `exit_code`,
  `exit_signal`, `exited_at` and `waited_ms`. If the terminal is
  dismissed/killed-and-removed mid-wait the command exits 6 (stale); if the
  server stops mid-wait it exits 5 (unavailable), with clear stderr and no
  success receipt. Interrupting the waiting client does not signal or alter the
  terminal.
- `wait --pattern <text>` polls `capture` of the current visible screen until
  it contains `<text>` as a plain, case-sensitive substring (no regex). A match
  exits 0 with plain receipt `<qualified_id>\tmatched\t<pattern>` (JSON has
  `id`, `status: "matched"`, `pattern` and `waited_ms`). If the terminal exits
  before the substring appears, the command exits 6 and still prints an exit
  receipt showing the terminal's exit code, so the caller learns both facts.
  Pattern timeout behaves like the normal timeout (exit 8, no stdout receipt).
  The honest limit: capture is only the current screen, so text that scrolls
  off between polls can be missed; this waits for persistent states such as
  `READY`, a prompt or `Finished`, not transient output.
- `server stop` stops one running gevh instance after terminating all owned
  terminals and removing its descriptor; its plain receipt names the instance
  id and `--json` prints `{"instance_id": "..."}`. With no selector it rejects
  multiple running instances as ambiguous, naming every matching instance.

## Trust boundary

Terminal access is a **same-user** local channel. Each running instance
exposes a local endpoint — a Unix domain socket on Unix, a named pipe on
Windows — authorized for the current user only (private runtime directory
and socket ownership/mode on Unix; an explicit current-user DACL and
local-client check on Windows). There is no network listener, no remote
access, no accounts and no per-request approval.

Terminal content may be sensitive, and it is not encrypted between
processes of the same user. Any program running as your user can list,
capture, type into, create and kill terminals — the same trust you already
place in programs that can read your files and session recordings. Do not
run gevh terminals containing secrets you would not expose to other
same-user processes.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 2 | Invalid command line or malformed terminal identifier |
| 3 | No running gevh instance |
| 4 | A live instance reported an empty terminal inventory |
| 5 | Terminal exists as an unavailable placeholder (failed start) |
| 6 | Qualified terminal or instance identity is stale/unknown |
| 7 | Discovery could not run (I/O or runtime-root failure) |
| 8 | Discovery or request deadline exceeded, or `wait` timeout (no stdout receipt) |
| 9 | Other local IPC request/protocol or capture failure |
| 10 | Input rejected before delivery (validation, queue full or exited) |
| 11 | Input cancelled before delivery |
| 12 | Input delivery failed or was only partially written |
| 13 | Input delivery outcome unknown; never automatically retried |

`gevh terminal wait` propagates the terminal's own exit code as its process
exit code, so codes can collide with this client's status codes (notably a
terminal exiting 8 versus a gevh wait timeout exiting 8). The receipt on stdout
distinguishes them: a terminal exit (including code 8, or a pattern exit-before-
match receipt on exit 6) writes a receipt, while a timeout exits 8 with stderr
only and no receipt on stdout. Unix signal deaths use the conventional
`128+signal` code, so `SIGKILL` (9) propagates as 137; `exit_signal` records the
signal name and number and the plain receipt notes the signal.
