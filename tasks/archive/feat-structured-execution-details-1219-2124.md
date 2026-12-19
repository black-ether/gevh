# feat-structured-execution-details-1219-2124

- Agent: Pi coding assistant
- Started: 2026-12-19 21:24:59 +0800
- Completed: 2026-12-19 22:01:30 +0800

## Original prompt

# Q4.1c follow-up — Structured Execution Details

Repository: gevh  
Branch: `q3-terminal-recording`  
Baseline: `c221be4`

Follow AGENTS.md.

## Context

Command correlation is complete. The private reference now has 4 turns, 45 rounds, 39 executions and all 41 commands correctly associated.

Finish the remaining semantic preparation for Round and Execution presentation.

## Requirements

1. Extend ExecutionResource with structured, ordered operation details:
   - Associated native commands.
   - Polling operations and referenced process/session identities.
   - Questions and available options.
   - Approval requests and their justifications.
   - Sleep operations.
   - Generic tool arguments and results.

2. Use existing recorded CommandExecution data wherever available. Reuse Hana's Python extraction techniques for information buried in Code Mode invocations.

3. Support recognized literal and helper patterns conservatively. Never execute recorded JavaScript. Preserve unsupported expressions and original invocation evidence.

4. Correct execution status handling:
   - Distinguish wrapper completion from subprocess completion.
   - Preserve running/yielded processes until completion evidence arrives.
   - Preserve native duration and exit status.
   - Avoid counting polls as additional commands or executions.
   - Distinguish question acceptance from an answer, and approval requests from granted approval.

5. Review the new JavaScript decoder for malformed or unsupported escape sequences. Prevent lossy decoding from supplying misleading correlation evidence.

## Verification

Use the existing private reference recording.

Confirm:
- 4 turns, 45 rounds, 39 executions and 41 associated commands.
- Four multi-command invocations.
- Five polls within four invocations.
- Five yielded commands.
- Seven escalation requests with justifications.
- One asynchronous question.
- One failed command.

Add focused tests for unsupported expressions, helper redefinition, malformed escapes, polling and late completion.

Verify offline, incremental and backward playback equivalence.

Run formatting, focused tests and the full suite with `--test-threads=4`.

## Scope

Keep the current wall and Detail presentation unchanged. Preserve existing identities, ownership, structured resource access and recording formats.

No new dependencies or permanent documentation changes. Do not read or modify PLAN.md. Do not modify MAP.md.

Commit locally. Do not push or merge.

Report the structured API, verification results and remaining limitations. Stop after reporting.

## Requirements checklist

- [x] ExecutionResource structured ordered operation details: commands, polls, questions/options, approvals/justifications, sleeps, generic tool args/results
- [x] Reuse recorded CommandExecution data and Python extraction insights for Code Mode invocations
- [x] Conservative recognized literal/helper parsing; never execute JS; preserve unsupported expressions and evidence
- [x] Correct execution status: wrapper vs subprocess, yielded/running lifecycle, native duration/exit, polls not extra commands/executions, question/approval lifecycle
- [x] Review JS decoder malformed/unsupported escapes; prevent lossy correlation evidence
- [x] Private reference confirms 4 turns, 45 rounds, 39 executions, 41 commands, 4 multi-command invocations, 5 polls in 4 invocations, 5 yielded commands, 7 escalations with justifications, 1 async question, 1 failed command
- [x] Focused tests: unsupported expressions, helper redefinition, malformed escapes, polling, late completion
- [x] Verify offline, incremental and backward playback equivalence
- [x] Formatting, focused tests, full suite with --test-threads=4
- [x] Preserve wall/Detail presentation, identities, ownership, structured access, recording formats; no new deps/docs
- [x] Report API, verification results, remaining limitations

## Report

- Outcome: done.
- What changed:
  - Added derived `ExecutionResource` operation access in `src/session/operations.rs` and `src/session/hierarchy.rs`: ordered `operations()` yielding typed `Command`, `Poll`, `Question`, `Approval`, `Sleep`, `Write`, `Generic`, and `Unsupported` details (`OperationKind`, `OperationDetail`, `ExecutionOperation`).
  - `CommandOperation` associates native `CommandExecution` data (`native()`, `native_id()`, `recorded_script()`, status/exit/native duration, yielded session/process identity, parsed script/cwd/arguments/approval and result chunks). Native duration/exit and late yield/poll completion are preserved.
  - Added `PollOperation` (kind, session/cell identity, chars/terminate, referenced native command/process), `QuestionOperation` (title/options and separate `Asked`/`Accepted`/`Answered` state, acceptance vs answer), `ApprovalOperation` (permissions, justification, requested/granted state and evidence; requests never inferred as grants), `SleepOperation` (requested duration, elapsed result, completion), `WriteOperation`, `GenericOperation` (raw/parsed arguments and results), and `UnsupportedOperation` (raw expression and reason; original invocation evidence remains on the activity).
  - Added `ExecutionResource::wrapper()`, `wrapper_status()`, `wrapper_duration()`, `operation_count()`, `approval_operations()`/`approvals()`, `poll_operations()`, and `question_operations()`. Execution status now separates wrapper completion from subprocess lifecycle, preserves yielded/running commands until completion evidence (poll exit code or native command), and aggregates terminal states.
  - Implemented conservative Code Mode extraction without executing JavaScript: literal/template decoding, `store`/`load` substitution and helper redefinition tracking across prior invocations, `eval(load(''))` command helpers, `eval(load('write'))` write helpers, `tools.exec_command`, `tools.write_stdin`, `tools.wait`, `tools.sleep`, `request_user_input` and generic nested tools, including `text((await ...).output)` wrappers. Unsupported expressions and malformed helpers stay raw as `Unsupported` operations.
  - Hardened `decode_js_string` to return `Option`, rejecting malformed/unsupported/legacy escapes and validating hex/unicode escapes and surrogate pairs; undecodable literals are skipped for correlation so lossy decoding cannot create misleading matches.
- How:
  - Operations are derived on demand from the installed `Session` using existing native activities, links, semantic status/timing/script access, and the shared Code Mode decoder; no recording formats, wall projection, Detail presentation, identities, ownership, or dependencies changed.
- Verification:
  - `cargo fmt --all -- --check` passed.
  - Focused tests: `session::hierarchy::tests::operations*` (6 passed), hierarchy suite (16 passed, 1 ignored), malformed-escape correlation test (passed).
  - Private reference test (`GEVH_REFERENCE=... cargo test --lib session::hierarchy::tests::private_reference_hierarchy_coverage -- --ignored`): passed. Confirmed 4 turns, 45 rounds, 39 executions, 41 associated commands, 4 multi-command invocations, 5 polls in 4 invocations, 5 yielded commands, 7 escalation requests with justifications, 1 asynchronous question (Accepted, not Answered), 1 sleep, 1 failed command.
  - `cargo test --all-targets -- --test-threads=4`: passed (lib 628 passed / 14 ignored; bin 9 passed; integration 1 passed).
  - `cargo clippy --all-targets`: no new warnings in changed modules. Pre-existing untouched findings remain at `src/session/codex.rs:273`, `src/session/codex.rs:681`, `src/app/shell_identity_tests.rs:145,151`, `src/session/group.rs:1395`, and `src/app/round_normalization_tests.rs:873`.
- Left over:
  - Private reference contains no explicit approval-decision event, so escalation requests remain `ApprovalState::Requested` with `granted() == None` rather than inferring a grant from successful execution.
  - Generic/unknown Code Mode expressions (for example variable-bound `const r = ...` aliases) are preserved raw as `Unsupported` rather than traced through JavaScript variables; no JavaScript is executed.
  - The private-reference test remains ignored without `GEVH_REFERENCE`; no push or merge was performed.
