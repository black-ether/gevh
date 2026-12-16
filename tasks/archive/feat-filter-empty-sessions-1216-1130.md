# feat: filter empty sessions from history

- Outcome: done
- What changed: cleanly completed live runtime sessions with no recorded user turns or execution activity are excluded from `History` and its count while their records, snapshots, files, views, references and monotonic `SessionId`s remain intact; new regression tests and one concise documentation sentence added; documentation discipline section added to `AGENTS.md`.
- How: `SessionRecord::is_empty_completed_runtime_session` classifies only `Lifecycle::Ended` live records with an installed snapshot whose `turns` and `activities` are both empty; `is_history_session` excludes only those records, preserving disconnected/incomplete, failed/cancelled, post-reset and imported/recorded sessions.
- Left over: full `cargo test --all-targets` not run (targeted related modules and strict clippy/fmt passed). Decision: imported/recorded snapshots remain historical even if empty; only definitively empty completed live runtime sessions are filtered.
- Binary size: not measured (no dependency or large feature change).

Agent: coder-s
Started: 2026-12-16T11:20:00+08:00
Completed: 2026-12-16T11:31:21+08:00

## Original prompt (verbatim)

# Filter Empty Sessions from History

Follow AGENTS.md.

Opening the gev editor's AI panel initializes a recording even when no question is submitted. These unused sessions currently accumulate in gevh's historical session inventory.

Change the historical retention policy:

- Preserve discovery and monitoring of active sessions before their first user turn.
- Exclude definitively empty completed sessions from the History picker and history count.
- Determine emptiness from recorded user turns and meaningful execution activity, not title presence, token usage or current conversation content.
- Preserve failed and cancelled requests, previous activity before conversation resets, and incomplete recordings whose emptiness cannot be established reliably.
- Do not delete underlying recording files.
- Preserve manually bound inspection views, existing references and monotonic SessionIds.
- Ensure future session enumeration distinguishes empty runtime sessions from meaningful historical sessions.

Add focused regression tests for opening and exiting without a question, successful turns, failed requests and conversation resets.

Keep the implementation localized. Do not modify gev, MAP.md or PLAN.md.

Run targeted verification, commit and push.

## Follow-up prompts (verbatim)

The documentation changes are disproportionately detailed for this feature. Reduce the new history-filter explanation to one concise user-facing sentence in the most relevant document. Do not duplicate it in README.md.

Add the documentation discipline rule to AGENTS.md. Finish the current task without broader documentation cleanup or unrelated changes.

use this
[Pasted text #2]
### Documentation discipline

Documentation updates are not a mandatory completion step for every implementation.

- README.md is a concise product introduction and quick-start guide, not an implementation reference or exhaustive feature specification.
- User documentation describes observable behavior and how to use the product. Exclude internal types, algorithms, ownership details and exhaustive edge cases.
- Update only the most relevant document. Do not duplicate the same explanation across multiple documents.
- Prefer replacing outdated explanations with concise, current descriptions rather than appending additional clauses.
- Document non-obvious technical contracts and rationale in source comments.
- Keep implementation history, verification evidence and detailed change descriptions in task records.
- Do not perform unrelated documentation cleanup during implementation tasks.

MAP.md and PLAN.md remain subject to their existing maintainer-controlled rules.

i'll approve this time

## Checklist

- [x] Preserve discovery and monitoring of active sessions before their first user turn.
  - Where: `src/app/workspace.rs`, `SessionRecord::is_empty_completed_runtime_session` only classifies `Lifecycle::Ended`; active `Waiting`/`Following`/`Draining` remain untouched.
  - Evidence: `cargo test --offline --lib app::session_history_tests -- --test-threads=1`, 8 passed.
- [x] Exclude definitively empty completed sessions from the History picker and history count.
  - Where: `src/app/workspace.rs`, `SessionRecord::is_history_session`.
  - Evidence: `opening_and_exiting_without_a_question_is_not_history` asserts empty history and `h History (0)`; full `app::session_history_tests` 8 passed.
- [x] Determine emptiness from recorded user turns and meaningful execution activity, not title presence, token usage or current conversation content.
  - Where: `src/app/workspace.rs`, checks only snapshot `turns` and `activities`.
  - Evidence: empty test fixture includes title/file metadata, a conversation-title event, token-usage-record event and nonzero session_end usage; still excluded.
- [x] Preserve failed and cancelled requests, previous activity before conversation resets, and incomplete recordings.
  - Where: `src/app/workspace.rs`, only cleanly `Ended` live records can be excluded; `Disconnected` and imported/recorded remain historical.
  - Evidence: `failed_and_cancelled_requests_remain_in_history`, `previous_activity_before_conversation_reset_remains_in_history`, `incomplete_empty_recording_remains_in_history` passed.
- [x] Do not delete underlying recording files.
  - Where: no file deletion path touched; test asserts recording path still exists.
  - Evidence: `opening_and_exiting_without_a_question_is_not_history`.
- [x] Preserve manually bound inspection views, existing references and monotonic SessionIds.
  - Where: `SessionRecord` remains registered; only picker enumeration filters it.
  - Evidence: empty test binds a manual view to the filtered record and verifies the next `SessionId` is greater.
- [x] Ensure future session enumeration distinguishes empty runtime sessions from meaningful historical sessions.
  - Where: `src/app/workspace.rs`, explicit `is_empty_completed_runtime_session` helper and `is_history_session` composition.
  - Evidence: compile + targeted `app::session_history_tests` 8 passed.
- [x] Add focused regression tests for opening and exiting without a question, successful turns, failed requests and conversation resets.
  - Where: `src/app/session_history_tests.rs`.
  - Evidence: `opening_and_exiting_without_a_question_is_not_history`, `successful_turns_are_listed_in_history`, `failed_and_cancelled_requests_remain_in_history`, `previous_activity_before_conversation_reset_remains_in_history`, `incomplete_empty_recording_remains_in_history`; 8 passed.
- [x] Keep the implementation localized; do not modify gev, MAP.md or PLAN.md.
  - Where: `src/app/workspace.rs`, `src/app/session_history_tests.rs`, `src/app/retention_tests.rs`, `docs/SESSION-IMPORT.md`, `AGENTS.md`.
  - Evidence: `git diff --stat` shows no changes to `gev`, `MAP.md` or `PLAN.md`.
- [x] Reduce new history-filter explanation to one concise user-facing sentence in the most relevant document; do not duplicate in README.md.
  - Where: `docs/SESSION-IMPORT.md`; README reverted to original.
  - Evidence: `git diff --stat` shows only `docs/SESSION-IMPORT.md` changed among docs.
- [x] Add documentation discipline rule to AGENTS.md without broader cleanup.
  - Where: `AGENTS.md` inserted the supplied "Documentation discipline" section unchanged.
  - Evidence: user approved the protected-file write.
- [x] Run targeted verification.
  - Where: `app::session_history_tests`, `app::retention_tests`, `app::lifecycle_tests`, `app::automatic_tabs_tests`, `app::automatic_tab_lifecycle_tests`, `app::monitoring_tests`, `app::managed::tests`, `app::workspace_tests`, `app::session_target_tests`; `cargo fmt -- --check`; `cargo clippy --offline --all-targets -- -D warnings`.
  - Evidence: targeted module loop exit 0; fmt check exit 0; clippy exit 0.
