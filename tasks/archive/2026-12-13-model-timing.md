 - Outcome — Done in three local commits and ready for evaluation.
 - What changed — Imported Execution Detail shows inferred response intervals, native observation times and timing uncertainty. [Coverage and rendered examples](../docs/MODEL-RESPONSE-TIMING.md)
 - How — Matched all 45 private ledger rounds. Of these, 44 have intervals and 43 qualify for future heatmap use. Formatting, strict Clippy, 180 clean Windows tests and three private checks passed.
 - Left over — The implementation uses projected outputs. This moved 41 private first-output times later by up to 14 ms. The one-second gap threshold remains provisional. Manual terminal review and other platforms are unverified.
 - Binary size — 2,266,624 → 2,304,512 bytes on Windows, an increase of 37,888 bytes.

## Checklist

- [x] Infer optional model intervals from the sampled history and correlated observations with provenance, uncertainty and separate heatmap eligibility.
  - Where — `src/session/semantic.rs`, `semantic/response.rs` and `MAP.md`.
  - Evidence — The opt-in `private_reference_response_intervals` test passed. The local ledger comparison matched all 45 rounds, including 44 measured and 43 eligible.
- [x] Verify snapshot correctness, edge cases, independent durations and playback.
  - Where — `src/session/semantic/response/tests.rs` and `src/session/playback/tests.rs`.
  - Evidence — `cargo test --lib --offline --locked session:: --quiet` passed 47 with two opt-in checks skipped. Tests cover attribution conflicts, late evidence, compaction, cutoff changes, missing and reversed clocks, recorded zero, all eight playback speeds and the 42-round incremental fixture.
- [x] Show timing in imported Execution Detail and preserve full evidence in Metadata.
  - Where — `execution::execution_timing`, `response_metadata` and `ui::draw_detail_tab` in `src/execution.rs` and `src/ui.rs`.
  - Evidence — 15 imported and 14 Execution tests passed. The 84- and 36-column render test checks estimates, a gap warning, an accounting-only round, item bounds and full offset precision. The narrow assertion initially counted the scrollbar as timestamp text. It now ignores scrollbar cells.
- [x] Check all 45 private rounds and fixtures, compare identities and Context, document renders and update the milestone.
  - Where — [Coverage and rendered Detail](../docs/MODEL-RESPONSE-TIMING.md), [semantic contract](../docs/SEMANTIC-ACTIVITY.md) and [milestone](../PLAN.md).
  - Evidence — Matched all 45 ledger rows for accounting. Verified 86 inferred intervals and 85 eligible fallbacks across 98 rounds. Seven imports matched incremental semantic output. Comparison with `86ec337` matched Execution, all Context projections, IDs, activity durations and native timing fields.
- [x] Run focused tests, formatting, strict Clippy and one clean local suite.
  - Evidence — A full Git archive of `11024cf` passed formatting, strict all-target Clippy and 180 clean Windows tests. All three opt-in private checks also passed. The offline release build used `cargo build --offline --locked --release --bin gevh` for both measurements. No paid requests.

## Plan

1. Infer model observation intervals and qualify accounting gaps from correlated rounds
2. Show response intervals and native observations in imported Execution Detail
3. Document model timing coverage, rendered Detail and milestone verification

## Original request

# Model response intervals and observation timestamps

The response interval investigation is accepted.

Implement the proposed timing extension using the existing semantic model and correlated round evidence.

## 1. Response interval

Add an optional model-only response interval using the latest eligible sampled input observation and its correlated response accounting observation.

Follow the investigation's attribution, history cutoff, active window and chronology requirements.

Preserve:

- Input and accounting source references.
- Sampling cutoff.
- Evidence qualification.
- Unavailable or ambiguous states.
- Optional interval to the first associated output observation.
- The endpoint kind used for each calculation.

Prefer existing projected output references initially. Do not introduce extensive reasoning-item reconstruction solely to improve first-output timing.

Never populate exact model-request duration using these estimates.

Keep recorded activity duration, inferred response intervals and native observation timestamps independent.

## 2. Timing quality

Implement the proposed accounting-delay warning and conservative heatmap eligibility check.

Treat the one-second accounting-gap threshold as a provisional heuristic, not a proven validity boundary.

Preserve valid measured observation intervals even when they are excluded from heatmap use.

Keep heatmap eligibility and timing availability separate.

Do not implement heatmap rendering yet.

## 3. Detail presentation

Extend imported Execution Detail to show:

- Existing qualified activity duration.
- Model response interval, when available.
- Interval to first observed output, when available.
- Native observation timestamps.
- Relevant timing uncertainty.

Use readable timestamps with milliseconds where supported. Preserve full dates, clock information and source precision in Metadata.

Distinguish observation timestamps from explicit activity start and completion timestamps.

Avoid unnecessary duplication and preserve the current Detail layout.

## 4. Incremental correctness

Calculate timing from the current session snapshot only.

Reevaluate inferred intervals when delayed accounting, input membership or correlation evidence changes.

Preserve recorded zero.

Do not expose future timing during playback.

Do not use playback intervals, playback speed or simulated streaming duration.

## 5. Verification

Verify the private 45-round ledger against the production implementation.

Pay particular attention to rounds 7, 27, 38 and 39.

Cover missing timestamps, usage-first rounds, parallel tool results, intervening user input, compaction, delayed accounting and ambiguous ownership.

Explain any differences from the investigation's coverage counts.

Verify static and incremental equivalence, unchanged activity identities, Context projections and exact duration behavior.

Provide rendered Detail examples.

## Constraints

No duration palette or configuration changes yet.

No timeline or seeking changes.

No new ingestion architecture.

No fabricated durations.

Preserve unrelated workspace edits.

No paid model requests.

Run focused regression tests, formatting, strict Clippy and one final clean local test suite.

Commit separately, update the milestone documentation and stop for evaluation.
