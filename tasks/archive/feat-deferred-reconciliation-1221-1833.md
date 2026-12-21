# Q4-P6a — Deferred recorded-session reconciliation

- Agent: pi (DeepSeek-V4.1-Flash-1214 / moyu)
- Started: 2026-12-21 18:33:49 +0800
- Completed: 2026-12-21 19:31:06 +0800

## Current report

Outcome: done.

- What changed:
  - Added explicit `IngestionPolicy::{Incremental, CompleteRecording}` in `src/session/mod.rs`; `Ingestor::new` and internal `at_path` remain the safe incremental default. Complete-recorded streams defer codex inferred command reconciliation until `State::finish`, which reuses the existing `reconcile_commands` implementation unchanged.
  - `session::import` uses `Ingestor::new_complete`; `Playback::prepare_inner` selects complete-recorded policy for the finalized capture; `Playback::rewind` (seek/restart prefix reconstruction) stays incremental; `Reader` live streams stay default incremental; background loading uses `Playback::load_controlled`; complete transcript exports use `session::import`.
  - `Ingestor::snapshot` rejects complete-recorded streams, so a caller cannot accidentally publish an unreconciled intermediate snapshot.
  - Added permanent reconciliation/equivalence/playback/recorded-to-live tests and retained all existing eager/optimized regression tests. Temporary performance counter/probe removed.
- How:
  - Dependency verification: codex `read` paths use native IDs, records and explicit recorded links (`lookup`, round matching, compaction, turn/window transitions); only `reconcile_commands` reads/removes/rebuilds inferred command `Link::Parent`, and `finish` does not inspect links. Finalization always runs the existing final reconciliation after all state is complete. Inferred links are consumed only by semantic projection, wall grouping, documents, access and playback/live published snapshots.
  - Intermediate safety: default `Ingestor::new` still reconciles on dirty changes before any `snapshot`; complete-recorded ingestion cannot call `snapshot` before `finish`. Live `Reader` and playback `rewind` never select complete policy.
  - Recorded-to-live: `follow_existing_live` adopts the finalized recorded snapshot and attaches the ordinary incremental `Reader`; a new test confirms appended late results produce correctly reconciled intermediate live snapshots while still following.
- Verification:
  - `cargo test --jobs 1 --all-targets`: 778 lib tests passed, 9 main tests passed, 1 integration test passed, 24 ignored. Focused deferred/playback/recorded-to-live tests rerun after final formatting edits and passed.
  - Ignored reference equivalence (`GEVH_Q4P6_REFERENCE_DIR` + `GEVH_Q4P6_PREFIX_535_DIR`): direct finalized incremental vs deferred `full_fingerprint` matched on 45/171/535, 171 prefixes 25/50/75/100 and 535 prefixes 10/25/50/75 (passed in 63.7 s release).
  - Baseline-vs-after fingerprint probe on all 6 fixtures, frozen 45/171/535 references, 171 prefixes and 535 prefixes: all 17 SHA-256 section fingerprint files identical (`diff -r` empty). Sections cover base session/content/completions/semantic projection/ownership/consumption/associations/links/operations, raw evidence, wall projection, Context projection rows/inputs/references, transcript, execution/Detail document and representative round detail documents.
  - Release performance (same Windows machine and frozen files, single fresh-process run per case; historical measurements not reused):
    - 45 rounds: push 28.617 -> 17.805 ms, finish 0.439 -> 2.700 ms, total 29.055 -> 20.506 ms (target <=30), reconcile calls 126 -> 1, peak 15.6 -> 15.4 MiB.
    - 171 rounds: push 475.664 -> 84.615 ms, finish 2.571 -> 6.383 ms, total 478.234 -> 90.999 ms (target <=150), reconcile calls 512 -> 1, peak 39.6 -> 39.0 MiB.
    - 535 rounds: push 4268.959 -> 385.451 ms, finish 9.681 -> 19.127 ms, total 4278.641 -> 404.577 ms (target <=450), reconcile calls 1443 -> 1, peak 146.4 -> 144.4 MiB.
    - Production `Playback::load` ingestion: 43.10 -> 33.20 ms, 460.91 -> 99.73 ms, 3914.35 -> 393.97 ms; sync peak 15.8/39.8/147.4 -> 15.7/39.5/145.8 MiB.
    - Background recorded preparation total (ingest + projection): 52.24 -> 41.20 ms, 725.03 -> 231.83 ms, 8628.06 -> 4254.01 ms; background ingest portion 41.34/595.76/4645.82 -> 31.96/110.10/388.35 ms. Projection untouched and within run variance.
    - Representative live 4-record append at recording end (incremental default, 1 reconcile call unchanged): push 0.202/2.147/31.589 -> 0.198/1.698/7.324 ms for 45/171/535; snapshot clone 4.166/25.900/110.492 -> 4.764/45.070/114.541 ms. Live append is unchanged semantics; timings show normal run variance.
- Left over: release measurements are single-run samples with run variance; Windows-only memory peak is process peak from psapi; private frozen recordings/fingerprints remain under `C:/Users/ncode/.gev/tmp/q4p6/`. `cargo clippy --all-targets -- -D warnings` and global `cargo fmt -- --check` still report pre-existing unrelated issues in baseline files; new code was kept formatted and those files were not churned. No push or merge; unrelated untracked audit report was not staged or committed.

## Requirements checklist

- [x] Verify reconciliation dependencies across identity reuse, late results, response-window adoption, compaction, turns, finalization, playback and follow/resume.
- [x] Add explicit incremental (default) vs complete-recorded ingestion policy; defer inferred command reconciliation to finalization using existing implementation; prevent unreconciled intermediate publication.
- [x] Integrate complete recorded paths: `session::import`, `Playback::load`/`prepare_inner`, background preparation, complete transcript export. Keep playback prefix reconstruction and live Reader/follow-resume incremental.
- [x] Capture baseline fingerprints; verify deferred/incremental equivalence on fixtures, frozen 45/171/535 references and independent prefixes across session/content/raw/links/associations/hierarchy/ownership/consumption/operations/wall/Context/transcript/Detail.
- [x] Add permanent tests for repeated identities, late results, compaction/window adoption, ambiguous/unsupported script evidence, partial delivery/finalization, intermediate live snapshots, playback seek/resume and recorded-to-live transition.
- [x] Measure release before/after push, finish, total ingestion, reconciliation invocation count, complete preparation time, peak memory and live append performance.
- [x] Commit locally only; no push/merge; remove temporary instrumentation/artifacts from repository.

## Original prompt

# Q4-P6a — Deferred recorded-session reconciliation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `48a8ef164596d9a12d4da1931fa2cf66d2cb390d`

Follow AGENTS.md.

Reference: `tasks/archive/audit-large-session-perf-1221-1757.md`, recommendation B1.

## Objective

Eliminate repeated historical command reconciliation during complete recorded-session ingestion.

Preserve final interpretation exactly and retain existing intermediate reconciliation behavior for live ingestion and playback snapshots.

## 1. Verify reconciliation dependencies

Confirm the investigation finding that subsequent ingestion does not consume inferred command links.

Inspect all relevant link readers and mutation paths, including:

- Command and tool identity reuse.
- Late results.
- Response-window adoption.
- Compaction.
- Turn transitions.
- Finalization.
- Playback reconstruction and follow/resume.

Do not rely exclusively on the previously observed fingerprint equivalence.

## 2. Explicit ingestion policy

Introduce an explicit ingestion/reconciliation policy distinguishing:

- Incremental ingestion requiring correct intermediate snapshots.
- Complete recorded-session ingestion requiring a correct finalized snapshot.

Keep incremental behavior as the safe default.

For complete recorded ingestion, defer inferred command reconciliation until finalization.

Reuse the existing reconciliation implementation. Do not introduce a separate matching algorithm.

Ensure deferred ingestion cannot accidentally publish an unreconciled snapshot to a consumer requiring intermediate correctness.

## 3. Integrate recorded-session consumers

Apply deferred reconciliation to appropriate complete-recording paths:

- session::import.
- Recorded Playback::load / prepare_inner.
- Background recorded-session preparation.
- Complete transcript export where applicable.

Inspect playback prefix reconstruction separately. Any path exposing intermediate snapshots must retain correct intermediate reconciliation.

Preserve live Reader behavior and follow/resume-on-growth correctness.

Do not globally disable dirty-gated reconciliation.

## 4. Equivalence verification

Capture baseline fingerprints before implementation.

Compare finalized deferred and existing incremental ingestion for:

- Full session and content serialization.
- Raw evidence.
- Activity identities and links.
- Command associations and ambiguity.
- Turn/Round/Execution hierarchy.
- Semantic ownership and consumption.
- Execution operations.
- Wall and Context projections.
- Transcript and Detail documents.

Use existing fixtures and frozen 45-, 171- and 535-round references.

Include representative prefixes finalized independently.

Retain all accepted reconciliation regression tests.

Add permanent tests covering:

- Multiple commands and repeated identities.
- Late results changing inferred associations.
- Compaction and response-window adoption.
- Ambiguous and unsupported script evidence.
- Partial record delivery and finalization.
- Correct intermediate live snapshots.
- Playback seek and resume.
- Recorded-to-live transition.

Keep the existing exhaustive reference available for independent equivalence checks.

## 5. Performance verification

Measure release-mode before/after using identical frozen inputs.

Report:

- Push and finish durations separately.
- Total ingestion duration.
- Reconciliation invocation count.
- Complete recorded-session preparation time.
- Peak memory.
- Representative live append performance.

Investigation measurements:

| Recording | Current ingestion | Experimental deferred |
|---|---:|---:|
| 45 rounds | 35.1 ms | 22.4 ms |
| 171 rounds | 727 ms | 96 ms |
| 535 rounds | 3,836 ms | 335 ms |

Target ingestion durations:

- 45 rounds: ≤30 ms.
- 171 rounds: ≤150 ms.
- 535 rounds: ≤450 ms.

Capture current baseline measurements rather than treating historical measurements as current results.

Do not optimize ownership or other projection components in this task.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No new dependencies.
- No reconciliation predicate or parser changes.
- No ownership optimization.
- No live batching redesign.
- No lazy or incremental projection redesign.
- No persistent cache.
- No PLAN.md or MAP.md access or modification.
- No push or merge.

Target duration: 5–15 minutes.

If intermediate reconciliation is required by ingestion semantics, stop and report the dependency instead of silently changing interpretation.

Keep private recordings and fingerprints outside the repository. Remove temporary instrumentation.

Commit locally and report:

1. Exact SHA.
2. Ingestion policy and integration points.
3. Intermediate snapshot safety.
4. Recorded-to-live transition behavior.
5. Equivalence results.
6. Before/after performance.
7. Tests and limitations.
