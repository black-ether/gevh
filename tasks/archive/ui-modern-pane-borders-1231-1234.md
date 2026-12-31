Agent: pi
Start time: 2026-12-31 12:34:26 +0800
End time: 2026-12-31 12:40:56 +0800

- Outcome: Modern split panes are now borderless with content using the full pane rect, and separators are single-cell tmux-style lines in the existing divider cells with tee/cross junction glyphs; focused pane perimeter segments win shared cells with the focused color while other separators use the unfocused color. Vintage remains unchanged and popups keep their borders.

## Requirements checklist

- [x] Keep `vintage` default rounded pane border unchanged
- [x] Modern split panes: separator lines only, no pane box; borderless panes use full pane rect
- [x] Single-cell separators on shared edges with tee/cross junction glyphs; none on workspace outer edge or for single pane
- [x] Focused pane perimeter segments use focused color and win shared edges; other separators use unfocused color
- [x] Consequences handled: inner rect grows by old border cells, tab strip at pane top row, zoom badge overlaid on tab-strip row, hit rects unchanged
- [x] Keep existing config keys and color behaviour as landed
- [x] Split panes only; popups keep current borders
- [x] Acceptance: default unchanged, modern separators only with focused perimeter highlighted, both color keys honored in both styles, focused tests pass, clippy clean on touched files, task record written, final tree state reported

## What changed

- `src/ui.rs`: extracted pane/palette border color helpers and pane background lookup; modern `draw_pane` skips the `Block` border, paints the pane background across the full pane rect, and uses the full pane rect as `inner`; added `draw_modern_separators` with separator-cell neighbor masking for line/tee/cross glyphs and focused-perimeter vs unfocused color selection; kept vintage divider drawing and popups unchanged.
- `src/ui.rs` tests: updated the settings cycle and border style tests for boxless modern panes and added coverage for cross junctions, focused/unfocused separator colors with both overrides, full-rect modern body, top-row tab strip, single-pane modern separators, and zoom badge overlay on the tab-strip row.

## How

Modern panes retain the existing BSP pane/divider geometry so pane hit rects and divider drag rects are unchanged. `draw_pane` only drops the pane box and expands `inner` to the pane area, which naturally moves the tab strip to the pane's top row and grows the content body by the old border cells. Separator cells are collected from the existing divider lines; each cell picks its glyph from its up/down/left/right separator neighbors and gets the focused color when it lies on the focused pane's expanded perimeter (shared edges and corner junctions included), otherwise the unfocused color from an adjacent pane. Border color computation reuses the landed palette/light-pane and `border_focused_color`/`border_unfocused_color` override logic. Zoom still skips dividers and draws its badge on the tree area's top row, which is the pane tab-strip row in modern style.

## Verification

- `cargo test --lib ui::tests --quiet`: 26 passed, 0 failed.
- `cargo test --lib border_ --quiet`: 5 passed, 0 failed (appearance, persist and UI border tests).
- `cargo test --lib modern_ --quiet`: 2 passed, 0 failed.
- `cargo test --lib --quiet`: 1302 passed, 1 failed, 27 ignored; failure was `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` (unrelated shell identity test), which passed when rerun alone (`cargo test --lib app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone -- --nocapture`: 1 passed).
- `rustfmt --check src/ui.rs`: changed hunks are clean; remaining diffs are pre-existing outside touched lines (`600,1048,1181,1195,1204,1328,1348,3238,3403,3832,3866,3918,4460,4646`).
- `cargo clippy --all-targets --message-format=short -- -D warnings`: no diagnostics on changed lines; repository retains pre-existing warnings in `src/ui.rs:2236,3531,5967,6216,6668` and elsewhere (43 lib / 69 test warnings total) untouched by this task.
- No baseline measurements required (N/A).

## Left over

- Pre-existing repository-wide clippy failures remain untouched.
- No task-owned scratch files or uncommitted changes remain after the closing commit.

## Original prompt
