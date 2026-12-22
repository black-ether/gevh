# Q4-P6i — Tab interaction and menu cleanup

## Report

- Outcome: done
- Implementation SHA: `0ac7f565c32d4a2bca46c9946533a890ebbdf0a5`
- What changed:
  - Shell tab renaming through the existing right-click tab menu (`r Rename shell`) and the existing prompt/paste input path. The display name uses the existing `ShellOptions.title`/layout `t=` field, so no configuration format change or new identity field was added. Clearing the prompt restores the executable-derived default.
  - The tab dropdown row model is now centralized (`tab_menu_rows`/`TabMenuAction`) and shared by rendering and mouse/keyboard dispatch. The Shell submenu arrow is drawn on and hit-tested against the Shell row (index-verified), fixing the off-by-one placement next to Notepad.
  - Notepad and Notes were consolidated under the Notepad entry. The unified picker lists `New note` plus saved notes; keyboard Up/Down/Enter and mouse click/scroll select entries. Selecting an already-open note reuses its authoritative tab by note identity; selecting a new or closed saved note replaces the clicked tab in place, reusing the existing save/load/conflict code.
  - Right-click tab-menu selections now replace the clicked tab in place with a fresh `TabId`, preserving pane, position, surrounding order and layout. Fixed duplicate selections activate the existing resource instead of creating duplicates. The Plus button still creates additional Session tabs, and left-click activation is unchanged.
  - Removed the Detach, Detached and Notes rows from the user-facing tab dropdown. Underlying detachment/ownership behavior is unchanged: pane closure and layout replacement still detach, quit still terminates all workspace-owned processes, and no detached process is deleted by menu cleanup.
  - Added focused regressions in `src/app/tab_interaction_tests.rs`, updated affected menu/Notes/Detach assertions, and updated the relevant README/TERMINAL guidance.
- How (lifecycle decisions):
  - Shell rename mutates only the configured display title for live, missing or pending shells (`PtyTab::set_tab_title`, missing/pending options). `ShellId`, process, PTY/emulator contents, working directory and launch arguments are untouched. Shared shells keep their single `ShellId`, shared flag and placements, so all placements show the new name. Persistence reuses the existing field-7 options serializer/parser and restore path.
  - Tab replacement saves dirty Notepad content before removal through the existing save/conflict path; a save failure or external conflict retains the original tab and reports the reason. Replacing a running/failed terminal removes only its tab placement, leaving the workspace process/emulator detached rather than terminating it; shared ownership is preserved. Replacing a Session tab uses existing view removal and dependent purge rules when the final Session view for that session disappears, retaining the workspace record because the pane still carries replacement content.
  - Because removing Detach/Detached would otherwise make lifecycle-detached terminals unreachable, a minimal recovery path remains: the top-bar `N detached` indicator is clickable, and `t` in an open tab menu opens the existing detached picker (Enter/row click attach, `x`/row `×` dismiss). No dropdown rows were restored.
- Verification (all Cargo with `--jobs 1`, main target directory):
  - `cargo check --jobs 1 --all-targets` passed.
  - `tab_interaction_tests` 10/10 passed (rename/identity/process/persistence, shared rename, Notepad destination selector, fold arrow visual+hit region, unified picker mouse/keyboard/open-note reuse, inactive-tab replacement/order/duplicates, Plus creation, safe terminal/Notepad/Session replacement including save failure and external conflict).
  - `detached_tests` 9/9 passed (updated menu absence assertions plus header-indicator and keyboard recovery attach/dismiss, existing detachment/reattachment/process-lifecycle tests).
  - `notes_tests` 14/14, `notepad_tests` 10/10, `notepad_paste_tests` 5/5, `notepad_usability_tests` 9/9, `close_tests` 11/11, `tab_strip_tests` 10/10, `shortcut_tests` 6/6, `pane_lifecycle_tests` 8/8, `automatic_tabs_tests` 12/12, `automatic_tab_lifecycle_tests` 6/6, `layout_tests` 31/31, `shell_identity_tests` 14/14, `recording_browser_tests` 15/15 (after updating removed-menu assertions; final scoped rerun 1/1).
  - `git diff --check` passed.
  - `cargo clippy --jobs 1 --all-targets -- -D warnings` still reports pre-existing lints in untouched/legacy code (e.g. `src/session/codex.rs`, `src/app/loading.rs`, `src/execution.rs`, `src/selection.rs`, `src/ui.rs` existing doc-comment lint, pre-existing `input_mouse` notepad-paste lints); the one new lint introduced in `tabs.rs` was fixed. No full regression suite or push/merge was run per constraints.
  - Confirmed at starting HEAD `5a14797` that `session_history_tests::final_automatic_tab_closes_to_empty_pane_and_next_discovered_session_opens_there` already fails because the existing Notepad paste controls truncate its expected title at width 100; this is pre-existing and unrelated.
- Manual Windows verification steps:
  1. Build with `cargo build --release --jobs 1 --bin gevh` and run `target\release\gevh.exe`. Open a shell with `Ctrl+R`, right-click its tab (leave another tab active to check routing), choose `r Rename shell`, enter a name and press Enter. Confirm the tab name changes while terminal output/process continues; inspect `layout.conf` for the shell's `t=` field. Right-click it again, clear the prompt and press Enter; confirm the default shell label returns. Restart gevh and confirm a custom name restores.
  2. In a Notepad pane check the header `To:` destination selector shows the renamed shell (and reverts after clearing).
  3. Right-click a tab and confirm no `Detach`, `Detached` or `Notes` rows appear. Confirm the `▸` fold arrow is on the `5 Shell` row (not Notepad); click it and confirm the detected-shells submenu opens from that row and the arrow becomes `◀`, then click again to close.
  4. Right-click a non-Session tab, choose `6 Notepad` (or `n`), select `New note` with Enter, then reopen and select different saved notes with mouse and keyboard Up/Down/Enter. Confirm an already-open note activates its existing tab rather than duplicating it.
  5. Right-click an inactive tab and pick a resource; confirm the clicked tab's position/content changes, tab count and surrounding order stay unchanged, and left-click activation still works. Click `+` and confirm it adds a Session tab.
  6. Right-click a running shell tab and replace it with Notepad/another resource; confirm the old shell remains in the top-bar detached count and still runs. Replace a dirty Notepad tab with another resource; confirm it saves, and with blocked/conflicting note storage confirm the original tab is retained with feedback. Replace a Session tab and confirm its view is removed while other tabs/pane layout remain.
  7. Close a pane or apply a layout to detach terminals, then click the top-bar `N detached` indicator (or open a tab menu and press `t`) to attach/dismiss a detached resource. Confirm no detached process was terminated by the menu cleanup and quit still reports/terminates running detached terminals.
- Left over / limitations:
  - Existing fixed tab kinds remain single-instance per pane: choosing one already open in another tab activates it rather than creating a duplicate or forcibly replacing the clicked tab.
  - Detached recovery is intentionally minimal (header indicator or tab-menu `t`), with no restored dropdown clutter.
  - `docs/Flowork.md` remains a pre-existing uncommitted owner change (not touched or committed by this task).
  - Manual interactive Windows TUI steps above were provided but not executed interactively in this session; automated tests exercised Windows PTYs/rendering.
- Completed: 2026-12-22 19:29 +0800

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
