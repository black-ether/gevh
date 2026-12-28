# Terminal access from the CLI

External programs — including AI agents — can discover, inspect and control
the terminals of a running gevh instance through the `gevh terminal`
subcommands. No harness-specific plugin is required; anything that can run a
command and read its output can use them.

```sh
gevh terminal list [--json]
gevh terminal capture <selector> [--wait <seconds>] [--json]
gevh terminal run <selector> <text> [--wait <seconds>] [--json]
gevh terminal send <selector> <text> [--json]
gevh terminal key <selector> <key> [--json]
gevh terminal new [--name <name>] [--cwd <dir>] [--cols <n>] [--rows <n>] [--json] [-- <argv>...]
gevh terminal kill <selector> [--json]
```

A gevh instance must already be running; these commands are short-lived
clients of it and never start the TUI.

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
  characters and extend when needed to distinguish running instances.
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
  running instance; multiple instances are rejected as ambiguous.
- `kill` resolves one selector and terminates that terminal (or dismisses
  an exited/unavailable entry) without confirmation; its receipt names the
  canonical terminal id.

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
| 8 | Discovery or a request exceeded its deadline; partial results may be shown |
| 9 | Other local IPC request/protocol or capture failure |
| 10 | Input rejected before delivery (validation, queue full or exited) |
| 11 | Input cancelled before delivery |
| 12 | Input delivery failed or was only partially written |
| 13 | Input delivery outcome unknown; never automatically retried |
