- **Outcome** — Done locally and ready for manual visual acceptance.
- **What changed** — Recorded sessions now have a collapsible timeline with millisecond clocks, drag preview and bidirectional seeking. Playback continues while collapsed.
- **How** — Formatting, strict Clippy, all 205 clean Windows tests and ConPTY checks passed. Median EOF-to-midpoint seeks took 2.96 ms on Codex, 0.013–0.079 ms on gev and 12.93 ms on the private recording. [Rendered examples, timings and manual checks](../docs/playback/README.md#rendered-examples)
- **Left over** — Please check the appearance in your terminal. Narrow layouts omit the total clock. Measurements supported keeping prefix replay without checkpoints. Existing workspace edits are intact.
- **Binary size** — 2,324,992 → 2,331,136 bytes on Windows.

Agent: Codex
Started: 2026-12-13T20:43:59+08:00
Completed: 2026-12-13T20:58:39+08:00

## Plan

1. Move recorded playback into a collapsible timeline
2. Seek through normalized recording prefixes on track release
3. Verify timeline interaction and document seek latency

## Requirements

- [x] G1 — Full-width recorded-only timeline, controls, clocks, collapse and Display preferences
  - Where: `src/ui.rs`, `src/app.rs`, `src/session/playback.rs` and `MAP.md`.
  - Evidence: All 18 playback tests including the private run passed. Tests cover both icon sets, split panes, widths 40–120, 40×12, red head, speed and reset, preference round-trip, Settings and continued playback while collapsed.
- [x] G2 — Bidirectional time seeking from all transport states, bounded preview and playback resumption
  - Where: `TimelineDrag` and mouse routing in `src/app.rs`, `draw_timeline` in `src/ui.rs`, `Playback::seek` and `deliver` in `src/session/playback.rs`.
  - Evidence: Clock, track and prefix tests cover clicks, both drag directions, release off the row, all states, ties, missing and reversed times, zero, milliseconds, the unterminated tail and EOF.
- [x] G2 — Equivalent ingestion, stable walls and Detail, no future evidence or stale reveals
  - Where: `App::seek`, selection movement, `Playback::age` and existing `sync_wall` in the same files.
  - Evidence: Six fixtures matched independent incremental ingestion. Focused tests compare rendered Execution and Context cells in both profiles, pinned inputs and activities, Live targets, progress and reveal behavior. The empty Execution navigation test failed before the guard and passed afterward. All 26 initial playback checks passed including private runs, then 16 ordinary app playback tests passed with the extra cell comparison.
- [x] G3 — Fixture and private latency, rendered examples, terminal and shell checks
  - Where: `measure_seek_latency` and `rendered_playback_states` in `src/app/playback_tests.rs`, [playback guide](../docs/playback/README.md#seek-latency).
  - Evidence: Release benchmark, 30 measured cycles per recording after warm-up. EOF to midpoint median / p95 in ms was 2.959 / 4.823 for Codex, 0.029 / 0.086 for direct, 0.079 / 0.112 for NEED, 0.013 / 0.037 for broken and 12.928 / 16.601 for the private reference. No checkpoints needed. Seven public fixture renders. Release binary under Windows ConPTY at 112×24 showed the preview at 00:04:27:921 before the wall changed, moved forward to 00:08:55:842 and reached both boundaries. At 2× the clock advanced while collapsed. An isolated configuration reopened collapsed and expanded again. Both launches exited normally with no resize events. The real shell test also verified echo during playback.
- [x] G3 — Update plan, map and playback guide, run formatting, strict Clippy and a clean suite
  - Where: `PLAN.md`, `MAP.md`, `README.md`, `docs/playback/`. Local implementation commits `670e643` and `ad9d85a`.
  - Evidence: `cargo fmt --all -- --check`, `cargo clippy --offline --locked --all-targets -- -D warnings` and `cargo test --offline --locked --all-targets -- --include-ignored` with GEVH_REFERENCE passed in a fresh Windows export of ad9d85a. The first source-only export omitted PLAN.md, causing two file-link checks to fail. A full export with a fresh build directory passed 201 library, three application and one integration test. No harness, monitoring, paid requests or remote publication. Release size measured in the workspace with the same pre-existing edits using `cargo build --release --bin gevh`.
- [ ] Manual visual acceptance by the user

## Original request

# Collapsible playback timeline and bidirectional seeking

The duration, selection continuity and session progress milestone is accepted following manual verification.

Implement a dedicated, collapsible playback timeline using the existing playback schedule, clock and incremental Ingestor.

## G1 — Timeline bar

Move the existing playback controls from the global bottom bar into a dedicated timeline bar immediately above it.

The timeline bar spans the entire application width independently of workspace pane splits.

Use a compact single-row layout:

━━━━━━━━●──────────     1.0  00:05:45:199 / 00:15:26:459  ▼

### Appearance

- Allocate approximately half the available application width to the timeline track.
- Use simple Unicode line characters for played and remaining portions.
- Use a red filled dot as the playhead.
- Preserve existing Nerd Font playback icons and ASCII fallbacks.
- Preserve the existing speed-reset button.
- Display current and total playback time as HH:MM:SS:MS, with three-digit milliseconds.
- Adapt gracefully to narrow terminals.
- Do not introduce a separate pane, waveform, ruler or elaborate timeline visualization.

### Collapse and visibility

Add a small collapse button at the right end of the timeline bar.

When collapsed:

- Remove the timeline row completely.
- Place a small ▲ expand button in the existing global bottom bar.
- Continue playback normally.
- Preserve the current position and speed.

When expanded, restore the timeline row and its controls.

Persist the expanded/collapsed preference using the existing configuration mechanism.

Make timeline visibility accessible through Settings as with other application bars.

Show the timeline only for recorded-session inspection. Do not display it in the synthetic demo or future actual live-session mode.

Preserve all unrelated global bottom-bar controls.

## G2 — Timeline clock and seeking

Reuse the existing normalized playback schedule and session progress infrastructure.

Do not introduce another playback clock.

The timeline represents elapsed recording time, not activity-count percentage.

### Mouse interaction

- Click anywhere on the track to seek to the corresponding time.
- Press and drag the playhead to preview another playback position.
- Support dragging in either direction.
- Clamp the target to the recording boundaries.
- Suspend playback advancement during dragging.
- Update the playhead and preview timestamp while dragging.
- Reconstruct the selected session state on release.
- Restore the previous playing or paused state afterward, except at EOF.

Avoid reconstructing the entire session for every mouse-motion event.

### Session reconstruction

Support seeking while:

- Inspecting a complete static recording.
- Playing.
- Paused.
- At EOF.

Backward seeking reconstructs the appropriate record prefix through the existing Ingestor.

Forward seeking processes intervening records using the same ingestion rules.

Do not simulate seeking by hiding activities from a finalized session.

At the final recording position, finalize ingestion normally.

At the beginning, deliver records due at time zero consistently with ordinary playback.

### State preservation

Seeking must correctly update:

- Execution activities.
- Context occurrences.
- Inference boundaries.
- Duration colors and timing evidence.
- Token usage and references.
- Session progress in Detail.
- Tool results and model relationships.
- Live Detail.

Do not expose future evidence at earlier playback positions.

Preserve stable identities.

Pins referring to activities that have not yet appeared should wait for those identities.

Do not silently retarget pins.

Clamp unavailable selections and viewport anchors safely.

Reset obsolete text-reveal animations after seeking. Display content already observed at the destination in full, then resume normal animation for subsequent records.

### Clock semantics

Use the same normalized timestamps and fallback intervals as existing playback.

Current and total displayed time must be independent of playback speed.

Preserve existing approximation indicators where the recording lacks reliable timestamps.

The selected activity's progress in Detail remains independent of the current timeline playhead.

## G3 — Performance and verification

Start with existing prefix reconstruction.

Measure seek latency on the Codex fixture, gev fixtures and private reference recording.

Do not introduce checkpoints or another storage system unless measurements establish a concrete performance problem.

Verify:

- Timeline layout across workspace splits and terminal sizes.
- Expanded and collapsed states.
- Preference persistence.
- Playback continuing while collapsed.
- Clicking and dragging forward and backward.
- Seeking from static inspection, pause, playback and EOF.
- Beginning and end positions.
- Equal, missing and nonmonotonic timestamps.
- Millisecond and zero-duration recordings.
- Speed changes and reset.
- Prefix equivalence with ordinary incremental ingestion.
- No future evidence leakage.
- Stable selection, pins and Live Detail.
- Duration and Rounds profiles.
- Execution and Context mode switching.
- Existing session progress calculations.
- Responsive terminal and PTY interaction.
- Actual terminal rendering without requiring resize recovery.

Provide rendered examples and measured seek latency.

## Constraints

- Recorded playback only.
- No actual live-file monitoring yet.
- No new ingestion architecture.
- No new timing system.
- No elaborate timeline visualization.
- No unrelated interface changes.
- Preserve existing controls and workspace edits.
- No paid model requests.

Commit the timeline presentation and seeking logic separately where practical.

Run focused regression tests, formatting, strict Clippy and one final clean local test suite.

Update PLAN.md, MAP.md and the relevant playback documentation.

Stop for manual visual acceptance.
