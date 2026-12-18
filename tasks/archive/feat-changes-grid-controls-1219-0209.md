# Changes tab: grid size controls and single-view diff

## Report

- Outcome: done (local scratch branch `scratch/diff-tab-prototype`, not pushed)
- What changed: header `grid [−] ●●○○ [+]` buttons (and `+`/`-` keys) step the tile grid through 4 sizes — compact 14x4 (glyph+name), normal 20x6 (+dir, status, counts), large 28x8 (+file size, modified-ago), extra large 38x10 (+full path, staged/unstaged detail or rename origin). The diff window gains a single (unified) view beside side-by-side, switched by header `[side-by-side] [single]` buttons or the `v` key. Grid level and diff view persist in appearance preferences (`changes_grid`, `changes_diff_single`); the three keys are registered shortcuts, so they are remappable.
- How: `grid_level`/`diff_single` on `ChangesState`; tile info lines built per level in `ui.rs`; `ChangedFile` now carries size+mtime from the poll; unified rendering reuses the existing narrow-terminal path.
- Verification: 3 new tests (clamp+persist round-trip, per-level info/buttons render, single-view stacking + `v` toggle). Full suite 521 passed / 28 failed / 13 ignored, failure set identical to baseline `f975d28`. Clippy only the 2 pre-existing `pty/` warnings; fmt clean. Live tmux drive: clicked `[+]` (dots ●●○○ → ●●●○, tiles grew, size/ago appeared), opened app.rs diff, pressed `v` — old/new stacked in one column with `single` button lit. Release binary 4,778,200 bytes (was 4,762,448 before this change).
- Left over: not pushed; Windows unverified, as before.

- Agent: Hana
- Started: 2026-12-19 02:09 +08:00
- Completed: 2026-12-19 02:15 +08:00
- Base: local scratch branch `scratch/diff-tab-prototype` at `cf55ddb` (not pushed)

## Original prompt

> add a + and - control button to adjust the grid size and the info showend in the file grid and add a single view mode for the diff view

## Requirements

- [x] Clickable + / − buttons in the Changes panel header adjust tile grid size in steps; the info shown per tile grows/shrinks with the step.
- [x] Keyboard + / − does the same while the panel is focused; level persists across relaunch.
- [x] Diff window gains a single (unified) view mode alongside side-by-side, switchable by button and key, remembered across files and relaunch.
- [x] Existing tests stay green (same baseline failure set); new behaviour covered by tests; live terminal check.
