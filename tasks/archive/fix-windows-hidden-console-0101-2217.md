Agent: pi
Start time: 2027-01-01 22:17 +0800
End time: 2027-01-01 22:32 +0800

- Outcome: Audited the detach-on-quit spawn paths on Windows and made every affected console child use the hidden-console policy. The detached headless server no longer launches visible `git` windows from the restored Changes pane, Windows tests no longer spawn visible `gevh`/git/default-editor windows, and the full test suite passed under a desktop window watcher with zero new visible windows.

## Requirements checklist

- [x] Identify the visible-window spawn paths observed while tests/reproductions ran
- [x] Audit server auto-start, restored terminals, restored Changes polling, metrics, and test fixtures for hidden-console policy
- [x] Add `CREATE_NO_WINDOW` to every unguarded Windows console spawn in scope
- [x] Keep test fixtures from opening the Windows default editor or visible helper consoles
- [x] Acceptance: full test suite run produces zero visible windows on the desktop
- [x] Focused checks pass, clippy/fmt clean on touched files
- [x] Changes committed and pushed
- [x] Task record archived

## What changed

- `src/changes.rs`: the runtime `git` probe now sets `CREATE_NO_WINDOW` on Windows before spawning `git`.
- `src/app/changes.rs`: `open_file_in_editor` sets `CREATE_NO_WINDOW` on Windows; Changes test git helpers route through a hidden `git` command; the Windows edit-file test uses a hidden `where.exe` custom editor instead of opening the default file association.
- `src/app.rs`: the Windows `cmd /C start` path opener sets `CREATE_NO_WINDOW`.
- `src/git_metadata.rs`: the test git helper sets `CREATE_NO_WINDOW`.
- `tests/session_discovery.rs` and `tests/transcript_bundle.rs`: child `gevh` CLI invocations go through a Windows `CREATE_NO_WINDOW` command helper.
- Audited as already compliant and left unchanged: `src/ipc/cli.rs` auto-start (`CREATE_NO_WINDOW | DETACHED_PROCESS | EXTENDED_STARTUPINFO_PRESENT` with explicit handle list), restored terminal shells through portable-pty ConPTY pseudoconsole, `src/metrics.rs` PowerShell sampling (`CREATE_NO_WINDOW`), `src/git_metadata.rs` runtime probes (`CREATE_NO_WINDOW`), and `tests/windows_console_input.rs` isolated console child (`CREATE_NEW_CONSOLE` + `SW_HIDE`).

## How

The restored layout includes a Changes pane. In headless server mode `App::tick` calls `poll_changes`, which synchronously polls the repository every 700 ms when the Changes pane is visible and no watcher exists. `src/changes.rs::git` previously spawned `git` without `CREATE_NO_WINDOW`; because the auto-started server is detached and console-less, each console child could allocate a visible default-terminal window. The same missing policy was found in test subprocess spawns and the Windows Changes test that opened the default editor (VS Code). All console children in these paths now request hidden consoles, while the existing auto-start and ConPTY policies were verified rather than changed.

## Verification

- Baseline: the desktop window watcher caught a new `Chrome_WidgetWin_1|Visual Studio Code` window while running `app::changes::tests` before the fix, and code audit traced the headless Changes poller's unguarded `git` spawn.
- Desktop watcher (10 ms `EnumWindows` + `IsWindowVisible` polling) after the fix: targeted `app::changes::tests`, `git_metadata`, `tests/session_discovery.rs`, and `tests/transcript_bundle.rs` all logged zero new visible windows.
- Isolated production smoke under the watcher: `gevh terminal new` auto-started a hidden headless server with the restored multi-preset layout (including the Changes pane), waited 2.5 s while polling ran, and stopped the server; zero new visible windows and no leftover processes.
- Full suite: `cargo test --all-targets --no-fail-fast -- --test-threads=4` passed — 1354 lib, 15 bin, 1 duration, 8 session discovery, 22 transcript bundle, and 1 Windows console test; 27 ignored. Desktop watcher logged zero new visible windows during the post-fix full-suite run. A repeat run after warning-only test tweaks also passed; its only watcher entries were unrelated user desktop activity (Explorer/tooltips and a user WindowsTerminal bash window), with no `gevh`, `cmd`, `git`, or default-editor windows from tests.
- `cargo clippy --all-targets`: no warnings in touched files.
- `cargo fmt -- --check`: no formatting diffs in touched files.

## Left over

N/A. Earlier reproduction commands had opened Windows Terminal windows manually; those scratch artifacts were removed, all spawned test/server processes were stopped, and no files outside the task's six source/test files were changed.

## Original prompt
