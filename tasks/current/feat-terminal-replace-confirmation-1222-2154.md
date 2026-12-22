# Q4-P6i-C1 — Terminal replacement confirmation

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

- [ ] Show "Replace terminal?" popup when replacing final visible placement of running terminal; Terminate / Keep running / Cancel.
- [ ] Mouse and keyboard interaction; default Cancel; Esc cancels without side effects.
- [ ] No popup for exited terminal, shared terminal still visible elsewhere, nonterminal resources, or same-terminal selection.
- [ ] No detach/terminate/create before confirmation; retain destination; revalidate original tab, ShellId and destination; preserve original and report reason on stale/failure.
- [ ] Reuse shutdown/detachment/tab-replacement paths; preserve tab position/order/layout; detached recoverable; close/quit behavior unchanged.
- [ ] Focused regression tests for all listed scenarios.
- [ ] Manual Windows verification steps.
- [ ] Local commit, completion timestamp, report SHA/behavior/verification/limitations.

## Notes

Pre-existing uncommitted change: `docs/Flowork.md` (owner work, not touched).
