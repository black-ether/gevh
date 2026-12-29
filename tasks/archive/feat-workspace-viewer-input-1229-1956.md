Agent: Codex
Start time: 2026-12-29T19:56:57.8412636+08:00
End time: 2026-12-29T20:19:09.2081070+08:00

- Outcome: Implemented 6c1b on `feat/workspace-attach` from `efa0cefa37beace218b0225d0ff3f22da504648f`. The closing commit contains the workspace viewer, input path and this record.

## Requirements checklist

- [x] Add workspace CLI selection, help, host viewer, frame validation, resync and ordered clipboard effects.
- [x] Forward bounded, ordered input and enforce mouse revisions and gesture lifetime.
- [x] Verify focused tests and Windows smoke, preserve owner's edit, commit and push once.

## What changed

- `gevh attach` opens one running headless workspace. `gevh attach <selector>` retains terminal attach. Discovery fails closed, lists ambiguous headless instance IDs, and rejects an explicit TUI target before opening a stream. Help describes the session-only settings.
- The viewer reuses terminal attach's raw-mode, alternate-screen, bracketed paste, mouse capture, Windows input and restoration paths. It validates and applies frames on the reader, renders the latest applied grid and cursor, and executes ordered clipboard effects through the TUI clipboard implementation.
- Files touched
  - CLI, protocol and shared host paths — `src/ipc/cli.rs`, `src/ipc/client.rs`, `src/ipc/protocol.rs`, `src/ipc/attach.rs`, `src/ipc/attach/view.rs`, `src/host_input.rs`, `src/pty.rs`.
  - Workspace transport, rendering and app dispatch — `src/ipc/server/workspace.rs`, `src/ipc/workspace.rs`, `src/ipc/workspace/frames.rs`, `src/ipc/workspace/view.rs`, `src/ipc/app.rs`, `src/main.rs`.
  - Focused coverage — `src/ipc/workspace/tests.rs`, `src/ipc/workspace/view/tests.rs`, `src/ipc/workspace/frames/tests.rs` and the CLI tests in `src/ipc/cli.rs`.

## How

- Workspace input adds typed `key {event}`, `mouse {event, displayed_frame_id, hit_revision}` and `paste {text}` messages. Resize, resync, detach and all 6c1a server frame shapes retain their wire fields. The reader applies an entire valid delta against the exact applied base and requests one keyframe when recovery is needed. Clipboard effects use their own FIFO with a 256-effect and 8 MiB pending text limit.
- The server input handoff holds up to 128 queued inputs and 16 MiB of queued paste text, the existing single-paste limit. The framed reader can hold one additional input and its wire body while applying socket backpressure. An ordered detach can follow a full queue. The app consumes up to 32 inputs per poll. Only adjacent resizes or adjacent mouse move/drag events with the same kind, button, modifiers and revision may coalesce.
- Mouse down, move and wheel require the current hit revision. A matching-button drag and release remain pinned across revision changes. Resize keeps the pin and subsequent motion uses the resized geometry. Rendered text selections clear on geometry changes as before.

## Verification

- `cargo test --lib -- 'ipc::workspace::' 'workspace_attach_' 'attach_detach_chord_is_consumed' 'attach_old_server_is_structured' --nocapture` passed 19 focused tests with 1,294 filtered out. Coverage includes real IPC attach, settings, menu click and wheel, keyboard and paste into a live shell, resize, stale and pinned mouse gestures, resync, effects, discovery, reattach and shutdown.
- `cargo check --all-targets`, `cargo clippy --all-targets --jobs 1` and `git diff --check` passed. Clippy reports existing warnings. `cargo fmt --all -- --check` exits 1 with the same 133 pre-existing hunks as the archived base under a normalized output comparison.
- `cargo build --release --locked` passed on base and feature. The Windows release executable grew from 8,224,256 to 8,398,848 bytes (+174,592).
- Windows ConPTY smoke passed with the release executable. Empty discovery returned 3. Workspace attach displayed Settings, handled resize, detached with exit 0 and left the terminal running. The selector form still attached to the single terminal. A fresh workspace viewer recovered Settings, forwarded Ctrl+C into the quit confirmation, and exited 0 with server stopping. Abrupt server loss returned 5. The alternate screen and original console input mode were restored on detach, stop and loss.
- The owner's unstaged `tasks/archive/fix-unix-signal-waitid-1228-2030.md` edit retained SHA-256 `1A307A1BC5D27F8BB15597166223F888DF9CC1673C83D009C7CE8DB53FA36617`. Task-owned scratch was removed.

## Left over

- Not run — full suites, CI dispatch or polling, Linux/macOS runtime, a physical Windows Terminal session, and benchmark or performance campaigns.
- Remaining working-tree change belongs to the owner and is listed above.

## Original prompt
