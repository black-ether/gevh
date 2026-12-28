Agent: Codex
Start time: 2026-12-28 23:42:50 +08:00
End time: 2026-12-29 00:25:26 +08:00

- Outcome: Implemented and verified live terminal frame subscriptions on `feat/headless-server`, starting from `79baaf9`.

## Requirements checklist

- [x] Add `gevh terminal frames <selector> [--instance <prefix>]` with NDJSON, capture selector errors, events-style instance selection, and structured old-server errors.
- [x] Coalesce dirty output on application ticks, produce one ordinary snapshot and encoding per changed terminal, and share the bytes across subscribers.
- [x] Bound queues and message sizes, expose delivery gaps, preserve initial and final message order, and reclaim disconnected subscribers during idle and stalled writes.
- [x] Verify effective exit codes, graceful shutdown, no-instance behavior and Ctrl+C.
- [x] Update terminal help and documentation, run focused checks and isolated Windows smoke, then archive and deliver one commit.

## What changed

- `src/pty.rs`, `src/pty/emulator/{mod,alacritty}.rs`, and `src/app/terminal_access.rs` expose a bounded live-screen snapshot source. Emulator feed and resize advance a revision under the emulator lock.
- `src/ipc/frames.rs`, `src/ipc/app.rs`, and `src/main.rs` produce frames on app ticks and consume the existing terminal lifecycle observations. The source holds the emulator without owning the PTY or child, so the final screen remains available after cleanup.
- `src/ipc/{server,protocol,client,cli,mod}.rs` add the v1 `subscribe_frames` operation, typed encoding, bounded subscriber delivery, CLI target resolution, and NDJSON output.
- `src/app/ipc_integration_tests.rs` and `src/ipc/tests.rs` cover capture parity, idle and flood behavior, shared work, cap churn, exit order, selector errors, backpressure and compatibility. Unit tests in the producer, server and emulator cover shared payload identity, sequence gaps, queue order and color ranges.
- `docs/TERMINAL-ACCESS.md` and both CLI help entry points describe the command. The guide includes the schema, color encoding, lifecycle, bounds and exit codes.

## How

- The app hands the producer one replaceable batch per tick. The producer checks revisions and clones the live grid under the emulator lock, then serializes after releasing it. Writers share the immutable serialized frame.
- Frame streams share the eight-subscription cap with events. Each stream preserves its initial messages and has one replaceable ordinary frame slot. Sequence numbers are assigned before the slot can be replaced. IPC messages are capped at 8 MiB and writes at 250 ms.
- A terminal exit uses the existing effective code and signal. The producer gives the reader up to 500 ms to deliver tail output, then enqueues the final snapshot before the exit notice. Server stop closes open frame streams with `server_stopping`. The PTY termination and input delivery paths retain their existing behavior.

## Verification

- Windows focused library suite: `cargo test --lib --jobs 10 --offline -- ipc:: pty:: app::ipc_integration_tests app::terminal_access_tests app::terminal_recording_tests app::detached_tests --test-threads=1` passed 266 tests with 4 ignored. The first unrestricted run caught a reconnect assertion that assumed the producer would retain snapshots without subscribers. The corrected test verifies the required initial frame on each reconnect and the absence of idle frames.
- Windows bin suite: `cargo test --bin gevh --jobs 10 --offline -- --test-threads=1` passed all 12 tests.
- All-target checks: Windows `cargo check --all-targets --jobs 10 --offline` and Windows-host Linux `cargo check --all-targets --target x86_64-unknown-linux-gnu --jobs 10 --offline` passed. The Linux cross-check reported the existing `host_input` dead-code warnings.
- Debian WSL: `cargo test --target x86_64-unknown-linux-gnu --lib --offline --locked --jobs 10 -- screen_frames cli_frames screen_queue screen_frame_color --test-threads=1` passed all 10 tests, including the native Unix SIGKILL exit with effective code 137. `cargo check --target x86_64-unknown-linux-gnu --all-targets --offline --locked --jobs 10` passed with the same existing warnings.
- Isolated Windows release smoke used a private home and runtime. With no instance, `frames` exited 3 and created no runtime. It then showed a run marker, streamed 90 flood frames across 1.493 seconds (59.6 frames/s), and completed `list` plus `run` during the flood in 84.4 ms. The initial and median flood frames were both 484,038 bytes, excluding the newline and IPC prefix.
- In the smoke, `kill` sent the final frame immediately before `terminal_exited` (effective code 1, signal null). Ctrl+C and graceful server stop both ended their clients at exit 0. The tracked server, terminal descendants and subscribers were gone afterward.
- Comparable Windows release link outputs were 7,578,624 bytes before and 7,703,552 bytes after (+124,928 bytes). Another gevh process held the shared release executable open, so Cargo could not promote either linked artifact to the shared output path. The smoke ran the new linked release executable directly.
- `git diff --check` and rustfmt for the new frame module passed. CI for the pushed branch is pending. [Workflow](https://github.com/black-ether/gevh/actions/workflows/ci.yml?query=branch%3Afeat%2Fheadless-server)

## Left over

- The pre-existing edit to `tasks/archive/fix-unix-signal-waitid-1228-2030.md` stays local and unstaged. The pre-existing untracked `gev-What does alpha do_-transcript.md` was absent after the session restart, outside the task edits.
- The task smoke and test scratch paths were removed. The shared build target and running instance were preserved.

## Original prompt
