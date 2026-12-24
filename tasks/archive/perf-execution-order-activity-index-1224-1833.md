# perf — Execution-order and Activity Index Reuse

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-24 18:33:31 +0800
- Completed: 2026-12-24 19:02:28 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Baseline: `11b4e0d51fa3ebe92d2b4504c3916792ca8d383a`
- Implementation revision: this closing commit on `q5-architecture`
- Acceptance: Q5.1a-E1 accepted (accepted prerequisite `39119c1bde335a2472c97975a70a6d91c2d85ce0`). Follow-up closeout removed three unused `mut` bindings in Q5.1a tests and completed this checklist; no production behavior changed in the closeout.

## Report

- Outcome: done — F1 execution-order and activity-index reuse implemented locally; not pushed or merged.
- What changed:
  - Added internal `Session::resolved()` using the existing revision-scoped `SemanticProjection.activity_by_id` index while leaving public `Session::resolve()` and canonical projection construction untouched.
  - Document (`src/session/document.rs`), execution metadata/detail (`src/execution.rs`) and Markdown relationship/lookup (`src/session/markdown.rs`) paths now reuse `SemanticProjection.execution_order` and `resolved()` instead of rebuilding/sorting `execution_order()` or linearly resolving activities.
  - Preserved source-order round numbering in `execution::metadata`; only the execution-order `reference()` numbering now reads projection order. Added focused cold-projection, duplicate-ID and missing-ID regression tests in `src/session/tests.rs`.
  - No F2 provenance indexing, ownership/structural-sharing, document representation, `ContextOccurrence::prior()`, Turn/Execution wall, projection scheduling, dependency, or unrelated changes.
- How:
  - Inspected the preserved F1/F12 experimental source against baseline `11b4e0d`, retained uncached `execution_order()` in `projection::build`, avoided changing projection-build `resolve()` call sites (notably `group`/`operations`) to prevent OnceLock initialization recursion, and reused the existing indexes without adding a duplicate index.
  - Baseline and post-change release probes used the same frozen recordings, warmed projection and measured `Session::markdown().execution()` (3 reps) while checking evidence/transcript/round-document hashes and temporary test-only `execution_order()` call counters; temporary probe and counters were removed before final build/tests.
- Verification:
  - Frozen recordings unchanged: 45 `7659aca5...deb278`, 171 `2a30a039...d189df`, 535 `4292ccb6...a1c60c`.
  - Evidence export byte-identical (`cmp` for all three, SHA-256 `fdfdb89d...7e0b7107`, `2c4ff104...827e5a9`, `2f5541a1...7acbc8a6`), transcript byte-identical (`cmp`, SHA-256 `978da890...62d434a`, `41c35e36...582bf58d`, `8f8fad5a...1a44ca`), and all per-round forensic document manifests byte-identical (45/171/535 counts; cumulative bytes 10,547,974 / 121,716,638 / 402,134,199; manifests `cmp` identical).
  - Q4P6 full semantic fingerprints and Q4 semantic fingerprints (fixtures, references, prefixes) identical to baseline captured immediately before edits (`diff -ru` clean).
  - Incremental vs complete-recording equivalence passed on references/prefixes (`q4p6_deferred_matches_incremental_on_references`, 29.15s).
  - Focused tests: new duplicate/missing-ID test 1 passed; cold document/Markdown/execution-metadata no-recursion test 1 passed; playback filter 46 passed / 3 ignored; duplicate filter 18 passed.
  - Complete serial Windows regression suite: `cargo test --all-targets --jobs 1 -- --test-threads=1` passed — lib 1023 passed / 0 failed / 24 ignored; bench 0; main 10 passed; inspect 0; `duration_terminal` 1 passed.
  - `cargo build --release --jobs 1` passed after cleanup; `git diff --check` clean; touched files have no rustfmt diff (repository has pre-existing unrelated fmt diffs and was not reformatted).
- Performance (release, comparable warmed-projection probe; 3-rep medians):
  - Evidence export 45: 36.40 → 25.41 ms; 171: 370.44 → 137.77 ms; 535: 5,074.01 → 1,550.25 ms (range 1,296.07–1,641.08 ms; Q5-D2 reference 5,121.0 → 1,379.9 ms, variance only).
  - Measured evidence-path `Session::execution_order()` calls: 45 216 → 0; 171 739 → 0; 535 2,270 → 0. Canonical projection build still calls it once when a projection is created, as required.
  - Remaining production direct `execution_order()` call: only `session/projection.rs` canonical projection build (`model.rs` retains public definition); `group.rs` calls are test-only reference algorithms. Remaining `Session::resolve()` production paths outside the targeted document/execution/Markdown paths (hierarchy/semantic/group/operations/app/context/ui) retain public linear behavior; no duplicate index introduced.
- Left over / limitations: F1 only; F2 provenance scans still dominate remaining evidence time and were explicitly out of scope. Existing unrelated repository fmt/clippy baseline not cleaned. Scratch verification artifacts/logs/fingerprints retained outside Git at `C:/Users/ncode/scripts/scratch/gevh/q5.1a/` (~60 MB), including private fingerprints/recordings-derived outputs. Audit reports `Q5-D-ARCHITECTURE-AUDIT.md` and `tasks/archive/Q5-D2-MINIMAL-INTERVENTION-AUDIT.md` remain untracked and were not committed or relocated. No push or merge.

## Original prompt (verbatim)

# Q5.1a — Execution-order and Activity Index Reuse

Follow Flowork.

Repository: black-ether/gevh
Branch: q5-architecture
Baseline: 11b4e0d51fa3ebe92d2b4504c3916792ca8d383a

## Objective

Implement the F1 intervention validated in Q5-D2-MINIMAL-INTERVENTION-AUDIT.md.

Eliminate repeated execution-order sorting, timestamp parsing and linear activity resolution in document and metadata construction by reusing existing revision-scoped projection indexes.

This is a targeted optimization, not an architectural redesign.

## Reference

Read the F1 experiment, cost attribution and verification findings in:

tasks/archive/Q5-D2-MINIMAL-INTERVENTION-AUDIT.md

Reuse the preserved experimental patch where appropriate, after inspecting its correctness against the current source.

## Implementation

- Replace repeated execution_order() construction in document and Markdown relationship paths with the equivalent existing projection order.
- Reuse the existing activity index in relevant document, execution and Markdown lookup paths.
- Preserve ordering, duplicate-ID resolution, missing-reference behavior and playback reveal boundaries.
- Preserve public API behavior where applicable.
- Avoid introducing duplicate indexes or compatibility abstractions.
- Retain uncached execution-order construction where required to build the canonical projection itself.
- Check for projection initialization recursion before replacing any lookup.

## Out of scope

- F2 recovered-command provenance indexing.
- Session ownership and structural sharing.
- Document/Block representation changes.
- ContextOccurrence::prior() correction.
- Turn and Execution wall implementation.
- Background projection preparation.
- Unrelated cleanup.

## Verification

Compare baseline and implementation using the frozen 45-, 171- and 535-round recordings.

Verify:

- Byte-identical complete evidence export.
- Byte-identical transcript and forensic Round documents.
- Unchanged execution ordering and activity resolution.
- Unchanged semantic fingerprints.
- Incremental and complete-recording equivalence.
- Playback-prefix behavior.
- Duplicate-ID and missing-reference edge cases.
- No projection initialization recursion.

Measure evidence export before and after using comparable release probes.

The Q5-D2 experimental reference at 535 rounds was:

- Evidence export: 5,121.0 → 1,379.9 ms.
- Repeated execution_order() calls in the measured evidence-export path: 2,270 → 0.

These are reference measurements, not mandatory timing thresholds.

Report remaining repeated calls and their purpose.

Run appropriate focused tests and the complete serial Windows regression suite.

Use the existing Cargo target, --jobs 1, one compilation at a time, and release builds for performance measurements. Do not create additional build worktrees or target directories.

## Completion

Record the implementation and verification through Flowork.

Keep private recordings, fingerprints and large benchmark artifacts outside Git.

Preserve both architecture audit reports. Do not include their archival or relocation in the production optimization commit.

Commit locally and report the exact implementation revision, verification results, performance measurements, changed files and remaining limitations.

Do not push or merge.

Await independent evaluation.

## Requirements checklist

- [x] Inspect preserved F1 patch and current source; preserve audit reports.
- [x] Inject reusable execution-order/activity lookup in document, execution and Markdown paths; retain canonical projection build order; verify no projection-init recursion.
- [x] Preserve ordering, duplicate-ID/missing-reference behavior, public API and playback reveal boundaries.
- [x] Capture baseline release evidence-export measurements and frozen recording hashes before production edits.
- [x] Verify byte-identical evidence/transcript/round documents, unchanged ordering/activity/fingerprints, incremental vs complete equivalence, playback prefixes, edge cases and no recursion.
- [x] Run focused tests and complete serial Windows regression suite.
- [x] Measure comparable post-change evidence export and report remaining repeated calls.
- [x] Commit implementation and record locally without audit-report archival/relocation; no push/merge.
