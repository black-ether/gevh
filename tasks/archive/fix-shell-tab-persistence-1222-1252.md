# fix — Exact shell tab configuration persistence

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-22 12:52:19 +0800
Completed: 2026-12-22 13:05:00 +0800

## Report

- Outcome: done
- Implementation SHA: pending first commit (closing record updated with exact SHA)
- Root causes:
  - **Shutdown persistence ordering (primary):** confirming quit terminated every live shell before the event loop saved the layout diff. `terminate_terminal` removed shell tabs from strips, so the final save overwrote `layout.conf` with explicit empty/remaining panes and erased all shell tabs on the next launch.
  - **Incomplete shell tab configuration:** only pane-owned terminals were serialized, and only as an executable path. Explicitly shared shells were skipped, sharing relationships were not persisted, and custom arguments, optional tab names and configured launch directories had no persistent representation. Runtime `ShellId` values were correctly runtime-only, but persistent sharing grouping did not exist.
  - **P6e release rule:** Q4-P6e intentionally retains a session record when closing its final Session tab while another pane tab remains, and releases it only when that was the pane's final tab and no other Session view exists. This is an intentional documented retention policy from the P6e record, not an accidental lifecycle leak; no demonstrated defect, so it was left unchanged.
- What changed:
  - Added `ShellOptions` (explicit arguments, optional display title, configured launch directory) and recorded it on `PtyTab`/`MissingShell`; spawn uses custom arguments instead of implicit Bash login flags when present and otherwise keeps existing behavior. The custom shell prompt now accepts an executable plus optional quoted arguments.
  - Layout field 7 stores per-terminal persistent config: layout-local sharing group id, shared ownership flag, repeated arguments, optional title and configured launch directory. Escape/unescape protects all delimiters. No PTY handles, PIDs, runtime `ShellId`s, environment secrets, history or arbitrary process state are persisted.
  - Serialization now includes pane-owned and shared terminals with one layout-local group per runtime shell; restoration maps each saved group to one reserved fresh `ShellId`, reuses it for every saved tab in that group, restores shared ownership, and schedules exactly one fresh PTY. Pane-owned and legacy ungrouped terminals remain independent. Existing matching shared shells may be reused on same-process preset replacement; startup always creates fresh processes.
  - Shutdown save now uses the pre-event layout snapshot when an event accepted quit, so shell cleanup cannot overwrite the configuration. Deserialization still validates the whole file before mutation; legacy 4/6-field files load unchanged and 7-field files are additive. Failed launches remain visible missing-shell tabs preserving their intended configuration.
- How:
  - Persistent terminal metadata is carried in a new optional pane-line field keyed by strip position, keeping existing strip tokens/legacy meanings stable and keeping non-terminal/empty/session/detail behavior unchanged.
  - `pending_shells` carries `PendingShell { executable, options }`; restoration deduplicates shared groups before spawning. Custom shell prompt parses double-quoted executable/arguments without new dependencies.
- Verification (all Cargo with `--jobs 1`, reused main target, no new deps):
  - `cargo check --all-targets --jobs 1 --offline` passed.
  - `app::layout_tests`: 31 passed (includes new custom executable/arguments/name/launch-dir round-trip, shared-shell restore ownership, closed-before-save, failed-launch config preservation, plus existing multi-shell/multi-pane/order/active/empty/legacy/repeated/close cases).
  - `app::pane_lifecycle_tests`: 8 passed; `app::close_tests`: 11 passed (new custom shell arguments prompt test); `app::shell_identity_tests`: 14 passed; `app::workspace_tests`: 10 passed; `app::tab_strip_tests`: 10 passed; `app::persist::tests`: 1 passed; `app::detached_tests`: 9 passed.
  - Main binary shutdown test `shutdown_cleanup_does_not_overwrite_the_saved_shell_layout`: passed.
  - `git diff --check` clean (line-ending warnings only).
- Manual Windows verification:
  1. Open several shells in one pane (default shell plus `cmd.exe`/PowerShell via custom prompt, e.g. `"C:\Windows\System32\cmd.exe" /d /q`), reorder/activate a shell tab, split another pane with an independent shell, and leave one pane explicitly empty.
  2. Quit with the normal confirmation (Ctrl+G then Ctrl+C/Enter). Inspect `%USERPROFILE%\.gev\gevh\layout.conf`: shell tokens remain and field 7 contains `g=`, `s=`, `a=`, `t=`, `c=` as applicable. Restart gevh: pane arrangement/focus, exact tab order and active tab return; each shell gets a fresh process; the empty pane stays empty; a custom title/arguments/launch directory is reflected on the restored tab.
  3. Open a shell, run `cd` to another directory, quit/restart: the shell starts in the recorded launch directory, not the manually changed shell cwd (documented limitation).
  4. Restart with a saved shell whose executable is missing or invalid: the other tabs/panes still load; the missing tab shows `shell unavailable` with path/error and its saved config is retained on resave.
- Left over / limitations: no Notepad; no scrollback/process/environment/shell variable restoration; configured launch directory is persisted, not live shell cwd; no rename UI was added (optional title is preserved when configured programmatically); existing P6e final-tab session retention rule unchanged; no full regression suite/push/merge per instructions; PLAN.md/MAP.md untouched.
- Time spent by phase (approx): entry/record + investigation/root cause 4m; persistent config/restore/ownership/shutdown implementation 6m; focused tests + existing-test alignment 3m; formatted verification/record/commit 1m; total ~14m.

## Original prompt

Follow Flowork.md.

# Q4-P6f — Exact shell tab configuration persistence

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Starting implementation: `aaaea543c43b48c2c4ac7c25a4cedef787d69902`

Follow Flowork.md.

## Observed defect

The exact shell tabs in each pane are not restored after quitting and restarting gevh.

## Objective

Restore the complete restorable tab configuration of each pane, including shell identity, tab ordering and active selection, while creating fresh runtime shell processes.

Preserve the explicit empty-pane lifecycle introduced in Q4-P6e.

## 1. Investigation

Inspect the existing layout serialization and restoration paths.

Determine:

- What shell configuration is currently persisted.
- Why individual shell tabs are lost or replaced.
- Whether custom shell definitions survive restoration.
- How active tab selection is represented.
- How private and shared shell ownership is restored.
- Whether runtime ShellId values are incorrectly treated as persistent identities.
- How missing executables and failed shell launches are handled.
- Whether persistence occurs before or after shutdown cleanup removes shell state.

Also inspect the P6e session release rule that depends on whether the closed Session tab was the pane's final tab. Report whether this represents an intentional retention policy or accidental lifecycle coupling. Do not expand implementation scope without a demonstrated defect.

## 2. Persistent tab configuration

Persist sufficient configuration to restore:

- Pane arrangement and focus.
- Tab count and order within each pane.
- Active tab.
- Shell type and executable.
- Custom shell arguments.
- User-assigned tab names, where supported.
- Shell ownership and sharing relationships.
- Working directory, where reliably available.
- Explicit empty panes.
- Existing non-terminal tab configurations.

Separate persistent configuration from runtime shell identity.

Do not persist PTY handles, process IDs or runtime ShellId values as reusable process identities.

If multiple tabs intentionally share one shell, restore that relationship using one fresh shell rather than spawning independent copies.

Pane-owned shells must remain independent.

## 3. Restoration behavior

On startup:

- Recreate the saved pane layout.
- Restore tabs in their original order.
- Recreate configured shells using fresh PTYs.
- Restore active tab selection and pane focus.
- Preserve explicitly empty panes.
- Preserve existing Session and Detail restoration behavior without resurrecting closed session content.
- Do not silently substitute a different shell when the configured executable is unavailable.

A failed shell restoration must not prevent the remaining layout from loading.

Provide an understandable failure indication and preserve the intended configuration where practical.

## 4. Persistence safety

Maintain compatibility with existing layout files.

Use the existing persistence infrastructure where possible.

Ensure shutdown cleanup does not destroy the configuration before it is saved.

Do not serialize environment secrets, terminal input history or arbitrary runtime process state.

Distinguish a configured launch directory from the shell's current working directory. Do not claim to restore the latter unless it is reliably tracked.

Keep the representation extensible enough to support a future Notepad tab with its own persistent identity and configuration.

Do not implement Notepad in this task.

## 5. Verification

Reproduce the reported restoration defect.

Add focused permanent tests for:

- Multiple different shell tabs in one pane.
- Multiple panes with independent shell tabs.
- Multiple tabs sharing one shell.
- Custom executable and arguments.
- Tab ordering and active selection.
- Empty panes.
- Mixed Terminal, Session and Detail tabs.
- Missing shell executable or failed launch.
- Legacy layout compatibility.
- Repeated save/restore cycles.
- Closing a shell before saving.
- Shutdown persistence ordering.

Prefer configuration round-trip tests that do not require launching many real shell processes.

Run focused layout, shell identity, lifecycle and restoration tests.

Provide manual Windows verification steps.

## Scope boundaries

Do not implement:

- Notepad.
- Terminal scrollback restoration.
- Running process restoration.
- Shell variable or environment restoration.
- Session ingestion or semantic projection changes.
- Persistent session interpretation caching.
- A new general-purpose configuration framework.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies.
- No PLAN.md or MAP.md access or modification.
- No full regression suite.
- No push or merge.

Target duration: 10–15 minutes.

Commit locally and report exact implementation SHA, root cause, persistent representation, restoration behavior, ownership preservation, compatibility, focused test results, manual verification steps, limitations and time spent by phase.

## Requirements checklist

- [x] Reproduce shutdown ordering and shell configuration restoration defect.
- [x] Persist complete shell tab config separately from runtime ShellId.
- [x] Restore tab order/active/focus/empty panes/shared groups/fresh PTYs.
- [x] Preserve failure indication and legacy compatibility.
- [x] Add focused permanent tests and run focused suites.
- [x] Record, commit locally and report.
