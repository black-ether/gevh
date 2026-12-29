Agent: Codex
Start time: 2026-12-29T20:27:44.9862825+08:00
End time: 2026-12-29T20:50:26.7014556+08:00

- Outcome: Completed 6c1c on `feat/workspace-attach`, based on `637db9a45a90007e3bc47acc1d6dfe4c689adb90`. The closing commit includes lifecycle hardening, focused coverage and workspace attach documentation.

## Requirements checklist

- [x] Harden viewer/server disconnect, shutdown and input backpressure without changing workspace frame shapes.
- [x] Audit focus and wall-scroll hit revisions and synchronize the workspace lifecycle test.
- [x] Update terminal access docs and help, verify focused paths and smoke, preserve owner's edits, commit and push once.

## What changed

- Transport, lifecycle and client — `src/ipc/protocol.rs`, `src/ipc/server.rs`, `src/ipc/server/workspace.rs`, `src/ipc/app.rs`, `src/ipc/workspace.rs`, `src/ipc/workspace/view.rs` and `src/app/input_mouse.rs`.
- Focused tests — `src/ipc/workspace/tests.rs`, `src/ipc/workspace/frames/tests.rs` and `src/ipc/workspace/view/tests.rs`.
- Workspace help and documentation — `src/ipc/cli.rs`, `docs/TERMINAL-ACCESS.md` and `README.md`.

## How

- The server reader observes disconnect while ordered detach is queued and checks the peer during input backpressure. A blocked input queue or partial input transfer has a two-second bound. Ordinary input keeps its 128-event and 16 MiB queued paste limits, with at most 32 events dispatched per app poll. Output retains the 250 ms per-frame write deadline.
- Direct endpoint shutdown closes the workspace mailbox before cancelling transport. Graceful stop reserves a final keyframe and its clipboard effects behind previously accepted output. The viewer reads through recovery and drains output even after an input write fails. Detach restores the host before a single bounded close wait.
- Viewer loss clears an unfinished workspace gesture. A mouse button already reported to a child is released through the existing mouse path. Focus changes and scrolling to different visible wall tiles already change the projected targets, as verified by stale click and wheel cases. The hit projection and wire message shapes needed no edits.
- The flaky lifecycle test waits for resize and resync admission before rendering and uses socket-sized frames for ordering checks. The 240×70 delta check uses the app renderer and codec directly. Read and write deadlines were not increased.

## Verification

- Reproduced the base leak with `cargo test --lib workspace_closed_peer_releases_ordered_detach -- --nocapture`. It timed out with the writer parked behind ordered detach after EOF. The same regression passed after the fix, including the full input queue and a paste at the 16 MiB limit.
- `workspace_disconnect_in_each_stream_phase_releases_the_pair_of_workers` covers disconnect before keyframe, during a delta with an effect behind it, during resync, during coalesced resize, and with a full input queue. It verifies worker and permit release, replacement keyframes, partial input timeout, direct shutdown and runtime directory cleanup.
- `workspace_dispatch_yields_with_a_full_queue_and_consumes_detach_in_order` verifies the per-poll input budget and FIFO detach. `workspace_checks_headless_and_slow_viewer_releases_its_slot` verifies terminal list and run delivery and an independent event subscriber while the workspace output is stalled.
- `workspace_shutdown_reserves_final_frame_behind_full_clipboard_queue` and `headless_workspace_stream_lifecycle` verify final frame, clipboard effects and stopping order with pending output and input. `workspace_client_forwards_input_and_preserves_terminal_on_reattach` and `workspace_viewer_reports_structured_error_and_silent_loss` cover confirm-quit, structured errors and silent loss. PTY smoke checked host restoration.
- `workspace_shares_the_subscriber_limit_with_terminal_events` verifies the shared cap of eight. The lifecycle and viewer tests verify structured busy and fresh admission. `workspace_existing_hit_targets_reject_stale_mouse_after_focus_and_wall_scroll` checks focus, changed wall targets and rejection of stale mouse events. Selector attach and its detach chord are covered by regression tests and smoke.
- `cargo test --lib -- 'ipc::workspace::' 'workspace_attach_' 'attach_detach_chord_is_consumed' 'attach_old_server_is_structured' --nocapture` passed 25 on Windows (1,294 filtered). The same command with `--offline --locked` passed 25 on WSL Debian Linux (1,303 filtered). The Linux command `cargo test --offline --locked --lib headless_workspace_stream_lifecycle -- --nocapture` passed three additional times.
- `cargo check --all-targets` passed on Windows, and `cargo check --offline --locked --all-targets` passed on Linux. Windows `cargo clippy --all-targets --jobs 1` passed with existing warnings. `cargo fmt --all -- --check` exited 1 on base and feature with identical normalized output for 133 pre-existing hunks. `git diff --cached --check` passed.
- `cargo build --release --locked` on Windows and `cargo build --offline --locked --bin gevh` on Linux passed. Isolated Windows ConPTY and Linux PTY smoke verified workspace resize, detach and reattach, terminal survival, selector attach, confirm-quit with exit 0, abrupt server loss with exit 5 and restoration of the alternate screen and input mode. Task scratch was removed on both platforms.
- The owner's Unix signal task edit remains unstaged and its SHA-256 still matches `1A307A1BC5D27F8BB15597166223F888DF9CC1673C83D009C7CE8DB53FA36617`. The owner's edits to the archived 6c1a and 6c1b records remain unstaged too.

## Left over

- Not run — full test suites, CI dispatch or polling, Hana/S evaluation, Windows benchmarking, physical Windows Terminal testing, macOS or other acceptance platform runtime tests, and merge.

## Original prompt
Follow Flowork
6c1c prompt — workspace attach lifecycle hardening
Paste-ready. Slice 3 of 3; long contract stays in
GEVH-WORKSPACE-ATTACH-6C1-BRIEF-S.md.

Implement 6c1c: lifecycle hardening and docs for workspace attach on
feat/workspace-attach, based on 6c1b commit 637db9a. Preserve
the owner's uncommitted
tasks/archive/fix-unix-signal-waitid-1228-2030.md edit untouched.
No new user-visible features; close failure paths.
Read first: src/ipc/workspace.rs, src/ipc/workspace/view.rs,
src/ipc/server/workspace.rs, workspace tests under
src/ipc/workspace/, docs/TERMINAL-ACCESS.md, README attach
mentions.
Harden
Viewer death at every point: before first keyframe, mid-delta,
   with queued input/effects, during resync, during resize storm.
   Slot and subscriber permit release promptly; next viewer attaches
   with fresh keyframe; server/terminals unaffected; no orphan
   threads/processes/descriptors.
Slow/stuck viewer: bounded disconnect without stalling app loop,
   terminal IPC (list/run), or other subscribers. Input flood
   (keys, mouse drag, paste at bound) stays bounded and fair;
   detach ordered after a full input queue still completes or the
   viewer exits bounded with host restored.
Server stop and confirm-quit while attached, including with
   queued effects/input: final frame, effects, server_stopping,
   viewer exit 0, host restored. Silent server death: viewer exit
   5, host restored. Structured busy/error exits unchanged.
Second workspace viewer busy while first is live, admitted after
   first detaches/dies. Shared 8-subscriber cap still exact.
Audit hit_revision projection for focus and wall-scroll state:
   add a failing stale-mouse case first if either can make a stale
   click/wheel act on a different target; fix projection only if
   the case is real.
One Linux parallel run flaked
   headless_workspace_stream_lifecycle with Incomplete on a 3 s
   frame read under compile load; single and repeat focused runs
   pass. Make the test deterministic (synchronize on the event,
   not wall-clock luck) or prove the deadline is the contract and
   document why. No blind timeout inflation.
Docs: docs/TERMINAL-ACCESS.md and README/help cover
   gevh attach workspace form, headless-only, no auto-start,
   Ctrl+] detach, one viewer, last-resize-wins, headless settings
   limitation. No marketing claims beyond implemented behaviour.
Out of scope: multi-viewer, TUI attach, auto-start, settings/layout
persistence, OSC 8, RLE/binary, UI redesign, benchmark campaign,
merge.
Focused tests only
New lifecycle cases above, each deterministic and isolated
  (runtime/home), asserting slot/permit release and no orphans.
Existing workspace focused suite still green; terminal attach
  selector form unchanged.
Compile/all-target check, fmt/clippy per repo convention, basic
  smoke. No full suites, no CI polling — acceptance owners run
  Hana/S evaluation, Windows benchmark + physical WT, four-platform
  CI before merge.
Stop and report if hardening needs protocol shape changes, App/UI
refactor, or persistence/startup changes.
Report: branch/base/commits, files touched, each failure path
closed with its test, focused commands/counts, explicit not-run
list. Commit/push once when focused checks pass.