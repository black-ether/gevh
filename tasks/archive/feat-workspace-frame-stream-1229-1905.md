Agent: Codex
Start time: 2026-12-29T19:05:14.3988038+08:00
End time: 2026-12-29T19:27:55.9699742+08:00

- Outcome: Implemented slice 6c1a on `feat/workspace-attach` from verified `origin/main` at `24b29d91e638c9185bc1fb74d111d52384d673f0`. The headless server branch is merged into that base. Delivery is a single feature commit for `origin/feat/workspace-attach`.

## Requirements checklist

- [x] Headless-only workspace attach, geometry validation and shared subscriber limits.
- [x] App-thread rendering, typed keyframes and deltas, and hit revisions.
- [x] Ordered clipboard effects and bounded connection lifecycle.
- [x] Focused verification and sparse frame sizes. One closing implementation commit for push.

## What changed

- `src/ipc/workspace.rs`, `src/ipc/workspace/frames.rs`, and `src/ipc/server/workspace.rs` implement the renderer, typed workspace wire bodies, mailbox, and duplex connection lifecycle.
- `src/main.rs`, `src/ipc/app.rs`, and `src/ipc/server.rs` integrate workspace rendering with the headless loop, subscriber admission, and graceful shutdown. `src/ipc/protocol.rs`, `src/ipc/mod.rs`, and `src/ipc/attach.rs` add the operation and reuse existing protocol and attach bounds.
- `src/app.rs`, `src/bsp.rs`, and `src/selection.rs` compare mouse geometry and target identities. `src/pty.rs` and `src/pty/emulator/mod.rs` expose the existing wire colour and modifier encoders.
- `src/ipc/workspace/frames/tests.rs` adds the focused conformance client and regression cases. `src/ipc/tests.rs` shares the isolated runtime helper and adds the operation to existing exhaustive test dispatchers.

## How

- Protocol v1 accepts `attach_workspace` with strict `{"cols":240,"rows":70}`-style JSON in `text`. The server checks headless status, admits one workspace viewer against the existing shared subscriber limit, and accepts resize, resync and detach on the established connection.
- The headless loop dispatches IPC and ticks the App before running the existing draw. The in-memory backend reads the completed buffer and records the frame cursor. The renderer advances `hit_revision` when mouse geometry, identities, or modal routing changes. The writer converts the owned grid into typed wire cells, including underline colour and wide-cell continuations. Unsupported Ratatui diff options produce a structured error.
- Length-prefixed JSON carries `subscribed`, `keyframe`, `delta`, `effect`, and final `server_stopping` with per-connection sequence numbers. A delta names the last successfully written frame as its base. Initial geometry, resize, resync, and frame replacement force keyframes. Damage runs cover connected wide-glyph spans in both grids. The writer uses a keyframe for a hit-only revision, an unchanged shutdown render, or damage covering at least half the grid.
- Pending resizes coalesce to the latest geometry. The queue holds at most four pending renders and 8 MiB of pending clipboard text. Renders with clipboard effects are FIFO barriers. The writer enforces the serialized frame cap, reports effect overflow as a structured disconnect, and uses the existing 250 ms write deadline. Shutdown publishes the final workspace render and its effects before the stopping notice.

## Verification

- `cargo check --all-targets` passed on Windows.
- `cargo test --lib -- 'ipc::workspace::' 'ipc::server::screen_queue_replaces_ordinary_frames_and_preserves_initial_and_final_order' 'ipc::tests::protocol_version_instance_operation_and_frame_errors_are_structured' 'ipc::tests::subscribe_old_server_is_structured_unknown_operation_and_old_request_shape' --nocapture` passed 12 tests. This includes nine workspace tests and three existing queue/protocol checks.
- At 240×70, opening Settings changed 528 cells. The same grid encoded as a 42,364-byte delta or a 1,232,463-byte keyframe. Both sizes are JSON bodies. Length prefixes add four bytes to each.
- `cargo clippy --all-targets --jobs 1` passed with existing diagnostics outside the changed code. `cargo fmt --all -- --check` exited 1 on both the base and feature branch with exactly the same 133 pre-existing formatting hunks. `git diff --check` passed.
- `cargo build --release --bin gevh` passed at the base and on the feature branch. The Windows release binary grew from 8,159,232 to 8,224,256 bytes, an increase of 65,024 bytes.
- Two isolated Windows release smokes used an ordinary named-pipe client. The base replied with structured `unknown_operation`. The new headless process subscribed and sent a 240×70 keyframe, retained a live terminal across detach, granted a fresh keyframe on reattach, and sent the final frame and stopping notice before exiting. The temporary smoke files and runtime artifacts were removed.
- The only remaining local edit belongs to the owner in `tasks/archive/fix-unix-signal-waitid-1228-2030.md`.

## Left over

- Viewer CLI and rendering, input forwarding and stale-mouse enforcement, host clipboard execution, and other later-slice behavior remain outside 6c1a.
- Full test suites, CI runs and polling, Linux/macOS runtime verification, the performance campaign, and the physical Windows Terminal viewer test were not run.

## Original prompt
