# feat-terminal-engine-migration

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-17 23:25 +0800
- Completed: 2026-12-17 23:37:41 +0800
↑187k ↓71k R8.3M CH99.7% 24.7%/1.0M
- Branch: q1-terminal-engine-migration (from main @ c00c606b0efd2ff30f2292ce4b4c8e9097d6a0f1)


## Report

- Outcome: done — narrow emulator boundary introduced with vt100 as default and Alacritty as an optional compile-time backend; both builds and focused verification pass.
- What changed:
  - Added `src/pty/emulator/{mod,vt100,alacritty,tests}.rs`: boundary for byte ingestion, replies, resize, scrollback, visible cells/cursor and input modes. Moved production vt100 behavior behind it unchanged.
  - Added `alacritty_terminal = "=0.26.0"` as an optional dependency behind the isolated `alacritty` Cargo feature; defaults remain `vt100`. Updated `src/pty.rs` and `src/pty/input.rs` to use boundary types only; `src/app.rs` got one type-inference annotation because the new dependency exposes an extra `PartialOrd` impl that made `.into()` ambiguous.
  - Alacritty adapter routes `Event::PtyWrite` replies through the existing reader-thread write path with locks dropped before writer acquisition, disables OSC52 and ignores all other events. A `Handler` wrapper handles legacy mode 9 (press-only X10) and mode 47 without raw-byte substitution, clears alacritty's default alternate-scroll bit so mode 1007 is explicitly opt-in, leaves focus reports out of input, and keeps 1047/Kitty/additional attributes deferred.
  - Ported reusable Q1.0 replay fixtures into backend-shared emulator tests (attributes, Unicode/wide/combining, scrollback eviction/offset, wrap/resize, modes, alternate screens, split cursor query, OSC52).
- How: `cargo fmt --all -- --check`; offline locked checks/tests under default vt100 and `--no-default-features --features alacritty`; release builds with the same command/platform.
- Verification:
  - `cargo check --offline --locked --all-targets` and `cargo check --offline --locked --no-default-features --features alacritty --all-targets` — pass.
  - Both backends: `cargo test --offline --locked pty::` (11 passed) and with `--no-default-features --features alacritty` (11 passed), covering replies, OSC52, attributes, Unicode/wide, scrollback, resize, input modes, modes 9/47/1007/1049, focus/1047/Kitty deferral.
  - Both backends focused lifecycle/workspace/monitoring/rendering checks: `app::workspace_tests` (10 passed), `app::lifecycle_tests` (5 passed), `app::monitoring_tests` (12 passed, 1 manual ignored), `app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal` (1 passed), `app::viewport_tests::zoom_resizes_the_terminal_pty_and_restores_its_dimensions` (1 passed), integration gate `cargo test --offline --locked --test duration_terminal` (1 passed); same with `--no-default-features --features alacritty` — all pass.
  - Release binary size (Windows, `cargo build --release --offline --locked --bin gevh`): before edit 3,120,640 B; after default vt100 3,112,448 B; Alacritty build (`--no-default-features --features alacritty`) 3,229,696 B.
  - Launch commands for physical testing:
    - vt100 default: `cargo run --release --offline --locked --bin gevh`
    - Alacritty: `cargo run --release --offline --locked --no-default-features --features alacritty --bin gevh`
- Left over / compatibility gaps:
  - Mode 1047 remains unsupported by both engines and is ignored; Kitty keyboard remains disabled/unimplemented; additional rendering attributes (dim, strikeout, hidden, underline variants/colors, hyperlinks, cursor shapes) are not rendered beyond the existing subset.
  - Alacritty mode 47 enters/exits the alternate screen and restores the primary screen/cursor, but its alternate buffer entry copies the primary cursor and clears prior alternate contents, so repeated-entry alternate-buffer state can differ from vt100. Alacritty 1049 alt-buffer content starts at the copied primary cursor row rather than vt100 row 0; primary screen and cursor restoration were verified identical.
  - X10 mode 9 is preserved through the wrapper's press-only tracking; mode 1000/1002/1003 keep their existing semantics. Focus mode 1004 is stored internally by alacritty but gevh still emits no focus reports.
  - Pre-existing uncommitted edit in `tasks/archive/evl-terminal-engine-1217-2257.md` on the experimental branch was preserved in a stash (not modified or committed); untracked `experiments/` build artifacts left untouched.

## Original prompt

# Q1.1a — Terminal Emulation Engine Migration

Repository: gevh

Production baseline: main @ c00c606b

Experimental branch: `experimental/q1-terminal-engine`

Prototype location on experimental branch: `experiments/q1-terminal-engine/`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Create a new implementation branch from current main, named `q1-terminal-engine-migration`. Preserve the experimental branch.

## Context

Q1.0 established that alacritty_terminal 0.26.0 provides substantially better scrollback selection, output-processing throughput and resize reflow than vt100 0.18.1.

The isolated prototype successfully ran PowerShell through Windows ConPTY, rendered through Ratatui and verified selection across multiple viewport lengths.

We have decided to migrate to Alacritty through a narrow, replaceable emulator boundary.

Reuse the existing prototype implementation and deterministic replay tests from the experimental branch. Do not repeat the assessment or benchmarks.

Relevant prototype files:

- `src/alacritty_engine.rs`
- `src/vt100_engine.rs`
- `src/input.rs`
- `src/bin/replay.rs` or the actual replay binary source
- `tests/experiments.rs`

Relevant production files:

- `src/pty.rs`
- `src/pty/input.rs`
- `src/ui.rs`
- `src/app/input_mouse.rs`
- `Cargo.toml`

## Objective

Introduce an isolated emulator boundary and integrate Alacritty as an alternative production backend while retaining vt100 as the default during migration.

## Implementation

- Keep Workspace, ShellId, portable-pty transport, process lifecycle, terminal placement and persistence unchanged.
- Isolate emulator-specific types and implementation details within the terminal emulation module.
- Provide a narrow interface for byte ingestion, emulator replies, resizing, scrollback, visible cells, cursor state and input modes.
- Avoid broad plugin architecture or unnecessary generic abstractions.
- Move existing vt100 integration behind this boundary without behavioral changes.
- Integrate the experimental Alacritty adapter using `alacritty_terminal = "=0.26.0"`.
- Use an isolated Cargo feature or equivalent compile-time selection mechanism to build gevh with Alacritty.
- Keep vt100 as the default for this stage.
- Preserve existing rendering, terminal input, detachment, reattachment and session monitoring behavior.
- Route emulator-generated PTY replies correctly without introducing deadlocks or unsolicited clipboard operations.

## Compatibility

- Preserve existing alternate-screen mode 47 and X10 mouse mode 9 behavior.
- Keep alternate scrolling 1007 explicitly enabled rather than enabled by default.
- Continue omitting focus reports.
- Verify 1049 alternate-screen cursor and restoration behavior.
- Defer 1047, Kitty keyboard support and additional rendering attributes.
- Report unresolved compatibility gaps rather than silently dropping existing behavior.

Do not introduce unsafe raw-byte substitution for escape-sequence compatibility.

## Verification

Reuse the Q1.0 deterministic replay fixtures where applicable.

Verify both backend builds, basic rendering, Unicode, resizing, scrollback, input modes, alternate screens and PTY replies.

Verify existing workspace and terminal lifecycle behavior.

Run focused regression tests and one relevant integration gate. Do not repeat the experimental performance measurements.

Provide exact commands for launching gevh with either engine for physical testing.

## Constraints

The required Alacritty dependency is already cached. Prefer offline Cargo builds.

Do not implement the new scrollback selection gestures yet; that belongs to Q1.1b.

No terminal recording, Markdown export, command analysis or unrelated refactoring.

No permanent documentation changes. Update only the task record.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Create `q1-terminal-engine-migration` branch from main @ c00c606b, preserving experimental branch
- [x] Reuse prototype implementation and deterministic replay fixtures
- [x] Introduce narrow emulator boundary; move vt100 behind it without behavioral changes
- [x] Integrate Alacritty adapter using `alacritty_terminal = "=0.26.0"` behind cargo feature, vt100 default
- [x] Route emulator-generated PTY replies safely; no deadlocks or clipboard side effects
- [x] Preserve modes 47/9/1007, focus report omission, verify 1049; defer 1047/Kitty/attrs; report gaps
- [x] Preserve lifecycle/rendering/input/detach/reattach/monitoring; workspace/ShellId/transport unchanged
- [x] Verify both builds, rendering, Unicode, resizing, scrollback, input modes, alt screens, PTY replies, lifecycle
- [x] Exact launch commands for both engines
- [x] Commit locally only; no push/merge; no permanent docs changes
