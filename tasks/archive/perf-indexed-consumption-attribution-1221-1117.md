# perf-indexed-consumption-attribution (Q4-P1)

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21T11:17:03+08:00
Completed: 2026-12-21T11:47:30+08:00

## Report

- Outcome: done.
- What changed: `src/session/projection.rs` replaces the growing `seen: Vec<Occurrence>` linear scan and occurrence clones with borrowed `HashSet` membership keys: `MembershipKey::{Reference, Content}` (`reference/line/role` or `content_id/line/role`) plus the gev-only `RetainedOccurrenceKey { role, content_id }` for non-output/non-result retained history. Membership is updated only after each complete round with all inputs then outputs, preserving intra-round non-suppression and first-seen suppression across rounds. Result matching uses `HashMap<MembershipKey, Vec<usize>>` preserving ascending result-index candidate order; usage-only producer result lists are stably pre-sorted by line; usage-only ambiguity groups use a key map while preserving candidate/group order and keyless singletons. Added `src/session/projection/tests.rs` with a retained exhaustive copy of the original consumption algorithm, semantic fingerprint helper, fixture/adversarial equivalence tests, and ignored fingerprint probe.
- How: keyed membership indexes and result indexes; no full `Occurrence` clones in temporary seen storage; test-only exhaustive reference retains original `same_membership`/`same_retained_occurrence` predicates and algorithm.
- Verification: baseline semantic fingerprints captured before production edits under `C:/Users/ncode/.gev/tmp/q4-p1-fingerprints/baseline` for six fixtures, 45-round and 171-round references, prefixes 25/50/75/100, and unfinished 50/75 prefixes. All 14 post-change fingerprints are byte-identical (`baseline.sha256`). Fingerprint includes occurrence identities, execution order, turns, rounds, executions, associations, consumed inputs with attribution/origin, result consumptions with order/attribution, commands, usage and progress. Retained exhaustive tests pass (5). Focused release runs pass: projection 5, hierarchy 54, round detail 3, flow 18, transcript 12, search 11, playback 18, semantic 20 (ignored private-reference/timing tests excluded). Full library suite ran twice in release: each run had 739 passed, 18 ignored, 1 failed unrelated PTY/shell timing test; first failure `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` passed on isolated rerun, second failure `pty::recording::tests::shutdown_timeout_preserves_queued_event_and_never_commits_complete` passed on isolated rerun.
- Performance (release, same frozen recordings): 171-round consumption attribution 1,535.755 ms -> 6.433 ms standalone (6.281–6.490 ms across runs), 99.58% reduction; total semantic projection 1,590.683/1,647.687 ms -> 67.426–82.575 ms (<100 ms); 45-round consumption 9.545 ms -> 0.522 ms, projection 15.207 ms -> 6.499 ms. Prefix 25/50/75/100 consumption 6.9/81.7/454.0/1,535.8 ms -> 0.361/1.548/4.176/6.281 ms; projection 9.5/92.0/484.6/1,590.7 ms -> 2.909/11.848/99.495/76.562 ms (raw observed samples). Ingestion stayed separate from projection (171 push ~18.2–23.0 s, unchanged bottleneck outside scope). Live 171 sync at 100% 1,649.90 ms -> ~150–152 ms; 45 sync 19.06 ms -> ~12.3–12.5 ms. Temporary full-occurrence seen clones 47,556 -> 0.
- Memory: standalone 171 start WS 5.6 MiB/private 1.0 MiB; after ingest 39.8/36.4; after projection 40.7/36.4 peak WS 40.7 (baseline peak WS 47.3 with ~6.5 MiB inline seen clones + strings). Live 100% peak WS 87.9 MiB/private 84.6 MiB in this test harness (baseline live peak WS 86.5/private 68.7; harness/run variance, remaining growth is existing snapshot/ingestion). No temporary full-occurrence seen vector or new retained membership storage.
- Left over: no failures in changed consumption/projection/hierarchy/UI focused tests; two unrelated PTY/shell full-suite flakes passed isolated reruns. Private reference ignored tests were not configured for `GEVH_REFERENCE`; equivalence was verified via pre-change/post-change private fingerprints instead. Temporary timing instrumentation removed; no new dependencies, parser/ownership changes, push or merge; `PLAN.md` and `MAP.md` untouched.

## Original prompt

# Q4-P1 — Indexed consumption attribution

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `b1933cdc1da90475fb899c7ed6ee73a54ab87644`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Reference: `perf-session-ingestion-projection-1221-1107.md`, particularly §§3–6 and recommendation B1.
"C:\Users\ncode\scripts\gevh\tasks\archive\perf-session-ingestion-projection-1221-1107.md"

## Objective

Eliminate quadratic historical occurrence scanning and unnecessary occurrence cloning during semantic projection, without changing semantic attribution.

This is a behavior-preserving performance optimization, not an interpretation correction.

## Measured baseline

171-round reference:

- Semantic projection: 1,590.683 ms.
- Consumption attribution: 1,535.755 ms.
- Seen scanning: 1,511.221 ms.
- Round input occurrences: 47,206.
- Prior-occurrence comparison upper bound: 1,116,373,348.
- Temporary seen occurrence clones: 47,556.
- Live app synchronization near session end: 1,649.90 ms.

45-round reference:

- Semantic projection: 15.207 ms.
- Consumption attribution: 9.545 ms.

## 1. Preserve baseline semantics

Before modifying production code, inspect:

- `build_consumption`
- `same_retained_occurrence`
- `same_membership`
- Related result-consumption and attribution logic.

Capture baseline semantic fingerprints for the available fixtures and frozen private references.

The comparison must include actual identities, associations, attribution values and ordering, not merely aggregate counts.

Retain a test-only exhaustive reference implementation or equivalent baseline comparison mechanism where practical.

## 2. Indexed occurrence membership

Replace the growing `seen: Vec<Occurrence>` linear membership scan with suitable membership indexes.

Preserve exactly:

- Reference-based membership rules.
- Line, role and content-ID membership rules.
- Existing gev retained-history equivalence.
- Missing-reference and missing-content-ID behavior.
- First-seen suppression.
- Input/output distinctions.
- Historical-window and compaction behavior.
- Existing insertion and processing order.

Do not assume that content ID alone identifies an occurrence.

Avoid cloning complete Occurrence values and their strings into temporary membership storage.

Prefer borrowed keys or compact indexes where appropriate.

## 3. Indexed result matching

Replace repeated result-candidate scans with indexed lookup where this can preserve existing matching semantics.

Preserve:

- All eligible candidates.
- Candidate ordering where significant.
- Multiple-match ambiguity.
- Recorded and inferred attribution.
- Intervening usage-only inference behavior.
- Unresolved result behavior.

Do not collapse multiple candidates into a single arbitrary match.

## 4. Semantic equivalence verification

Compare baseline and optimized results for:

- Existing Codex and gev fixtures.
- The 45-round frozen reference.
- The 171-round frozen reference.
- Representative unfinished prefixes.
- Finalized sessions.
- Late-arriving results.
- Repeated identical content with distinct occurrence identities.
- Missing reference/content IDs.
- Retained-history inputs.
- Compaction/window fixtures.
- Ambiguous and unresolved results.

Verify equality of:

- Consumed inputs.
- Result consumptions.
- Consumed results.
- ConsumptionAttribution values.
- Resource identities and ordering.
- Turn/Round/Execution associations.

Use small adversarial fixtures to exercise membership rules not covered by the private references.

If the existing equivalence predicates cannot be represented by a single membership key, use multiple indexes or a narrowly bounded fallback. Do not change semantics to simplify indexing.

## 5. Performance verification

Use the same frozen recordings and measurement boundaries as the investigation.

Measure:

- Consumption attribution.
- Total semantic projection.
- Temporary occurrence cloning.
- Process peak working set/private commit where practical.
- Live app synchronization.

Repeat the same-recording prefix measurements at 25%, 50%, 75% and 100%.

Separate ingestion time from projection time.

Reuse minimal temporary instrumentation; no new benchmark framework.

Initial performance objective:

- At least 90% reduction in consumption attribution time on the 171-round reference.
- Total semantic projection approaching or below 100 ms.
- No temporary full-Occurrence seen vector.
- No material regression on smaller recordings.

These are performance objectives, not permission to compromise semantic equivalence.

## 6. Regression verification

Run focused consumption, hierarchy, semantic projection, Round, Flow, transcript, search and playback tests.

Run the full library suite if resource conditions permit.

Record failures and isolated reruns accurately.

## Resource constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- Check disk and system commit headroom.
- Stop on allocation failures or abnormal resource pressure.
- Avoid repeated expensive compilation solely for measurement.

## Non-goals

- No command reconciliation optimization yet.
- No parser or semantic ownership changes.
- No shared snapshot storage migration.
- No incremental projection architecture.
- No wall ownership consolidation.
- No transcript or search refinements.
- No harness architecture migration.
- No new dependencies.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Remove temporary measurement instrumentation.

Keep private recordings, fingerprints and generated artifacts outside the repository.

Commit locally and report:

1. Exact commit SHA.
2. Membership/index design.
3. Preserved semantic invariants.
4. Baseline equivalence results.
5. Before/after performance measurements.
6. Memory observations.
7. Tests and limitations.

## Requirements checklist

- [x] Baseline semantic fingerprints captured before production edits
- [x] Indexed occurrence membership preserving all invariants
- [x] Indexed result matching preserving all invariants
- [x] Semantic equivalence verification (fixtures, frozen refs, adversarial)
- [x] Performance verification (171/45, prefixes, memory, sync)
- [x] Focused + full regression tests (two unrelated full-suite PTY/shell flakes passed isolated reruns)
- [x] Remove temporary instrumentation, report (closing local commit)
