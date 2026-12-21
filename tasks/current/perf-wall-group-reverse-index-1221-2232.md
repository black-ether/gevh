# Q4-P6c — Wall group reverse indexing

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-21 22:32 +0800
- Completed: 2026-12-21 23:02 +0800

## Current report

Outcome: done.

- What changed: `src/session/group.rs::wall_projection` now builds two local reverse indexes once per projection: group members by canonical owner model (`members_by_model`) and related-activity candidates by `Link::Parent`/`Link::RequestedBy` parent (`related_by_parent`). Group construction iterates only those candidate buckets rather than scanning the full execution order twice per model. Model lookup and related semantic-view resolution use the canonical `SemanticProjection::activity_index` (first-occurrence-by-ID identity) instead of repeated `Session::resolve` scans. Final self/ownership/link/semantic/slot predicates are retained; `owners` still borrows `SemanticProjection::ownership`; no retained storage, parallel grouping algorithm or ActionGroup/semantic-association change was introduced. `WallProjection` presentation structs derive `PartialEq` for direct structural equivalence tests. No production code outside `group.rs` changed.
- How: member-index buckets are populated in canonical execution order from borrowed canonical owners, preserving duplicate IDs/occurrences, member order and owner-supplied relation/evidence/line; only self-ID filtering remains in the group loop. Related-index buckets contain each `(execution occurrence, parent ID)` once in execution order (duplicate links to the same parent deduped), covering every activity that can satisfy the related predicate; self/ownership/link/view/slot checks still verify the final result. Both indexes are local and dropped before return; the accepted exhaustive `reference_wall_projection`/`reference_activity_ownership` algorithm remains under `#[cfg(test)]` without new indexes.
- Verification: focused debug `session::group::tests` 32 passed; `session::playback::tests` 12 passed/1 ignored; `app::playback_tests` 18 passed/2 ignored; `session::projection::tests` 5 passed/1 ignored; `cargo check --jobs 1 --offline --lib` passed after cleanup. Release fingerprints before/after are byte-identical on 13 files (6 fixtures, frozen 45/171/535, 171 prefixes 25/50/75/100), covering ownership, hierarchy, associations, wall groups/members/related/bricks/slots/actions, Context, transcript, execution document and representative round details. 535 group construction fell from 238.7 ms to 11.0–11.9 ms (95.0–95.4%), complete wall from 246.4 to 18.1–19.3 ms, projection from 312.5 to 116.8–130.6 ms, and near-end live reprojection from 490.0 to 108.8–114.6 ms; member/related candidate evaluations fell from 928,225 each to 197/560. No meaningful regression on 45/171. Retained memory unchanged; transient indexes <0.15 MiB structural estimate and process peak unchanged within noise.
- Left over: Windows release timings show run variance (especially load/ingestion and semantic build); baseline is one sample per recording and final 535 is two samples. Full regression suite and 535 prefix fingerprint matrix were intentionally not repeated; the exhaustive reference was compared on fixtures/manual cases/prefixes/playback prefixes rather than the private 535 input. No heap profiler; temporary memory is a structural estimate plus process RSS/peak. No push or merge; `PLAN.md`/`MAP.md` were not accessed or modified; private recordings/fingerprints remain outside the repository and temporary instrumentation/probes were removed.

## Requirements checklist

- [x] Inspect group membership/relationship predicates and dependencies in `src/session/group.rs`
- [x] Retain accepted exhaustive group construction under `#[cfg(test)]` as independent reference
- [x] Build per-projection reverse indexes for membership and related activities, local and borrowing canonical activity ownership
- [x] Preserve all identities, ordering, duplicates, ambiguity, correlation and reveal behavior
- [x] Add focused permanent exhaustive-vs-optimized equivalence tests covering required cases
- [x] Run frozen 45/171/535-round fingerprint comparisons including wall groups, ordering, brick slots, ownership, Context and Detail
- [x] Capture before/after 535-round performance, candidate counts, index duration, projection/prep/live reprojection and memory
- [x] Run focused group, wall projection and playback tests; remove temporary instrumentation
- [x] Commit locally and report all 9 items (1–10 in prompt)

## Detailed report

### 1. Implementation SHA

- Accepted baseline: `b5b9a1d0f7a11c51684a3a3817bdce6e1dbe928f` (source implementation `8e48fdb80ee3d61820ca38b198b7aea5047c5f2c`).
- Implementation commit: this task's implementation commit (reported in the final reply and closing task-record update).
- Local only; no push or merge.

### 2. Relationship predicates and dependency findings

- Bricks: every activity occurrence in canonical `execution_order` remains a brick unless canonical `ownership` assigns it to a different model, or `action_owners` assigns it to a different tool. Duplicate IDs are possible; `resolve`/`activity_by_id` use the first activity with the ID, and duplicate bricks overwrite the slot map in order.
- Group membership: a group exists for each brick whose resolved activity is a `Kind::Model` with `round.is_some()`. A member is an execution-order occurrence whose ID has canonical ownership with `owner.model == model.id`, excluding `activity.id == model.id`; member `relation`/`evidence`/`line` come from the canonical owner and ordering is execution order. Duplicate activity IDs/occurrences push each occurrence if the ID is owned; duplicates share identity keyed by ID as in the accepted algorithm.
- Related activities: execution-order occurrences with `activity.id != model.id`, not owned by `model.id`, carrying at least one `Link::Parent { parent, .. }` or `Link::RequestedBy(parent)` equal to `model.id`, with a semantic view and a slot mapping. Ordering is execution order; duplicate links to the same parent produce one entry because the predicate uses `any`. Kind comes from the order occurrence, label from the semantic view resolved by first ID, status from the occurrence; missing view/slot omits the entry. `Link::UnresolvedThread`, `Link::ReplacesWindow` and other links are not related predicates. Turn conflicts are not part of the related predicate; ownership and ActionGroup have their own turn rules.
- ActionGroup correlation: untouched. It remains distinct from semantic execution associations: only `Kind::Command` activities with a semantic Shell command, a unique compatible `Kind::Tool` `Link::Parent` (turn conflict rejected, duplicate parent links deduped keeping first evidence), and a unique one-to-one reverse tool/command mapping form an ActionGroup; ambiguous/one-to-many remain separate bricks. Slots/actions/bricks logic is unchanged.
- Ownership and history: canonical ownership (Q4-P6b) supplies output/input owner evidence, turn conflict/wildcard behavior, first-match/ambiguity and compaction/replacement membership; wall grouping only reads that immutable result. Group construction has no dependency on previously constructed groups or mutable inter-group state; `groups` is an output `BTreeMap` keyed by model ID.
- Indexable exactly: owner model -> owned activity occurrences; link parent ID -> linked activity occurrences (both `Parent` and `RequestedBy`, deduped per occurrence). Final checks retained: self-ID exclusion, canonical owner exclusion for related, exact link predicate, canonical first-ID semantic view, and slot presence.

### 3. Reverse index design and candidate completeness

- `members_by_model: HashMap<&str, Vec<(usize, &ActivityOwner)>>` is built in one pass over `execution_order`, keyed by the borrowed `owner.model`. Every occurrence that can satisfy `owners.get(id).is_some_and(owner.model == model.id)` is present, including duplicate-ID occurrences and preserving execution order; buckets borrow canonical owners from `SemanticProjection` (no ownership clone or new retained state). The group loop only filters `activity.id == model.id` and constructs members from the bucket.
- `related_by_parent: HashMap<&str, Vec<usize>>` is built in one pass over `execution_order` and each activity's links, matching exactly `Link::Parent`/`Link::RequestedBy`; per-bucket `last != Some(activity_index)` dedupes repeated links from one occurrence while preserving occurrence order. Because the accepted related predicate is exactly a parent-ID match plus final self/owner/view/slot checks, every eligible candidate is present. Final self/owner/link/view/slot verification remains in the group loop.
- Both indexes are local to `wall_projection` and dropped on return. `part/semantic` activity identity lookup now uses `SemanticProjection::activity_index` (built first-occurrence-by-ID, identical to `Session::resolve`) for the model lookup and related semantic view, removing repeated full activity scans without changing duplicate-ID identity behavior.

### 4. Exhaustive-reference equivalence

- `#[cfg(test)] reference_wall_projection` retains the accepted exhaustive algorithm; it calls `reference_activity_ownership`, scans `execution_order` directly for every model's members and related activities, and uses no reverse indexes or optimized membership structures.
- New `assert_wall_matches_reference` compares optimized and exhaustive `WallProjection` directly with derived structural `PartialEq` (`bricks`, `groups`, member ordering/fields, related ordering/fields, actions, slots). Existing fixture/unfinished-snapshot reference tests remain and all pass.

### 5. Permanent regression tests

- `wall_groups_index_multiple_members_and_multi_group_relations`: multiple members in one group, activities related to multiple groups, duplicate `Parent`/`RequestedBy` links, explicit/inferred evidence, unresolved/missing parent identity and ignored link kinds.
- `wall_groups_index_duplicate_missing_and_ambiguous_identities`: duplicate member/brick IDs, missing parent IDs, and ambiguous ownership candidates (including an ambiguous activity linked as related).
- `wall_groups_index_cross_turn_historical_and_compaction`: cross-turn related activity, output/input ownership evidence, retained original vs replacement context, compaction activity, plus `window.jsonl` and `context-window.jsonl` equivalence.
- `wall_groups_index_action_correlation_and_partial_late_evidence`: one-to-one ActionGroup correlation, preserved slots/evidence and partial line-by-line snapshots where late process evidence upgrades `Inferred` to `Recorded`, compared against the reference at each snapshot.
- `wall_groups_index_matches_reference_across_playback_reveal_boundaries`: `Playback` toggle/seek prefixes and finalized snapshots on `context-window.jsonl` and `window.jsonl`, comparing wall projection to the exhaustive reference and offline import at reveal boundaries.
- Existing wall fixture/unfinished-snapshot reference tests and ownership tests continue to cover all fixtures, codex prefixes/chunks, ambiguous/one-to-many commands, late starts, polling waits and display/document behavior. Group tests: 32 passed.

### 6. Frozen-recording fingerprint results

- Baseline and final fingerprint directories were captured outside the repository at `C:/Users/ncode/.gev/tmp/q4p6c/baseline-fp` and `final-fp` using existing `q4p6_fingerprint_probe`/`full_fingerprint`.
- 13 files compared byte-for-byte with `diff -r`: 6 fixtures (`codex`, `greeting-codex`, `window`, `context-window`, `gev-direct`, `gev-need`), frozen 45-, 171- and 535-round recordings, and 171 prefixes 25/50/75/100 (535 prefix matrix omitted as instructed). `diff` exit 0.
- Fingerprint sections include base session/content/completions plus canonical ownership, hierarchy, associations, links, commands/consumptions/executions/usage, raw records, wall projection (bricks, groups, member ordering, related activities, actions, slots), Context rows/inputs/references, transcript, execution document and representative round detail documents.

### 7. Before/after performance

Release-mode Windows test binary, frozen inputs from `C:/Users/ncode/.gev/tmp/perf-investigation`, `--jobs 1`, main target reused. Baseline is one sample; final 535 is two samples (range), final 45/171 one sample. `prep = Playback::load + cold Projection::build`; `wall` is `wall_projection` with semantic projection cached; group/index are internal phases; live is near-end 4-record append + clone + cold `Projection::build`.

| Recording | Metric | Baseline | Final |
|---|---|---:|---:|
| 45 | group ms | 2.227 | 0.557 |
| 45 | wall ms | 2.461 | 0.817 |
| 45 | index ms | 0 | 0.029 |
| 45 | member/related candidates | 7,695 / 7,695 | 46 / 55 |
| 45 | projection ms | 6.228 | 4.611 |
| 45 | recorded prep ms | 46.002 | 37.972 |
| 45 | near-end live reproject ms | 9.535 | 5.651 |
| 171 | group ms | 29.204 | 2.415 |
| 171 | wall ms | 31.825 | 4.114 |
| 171 | index ms | 0 | 0.138 |
| 171 | member/related candidates | 97,128 / 97,128 | 58 / 196 |
| 171 | projection ms | 65.461 | 21.355 |
| 171 | recorded prep ms | 173.043 | 157.959 |
| 171 | near-end live reproject ms | 46.711 | 22.435 |
| 535 | group ms | 238.673 | 11.026–11.946 |
| 535 | wall ms | 246.366 | 18.061–19.260 |
| 535 | index ms | 0 | 0.368–0.935 |
| 535 | member/related candidates | 928,225 / 928,225 | 197 / 560 |
| 535 | projection ms | 312.532 | 116.755–130.598 |
| 535 | recorded prep ms | 743.298 | 516.799–658.074 |
| 535 | near-end live reproject ms | 489.954 | 108.763–114.582 |

- 535 group construction meets ≤30 ms (11.0–11.9 ms) and reduces time by 95.0–95.4%; wall projection falls 92.2–92.7%; member/related candidate evaluations fall 99.98%/99.94%; index construction is 0.37–0.94 ms. Near-end 535 live reprojection falls 76.6–77.8% (live group phase 10.5 ms in the measured samples).
- 45/171 show no meaningful regression: group/wall/live reprojection all improve; recorded preparation improves in the final samples (171 load/ingestion variance is outside this change). Final 535 `Playback::load` varied 400.0–527.5 ms and dominates the prep range; projection is the changed portion.

### 8. Memory impact

- Retained memory: none added; `WallProjection` fields and canonical `SemanticProjection::ownership` are unchanged, and both reverse indexes borrow and are dropped before `wall_projection` returns.
- 535 transient index payload: 197 membership pairs (`usize` + borrowed `&ActivityOwner`, ~3.2 KiB payload) and 654 related `usize` entries (~5.2 KiB payload), plus HashMap bucket/Vec overhead; structural estimate <0.15 MiB worst case, smaller on 45/171.
- 535 process memory: baseline loaded/built/after-wall RSS 134.2/137.8/137.8 MiB, peak 273.1 MiB; final loaded/built/after-wall RSS 134.7–135.2/138.2–138.8/138.2–138.9 MiB, peak 272.5–273.2 MiB. No measurable retained or peak increase within process/allocator noise.

### 9. Verification limitations

- Windows release timings are small-sample with visible run-to-run variance, especially unrelated `Playback::load`/ingestion and semantic projection; baseline was one sample per recording and final 535 two samples. Temporary probe counters were compiled into release measurement builds and removed before commit; post-cleanup `cargo check --lib` and focused debug tests verified the clean tree.
- Focused suites were run instead of the full regression suite per instruction. The private 535 input was covered by frozen full fingerprints, not by running the exhaustive reference over it; exhaustive equivalence was run on fixtures, manual edge cases, ingestion prefixes/chunks and playback reveal prefixes.
- No heap profiler: temporary memory is a structural payload estimate plus process RSS/peak via `GetProcessMemoryInfo`. Private recordings/fingerprints/logs remain under `C:/Users/ncode/.gev/tmp/`; no persistent caching/shared storage/incremental projection was introduced; no push or merge.

### 10. Time spent

- Inspection and dependency analysis (predicates, duplicates/ordering, ActionGroup separation, fingerprint/test infrastructure, baseline probe design): ~4 min.
- Implementation (reverse indexes, canonical identity lookup, exhaustive-reference tests, temporary probes/instrumentation): ~5 min.
- Compilation (three release test builds at ~4m30, ~4m29 and ~4m47, plus debug rebuilds/check): ~15 min.
- Verification, performance/fingerprint measurement, cleanup, formatting and report: ~5 min.
- Total elapsed ~29 min (Started 2026-12-21 22:32 +0800; Completed recorded above).

## Original prompt

# Q4-P6c — Wall group reverse indexing

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Accepted implementation: `8e48fdb80ee3d61820ca38b198b7aea5047c5f2c`

Closing task record: `b5b9a1d0f7a11c51684a3a3817bdce6e1dbe928f`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Reference: Q4-P5 large-session performance audit, recommendation A3.
"C:\Users\ncode\scripts\gevh\tasks\archive\audit-large-session-perf-1221-1757.md"

## Objective

Eliminate repeated activity membership and relationship scans during wall group construction without changing wall projection semantics.

Improve recorded preparation and live reprojection.

## 1. Dependency inspection

Inspect the existing wall group construction in `src/session/group.rs`.

Identify:

- Group membership predicates.
- Related activity predicates.
- Activity and group identity rules.
- Traversal and member ordering.
- Duplicate handling.
- Explicit and inferred relationships.
- ActionGroup correlation.
- Turn and historical constraints.
- Dependencies on previously constructed groups or mutable state.

Determine which relationships can be indexed exactly and which require final predicate verification.

Preserve the distinction between wall ActionGroup relationships and semantic execution associations established in Q4-P3.

Do not consolidate these predicates merely because they appear similar.

## 2. Independent reference

Retain the affected accepted exhaustive group-construction algorithm under `#[cfg(test)]`.

The reference must not depend on the new reverse indexes.

Use direct structural equivalence tests against this reference.

## 3. Implementation

Construct reverse indexes for group membership and related activity candidates.

Build each index once per projection rather than scanning the entire activity collection for every group.

Preserve:

- Group IDs and ordering.
- Member and related activity ordering.
- Duplicate and ambiguity behavior.
- ActionGroup correlation.
- Brick identities and slot mappings.
- Labels, status and evidence.
- Selection, pin and follow identity.
- Playback reveal behavior.

Continue borrowing canonical activity ownership from SemanticProjection.

Keep indexes local to projection construction unless retained storage is demonstrably necessary.

Do not introduce a parallel production grouping algorithm.

## 4. Correctness verification

Add focused permanent equivalence tests covering:

- Multiple activities belonging to one group.
- Activities related to multiple groups.
- Duplicate and missing identities.
- Explicit and inferred relationships.
- Unresolved and ambiguous relationships.
- ActionGroup command/tool correlation.
- Cross-turn and historical activities.
- Compaction and retained context.
- Partial ingestion and late evidence.
- Playback reveal boundaries.

Prioritize cases identified during dependency inspection.

Compare exhaustive and optimized group construction directly.

Use existing fingerprint infrastructure to compare frozen 45-, 171- and 535-round recordings.

Include wall groups, member ordering, related activities, brick slots, semantic ownership, Context and representative Detail documents.

Do not repeat the entire private prefix matrix unless a concrete discrepancy requires it.

## 5. Performance verification

Capture a current baseline and measure before/after using the same frozen 535-round recording.

Report:

- Group construction duration.
- Membership candidate evaluations.
- Related activity candidate evaluations.
- Index construction duration.
- Complete wall projection duration.
- Complete recorded preparation duration.
- Representative near-end live reprojection duration.
- Temporary and retained memory.

Historical Q4-P5 measurements:

- Group construction: 224.5 ms.
- Member candidate scans: 928,225.
- Related activity scans: 928,225.

P6b reported:

- Complete recorded preparation: 829–940 ms.
- Near-end live reprojection: 473.7 ms.

Performance targets:

- Group construction ≤30 ms on the 535-round reference.
- At least 85% reduction in group construction time.
- Material reduction in candidate evaluations.
- No meaningful regression on smaller recordings.
- No disproportionate memory increase.

These targets do not override semantic equivalence.

## 6. Scope boundaries

Do not modify:

- Canonical activity ownership.
- Command reconciliation.
- Ingestion policy.
- Evidence classification.
- Semantic execution association predicates.
- Context occurrence storage.
- Snapshot publication.
- Playback behavior.
- Detail, Flow, Search or transcript presentation.
- Persistent caching.

Do not introduce shared storage or incremental projection in this milestone.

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

Target duration: 10–15 minutes.

Run focused group, wall projection and playback tests. Reserve the full regression suite for Q4-P7.

If dependency inspection reveals a substantially broader semantic problem, stop and report it rather than expanding scope.

Commit locally and report:

1. Exact implementation SHA.
2. Relationship predicates and dependency findings.
3. Reverse index design and candidate completeness.
4. Exhaustive-reference equivalence.
5. Permanent regression tests.
6. Frozen-recording fingerprint results.
7. Before/after performance.
8. Memory impact.
9. Verification limitations.
10. Time spent on inspection, implementation, compilation and verification.
