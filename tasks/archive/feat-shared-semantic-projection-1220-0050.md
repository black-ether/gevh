# feat-shared-semantic-projection-1220-0050

- Agent: Pi coding assistant
- Started: 2026-12-20 00:50:55 +0800
- Completed: 2026-12-20 01:25:20 +0800

## Report

- Outcome: done.
- Baseline SHA: `e23f6309da6e0f47efe8d06e4be8ea6397704b80`.
- Implementation SHA: closing local commit containing this task record (reported in the final reply).
- What changed:
  - Added `src/session/projection.rs`: owned, presentation-independent semantic projection stored lazily in each `Session` snapshot via `OnceLock` (`ProjectionCell`). It precomputes turn/round/execution membership, ownership and association (definitive, standalone, unassociated, ambiguous), commands per execution, structured operations/results, process/session/cell lifecycles and poll links, operation/execution status, counts, usage summaries, final answers and turn requests/steering.
  - `src/session/operations.rs`: added owned projected operation/result/wrapper data with stable activity indexes and result/raw-content locators (no raw recording payload duplication). Helper/store state is threaded forward once by source-line groups rather than replaying prior scripts per execution. Lifecycle correlation runs on projected operations with indexed activity references, then fills projected statuses/exit codes/poll links. Public resource views materialize from the projection; old on-demand analysis/lifecycle path removed.
  - `src/session/model.rs`, `src/session/mod.rs`: `Session` owns the projection cell; `Clone` creates an empty cell so new snapshot revisions cannot inherit stale state; `Ingestor` invalidates the cell on each record mutation and on `finish`; serialization skips the cache.
  - `src/session/hierarchy.rs`, `src/session/access.rs`: all resource accessors use projection data/indexes (no repeated ownership/lifecycle/history scans). Round/turn/execution/activity resources carry stable session activity indexes; public APIs unchanged.
  - `src/session/semantic.rs`: crate-private direct activity projection helper avoids `resolve` scans in semantic resource construction.
  - `src/session/hierarchy/tests.rs`: added `semantic_projection_is_shared_invalidated_and_session_local` covering repeated access without reconstruction, late completion/snapshot replacement isolation and independent concurrent sessions; existing prefix/backward-seek/adversarial tests cover offline/incremental/forward/backward equivalence.
- Ownership and invalidation model:
  - Owner is the installed `Session` snapshot revision itself. The projection is built lazily once per revision on first semantic access (`OnceLock`), shared by every `SessionAccess`/resource consumer of that revision, and has no global or path-keyed cache.
  - `Session::clone` resets the cell, so a new installed snapshot (live publish, playback finish, static replacement, test mutation) builds its own projection. `Ingestor` mutation invalidates the cell before the next access; playback backward seek rewinds to a fresh `Ingestor`; independent sessions have independent cells. No incremental mutation was needed.
- Complexity:
  - Construction: one pass over activities/order plus one chronological helper/store pass over exec scripts, native-command matching, lifecycle event sort and status fill. Benchmark construction scales near-linearly (release: 39→0.93 ms, 76→1.02 ms, 151→1.83 ms, 301→4.08 ms, 1000→18.73 ms; includes first semantic access).
  - Access: execution status O(1) after projection; operation access O(operations in that execution) with no history scan; ownership/round/execution membership O(1)/indexed; round/turn traversal O(children); full fingerprint O(activities + operations + output records) after construction. All-status changed from cubic to O(N) total traversal; operations×4 no longer replays prior scripts; full fingerprint no longer triggers recursive history reconstruction.
- Benchmark methodology and environment:
  - Windows environment, `rustc 1.100.0`, `cargo 1.100.0`, release profile. Hana's probe was not available in the repository, so an equivalent deterministic probe was built outside production code (temporary `examples/scaling_probe.rs`, removed before commit) using the public `Ingestor`/`Session` APIs and a counting global allocator for live heap.
  - Workload: N total model-issued executions alternating yielded Code Mode command executions (`text(await tools.exec_command({cmd:"echo command k",yield_time_ms:1000}))`, result chunk with `session_id`, no native row before poll) and poll executions (`text(await tools.write_stdin({session_id:k,chars:""}))`, result chunk `exit_code:0`), plus one user request and deterministic timestamps. This is a new synthetic baseline, not Hana's original measurements.
  - Measured phases after ingesting the session: first semantic use (projection construction), all execution `status()`, operations ×4 accessor passes, round executions/owned traversal, and full structured resource fingerprint.
- Before/after benchmark (release, milliseconds; single measured run per size):
  - 39: all-status 108.62→<0.01; ops×4 24.34→0.30; rounds 0.06→0.01; fingerprint 806.94→1.47; construction N/A→0.93.
  - 76: all-status 860.11→<0.01; ops×4 82.66→0.56; rounds 0.06→<0.01; fingerprint 5054.54→1.91; construction N/A→1.02.
  - 151: all-status 4568.88→<0.01; ops×4 286.33→1.16; rounds 0.13→<0.01; fingerprint 43053.71→2.90; construction N/A→1.83.
  - 301: all-status 43617.13→<0.01; ops×4 1093.09→2.57; rounds 0.16→<0.01; fingerprint 373881.11→5.54; construction N/A→4.08.
  - 1000 (after only): all-status 0.01; ops×4 18.33; rounds <0.01; fingerprint 24.36; construction 18.73. (Timings exhibit normal single-run scheduling jitter.)
- Memory (live heap from counting allocator, approximate; excludes allocator metadata/fragmentation and thread stacks):
  - Session heap baseline/after: 39 448.2→548.6 KB (+100.4 KB); 76 873.9→1067.8 KB (+193.9 KB); 151 1731.8→2115.0 KB (+383.2 KB); 301 3448.8→4210.5 KB (+761.7 KB); 1000 11080.5→13507.4 KB (+2426.9 KB, ~22% over session heap). Peak includes temporary view/fingerprint allocations.
- Semantic equivalence:
  - Complete structured fingerprint comparison via the probe was byte-identical before/after at 39, 76, 151 and 301 executions. It covers turns, rounds, execution/activity identities and ordering, operations/results/unresolved evidence, lifecycle/poll relationships, status/timing/usage, final answers, steering, unsupported fields, ownership and unassociated/ambiguous sets.
  - C1/C2 adversarial fixtures all pass unchanged. Private-reference hierarchy test passed with exact counts: 4 turns, 45 rounds, 39 executions, 41 associated commands, 5 yielded commands, 5 polls with originating execution references, 4 final answers, zero unassociated/ambiguous. Existing offline/incremental/forward/backward-prefix and playback-seek tests pass.
- Verification:
  - `cargo fmt --all -- --check`: passed.
  - Focused `cargo test --offline --lib session:: -- --test-threads=4`: 134 passed, 4 ignored.
  - Private-reference `session::hierarchy::tests::private_reference_hierarchy_coverage` (`GEVH_REFERENCE` set): passed.
  - `cargo test --all-targets -- --test-threads=4`: lib 648 passed / 14 ignored; main 9 passed; duration_terminal 1 passed; 0 failed.
  - `cargo clippy --all-targets`: exit 0; only pre-existing warnings remain (`src/session/codex.rs:273,684`, `src/app/shell_identity_tests.rs:145,151`, `src/session/group.rs:1422`, `src/app/round_normalization_tests.rs:873`).
- Left over / limitations:
  - No public API changes; no recording-format, wall/Detail/export, dependency, documentation, `PLAN.md` or `MAP.md` changes.
  - Remaining bottlenecks: ingestion/JSON parsing dominates synthetic 1000-execution session construction (~0.4 s) and is outside semantic projection; `operations()` still materializes fresh view structs per call with owned argument/result clones (linear in that execution's operations, allocation-bound); `group::activity_ownership` candidate matching can become superlinear in workloads with many competing history inputs; lifecycle events sort O(P log P). Memory overhead is owned structured operation data plus the activity-ID index map.
  - Private recording used only locally via `GEVH_REFERENCE`; no private data committed. No push or merge.


## Requirements

- [x] Measure C2 baseline at 39, 76, 151, 301 executions (all status, repeated accessors, round traversal, fingerprint, snapshot/projection construction).
- [x] Introduce owned presentation-independent semantic projection associated with Session snapshot revision.
- [x] Compute/reuse membership, ownership, operations/results, helper/store interpretation, lifecycles/polls, statuses, counts/usage/final answers.
- [x] Indexed chronology for process lifecycle; stable native identities/indexes.
- [x] Preserve evidence provenance and all C1/C2 association rules.
- [x] One projection per installed snapshot revision; shared by consumers; no stale/future/global contamination.
- [x] Preserve public resource APIs where practical; report changes.
- [x] Repeat benchmark including ~1,000 executions; separate construction/access; memory overhead; no machine-specific timing assertions.
- [x] Semantic equivalence with private reference and C1/C2 fixtures incl. offline/incremental/forward/backward-prefix.
- [x] Regression tests: snapshot replacement, late completion, backward seeking, repeated access, independent concurrent sessions.
- [x] Verify fmt, focused session tests, private reference, full tests, clippy; release measurements.
- [x] Report deliverables and remaining bottlenecks.

## Original prompt

# Q4.1c-C3 — Shared semantic projection and resource access performance

Repository: 
C:\Users\ncode\scripts\gevh
Branch: `q3-terminal-recording`
Baseline: `e23f6309da6e0f47efe8d06e4be8ea6397704b80`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Read Hana's Q4.1-EVL-EVALUATION.md, particularly B6. Preserve all C1 and C2 semantic corrections.
"C:\Users\ncode\Downloads\Q4.1-EVL-EVALUATION.md"

## Objective

Eliminate repeated history reconstruction and superlinear resource access by introducing a shared, presentation-independent semantic projection.

The projection must support the existing resource APIs and future Round, Turn, Execution and Markdown export consumers.

## 1. Measure the current baseline

Before modifying production code, reproduce Hana's scaling benchmark at the current C2 revision.

Measure release-build performance at 39, 76, 151 and 301 executions, using the same workload characteristics as Hana's benchmark, including yielded commands and polls.

Measure:

- All execution status access.
- Repeated operation accessor calls.
- Round execution and ownership traversal.
- Full resource fingerprint.
- Snapshot/projection construction where applicable.

Record the benchmark environment and methodology.

Reuse Hana's probe where available. If unavailable, construct an equivalent deterministic workload and clearly distinguish the new baseline from Hana's original measurements.

## 2. Shared projection architecture

Introduce an owned semantic projection associated with a specific Session snapshot revision.

Compute and reuse:

- Turn, round and execution membership.
- Definitive, standalone, unassociated and ambiguous ownership.
- Structured operations and unresolved results.
- Chronological helper/store interpretation.
- Process/session/cell lifecycles and poll relationships.
- Operation and execution status.
- Frequently accessed counts, usage summaries and final-answer relationships.

Thread helper/store state forward through the recording once rather than replaying prior scripts independently for every execution.

Resolve process lifecycle relationships through indexed chronological evidence rather than recursively extracting other executions.

Use stable native identities and indexes into existing session data. Avoid duplicating raw recording payloads or creating self-referential Rust structures.

Preserve evidence provenance and all C1/C2 conservative association rules.

## 3. Ownership and invalidation

Inspect the existing Session snapshot, Workspace reproject and resource-access boundaries before selecting the projection owner.

Requirements:

- One semantic projection construction per installed snapshot revision when semantic access is needed.
- All consumers of that revision share the same computed relationships.
- Repeated resource access does not reconstruct the projection.
- No presentation-specific semantic cache.
- No global mutable cache or source-path-only cache identity.
- New snapshots cannot reuse stale relationships.
- Backward seeking cannot retain future evidence.
- Independent sessions cannot contaminate each other's projection state.

Preserve the existing public resource APIs wherever practical. Report any necessary API changes.

Do not introduce incremental projection mutation unless measurements demonstrate that snapshot-level reconstruction is insufficient.

## 4. Performance acceptance

Repeat the baseline benchmark after implementation.

Separate projection construction cost from repeated accessor cost. Do not conceal expensive construction by moving it outside the measured workload.

Demonstrate:

- Elimination of cubic all-status scaling.
- No repeated full-history scan for ordinary execution, operation, ownership or status access.
- Near-linear total traversal cost for the benchmark workload.
- Substantial improvement at 301 executions.
- Stable repeated access without reconstruction.

Extend the benchmark to approximately 1,000 executions to identify remaining scaling limitations.

Measure projection construction time, repeated access time and additional memory cost. Report approximate memory measurements with methodology and limitations.

Do not impose machine-specific timing assertions in ordinary regression tests.

## 5. Semantic equivalence

Compare the complete structured resource fingerprint before and after the change.

Verify identical:

- Turn, round, execution and activity identities.
- Membership and ordering.
- Structured operation content and unresolved evidence.
- Lifecycle and poll relationships.
- Status, timing and usage.
- Final answers and steering.
- Unsupported argument handling.
- Ambiguous and unassociated ownership.

Use the private reference and C1/C2 adversarial fixtures.

Private-reference requirements remain:

- 4 turns.
- 45 rounds.
- 39 executions.
- 41 associated commands.
- 5 yielded commands.
- 5 polls with originating execution references.
- 4 final answers.
- Zero unassociated or ambiguous activities.

Verify offline, incremental, forward and backward-prefix equivalence.

Include regression coverage for snapshot replacement, late completion, backward seeking, repeated access and independent concurrent sessions.

## 6. Verification

Run:

- cargo fmt --all -- --check
- Focused session tests
- Private-reference hierarchy test
- cargo test --all-targets -- --test-threads=4
- cargo clippy --all-targets

Run performance measurements in release mode.

Report pre-existing warnings and unrelated failures separately.

## Constraints

- No wall, Detail, export or other presentation changes.
- No recording-format changes.
- No new dependencies.
- No unrelated optimization or refactoring.
- No permanent documentation changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recording data.
- Commit locally; do not push or merge.

## Deliverable

Report:

1. Exact baseline and implementation SHA.
2. Projection ownership and invalidation model.
3. Construction and resource-access complexity.
4. Before/after benchmark table.
5. Memory overhead.
6. Semantic equivalence evidence.
7. Remaining performance bottlenecks.
8. Test results and limitations.

Stop after C3. Independent evaluation follows.
