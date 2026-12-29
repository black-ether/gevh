Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-29T21:48:29+08:00
End time: 2026-12-29T21:56:23+08:00

- Outcome: Completed the workspace-attach geometry/wire-cap fix on `feat/workspace-attach` based on `bb9ad02`, with a new 92,126-cell workspace geometry cap, boundary and rejection coverage, and a separate owner-docs commit `08c0852`.

## Requirements checklist

- [x] Give workspace attach its own cell cap derived from the worst-case encoded workspace cell so every admitted geometry can always carry a full keyframe under the 8 MiB cap.
- [x] Keep the frame cap and terminal-attach geometry unchanged; reject above-cap geometry through the existing structured `invalid_geometry` path before any stream state is created.
- [x] Add boundary tests at the new cap (admitted, blank keyframe under cap) and cap+1 (rejected `invalid_geometry`); keep the focused workspace suite green and 240x70 unchanged.
- [x] Stage and commit the three pre-existing owner-modified archive docs in a separate commit.
- [x] Record verification and close the task record; commit and push.

## What changed

- Production: `src/ipc/workspace/frames.rs`, `src/ipc/workspace.rs`, `src/ipc/workspace/view.rs`.
- Tests: `src/ipc/workspace/frames/tests.rs`, `src/ipc/workspace/tests.rs`.
- Task record: `tasks/archive/fix-workspace-attach-cell-cap-1229-2148.md`.
- Separate pre-existing docs commit: `08c0852` (`tasks/archive/feat-workspace-frame-stream-1229-1905.md`, `tasks/archive/feat-workspace-viewer-input-1229-1956.md`, `tasks/archive/fix-unix-signal-waitid-1228-2030.md`).

## How

- The worst-case compact `WorkspaceCell` encodes to 90 bytes: 47 bytes of field framing, 6 bytes for a 4-byte UTF-8 glyph and its quotes, 24 bytes for three maximum RGB values, 3 bytes for the maximum modifier value 511, and 10 bytes for both booleans. Adding one separator byte gives 91 bytes per cell.
- The keyframe budget reserves 5,120 bytes for framing: a 1,024-byte header allowance plus two row brackets for each of `MAX_TERMINAL_ROWS` (2,048), i.e. 4,096 bytes. `MAX_WORKSPACE_CELLS = floor((8,388,608 - 5,120) / 91) = 92,126`.
- Workspace geometry validation now uses this cap and returns `invalid_geometry` above it instead of `too_large`. It is used by attach request parsing (before `start_viewer` acquires stream state), workspace input resize, received frame headers, and the viewer connection. Terminal-attach geometry in `src/ipc/attach.rs` and the 8 MiB response cap are unchanged.
- Boundary geometry `146x631` (92,126 cells) is admitted; `123x749` (92,127 cells) is rejected with `invalid_geometry` without creating a viewer or subscriber.

## Verification

- Reproduced the base defect at `bb9ad02`: request validation accepted `500x299`, and a blank keyframe for that geometry failed `keyframe()` with `TooLarge`.
- New frame test `workspace_geometry_cap_matches_worst_case_cell_and_blank_keyframe` verifies the 90-byte worst-case cell encoding, exact cap/cap+1 arithmetic, request and resize validation, and that a blank keyframe at the cap encodes within `MAX_RESPONSE_FRAME_BYTES`.
- New integration test `workspace_geometry_cap_admits_limit_and_rejects_cap_plus_one_before_stream_state` verifies cap+1 returns structured `invalid_geometry` with zero subscribers, no workspace viewer, and unchanged worker count; cap geometry is admitted with a viewer.
- Focused suite: `cargo test --lib -- 'ipc::workspace::' 'workspace_attach_' 'attach_detach_chord_is_consumed' 'attach_old_server_is_structured' -- --nocapture` passed 27 tests (1,294 filtered), including the new boundary tests.
- `cargo test --lib -- 'ipc::attach::' -- --nocapture` passed 2 tests; terminal-attach geometry code was untouched.
- 240x70 regression check: `workspace_settings_delta_at_large_geometry` passed; output remained 528 changed cells, 42,364 B delta, 1,232,463 B keyframe.
- `cargo check --all-targets` passed. `cargo clippy --all-targets --jobs 1` passed with pre-existing warnings and none in the touched files. `rustfmt --edition 2021 --check` passed for all five touched Rust files.
- Pre-existing archive docs were committed verbatim in separate commit `08c0852` before the implementation commit.

## Left over

- Not run: full test suites, CI dispatch/polling, Linux/macOS runtime checks, merge. No task-owned scratch or uncommitted changes remain.

## Original prompt
Follow Flowork.
Fix the workspace-attach geometry/wire-cap mismatch on feat/workspace-attach @ bb9ad02, then push. Small slice, nothing else.
Problem: the geometry validator admits up to 149,500 cells (src/ipc/attach.rs, cap derived from terminal-attach cell size), but a blank workspace keyframe at 500x299 exceeds the 8 MiB frame cap in serialize_bounded (src/ipc/workspace/frames.rs). Attach fails structured too_large, exit 9, no corruption — but the validator promises geometry the wire cannot carry. Threshold is roughly 114k cells at ~73 B/cell.
Fix: give workspace attach its own cell cap derived from the worst-case encoded workspace cell, so any admitted geometry can always carry a full keyframe under the 8 MiB cap. Do not raise the frame cap and do not change terminal-attach geometry. Rejection above the new cap must be the existing structured invalid_geometry path, before any stream state is created.
Tests: boundary test at the new cap (admitted, blank keyframe encodes under cap) and cap+1 (rejected invalid_geometry); existing focused workspace suite still green; 240x70 behaviour unchanged.
Report: new cap value and derivation, files touched, test counts. Task record per repo convention.
addendum: stage and add the untracked docs in a separate commit.