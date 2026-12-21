# Q4-P6a-C1 — Hybrid recorded-session reconciliation

- Agent: pi (DeepSeek-V4.1-Flash-1214 / moyu)
- Started: 2026-12-21 20:26:39 +0800
- Completed: 2026-12-21 20:36:08 +0800

## Current report

Outcome: done.

- What changed:
  - `src/session/codex.rs`: added `CommandReconciliation::{ProcessRecorded, Full}` and factored `State::reconcile_commands_mode`. Existing `reconcile_commands` remains the full path for Incremental dirty boundaries and finalization; `reconcile_recorded_process` handles CompleteRecording dirty boundaries. Process-only passes share cache preparation/invalidation, Recorded-parent gate, start/window historical checks, process/session index population, wait-tool exclusion, compatibility predicates and unique-match-to-Recorded logic. Only process index is populated and terminal/other indexes plus output/script/template/long-literal/scriptless inferred stages are skipped unless the mode is Full; process-only updates only add newly matched Recorded parents. `finish` still runs full reconciliation for both policies; `Ingestor::snapshot` prohibition is unchanged.
  - `src/session/codex_tests.rs`: added permanent E1 Case A, compaction-window, E1 Case B, inferred-then-Recorded-then-ambiguous, late unique process, explicit Recorded precedence, reused call ID and multiple-commands-same-tool regressions, comparing finalized hybrid/incremental `full_fingerprint` results. Existing reconciliation, deferred-ingestion, playback and recorded-to-live tests retained.
- How: shared one reconciliation loop controlled by mode so process matching and gating are not duplicated; full-only index construction and inferred stages are gated by `full`; CompleteRecording read dispatch selects process-only while finish selects full.
- Verification:
  - Focused debug tests: `session::codex_tests` 24 passed, 4 ignored; `session::playback::tests` 12 passed, 1 ignored; `recorded_to_live_follow_publishes_incremental_command_links_on_growth` 1 passed.
  - Frozen 535 `reference-large-5afd.jsonl`: finalized hybrid and incremental `full_fingerprint` identical across all seven sections; incremental fingerprint also matches the accepted-baseline file in `C:/Users/ncode/.gev/tmp/q4p6/baseline/reference-large-5afd.txt`.
  - Release single-run performance (same frozen 535 file, release test binary): incremental push 3920.945 ms, finish 13.576 ms, total 3934.798 ms, counts (process-only=0, full=1443); hybrid push 322.066 ms, finish 7.431 ms, total 329.622 ms, counts (process-only=1442, full=1). Hybrid satisfies <=450 ms and the one full pass at finish confirms inferred matching executes only at finalization for CompleteRecording.
- Left over: single release sample with normal variance; Windows measurement; only frozen 535 checked (not the full private matrix or full suite); temporary release probe/counters removed before final compile; pre-existing unrelated audit report remains untracked and uncommitted; no push or merge.

## Requirements checklist

- [x] Implement process-only Recorded matching at complete-recording dirty boundaries; preserve incremental full reconciliation and final full reconciliation.
- [x] Share process-matching predicates/logic; build only process indexes during intermediate complete passes; prohibit intermediate CompleteRecording snapshots.
- [x] Add permanent E1/adversarial regression tests and retain existing reconciliation/playback/recorded-to-live tests.
- [x] Verify focused tests, frozen 535 fingerprint equivalence, and unchanged incremental ingestion.
- [x] Measure release incremental/hybrid on frozen 535, report process-only/full counts and inferred-finalization-only confirmation.

## Time spent

- Implementation (shared reconciliation mode, tests, cleanup): ~3 min.
- Compilation (debug ~50 s, release 4 min 08 s, `--jobs 1` reuse main target): ~5 min 10 s.
- Verification and performance measurement (focused tests, release probe/fingerprint): ~1 min.
- Total elapsed: ~9 min 30 s (20:26:39 to 20:36:08 +0800).

## Original prompt

# Q4-P6a-C1 — Hybrid recorded-session reconciliation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Accepted semantic baseline: `48a8ef164596d9a12d4da1931fa2cf66d2cb390d`
Rejected implementation: `d467d78ac61e61cdbb726697ca38d9785925e701`

Follow AGENTS.md.

Reference: Q4-P6a-A1 reconciliation dependency audit.
C:\Users\ncode\scripts\gevh\tasks\archive\audit-reconciliation-dependency-1221-2006.md

## Objective

Replace complete reconciliation deferral with the audited hybrid approach, preserving accepted incremental semantics while deferring expensive reversible matching.

## 1. Implementation

At existing dirty reconciliation boundaries:

- Incremental policy: retain existing full reconciliation.
- CompleteRecording policy: execute only process-derived Recorded matching.

At finalization, both policies execute the existing full reconciliation.

The process-only pass must preserve:

- Existing dirty-boundary triggers.
- Prepared evidence and cache invalidation rules.
- Recorded-parent gate.
- Command start/window historical checks.
- Process/session index population.
- Wait-tool exclusion.
- Turn, compaction and timestamp compatibility.
- Unique-match requirement.
- Recorded evidence grade and permanent association behavior.

Factor shared process-matching predicates and logic rather than maintaining two independently implemented matching algorithms.

Build only the indexes necessary for process matching during intermediate complete-recording passes.

Do not execute output, script, template, long-literal or scriptless inferred matching during those passes.

Preserve the CompleteRecording intermediate snapshot prohibition.

## 2. Permanent regression tests

Convert the audit's adversarial probes into permanent tests, prioritizing:

- E1 Case A: window adoption after a process-derived Recorded association.
- Compaction-window variant.
- E1 Case B: late compatible tool introduces process-ID ambiguity.
- Inferred association subsequently upgraded to Recorded, followed by ambiguity.
- Late process evidence becoming unique.
- Explicit Recorded parent precedence.
- Reused call IDs.
- Multiple commands matching the same tool.

Compare finalized hybrid results against incremental results using the retained fingerprint harness.

Retain all existing reconciliation, playback and recorded-to-live tests.

## 3. Verification

Run focused reconciliation, deferred-ingestion, playback and recorded-to-live tests.

Compare full finalized fingerprints on the frozen 535-round recording.

Confirm that incremental ingestion remains unchanged.

Do not repeat the entire private fingerprint matrix or full regression suite unless a concrete discrepancy requires it.

## 4. Performance

Measure one release-mode incremental/hybrid comparison on the frozen 535-round reference.

Audit prototype reference:

- Incremental: 4,970.69 ms.
- Hybrid: 309.17 ms.
- Final fingerprints identical.

Target hybrid ingestion: ≤450 ms, subject to normal measurement variance.

Report process-only and full reconciliation invocation counts.
Confirm expensive inferred matching executes only during finalization for CompleteRecording.

## Constraints

- Preserve existing evidence classification and historical association semantics.
- No parser or matching-precedence changes.
- No ownership optimization.
- No live reconciliation redesign.
- No new dependencies.
- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- Minimize compilation cycles.
- No additional worktrees or target directories.
- No PLAN.md or MAP.md access.
- No push or merge.
- Keep private recordings and fingerprints outside the repository.

Reuse the audit's established implementation approach and probes.
Do not repeat the investigation.

Commit locally and report:

1. Exact SHA.
2. Shared matching implementation and policy boundaries.
3. E1 regression results.
4. Final fingerprint equivalence.
5. Performance comparison.
6. Focused test results.
7. Verification limitations.
8. Time spent on implementation, compilation and verification.
