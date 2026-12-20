# fix-code-mode-evidence-correctness-1220-1847

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-20T18:47:33+08:00
- Completed: 2026-12-20T19:23:29+08:00
- Outcome: done

## Report

- Outcome: done.
- Baseline SHA: `5ab43bf47658baf66caa024f071ccf3595cbf2ef`.
- Implementation SHA: closing local commit containing this task record (reported in the final reply).
- What changed:
  - `src/session/operations.rs`:
    - Removed `process_id` promotion in the unmatched native-command fallback. Recovered native commands now keep `yielded_session_id = None` unless explicit recorded/corroborated evidence exists. Native `process_id` remains independently available.
    - Added explicit identity handling for recovered commands: a unique structured result `session_id` matching the native process id is attached as that command's result (and yielded evidence), while a unique numeric/session token in remaining invocation output corroborates the native process id as a yielded session without attaching an ambiguous result.
    - Split lifecycle keys into explicit session keys (`s:`) and independent native process keys (`p:`). Poll lookup prefers explicit `s:` candidates and falls back to `p:` only when no explicit session key exists; existing chronology/uniqueness rules still decide active/completed/ambiguous/unresolved links.
    - Unsupported pending operations (`eval`/helper/store/tool expressions) are always emission barriers. Raw unsupported statements are barriers unless provably non-emitting; the only newly accepted non-emitting case is a `const`/`let`/`var` declaration initialized with a fully decoded literal expression. Supported non-emitting statements retain `Emission::None`.
    - Added a recorded-identity result pass across unsupported barriers: a structured result with an explicit `session_id` can associate with a uniquely matching poll operation (and after native fallback, a unique recovered native command with the same process id). Ambiguous/multiple matches remain unresolved with original evidence/order.
    - Added `CommandOperation::is_recovered_native()` / `ProjectedCommand.recovered_native` to distinguish invocation-level recovered native commands from expression-parsed commands.
  - `src/session/document.rs`:
    - Ordinary compact Round Detail renders recovered native commands in separate execution-level `Recovered native command` sections after parsed expressions, labelled `Invocation association · <evidence> · expression ownership unresolved`.
    - Recovered command compact presentation shows native `Process` independently; `Yielded` appears only with explicit yielded evidence.
    - Detailed operation rendering labels recovered commands `Recovered native command` and states invocation-level/expression-ownership status.
  - `src/session/hierarchy/tests.rs`: added deterministic regressions for native process id without yielded evidence, numeric and structured genuine yielded evidence, poll process correlation and process/session id reuse precedence, barriers after unsupported helper expressions, unknown output cardinality, independent session-identified results across barriers, multiple unsupported expressions with recovered commands and presentation ownership, plus adversarial prefix/playback rows and recovered-flag fingerprint coverage.
- Root causes:
  1. The unmatched fallback assigned `response_process_id(native)` directly to `yielded_session_id`; lifecycle indexing then treated that value as an explicit `s:` session key, promoting every recovered process id into yielded state.
  2. C1 added an `Emission::Unsupported` barrier for unsupported expressions only when `contains_text_output_call` saw a literal `text(...)` token (or when the statement was explicitly wrapped in `text(...)`). Bare redefined-helper invocations and arbitrary unsupported statements/control blocks were classified `Emission::None`, so an earlier unknown expression's output could be assigned to a later supported operation. C1's invariant assumed textual `text(...)` detection proved emission and absence meant non-emission; unknown helper/JS behavior violates that assumption.
  3. Unmatched native commands were appended to the parsed operation vector and rendered sequentially under the preceding unsupported expression, implying expression ownership through document order/nesting even though only invocation-level parent evidence existed.
- Corrections and verification highlights:
  - Reported Round 32 (`f8c4bc489e39ec811d899d5bca9cde78ef292fdd09ffc90e64975504e1b7e9e3`) now has recovered command process `73469`, `yielded_session_id = None`, `yielded = false`, failed/exit 1 preserved. Reported Round 34 (`510632a94f3376148ec8d529cab60820c4d014a2905c540fc67cc2387a013399`) retains genuine `yielded_session_id = Some(43545)` via the explicit numeric session token matching native process `43545`, completed/exit 0 preserved, rendered separately as invocation-level recovered evidence.
  - Private reference invariants preserved: 4 turns, 45 rounds, 39 executions, 41 native commands, 41 owned, 0 unassociated/ambiguous, 5 yielded parsed commands, 5 polls with referenced executions.
- Verification:
  - `cargo fmt --all -- --check`: passed.
  - Focused `cargo test --offline --lib session::hierarchy::tests -- --test-threads=4`: 51 passed, 0 failed, 1 ignored.
  - Private reference `GEVH_REFERENCE=... cargo test --offline --lib session::hierarchy::tests::private_reference_hierarchy_coverage -- --ignored --nocapture --test-threads=4`: passed with 4 turns / 45 rounds / 39 executions / 41 commands and all existing operation assertions.
  - Full suite `cargo test --offline --all-targets -- --test-threads=4`: lib 672 passed / 17 ignored, main 9 passed, integration `duration_terminal` 1 passed, 0 failed. (An earlier full-suite attempt timed out while unchanged `app::layout_tests::repeated_relaunches_neither_duplicate_nor_lose_tabs` ran >60s under concurrency; isolated run and the complete rerun passed.)
  - Eight-session coverage sample rerun locally; no private recording content was written to the repository, and temporary probe/output files were removed before commit.
- Coverage before/after (same 8 sessions, 524 Exec Code Mode invocations):

  | Metric | Before | After |
  |---|---:|---:|
  | Fully interpreted invocations | 166 | 166 |
  | Partially interpreted invocations | 13 | 13 |
  | Unsupported operations | 469 | 469 |
  | Recovered native commands | 394 | 394 |
  | Recovered commands with any yielded assignment | 394 | 19 |
  | False/uncorroborated yielded assignments | 375 | 0 |
  | Parsed commands with yielded session id | 18 | 18 |
  | Unresolved results total | 458 | 459 |
  | Meaningful unresolved results | 384 | 383 |
  | Metadata-only unresolved results | 74 | 76 |
  | Polls / resolved poll command links | 74 / 62 | 74 / 62 |

  Per-session fully interpreted / unresolved before→after: reference `37 / 0→0`; reported `01a26d30` `3 / 67→67`; `01a26562` `58 / 42→41`; `01a2688a` `57 / 57→59`; `01a26b26` `6 / 80→80`; `01a26e18` `0 / 109→109`; `01a26fde` `3 / 68→68`; `01a28f97` `2 / 35→35`.
- Changed lifecycle/result associations:
  - `8618c3a2c800665bb5b62aca3b33811fe6c29284e3ebabc372ece7d34141db01` (`01a26562`, call `call_88acc9f6973842d1a699722082d12c62`): the structured chunk with explicit `session_id: 97595` is now attached to the unique recovered native command with process `97595` (result association established by recorded identity), instead of remaining unresolved; command yielded evidence is corroborated and unresolved count drops 2→1 (meaningful unresolved 384→383).
  - `79b38e3df48399707447bba29d4510304b54de3a091257f9a7cd11ee7aeafe24` (`01a2688a`, call `call_7c9caa03ab9a42b3ba9ae19d002f6c1a`): two `{}` result parts are no longer positionally assigned to two Generic operations following unsupported expressions; they remain unresolved metadata-only evidence (unresolved 0→2; metadata-only 74→76).
  - Poll associations/statuses/exits did not change anywhere in the eight-session sample; the 42 polls targeting recovered commands continue to resolve through explicit session identity where present and independent native process identity otherwise.
- Left over / limitations:
  - No helper grammar was added; unsupported helper expressions are still 469 and fully interpreted invocations remain 166. This task only corrects evidence semantics.
  - Unsupported statements that might emit now fail closed, which can leave outputs unresolved even when the actual unsupported statement did not emit; this is intentional correctness-over-coverage.
  - Independent result association is limited to explicit structured `session_id` identities (plus unique recovered native process corroboration from numeric/session output tokens); no text similarity or positional adjacency inference is used.
  - Comprehensive Round presentation changes remain deferred to C4.3; only the minimal ownership/process display correction was made.
  - No push or merge; no new dependencies, recording-format changes, permanent documentation, or `PLAN.md`/`MAP.md` access.

## Original prompt

# Q4.1d-C4.1 — Code Mode evidence correctness

Follow AGENTS.md and create a new task.

Read `tasks/archive/audit-code-mode-coverage-1220-1813.md` if you forget the details.

Implement the three confirmed correctness corrections from the audit. Do not extend general helper interpretation in this task.

## 1. Native process identity versus yielded session identity

Correct the unmatched native command fallback in operations.rs.

- Native process_id must not automatically become yielded_session_id.
- Yielded identity requires explicit recorded or corroborated evidence.
- Preserve native process identity independently.
- Inspect all lifecycle indexing and poll correlation paths affected by the incorrect promotion.
- Preserve valid native process-based correlation where independently supported.
- Do not introduce false yielded state or false poll ownership.

Verify the reported Round 32 false-yield case and Round 34's genuine session 43545.

## 2. Unsupported expression result-assignment barriers

Correct unsupported statements incorrectly classified as Emission::None.

- An unsupported expression that may emit output must prevent unsafe positional result assignment.
- Do not assign an earlier unsupported expression's output to a later supported operation.
- Preserve ambiguous or unassigned results and their original evidence.
- Retain result association where independently established by recorded identity.
- Distinguish provably non-emitting statements from unknown emission behavior.

Review the previously accepted C1 result-assignment invariants and determine why this case escaped them.

## 3. Recovered native command ownership

Preserve the distinction between invocation-level and expression-level association.

- A native command associated with an invocation is not necessarily associated with a specific unsupported expression.
- Do not imply expression ownership through operation ordering or document nesting.
- Preserve Recorded invocation association where supported.
- Keep expression-level ownership unresolved unless established by sufficient evidence.
- Do not use text similarity or positional adjacency alone.

Make the minimal presentation correction needed to avoid misleading ownership. Defer comprehensive presentation changes to C4.3.

## 4. Regression verification

Add deterministic regressions for:

- Native process_id without yielded-session evidence.
- Genuine yielded-session evidence.
- Poll correlation with process/session identity reuse.
- Unsupported expression followed by supported emitting expression.
- Unsupported expression with unknown output cardinality.
- Independently identified results across an unsupported-expression barrier.
- Multiple unsupported expressions with recovered native commands.
- Invocation-level association without expression-level ownership.
- Forward/backward playback and prefix consistency.

Run the same eight-session coverage sample from the audit.

Report before/after:

- Fully interpreted invocations.
- Unsupported operations.
- Recovered native commands.
- False yielded-session assignments.
- Meaningful and metadata-only unresolved results.
- Any changed lifecycle or result associations.

Coverage is not expected to improve substantially in this correctness-only task. An increase in unresolved results is acceptable if it eliminates incorrect associations.

Preserve the original reference invariants: 45 rounds, 39 executions, 41 native commands, unchanged identities and accounting.

Run formatting, focused tests and the full suite with --test-threads=4.

## Constraints

- No new helper grammar.
- No arbitrary JavaScript execution.
- No semantic projection redesign.
- No Round presentation redesign.
- No Turn/Execution wall.
- No session identifier clipboard feature.
- No new dependencies or recording-format changes.
- No permanent documentation changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recordings or raw private payloads.
- Commit locally; do not push or merge.

Archive the audit task record with the implementation close-out if it remains untracked.

Report exact SHA, root causes, corrections, regression results, coverage comparison and remaining limitations.

Stop after C4.1.

## Requirements checklist

- [x] Native process identity separated from yielded session identity
- [x] Lifecycle/poll correlation audited and corrected without false ownership
- [x] Unsupported emission barriers prevent unsafe result shifting
- [x] Provably non-emitting vs unknown emission distinguished
- [x] Recovered native command ownership kept invocation-level only unless established
- [x] Minimal Round presentation correction avoids misleading expression nesting
- [x] Deterministic regressions added for all listed cases
- [x] Reference invariants preserved: 45 rounds, 39 executions, 41 native commands
- [x] Eight-session coverage comparison measured before/after
- [x] cargo fmt, focused tests, full suite --test-threads=4
- [x] Audit task record archived with implementation close-out
- [x] Local commit only (no push/merge)
