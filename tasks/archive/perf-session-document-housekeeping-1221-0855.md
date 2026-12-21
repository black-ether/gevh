# perf — Session document performance housekeeping

Agent: DeepSeek-V4.1-Flash-1214 (pi)
Started: 2026-12-21 08:44:00 +0800
Completed: 2026-12-21 08:54:41 +0800

Baseline: `533f5c7ee644df80e99a85ba72a7b938a4482483` on `q3-terminal-recording`.

## Report

- Outcome: done.
- Removed redundant work:
  - Session-wide Progress numbering now lives in `SemanticProjection::progress_numbers`, built once per snapshot revision. `Document::number_progress` reads only `projection.progress_number(line)` for blocks already in the document; per-resource document builds no longer scan `session.activities`.
  - `FlowDocKey` now includes the full `Palette`, so runtime theme changes rebuild cached Flow documents instead of reusing stale colours.
  - Ordinary Detail Metadata lines are built lazily through a closure in `append_metadata_section`; collapsed Metadata renders only its header and constructs no metadata body lines.
  - Round Detail rendering now builds the round document once via `execution::round_detail_with_header`, deriving both the fixed header strings (`Document::summary_lines`) and the body from that single document instead of rebuilding the header separately and draining it.
  - No new document duplication introduced: existing `Document`, `Body`, `round_summary_lines`/summary-lines and metadata helpers are reused; obsolete round playback wrappers were replaced by the single-build helper.
- How: updated `src/session/projection.rs`, `src/session/document.rs`, `src/appearance.rs`, `src/execution.rs`, `src/ui.rs`; added regressions in `src/app/detail_settings_tests.rs`, `src/app/flow_detail_tests.rs`, `src/ui.rs`.
- Verification:
  - `cargo fmt --all`; `git diff --check` clean.
  - Existing Progress numbering/settings test passed (`progress_sections_are_numbered_in_session_order_and_stable_under_settings`).
  - New playback/live-growth test passed (`progress_numbering_stays_stable_across_playback_and_live_growth`).
  - New Flow runtime theme test passed (`flow_theme_change_refreshes_cached_document_colours`).
  - New collapsed Metadata laziness test passed (`collapsed_metadata_section_does_not_construct_metadata_lines`).
  - Metadata open/copy/close, ordinary round header, Detail settings, `app::flow_detail_tests` (18), `app::round_detail_tests` (3 passed / 3 ignored), `app::playback_tests` (18 passed / 2 ignored) passed.
  - Full lib suite: 712 passed, 17 ignored, 1 transient unrelated failure (`app::terminal_recording_tests::retention_preserves_active_recording_from_another_app_instance`); that test passed immediately on isolated rerun.
- Left over:
  - No new benchmark framework or timing measurement added, per scope.
  - Progress no-traversal confirmation is by code path/projection reuse plus numbering stability tests, not runtime instrumentation.
  - Private `GEVH_REFERENCE` tests remained ignored; no push/merge performed.

## Requirements checklist

- [x] Session-wide Progress numbering moved into per-snapshot semantic projection; numbering preserved and stable under hide/fold/playback/live growth; per-resource documents no longer scan the session for Progress numbers.
- [x] Flow palette/theme cache invalidation corrected; stale palette verified and regression-tested.
- [x] Non-Flow Metadata lines not constructed when Metadata is collapsed.
- [x] Duplicate round-header construction removed from ordinary Detail redraw.
- [x] Checked corrections introduce no additional document duplication; reused existing components.
- [x] Formatting and focused tests passed; resource constraints followed (`--jobs 1`, one build at a time, main target directory).

## Original prompt

# Q4.2a — Session document performance housekeeping

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `533f5c7ee644df80e99a85ba72a7b938a4482483`

Follow AGENTS.md.

Reference: Q4-ARCH-SESSION-ARCHITECTURE-REVIEW.md, particularly findings 1–2 and migration step 0.

## Objective

Remove inexpensive, clearly identified redundant work before implementing session transcript export and search.

## Scope

1. Move session-wide Progress numbering into the existing per-snapshot semantic projection.

   - Preserve current numbering exactly.
   - Preserve stability under hiding, folding, playback and live growth.
   - Per-resource document generation must not scan the entire session to calculate Progress numbers.

2. Correct Flow palette/theme cache invalidation.

   - Verify whether runtime theme changes can produce stale cached colours.
   - Include palette identity or theme generation in the cache key if required.

3. Avoid constructing non-Flow Metadata lines when Metadata is collapsed.

4. Remove duplicate round-header construction during ordinary Detail redraw.

5. Inspect whether these corrections introduce any additional document duplication. Reuse existing components.

## Verification

- Existing Progress numbering tests.
- Flow and ordinary Detail regression tests.
- Playback and live-growth numbering.
- Metadata opening, copying and closing.
- Runtime theme changes, where supported.
- Confirm that per-round Progress numbering no longer traverses the session.

No new benchmark framework is required.

## Resource constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or independent target directories.
- Stop on allocation failures or abnormal system resource pressure.

## Non-goals

- No transcript export or search implementation yet.
- No harness architecture migration.
- No parser grammar changes.
- No semantic ownership changes.
- No broad caching redesign.
- No new dependencies.
- No configuration changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Keep this task small. Run formatting and focused tests, commit locally, and report exact SHA, removed redundant work, verification and limitations."C:\Users\ncode\scripts\gev-docs\Q4-ARCH-SESSION-ARCHITECTURE-REVIEW.md"
