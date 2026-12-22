# Q4-P6i-C1 — Terminal replacement confirmation

## Report

- Outcome: done
- Implementation SHA: `5edba8b972cc355da0bfbc03a43f3591f2586615`
- What changed:
  - Added a modal "Replace terminal?" confirmation when tab replacement would remove the final visible placement of a running terminal. It shows "The current terminal is still running." and offers Terminate, Keep running and Cancel (default focus), with mouse click, Tab/Shift+Tab/Left/Right navigation, Enter activation and Esc dismissal.
  - Centralized tab replacement through one request/apply path used by fixed tabs, shell destinations, new notes and saved notes. The intended destination and original tab/ShellId are retained as pending state while the popup is open; no detach, termination, shell spawn, note load or new note is performed before confirmation.
  - Confirmation apply revalidates the pane, original TabId/TabKind and ShellId resource, then validates the destination (fixed destination still absent/supported, saved note still listed, shell spawn errors preserve the original). Failures preserve the original terminal/tab and report feedback.
  - Added focused regressions in `src/app/terminal_replace_confirmation_tests.rs` and updated the existing running-terminal replacement regression for the confirmation step.
- How (lifecycle behavior):
  - Terminate removes the original tab at its index, calls the existing `terminate_terminal` shutdown path, then inserts the replacement tab at the same index.
  - Keep running uses the existing detachment behavior: only the placement tab is removed while the `ShellId`, process/emulator and workspace record remain intact; detached recovery stays available through the existing top-bar indicator picker.
  - Cancel and Esc clear only the pending confirmation state, leaving the original tab, process, unstaged destination and layout unchanged.
  - Shared terminals still visible in another tab, exited terminals, same-terminal selections, and Notepad/Session/other nonterminal tabs bypass the popup and retain their existing replacement behavior.
  - Terminal close, pane close/layout replacement, and application quit paths were not changed.
- Verification:
  - `cargo check --jobs 1 --all-targets` passed (main target directory, no new dependencies).
  - `terminal_replace_confirmation_tests` 10/10 passed: final-placement confirmation, Terminate/Keep running/Cancel, Esc and mouse Cancel, shared-terminal bypass, exited terminal, stale original tab, stale fixed and saved-note destinations, tab count/order/position, detached header-indicator recovery, unchanged Notepad/Session replacement, same-terminal selection, and deferred shell spawn.
  - Impacted existing modules passed: `tab_interaction_tests` 10/10, `detached_tests` 9/9, `close_tests` 11/11, `notes_tests` 14/14, `notepad_tests` 10/10, `shell_identity_tests` 14/14. One transient `tab_interaction_tests` rerun hit the pre-existing PTY screen assertion in `shell_rename_preserves_identity_process_and_persists`; the single-test rerun and a subsequent module rerun both passed 10/10.
  - `cargo clippy --jobs 1 --all-targets` produced only pre-existing warnings; no warning pointed at the new/modified lines.
  - `git diff --check` passed. `cargo fmt -- --check` still reports the repository's pre-existing formatting differences across many untouched files.
- Manual Windows verification steps:
  1. Build with `cargo build --release --jobs 1 --bin gevh`, run `target\release\gevh.exe`, open a shell with `Ctrl+R`, and wait for its prompt.
  2. Right-click the shell tab and choose `2 Details` (or `6 Notepad` then `New note`). Confirm the `Replace terminal?` popup appears with the running message and Terminate / Keep running / Cancel; Cancel is highlighted by default, no new tab/process/note exists yet, and Enter or Esc leaves the shell tab and prompt unchanged.
  3. Repeat and press Left/Right (or Tab) then Enter to choose Keep running. Confirm the tab is replaced in place, surrounding order/count are unchanged, the top bar shows `1 detached`, and clicking the detached indicator lets you attach the same terminal with its prior output/process.
  4. Repeat and click Terminate (or Right then Enter). Confirm the original process is gone (workspace no longer reports it detached/running) and the replacement tab occupies the same position/order.
  5. Repeat with an already-exited shell (type `exit`), a shared terminal visible in another pane (test-only shared layout), the same shell selection, and a Notepad/Session tab. Confirm no popup appears and replacement behavior is unchanged.
  6. Open the popup, then create a conflicting fixed destination or delete the selected saved note before confirming; confirm the original terminal/tab remains and feedback reports the replacement could not proceed.
- Left over / limitations:
  - Confirmation applies only to explicit tab replacement; existing terminal close still terminates, pane/layout detachment still detaches, and quit still terminates workspace terminals as before.
  - No busy-state/harness detection or new process management subsystem was added.
  - Interactive Windows TUI steps above were not executed manually in this session; automated Windows PTY/render regressions exercised the paths.
  - `docs/Flowork.md` remains a pre-existing uncommitted owner change (not touched or committed by this task).
- Completed: 2026-12-22T22:09:11+08:00

Agent: pi
Started: 2026-12-22T21:54:21+08:00

## Original prompt

# Q4-P6i-C1 — Terminal replacement confirmation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Starting implementation: `0ac7f565c32d4a2bca46c9946533a890ebbdf0a5` or its current descendant.

Follow AGENTS.md and Flowork.

## Objective

Prevent silent detachment of running terminals during tab replacement by giving the user explicit control over process lifetime.

## Behavior

When replacing the last visible tab of a running terminal, display a confirmation popup:

**Replace terminal?**

The current terminal is still running.

- **Terminate** — terminate the original terminal through the existing shutdown mechanism, then replace the tab.
- **Keep running** — detach the original terminal using the existing detachment mechanism, then replace the tab.
- **Cancel** — leave the original terminal and tab unchanged.

Support mouse and keyboard interaction. Default focus to Cancel. Esc dismisses the popup without changing anything.

Reuse existing confirmation popup styling and interaction mechanisms.

## Confirmation conditions

Show the popup only when replacement would remove the final visible placement of a running terminal.

Do not show it when:

- The original terminal has already exited.
- The same shared terminal remains visible in another tab.
- The original tab is a Notepad, Session or other nonterminal resource.
- The selected replacement is the same terminal.

## Lifecycle requirements

- Do not detach, terminate or create replacement resources before confirmation.
- Retain the intended replacement destination while the popup is open.
- Revalidate the original tab, ShellId and replacement destination before applying the confirmed action.
- If replacement cannot safely proceed, preserve the original terminal and report the reason.
- Preserve tab position, surrounding tab order and pane layout.
- Keep detached terminals recoverable through the existing top-bar detached indicator.
- Reuse existing shutdown, detachment and tab replacement paths.
- Preserve existing terminal close and application quit behavior.

## Verification

Add focused regression tests covering:

- Confirmation when replacing the final visible placement of a running terminal.
- Terminate, Keep running and Cancel outcomes.
- Esc cancellation without side effects.
- Shared terminal replacement without unnecessary confirmation.
- Exited terminal replacement.
- Stale original tab or replacement destination.
- Detached terminal recovery.
- Unchanged tab count and surrounding tab order.
- Existing Notepad and Session replacement behavior.

Provide manual Windows verification steps.

## Scope boundaries

- No harness detection or busy-state tracking.
- No new process management subsystem.
- No restoration of Detach or Detached dropdown entries.
- No unrelated tab, terminal or editor changes.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies.
- No unrelated documentation changes.
- No full regression suite.
- No push or merge.

Commit locally and report the implementation SHA, lifecycle behavior, focused verification results and remaining limitations.

Record actual start and completion timestamps without phase estimates or implementation deadlines.

## Requirements checklist

- [x] Show "Replace terminal?" popup when replacing final visible placement of running terminal; Terminate / Keep running / Cancel.
- [x] Mouse and keyboard interaction; default Cancel; Esc cancels without side effects.
- [x] No popup for exited terminal, shared terminal still visible elsewhere, nonterminal resources, or same-terminal selection.
- [x] No detach/terminate/create before confirmation; retain destination; revalidate original tab, ShellId and destination; preserve original and report reason on stale/failure.
- [x] Reuse shutdown/detachment/tab-replacement paths; preserve tab position/order/layout; detached recoverable; close/quit behavior unchanged.
- [x] Focused regression tests for all listed scenarios.
- [x] Manual Windows verification steps.
- [x] Local commit, completion timestamp, report SHA/behavior/verification/limitations.

## Notes

Pre-existing uncommitted change: `docs/Flowork.md` (owner work, not touched).
