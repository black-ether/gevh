# fix: Q4-P7a pre-push regression investigation

## Report

- Outcome: done
- Implementation SHA: `6f3bfc1f591def627ed853facefcad282a1ce0e8`
- What changed:
  - `src/app/managed.rs`: updated `growing_pty` to assert the waiting record's `Lifecycle::Waiting` / `Waiting for recording` data state and the intended absence of waiting-placeholder bottom-status text in the rendered frame; kept the timeline/playback and live-detail checks.
  - `tests/fixtures/context-window.jsonl`, `src/context/tests.rs`, `src/session/content_tests.rs`, `docs/playback/README.md`: pointed the context-window tool call at the existing tracked `Cargo.toml` instead of the deleted `PLAN.md`, preserving argument/result separation and file-link coverage.
  - `src/ui.rs`: made the Notepad header layout responsive so the full title is preserved when possible, choosing the full, compact, truncated-compact, or arrow destination label to fit beside the paste/settings controls before truncating the title.
- How:
  - Root causes and classification:
    1. `growing_pty`: outdated assertion, not a production regression. `c0fe256` intentionally removed waiting-placeholder metadata from the bottom status (`bottom_status_available` and the explicit follow-up); the test still expected the old rendered text. The test now verifies the waiting state still exists in data and that the rendered placeholder is absent.
    2. `live_follows_late_results_across_modes_and_pin_waits_for_evidence`: fixture/environment regression. `48c76df` deleted `PLAN.md`; `execution::target` intentionally links only existing local regular workspace files, so `file_links` was empty. The fixture now targets existing `Cargo.toml`; live-follow, pin, and argument/result assertions are unchanged in meaning.
    3. `final_automatic_tab_closes_to_empty_pane_and_next_discovered_session_opens_there`: production UI layout regression in the Notepad header, introduced with the paste header controls (`c7a8cfc`) and tightened by the settings gear (`5a14797`). At pane width 48 the fixed right-side controls left only 23 columns for the 29-column `Notepad · No active sessions` label. The header now fits the full label with compact controls and still keeps the selector/paste/settings hit targets.
    4. `input_detail_keeps_call_arguments_and_results_separate`: same fixture/environment cause as failure 2 (`48c76df` deleting `PLAN.md`); corrected by the same existing-file fixture update.
  - Historical boundaries were established from local commit history and source; no historical builds or cold builds were needed. All four failures predated the recent Notepad commits where applicable (1: `c0fe256`; 2/4: `48c76df`; 3: `c7a8cfc`/`5a14797`).
- Verification:
  - Before edits, all four tests failed individually with the reported assertions.
  - After edits, all four affected tests passed individually.
  - Neighboring groups passed: `app::managed::` (11 passed, 4 ignored), `app::playback_tests::` (18 passed, 2 ignored), `app::session_history_tests::` (8 passed), `context::tests::` (24 passed), `app::notepad*` (24 passed), `app::tab_interaction_tests::` (10 passed), `app::notes_tests::` (14 passed), `session::content_tests::` (13 passed), `ui::tests::` (21 passed).
  - Full default-backend suite (`cargo test --jobs 1`): library 887 passed, 0 failed, 24 ignored; main 10 passed; integration 1 passed; doc-tests 0.
  - Full vt100 backend suite (`cargo test --jobs 1 --no-default-features --features vt100`): library 880 passed, 0 failed, 24 ignored; main 10 passed; integration 1 passed; doc-tests 0.
- Left over: none. No new dependencies, worktrees, extra target directories, push, or merge. Task-owned temporary `bash.exe.stackdump` from an aborted initial vt100 run was removed.

- Agent: Pi (coding agent)
- Started: 2026-12-23 14:23 +0800
- Completed: 2026-12-23 14:54 +0800

## Original prompt (verbatim)

# Q4-P7a — Pre-push regression investigation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Current HEAD: `cce81dd`

Follow AGENTS.md and Flowork.

## Observed results

Full default-backend regression suite:

- 883 passed
- 4 failed
- 24 ignored

Failed tests:

1. `app::managed::tests::growing_pty`
   - `src/app/managed.rs:1209`
   - Expected rendered output containing "Waiting for recording".

2. `app::playback_tests::live_follows_late_results_across_modes_and_pin_waits_for_evidence`
   - `src/app/playback_tests.rs:185`
   - Expected 1, actual 0.

3. `app::session_history_tests::final_automatic_tab_closes_to_empty_pane_and_next_discovered_session_opens_there`
   - `src/app/session_history_tests.rs:330`
   - Previously confirmed failing at `5a14797`.
   - Notepad header truncates "No active session" to "No active se" in a split-pane layout at width 100.

4. `context::tests::input_detail_keeps_call_arguments_and_results_separate`
   - `src/context/tests.rs:378`
   - Expected 1, actual 0.

## Objective

Determine and correct the actual causes of all four failures before pushing the branch.

## Investigation

- Reproduce each failure individually.
- Distinguish production regressions, outdated assertions, timing sensitivity and shared-state interference.
- Inspect the failing assertions and the production behavior they protect.
- Trace relevant changes through local commit history.
- Establish whether each failure predates the recent changes where practical.

Do not assume a passing isolated rerun proves that a failure is harmless.

## Corrections

Fix demonstrated root causes with narrowly scoped changes.

- Preserve the intended session interpretation, live-follow and pinning semantics.
- Preserve the separation of tool-call arguments and results.
- Preserve the intended empty-pane and automatic Session tab behavior.
- Correct Notepad header layout where necessary.
- Update assertions only when the intended behavior has legitimately changed.
- Do not weaken assertions, add arbitrary sleeps or ignore failing tests merely to obtain a passing suite.

## Verification

- Run all four affected tests individually.
- Run relevant neighboring test groups.
- Run the full default-backend regression suite after corrections.
- Report any remaining failures with evidence and classification.

Do not start the full vt100 suite until the default backend is satisfactory.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No repeated cold builds for historical revisions.
- No new dependencies.
- No unrelated feature development.
- No push or merge.

If historical execution is necessary to establish a regression boundary, report the need before performing expensive builds.

Commit verified corrections locally. Report each failure's root cause, correction, regression coverage, final test results and implementation SHA.

## Requirements checklist

- [x] Reproduce each of the four failures individually before editing.
- [x] Determine root cause of each failure and classify production regression / outdated assertion / timing / shared state.
- [x] Trace local history and establish regression boundary where practical.
- [x] Apply narrowly scoped corrections preserving documented semantics.
- [x] Add/update regression coverage without weakening assertions, sleeps or ignores.
- [x] Run all four affected tests individually.
- [x] Run relevant neighboring test groups.
- [x] Run full default-backend regression suite; defer full vt100 suite until default is satisfactory.
- [x] Commit verified corrections locally and report SHA, causes, corrections, coverage, results.
