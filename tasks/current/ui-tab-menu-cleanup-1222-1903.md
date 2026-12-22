# Q4-P6i — Tab interaction and menu cleanup

Agent: pi
Started: 2026-12-22 19:03 +0800

## Original prompt

# Q4-P6i — Tab interaction and menu cleanup

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Starting implementation: `5a14797` or its current descendant.

Follow AGENTS.md and Flowork.

## Objective

Correct workspace tab interactions and simplify the tab dropdown menu without expanding the underlying workspace architecture.

## 1. Rename shell tabs

Allow users to rename existing shell tabs.

- Provide a Rename action through the existing tab interaction menu.
- Reuse existing text-entry and rename interaction patterns where practical.
- Update the shell's display name without changing its ShellId, process, working directory or terminal contents.
- Persist custom names across layout save/restore and application restart.
- Restore the default display name when the custom name is cleared.
- Ensure the Notepad terminal destination selector reflects renamed shells.
- Preserve shared-shell identity and ownership semantics.

Inspect existing shell name and layout persistence support before introducing new fields.

## 2. Correct fold arrow placement

The fold arrow currently appears next to Notepad instead of Shell.

- Restore the fold arrow to the Shell menu entry.
- Verify that its visual placement, mouse hit region and expansion behavior correspond to the correct entry.
- Inspect menu item indexing and conditional rendering for related alignment defects.

## 3. Consolidate Notepad and Notes

The tab dropdown currently contains separate Notepad and Notes entries.

Keep only Notepad as the user-facing entry.

Through that entry, users must be able to:

- Create a new note.
- Select an existing saved note.
- Activate an already-open note according to existing note identity rules.

Support both mouse and keyboard interaction throughout the note picker, including selection of different saved notes.
Reuse the existing note registry, picker and persistence mechanisms. Do not introduce duplicate note management.

## 4. Correct tab replacement behavior

Selecting content through the right-click tab dropdown currently creates an additional tab.

Change this behavior:

- Right-click menu selection replaces the clicked tab's content in its existing position.
- The Plus button remains the explicit mechanism for creating additional tabs.
- Left-clicking an existing tab continues to activate it.
- Replacement preserves the pane, surrounding tab order and workspace layout.
- Route replacement to the clicked tab, not an unrelated active tab.
- Selecting the same resource must not create a duplicate.

Respect existing resource lifecycle rules when replacing content.

In particular:

- Do not silently terminate a running shell through tab replacement.
- Preserve existing note save and conflict-handling guarantees.
- Preserve shared shell ownership and session resource cleanup.
- If a replacement cannot safely proceed, retain the original tab and report the reason.

Reuse existing replacement, closure and resource-activation mechanisms rather than creating a separate lifecycle path.

## 5. Remove Detach and Detached menu entries

Remove Detach and Detached from the user-facing tab dropdown.
Retain underlying terminal detachment and ownership mechanisms where they remain necessary for existing lifecycle behavior.
Do not delete running detached terminals or change process lifetime semantics as a side effect of menu cleanup.
If removing these entries would leave existing detached resources permanently inaccessible, report the issue and preserve a minimal recovery mechanism without restoring unnecessary menu clutter.

## Verification

Add focused regression tests covering:

- Shell renaming and persistence.
- Unchanged shell identity and process ownership after rename.
- Renamed shells appearing in the Notepad destination selector.
- Correct fold arrow placement and hit testing.
- Unified Notepad menu with mouse and keyboard selection.
- Right-click replacement without increasing tab count.
- Replacement of an inactive clicked tab.
- Plus-button creation increasing tab count.
- Safe replacement of terminal, Notepad and Session tabs.
- Existing detached terminal lifecycle behavior.

Provide manual Windows verification steps.

## Scope boundaries

- No harness detection or agent integration.
- No workspace architecture redesign.
- No new note management system.
- No unrelated editor or terminal changes.
- No unnecessary configuration format changes.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies.
- No unrelated documentation changes.
- No full regression suite.
- No push or merge.

Commit locally and report the implementation SHA, changes, lifecycle decisions, focused verification results and remaining limitations.

Record actual start and completion timestamps without phase estimates or implementation deadlines.

## Requirements checklist

- [x] Rename shell tabs via existing tab menu, using existing prompt patterns.
- [x] Rename preserves ShellId, process, cwd, terminal contents, ownership.
- [x] Shell custom names persist across layout save/restore and restart, clear restores default.
- [x] Notepad terminal destination selector reflects renamed shells.
- [x] Fold arrow visually and hit-tests on Shell menu entry; align menu indexing.
- [x] Consolidate Notepad/Notes into Notepad entry with new/select/open-existing via mouse and keyboard.
- [x] Right-click tab dropdown replaces clicked tab in place; Plus creates; no duplicates.
- [x] Replacement preserves pane/order/layout, routes to clicked tab, respects lifecycle/safety.
- [x] Remove Detach/Detached entries; preserve detached lifecycle and minimal recovery if needed.
- [x] Focused regression tests for all listed scenarios.
- [x] Manual Windows verification steps documented/reported.
- [x] Commit locally, record completion timestamp, report SHA.

## Notes

Pre-existing uncommitted change: `docs/Flowork.md` (owner work, not touched).
