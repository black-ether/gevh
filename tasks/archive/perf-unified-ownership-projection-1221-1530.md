# Q4-P3 — Unified ownership projection

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21 15:30:39 +0800
Completed: 2026-12-21 15:55:30 +0800

## Report

- Outcome: done. Local closing commit (exact SHA reported in final reply).
- What changed: `SemanticProjection` now retains the canonical `group::ActivityOwnership` computed once during `projection::build`; `group::wall_projection` borrows that ownership plus the canonical indexed `SemanticProjection::execution_order` instead of recomputing `session.execution_order()` and `group::activity_ownership`. Wall presentation-specific Action correlation, brick/group/slot construction, related activity labels/status, and Context behavior are unchanged. Added two regression tests in `src/session/group.rs`: a test-only direct-ownership wall reference compared across all fixtures (finalized) and across unfinished line-by-line snapshot revisions plus finalization of the Codex fixture, including canonical ownership equality.
- How: Baseline duplicated pass verified by instrumentation: per 171-round combined projection/live sync, `activity_ownership` ran twice (semantic + wall). Reused the existing `ProjectionCell` revision cache: `wall_projection` now obtains `session.semantic_projection()` and borrows `ownership.owners` and `execution_order`; semantic build still derives its existing `owner_info`/ambiguous view from the same ownership value, and the stored `ActivityOwnership` retains the `line` field wall groups need. No new storage migration, incremental projection, parser/reconciliation change, dependency, or wall mode. Temporary instrumentation/probe modules were removed.
- Verification: Pre-edit vs post-edit fingerprints are byte-identical for all 17 private artifacts under `C:/Users/ncode/.gev/tmp/q4p3/{before,after}`: six fixtures (`codex`, `greeting-codex`, `gev/direct`, `gev/need`, `context-window` compaction, `window`), frozen 45-round and 171-round finalized references, prefixes 25/50/75/100, unfinished 45/171 and 25/50/75 snapshots, and a playback fingerprint file covering 25/50/75/100% reveal boundaries for the Codex fixture and 45-round reference. Fingerprints cover full session/content serialization, execution order, Turn/Round/Execution identities and associations, ownership mappings incl. ambiguous/unassociated, command/consumption/usage projections, complete wall bricks/groups/actions/slots, Context rows/inputs/references/execution IDs, and unfinalized/finalized snapshots. Focused release tests all passed via `cargo test --release --jobs 1 --offline --lib`: `session::group::` 19 passed, `session::projection::` 5 passed/1 ignored, `session::hierarchy::` 54 passed/1 ignored, `app::nav_tests::` 12 passed, `app::flow_detail_tests::` 18 passed, `app::detail_tests::` 10 passed, `app::search_tests::` 11 passed, `session::transcript_tests::` 7 passed, `app::live_tests::` 5 passed, `app::playback_tests::` 18 passed/2 ignored, `session::playback::` 11 passed/1 ignored, `session::tests::` 34 passed. All compilations used `--jobs 1`, main `target/`, one build process at a time.
- Performance (release, same frozen recordings; before/after with identical temporary ownership timer/counters, removed afterward; single-machine variance observed, representative second after-run shown): 171-round semantic build 82.50 -> 70.91 ms (ownership 69.54 -> 57.97 ms, calls 1 -> 1), wall after semantic built 85.46 -> 17.97 ms (wall ownership 62.19 -> 0 ms, calls 1 -> 0), combined semantic+wall 147.92 -> 87.77 ms (ownership 118.42 -> 56.97 ms, calls 2 -> 1), live snapshot sync 138.87 -> 89.31 ms (ownership 108.71 -> 57.44 ms, calls 2 -> 1). 45-round semantic build 10.05 -> 6.44 ms, wall after semantic 9.21 -> 1.84 ms, combined 17.93 -> 8.75 ms, live sync 14.98 -> 9.22 ms; ownership calls per combined/live 2 -> 1. Wall projection is below the 20 ms objective for the 171-round reference.
- Left over: Semantic `command_parents`/`commands_by_execution` and wall Action correlation intentionally remain distinct because their predicates differ semantically: wall requires command shell-command content, only pairs `Kind::Tool` parents without turn conflict, and ignores unresolved parent links when selecting a single reliable partner; semantic command parents cover all activities, accept any execution (`Tool` or `Retrieval`) for commands, count distinct raw parent IDs (including unresolved) and mark multi-parent/turn conflicts ambiguous. Per the task, these interpretation rules were documented and left unchanged; wall keeps this presentation-specific transformation. Temporary instrumentation removed; private recordings/fingerprints/logs remain outside the repository; no push or merge; `PLAN.md`/`MAP.md` untouched.

## Requirements checklist

- [x] Inspect ownership computation and verify baseline duplication
- [x] Consolidate canonical ownership in SemanticProjection and reuse it in wall projection
- [x] Preserve semantic and presentation behavior; document any semantic discrepancies
- [x] Capture pre-edit and compare post-edit semantic/wall equivalence fingerprints
- [x] Retain targeted equivalence tests
- [x] Measure release before/after performance and ownership invocation count
- [x] Run focused ownership/hierarchy/projection/wall/Flow/Detail/search/transcript/live/playback tests
- [x] Remove temporary instrumentation, keep private artifacts outside repo, commit locally

## Original prompt

# Q4-P3 — Unified ownership projection

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `612701ebb82d522f4a143f040c609ac91d6d07b2`

Prerequisite: Q4-P2b-E1 independent Accept — satisfied.

Follow AGENTS.md.

Reference: `tasks/archive/perf-session-ingestion-projection-1221-1107.md`, recommendation B3.

## Objective

Eliminate duplicated ownership computation between semantic projection and wall projection.

Establish one authoritative ownership representation per session snapshot revision, reused by presentation consumers.

Preserve existing semantic and presentation behavior.

## 1. Inspect ownership computation

Inspect ownership construction in `src/session/projection.rs`, `src/session/group.rs` and their consumers.

Identify:

- Shared ownership computations.
- Differences between semantic and wall ownership.
- Ordering and presentation-specific transformations.
- Stable identities and reverse mappings.
- Unassociated and ambiguous activities.
- Snapshot revision and cache lifetime.

Verify the previously measured duplication still exists at the accepted baseline.

Do not assume the two implementations are interchangeable without checking their predicates and outputs.

## 2. Consolidate ownership

Reuse the canonical ownership representation from SemanticProjection wherever the wall currently repeats equivalent computation.

Keep presentation-specific transformations in the wall projection.

Prefer borrowing existing indexed resources rather than cloning ownership structures.

Preserve:

- Turn, Round and Execution identities.
- Activity ownership and associations.
- Unassociated and ambiguous collections.
- Wall brick ordering and reverse mappings.
- Selection, pinning and following.
- Context wall behavior.
- Playback reveal boundaries.
- Supplementary activity presentation.
- Live snapshot updates.

If the two ownership implementations differ semantically, document the discrepancy and stop before changing interpretation rules.

Do not silently choose one interpretation over another.

## 3. Equivalence verification

Capture pre-edit fingerprints for semantic and wall projections.

Compare before/after:

- Ownership mappings.
- Wall brick identities and order.
- Activity-to-brick mappings.
- Round and execution associations.
- Unassociated and ambiguous activities.
- Context projection.
- Unfinished and finalized snapshots.

Use representative fixtures, frozen 45-round and 171-round references, and representative prefixes.

Include compaction, steering, late records and playback cases.

Aggregate counts alone are insufficient.

## 4. Performance verification

Measure release-mode before/after:

- Semantic ownership computation.
- Wall projection construction.
- Combined projection time.
- Live snapshot synchronization.
- Ownership computation invocation count.

Use identical frozen recordings and measurement boundaries.

Historical 171-round measurements:

- Semantic ownership: 49.14 ms.
- Duplicate wall ownership: 49.04 ms.
- Total wall projection: approximately 64.83 ms.

Capture current baseline rather than treating historical measurements as current results.

Performance objective: eliminate the redundant ownership pass and bring wall projection toward or below 20 ms for the 171-round reference.

Do not move expensive work into another layer merely to improve the wall-specific measurement.

## 5. Regression verification

Run focused ownership, hierarchy, projection, wall navigation, Flow, Detail, search, transcript, live-session and playback tests.

Retain targeted equivalence tests.

Do not repeatedly rerun the full library suite for unrelated PTY timing failures. Record any failures accurately.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No new dependencies.
- No parser or reconciliation changes.
- No new wall modes.
- No shared snapshot storage migration.
- No incremental projection redesign.
- No background loading or progress UI.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Target implementation duration: 5–15 minutes.

If consolidation requires a substantial redesign, stop and report the architectural discrepancy instead of expanding scope.

Remove temporary instrumentation. Keep private recordings and fingerprints outside the repository.

Commit locally and report:

1. Exact SHA.
2. Ownership duplication removed.
3. Canonical ownership representation and consumers.
4. Semantic and presentation equivalence.
5. Before/after performance.
6. Tests and limitations.
