- Outcome — Done locally and ready for [manual visual acceptance](../docs/context-wall/README.md#density-comparisons).
- What changed — Both walls remember their own density. Context keeps one row per round, fixed round numbers and sampled input-token references.
- How — Geometry and controls are in `794ec3e`, token references in `c78de73`. Formatting, strict Clippy, all 149 clean Windows tests and the private rollout checks passed.
- Left over — Review the [42-round Micro view](../docs/context-wall/density/wall-context-all.png) and other fixture renders. Terminal fonts and other platforms remain unverified. The latest recorded round wins at repeated lengths. Unrelated edits remain uncommitted.
- Binary size — 2,173,440 → 2,191,360 bytes on Windows.

## Plan

- [x] Extend Session brick sizes and scroll Context by round and occurrence
  - [x] G1 — Four densities, controls, independent saved preferences, glyphs and hit testing.
    - Where — `src/layout.rs`, `src/app.rs`, `src/ui.rs` and `src/main.rs` share Size, toolbar hit rectangles and two optional appearance keys.
    - Evidence — All 147 working-tree tests and strict Clippy passed. Tests cover every size in both modes, toolbar and shortcut state, restored preferences, emoji fallback, status dots, selection, pinned Detail cells and live shell grid dimensions.
  - [x] G2 — Fixed round numbers, unwrapped rows, navigation, anchors, evidence and pins.
    - Where — `Flow::recompute_rows`, `App::ensure_visible` and `ui::draw_wall_area` keep wide offsets, whole columns and fixed numbers. The former ! meant nonempty round gaps, ↳ meant a wrapped continuation. Input and model Detail retain coverage and evidence.
    - Evidence — Context tests traverse 2,722 positions at each size, pan past short rows, reveal by keyboard, preserve mode state, reach column 69,999 and number 101 rounds. The pin comparison uses pinned frames on both sides after an initial mismatch on the pin icon.
- [x] Sample recorded input tokens at Context round endpoints
  - [x] G3 — Fixed bottom references, deduplication, spacing, zero, missing and nonmonotonic values.
    - Where — `Context::sample_usage` samples recorded input usage by occurrence count. `Flow::screen_x` locates both dots and reference arrows. `ui::draw_input_references` handles edges, collisions and unavailable usage.
    - Evidence — 17 Context tests and strict Clippy passed, including compaction, latest duplicate wins, zero, total-only usage, nonmonotonic values, four themes and alignment across both scroll axes and all sizes. The separate private probe confirmed all four supplied measurements.
- [x] Document and verify Session density and Context axes
  - [x] G4 — Fixtures and private rollout, comparisons, workspace compatibility and clean checks.
    - Where — `src/context/tests.rs`, `src/layout.rs`, `src/ui.rs`, `PLAN.md`, `MAP.md`, `README.md`, `docs/SESSION-IMPORT.md` and the [guide and ten renders](../docs/context-wall/README.md#density-comparisons).
    - Evidence — Codex, both gev captures and both compaction/window fixtures passed. The private check traversed all 171 activities and 3,542 Context slots at all four sizes, confirmed the supplied input counts and usage, and showed four labels at Micro. Only public fixture frames were saved. Both modes have four 120 × 26 comparisons. The 150 × 48 Micro frame contains all 2,722 Codex slots. A scrolled Compact frame begins at round 23, column 61.
    - Verification — The temporary probe initially shared a Cargo target with the workspace, which reused two probe tests outside their environment. Separate build directories resolved this. The first minimal export lacked PLAN.md for a fixture file link. The full clean archive of `c78de73` passed `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --quiet -- -D warnings` and `cargo test --locked --all-targets --quiet` with 146 library and three main tests. Both release builds used the same command and existing workspace edits. No ingestion changes, paid requests or remote CI.
  - [ ] Manual visual acceptance.
    - Pending as requested. The renders use Ratatui test-backend cells. Horizontal input uses native wheel events or Shift+wheel, subject to terminal support.

Baseline release build on Windows with existing workspace edits, `cargo build --release --locked --bin gevh`, 2,173,440 bytes.

## Original request

# Session wall density, scrolling and context axes

Context mode milestone `f6f027f` is accepted following successful manual visual verification.

Implement a focused improvement to the existing Session wall. Preserve the current visual design, hue grouping, semantic content and workspace layout.

## G1 — Extend the existing brick size mechanism

Source inspection confirms that `src/layout.rs` currently defines:

- `Size::Small`: (3, 1, 0)
- `Size::Large`: (4, 2, 1)

The tuple represents width, height and gutter in terminal cells.

Extend the existing `Size` mechanism to support four densities:

| Size | Width | Height | Gutter |
|---|---:|---:|---:|
| Large | 4 | 2 | 1 |
| Small | 3 | 1 | 0 |
| Compact | 2 | 1 | 0 |
| Micro | 1 | 1 | 0 |

Keep Small as the default.

Do not introduce a separate zoom abstraction. Correct the outdated source comment describing Small as 2×1.

### Rendering

- Preserve existing glyphs where they fit.
- At Compact size, exact horizontal glyph centering is not required.
- At Micro size, use one-column glyphs without padding.
- Fall back to existing single-column text equivalents when emoji or other wide glyphs cannot fit.
- Never allow glyphs to overwrite neighboring bricks.
- Preserve individual brick colors, inference dots, selection highlights and status distinctions.
- Keep every occurrence individually selectable.
- Do not merge occurrences to increase density.

No Unicode half-block compression, Braille rendering or terminal font manipulation.

### Controls

Extend the existing `t` shortcut to cycle through all four sizes.

Add compact zoom-in and zoom-out controls to the Session toolbar, using the same underlying size mechanism.

Show the current dimensions, such as `3×1`.

Requirements:

- Zoom affects only the Session wall.
- Support both Execution and Context.
- Maintain independent size preferences for the two modes.
- Preserve existing configuration compatibility and persistence.
- Do not introduce mandatory new keyboard shortcuts.
- Detail, shell panes and other workspace components retain their original geometry and text sizes.

### Interaction

Verify mouse hit testing, keyboard navigation, scrolling, selection, Follow and Pinned Detail at every density.

Preserve stable identities and selected content when changing sizes.

## G2 — Context viewport and vertical axis

Disable wrapping in Context mode.

Each model round must occupy exactly one logical horizontal row, regardless of its context length.

Execution mode retains its existing continuous wrapping behavior.

### Scrolling

- Support horizontal scrolling when a context row exceeds the available pane width.
- Preserve vertical scrolling through all rounds.
- Keep the round-number axis fixed during horizontal scrolling.
- Automatically reveal selected occurrences when keyboard navigation moves outside the viewport.
- Preserve scroll anchors and selection during resizing, density changes and mode switching.
- Keep inference dots at their actual positions after the final context occurrence.
- Do not shrink, merge or omit occurrences to fit the available width.

### Vertical axis

Display clean round numbers only:

```
01
02
03
04
05
```

Investigate the exact meaning of the existing exclamation marks and continuation indicators before removing them.

Continuation indicators are unnecessary once wrapping is disabled.

Preserve context coverage and evidence warnings in Detail, Metadata or a compact panel-level indicator.

Do not conceal partial reconstruction or unavailable context.

Round-number width should accommodate sessions with more than 99 rounds.

## G3 — Horizontal input-token reference axis

Add a compact horizontal metric at the bottom of the Context wall.

Do not add a separate token track, chart or additional panel.

The existing bricks represent ordered context occurrences, not equal quantities of tokens. The horizontal metric must therefore be a sampled reference axis rather than an exact token-position ruler.

### Reference selection

Use recorded model-round input token usage.

Select approximately three or four representative rounds whose context occurrence counts are distributed across the horizontal extent of the session.

Prefer distinct, reasonably spaced horizontal positions.

Place each token reference at the horizontal position corresponding to the selected round's context endpoint.

Use the latest round as a reference when its usage is available and its endpoint is suitable. Do not assume that the latest round is necessarily the longest or has the highest token count.

Illustrative measurements from the private reference:

| Round | Input occurrences | Recorded input tokens |
|---|---:|---:|
| 01 | 7 | 19,382 |
| 05 | 17 | 27,812 |
| 25 | 82 | 58,734 |
| 45 | 157 | 106,916 |

The final visualization should display only a few compact labels, such as `27.8k`, `58.7k` and `106.9k`.

### Axis behavior

- Align reference positions with the actual occurrence geometry.
- Recalculate positions when brick density changes.
- Scroll reference positions with the horizontal context viewport.
- Keep the axis fixed at the bottom during vertical scrolling.
- Use fewer labels when terminal width is insufficient.
- Avoid overlapping labels.
- Handle rounds with identical occurrence counts but different token usage deterministically.
- Handle compaction and nonmonotonic token usage without inventing monotonic values.
- Preserve zero versus unavailable token usage.
- Use input tokens, not total tokens.

Label the metric compactly as input-token references, and explain its meaning in existing help or documentation.

Do not interpolate token counts between references, assign estimated tokens to individual bricks or imply that brick widths represent token quantities.

The objective is a coarse quantitative reference for context growth, not a precise per-occurrence token measurement.

## G4 — Verification

Use existing Codex and gev fixtures, compaction fixtures and the private reference rollout.

Verify:

- All four brick sizes in both modes.
- Single-column glyph rendering and fallback.
- Selection and mouse hit testing at every size.
- Inference dots and status indicators.
- Horizontal and vertical navigation.
- Context rows without wrapping.
- Fixed round-number axis.
- Token-reference alignment across size changes and scrolling.
- Missing usage, repeated occurrence counts and nonmonotonic context growth.
- Context coverage preservation.
- Stable Follow and Pinned Detail.
- Independent mode preferences and configuration persistence.
- Existing themes and synthetic demo compatibility.
- Other panes remain unchanged when Session size changes.

Provide rendered comparisons at identical terminal dimensions for all four sizes.

Include a long Context session showing the round-number axis, horizontal token references and the maximum achievable density.

## Constraints

- Extend the existing layout architecture rather than replacing it.
- No separate zoom system.
- No separate token visualization.
- No changes to ingestion or context reconstruction unless a concrete defect is discovered.
- No per-occurrence token estimates.
- No additional top-level tabs.
- No playback, live monitoring or context editing.
- Preserve existing controls and unrelated workspace edits.
- No paid model requests.

Commit geometry and interaction changes separately from the token-reference axis.

Run focused regression tests, formatting, strict Clippy and one final clean local verification suite.

Update PLAN.md, MAP.md and the relevant milestone documentation.

Stop for manual visual acceptance.
