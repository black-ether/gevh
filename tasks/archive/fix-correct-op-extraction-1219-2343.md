# fix — correct operation extraction and evidence integrity

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Branch: `q3-terminal-recording`
- Baseline: `bf37c21`
- Started: 2026-12-19 23:43:39 +0800
- Completed: 2026-12-19 23:54:39 +0800

## Original prompt

# Q4.1c-C1 — Correct operation extraction and evidence integrity

Branch: `q3-terminal-recording`
Baseline: `bf37c21`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Read "C:\Users\ncode\Downloads\Q4.1-EVL-EVALUATION.md"
Address B1, B2, B3 and B7 only, together with directly related observations O4 and O5.

## Env:
git version 2.39.0.windows.1 on Terminal app Windows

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

- [x] Read Q4.1-EVL-EVALUATION.md and inspect relevant extraction code/tests
- [x] B1: result assignment distinguishes emitting/non-emitting operations and preserves unresolved evidence
- [x] B2: evidence-checked native command association preserving ambiguity/unmatched evidence
- [x] B3: conservative helper recognition with redefinition invalidation and no execution assumptions
- [x] B7: absent vs unsupported arguments, raw evidence preservation, reliable recovery, parsing depth bound, O4/O5 escapes
- [x] Regression tests reproduce Hana's B1/B2/B3/B7 cases and fail before correction
- [x] Private-reference coverage retained (4 turns, 45 rounds, 39 executions, 41 associated commands, operation counts)
- [x] Prefix consistency verified for new adversarial cases
- [x] Formatting, focused session tests, and full suite (`--test-threads=4`) run; Clippy findings reported separately
- [x] Commit locally (no push/merge); archive task record; final report

## Report

- Outcome: done.
- What changed:
  - At session start HEAD `1c81b7c` already contained the main C1 corrections on top of `bf37c21`; this session audited them and added conservative hardening in `src/session/operations.rs` plus regressions in `src/session/hierarchy/tests.rs`.
  - B1: only supported `text(...)`-emitting operations claim outputs; unsupported emitting statements are barriers whose outputs stay in `ExecutionResource::unresolved_results()`. Non-chunk question, sleep, write and generic results are retained, and non-emitting operations never inherit later chunks.
  - B2: native commands associate only on mutually unique compatible script, normalized cwd and process/session identity evidence; contradictory/ambiguous matches stay unassociated, and unmatched natives keep their own chronology, status, timing, identity and evidence without transferring approvals or arguments.
  - B3: helper recognition is structural for exact arrow/function patterns with verified parameter forwarding, fixed properties and spread options; fixed escalation arguments are preserved. Every store redefinition invalidates stale state; additionally, indeterminate store keys now clear all helper/value state and malformed store calls invalidate the parsed key. Prior store effects replay only after recorded wrapper completion and not across uncertain control flow.
  - B7: supported vs present-but-unsupported arguments are distinct (`contains`, `unsupported_field(s)`, raw preserved); dynamic permissions/justification/workdir/timing and generic fields retain raw evidence. Reliable statement recovery now also recognizes a completed top-level control block before a same-line recognizable statement, while malformed/ambiguous syntax still consumes conservatively. Literal depth is bounded at 64; `\$` templates and raw newlines in quoted strings are handled consistently for extraction and correlation.
- How:
  - Existing structural parser/evidence model was retained; hardening added conservative store invalidation and a same-line control-block boundary check. No JavaScript is executed and no recording format, wall, Detail, export or dependency changed.
- Verification:
  - `cargo fmt --all -- --check`: passed.
  - Focused `cargo test --lib session::hierarchy::tests -- --test-threads=4`: 25 passed, 1 ignored.
  - Private reference (`GEVH_REFERENCE` set) `private_reference_hierarchy_coverage -- --ignored`: passed; 4 turns, 45 rounds, 39 executions, 41 associated commands, 0 unassociated/ambiguous, and all operation-count assertions passed.
  - Full suite `cargo test --all-targets -- --test-threads=4`: 637 lib passed / 14 ignored, 9 main passed, 1 duration_terminal passed.
  - Clippy (`cargo clippy --all-targets`) exited 0 with only pre-existing findings: `src/session/codex.rs:273` (redundant closure), `src/session/codex.rs:684` (unnecessary filter_map), `src/app/shell_identity_tests.rs:145,151` (useless format), `src/session/group.rs:1395` (too many arguments), `src/app/round_normalization_tests.rs:873` (useless vec). No new warnings in changed code.
- Left over:
  - Remaining unsupported Code Mode patterns: general JS semantics (variables, transformations, conditionals, arbitrary calls, destructuring/default/rest parameters, computed keys, dynamic required fields), multi-statement helpers, `Object.assign`/dynamic forwarding, and native arguments not exposed by the recording beyond script/cwd/process identity.
  - B4/B5/B6 lifecycle, hierarchy and projection work remain untouched per scope; no unresolved findings within C1.
