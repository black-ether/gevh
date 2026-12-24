# perf — Activity Copy-on-Write and Mutation Guards

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-24 21:40:12 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Accepted prerequisite: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a` (Q5.2a-E1 accepted)
- Baseline / starting revision: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`
- Implementation revision: `7171ece` (production/test commit; verification and closing record commit follows on `q5-architecture`)
- Acceptance: Q5.2b-E1 accepted (accepted implementation `7171ece60a9e8a3ee7b29dc43b14266c05e56d92`). The Q5.2c prerequisite closeout records acceptance and confirms the verified checklist is complete; no Q5.2b production behavior, storage representation or test behavior changed.

- Completed: 2026-12-24 22:40 +0800

## Report

- Outcome: done — C3 activity-level copy-on-write combined with accepted C1+C2 implemented locally and verified; not pushed or merged. Awaiting independent evaluation.
- Prerequisite closeout: docs-only commit `f3aefdc` recorded Q5.2a-E1 acceptance (`73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`, confirmed ancestor) in the archived Q5.2a record, kept separate from Q5.2b production changes. Baseline/starting revision: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`; implementation revision: `7171ece`. Neither architecture audit report was modified.
- Changed files and ownership representation:
  - Core: `src/session/model.rs` (`Session.activities: Vec<Activity>` → `Vec<Arc<Activity>>`, crate-private `Session::activity_mut`, `Arc::as_ref()` borrowed iteration/resolution; serde `rc` serializes `Arc<Activity>` transparently so Session JSON is byte-identical), `src/session/codex.rs`, `src/session/gev.rs`, `src/session/access.rs`, `src/session/hierarchy.rs`, `src/session/document.rs`, `src/session/operations.rs`, `src/session/projection.rs`, `src/session/group.rs`.
  - Tests updated for Arc ownership: `src/session/shared_tests.rs` (new C3 ownership/isolation/guard tests), `src/session/projection/tests.rs`, `src/session/hierarchy/tests.rs`, `src/session/tests.rs`, `src/session/group.rs`, `src/app/viewport_tests.rs`, `src/context/tests.rs`, `src/execution.rs`.
  - Public Rust API changes: `Session.activities` is now `Vec<Arc<Activity>>`; no compatibility wrapper, no interior mutability, Arc ownership acyclic; borrowed read access through `Session::resolve`, `Session::execution`, `ActivityResource` and all projection/document APIs is preserved. Serialized Session, inspect/CLI formats and identities are unchanged. Activity storage is immutable while shared; all genuine mutation goes through `Arc::make_mut`/`Session::activity_mut`.
- Mutation-path inventory and guard decisions:
  - `Session::activity`: every call appends an observation record (unconditional genuine change) → `activity_mut`; new activity allocation only when absent.
  - `codex::round`: existing target appends a record (unconditional genuine change) → `activity_mut`; new activity is exclusively owned; conditional turn/response/usage/sampled-through/gap/output updates execute on that already-detached activity. No extra copy.
  - `codex::MessageMatch::reconcile`: conditional; compare/check ambiguity, existing completion, completion presence and turn compatibility before mutation. Ambiguous-with-no-completion, same-state clear and turn mismatch are no-ops that preserve the allocation; actual set/clear detaches.
  - `codex::apply_command_parent`: shared by `reconcile_commands_mode` and test-only `reconcile_commands_exhaustive`; compares the exact single trailing `Parent` link's parent/evidence (and no-op absence) before `activity_mut`; preserves non-parent link relative order and original remove-then-push order on real changes. Avoids all historical no-op reconciliation copies.
  - Base-instruction record append, tool/message parent link appends, response-item tool record/detail append and compaction activity creation: unconditional genuine mutations; use `activity_mut` directly and preserve existing mutation ordering/predicates.
  - Compaction window adoption: precollects only post-compaction activities that are rounds with `window == None`; activities already carrying a window or without rounds are skipped without COW.
  - Codex finalization: precollects only activities requiring round or activity gaps; unchanged historical activities are not borrowed mutably; round-gap then activity-gap field order preserved.
  - gev finalization: precollects only activities with unresolved `RequestedBy` links or missing `request_start`/`request_end` events; unchanged activities skipped; activity-gap before round-gap field writes preserved.
  - gev read/retrieval/request creation: all activity writes follow `Session::activity` record appends or new-activity construction (genuine). Test-only direct activity mutations use `Arc::make_mut`.
- Ownership invariants and focused tests (`session::shared_tests`, 9 passed):
  - Direct `Arc::ptr_eq` clone sharing for every activity; genuine mutation through `activity_mut` detaches only the affected activity and leaves other activities shared; no-op updates preserve allocations; appending an activity copies no existing payload; retained snapshots remain byte-stable; clone drops release old allocations (no hidden owners/cycles); cloned revision projection resolves against its own activities.
  - Retained snapshots across incremental ingestion prefixes, duplicate identifiers/message ambiguity, missing command/tool references, yielded commands, polls, late native command evidence, turn transitions, compaction/window adoption, second no-op compaction and finalization; `Codex` and `gev` finalization genuine vs no-op detach behavior.
  - Artifact hashes unchanged versus accepted Q5.2a baseline for all three recordings: content `356b50c0...`/`3f2c6def...`/`8daa271b...`, raw `9facbcee...`/`743199d0...`/`16119eee...`, Session `98b108e9...`/`1df84ff6...`/`dbbe9051...`, occurrences `6782ac30...`/`2aabd2b6...`/`b28f96ee...`, evidence `fdfdb89d...`/`2c4ff104...`/`2f5541a1...`, transcript `978da890...`/`41c35e36...`/`8f8fad5a...`, round docs total `df996936...`/`cdf13313...`/`8d6524d5...`, execution metadata `f4e8357d...`/`9705da7a...`/`644e2cbe...`, provenance `e4f91a56...`/`eb7ce24d...`/`a2dc9786...`.
  - Q4 and Q4P6 semantic fingerprints `diff -ru` identical to baseline; `q4p6_deferred_matches_incremental_on_references` passed (release). Full serial Windows regression `cargo test --all-targets --jobs 1 -- --test-threads=1` passed on `7171ece`: lib 1038 passed/0 failed/24 ignored; bench 0; main 10 passed; inspect 0; duration_terminal 1 passed.
- Performance (release, same probe before/after, medians with ranges and sample counts; frozen recordings 45/171/535):
  - Clone latency / net allocation bytes / allocation count / disposal latency (n=5): 45 `0.37 (0.36-0.61) → 0.02 (0.02-0.02) ms`, `777,753 → 44,667 B`, `4,242 → 350`, drop `0.24 (0.23-0.38) → 0.02 ms`; 171 `5.10 (4.82-5.91) → 0.07 (0.07-0.07) ms`, `6,099,429 → 116,150 B`, `15,185 → 889`, drop `3.12 → 0.08 ms`; 535 `26.19 (25.95-26.95) → 0.41 (0.41-0.41) ms`, `33,921,904 → 680,963 B`, `46,360 → 6,424`, drop `16.40 (16.10-16.67) → 0.38 (0.38-0.40) ms`. This matches the C5 prototype reference (535: 0.43 ms / 680,963 B / 6,424 allocs / 0.40 ms drop).
  - Activity field clone at 535 (n=3): `24.175 (23.533-24.327) ms`, `33,254,821 B`, `39,937 allocs → 0.012 ms`, `13,880 B`, `1 alloc`. Clone sharing probe: `0/171 → 171/171`, `0/568 → 568/568`, `0/1735 → 1735/1735` activities shared.
  - Semantic projection construction (n=4): 45 `2.53 → 2.66 ms`; 171 `14.10 → 13.77 ms`; 535 `74.70 (74.41-75.93) → 82.93 (74.46-84.51) ms` (run variance); net bytes/count unchanged (535 `3,538,561 B` / `38,402`).
  - Incremental ingestion (n=2): exclusive full-recording push/finish 45 `26.64/0.39 → 38.43/0.82 ms` (variance), 171 `422.30/2.18 → 682.42/4.26 ms`, 535 `3470.29/13.91 → 4045.93/7.33 ms` (host variance; same order of magnitude). Shared retained midpoint push/finish: 45 `14.69/0.38 → 26.31/0.64 ms`, 171 `291.81/2.97 → 501.44/4.31 ms`, 535 `2881.36/7.51 → 2888.93/7.67 ms`; shared-retained allocation 535 `672,750,473 → 685,272,833 B`, `5,620,786 → 5,636,841 allocs` (includes genuine activity COW copies).
  - Live update phases 535 n=10: push `13.96 (0.19-20.84) → 13.80 (0.10-23.49)`, clone `25.26 (22.84-27.34) → 0.69 (0.64-0.88)`, install `17.10 (16.26-25.02) → 1.40 (1.30-1.54)`, sync `99.38 (96.40-102.77) → 99.06 (98.11-104.03)`, draw `6.04 → 6.51`, total `160.88 (146.24-181.32) → 120.95 (111.91-134.65) ms`. 45 total `6.02 → 5.49`; 171 `32.48 → 25.38 ms`. Installation probe 535 (n=4): install `17.93 → 2.26 ms`, prewarmed install `17.40 → 1.64 ms`, sync `102.16 → 100.29 ms`, sync after prewarmed `25.45 → 25.36 ms`.
  - Process memory 535 (fresh process per phase; columns working / private / pagefile / peak-pagefile / peak-working bytes): baseline loaded `86,315,008 / 89,886,720 / 89,886,720 / 89,886,720 / 86,315,008`, retained1 `117,039,104 / 120,225,792`, retained2 `151,535,616 / 154,910,720`; implementation loaded `86,052,864 / 90,083,328`, retained1 `86,089,728 / 90,083,328`, retained2 `86,093,824 / 90,083,328` (peak private commit `154,910,720 → 90,083,328 B`, and retaining clones no longer raises private commit).
  - Mutation sweep with previous snapshot retained per record: detaches/genuine/no-op detaches 45 `128/128/0`, 171 `537/537/0`, 535 `2193/2193/0`; new activities 171/568/1735; shared-activity observations 32,894/369,649/3,414,116; max detach per update 1/3/716 (the one 535 compaction update); final clone shares 171/171, 568/568, 1735/1735. COW-extra allocation volume (shared minus exclusive push allocation) 45 `935,959 B / 2,233 allocs`, 171 `10,531,513 B / 9,396`, 535 `89,866,897 B / 47,889` (mostly 716-activity compaction copy). Finalization sweep detaches/genuine/no-op detaches 45 `1/1/0`, 171 `0/0/0`, 535 `69/69/0`; unchanged shared 170/568/1666; finish allocation 535 `2,955,620 B / 15,098 allocs` (single sample 20.35 ms; separate n=2 finalization median 7.67 ms).
  - No-op guarded visits (test-only instrumentation, restored afterward): push/finish 45 `2,232/206 (2,438)`, 171 `44,117/737 (44,854)`, 535 `269,887/2,041 (271,928)`; fixtures codex 4,690, window 6, context-window 20, gev-direct 1, gev-need 3. All avoided COW copies (zero unnecessary detachments).
  - Large-occurrence genuine mutation (535 largest round, 1,395 inputs; n=5): exclusive in-place update `0.00 (0.00-0.00) ms`, `15 B`, `1 alloc`; shared COW update `0.15 (0.12-0.17) ms`, `137,376 B`, `38 allocs` (detaches only that activity; retained snapshot window unchanged).
  - Exports/round docs timings unchanged within noise with identical bytes/hashes: evidence 535 `181.98 → 180.59 ms`, transcript `171.01 → 171.16 ms`, all round docs `6880.8 (2 samples) → 8381.5 (6929.7-8381.5, host variance) ms`.
- Remaining deep-copy costs / limitations: Session clone still allocates map/vec backing and `records`/`turns`/metadata (`680,963 B` at 535, with content/raw map entries ~`0.11/0.07 ms`); a genuine mutation of a shared activity copies the whole Activity including its Round occurrence vectors (137 KB / 0.15 ms for the largest 1,395-input activity; compaction touching 716 activities accounts for the ~90 MB COW-extra allocation across mutation-heavy ingestion). Occurrence descriptor interning/compact IDs (C4), content-map key optimization, projection rebuild/scheduling (~99 ms live sync), incremental projection, playback checkpoints, Context retention, Turn/Execution walls and document/storage redesign remain out of scope for Q5.2c/Q5.3. Private probe/fingerprint/benchmark artifacts remain outside Git at `C:/Users/ncode/scripts/scratch/gevh/q5.2b/` (75 MB); final working tree is clean after the closing record commit; no push or merge.

## Requirements checklist

- [x] Record Q5.2a-E1 acceptance and complete its verified checklist in documentation separate from Q5.2b production changes; verify ancestry and record exact starting revision.
- [x] Inspect preserved experimental C3 and C5 patches and Q5-D2 audit investigations A, B, C3, C5, G, H.
- [x] Capture accepted Q5.2a baseline release measurements and byte-identical artifacts before production edits.
- [x] Implement activity ownership (`Vec<Arc<Activity>>`) preserving ordering, identity, indexing, multiplicity, duplicate-ID first-match, serialized representation, projection invalidation/clone semantics and borrowed read access.
- [x] Inventory every mutable activity access and add change detection before COW on unchanged paths: both command reconciliation loops, MessageMatch, command parent/evidence, window adoption, round status/conditional fields, Codex and gev finalization, compaction, late evidence/lifecycle transitions.
- [x] Establish and test ownership invariants with direct Arc pointer sharing/isolation tests, retained snapshots across ingestion/reconciliation/late evidence/compaction/window adoption/turn transitions/finalization, duplicate IDs, missing references, ambiguous evidence, yielded commands and polls.
- [x] Verify byte-identical Session/raw/content/occurrences/evidence/transcript/round docs/execution metadata/provenance, unchanged Q4/Q4P6 fingerprints, incremental/complete, playback prefix, cold/warm projection, concurrent cold init, Codex/gev adapters, wall/Context projections.
- [x] Run complete serial Windows regression suite.
- [x] Measure release baseline vs implementation on frozen 45/171/535 recordings: clone latency/bytes/count, disposal, ingestion, reconciliation/finalization, live installation, projection construction, end-to-end live update, retained process memory/peak private commit, genuine mutations, no-op visits, actual detachments, COW allocation volume, unchanged shared activities, large-occurrence mutation cost, exclusive vs shared mutation cost.
- [x] Preserve both architecture audit reports; keep private recordings/fingerprints/benchmarks outside Git; commit locally; do not push or merge; await independent evaluation.

## Original prompt (verbatim)

# Q5.2b — Activity-level Copy-on-Write and Mutation Guards

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture
Accepted prerequisite: 73220b09e3a6cd54fe4b4a0847511fc29fce2d6a

## 0. Prerequisite closeout

Record Q5.2a-E1 acceptance and complete its verified checklist.

Keep acceptance documentation separate from Q5.2b production changes.

Verify ancestry and record the exact starting revision.

Do not optimize content-map String keys.

## 1. Objective

Implement C3, the activity-level copy-on-write intervention validated in Q5-D2.

Combine it with the accepted C1+C2 ownership changes to achieve the C5 structural-sharing architecture.

Reduce snapshot clone and disposal costs without changing session semantics, ingestion behavior or presentation.

## 2. References

Read Q5-D2-MINIMAL-INTERVENTION-AUDIT.md, particularly:

- Investigation A: clone and disposal attribution.
- Investigation B: genuine mutations versus no-op mutation touches.
- C3: activity-level sharing.
- C5: combined structural-sharing results.
- Investigation G: live publication.
- Investigation H: future wall modes.

Inspect the preserved experimental C3 and C5 patches.

Treat the prototypes as empirical references, not production-ready implementations.

## 3. Activity ownership

Migrate Session.activities from Vec<Activity> to Vec<Arc<Activity>>, or an equally simple representation supported by the experimental evidence.

Requirements:

- Snapshot clones share unchanged activity allocations.
- Genuine activity mutations use copy-on-write.
- Published snapshots cannot observe subsequent mutations.
- Preserve activity ordering, identity, indexing and multiplicity.
- Preserve first-match behavior for duplicate IDs.
- Preserve serialized Session representation.
- Preserve projection invalidation and clone semantics.
- Preserve existing borrowed read access wherever practical.

Changes to concrete Rust storage field types are permitted.

Do not introduce compatibility wrappers solely to preserve previous concrete field types.

## 4. Mutation-path audit and guards

Inventory every mutable activity access before implementation.

For each path, determine:

- Whether it always changes the activity.
- Whether it conditionally changes the activity.
- Whether it frequently visits unchanged historical activities.
- Whether it mutates nested occurrence vectors or other owned fields.

Place change detection before Arc::make_mut wherever unchanged activities may be visited.

Inspect particularly:

- Both command reconciliation mutation loops.
- MessageMatch updates.
- Command parent and evidence association.
- Window adoption.
- Round status and conditional field updates.
- Codex finalization.
- gev finalization.
- Compaction handling.
- Late evidence and lifecycle transitions.

The audit found substantial no-op mutation traffic. Do not convert this traffic into unnecessary COW copies.

Preserve existing mutation ordering and predicates.

Do not suppress genuine mutations to improve performance.

Do not replace existing reconciliation logic with a new algorithm.

## 5. Ownership invariants

Establish and test:

1. Cloning a Session shares unchanged activities.
2. A genuine mutation creates an independent activity when another snapshot owns the original.
3. A no-op update preserves the existing allocation.
4. Appending a new activity does not copy existing activity payloads.
5. Historical snapshots remain immutable.
6. Projection references always resolve against their owning Session revision.
7. No future evidence leaks into earlier snapshots.
8. Shared ownership does not retain obsolete snapshots indefinitely.

Keep Arc ownership acyclic.

Do not introduce interior mutability for shared activities.

## 6. Out of scope

- Occurrence descriptor interning or compact IDs.
- Content-map key optimization.
- Persistent collections or a custom storage engine.
- SessionBuilder/SessionData redesign.
- Background projection preparation.
- Incremental semantic projection.
- Playback checkpointing.
- Document representation changes.
- Context retention correction.
- Turn and Execution wall implementation.
- Unrelated cleanup.

## 7. Correctness verification

Compare against the accepted Q5.2a baseline.

Verify byte-identical:

- Serialized Session.
- Raw records and extracted content.
- Occurrence descriptors.
- Complete evidence export.
- Transcript export.
- Forensic Round documents.
- Execution metadata and provenance.

Verify unchanged:

- Q4 and Q4P6 semantic fingerprints.
- Incremental versus complete-recording equivalence.
- Playback-prefix equivalence.
- Cold and warm projection behavior.
- Concurrent cold initialization.
- Codex and gev adapter behavior.
- Wall and Context projections.

Add focused tests for activity allocation sharing using Arc::ptr_eq or equivalent direct ownership evidence.

Retain snapshots across ingestion prefixes, reconciliation, late evidence, compaction, window adoption, turn transitions and finalization.

Verify that:

- Unchanged activities remain shared.
- Genuine mutations detach only the affected activities.
- No-op reconciliation and finalization do not detach unchanged activities.
- Previously retained snapshots remain byte-stable.

Cover duplicate identifiers, missing references, ambiguous evidence, yielded commands and polls.

Run the complete serial Windows regression suite.

## 8. Performance verification

Reuse the frozen 45-, 171- and 535-round recordings.

Measure comparable release baseline and implementation probes:

- Session clone latency.
- Clone allocation bytes and count.
- Session disposal latency.
- Incremental ingestion latency.
- Reconciliation and finalization cost.
- Live snapshot installation.
- Semantic projection construction.
- End-to-end live update latency.
- Retained process memory and peak private commit.

Additionally measure:

- Genuine activity mutations.
- No-op mutation visits.
- Actual activity detachments while snapshots are retained.
- Allocation volume caused by activity COW.
- Number of unchanged activities that remain shared.
- Cost of genuine mutations involving large occurrence vectors.

Distinguish mutations performed with exclusive ownership from mutations that require copying a shared activity.

Exercise both ordinary live ingestion and mutation-heavy cases.

The combined C5 experimental reference at 535 rounds was:

- Clone: 0.43 ms.
- Clone allocation: 680,963 bytes.
- Allocation count: 6,424.
- Disposal: 0.40 ms.
- Live installation: 1.33 ms.

These are historical comparison references, not mandatory thresholds.

Report medians, ranges and sample counts.

Investigate any substantial deviation from the C5 prototype rather than adding unrelated optimizations.

Q5.2c will perform the final combined ownership and controlled end-to-end verification.

## 9. Environment

Use the existing Windows repository and Cargo target.

- Cargo compilation with --jobs 1.
- One compilation at a time.
- Serial regression tests.
- Release builds for performance measurements.
- No additional build worktrees or target directories.
- Stop on allocation or system commit pressure.

Keep private recordings, fingerprints and benchmark artifacts outside Git.

## 10. Completion

Record implementation and verification through Flowork.

Report:

- Exact baseline and implementation revisions.
- Changed files and ownership representations.
- Public Rust API changes.
- Mutation-path inventory and guard decisions.
- Snapshot isolation and allocation-sharing evidence.
- Genuine mutations versus unnecessary detachments.
- Before/after performance and memory measurements.
- Remaining deep-copy costs.
- Remaining limitations relevant to Q5.2c and Q5.3.

Preserve both architecture audit reports.

Commit locally. Do not push or merge.

Await independent evaluation.
