# Playback timeline

Agent: Codex
Started: 2026-12-13T20:43:59+08:00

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
- [ ] G3 — Fixture and private latency, rendered examples, terminal and shell checks
- [ ] G3 — Update plan, map and playback guide, run formatting, strict Clippy and a clean suite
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
