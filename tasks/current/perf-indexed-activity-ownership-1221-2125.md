# Q4-P6b — Indexed activity ownership

- Agent: pi (DeepSeek-V4.1-Flash-1214 / moyu)
- Started: 2026-12-21 21:25:42 +0800
- Completed: 2026-12-21 21:48:30 +0800

## Current report

Outcome: done.

- What changed:
  - `src/session/group.rs`: replaced the repeated historical candidate scan in `activity_ownership` with two exact occurrence-key indexes (candidate details by `(line, role, reference)` and folded Instruction `message` lines) plus dense activity-identity membership state. Candidate buckets preserve execution-order candidate indices and are merged in order; the original `owns_input`, turn-conflict, owner/ambiguous precedence, first-match and multi-match ambiguity checks remain final predicates. Canonical output remains the same `BTreeMap`/`BTreeSet` `ActivityOwnership`, stored once on `SemanticProjection`; wall projection still borrows it.
  - Retained the accepted exhaustive algorithm as `#[cfg(test)] reference_activity_ownership` without indexes or dense predicates; fixtures, prefixes, manual edge cases and snapshot revisions compare optimized ownership directly against it.
  - Added permanent focused regression tests for repeated content/occurrence identity, duplicate/missing references, multiple candidates/prior decisions, explicit/inferred relationships, turn scope, compaction/retained context, late evidence, partial ingestion/finalization and revision invalidation.
  - `src/session/codex_tests.rs`: added canonical `ownership` to the existing semantic fingerprint output so before/after frozen fingerprint probes include it directly (hierarchy, associations, wall, Context and documents were already covered).
- How: indexes only narrow the candidate set and remain complete for both branches of `owns_input` (exact detail key or folded base-instruction message line); missing references skip both branches, duplicates are deduped per candidate bucket, and mutable ownership/ambiguity state is checked in the original traversal order. Temporary counters/probes were used for measurement and removed before commit.
- Verification: focused `session::group::tests` (27), `session::hierarchy::tests` (54 passed, 1 ignored), `session::projection::tests` (5 passed, 1 ignored) and `context::tests` (24) passed; `cargo check --jobs 1 --lib` passed after cleanup. All 17 before/after fingerprint files (6 fixtures, frozen 45/171/535, 171 prefixes 25/50/75/100, 535 prefixes 10/25/50/75) were byte-identical. 535-round release ownership fell from 3,248.8 ms to 20.8–28.6 ms (99.1–99.4% reduction), candidate evaluations from 50,714,894 to 23,770 and `owns_input` calls from 7,439,428 to 166; full semantic projection fell from 4,511 ms to 88.9–98.3 ms and near-end 535 live reprojection from 3,659 ms to 473.7 ms. Retained ownership memory is unchanged; temporary indexes at 535 are ~0.16 MiB structural worst case and dropped before return.
- Left over: release measurements are single/two-run Windows samples with visible CPU variance (one baseline scale run was ~2x slower; tables use the cleaner second baseline plus after range). Counters were compiled only in the temporary test build and removed. Full regression suite was intentionally not rerun per instructions; no push or merge. Final release build preceded removal of `#[cfg(test)]` instrumentation and temporary test probes; post-cleanup `cargo check --lib` and focused debug tests verified compilation.

## Requirements checklist

- [x] Inspect ownership eligibility, occurrence identity, turn/round scope, temporal/historical constraints, links, ordering/ties, ambiguity/unassociated handling, compaction/retained context, and prior-decision dependencies.
- [x] Retain accepted exhaustive ownership algorithm under `#[cfg(test)]` as independent reference without candidate indexes or dense predicates; compare optimized directly.
- [x] Optimize `activity_ownership`/`owns_input` with complete exact occurrence-key candidate indexes and dense membership state while preserving canonical ownership, ordering, precedence, ambiguity and evidence semantics; keep wall borrowing.
- [x] Add permanent focused equivalence tests for repeated content rounds, occurrence identities, multiple candidates, ambiguity, explicit/inferred links, turns/history, compaction/retained context, late evidence, partial/final snapshots, revision invalidation; compare fixture prefixes.
- [x] Capture before/after frozen 45/171/535 and representative prefix fingerprints with canonical ownership, hierarchy, associations, wall, Context and representative documents using existing fingerprint infrastructure.
- [x] Measure release before/after identical frozen inputs: ownership time, candidate evaluations, `owns_input` calls, index construction, semantic projection, complete recorded preparation, near-end live sync, scaling and memory.
- [x] Run focused ownership/hierarchy/projection regression tests; remove temporary instrumentation; commit locally only.

## Detailed report

### 1. Implementation SHA

- Accepted baseline: `edec12fe43b58307e69749a2a19fcb78f4ad4f32` (repository HEAD before task was docs commit `5dbedf1`; source identical).
- Implementation commit: this task's implementation commit (reported in the final reply and closing task-record update).
- Local only; no push or merge.

### 2. Ownership predicates and dependency findings

- Output pass: only `Kind::Assistant` can receive output ownership; unique `Link::Parent` targets resolving to a round activity claim `MemberRelation::Output`, with first matching link evidence, line from last detail (else first observation, else 0), and turn compatibility (`Some`/`Some` must agree; missing turn is wildcard). Multiple unique round parents or turn conflict marks ambiguous; non-round/missing links are ignored. Output pass runs before input pass, and input skips IDs already owned or ambiguous.
- Input candidates: only `Kind::Instruction`/`Kind::User` activities in execution order. For each model round in execution order and each `round.inputs` occurrence in vector order, `owns_input` requires `reference.is_some()` and either exact detail `(line, role, reference)` equality or a folded `Kind::Instruction` record with `event == "message"` at the same line. `content_id`, phase/status and evidence are not matching keys; identical content IDs do not imply occurrence identity.
- Traversal state: candidate eligibility is mutable and order-dependent. The first uniquely eligible candidate claims ownership immediately; a second eligible candidate marks every matching non-owned turn-compatible candidate ambiguous (including already-ambiguous matches) and skips ownership; already-owned/ambiguous candidates are excluded from future unique claims. This exact sequential dependency, earliest-candidate tie resolution and candidate-order ambiguity are preserved. Duplicate activity IDs share dense identity slots, preserving the accepted ID-keyed map/set semantics.
- Historical/compaction/links: ownership itself has no compaction/window predicate; compaction/history determine the activities and occurrences present in the snapshot, and retained replacement history is matched by the same line/role/reference identity. Command reconciliation links and explicit/inferred command parents do not affect ownership. Cross-turn sampling never transfers ownership; missing turn is wildcard.
- Indexable exactly: reference presence, candidate kind, detail `(line, role, reference)` triple, and folded Instruction `message` line. Final verification retained: dense owner/ambiguous membership, turn conflict and original `owns_input` predicate.

### 3. Index design and candidate completeness

- Build dense ID slots for all session/order activities, dense `owner_state: Vec<Option<DenseOwner>>` and `ambiguous_state: Vec<bool>`, and per-order slots.
- Build two candidate buckets over ordered candidates: `detail_index[(line, role, reference)] -> sorted unique candidate indices` for referenced details, and `folded_instruction_index[line] -> sorted unique candidate indices` for Instruction records with `event == "message"`. Buckets are built in candidate order and duplicate candidate pushes are suppressed, preserving candidate ordering.
- For each occurrence: skip if `reference` is absent (all `owns_input` candidates false); look up both exact keys; merge two sorted bucket lists without allocation, yielding each candidate index once in original candidate order. If no candidates, skip. Both `owns_input` branches map exactly into these keys, so every eligible candidate is present; final membership/turn/`owns_input` checks filter any extras. Ambiguity branch rescans the same merged complete candidate set with the accepted ambiguity predicate.
- Result is converted once to the unchanged canonical `ActivityOwnership` (`BTreeMap<String, ActivityOwner>`, `BTreeSet<String>`) on `SemanticProjection`; wall projection continues borrowing `projection.ownership` with no second production implementation.

### 4. Exhaustive-reference equivalence

- `#[cfg(test)] reference_activity_ownership` is the accepted linear candidate-scan algorithm using string-keyed `BTreeMap`/`BTreeSet`, no indexes/dense state.
- Direct `ActivityOwnership` equality (`PartialEq`) verified in permanent tests on all fixtures, codex prefixes/chunks, all manual edge cases, and snapshot revisions; wall reference comparison also uses the exhaustive ownership reference.
- Frozen fingerprint probe before optimization (using the same fingerprint function with canonical ownership line) vs after optimization: all 17 files identical, covering fixtures, 45/171/535, 171 prefixes 25/50/75/100 and 535 prefixes 10/25/50/75. Files are under `C:/Users/ncode/.gev/tmp/q4p6b/{baseline-fp,after-fp}` (outside repo).

### 5. Permanent regression tests

- `indexed_ownership_matches_reference_across_fixtures_and_prefixes`: finalized all 7 fixtures + codex prefix checkpoints + cache invalidation + canonical projection/wall.
- `ownership_repeated_content_and_missing_occurrence_identity`: same content ID across rounds, missing reference, duplicate identical details, repeated reference non-transfer.
- `ownership_multiple_candidates_order_and_prior_decisions`: earliest claim, prior owner/ambiguity dependency, mixed ambiguous/unique candidate, duplicate activity IDs, multiple eligible ambiguity, unassociated activity.
- `ownership_explicit_and_inferred_relationships`: output Recorded/Inferred evidence, duplicate parent evidence precedence, multi-parent and turn-conflict ambiguity, non-round parent ignored, folded instruction line, missing-reference folded non-match.
- `ownership_turn_scope_and_cross_round_claims`: explicit turn conflict, missing-turn wildcards, cross-round ownership retention.
- `ownership_compaction_and_retained_context`: compaction/replacement-history activities, original vs replacement claims, window/context-window fixtures.
- `ownership_late_evidence_and_snapshot_revision_invalidation`: late model claim, explicit invalidation/recompute, clone revision reset, late competing ambiguity.
- `ownership_partial_ingestion_chunks_and_finalized_snapshots`: 7-byte chunk delivery, cached projection prefixes and finished snapshots across Codex/gev fixtures.
- Existing wall fixture/unfinished snapshot reference tests now use exhaustive ownership reference and compare direct optimized/reference/canonical equality.

### 6. Fingerprint results

- Baseline captured before production optimization at `C:/Users/ncode/.gev/tmp/q4p6b/baseline-fp`; after at `after-fp`; `diff -r` exit 0 (17 files).
- Fingerprint sections: canonical ownership (added to existing base fingerprint), full base session/content/completions/hierarchy/associations/links/operations/usage, raw records, wall projection, Context projection rows/inputs/references, transcript, execution document, and representative round detail documents.

### 7. Release before/after performance and scaling

Same Windows release test binary profile, frozen inputs from `C:/Users/ncode/.gev/tmp/perf-investigation` and `q4p5`, `--jobs 1`, main target reused. Table uses cleaner baseline second run; after gives range of two runs (counts deterministic).

| Case / rounds | Ownership before -> after (ms) | Candidate evals before -> after | `owns_input` calls before -> after | Index construct after (ms) | Semantic projection before -> after (ms) | Complete recorded prep before -> after (ms) |
|---|---:|---:|---:|---:|---:|---:|
| 45 / 45 | 4.043 -> 0.367–0.378 | 104,910 -> 672 | 14,196 -> 30 | 0.065–0.084 | 10.472 -> 2.705–3.239 | 55.778 -> 35.392–41.897 |
| 171 / 171 | 82.153 -> 3.456–5.679 | 1,510,592 -> 3,250 | 204,729 -> 32 | 0.210–0.297 | 128.390 -> 14.800–18.977 | 226.359 -> 137.380–139.770 |
| 535-10 / 55 | 2.158 -> 0.747–0.962 | 76,352 -> 595 | 18,409 -> 16 | 0.106–0.125 | 4.372 -> 4.771–5.386 | 34.712 -> 36.384–44.553 |
| 535-25 / 144 | 56.146 -> 2.335–3.744 | 753,888 -> 2,505 | 112,208 -> 24 | 0.141–0.163 | 57.256 -> 10.338–16.904 | 195.244 -> 125.180–126.812 |
| 535-50 / 283 | 351.890 -> 8.466–8.931 | 6,807,909 -> 7,541 | 1,184,279 -> 57 | 0.239–0.242 | 363.201 -> 34.490–36.047 | 583.298 -> 258.406–305.784 |
| 535-75 / 403 | 1,822.858 -> 18.079–22.486 | 30,219,400 -> 18,087 | 3,633,651 -> 121 | 0.562–0.678 | 1,920.645 -> 72.514–85.626 | 2,210.101 -> 461.607–518.971 |
| 535 / 535 | 3,248.823 -> 20.846–28.642 | 50,714,894 -> 23,770 | 7,439,428 -> 166 | 0.488–1.153 | 4,511.451 -> 88.941–98.286 | 4,569.268 -> 828.576–940.394 |

- 535 ownership reduction: 99.1–99.4% (target ≤150 ms and ≥95% met). Candidate evaluations reduced 99.95%; `owns_input` calls reduced 99.998%.
- Complete recorded prep = production `Playback::load` plus full mode-independent `Projection::build`; load is unaffected and shows run variance (baseline 380–584 ms vs after 497–519 ms at 535).
- Near-end live synchronization (4-record append at frozen recording end, clone + `Projection::build` reprojection): 45 sync 8.694 -> 5.786 ms (total incl. push/clone 13.423 -> 10.866 ms); 171 94.532 -> 53.698 ms (total 120.240 -> 95.559 ms); 535 3,659.163 -> 473.719 ms (total 3,780.739 -> 653.511 ms). 535 ownership within live dropped from 3,248.8 to 20.8–28.6 ms.

### 8. Memory impact

- Additional retained memory: none (0 bytes). Canonical `ActivityOwnership` output structures and fields are unchanged; dense state and candidate indexes are local temporaries dropped before return; wall still borrows canonical ownership.
- 535 temporary structural estimate: 1,735 slots; slot hash map capacity 1,792 and order-slot/owner/ambiguous arrays plus 167 candidates, 166 detail keys (166 entries) and 160 folded keys (160 entries), approximately 0.16 MiB worst-case transient; smaller at prefixes.
- Process working set/peak (535 scale probe): baseline 138.6/148.5 MiB vs after 138.5–138.8/147.9 MiB, no measurable increase within run variance.

### 9. Verification limitations

- Windows release timings varied materially between runs (first baseline scale run ~2x slower; live after probe ran alongside a second cargo invocation waiting on locks). Tables report the cleaner baseline plus after range; counts are deterministic.
- Temporary probes/counters were removed from source; final release binary was built before removal of `#[cfg(test)]` instrumentation/temp test probes, then post-cleanup `cargo check --lib` and focused debug tests passed. Full regression suite was not repeated per instructions.
- No heap profiler; memory impact uses structural index sizes plus process RSS/peak sampling. Frozen recordings/fingerprints remain outside repository; no push/merge; PLAN.md/MAP.md not accessed/modified.

### 10. Time spent

- Inspection, dependency analysis, frozen hash verification and probe design: ~4 min.
- Implementation (optimized ownership, exhaustive reference, permanent tests): ~4 min.
- Compilation (two release test builds at 4m33 each plus debug incremental builds): ~10 min.
- Verification and measurement (baseline/after probes, 17-file fingerprints, index memory stats, focused tests, cleanup): ~4 min.
- Total elapsed: ~22 min (Started 2026-12-21 21:25:42 +0800; Completed see header).

## Original prompt

# Q4-P6b — Indexed activity ownership

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Accepted implementation baseline: `edec12fe43b58307e69749a2a19fcb78f4ad4f32`

Follow AGENTS.md.

Reference: `tasks/archive/audit-large-session-perf-1221-1757.md`, recommendation A1.

## Objective

Eliminate repeated historical candidate scans in `group::activity_ownership` and `owns_input`, preserving the exact accepted ownership semantics.

Improve both recorded-session preparation and live snapshot synchronization.

## 1. Dependency inspection

Before implementation, inspect the existing ownership algorithm and establish:

- Candidate eligibility predicates.
- Occurrence identity and matching rules.
- Turn and round scope.
- Temporal and historical constraints.
- Explicit links and inferred relationships.
- Candidate ordering and tie resolution.
- Ambiguous and unassociated activity handling.
- Compaction and retained-context behavior.
- Dependencies on previously established ownership decisions.

Identify which predicates can be indexed exactly and which require final candidate verification.

Do not assume that identical content IDs imply identical occurrence identity or ownership.

If ownership decisions depend on traversal order or mutable intermediate state, preserve those dependencies.

## 2. Preserve an exhaustive reference

Retain the accepted ownership algorithm under `#[cfg(test)]` as an independent exhaustive reference.

The reference must not use the new candidate indexes or optimized membership predicates.

Compare optimized ownership directly against this reference.

Do not replace semantic equivalence with aggregate count comparisons.

## 3. Optimize ownership

Use exact occurrence-key candidate indexes and dense activity-index membership state where appropriate.

Reduce:

- Historical candidate-filter evaluations.
- Repeated string-keyed membership lookups.
- Unnecessary `owns_input` calls.
- Repeated construction of equivalent candidate sets.

Candidate indexes must be complete: every candidate eligible under the accepted algorithm must remain eligible.

Preserve original candidate ordering, matching precedence, ambiguity handling and evidence semantics.

Where necessary, use indexes only to narrow candidates and retain the original final predicate.

Keep ownership canonical within SemanticProjection. Wall projection must continue borrowing the same ownership result.

Do not introduce a second ownership implementation into production.

## 4. Correctness verification

Add permanent focused equivalence tests covering relevant cases identified during dependency inspection, including:

- Repeated content across different rounds.
- Repeated and missing occurrence identities.
- Multiple eligible candidates.
- Ambiguous and unassociated activities.
- Explicit and inferred relationships.
- Cross-turn and historical context.
- Compaction and retained context.
- Late-arriving evidence.
- Partial ingestion and finalized snapshots.
- Snapshot revision invalidation.

Compare exhaustive and optimized ownership on representative fixture prefixes.

Capture before/after fingerprints for the frozen 45-, 171- and 535-round recordings.

Include canonical ownership, hierarchy, semantic associations, wall projection, Context projection and representative documents.

Use the existing fingerprint infrastructure. Avoid unnecessary new serialization or testing infrastructure.

## 5. Performance verification

Measure release-mode before/after on identical frozen inputs.

Report:

- Ownership computation time.
- Candidate-filter evaluations.
- `owns_input` calls.
- Index construction time.
- Total semantic projection time.
- Complete recorded preparation time.
- Representative near-end live synchronization time.
- Additional retained and temporary memory.

Use representative complete-record prefixes of the 535-round recording to establish scaling.

Q4-P5 reference measurements:

| Rounds | Ownership |
|---|---:|
| 55 | 2.2 ms |
| 144 | 25.7 ms |
| 283 | 321.1 ms |
| 403 | 1,750.9 ms |
| 535 | 3,195.2 ms |

Full 535-round attribution:

- Ownership: approximately 3,253 ms.
- Candidate evaluations: 50,714,894.
- `owns_input` calls: approximately 7.44 million.
- Near-end live synchronization: approximately 3,309 ms.

Capture current baseline measurements rather than treating historical measurements as current results.

Performance targets:

- 535-round ownership: ≤150 ms.
- At least 95% reduction in ownership computation time.
- Material reduction in candidate evaluations.
- No meaningful regression on smaller recordings.
- No disproportionate memory increase.

These are performance targets, not permission to weaken semantic equivalence.

## 6. Scope boundaries

Do not modify:

- Command reconciliation or ingestion policy.
- Evidence classification.
- Wall group construction algorithms.
- Consumption analysis.
- Context occurrence storage.
- Snapshot publication architecture.
- Playback semantics.
- Detail, Flow, Search or transcript presentation.
- Persistent caching.

Wall group reverse indexing belongs to Q4-P6c.

Shared storage and incremental projection belong to later architectural work.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- Minimize compilation cycles.
- No additional worktrees or target directories.
- No new dependencies.
- No PLAN.md or MAP.md access or modification.
- No push or merge.
- Keep private recordings and fingerprints outside the repository.
- Remove temporary instrumentation.

Run focused ownership, hierarchy and projection regression tests. Do not repeat the full regression suite.

If dependency inspection reveals that safe candidate indexing requires a substantially broader redesign, stop and report the dependency instead of expanding scope.

Commit locally and report:

1. Exact implementation SHA.
2. Ownership predicates and dependency findings.
3. Index design and candidate completeness argument.
4. Exhaustive-reference equivalence.
5. Permanent regression tests.
6. Frozen-recording fingerprint results.
7. Before/after performance and scaling.
8. Memory impact.
9. Verification limitations.
10. Time spent on inspection, implementation, compilation and verification.
