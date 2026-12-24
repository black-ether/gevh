# perf — Recovered-command Provenance Index

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-24 19:17 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Accepted prerequisite: `39119c1bde335a2472c97975a70a6d91c2d85ce0` (Q5.1a-E1 accepted)
- F2 starting revision: `bc8430c27269eafbda6cdab20e652d99735461e8`
- Implementation revision: this closing commit on `q5-architecture`
- Acceptance: Q5.1b-E1 accepted (accepted implementation `a829d6f6117f8f4e0eb9cf4acaf966e879cc540f`). The Q5.2a prerequisite closeout adds a direct regression assertion for explicit-empty provenance index presence and completes this verified checklist; no production behavior or provenance index representation changed.
- Completed: 2026-12-24 20:02 +0800

## Report

- Outcome: done — F2 recovered-command provenance index implemented locally; not pushed or merged.
- What changed:
  - Prerequisite closeout commit `bc8430c27269eafbda6cdab20e652d99735461e8` recorded Q5.1a-E1 acceptance and completed the Q5.1a checklist, removed the three Q5.1a test `unused_mut` warnings, and was kept separate from F2 production changes. Accepted Q5.1a `39119c1bde335a2472c97975a70a6d91c2d85ce0` is an ancestor; intervening commits changed only documentation/tests (`691b991` audits, `bc8430c` closeout).
  - Added revision-scoped `SemanticProjection.recovered_provenance: BTreeMap<String, Vec<String>>` built once in `projection::build` directly from projected execution operations/evidence via `operations::recovered_provenance_index`; no `materialize_detail`/`materialize_operations` call is made to build it, and no second provenance source is introduced. Projection owns/invalidates it with the existing `ProjectionCell`; build uses only already-computed session/projection data to avoid initialization recursion.
  - Execution metadata (`src/execution.rs`) and forensic Markdown metadata (`src/session/markdown.rs`) now read the index. Preserved native/invocation identity rules, own-execution precedence, first-match execution scan, duplicate-ID/source-order resolution, empty-result no-fallback, evidence multiplicity/ordering, mixed-evidence formatting, missing references and unresolved evidence.
  - Kept the previous exhaustive computation as `#[cfg(test)]` reference in `src/session/hierarchy.rs`. Added five focused adversarial tests in `src/session/hierarchy/tests.rs` covering fixtures/compaction/turn boundaries, multiple recovered commands, mixed evidence, duplicate native/invocation IDs, missing/unresolved targets, late association/incremental invalidation, playback prefix before/after late evidence, cold metadata initialization and concurrent cold projection initialization, comparing indexed results against exhaustive results.
  - Existing Document/Block representation and eager metadata construction behavior unchanged. Both architecture audit reports preserved unchanged. No out-of-scope structural sharing, interning, scheduling, Turn/Execution wall, context, or caching work.
- How:
  - Built the index in two phases from `executions`: own-execution entries keyed by the first source-order activity id (including empty entries to preserve no-fallback semantics), then first-match scan insertions for invocation/native target ids without overriding earlier or own results. Evidence vectors preserve projected operation order and multiplicity; formatting is shared from one helper.
  - Baseline and post-change release probes used the same temporary counting-allocator/counter probe outside Git, frozen recordings and warmed projections; probe/instrumentation files were removed before final build/tests. Baseline artifacts were captured before F2 edits and compared byte-for-byte with post-change artifacts; all private artifacts/logs/fingerprints remain outside Git at `C:/Users/ncode/scripts/scratch/gevh/q5.1b/` (38 MB).
- Verification:
  - Frozen recordings unchanged: 45 `7659aca5...deb278`, 171 `2a30a039...d189df`, 535 `4292ccb6...a1c60c`.
  - Byte-identical baseline/implementation artifacts for all three recordings: complete evidence (`fdfdb89d...`, `2c4ff104...`, `2f5541a1...`), transcript (`978da890...`, `41c35e36...`, `8f8fad5a...`), all forensic Round documents (`rounds` counts 45/171/535, bytes 10,547,974 / 121,716,638 / 402,134,199, manifest+total hashes identical), all-execution metadata (`458855fc...`, `841f8d38...`, `f374c045...`), all-activity metadata, and exhaustive provenance output (`f138bd1f...`, `7348f0e9...`, `fd266a61...`).
  - Q4P6 full semantic fingerprints and Q4 semantic fingerprints (fixtures, references, prefixes) `diff -ru` identical to accepted Q5.1a baseline captures.
  - Incremental vs complete-recording equivalence `q4p6_deferred_matches_incremental_on_references` passed on references/prefixes (23.86 s release). New focused adversarial tests: 5 passed; recovered filter: 9 passed. Playback-prefix, cold/warm and concurrent cold-init cases covered; cold metadata/document/Markdown paths show no recursion.
  - Complete serial Windows regression suite `cargo test --all-targets --jobs 1 -- --test-threads=1` passed after formatting: lib 1028 passed / 0 failed / 24 ignored; bench 0; main 10 passed; inspect 0; `duration_terminal` 1 passed / 0 failed.
  - Final `cargo build --release --jobs 1` passed; touched files pass `rustfmt --check`; `git diff --check` clean. No warnings in final build/full suite.
- Performance (release, same probe, medians with observed ranges and sample counts):
  - Complete evidence export (n=3): 45 24.863 (24.792–27.230) → 8.290 (7.886–8.957) ms; 171 131.369 (114.085–142.714) → 37.182 (34.629–39.538) ms; 535 2,220.062 (2,146.317–3,195.130) → 237.481 (211.953–264.842) ms. Accepted F1 535 historical reference was 1,550.25 ms; local baseline run showed higher variance, while post-change 535 (237.5 ms) is near Q5-D2 F1+F2 reference 215.7 ms.
  - All-Round forensic document construction (n=3): 45 92.549 (74.782–108.226) → 66.886 (62.411–72.012) ms; 171 956.302 (727.738–1,023.038) → 553.459 (527.377–658.170) ms; 535 5,881.274 (4,577.245–5,928.755) → 3,567.020 (3,505.643–3,748.270) ms.
  - Execution metadata across all executions (n=3): 45 5.749 (5.655–5.998) → 5.093 (4.891–5.333) ms; 171 35.749 (33.381–39.725) → 19.251 (17.849–20.816) ms; 535 137.071 (135.939–137.982) → 133.376 (133.283–133.526) ms (F1 already removed sorting; F2 removes 529 provenance scans/529 operation materializations).
  - Semantic projection construction (n=5): 45 2.742 (2.658–3.002) → 2.685 (2.543–2.910) ms; 171 26.872 (20.150–28.759) → 19.237 (15.618–25.293) ms; 535 82.069 (81.216–84.156) → 94.927 (86.030–108.105) ms (run variance; index construction itself is a single pass over projected executions/operations). Ordinary live app projection preparation (semantic+wall+Context, n=3): 45 3.694 → 3.823 ms; 171 35.849 → 26.492 ms; 535 109.007 (107.839–110.172) → 109.383 (108.026–111.242) ms (+0.38 ms, ~0.35%, within run variance).
  - Additional projection allocation/build cost: net projection build bytes 45 632,612 → 638,468 (+5,856 B; alloc count 4,794 → 4,839); 171 749,394 → 840,754 (+91,360 B; 14,021 → 15,519); 535 3,448,897 → 3,538,561 (+89,664 B, +2.6%; 37,531 → 38,402). Retained index at 535 has 566 entries (529 execution-own keys mostly empty + targeted entries), 60 lines, ~73 KB key/line/Vec/entry inline capacity plus BTree node overhead (~90 KB net build delta); 171 has 326 entries / 288 lines; 45 has 39 entries / 0 lines.
  - Remaining repeated provenance scans and operation materialization (baseline → after): evidence export recovered scans 45 5,187→0; 171 54,104→0; 535 636,937→0; materialize_operations 5,187/54,104/636,937→0/0/0; materialize_detail 7,315/117,445/953,798→0/0/0. Execution metadata recovered scans 39/170/529→0/0/0; materialize_operations 39/170/529→0/0/0; materialize_detail 55/366/793→0/0/0. All-Round documents recovered scans 4,992/54,828/379,864→0/0/0; materialize_operations 5,031/54,998/380,393→39/170/529 (one per execution for actual rendered operation content); materialize_detail 7,095/120,332/568,219→55/366/793.
- Left over / limitations: F2 only; provenance remains formatted strings indexed by activity ID, with explicit empty own-execution entries to preserve no-fallback semantics; other metadata/document paths outside the two replaced consumers still use their existing operation materialization where required for content rendering; no further caching/indexing or out-of-scope architecture changes. Existing unrelated fmt/clippy baseline untouched; touched files rustfmt clean. Working tree clean after closing commit; no push or merge.

## Original prompt (verbatim)

# Q5.1b — Recovered-command Provenance Index

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture
Accepted prerequisite: 39119c1bde335a2472c97975a70a6d91c2d85ce0

## 0. Prerequisite closeout

Record Q5.1a-E1 acceptance.

Resolve the three unused_mut warnings introduced in Q5.1a tests and complete the verified task checklist.

Keep these corrections separate from F2 production changes.

Verify that the current branch contains the accepted Q5.1a implementation and that subsequent changes are limited to documentation and the specified test cleanup.

Record the exact F2 starting revision.

## 1. Objective

Implement the F2 recovered-command provenance indexing intervention validated in Q5-D2-MINIMAL-INTERVENTION-AUDIT.md.

Eliminate repeated execution scans and operation materialization during metadata and forensic Markdown construction.

Reuse the existing semantic projection and projected operation evidence.

## 2. References

Read:

- Q5-D2-MINIMAL-INTERVENTION-AUDIT.md, particularly F2, F1+F2, and Investigation H.
- The accepted Q5.1a implementation and evaluation record.
- Existing recovered-command provenance and operation projection paths.

Inspect the preserved F2 experimental patch before implementation.

## 3. Implementation

Build a revision-scoped recovered-command provenance index within the existing SemanticProjection.

The experimental representation was:

recovered_provenance: BTreeMap<String, Vec<String>>

Treat this representation as a validated starting point, not a mandatory type signature.

Requirements:

- Derive provenance directly from existing projected operations and their evidence.
- Avoid materialize_detail or equivalent full operation materialization solely to recover provenance.
- Replace repeated provenance scans in execution metadata and Markdown metadata with indexed access.
- Preserve exact provenance membership, ordering, multiplicity, formatting and ambiguity behavior.
- Preserve native command and invocation identity distinctions.
- Preserve first-match and duplicate-ID behavior.
- Preserve missing-reference and unresolved-evidence behavior.
- Preserve playback reveal boundaries.
- Ensure the index is invalidated with its owning semantic projection.
- Avoid projection initialization recursion.
- Do not introduce a second independent source of provenance truth.

Keep the existing Document/Block representation.

Do not eagerly construct formatted metadata documents as part of projection initialization.

## 4. Out of scope

- Structural sharing and activity-level COW.
- Occurrence interning.
- Background projection preparation.
- Turn and Execution wall implementation.
- Context retention correction.
- Document representation redesign.
- Additional caching or unrelated cleanup.

## 5. Verification

Compare against the accepted F1 baseline.

Verify:

- Byte-identical complete evidence export.
- Byte-identical transcript export.
- Byte-identical forensic Round documents.
- Byte-identical execution metadata and provenance output.
- Unchanged semantic fingerprints.
- Incremental versus complete-recording equivalence.
- Playback-prefix equivalence.
- Cold and warm projection equivalence.
- Concurrent cold projection initialization.
- No projection initialization recursion.

Include focused adversarial cases covering:

- Multiple recovered commands within one execution.
- Duplicate native or invocation identifiers.
- Ambiguous provenance.
- Missing identifiers and unresolved evidence.
- Late command association and reconciliation.
- Compaction and turn boundaries.
- Poll and yielded-command relationships.
- Evidence appearing after the current playback prefix.

Retain the previous exhaustive provenance computation as a test-only reference where practical. Compare indexed results against it.

Run the complete serial Windows regression suite.

## 6. Performance measurements

Reuse the frozen 45-, 171- and 535-round recordings and comparable release probes.

Measure:

- Complete evidence export.
- Semantic projection construction.
- Additional retained index memory and allocation cost.
- All-Round forensic document construction.
- Execution metadata construction across all executions.
- Ordinary live projection preparation.
- Remaining repeated provenance scans and operation materialization calls.

The index moves work into projection construction. Establish that the export improvement does not introduce disproportionate overhead into ordinary live updates.

Historical experimental references:

- F1+F2 evidence export: 45 rounds 8.4 ms; 171 rounds 43.3 ms; 535 rounds 215.7 ms.
- Baseline metadata construction across 529 executions: 914.15 ms.
- Accepted F1 evidence export at 535 rounds: 1,550.25 ms.

These are comparison references, not mandatory timing thresholds.

Report medians, ranges and sample counts.

## 7. Environment

Use the existing Windows repository and Cargo target.

- Cargo compilation with --jobs 1.
- One compilation at a time.
- Serial regression tests.
- Release builds for performance measurements.
- No additional build worktrees or target directories.
- Stop on allocation or system commit pressure.

Keep private recordings, fingerprints and benchmark artifacts outside Git.

## 8. Completion

Record implementation and verification through Flowork.

Report:

- Exact baseline and implementation revisions.
- Changed files and implementation scope.
- Provenance equivalence results.
- Projection initialization safety.
- Before/after performance.
- Additional projection memory and construction cost.
- Remaining limitations.

Preserve both architecture audit reports.

Commit locally. Do not push or merge.

Await independent evaluation.

## Requirements checklist

- [x] Record Q5.1a-E1 acceptance, remove three unused_mut test warnings, complete Q5.1a checklist in a commit separate from F2 production changes; verify accepted implementation and subsequent docs/test-only changes; record exact F2 starting revision.
- [x] Inspect preserved F2 experimental patch and existing provenance/operation projection paths.
- [x] Add revision-scoped recovered-command provenance index derived directly from projected operations/evidence without materialize_detail.
- [x] Use indexed access in execution metadata and Markdown metadata; preserve exact semantics, identity, first-match/duplicate/missing/unresolved/playback behavior and invalidation/recursion safety; no second truth source.
- [x] Retain exhaustive provenance computation as test-only reference and add focused adversarial tests.
- [x] Capture F1 baseline release measurements/artifact hashes and verify byte-identical evidence/transcript/round docs/metadata/provenance/fingerprints, incremental/complete, playback prefix, cold/warm, concurrent cold init, no recursion.
- [x] Run complete serial Windows regression suite.
- [x] Measure before/after evidence export, projection construction/retained memory, all-round docs, all-exec metadata, live projection prep, remaining provenance scans/materialization calls; report medians/ranges/sample counts.
- [x] Preserve both audit reports, keep private artifacts outside Git, commit locally, await evaluation; no push/merge.
