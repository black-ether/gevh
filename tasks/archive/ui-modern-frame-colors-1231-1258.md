Agent: pi
Start time: 2026-12-31 12:58:52 +0800
End time: 2026-12-31 13:06:09 +0800

- Outcome: Modern workspaces now draw one outer frame around the pane grid with focused/unfocused segment colors and tee junctions, and Theme settings expose editable focused/unfocused border hex colors persisted through `appearance.conf`; vintage rendering is unchanged.

## Requirements checklist

- [x] Modern style: add one outer frame line around whole workspace; separators between panes stay; focused pane outer segments use focused color; tee glyphs at separator/frame junctions; single pane shows just the frame
- [x] Vintage unchanged
- [x] Expose `border_focused_color` and `border_unfocused_color` in theme settings next to border style picker
- [x] Hex values editable, persisted to existing `appearance.conf` keys, invalid input rejected without losing previous value
- [x] Focused tests pass; clippy clean on touched files; task record written
- [x] Push when done

## What changed

- `src/app/panes.rs`: added `workspace_area` to inset the modern workspace by one cell for the outer frame while leaving vintage at the full tree rect; `pane_areas` now lays panes inside that area.
- `src/ui.rs`: modern border rendering now combines the workspace perimeter with divider cells so the outer frame, corners, divider lines and tee/cross junctions share glyph and color logic; focused-pane perimeter segments win shared frame cells; zoom badge and panes use the inset workspace; Theme page gained rows 3/4 for focused and unfocused border colors with inline hex editing and validation feedback.
- `src/app.rs`, `src/app/input_key.rs`, `src/app/storage.rs`: added border color edit state, keyboard editing (Enter validates/saves, Esc cancels, Ctrl+U/Ctrl+A clears, paste supported), and page-close cancellation. Invalid hex keeps the previous color and shows `Use #rrggbb`.
- `src/ui.rs` tests: updated modern border/zoom expectations for the frame inset and added coverage for single-pane frame, focused/unfocused frame segments, frame tees, editable hex colors, persistence, invalid rejection and restore round-trip.

## How

`workspace_area` reserves one cell around the modern tree area, so panes, tabs, bodies, hit rectangles, dividers and the zoom badge all use the inset geometry while `hits.tree` remains the outer workspace rectangle. `draw_modern_borders` treats the outer frame and separator cells as one neighbor grid: frame cells form lines/corners, divider endpoints become tee glyphs, and each cell takes the focused color when it lies on the focused pane's perimeter, otherwise the adjacent unfocused pane's color. Theme settings rows 3/4 open a prefilled `PromptInput`; Enter parses `#rrggbb` with the existing `parse_hex_color` and updates `border_focused_color`/`border_unfocused_color`, which `appearance_preferences` already serializes to the existing keys for the main loop's automatic save. Vintage keeps its rounded pane blocks and divider path.

## Verification

- `cargo check --all-targets --message-format=short`: passed.
- `cargo test --lib ui::tests --quiet`: 28 passed, 0 failed.
- `cargo test --lib border --quiet`: 6 passed, 0 failed (appearance, persistence and UI border tests).
- `cargo test --lib modern --quiet`: 3 passed, 0 failed.
- `cargo clippy --lib --message-format=short -- -D warnings`: no diagnostics on changed lines; pre-existing repository warnings remain in `src/ui.rs` (`2262`, `3561`, `5997`, `6246`, `6698`) and elsewhere. `cargo clippy --all-targets` likewise reports only pre-existing warnings.
- `git diff --check`: passed.
- Formatting check: changed hunks are rustfmt-clean; remaining `cargo fmt -- --check` diffs are pre-existing outside touched lines.
- No baseline measurements required (N/A).

## Left over

- Pre-existing repository-wide clippy/format failures remain untouched.
- Pre-existing untracked `bash.exe.stackdump` remains unmodified and uncommitted.
- No task-owned scratch files or uncommitted changes remain after the closing commit.

## Original prompt
