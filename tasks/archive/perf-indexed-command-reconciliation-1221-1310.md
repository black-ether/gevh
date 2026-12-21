# perf-indexed-command-reconciliation (Q4-P2b)

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21 13:10:04 +0800
Completed: 2026-12-21 13:59:10 +0800


## Report

- Outcome: done. Local closing commit (exact SHA reported in the final reply).
- What changed: `src/session/codex.rs` now prepares reusable per-tool/per-command evidence with append-only-length invalidation and builds exact per-pass indexes for process/session identities, output strings, argument/input exact strings, decoded script literals, templates, long-literal substrings, turns, terminal timestamps and command evidence. The original exhaustive reconciliation algorithm and its predicate helpers are retained as `#[cfg(test)]` `reconcile_commands_exhaustive`; the test eager toggle drives that independent reference. Added two permanent prefix/partial/finalization equivalence fixtures covering script variants/escapes/templates/long literals/unsupported expressions/nested outputs, repeated scripts/outputs, conflicting/missing/reused identities, multiple candidates, late results, timing ties and process-record replacement; all seven accepted eager/gated tests, including both window-adoption regressions, remain.
- How: cross-pass cache stores only derived owned evidence (decoded strings + hashes, output-detail running-cell/time summaries, session IDs, command start/window/process/output/script/variants) keyed by `(activity.records.len(), activity.details.len())`; records/details are append-only in the Codex reducer and `Session::content` entries are immutable. Links, current window, compaction, current turn and global terminal timestamps are never cached as final states: links are read live, window/compaction/turn live each pass, and terminal timestamps are recomputed per pass from cached tool output summaries. Per-pass indexes are rebuilt from cached evidence; hash lookup only narrows, with exact string equality/substring checks and the original template predicate before accepting a match. Cache lives only in the ingestor `State` and is dropped with it at finish; no cache is stored in snapshots. Temporary performance hooks/probe were removed.
- Verification: pre-edit fingerprints at baseline `a665b2c` and final fingerprints are byte-identical for all 17 artifacts (6 fixtures, 45/171 finalized, 25/50/75/100 prefixes, unfinished 45/171 and 25/50/75) using complete semantic fingerprints (full session serialization incl. links/diagnostics plus projection executions/turns/rounds/associations/links/commands/consumptions/operations/unresolved/usage). Eager/exhaustive vs optimized reference checkpoint comparison passed 11 checkpoints on frozen 45/171. Codex tests: 9 passed, 2 env-gated ignored; focused `session::`: 173 passed, 8 ignored (temp probe present then); `app::live_tests`: 5 passed; `app::playback_tests`: 18 passed, 2 ignored. Full library attempt ran 770 tests but hit 300s timeout: 747 passed, 1 failed (`app::retention_tests::duplicate_registration_does_not_create_duplicate_readers_or_records`, passed isolated rerun), 1 hung (`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`, passed isolated rerun in 3.3s), 21 ignored (including temp timing probe, now removed). No flakes in changed-area tests.
- Performance (release, same frozen recordings; corrected baseline with temporary hooks vs final production timing with hooks/probe removed): 171-round push 6,846.936 -> 458.580–483.681 ms; finish 24.559 -> 2.349–2.952 ms; import opening 6,818.446 -> 483.061–497.968 ms. 45-round push 269.908 -> 28.301–34.082 ms; finish 4.165 -> 0.441–0.444 ms; import 226.412 -> 28.670–30.051 ms. Prefix push 25/50/75/100%: 297.175/1,545.519/3,906.038/6,823.450 -> 39.373–40.298/126.311–128.055/256.987–270.401/454.728–465.154 ms; finishes 0.60/1.03–1.26/1.50–1.53/2.19–2.23 ms. Incremental 4-record appends at lines 321/642/962/1276: 11.134/15.760/41.649/0.307 -> 0.953–1.245/0.851–1.175/2.338–2.434/0.339–0.473 ms. Hook-instrumented optimized 171 counters: reconcile 518 ms over 511 calls, 44,273 command iterations, 4,975,446 theoretical tool-scan upper bound, 340 tool candidate cache preparations + 43,148 reuses, 372 JSON decodes, 169 script-variant preparations, 284 quoted-literal scans; actual candidate checks were 50,672 compatibility + 31,345 output + 18,291 script + 13,636 active = 113,944 (baseline 4,975,446 compatibility + 1,538,636 process + 1,251,501 output + 512,351 script + 13,636 active, 2,910,979 JSON decodes, 512,351 script variants/quoted scans). 45-round counters: 125 calls, 2,484 iterations, 78 preparations, 136 JSON decodes, 1,459 output + 802 script + 2,266 compatibility checks.
- Left over: residual 171 push (~0.46–0.48 s) is dominated by the still-full 511-pass per-pass index rebuild and 44,273 command iterations/relinks; affected-command reconciliation or reusing per-pass indexes could reduce it further but is not needed for the <=1 s objective and was not undertaken. Memory (final, Windows process counters): 171 pre-ingest ~11.2 MiB WS / 6.8–7.2 MiB private; during push with ingestor cache ~41.2–41.3 / 38.4–38.5; after finish ~39.6–39.8 / 36.9 (baseline after finish ~39.9 / 36.6), so cache is transient ~1.6–2.4 MiB and snapshot retained memory is unchanged. Temporary instrumentation/probe removed; private fingerprints/recordings/logs remain under `C:/Users/ncode/.gev/tmp/`; no new dependencies, parser/matching-rule changes, PLAN/MAP access, push or merge.

## Original prompt

# Q4-P2b — Indexed command reconciliation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `a665b2cc2fc4bba9b632658a6a7844876edf7df3`

Prerequisite: Q4-P2a-E2 independent Accept — satisfied.

Follow AGENTS.md.

Reference: `tasks/archive/perf-session-ingestion-projection-1221-1107.md`, recommendation B2.

## Objective

Eliminate repeated candidate preparation, historical tool scanning and redundant script/output parsing inside Codex command reconciliation.

Preserve existing interpretation and evidence semantics exactly.

## Measured baseline

171-round reference after Q4-P2a:

- Ingestion: 6,746 ms.
- Reconciliation: 6,672 ms.
- Reconciliation invocations: 511.
- Command iterations: 44,273.
- Potential tool scans: 4,975,446.
- Script-match attempts: 512,351.
- Import opening time: 6,762 ms.

45-round reference:

- Ingestion: 238 ms.
- Reconciliation: 218 ms.

These measurements precede the accepted window-invalidation correction. Capture the corrected baseline before implementation.

## 1. Identify repeated work

Inspect `State::reconcile_commands`, `ToolCandidate`, `terminal_times`, `tool_call_matches_script`, `result_contains_output` and associated helpers.

Distinguish:

- Evidence that can be prepared once per tool or command.
- Evidence that changes between reconciliation passes.
- Predicates that require command/tool pair comparisons.
- Scope-dependent eligibility.
- Repeated decoding, allocation and historical scanning.

Identify the most expensive repeated operations before selecting the index design.

## 2. Implement prepared evidence and candidate indexing

Prepare reusable candidate evidence and introduce indexes where exact matching semantics permit.

Consider:

- Explicit process/session identities.
- Tool and command identities.
- Parsed tool arguments.
- Decoded script variants.
- Output matching evidence.
- Terminal timestamps.
- Turn and historical-window eligibility.

Avoid repeatedly decoding identical historical evidence.

Prefer per-pass preparation initially. Introduce cross-pass caching only when its lifetime and invalidation rules are demonstrably correct.

Where exact indexing is impossible, narrow the candidate set safely and retain the original predicate.

Do not replace exact matching with approximate matching or introduce arbitrary candidate selection.

## 3. Preserve semantics

Preserve all existing:

- Matching precedence and candidate ordering.
- Identity, output and script matching.
- Timing and terminal constraints.
- Turn fallback and historical-window eligibility.
- Compaction behavior.
- Wait/poll exclusions.
- Recorded parent links.
- Inferred-link replacement.
- Ambiguity and unresolved-command handling.
- Late evidence reconciliation.

Preserve Q4-P2a dirty gating, including the accepted window-adoption correction.

Do not assume previously reconciled historical commands are immutable.

## 4. Independent equivalence verification

Retain the original exhaustive reconciliation algorithm as a test-only reference.

The exhaustive reference must not depend on optimized candidate preparation or indexing assumptions.

Compare exhaustive and optimized paths at every complete-record prefix of representative fixtures.

Cover:

- Repeated identical scripts and outputs.
- Conflicting, missing and reused identities.
- Multiple eligible candidates.
- Late results and changed inferred associations.
- Timing ties.
- Turn transitions.
- Compaction and window changes.
- Wait/poll operations.
- Unsupported Code Mode expressions.
- Partial JSONL delivery.
- Finalization.

Preserve all seven accepted eager/gated equivalence tests, including both window-adoption regressions.

Capture pre-edit fingerprints and compare complete semantic output for the frozen 45-round and 171-round references, representative prefixes and unfinished snapshots.

Include actual parent links, evidence, associations, operations, lifecycle relationships, ambiguity and diagnostics. Aggregate counts are insufficient.

## 5. Performance verification

Measure corrected baseline and optimized implementation using identical frozen recordings and release-mode boundaries.

Report:

- Total ingestion time.
- Reconciliation time and invocation count.
- Candidate preparation count.
- JSON/script decoding count.
- Command iterations.
- Actual candidate comparisons.
- Script-match attempts.
- Finalization time.
- Incremental append processing.
- Import opening time.
- Memory impact where practical.

Repeat 25/50/75/100% prefix scaling measurements.

Distinguish actual comparisons from theoretical scan upper bounds.

**Performance objective:** bring 171-round ingestion toward or below one second without semantic regressions.

If substantial historical processing remains, identify its measured cost and explain whether affected-command reconciliation or cross-pass evidence caching would address it.

Do not expand this task into either redesign without evidence that it is necessary.

## 6. Regression verification

Run focused ingestion, command correlation, operations, lifecycle, hierarchy, compaction, projection, live-session and playback tests.

Run the full library suite if resource conditions permit.

Report failures and isolated reruns accurately.

## Resource constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- Check available disk space and system commit headroom.
- Stop immediately on allocation failures or abnormal resource pressure.
- Minimize repeated baseline compilation.
- Target 5–15 minutes of implementation work; report if verification requires substantially longer.

## Non-goals

- No parser expansion or interpretation corrections.
- No matching-rule changes.
- No wall ownership consolidation.
- No background loading or progress UI.
- No shared snapshot storage migration.
- No incremental semantic projection redesign.
- No transcript/search changes.
- No harness architecture migration.
- No new dependencies.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Remove temporary performance instrumentation. Keep private recordings, fingerprints and measurement artifacts outside the repository.

Commit locally and report:

1. Exact SHA.
2. Candidate preparation and index design.
3. Cache lifetime and invalidation rules.
4. Semantic equivalence results.
5. Before/after performance and prefix scaling.
6. Remaining bottlenecks.
7. Memory observations.
8. Tests and limitations.

## Requirements checklist

- [x] Capture corrected baseline and pre-edit fingerprints
- [x] Identify repeated work and expensive operations
- [x] Implement prepared evidence and candidate indexing preserving exact semantics
- [x] Retain exhaustive test-only reference and compare all prefixes
- [x] Verify fingerprints for references, prefixes, unfinished snapshots
- [x] Measure before/after performance, prefix scaling, memory
- [x] Run focused and full regression tests
- [x] Remove temporary instrumentation and report
