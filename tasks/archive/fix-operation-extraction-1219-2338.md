# fix-operation-extraction-1219-2338

- Agent: Pi coding assistant
- Started: 2026-12-19 23:00:00 +0800
- Completed: 2026-12-19 23:38:45 +0800

## Report

- Outcome: done.
- What changed:
  - `src/session/operations.rs`: Result assignment now tracks supported `text(...)` output boundaries instead of assigning chunks to positional non-emitting operations. Unsupported emitting expressions block later positional assignment; unassigned results remain available through `ExecutionResult` evidence via `ExecutionResource::unresolved_results()`. Non-chunk exec results are preserved for questions, sleep, write and generic operations.
  - Native command association now requires compatible script, working directory and process identity evidence. Contradictory candidates are rejected, ambiguous candidates remain unassociated, and unmatched native commands are preserved as independent operations in native chronology with status, timing, identity and evidence intact. Approvals and arguments are never transferred between commands.
  - Helper recognition is structural: simple arrow/function definitions, parameter forwarding, fixed properties and options forwarding (`...param`) are recognized; transforming, conditional, unknown-tool and malformed helpers are unsupported. Every `store` redefinition invalidates prior helper/value state. Prior script store effects are only replayed when the prior wrapper explicitly completed and after control-flow uncertainty is not crossed.
  - Unsupported object fields (dynamic permissions, justification, workdir, timing and generic fields) are preserved in `OperationArguments::unsupported_fields()`, with `contains()` distinguishing absence from present-but-unsupported. Unknown statements are scanned to reliable boundaries and later independent statements recovered where safe; malformed/unbalanced syntax does not guess ahead. Added a literal parsing-depth bound (64) and fixed template `\$` decoding plus rejection of raw newlines in single/double-quoted strings.
  - `src/session/codex.rs`: added `\$` decoding and rejected raw newlines in non-template quoted literals for correlation consistency.
  - `src/session/hierarchy.rs`: exposed `ExecutionResource::unresolved_results()`.
  - `src/session/hierarchy/tests.rs`: added regression tests for non-emitting/emitting commands, unsupported emitting barriers, non-chunk exec results, missing/contradictory/ambiguous native commands and chronology, helper redefinition/documentation/fixed/escalation/forwarding/unsupported helpers, unsupported dynamic fields, statement recovery and non-recovery, malformed strings, valid template `\$`, deep nested literals, and adversarial prefix consistency.
- Corrected association rules:
  - Only a supported `text(...)`-emitting operation can claim the next recorded output; unsupported emitting statements create a barrier and remaining outputs stay unresolved.
  - A parsed command associates with a native command only when all present comparable evidence agrees (script, normalized cwd, process/session identity) and at least one positive match exists; matching is mutual-unique, never positional. Ambiguous/contradictory natives stay standalone and are merged relative to matched native row order.
  - Helpers are classified only from parsed function structure, not substrings; fixed escalation properties remain on the resolved command and generate a requested approval, while plain strings under any key overwrite/remove previous helper state.
- Remaining unsupported patterns:
  - General JavaScript execution semantics remain unsupported (variables, multiple statements inside helper bodies, conditionals, transforms, arbitrary method calls, destructuring/default/rest parameters, computed keys, dynamic expressions as required fields).
  - Multi-statement helpers (beyond a single `return`), `Object.assign` forwarding, and dynamic options forwarding are unsupported.
  - Native command matching does not have parsed evidence for native arguments beyond script/cwd/process identity, so only available fields are compared.
- How:
  - Added emission metadata to parsed statements, ordered emitted outputs, structural helper templates, unsupported-field maps, a bounded literal parser, and mutual-unique native candidate matching with chronology-preserving unmatched insertion.
- Verification:
  - `cargo fmt --all -- --check`: passed.
  - Focused `cargo test --lib session::hierarchy -- --test-threads=4`: 25 passed, 1 ignored (private reference requires `GEVH_REFERENCE`).
  - Focused `cargo test --lib session:: -- --test-threads=4`: 123 passed, 4 ignored.
  - Full suite `cargo test --all-targets -- --test-threads=4`: 637 passed, 0 failed, 14 ignored (lib); 9 passed (main); 1 passed (duration_terminal).
  - Clippy `cargo clippy --all-targets`: exits 0; only pre-existing findings in `src/session/codex.rs:273`, `src/session/codex.rs:684`, `src/app/shell_identity_tests.rs:145,151`, `src/session/group.rs:1395`, and `src/app/round_normalization_tests.rs:873`. No new warnings in changed code.
- Left over:
  - Private-reference test was not run because `GEVH_REFERENCE` is unset in this environment; existing private-reference test and expected counts (4 turns, 45 rounds, 39 executions, 41 associated commands, established operation counts) were retained unchanged, and export/recording formats, wall and Detail presentation, dependencies and out-of-scope findings were untouched.
  - No unresolved implementation findings within C1 scope.

## Original prompt

# Q4.1c-C1 — Correct operation extraction and evidence integrity

Branch: `q3-terminal-recording`
Baseline: `bf37c21`

Follow AGENTS.md.

Read "C:\Users\ncode\Downloads\Q4.1-EVL-EVALUATION.md"
Address B1, B2, B3 and B7 only, together with directly related observations O4 and O5.

## Env:
git version 2.39.0.windows.1 in Terminal app

## Objective

Make structured operation extraction conservative and evidence-correct across supported and unsupported Code Mode expressions.

Correctness takes precedence over extraction coverage. Never fabricate an association to make an operation appear complete.

## 1. Result assignment — B1

Distinguish operations from operations that emit output.

- Track supported `text(...)` output boundaries.
- Do not assign result chunks to non-emitting operations merely because they occur earlier.
- Unsupported emitting expressions must not shift subsequent result assignments.
- Preserve non-chunk results for questions, sleep, write and generic operations.
- When result ownership cannot be established, retain the result as unresolved evidence.

Do not assume every operation was reached or executed.

## 2. Native command association — B2

Replace unconditional positional native-command assignment with evidence-checked association.

- Verify compatible script, working directory, process identity and other available arguments.
- Reject contradictory evidence.
- Preserve ambiguity where multiple candidates remain.
- Do not let recorded script accessors conceal parsed/native mismatches.
- Preserve unmatched native commands and their original chronology, status, timing and evidence.
- Do not transfer approvals or arguments between unrelated commands.

## 3. Helper recognition — B3

Replace substring-based helper classification with conservative structural recognition or explicitly supported exact patterns.

- Verify parameter forwarding and fixed arguments.
- Preserve fixed escalation arguments when supported.
- Mark transforming, conditional or otherwise unsupported helpers as unsupported.
- Every store redefinition must invalidate the previous definition.
- Do not treat arbitrary strings mentioning tool names as callable helpers.
- Do not assume store effects occurred when execution evidence cannot establish that they were reached.

Never execute recorded JavaScript.

## 4. Unsupported expressions — B7

Distinguish absent arguments from present but unsupported arguments.

Preserve raw evidence for unsupported fields, including dynamic permissions, justification, working directory and timing arguments.

Recover subsequent independently recognizable statements only where statement boundaries and interpretation are reliable. Do not guess through ambiguous syntax.

Introduce a reasonable parsing-depth bound and correct the escape-handling inconsistencies identified in O4/O5.

## Verification

Reproduce Hana's B1, B2, B3 and B7 cases with regression tests that fail before the correction.

Include:

- Non-emitting command followed by emitting command.
- Unsupported emitting expression followed by supported operation.
- Non-chunk question, sleep and generic results.
- Missing native command followed by a recorded command.
- Contradictory and ambiguous native associations.
- Helper redefinition with a plain string.
- False helper recognition from documentation text.
- Fixed-command and fixed-escalation helpers.
- Unsupported dynamic arguments.
- Unsupported statement followed by a recognizable command.
- Malformed strings and deeply nested literals.

Retain private-reference coverage: 4 turns, 45 rounds, 39 executions, 41 associated commands and the established operation counts.

Verify prefix consistency for the new adversarial cases.

Run formatting, focused session tests and the full suite with `--test-threads=4`. Report Clippy findings separately.

## Constraints

- No JavaScript interpreter or execution.
- No new dependencies.
- No wall, Detail or export changes.
- No recording-format changes.
- No B4/B5 lifecycle or hierarchy redesign.
- No B6 projection/cache implementation yet.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recording data.
- Commit locally; do not push or merge.

Report the corrected association rules, regression evidence, remaining unsupported patterns and any unresolved findings.

Stop after C1.

## Requirements checklist

- [x] B1 emission-aware result assignment, non-chunk exec results, unresolved evidence
- [x] B2 evidence-checked native association, contradiction/ambiguity preservation, unmatched native chronology
- [x] B3 structural helper recognition, forwarding/fixed args, redefinition invalidation, reach evidence
- [x] B7 unsupported field evidence, reliable statement recovery, depth bound, O4/O5 escape fixes
- [x] Regression tests for all listed B1/B2/B3/B7 cases and adversarial prefix consistency
- [x] Formatting, focused session tests, full suite with `--test-threads=4`, Clippy reported separately
- [x] Private-reference test retained; not runnable without `GEVH_REFERENCE`
- [x] No JS execution, new dependencies, wall/Detail/export/recording-format changes, or PLAN/MAP access
- [x] Commit locally; do not push or merge
