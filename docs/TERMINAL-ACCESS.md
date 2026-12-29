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
gevh terminal resize <selector> --cols <n> --rows <n> [--json]
gevh terminal transcript <selector> [--tail <lines>] [--json]
gevh terminal wait <selector> [--pattern <text>] [--timeout <seconds>] [--json]
gevh terminal events [--instance <prefix>]
gevh terminal frames <selector> [--instance <prefix>]
gevh attach [--instance <prefix>]
gevh attach <selector> [--instance <prefix>]
gevh terminal server stop [<selector>] [--json]
```

Use `gevh --headless` to start a terminal server without a window.
`terminal new` can also start a detached headless server from a cold start.
The other commands use an existing instance. `wait`, `events`, `frames`
and `attach` report no running instance with exit code 3.

## Headless server

`gevh --headless` runs the same `App` and `AppIpc` endpoint as the TUI without
using the server's host terminal. It works when stdin or stdout is piped or
detached. It prints one startup line naming the instance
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
server can return the structured `unknown_operation` error for `server stop`,
`subscribe` (`terminal events`) or `subscribe_frames` (`terminal frames`).
The client reports it on stderr and exits nonzero.
Subscriptions do not change the descriptor or discovery shape.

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
- `resize` resolves one selector and resizes the terminal through the existing
  `PtyTab::resize` path so the PTY, emulator and recording resize event stay
  consistent. `--cols` and `--rows` are both required and use the existing
  `validate_terminal_geometry` bounds (non-zero, at most 4096 columns by 2048
  rows and 2M cells), the same limits as `terminal new`. There is no new
  geometry authority: a later attach resize or TUI viewport change still wins,
  exactly as before. Plain output is one line with the canonical terminal id,
  previous dimensions and new dimensions; `--json` reports `selector`,
  `previous`, `dimensions` and `new` dimensions (plus `instance_id` and `id`).
  Exit codes mirror `kill`: 3 with no running instance, 6 for an unknown/stale
  selector and 0 on success. It never auto-starts a server.
- `transcript` resolves one selector and reads that terminal's recording file
  locally; the IPC request returns only the recording id, path and state, never
  the file contents or base64. Plain rendering decodes output bytes lossily in
  record order, shows input as `[input:<origin>] <text>`, resize as
  `[resize <cols>x<rows>]`, and recording loss as
  `[recording gap: <dropped_events> events, <dropped_bytes> bytes]` (gaps are
  never silently omitted). By default it prints only the last 2,000 rendered
  lines; `--tail <lines>` changes that bound and `--tail 0` prints the whole
  recording. When anything is omitted — including when the bound splits a
  record mid-record — plain output starts with one marker line
  `[transcript truncated: showing last <shown> of <total> lines]`; when nothing
  is omitted there is no marker, and `--tail 0` never reports truncation.
  `--json` emits one object with recording id, state, complete flag, path,
  `truncated`, `total_lines`, `shown_lines` and the bounded records (`seq`,
  `timestamp`, `kind`, `origin` where present, and decoded `text`) with no
  base64. A partial final line from a live writer (which flushes about once per
  second) is skipped rather than treated as an error. Missing, disabled or failed recordings produce a clear stderr
  error and distinct exit codes (14, 15 and 16) with no empty success;
  incomplete recordings still render with `complete: false`. `transcript`
  never auto-starts a server and works for an exited-but-retained terminal
  while its selector still resolves.
  Recordings contain raw terminal input (including typed passwords) and raw
  output, with no secrets filter. Treat recording files like shell history.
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
- `events [--instance <prefix>]` connects to one running instance and streams
  its terminal lifecycle events as NDJSON to stdout, one JSON object per line,
  flushed per event. With no selector it requires exactly one running instance;
  multiple instances are rejected as ambiguous, naming their ids. `--instance`
  selects one instance by unique id prefix (8 to 32 lowercase hex characters,
  like terminal selectors). It never auto-starts a server or creates terminals;
  complete discovery with no instance exits 3. The command exits 0 on Ctrl+C or
  client disconnect, and exits 0 after receiving the final `server_stopping`
  event. If the server dies without sending `server_stopping`, it exits 5 with
  a stderr note. If the subscriber falls behind and the server disconnects it,
  the client notes the dropped count on stderr and exits 5.

  Event envelope: `{"seq": <u64>, "ts": <rfc3339-utc>, "instance_id":
  <id>, "type": <name>, "terminal_id": <qualified-id when applicable>,
  ...payload}`. `seq` is monotonic per instance from server start; consumers
  can detect a gap by comparing consecutive `seq` values. The first line is
  always `subscribed`, carrying `terminals`: an array with the same terminal
  fields as `list --json` at subscription registration. Snapshot and
  subscription registration are atomic with respect to event emission on the
  server's application thread, so a subscriber needs no separate list call and
  misses nothing between the snapshot and live stream. V1 event types are:
  - `subscribed`: `{terminals: [...]}` current-terminal snapshot.
  - `terminal_created`: `terminal_id` plus summary fields `title`, `status`,
    `dimensions`, `placement`, optional `headless`, and `exit_code`,
    `exit_signal`, `exited_at`.
  - `terminal_exited`: `terminal_id`, `exit_code` (effective: the process code
    or `128+signal` for signal deaths), `exit_signal` (canonical signal label
    such as `"SIGKILL (9)"` or `null`) and `exited_at`.
  - `terminal_removed`: `terminal_id` and `reason` (`"killed"` or
    `"dismissed"`).
  - `server_stopping`: final event before a graceful stop; terminals that
    actually die during shutdown emit `terminal_exited` before it, while
    per-terminal `terminal_removed` events are not emitted for shutdown
    teardown.
  - `lagged`: best-effort final synthetic event with `dropped` naming how many
    events were dropped before a slow subscriber is disconnected.

  A terminal's `terminal_exited` always precedes its `terminal_removed`
  (including `kill`); dismissing/removing an already-exited terminal emits only
  `terminal_removed` because `terminal_exited` already fired. Renames/title
  changes, placement changes, output and input are not v1 events. Unknown
  future event types and additive
  payload fields must be skippable: consumers should dispatch on `type` and
  ignore types/fields they do not recognize while still advancing on `seq`.

  V1 caps: at most 8 simultaneous subscriptions shared by `events`,
  `frames`, terminal attach and workspace attach, independent of the 4 request connection slots and 4 transport
  workers. Each event subscriber has a bounded queue
  of 64 events or 256 KiB; a subscriber that falls behind is disconnected
  rather than blocking application ticks, input delivery, other subscribers or
  ordinary request commands, which keep full request capacity. Established
  subscriptions are exempt from the request connection deadline; a disconnected
  client's subscriber slot is freed promptly even when no events occur.
- `frames <selector> [--instance <prefix>]` streams full live screen
  snapshots as NDJSON, one JSON object per line, flushed per message. With
  multiple running instances, use `--instance` with a unique 8–32 character
  lowercase hexadecimal instance prefix. Without it, the command reports
  the ambiguous instance ids and exits 2. The terminal selector is resolved
  within that instance with the same rules as `capture`. The client exits 3
  with no running instance, 6 for an unknown terminal and 5 for a failed-start
  terminal.

  The first message is `{"type":"subscribed","seq":N,"terminal":{...}}`.
  The terminal summary has the same fields as a terminal in `list --json`.
  The next message is the current full frame.

  ```text
  {"type":"frame","seq":N,"cols":C,"rows":R,"cursor":[x,y],"scrollback":S,"history":H,"lines":[[cell,...],...]}
  {"t":"text","fg":color,"bg":color,"m":modifier_bits,"w":false,"wc":false,"s":false}
  ```

  The frame has `rows` physical rows with `cols` cells each. Cursor
  coordinates are zero-based and the cursor is `null` when hidden.
  `scrollback` is the viewport offset in rows and is zero for the live
  view. `history` is the number of available history rows. A cell contains
  its UTF-8 text (including combining marks), foreground, optional
  background (`null` if absent), modifier bits, wide-glyph flag (`w`),
  continuation flag (`wc`) and selection flag (`s`, false in the live
  stream). Modifier bits are the ratatui mask. The emulator emits bold (1),
  italic (4), underline (8) and reverse (64).

  Colors are unsigned integers. Values 0 through 15 name Black, Red, Green,
  Yellow, Blue, Magenta, Cyan, Gray, DarkGray, LightRed, LightGreen,
  LightYellow, LightBlue, LightMagenta, LightCyan and White, in that order.
  Value 16 means Reset. An Indexed color is `17 + index` (17–272).
  An RGB color is `273 + (red * 65536 + green * 256 + blue)`. These ranges
  preserve the distinction between named, indexed and exact RGB colors.

  Ordinary frames are produced on application ticks when the emulator may
  have changed. Each frame is a full replacement and `seq` increases
  within a subscription. A gap means one or more frames were replaced
  before delivery. An idle screen produces no output. Each subscriber has a
  single replaceable ordinary frame slot and an ordered queue for the
  initial and final messages. A write stalled past 250 ms closes that
  subscription. Each IPC message is limited to 8 MiB. An oversized frame
  closes the subscription with a structured `too_large` error and CLI
  exit 9.

  A terminal exit sends a final screen frame followed by
  `{"type":"terminal_exited","seq":N,"exit_code":C,"exit_signal":S}`.
  The code is the process exit code, or `128+signal` for Unix signal deaths.
  The signal is the canonical name and number (for example `"SIGKILL (9)"`)
  or `null`. Graceful server shutdown closes open streams with
  `{"type":"server_stopping","seq":N}`. Either notice, Ctrl+C or a closed
  stdout pipe ends the client with exit 0. If the stream closes without a
  terminal or server notice, the client exits 5 and explains on stderr.
- `server stop` stops one running gevh instance after terminating all owned
  terminals and removing its descriptor; its plain receipt names the instance
  id and `--json` prints `{"instance_id": "..."}`. With no selector it rejects
  multiple running instances as ambiguous, naming every matching instance.

## Fullscreen attach

### Workspace

`gevh attach [--instance <prefix>]` opens the fullscreen workspace of a
running headless instance and forwards keyboard, mouse and paste input.
It never starts a server. With no running headless instance it exits 3.
With multiple headless instances it names their IDs and exits 2 unless
`--instance` selects one. An explicit TUI target exits 2. Attach refuses
to choose while discovery is incomplete.

One workspace viewer is allowed per instance. A second viewer receives
`busy`, and the workspace viewer uses one of the eight shared subscriber
slots. The latest accepted resize sets the workspace size. Press **Ctrl+]**
to detach and leave the server, workspace and terminals running at their
current size. Reattach starts with a fresh workspace frame.

Headless settings start from defaults. Settings and layout changes last
for the session and are not saved. Confirming quit in the workspace stops
the headless server. On graceful server stop, the viewer shows the final
frame, handles pending clipboard actions, restores the host terminal and
exits 0. If the connection closes unexpectedly, it restores the host
terminal and exits 5.

### Single terminal

`gevh attach <selector> [--instance <prefix>]` opens a terminal fullscreen.
Press **Ctrl+]** to detach and leave the terminal running. Ctrl+C, Ctrl+Z
and Ctrl+\ go to the attached terminal. The client prints the terminal name
and detach chord before switching screens, then restores the host terminal
when it leaves.

Instance and selector resolution follow `gevh terminal frames`. With no
instance the command exits 3. With multiple instances it names the matching
ids and exits 2 unless `--instance` selects one. An unknown terminal exits 6.
An older server returns `unknown_operation` and attach exits 9 before
sending any input or resize.

The client's initial size and subsequent resizes set the server PTY and
emulator size. Both clients keep rendering when two are attached to the same
terminal. The last resize applied wins, and the size stays in effect after
detach. During a size transition the client clips or pads the latest frame
to fit the host. Mouse events use zero-based coordinates in the visible
grid. Padded cells ignore mouse input, and wheel input goes to the child
while it has mouse reporting enabled. Input from attach is recorded with
`origin: "attach"`.

### Terminal attach IPC

The v1 request uses `op: "attach"` and the same qualified terminal `id` as
`subscribe_frames`. After the server acknowledges with `subscribed`, the
same connection carries screen frames and lifecycle notices from the server
and structured input from the client. Both directions prefix UTF-8 JSON
messages with a four-byte big-endian byte length. Server messages follow the
`frames` schema and its 8 MiB bound. The client can skip superseded frames.

| Client message | Shape |
|---|---|
| Key | `{"type":"key","event":{"code":{"Char":"a"},"modifiers":"","kind":"Press","state":""}}` |
| Mouse | `{"type":"mouse","event":{"kind":{"Down":"Left"},"column":4,"row":2,"modifiers":""}}` |
| Paste | `{"type":"paste","text":"line one\nline two"}` |
| Resize | `{"type":"resize","cols":120,"rows":40}` |
| Detach | `{"type":"detach"}` |

Key and mouse events use Crossterm 0.29's serde shapes. Named key codes
include `"Up"` and `"Enter"`. Key modifiers and state use pipe-separated
flag names such as `"CONTROL | SHIFT"` and `"KEYPAD"`. Key kinds include
`"Press"` and `"Repeat"`. Mouse kinds include `"Moved"`, `"ScrollUp"`
and button events such as `{"Up":"Left"}`. The server encodes input in FIFO
order using the emulator's current modes, including application cursor keys,
bracketed paste, and mouse reporting. Paste uses the existing 16 MiB
UTF-8 input limit and control-character validation. The client-to-server
message bound is 32 MiB plus 128 bytes for JSON escaping and framing fields.
An invalid or oversized paste reports an error. Resize is limited to
geometry that fits the frame cell bound, with a two-column emulator minimum.

On terminal exit the client renders the final frame, restores the host,
prints the effective exit code and any signal, and exits 0. A graceful stop
prints a server stopping message and exits 0. An unexpected disconnect
prints an error and exits 5.

## Trust boundary

Terminal access is a **same-user** local channel. Each running instance
exposes a local endpoint — a Unix domain socket on Unix, a named pipe on
Windows — authorized for the current user only (private runtime directory
and socket ownership/mode on Unix; an explicit current-user DACL and
local-client check on Windows). There is no network listener, no remote
access, no accounts and no per-request approval.

Terminal content may be sensitive, and it is not encrypted between
processes of the same user. Any program running as your user can list,
capture, stream screens, subscribe to lifecycle events, type into, create,
resize, read transcripts of and kill terminals — the same trust you already
place in programs that can read your files and session recordings. Terminal
recordings contain raw input (including typed passwords) and raw output with no
secrets filter; treat recording files like shell history. Do not run gevh
terminals containing secrets you would not expose to other same-user
processes.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 2 | Invalid command line or malformed terminal identifier |
| 3 | No running gevh instance |
| 4 | A live instance reported an empty terminal inventory |
| 5 | Terminal unavailable, or an established `events`, `frames` or `attach` stream closed unexpectedly |
| 6 | Qualified terminal or instance identity is stale/unknown |
| 7 | Discovery could not run (I/O or runtime-root failure) |
| 8 | Discovery or request deadline exceeded, or `wait` timeout (no stdout receipt) |
| 9 | Other local IPC request/protocol or capture failure |
| 10 | Input rejected before delivery (validation, queue full or exited) |
| 11 | Input cancelled before delivery |
| 12 | Input delivery failed or was only partially written |
| 13 | Input delivery outcome unknown; never automatically retried |
| 14 | Terminal transcript recording file is missing |
| 15 | Terminal transcript recording is disabled (input and output capture off) |
| 16 | Terminal transcript recording failed |

`gevh terminal wait` propagates the terminal's own exit code as its process
exit code, so codes can collide with this client's status codes (notably a
terminal exiting 8 versus a gevh wait timeout exiting 8). The receipt on stdout
distinguishes them: a terminal exit (including code 8, or a pattern exit-before-
match receipt on exit 6) writes a receipt, while a timeout exits 8 with stderr
only and no receipt on stdout. Unix signal deaths use the conventional
`128+signal` code, so `SIGKILL` (9) propagates as 137; `exit_signal` records the
signal name and number and the plain receipt notes the signal. `events` uses
exit 5 when an established event stream ends without `server_stopping` (server
died without notice) or when the server disconnects it as lagged, with a clear
stderr note.
