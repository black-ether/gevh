- Outcome: Done. The Duration rendering fix is ready for manual visual acceptance.
- What changed: Selected bricks and dots keep their underlines and timing colors. Dot underlines now inherit the dot color instead of using separate black or white ink.
- How: ConPTY misread Crossterm’s underline colors as conceal, strikethrough or blink. Using the foreground for underlines removes those commands without adding redraws.
- Left over: The clean suite passed 184 tests and skipped three private-recording tests. ConPTY output passed, but physical display appearance still needs manual confirmation.

Agent: Codex
Started: 2026-12-13T19:24:07+08:00
Completed: 2026-12-13T19:33:28+08:00

## Checklist

- [x] Compare revisions and diagnose incremental output and repaint behavior.
  - Where: `src/ui.rs` in 6698736 introduced explicit underline colors. d74ac95 changed Detail timing and foreground. e4bc4f8 added tests and documentation.
  - Evidence: Replayed 24 frames per build from the public Codex fixture through Windows ConPTY. Baseline ab03812 emitted no conceal. At e4bc4f8 the completed frames had no hidden cells, but ConPTY parsed Slate’s SGR 58;2;8;9;13 as separate attributes including 8 and 9. Indexed white 58;5;15 produced blink. SGR 24 and 59 left those attributes active through later text, including Detail and status digits in a nine-cell selection diff. The end-of-draw reset cannot repair previously written cells. Rounds skipped unchanged damaged cells. An explicit clear and repaint repaired Rounds but triggered conceal again in Duration. Ordinary single-column glyphs reproduced this without width, skip or synchronization errors.
- [x] Correct the failure and add a failing-first regression test.
  - Where: `src/ui.rs` draw_execution_tile and selection assertions, `tests/duration_terminal.rs`, `MAP.md`.
  - Evidence: `cargo test --locked --test duration_terminal` failed on SGR 58 before the edit and passed afterward. A shared target initially reused the diagnostic build. Both a fresh build and the rebuilt workspace passed. The fix leaves differential rendering and timing reconstruction unchanged.
- [x] Verify profile, playback, selection, resize, density and workspace behavior in focused and clean tests.
  - Where: Crossterm fixed viewport, captured frame replay and the interactive Windows executable under ConPTY with isolated preferences.
  - Evidence: The corrected 24-frame trace emitted no conceal or unintended blink on saved startup, repeated toggles, brick and dot selection, all four densities, Live Detail playback and resize. The live run exercised F12, Tab, 8, arrows, mouse focus and resize from 110×28 to 97×24 to 116×32. The first driver stopped its child after q. The repeat exited normally with Ctrl+C and Enter and emitted no conceal or blink. No physical terminal pixels were inspected.
  - Evidence: Five focused `cargo test --locked --lib duration_` tests passed. In a fresh HEAD export with these changes only, `cargo test --locked --all-targets` passed 184 with three ignored private tests. Formatting and Clippy with warnings denied passed.
- [x] Isolate the correction for a separate commit and leave visual acceptance to the user.
  - Where: The four files listed above including this task record.
  - Evidence: Scoped diff and clean export checks exclude unrelated workspace changes.

## Log

- Prevent Duration selection colors from hiding subsequent terminal cells

## Original request

# Duration profile — terminal rendering corruption

The Duration profile milestone is not accepted due to a terminal rendering regression discovered during manual testing.

## Observed behavior

After enabling Duration through F12 → Session → 8:

- Some brick glyphs disappear while their backgrounds remain visible.
- Detail text becomes partially invisible, leaving scattered characters.
- Other UI elements and status text are also affected.
- Switching back to Rounds does not immediately repair the interface.
- Resizing and maximizing the terminal restores normal rendering.

The attached screenshot demonstrates the corruption.

## 1. Investigate and reproduce

Compare the current implementation against the pre-Duration baseline.

Inspect changes introduced by:

- 6698736
- d74ac95
- e4bc4f8

Prioritize the following potential causes without assuming any is responsible:

- Ratatui differential rendering.
- Previous-frame buffer invalidation.
- Foreground and background style transitions.
- Underline and other modifier reset behavior.
- ANSI command generation.
- Terminal backend synchronization.
- Glyph width and skipped-cell handling.
- Appearance changes during incremental playback.

Determine whether the corruption occurs:

- Immediately after switching profiles.
- During playback.
- When selecting different activities.
- When starting with Duration already configured.
- When switching repeatedly between profiles.
- At different brick densities.

## 2. Verify the real terminal rendering path

Existing TestBackend checks passed, but the physical terminal display is corrupted.

Compare:

- Intended Ratatui frame contents.
- Incremental backend draw operations.
- Actual terminal output.

Use Windows ConPTY or the existing real-terminal interaction tests where practical.

Determine whether the rendered buffer is incorrect or whether correct buffer contents are being emitted or displayed incorrectly.

## 3. Diagnose before fixing

Test whether an explicit full repaint repairs the corruption.

Treat this as a diagnostic experiment, not automatically as the final solution.

If the cause is stale frame state, correct the invalidation mechanism.

If the cause is style leakage or incorrect backend output, fix that mechanism directly.

Do not introduce unconditional full-screen redraws every frame to conceal the defect.

## 4. Fix and verify

Preserve:

- Duration palette and configurable thresholds.
- Duration selection styling.
- Inference dots.
- All four brick densities.
- Detail timing presentation.
- Rounds and Context rendering.
- Playback and Live Detail.
- Existing workspace controls.

Add a regression test that exercises the failure mechanism, not merely the expected static frame.

Verify repeated profile switching, incremental playback, selection changes and terminal resizing.

The interface must remain correct without requiring a manual resize.

## Constraints

No new features.

No timeline or seeking implementation.

No timing reconstruction changes.

No unrelated rendering refactor.

Preserve unrelated workspace edits.

Report the confirmed root cause, the smallest necessary correction and the limitations of real-terminal verification.

Run focused regression tests and one final clean local suite.

Commit separately and stop for manual visual acceptance.
