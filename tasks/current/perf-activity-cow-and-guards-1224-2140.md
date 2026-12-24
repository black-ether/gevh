# perf — Activity Copy-on-Write and Mutation Guards

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-24 21:40:12 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Accepted prerequisite: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a` (Q5.2a-E1 accepted)
- Baseline / starting revision: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`
- Implementation revision: this closing commit on `q5-architecture`

## Requirements checklist

- [ ] Record Q5.2a-E1 acceptance and complete its verified checklist in documentation separate from Q5.2b production changes; verify ancestry and record exact starting revision.
- [ ] Inspect preserved experimental C3 and C5 patches and Q5-D2 audit investigations A, B, C3, C5, G, H.
- [ ] Capture accepted Q5.2a baseline release measurements and byte-identical artifacts before production edits.
- [ ] Implement activity ownership (`Vec<Arc<Activity>>`) preserving ordering, identity, indexing, multiplicity, duplicate-ID first-match, serialized representation, projection invalidation/clone semantics and borrowed read access.
- [ ] Inventory every mutable activity access and add change detection before COW on unchanged paths: both command reconciliation loops, MessageMatch, command parent/evidence, window adoption, round status/conditional fields, Codex and gev finalization, compaction, late evidence/lifecycle transitions.
- [ ] Establish and test ownership invariants with direct Arc pointer sharing/isolation tests, retained snapshots across ingestion/reconciliation/late evidence/compaction/window adoption/turn transitions/finalization, duplicate IDs, missing references, ambiguous evidence, yielded commands and polls.
- [ ] Verify byte-identical Session/raw/content/occurrences/evidence/transcript/round docs/execution metadata/provenance, unchanged Q4/Q4P6 fingerprints, incremental/complete, playback prefix, cold/warm projection, concurrent cold init, Codex/gev adapters, wall/Context projections.
- [ ] Run complete serial Windows regression suite.
- [ ] Measure release baseline vs implementation on frozen 45/171/535 recordings: clone latency/bytes/count, disposal, ingestion, reconciliation/finalization, live installation, projection construction, end-to-end live update, retained process memory/peak private commit, genuine mutations, no-op visits, actual detachments, COW allocation volume, unchanged shared activities, large-occurrence mutation cost, exclusive vs shared mutation cost.
- [ ] Preserve both architecture audit reports; keep private recordings/fingerprints/benchmarks outside Git; commit locally; do not push or merge; await independent evaluation.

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
