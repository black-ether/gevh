- Outcome — Implemented in a separate local commit, ready for [manual visual acceptance](../docs/inference-dots/README.md).
- What changed — Selectable dots close five repeating color groups. Three shades distinguish input, operations and output. Detail shows Progress and Metadata retains `commentary`.
- How — Verified 305 fixture and 382 private prefixes, compared rendered frames across four themes, and passed formatting, strict Clippy and all 132 Windows tests in a clean build.
- Left over — Selected dots use green and an underline by default. Custom brick fills stay with the demo. The first run reused two temporary probes and failed. The clean run passed. Other platforms and terminal fonts remain unverified.

## Milestone plan

- [x] Show inference dots and group Execution activities by round boundary
  - [x] Preserve order, IDs and links while grouping through each boundary, including open and empty intervals.
    - Where — `src/execution.rs` retains the existing tie rule in `wall_order`. `src/app.rs` caches the number of preceding rounds with each wall ID in `sync_wall`.
    - Evidence — The interval regression starts with no rounds, adds three adjacent rounds, then ends with a user message. Reflow and scrolling checks compare rendered cells by slot. Local before/after hashes of wall IDs and serialized activities including links matched for the dense fixture, gev retrieval and private reference.
  - [x] Render centered dots and compact three-level colors across themes and settings, with clear selection and statuses.
    - Where — `src/appearance.rs` defines interval shades, `src/execution.rs` assigns glyphs and tones by semantic content, and `src/ui.rs` draws them in the existing hit rectangles. Failure and cancellation use ✗ and ⊘ beside a model dot. Visible reasoning remains in model Detail.
    - Evidence — The contrast regression verifies increasing luminosity and at least 4.5 to 1 contrast for all five hues across Slate, Ocean, Forest and Plum. Text and emoji tests cover clear backgrounds in 3 × 1 and 4 × 2 slots. Saved selection, background and text weight remain active. Per-kind fills are retained for synthetic sessions.
  - [x] Verify mouse and keyboard navigation, Detail, Progress, Metadata, Follow and pins.
    - Where — `src/app.rs` viewport tests and `src/ui.rs` rendering tests exercise the unchanged interaction paths. `src/execution.rs` changes only presentation labels.
    - Evidence — The gev navigation test initially found `t` instead of ●. It now selects by padding, dot and arrows, pins #3, and resumes following #1 with its first-token timing. Fixture checks cover visible reasoning, status, usage, references, raw phase and semantic role. Private Detail checks included all 45 model rounds and Progress references #8 and #28.
  - [x] Check fixtures, private prefixes, compatibility and rendered comparisons. Run formatting, strict Clippy and final tests.
    - Where — [Rendered comparisons](../docs/inference-dots/README.md), `PLAN.md`, `MAP.md` and the local check under ignored `target/inference`.
    - Evidence — Local prefix replay compared 26,191 fixture and 32,851 private slot positions and colors against stable IDs. The private reference retained 171 activities and 45 rounds. Private frames stayed local. Matched fixture frames show 169 activities at 108 × 16, selected model Detail at 112 × 22 and gev retrieval at 96 × 18.
    - Evidence — 24 focused checks passed. The first suite reused a probe binary without its environment variables. A fresh build of the isolated source passed `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked --all-targets` with 129 library and 3 main tests, including toolbar, selectors, file links, layouts, shell, shortcuts and demo coverage. No paid requests, remote CI or ingestion changes.
  - [ ] Manual visual acceptance by the user.
    - Pending as requested. The examples use rendered terminal cells. Verify the final appearance in your terminal.

## Original request

# Inference dots and session wall visual grouping

The semantic accuracy corrections are accepted within their verified scope.

Redesign the Execution wall's visual grammar to distinguish model inference boundaries from ordinary content and execution activities.

## 1. Inference dots

Replace the ordinary rectangular Model inference brick with a small, filled dot (`●` or an equivalent suitable terminal glyph).

- Preserve the existing model activity and stable identity.
- Center the dot within its existing logical grid slot.
- Do not enlarge the wall, increase spacing or change the existing brick dimensions.
- Keep dots selectable through mouse and keyboard navigation.
- Selecting a dot displays the existing model inference Detail, including usage, timing, response status, reasoning and related activities.
- Preserve Follow and Pinned Detail behavior.
- Use the current projection order. Do not reconstruct or reorder model boundaries for visual purposes.

The dot represents an identified model inference boundary, not necessarily an observed request start.

## 2. Hue-based grouping

Assign a common hue to activities preceding each inference dot.

Each inference dot terminates its current visual group. Activities following that dot belong to the next group.

Illustrative sequence:

```text
[c][?] ● [p][e][s] ● [e][r] ● [a]
 BLUE       OLIVE       AMBER   VIOLET
```

- Rotate through a small palette of approximately five muted, distinguishable hues.
- The terminating dot uses the same hue as its group.
- Consecutive inference dots are valid.
- The final group remains visible even without a subsequent inference.
- Group colors must remain consistent across wrapping, scrolling, resizing and incremental updates.
- Integrate the palette with the existing appearance and theme system rather than hardcoding colors throughout the renderer.

These groups represent visual intervals between inference boundaries. They do not assert that every preceding activity was submitted in the corresponding API request.

## 3. Luminosity-based distinction

Replace the old filesystem read/write coloring assumption with information-flow-oriented luminosity.

Within each group hue, use three subtly different luminosity levels:

| Luminosity | Meaning | Examples |
|---|---|---|
| Darker | Input-oriented content | Instructions, user prompts |
| Medium | Operations or combined content | Tools, shell commands, retrieval, file operations |
| Lighter | Model-generated output | Commentary, final answers, visible reasoning |

Use medium luminosity for ambiguous or unclassified activities.

Do not infer filesystem access from these colors.

Keep the luminosity differences subtle enough that all activities within an inference interval remain visually recognizable as one group.

## 4. Selection and appearance

- Preserve the existing green selection highlight.
- Ensure selected inference dots are clearly distinguishable without turning them back into rectangular bricks.
- Preserve existing activity glyphs and compact brick geometry.
- Maintain sufficient glyph contrast against every group color.
- Keep failure and cancellation indicators distinguishable without unnecessarily overriding group identity.
- Preserve the existing low-pixel visual style.
- Do not introduce group borders, additional spacing, separators or large labels.

Rename the visible Commentary label to Progress, while preserving the original semantic role and source terminology in Metadata.

## 5. Architecture

Implement this as a projection and rendering change.

The existing semantic model, evidence model and ingestion API remain unchanged unless a concrete correctness issue requires otherwise.

Group assignment should be deterministic and independent of the source harness.

Do not introduce Codex-specific rendering logic.

Preserve model rounds as first-class entities. The visual dot will later serve as an entry point into Context mode for the corresponding round.

Do not implement Context mode yet.

## 6. Compatibility

Preserve all existing:

- Detail toolbar controls.
- Profile, Provider and Model dropdowns.
- File links and Metadata.
- Selection, pinning and scrolling.
- Workspace layout persistence.
- Shell panes and keyboard shortcuts.
- Synthetic demo functionality.

Do not replace, relocate or remove unrelated UI elements.

Where the synthetic demo lacks actual inference boundaries, do not fabricate imported-session semantics merely to achieve visual parity.

## 7. Verification

Use the existing fixtures and private reference rollout.

Verify:

- Correct grouping across consecutive model rounds.
- Sessions beginning or ending without an inference boundary.
- Consecutive inference dots.
- Sessions with no identified model rounds.
- Stable colors across resize, scrolling and prefix updates.
- Mouse and keyboard selection of dots.
- Correct model Detail and pin resolution.
- Readable glyphs across existing themes.
- Preservation of activity counts, identities and relationships.

Provide before-and-after rendered examples at identical terminal dimensions, including a densely populated session wall.

Visual acceptance is essential. Passing tests alone is insufficient.

## Constraints

- No ingestion redesign.
- No additional semantic normalization layer.
- No separate Round panel.
- No Context mode, playback or live monitoring.
- No new harness adapters.
- No unrelated cleanup.
- No paid model requests.
- Preserve unrelated workspace edits.

Run focused regression tests, formatting, strict Clippy and one final local test suite.

Commit separately, update the milestone record and stop for manual visual acceptance.
