# Q4.1c-C2 — Process lifecycle and hierarchy ownership

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-20T00:14:48+08:00
- Completed: 2026-12-20T00:35:51+08:00
- Repository: black-ether/gevh
- Branch: q3-terminal-recording
- Baseline SHA: 276760664d92bb16c332f1d5673eaee13d3afef6 (committed Q4.1c-C1 revision)

## Report

- Outcome: done.
- What changed:
  - `src/session/operations.rs`: chronology-aware process/session lifecycle correlation; native exit/duration remain authoritative; duplicate/late polls cannot rewrite a completed lifecycle; wait/cell links resolve where unique and stay unresolved/ambiguous otherwise; `yielded_session_id()` returns only actual yielded evidence; parsed-only operations are distinct from executed operations; execution status aggregates all relevant operation types; evidence-based operation identity/source line; poll references expose originating execution/command.
  - `src/session/hierarchy.rs`, `src/session/group.rs`: explicit turn/round/execution ownership; turn-owned standalone activities (FileChange, Child, Compaction, unsampled steering) and round-owned standalone activities; cross-turn links rejected; ambiguity excluded from definitive ownership and kept separate from unassociated; cross-turn initial-request fallback blocked; late/contradictory turn status handled conservatively; shared final-answer, interleaved round-child, turn-count and ownership accessors added.
  - `src/session/mod.rs`: exported new public accessor types. Only source/tests and this task record changed; no UI, Detail, wall, export, recording-format, dependency, PLAN.md or MAP.md changes.
- Ownership rules:
  - Turn ownership comes from the explicit native activity turn, or an unambiguous round owner whose turn is known; contradictory cross-turn links or ownership claims mark the activity ambiguous, not definitively owned.
  - Round ownership comes from group input/output ownership, an unambiguous same-turn round link, or a command's unambiguous same-turn execution chain. Turn membership alone never invents round membership.
  - Ambiguous activities are excluded from definitive turn/round/execution/member collections and from unassociated; the three collections partition activities. Native identities/evidence are preserved.
  - Turn/round initial-request fallback ignores occurrences claimed by another turn's user activity; ambiguous duplicate input claims stay ambiguous.
- Lifecycle association rules:
  - Yields, polls and native completions are ordered by source line, invocation order and operation index. Each yielded session/process ID or unique invocation cell ID starts a lifecycle associated with its originating command and invocation.
  - Polls bind only to the unique active lifecycle for their session/cell identity since their chronological position; no active target resolves only to a unique completed lifecycle without rewriting it. Multiple candidates are ambiguous; unknown IDs remain unresolved.
  - Poll terminal evidence completes the resolved lifecycle only if not already completed; later duplicate polls never overwrite earlier completion. Native terminal evidence is authoritative for exit/status/duration. Wait/cell links resolve only when the invocation has unique cell evidence.
- New/changed accessors:
  - `CommandOperation::{yielded_session_id, has_execution_evidence, is_parsed_only}`; `PollOperation::{referenced_execution, referenced_execution_id, originating_execution, status, reference_ambiguous, has_execution_evidence}`; `ExecutionOperation::{identity, invocation_id, source_line, native_activity_id, has_execution_evidence, is_parsed_only}`; `OperationIdentity`.
  - `TurnResource::{activities, standalone_activities, counts, round_count, execution_count, command_count, final_answers, final_answer}`; `TurnCounts`; `FinalAnswer`; `RoundResource::{standalone_activities, final_answers, final_answer, children}`; `RoundChild`; `ActivityResource::{owner_turn_id, owner_turn}`.
- Verification:
  - Reproduced B4/B5/O1/O2/O6/O8/O9 with new regression tests in `src/session/hierarchy/tests.rs`: reused session/process IDs across successive lifecycles; duplicate/late/ambiguous polls; wait/cell relationships; FileChange/Child/Compaction and unsampled steering; contradictory cross-turn links; cross-turn initial-request leakage; late context and contradictory turn status; mixed-operation execution status; parsed-but-unconfirmed commands; final answers, interleaved children, counts, poll execution references and operation identity.
  - Incremental/offline/backward-prefix equivalence covered by existing tests plus new combined lifecycle/hierarchy prefix test; all passed.
  - `cargo fmt --all -- --check`: passed.
  - Focused `cargo test --lib --offline session:: -- --test-threads=4`: 133 passed, 0 failed, 4 ignored.
  - Private-reference hierarchy test (`GEVH_REFERENCE` set): passed; preserved 4 turns, 45 rounds, 39 executions, 41 associated commands, 0 unassociated/ambiguous, 5 yielded-session commands, 5 polls with originating executions, 4 final answers, and established operation counts.
  - Full suite `cargo test --offline --all-targets -- --test-threads=4`: 647 library passed / 14 ignored, 9 main passed, 1 duration_terminal passed; 0 failed.
  - Clippy (`cargo clippy --offline --all-targets`) exits 0 with only pre-existing warnings: `src/session/codex.rs:273,684`, `src/app/shell_identity_tests.rs:145,151`, `src/session/group.rs:1422` (existing helper), `src/app/round_normalization_tests.rs:873`. No new warnings.
- Left over:
  - No shared projection/cache was added (B6 intentionally deferred to C3); lifecycle correlation is derived on demand.
  - Lifecycle correlation follows recorded chronology; genuinely overlapping same-ID lifecycles and multi-command invocation cell IDs stay ambiguous/unresolved rather than guessed.
  - Only the hierarchy private-reference test was rerun; other ignored private suites were outside this task's verification.
  - Commit SHA: closing local commit containing this task record (reported in final reply); no push or merge.

## Original prompt

# Q4.1c-C2 — Process lifecycle and hierarchy ownership

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: committed Q4.1c-C1 revision. Verify and report the exact SHA before starting.

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Read Hana's Q4.1-EVL-EVALUATION.md.
"C:\Users\ncode\Downloads\Q4.1-EVL-EVALUATION.md"

Address B4, B5 and observations O1, O2, O6, O8 and O9. Preserve C1 corrections.

## 1. Process lifecycle correlation — B4

Replace unbounded process/session ID matching with chronology-aware lifecycle association.

- Distinguish successive lifecycles reusing the same process or session ID.
- Associate polls only with the correct originating command and execution.
- Prevent earlier completion evidence from completing a later process.
- Prevent later polls from rewriting an earlier completed lifecycle.
- Preserve running status until relevant completion evidence arrives.
- Support wait/cell relationships where evidence permits.
- Preserve unresolved or ambiguous relationships rather than guessing.

Native exit codes and durations remain authoritative.

## 2. Hierarchy membership — B5

Establish explicit ownership at the session, turn, round and execution levels.

- Expose turn-owned standalone activities, including FileChange, Child, Compaction and unsampled steering.
- Expose round-owned standalone activities where sufficient evidence exists.
- Do not invent round membership merely because an activity belongs to a turn.
- Ensure known turn members are not incorrectly classified as unassociated.
- Reject contradictory cross-turn relationships.
- Prevent ambiguous ownership from simultaneously appearing as definitive ownership.
- Prevent initial-request fallback from borrowing another turn's user input.

Preserve native activity identities and original evidence.

## 3. Status correctness — O1, O2, O9

- Make yielded_session_id() return actual yielded-session evidence rather than falling back to arbitrary native process IDs.
- Prevent late turn_context records from reopening completed turns.
- Handle contradictory turn completion/status evidence conservatively.
- Distinguish parsed operations from operations with evidence of execution.
- Do not report an unreached command as running indefinitely.
- Aggregate execution status across relevant operation types, not just commands or the first non-command operation.

## 4. Shared hierarchy accessors — O6

Provide shared resources for:

- Turn and round final answers.
- Chronologically interleaved round children.
- Turn aggregate round, execution and command counts.
- Poll references to originating executions.

Provide evidence-based operation identity where possible. Do not invent native source identities for parsed operations.

These resources must support future Round, Turn and Execution views and brief Markdown export without duplicating interpretation logic.

## Verification

Reproduce Hana's B4/B5 findings and related observations with regression tests.

Include:

- Reused process IDs across successive lifecycles.
- Late, duplicate and ambiguous polls.
- Wait/cell relationships.
- File changes, child activities and compaction.
- Unsampled steering in an interrupted turn.
- Contradictory cross-turn links.
- Cross-turn initial-request leakage.
- Late context after turn completion.
- Mixed-operation execution status.
- Parsed but unconfirmed command execution.

Verify incremental, offline and backward-prefix equivalence.

Run the private-reference test if the recording is available. Preserve the established 4 turns, 45 rounds, 39 executions, 41 associated commands and operation counts.

Run formatting, focused session tests and the full suite with --test-threads=4. Report Clippy findings separately.

## Constraints

- No shared projection/cache implementation yet; B6 belongs to C3.
- No UI, Detail, wall or export changes.
- No recording-format changes.
- No new dependencies.
- No permanent documentation changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recording data.
- Commit locally; do not push or merge.

Report ownership rules, lifecycle association rules, new accessors, regression evidence, exact commit SHA and remaining limitations.

Stop after C2.


## Requirements checklist

- [x] B4 chronology-aware process lifecycle association (reused IDs, poll correlation, no cross-lifecycle completion/rewrite, running preservation, wait/cell, unresolved preserved)
- [x] B5 explicit hierarchy ownership at session/turn/round/execution levels (standalone activities, no invented round membership, known turn members not unassociated, reject cross-turn links, no double ownership, no cross-turn initial-request leakage)
- [x] O1 yielded_session_id returns actual yielded-session evidence
- [x] O2 late turn_context does not reopen completed turns; contradictory status conservative
- [x] O9 parsed vs executed operations; unreached commands not running forever; aggregate execution status across operation types
- [x] O6 shared hierarchy accessors (final answers, interleaved round children, turn aggregate counts, poll->execution references, evidence-based operation identity)
- [x] Regression tests for reused IDs, late/duplicate/ambiguous polls, wait/cell, FileChange/Child/Compaction, unsampled steering, contradictory cross-turn links, cross-turn initial-request leakage, late context, mixed-operation status, parsed-but-unconfirmed command
- [x] Incremental, offline, backward-prefix equivalence verified
- [x] Private-reference test run; preserved 4 turns/45 rounds/39 executions/41 associated commands/operation counts
- [x] Formatting, focused session tests, full suite --test-threads=4; Clippy findings reported separately
- [x] No new deps/recording format/UI/wall/export/shared cache changes; no PLAN/MAP read or modified
