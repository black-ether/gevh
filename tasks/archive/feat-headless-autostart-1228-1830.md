Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-28T17:54:00+08:00
End time: 2026-12-28T18:30:00+08:00

- Outcome: done — added slice 3 auto-start so cold `gevh terminal new` spawns a detached headless server, waits boundedly for probe-verified discovery, notes the instance id on stderr, and creates the terminal with unchanged stdout receipts/exit codes. Added `--no-auto-start`, runtime-root OS file locking with rediscovery for concurrent races, append-only headless server logs, failure cleanup/timeout reporting, help/docs updates, focused tests, cross-target compile checks, and scripted Windows smoke with two-process concurrency and window-flash watching. Implementation commit `447837b`; closing record commit follows locally, no push.

## Requirements checklist

- [x] Started on `feat/headless-server` at `a4fa89bd21193fdc1644407ca422b130903209a8`; reported clean status before editing; preserved pre-existing work and staged only task paths.
- [x] `terminal new` auto-starts only when discovery is complete with zero live instances; spawns `current_exe --headless` detached, waits ~5s for discoverable/probe-verified server, notes `auto-started headless server <id> (log: <path>)` on stderr only, and leaves plain/JSON receipts and exit codes unchanged.
- [x] Only `new` auto-starts; `list`, `capture`, `run`, `send`, `key`, `kill`, and `server stop` keep exit-3/no-spawn behavior; incomplete discovery and multiple live instances never spawn.
- [x] `terminal new --no-auto-start` strictly parsed and restores exact previous no-instance behavior (exit 3, nothing spawned); help line and description updated.
- [x] Spawn+readiness serialized under `headless-autostart.lock` in the runtime root using `File::try_lock` with bounded retry; discovery reruns after lock acquisition and during post-spawn readiness, so concurrent cold-start callers use one server. Lock is persistent but advisory OS file-lock based, never a stale pid file.
- [x] Detached spawn: stdin NUL/null; stdout/stderr appended to `<runtime-root>/headless-server.log` without truncation; Windows `CREATE_NO_WINDOW | DETACHED_PROCESS` with explicit inheritable-handle list, no console flash and no inherited launcher handles/console; Unix `setsid()` new session/process group; cwd is client working directory and environment is inherited.
- [x] Failure honesty: spawn failure, early server exit, and readiness timeout produce structured non-zero errors naming the log path, create no terminal, and terminate the spawned child; an unresponsive child that remains alive is reported with its pid. Timeout/crash/error releases the OS lock.
- [x] Auto-started server is an ordinary headless instance: descriptor has `headless: true`, list marks it headless, `terminal server stop` stops it, no idle auto-exit, and terminals survive launcher-shell exit.
- [x] `--help` gains `--no-auto-start`; `docs/TERMINAL-ACCESS.md` documents auto-start, opt-out, log/lock locations, failure behavior, and that other commands never spawn. Same-user trust boundary unchanged.

## What changed

- `src/ipc/cli.rs`: added strict `--no-auto-start` parsing and `TerminalCommand::New.auto_start`; added auto-start orchestration with runtime-root prep, exclusive `File::try_lock` retry (25 ms bounded by 6 s), post-lock rediscovery, detached spawn, readiness discovery loop (5 s bound, 25 ms poll), stderr auto-start note, and cleanup/timeout errors. Added append-only log writer (`headless-server.log`), persistent advisory lock file (`headless-autostart.lock`), Unix `setsid()` spawn, and Windows `CreateProcessW` spawn with `CREATE_NO_WINDOW | DETACHED_PROCESS | EXTENDED_STARTUPINFO_PRESENT`, `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (NUL stdin + log stdout/stderr only), and a `WindowsChild` handle wrapper for try-wait/kill. Test-only `CliConfig` hooks for spawn simulation/timeouts. Extended `TERMINAL_HELP`.
- `src/ipc/tests.rs`: added fake headless-server hub and fake process test helpers; added seven focused tests covering cold-start plain/JSON receipts and stderr-only note, stale lock file/log append, `--no-auto-start` and non-new no-spawn behavior, incomplete discovery no-spawn, concurrent cold-start shared server, spawn failure/early exit diagnostics, and timeout termination plus unresponsive-pid reporting.
- `src/ipc/server.rs`: exposed `prepare_runtime_root` as `pub(crate)` for shared runtime-root creation.
- `src/git_metadata.rs`: on Windows, set `CREATE_NO_WINDOW` on the git metadata probes spawned during headless `App::new()`, preventing a console-window flash when the detached server starts.
- `src/main.rs`: updated top-level `--help` `terminal new` line to include `--no-auto-start` and auto-start behavior.
- `src/app/ipc_integration_tests.rs`: updated the existing no-instance `terminal new` test to use `--no-auto-start`.
- `docs/TERMINAL-ACCESS.md`: added auto-start section, lock/log and detach behavior, failure honesty, opt-out, non-new no-spawn guarantee, and updated command usage/bullet.

## How

- Cold `new` discovery is unchanged; only the empty-and-complete branch invokes auto-start. After acquiring the lock, discovery is rerun: a waiting loser sees the winner's server and returns it without spawning or printing an auto-start note. The winner spawns `current_exe --headless`, then polls discovery with short probe budgets until a complete outcome contains a live headless instance whose descriptor pid matches the child, checking child exit each iteration.
- Windows spawn avoids Rust `Command`'s broad handle inheritance by calling `CreateProcessW` with a `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` containing only NUL stdin and the append log handles. This was found and fixed during smoke: without the handle list the detached server held the launcher's redirected stdout file open; a watcher also caught a `git` console child allocating a visible default-terminal window from the console-less server, fixed by `CREATE_NO_WINDOW` in `git_metadata`.
- Locking uses an open file handle with `fs::File::try_lock`; the file persists in the runtime root (skipped by discovery as a non-artifact), and OS lock release handles crashed holders. Timeout kills the spawned child and waits boundedly; if still alive, the error explicitly reports its pid.

## Verification

- Repository/branch: started clean at `feat/headless-server @ a4fa89bd21193fdc1644407ca422b130903209a8`. Implementation commit `447837b` contains only the 7 task source/doc paths.
- Focused Windows lib command: `cargo test --lib --jobs 1 --offline -- --test-threads=1 ipc:: pty:: app::ipc_integration_tests app::terminal_access_tests app::terminal_recording_tests app::detached_tests` → **231 passed, 0 failed, 4 ignored** (1003 filtered out), finished in 83.03s (includes the 7 new auto-start tests).
- Follow-up focused auto-start filter: `cargo test --lib --jobs 1 --offline -- --test-threads=1 ipc::tests::cli_new_` → **7 passed, 0 failed**, 1231 filtered out.
- Windows bin tests: `cargo test --bin gevh --jobs 1 --offline -- --test-threads=1` → **12 passed, 0 failed**; `git_metadata::` test → **1 passed, 0 failed**.
- Cross-platform compile checks: `cargo check --all-targets --jobs 1 --offline` (Windows) passed; `cargo check --target x86_64-unknown-linux-gnu --all-targets --jobs 1 --offline` passed (compiles Unix `setsid` spawn path/tests; only pre-existing `host_input` dead-code warnings). macOS was not compiled locally; no macOS-exclusive code was added beyond the Unix branch.
- `cargo clippy --lib --bins --tests --jobs 1 --offline` completed with repository pre-existing warnings only (no diagnostics in changed files); `rustfmt --edition 2021 --config skip_children=true --check` passed on changed files; `git diff --check` clean.
- Manual help check on rebuilt debug binary: both `gevh --help` and `gevh terminal --help` show `--no-auto-start`.
- Scripted Windows smoke using isolated `HOME`/`USERPROFILE`/`GEV_TMP_DIR`, `target/debug/gevh.exe`, launcher shells that exited after each command, and a visible-window watcher: `SMOKE_RESULTS={"new_visible_windows":[],"main":{"instance_id":"0e6059ce87f100438cda3dea53e36dc3","server_pid":13972,"server_main_window_handle":0,"receipt":"0e6059ce87f100438cda3dea53e36dc3:0\tcold","stderr_note":"gevh: auto-started headless server 0e6059ce87f100438cda3dea53e36dc3 (log: C:\\Users\\ncode\\scripts\\scratch\\gevh\\autostart-smoke\\main\\tmp\\gevh\\runtime\\headless-server.log)","launcher_exited":true,"log_exists":true,"log_startup_line":true,"list_headless":true,"capture_has_echo":true,"second_new_reused_server":true,"stop_exit":0,"list_after_stop_exit":3,"orphans":0},"race":{"instance_id":"213e506de5274cbc9b5978653f396fcf","server_pid":4256,"auto_start_notes":1,"terminals":["race-a","race-b"],"descriptors":1,"stop_exit":0,"list_after_stop_exit":3,"orphans":0}}`. Verified: cold `new --name cold` auto-start stderr note and clean receipt; echo via `run`/`capture`; launcher shell exited while `list --json` still showed one headless instance + cold terminal; second `new --name warm` reused same server (no note, one instance/descriptor); `server stop` exited 0 with instance id, removed descriptor/process, post-stop list exited 3; no orphan debug gevh processes. Two simultaneous cold news from separate shells yielded one server, both terminals, exactly one auto-start note, one descriptor, stop/list-3 cleanup. Window watcher saw zero new visible windows; server `MainWindowHandle` was 0. Scratch smoke files removed afterward.
- Not run: full repository `cargo test --locked --all-targets`; actual Linux/macOS runtime/smoke execution (Linux compile check only); Windows release-binary smoke (used debug binary). Pre-existing `target/release/gevh.exe` process PID 29656 was preserved untouched.

## Left over

- Scope intentionally ends at slice 3: no TUI attach over IPC, no idle auto-exit, no single-instance lock for manually started instances, no log rotation (log appends indefinitely; documented), no automatic cleanup of stale runtime artifacts beyond existing discovery semantics.
- Unix `setsid()` detach and SIGINT/SIGTERM isolation were compiled for Linux but not executed in a Unix runtime locally; macOS was not compiled. Cross-platform CI still needs Windows/Ubuntu/macOS `cargo test --locked --all-targets`.
- Windows smoke used the debug binary because the pre-existing release binary/process remained locked; release behavior shares the same source paths.
- Auto-start timeout cleanup kills the spawned child and leaves any partially-created runtime descriptor to normal stale-descriptor discovery; the unresponsive-pid path reports the live pid instead of force-killing indefinitely.

## Original prompt
