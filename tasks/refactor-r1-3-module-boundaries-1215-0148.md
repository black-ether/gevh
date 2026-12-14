# refactor — R1.3 remaining stable module boundaries

- Agent: Coder S
- Started: 2026-12-15T01:47:57+08:00
- Completed: _pending_
- Repository: https://github.com/black-ether/gevh
- Branch: `r1-app-test-module-relocation` (continues from `cb8ac1c`)
- Baseline for this round: `cb8ac1c` — R1.2 accepted (`src/app.rs` 1,824 lines, 282 tests)

## Original prompt (verbatim)

> # R1.3 — Remaining Stable Module Boundaries
>
> R1.2 accepted following reported verification and physical launch testing.
>
> Continue from `r1-app-test-module-relocation` at `cb8ac1c` or its documentation-only descendant.
>
> Reuse Ether's research and the extraction-and-verification procedure established during R1.1–2. Update the existing skill rather than creating an overlapping skill.
>
> ## Objectives
>
> Complete the behavior-preserving application decomposition before independent evaluation.
>
> ### A. Production extraction
>
> Extract:
>
> - Detail and Answer coordination, with related supporting types → `app/detail.rs`.
> - Playback transport and coordination → `app/playback.rs`.
>
> Inspect actual dependencies before deciding where prompt submission and glyph-related helpers belong.
>
> Settings keyboard handling has already moved to `input_key.rs`. Do not create another module unless a coherent responsibility justifies it.
>
> ### B. Test organization
>
> Review the 3,517-line `app/viewport_tests.rs`.
>
> Where existing test groups and helper dependencies permit, separate tests by responsibility:
>
> - Session view ownership and lifecycle.
> - Navigation and input.
> - Viewport geometry and rendering.
> - Detail behavior.
> - Live updates and playback.
>
> Reuse existing test modules where appropriate.
>
> Preserve shared helpers without duplication. Keep tightly coupled tests together rather than forcing artificial boundaries.
>
> Preserve test bodies, fixtures and assertions. Account explicitly for test-path changes.
>
> ## Keep centralized
>
> Do not extract or redesign:
>
> - Shared session projection construction.
> - Session source selection and snapshot ownership.
> - Recording registration and replacement.
> - View-to-session binding.
> - Application initialization.
> - Frame scheduling and redraw coordination.
>
> These responsibilities will be reconsidered during L4.1.
>
> ## Constraints
>
> - No production behavior changes.
> - No state ownership changes.
> - No new architectural abstractions.
> - Preserve public APIs and re-exports.
> - Use the narrowest necessary visibility.
> - Preserve terminal ownership, tab persistence, zoom and independent Session views.
> - Reconcile the R1.2 report's statement that two fields received visibility changes with its statement that no field changed visibility.
>
> ## Verification
>
> For intermediate extractions, use token-equivalence checks, compilation, formatting and targeted tests.
>
> At the final checkpoint:
>
> - Compare function and test inventories against the accepted pre-R1 baseline.
> - Account for every relocated function, supporting type and test.
> - Confirm equivalent implementation bodies and unchanged behavioral assertions.
> - Run the full regression suite, Clippy and release build.
> - Compare all eight established benchmark dump configurations.
> - Record final file sizes, line counts and binary sizes.
>
> Do not repeatedly run the full test suite without a specific verification need.
>
> Record known intermittent PTY failures without reopening their investigation.
>
> ## Deliverables
>
> Commit coherent extraction steps separately.
>
> Update MAP.md, PLAN.md and task records.
>
> Produce a consolidated R1 before/after responsibility map.
>
> Push the branch and stop at awaiting evaluation.
>
> Do not merge into main. Do not begin L4.1.
>
> The next assignment will be independent evaluation by Ether.

## Reconciliation — R1.2 visibility wording

The R1.2 record said both "3 types and 2 fields gained `pub(super)`" and "no field
visibility changed anywhere". Both were about the same two fields; the second sentence was
wrong as written. Corrected in
`tasks/refactor-r1-2-app-decomposition-1215-0110.md`: two fields did change
(`PendingTabs::shells`, `PendingTabs::active`, `pub(super)`, read by `terminals.rs`), and no
**`App`** field changed visibility at any point in R1.1–R1.2.

## Plan

### A. Production

1. `app/detail.rs` ← Detail/Answer coordination and its supporting types.
2. `app/playback.rs` ← playback transport.

Deliberately staying in `app.rs` (centralized, per the prompt), with the reason recorded:

- `submit_question` / `submit_prompt` — they mutate the shared session model
  (`session.submit_question`, `arrived`, `latest_question`, `session_started`) and then set
  a Session view's selection; that is session-source plus view-binding policy, not Detail
  coordination.
- `status_glyph` / `kind_glyph` / `tile_glyph` — they render wall tiles, tab labels and the
  status column for every pane kind and only read `self.glyphs`/`clock_ms`; they are not
  Detail-specific, and a `glyphs.rs` would be a module with no state of its own.
- `next_detail_completion` — a frame-scheduling deadline (`next_wakeup`, `advance_session`)
  that reads Detail state; frame scheduling is centralized by instruction.
- `restart_session`, `sync_wall`, `sync_session_views`, `tick`, `next_wakeup`,
  `advance_session` — centralized by instruction.

### B. Tests

Split `app/viewport_tests.rs` by responsibility where the groups are already separable,
keeping shared fixtures in one place rather than duplicating them. Plan refined against the
actual test list before the split; test names and bodies stay byte-identical apart from the
module path, and the path changes are listed explicitly in the record.

## Log

### Step A1 — `app/detail.rs`

- Moved: `detail_event_index`, `detail_event`, `detail_id`, `detail_input`,
  `prepare_detail`, `set_detail_scroll`, `toggle_metadata`, `open_imported_file`,
  `toggle_live`, `toggle_detail_pin`, `answer_viewport`, `answer_event`; items `DetailId`,
  `TextViewport` (+ `impl TextViewport`), `DetailView`.
  `src/app.rs` 1,824 → 1,605 lines; `detail.rs` 224 lines. All 16 blocks verified verbatim
  in `HEAD:src/app.rs` (cutter) and 15 re-checked by `verify_moved_blocks.py` after
  formatting — zero re-wraps, zero token differences.
- Visibility changes (all `pub(super)`, i.e. visible in `app` and its children):
  methods `detail_event` (called by `next_detail_completion` in `app.rs` and
  `input_key.rs`), `detail_id` (`managed.rs` plus the tests), `toggle_metadata` /
  `open_imported_file` (`input_key.rs`, `input_mouse.rs`), `toggle_live` (`managed.rs`,
  `input_mouse.rs`), `toggle_detail_pin` (`managed.rs`, `input_key.rs`, `input_mouse.rs`);
  `TextViewport` fields `event`, `scroll`, `page`, `max_scroll` and methods `scroll_by`,
  `handle_scroll_key` — the existing test modules read and drive them directly.
  - `content_scroll` stays private: only `detail.rs` touches it.
  - `detail_event_index`, `detail_input`, `prepare_detail`, `answer_viewport` keep
    `pub(crate)` (`ui.rs`); `set_detail_scroll`, `answer_event` keep `pub`; `DetailId`,
    `TextViewport`, `DetailView` keep `pub(crate)`.
- Re-export: `pub(crate) use detail::{DetailId, DetailView, TextViewport};` in `app.rs`
  keeps `crate::app::DetailId` (`managed.rs`) and `crate::app::TextViewport` (`ui.rs`)
  resolving, and keeps the test modules' `use super::*;` working. No other file changed.
- Kept in `app.rs` by decision: `submit_question`/`submit_prompt` (they mutate the shared
  session and the Session-view selection) and `status_glyph`/`kind_glyph`/`tile_glyph`
  (cross-cutting tile/tab/status rendering, not Detail-specific).
- Verification: `cargo check --all-targets`, `cargo fmt -- --check`, strict clippy clean;
  `cargo test --lib` 272 passed / 0 failed / 10 ignored.

### Step A2 — `app/playback.rs`

- Moved: `playback_control`, `control_at`, `timeline_preview`, `seek`, `advance_playback`;
  items `TimelineDrag` (+ `impl TimelineDrag`). `src/app.rs` 1,605 → 1,477 lines;
  `playback.rs` 133 lines. All 7 blocks verified verbatim in `HEAD:src/app.rs`, then
  re-checked after formatting: zero re-wraps, zero token differences.
- Visibility changes (all `pub(super)`): `seek` (`input_mouse.rs` releases a timeline drag
  through it), `advance_playback` (`tick` in `app.rs`), `control_at` and
  `TimelineDrag::update` (the playback tests drive the transport with an explicit `now`),
  `struct TimelineDrag` and its `track`/`total`/`target` fields (`input_mouse.rs` builds
  one and `timeline_preview`/the tests read `target`).
- Re-export: `use playback::TimelineDrag;` in `app.rs` for the `timeline_drag` field;
  `input_mouse.rs` and the test modules keep the name through `use super::*;`.
- Kept in `app.rs` by decision: `restart_session` (recording replacement), `tick`,
  `next_wakeup`, `advance_session` (frame scheduling), and the `playback`/`imported` fields.
- Note for the procedure: the caller grep that derives visibility must include the
  `#[cfg(test)]` modules. Filtering them out here missed `control_at`, `TimelineDrag::update`
  and three fields, which then surfaced as 33 compile errors instead of a derived list.
- Verification: `cargo check --all-targets`, `cargo fmt -- --check`, strict clippy clean;
  `cargo test --lib` 272 passed / 0 failed / 10 ignored.
