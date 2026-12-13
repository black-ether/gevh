- Outcome — Done locally. [Rendered examples](../docs/context-wall/README.md) are ready for manual visual acceptance and independent evaluation.
- What changed — The Session toolbar switches between Execution and read-only Context. Each mode keeps its selection and scroll position. Pins stay on their original input.
- How — All 141 Windows tests, formatting and strict Clippy passed. The wall matched all 2,680 Codex fixture inputs and 3,497 private inputs, plus both gev and compaction fixtures.
- Left over — Codex history is partial. gev copies lack origin links and display in gray. Metadata-only instructions stay outside the wall. Manual review and other platforms remain unverified.
- Binary size — 2,145,792 → 2,173,440 bytes on Windows with `cargo build --release --bin gevh`.

## Plan

- [x] Add round-by-round Context inspection to the Session wall
  - [x] Preserve projected order, identities, origin, evidence and compaction.
    - Where — `src/context.rs` indexes each model and its ordered input slice. History source lines and replacement records anchor intervals. Each dot uses the existing model ID. No changes to the readers, content store or JSON contract.
    - Evidence — `src/context/tests.rs` checks each projected occurrence and body against inspector JSON. Equal user text at different lines can have different hues. The replacement fixture drops from seven inputs to two. Unavailable, recorded, inferred and synthetic hash-verified evidence have separate checks.
  - [x] Support wrapped navigation, independent state, selection, Follow and pins.
    - Where — `src/app.rs` keeps mode-specific wall state and identifies inputs by model ID and input index. `src/layout.rs` wraps logical rows and uses wide vertical coordinates. Context uses the full pane height. The existing rolling limit stays on Execution.
    - Evidence — All 2,722 Codex slots were keyboard-reachable at both brick sizes. Wheel, mouse, Page Down, End, switching, reflow, Metadata, pin and Follow checks passed. A 70,002-slot test reached row offset 210,003. A late sampling update shifted positions without moving the selection or pin to another input. A missing pinned input stays explicitly unavailable.
  - [x] Reuse semantic Detail, model metrics, controls and the existing palette.
    - Where — `src/session/semantic.rs` and `semantic/tools.rs` share role and tool projection. `src/execution.rs`, `src/ui.rs` and `src/appearance.rs` present one selected occurrence and share dot rendering. Input Detail resolves its own file target.
    - Evidence — Recorded gev timing and unknown usage, Codex round 2 usage, separate tool arguments and output, stable hues and selection all passed. The 108 × 16 Execution comparison against the accepted capture differed only in 19 toolbar cells. The full suite covered workspace, shell, demo, selection, file and clipboard regressions.
  - [x] Verify both gev captures, Codex, compaction, incremental snapshots and the private reference.
    - Where — `src/context/tests.rs`, `tests/fixtures/context-window.jsonl` and local checks in ignored `target/context-review`.
    - Evidence — The direct and NEED fixtures had 2 and 6 total input positions. The window fixtures had 1 and 16. Across 305 Codex and 382 private prefixes, existing input IDs kept their source lines and origins. Final projections matched 42 and 45 model rounds, including 421 and 723 unavailable positions respectively. The private reference had 171 activities and 845 repeated result positions. All model Details rendered. No private examples were published.
    - Limits — [Coverage notes](../docs/context-wall/README.md#projection-limits) describe unavailable outbound envelopes, instructions outside sampled history, absent per-replacement references, gev request-local copies and unreadable payloads. Gray denotes unknown origin. The wall preserves the projection’s unavailable entries.
  - [x] Provide rendered examples, update documentation and run final local checks.
    - Where — [Six rendered frames](../docs/context-wall/README.md), `PLAN.md`, `MAP.md`, `docs/SESSION-IMPORT.md` and `docs/SEMANTIC-ACTIVITY.md`.
    - Evidence — The initial focused runs exposed a missing explicit refresh in the prefix test and stale pointer focus after resize. Both were corrected. All 14 imported and 9 Context tests passed. A clean staged checkout passed `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked --all-targets` with 138 library and three main tests. Both release measurements used the same Windows workspace with its unrelated edits. No dependency changes, paid requests or remote CI.
  - [ ] Manual visual acceptance and independent evaluation.
    - Pending as requested. The examples are Ratatui test-backend renders. Actual terminal fonts and non-Windows platforms remain unverified.

## Original request

# Context mode — round-by-round context wall

The inference-dot milestone `85c532f` is accepted following successful manual visual evaluation.

Implement the second Session wall mode: Context.

## 1. Objective

The existing Execution wall displays newly observed activities chronologically.

Context mode must instead display the available request-context snapshot for every identified model round, including retained information from earlier rounds.

Reuse the existing session evidence model, Context projection, semantic normalization, inference identities and visual language.

Do not combine Execution and Context into expandable rows or a hybrid view.

## 2. Mode switching

Add one compact Execution/Context toggle to the existing Session toolbar.

- Execution remains the default.
- Preserve the current Execution wall exactly as it is.
- Context replaces the wall contents within the same Session pane.
- Do not introduce another top-level tab or separate Round pane.
- Do not require a new global keyboard shortcut.
- Preserve selection and viewport state independently when switching modes.

## 3. Round-by-round layout

In Context mode, display one logical row per identified model round.

Each row contains the ordered input-context occurrences associated with that request.

Illustrative layout:

```text
01  ▪▪▪▪ ●
02  ▪▪▪▪▪▪▪▪▪ ●
03  ▪▪▪▪▪▪▪▪▪▪▪▪▪ ●
04  ▪▪▪▪▪▪▪▪▪▪▪▪▪▪▪▪▪▪▪▪ ●
05  ▪▪▪▪▪▪▪ ●
```

The shorter final row could represent context removal or compaction, where supported by evidence.

Requirements:

- Show a compact round number at the beginning of each logical row.
- Preserve existing brick dimensions and spacing.
- End each round with its selectable inference dot.
- Start the next round on a new row.
- Wrap long contexts into continuation rows without shrinking bricks.
- Keep logical round boundaries recognizable across wrapping and scrolling.
- Do not omit content merely because it exceeds the terminal width.
- Keep all rounds accessible through vertical scrolling.
- Do not introduce expandable rows.

Initially display request inputs only. Model outputs remain inspectable through the inference Detail and Execution wall. Do not append a duplicated output timeline to every Context row.

## 4. Actual context membership

Use the existing `Round.inputs` and headless Context projection as the authoritative source of available request-context occurrences.

Do not construct a context snapshot by simply collecting every earlier Execution activity.

Support:

- Base, system and developer instructions.
- User messages.
- Retained assistant messages.
- Retained tool invocations and results.
- Recorded retrieval content.
- Compaction replacements.
- Other available request-context occurrences.

Retained content must appear again in each round where its inclusion is recorded or supported by reconstruction.

Preserve occurrence order and multiplicity.

An activity and a context occurrence are not the same entity. Do not deduplicate repeated occurrences merely because they share identical content.

## 5. Hue and luminosity

Reuse the existing inference palette and three luminosity levels.

In Execution mode, hue identifies the interval in which an activity appeared.

In Context mode, hue identifies the original introduction interval of a content occurrence where that origin can be established.

For example, if blue content introduced before round 1 remains in rounds 2 and 3, preserve its blue hue in those rows.

- Do not recolor all retained content using the currently displayed round's hue.
- Do not infer common origin solely from equal text or matching content hashes.
- Use a neutral appearance where origin cannot be established.
- Preserve the existing information-oriented luminosity distinction.
- Preserve the green selection highlight.
- Keep evidence distinctions independent of hue and luminosity.

Context compaction should naturally change the visible arrangement of bricks according to the reconstructed request snapshot. Do not simulate compaction or assume monotonically increasing context.

## 6. Evidence and cross-harness compatibility

Context availability differs between harnesses.

Preserve the existing evidence distinctions:

- Recorded.
- Hash-verified.
- Inferred.
- Unavailable.

Use compact visual indicators where necessary, with complete evidence information available in Detail.

Preserve unavailable occurrence positions. Where the source establishes a coverage gap but not its size or position, show a coverage indicator rather than inventing placeholder occurrences.

For gev, use recorded request content where available.

For Codex, use existing reconstructed history and sampling evidence. Do not claim exact outbound request reconstruction.

Do not introduce harness-specific branches into the Context renderer.

Do not implement Claude Code yet.

## 7. Selection and Detail

Every context brick must be individually selectable using existing keyboard and mouse conventions.

Bind context selection to a stable occurrence identity scoped to its model round and direction, rather than a wall position or content hash alone.

Selecting a context occurrence should display:

- Semantic content and role.
- Actual text, command, arguments or result, as applicable.
- Selected model round.
- Original introduction interval, where known.
- Recorded or inferred retention information.
- Evidence and source references.
- Unavailable-content explanations where applicable.

Reuse the existing Detail visual language.

Selecting an inference dot must display the associated model-round Detail, including usage, timing, lifecycle and coverage.

Preserve Follow and Pinned Detail.

A pinned occurrence must remain bound to its original round and occurrence when switching modes. Never silently retarget a pin to an identical-looking occurrence in another round.

## 8. Metrics

Keep token usage associated with its model round.

Do not assign estimated token counts to individual bricks.

Do not imply that brick counts or physical row widths measure token consumption.

Missing metrics remain unavailable rather than zero.

## 9. Performance and architecture

Reuse the existing shared session state and content store.

Avoid copying retained prompts and tool results into every Context row.

Use lightweight occurrence references and prepare expensive Detail content only where necessary.

Reuse existing wall geometry, scrolling and rendering mechanisms where practical.

Account for long sessions containing many rounds and thousands of retained context occurrences.

Avoid repeatedly reconstructing or rendering the entire session on every frame.

Do not introduce another ingestion system, semantic normalization layer or speculative abstraction.

## 10. Verification

Use both existing gev fixtures, the Codex fixture, compaction fixtures and the private reference rollout.

Verify:

- Context rows match the existing headless Context projection.
- Retained occurrences appear in subsequent rounds.
- Repeated identical content remains distinguishable.
- Origin hues remain consistent where established.
- Unknown origins and unavailable content remain explicit.
- Compaction removes or replaces context according to evidence.
- Long rows wrap correctly.
- Selection, scrolling, Follow and pins remain stable.
- Mode switching preserves independent view state.
- Inference dots show correct round metrics.
- Incremental snapshots do not unnecessarily invalidate existing occurrence references.
- Execution mode and the synthetic demo remain unaffected.

Provide rendered examples showing:

1. Context accumulation across several rounds.
2. Context after compaction.
3. A selected retained tool result in Detail.
4. A narrow terminal with wrapped context rows.
5. gev and Codex using the same presentation.

Report any limitations in the existing Context projection discovered during implementation. Do not silently compensate by inventing data.

## Constraints

- Read-only static Context inspection.
- No context editing.
- No playback or live monitoring.
- No Claude adapter.
- No expandable or hybrid Execution/Context rows.
- No separate Round panel.
- No unrelated interface redesign.
- Preserve Edit, Clean, Restore, Profile, Provider and Model controls.
- Preserve workspace persistence, shell panes, file links, Metadata and clipboard behavior.
- Preserve unrelated workspace edits.
- No paid model requests.

Run focused regression tests, formatting, strict Clippy and one final local verification suite.

Commit separately, update PLAN.md, MAP.md and the relevant documentation.

Stop for manual visual acceptance and independent evaluation.
