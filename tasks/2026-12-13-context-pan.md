## Plan and requirements

- [x] Pan the Context wall with middle drag and Shift+Left or Shift+Right
  - Where — `src/app.rs` routes captured middle events and shared three-occurrence increments using the receiving Session geometry. `src/shortcuts.rs` registers both local bindings. `src/ui.rs` respects a manual pan through reflow.
  - Evidence — Both new tests failed before implementation. All 19 Context tests then passed with `cargo test --locked --lib context::tests::` and strict all-target Clippy passed. Coverage includes cell-by-cell and diagonal motion, reversal at both limits, release outside the wall, fixed numbers, four densities, Follow, pinned Detail, wheel, keyboard, resize before redraw and Execution isolation.
- [x] Keep the latest recorded input count visible beyond the right edge
  - Where — `src/ui.rs`, `draw_input_references`, reserves the right edge for the first existing sample only when its dot is beyond the visible columns. A narrow pane can omit the legend. Sampling and ingestion are unchanged.
  - Evidence — Both transition and collision tests reproduced the missing count before implementation. All 22 Context tests passed, covering all densities, pan, resize, compaction, left clipping, zero, total-only and missing usage after snapshot updates. The narrow split test initially allocated eight cells. Adjusting its split ratio verified both representations in seven cells.
- [ ] Document Context panning and verify the token footer on Windows
  - Check Windows ConPTY, formatting, strict Clippy and a clean full test run. Preserve unrelated edits.
- [ ] Manual visual acceptance and physical terminal font zoom.

Baseline Windows release with existing workspace edits, `cargo build --release --locked --bin gevh`, 2,191,360 bytes.

## Original request

# Context wall — free panning and off-screen token indicator

The density and context-axis implementation is accepted following manual visual verification.

Retain all four brick densities. The current Micro 1×1 density is sufficient.

Implement two focused interaction improvements.

## G1 — Free viewport panning

Make the Context wall behave like a pannable canvas.

### Mouse

- Press and hold the middle mouse button inside the wall to initiate panning.
- Drag horizontally or vertically to move the viewport.
- Support diagonal movement.
- Content should follow the drag direction naturally.
- Release the middle button to end panning.
- Clamp movement to valid content boundaries.

Reuse the existing horizontal and vertical scroll state.

### Keyboard

Add:

- Shift+Left: pan viewport left.
- Shift+Right: pan viewport right.

Use the existing horizontal wheel scroll increment.

Preserve ordinary arrow-key selection, vertical navigation, mouse wheel and Shift+wheel behavior.

### Interaction requirements

- Panning must not change the selected occurrence.
- Do not automatically recenter on the selection during manual panning.
- Resume automatic selection visibility when the user explicitly navigates to another occurrence.
- Preserve Follow and Pinned Detail.
- Preserve existing left-click selection and text-selection behavior.
- Keep round numbers fixed horizontally.
- Keep token references aligned with their corresponding content positions.
- Keep panning isolated to the Session pane.

Verify middle-button press, drag and release handling through the existing terminal mouse-event system.

## G2 — Off-screen latest input-token indicator

Currently, token references disappear when their endpoints leave the horizontal viewport.

Keep the newest available recorded input-token reference visible when its inference endpoint is beyond the right edge.

Example:

```text
In  ↑30.7k                 ↑58.6k                  106.9k →
```

Requirements:

- Right-align the off-screen indicator in the token-axis footer.
- Use a right-facing arrow to indicate that the corresponding endpoint is outside the viewport.
- Give this indicator priority over overlapping secondary references.
- When the endpoint becomes visible, remove the directional indicator and render the ordinary aligned reference.
- Do not display both representations simultaneously.
- Recalculate visibility after panning, resizing, density changes, terminal zoom and session updates.
- Preserve the existing sampled-reference algorithm.
- Use recorded input tokens, not cumulative or total token usage.
- Preserve missing-usage semantics.

Do not introduce another metric track or additional panel.

## Verification

Verify:

- Middle-button dragging in all four directions and diagonally.
- Dragging against viewport boundaries.
- Keyboard panning without selection changes.
- No selection-induced viewport snapping.
- All four brick densities.
- Fixed round-number axis.
- Token references moving with horizontal content.
- Off-screen endpoint becoming visible and hidden again.
- Terminal resizing and font zoom.
- Narrow panes and overlapping reference labels.
- Sessions with compaction or missing token usage.
- Existing Execution behavior and unrelated pane interactions.

Test actual middle-button dragging through Windows ConPTY where possible. Report terminal compatibility limitations rather than introducing unreliable mouse-event workarounds.

Preserve unrelated workspace edits.

No ingestion changes, new architecture, playback or context editing.

Run focused regression tests, formatting, strict Clippy and one final clean local test suite.

Commit separately, update documentation and stop for manual visual acceptance.
