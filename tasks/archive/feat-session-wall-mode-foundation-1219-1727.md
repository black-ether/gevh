# Q4.1a — Session Wall Mode Foundation

## Report

- Outcome: done
- What changed: Replaced `SessionView.in_context`, `other_size`/`other_wall` and `SavedWall` with typed `WallMode { Execution, Context }` and independently addressable per-mode `WallState` (size, selection, scroll, follow, Context pan, reflow anchor, reveal flag, slots and geometry cache). Mode switching now advances/selects by `WallMode::ALL`; workspace slot helpers, sync/seek/reset, appearance persistence and the UI mode control use the typed mode. Execution and Context names and behavior are unchanged.
- How: Added `WallMode::ALL`/`next`/labels, `WallState` storage in `SessionView` with current-state accessors, per-mode identity reindexing on projection/seek, mode-specific restore/mapping in `App::switch_wall_mode_in`, and a mode-list-driven toolbar renderer. Updated existing tests to the typed mode and added `src/app/wall_mode_tests.rs` for repeated switching, multi-view independence, identity mapping, resize/seek, and appearance/layout compatibility.
- Verification: `cargo fmt --all -- --check` passed; `cargo test --all-targets -- --test-threads=4` passed (610 library, 13 ignored, 9 main, 1 `duration_terminal`, 0 failed); `cargo clippy --all-targets --all-features -- -D warnings` run, with no warnings in changed files, but exits nonzero on pre-existing untouched findings (`src/session/codex.rs:273,571`, `src/session/group.rs:1369`, `src/app/shell_identity_tests.rs:145,151`, `src/app/round_normalization_tests.rs:873`).
- Left over:
  - Pre-existing strict Clippy failures in untouched files listed above were not changed.
  - Remaining two-mode assumptions: Detail/status presentation still branches on Context vs Execution behavior; `App::map_wall_slot` and `same_context_subject` implement only Execution<->Context mapping (other pairs return `None`); the toolbar has one clickable control that cycles `WallMode::next()` rather than per-mode hit targets; `SessionRecord::slots_in_mode`/`slot_id`/`slot_in_wall` and `sync_session`'s slot mapping use exhaustive matches that will require arms for new modes; `detail_in_context` remains only as a test compatibility alias.
  - Q4.1b integration points: add Turn/Round variants to `WallMode::ALL` plus labels, extend workspace mode-slot/identity helpers and selection mapping, update `sync_session` slot handling and detail presentation, and replace the cycling toolbar control with the final per-mode presentation. Per-mode inspection storage and per-mode size persistence (`execution_size`, `context_size` only) are already in place.

- Agent: DeepSeek-V4.1-Flash-1214 (pi)
- Started: 2026-12-19T17:27:26+08:00
- Completed: 2026-12-19T17:53:16+08:00

## Prompt

# Q4.1a — Session Wall Mode Foundation

Repository: gevh
Expected baseline: d74b9d1 on q3-terminal-recording

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Context
read CONTEXT.md in full.
gevh currently has two Session wall modes, Execution and Context.

The current Execution wall will subsequently be replaced by Round
mode. Independent Turn and Execution modes will follow.

The intended final modes are Turn, Round, Execution and Context.

This task establishes the mode infrastructure only.

## Requirements

1. Replace SessionView.in_context and equivalent two-mode assumptions
   with a typed WallMode representation.

2. Retain the existing Execution and Context modes and their current
   visible names and behavior for this task.

3. Replace paired current/other-mode state with independently
   addressable per-mode inspection state where appropriate.

   Preserve:
   - Brick size
   - Selection and identity-based mapping
   - Scroll position and reflow anchors
   - Follow behavior
   - Context horizontal pan
   - Geometry cache correctness
   - Independent state across Session views

4. Make mode switching extensible without assuming that there
   are exactly two modes.

5. Preserve existing appearance.conf and layout.conf compatibility.
   Existing execution_size and context_size settings must continue
   to load correctly. Do not introduce unused future settings.

6. Preserve Detail Follow, Live, pins, Copy, Export, automatic session
   tabs and playback behavior.

## Verification

Add focused regression tests for:
- Switching repeatedly between modes.
- Independent mode state across multiple views of one session.
- Identity-based selection mapping.
- Mode state through resize and playback seeking.
- Existing preference and layout compatibility.

Run formatting, strict Clippy and the full test suite with
--test-threads=4.

## Out of scope

- Turn or Execution hierarchy implementation.
- Round-mode rename or visible presentation changes.
- Ingestion, correlation or semantic changes.
- New glyphs, settings or dependencies.
- Permanent documentation changes.

Do not read or modify PLAN.md.
Do not modify MAP.md.

Commit locally according to AGENTS.md.
Do not push or merge.

Report remaining two-mode assumptions and the integration points
for Q4.1b.

Stop after reporting.

## Requirements checklist

- [x] Typed WallMode replaces in_context and two-mode assumptions
- [x] Existing Execution and Context names/behavior retained
- [x] Independent per-mode inspection state (brick size, selection/mapping, scroll/reflow, follow, context pan, geometry cache, per-view isolation)
- [x] Extensible mode switching (no exactly-two assumption)
- [x] appearance.conf/layout.conf compatibility (execution_size, context_size), no unused settings
- [x] Preserve Detail Follow, Live, pins, Copy, Export, auto session tabs, playback
- [x] Focused regression tests for repeated switching, multi-view state, identity selection mapping, resize/seek state, pref/layout compatibility
- [x] Formatting and full tests with --test-threads=4 passed; strict Clippy run (fails only in untouched pre-existing files, see Left over)
