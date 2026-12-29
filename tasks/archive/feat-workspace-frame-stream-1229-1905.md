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
6c1a prompt — workspace frame stream (server only)
Follow Flowork

Long contract stays in
GEVH-WORKSPACE-ATTACH-6C1-BRIEF-S.md; this is slice 1 of 3.

Implement 6c1a: server-side workspace frame stream for gevh. No
viewer CLI yet.
Base: `origin/main @
24b29d91e638c9185bc1fb74d111d52384d673f0` (headless-server merged
2026-12-29). Create feat/workspace-attach from origin/main.
Preserve any pre-existing uncommitted user changes, including
tasks/archive/fix-unix-signal-waitid-1228-2030.md.
Read first: src/main.rs headless loop (~459) and TUI loop (~1080),
src/ui.rs:24 draw, src/app.rs:335 HitRects and :636 App,
src/ipc/protocol.rs:37-95, src/ipc/frames.rs,
src/ipc/server.rs:343-445 subscriber queue, src/ipc/attach.rs.
6c0 spike (origin/spike/6c0-workspace-frames @ 15ffcff) is
measurement evidence only; do not copy its marker shell id,
env-var geometry, or full-grid framing.
Build
New additive IPC op attach_workspace. Initial geometry as JSON
   in text: {"cols":240,"rows":70}. Validate with existing
   attach geometry bounds; 240x70 must pass. Server re-checks the
   instance is headless. One workspace viewer at a time (second gets
   structured busy); viewer consumes one shared subscriber slot.
   No auto-start anywhere in this slice.
Server renders the headless App with unmodified ui::draw at
   viewer geometry, on the app thread, capturing cell grid + frame
   cursor + hit_revision. Draw mutates App/hits/PTY sizes; keep
   ordering dispatch → tick/input → render → effects. Idle sends
   nothing; do not render every poll unconditionally.
Stream messages, length-prefixed JSON, per-connection seq:
   subscribed, `keyframe {frame_id, hit_revision, cols, rows,
   cursor, lines}, delta {base_frame_id, frame_id, hit_revision,
   cols, rows, cursor, runs:[{x,y,cells}]}, effect {effect_id,
   after_frame_id, kind:"clipboard", text}, server_stopping`
   final. Workspace cell carries symbol/fg/bg/underline
   colour/modifiers/wide/wide_cont. Direct serde derive only, never
   serde_json::Value for frame bodies.
Delta rules: changed-cell runs only, sorted, non-overlapping,
   in bounds, wide-glyph halves together. Keyframe on attach,
   resize, resync, and any dropped/coalesced/missed update. Server
   tracks last queued frame per viewer; a delta's base is exactly
   that frame. Queue coalescing must rebase or keyframe — never
   reuse the replaceable-latest full-frame behaviour unchanged.
   High-damage updates may keyframe; sparse updates must delta.
hit_revision changes only when mouse-relevant HitRects
   projection changes (pane/divider/tab/menu/button/wall/selection/
   scrollbar/modal geometry and identities), not on cell text/style
   changes alone.
Clipboard effects: drain selection/markdown/clipboard queues
   after the validating render into a non-replaceable ordered
   bounded queue. Frame coalescing/resync must not drop, reorder,
   or duplicate effects. Overflow = structured disconnect, never
   silent drop/truncate. Queued effects precede server_stopping.
Viewer-to-server in this slice: resize, `resync
   {have_frame_id}, detach` only. Resize = last-resize-wins +
   keyframe. Detach frees viewer/subscriber slots, server and
   terminals keep running. Slow viewer disconnects bounded without
   stalling app loop or other subscribers.
Out of scope: viewer CLI/rendering, key/mouse/paste dispatch,
stale-mouse enforcement, clipboard execution, TUI attach,
auto-start, multi-viewer, settings/layout persistence (headless
defaults, session-only changes — accepted limitation), OSC 8,
RLE/binary, UI changes.
Focused tests only
Delta chain reproduces exact grid/cursor; wrong-base/resync,
  resize keyframe, coalesced update rebases or keyframes, malformed
  runs rejected.
Cell round-trip incl. underline colour and wide cells; geometry
  bounds incl. 240x70; old op shapes unchanged.
Integration with a test client: attach headless → subscribed →
  keyframe at geometry; settings-overlay-sized change is a delta;
  idle sends nothing; second viewer busy; detach/reattach fresh
  keyframe; server stop final frame → effects → server_stopping.
Compile/all-target check, fmt/clippy per repo convention, basic
  smoke. No full suites, no CI polling, no performance campaign —
  acceptance owners handle those.
Stop and report if: base not merged; delta invariant cannot hold
under coalescing/slow viewer; rendering needs UI refactor or
duplicated workspace state; a buffer property cannot be represented
without silent loss.
Report: branch/base/commits, files touched, protocol summary,
focused test commands/counts, delta vs keyframe byte sizes for one
sparse update at 240x70, explicit not-run list. Commit/push once
when focused checks pass.