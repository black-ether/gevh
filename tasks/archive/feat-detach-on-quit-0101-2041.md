Agent: pi
Start time: 2027-01-01 20:41 +0800
End time: 2027-01-01 20:59 +0800

- Outcome: Plain gevh now ensures/attaches a persistent headless workspace by default, with a three-way Quit choice (Detach default, Close, Cancel); verified with focused tests and clippy clean on touched files.

## Requirements checklist

- [x] Branch feat/detach-on-quit from main @ 95068f0
- [x] Plain gevh persistent by default: launch ensures headless server (auto-start hidden if absent, reusing terminal new auto-start mechanism) and attaches to its workspace
- [x] If server already runs, attach to it instead of starting a second workspace; second simultaneous viewer keeps today's busy behaviour
- [x] Quit opens choice: Detach (default focus; viewer exits, server and panes keep running), Close (stop server and panes, existing confirm semantics), Cancel
- [x] Explicit modes (--headless, gevh attach, terminal subcommands) unchanged
- [x] Update assertions where launch/quit behaviour changed; focused coverage for quit choice
- [x] Acceptance: pane process survives quit-Detach with screen intact on reopen; Close stops everything; Cancel no-op
- [x] Clippy clean on touched files, tests pass
- [x] Task record written and archived
- [x] Commit and push

## What changed

- `src/main.rs`: plain `gevh` now checks interactive stdout, ensures the shared headless server and attaches its workspace instead of starting a local App/TUI; explicit `--headless`, `gevh attach`, `terminal` and local session/stress/option paths remain separate.
- `src/ipc/cli.rs`, `src/ipc/mod.rs`: added `ensure_default_workspace_server` and `run_default_workspace`, reusing the existing locked, detached auto-start helper with a generic ambiguity label; exported the launcher.
- `src/app.rs`, `src/app/terminal_recording.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/app/panes.rs`, `src/ui.rs`: added `QuitChoice`/`quit_focus`/`detach_requested`, three-button quit modal defaulting to Detach, keyboard/mouse selection, Cancel no-op and Close forwarding to existing `accept_quit_confirmation` semantics (save failures keep Close focused). Added `quit_buttons` hits.
- `src/ipc/workspace.rs`, `src/ipc/workspace/frames.rs`, `src/ipc/workspace/view.rs`, `src/ipc/server/workspace.rs`, `src/ipc/attach.rs`, `src/ipc/cli.rs`: workspace host consumes Detach, sends a new `detached` workspace frame, and releases the viewer without quitting the server; client reports Detach as clean exit.
- Tests: added `src/app/quit_choice_tests.rs`; updated quit assertions in `layout_tests.rs`, `terminal_recording_tests.rs`, `main.rs`; extended workspace view test for Cancel, Detach persistence/reopen and Close shutdown; added default-workspace auto-start/reuse test in `src/ipc/tests.rs`. Fixed pre-existing clippy warnings in touched `input_mouse.rs`/`ipc/cli.rs` lines.

## How

Implemented at the shared App/workspace boundaries rather than in a separate plain-mode viewer: App raises the choice modal and raises `detach_requested`; the workspace renderer translates that into a server-originated `detached` frame and viewer teardown while leaving the headless App and PTYs running. Close uses the existing quit confirmation path so note conflicts/save failures and terminal termination are unchanged. Plain launch reuses `auto_start_headless` (lock/discovery/spawn/readiness) and then calls the existing workspace attach view, so warm launches and second-viewer Busy behavior follow existing paths.

## Verification

- `cargo check --all-targets`: passed.
- `cargo test --all-targets`: 1343 passed, 27 ignored, 9 failed only in shell-startup timing tests under heavy parallel load (8 `app::detached_tests` + `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`); reran `cargo test --lib app::detached_tests -- --test-threads=1` (13/13 passed) and the shell identity test individually (passed).
- Focused final tests: `app::quit_choice_tests` 2/2, `ipc::workspace::view::tests::workspace_client_forwards_input_and_preserves_terminal_on_reattach` passed (Cancel no-op, Detach default keeps process/screen and reopens, Close stops terminal/server), `ipc::tests::default_workspace_server_auto_starts_hidden_once_and_reuses_existing_instance` passed, `cli_new_` 7/7 passed, `app::layout_tests::enter_defaults_to_detach_and_close_needs_selection` passed, `cargo test --bin gevh` 13/13 passed.
- `cargo clippy --all-targets`: no warnings in touched files after cleanup (remaining warnings are pre-existing in untouched files).
- `cargo fmt -- --check`: no formatting diffs in touched files (repository has pre-existing diffs elsewhere).
- Acceptance covered by workspace/view test: a pane terminal stays Running with its capture containing `KEY_PASTE` after quit-Detach, reconnect receives a fresh frame, and selecting Close empties workspace shells and stops the server.

## Left over

N/A. Out-of-scope restore/respawn, named sessions and remote were not attempted.

## Original prompt
Follow Flowork.
On gevh, new branch feat/detach-on-quit from main @ 95068f0: make plain gevh persistent by default. Launch ensures the headless server (auto-start hidden if absent, reusing the terminal new auto-start mechanism) and attaches to its workspace; if a server already runs, attach to it instead of starting a second workspace (second simultaneous viewer keeps today's busy behaviour). Quit opens a choice — Detach (default focus; viewer exits, server and pane processes keep running), Close (stop server and panes, existing confirm semantics), Cancel. Explicit modes (--headless, gevh attach, terminal subcommands) unchanged. Out of scope: restore/respawn after server death, named sessions, remote. Acceptance: process started in a pane survives quit-Detach and is still running with screen intact on reopen; Close stops everything; Cancel is a no-op. Update assertions where launch/quit behaviour changed, focused coverage for the quit choice, clippy clean on touched files, task record written. commit and push when done.