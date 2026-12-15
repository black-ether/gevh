# feat/terminal-detachment-recovery

- Agent: Coder S
- Started: 2026-12-15T15:43:06+08:00
- Completed: 2026-12-15T16:35:38+08:00

Baseline: `4faa877946...` on `l4-1a-session-ownership` (L4.1d.1 documentation tip; source unchanged from `a640852` and the verified `tasks/l4-1d1-final/` baseline). Reused `tasks/l4-1d1-final/` artifacts: lib inventory 319 names, release sizes `gevh.exe` 2,678,784, `bench.exe` 1,603,584, `inspect.exe` 501,760, eight `bench --dump` hashes, lib `309 passed / 0 failed / 10 ignored`.

## Report

- Outcome: done, awaiting evaluation. L4.1d.2 terminal detachment and recovery is
  implemented and verified; `main` is not merged and L4.1e is not started.
- What changed: added derived detached-terminal operations over existing
  `Workspace` terminal resources and `TabStrip` placement (`detach_terminal`,
  `detach_active_terminal`, `attach_terminal`, `terminate_terminal`) with no
  second collection. Closing a panel or applying a layout/preset now detaches
  displaced terminals; closing a Terminal tab still terminates it. Attached
  recovery UI lives in the existing tab menu (`d Detach`, `t Detached (N)`),
  with `#id title · status` rows, attach on Enter/click and terminate/dismiss
  on `x`/Delete/Backspace/`×`. The header reports `· N detached`; quit
  confirmation counts detached running terminals; exited output stays until
  dismissed. The misleading test-only `insert_detached_shell` helper is now
  `insert_shared_shell`; shared shells remain distinct from detachment.
- How: derived detached status by scanning `WindowState.tabs` for
  `TabKind::Shell(ShellId)` and filtering `Workspace.shells`/`missing_shells`;
  kept PTY processes and emulator/dimensions/scrollback untouched across detach
  and attach; retained displaced resources on layout replacement while saved
  slots reserve fresh IDs and spawn fresh processes; added 10 focused tests
  (nine real-PTY detachment regressions plus one managed-monitoring test) and
  updated four lifecycle contract tests; ran the final gate and all eight
  `bench --dump` comparisons byte-identical to baseline.
- Left over: no failures or unverified items in the final gate. Intentional
  lifecycle changes are documented in README, docs/TERMINAL.md,
  docs/SESSION-IMPORT.md and MAP.md: panel close/layout replacement no longer
  terminates pane-owned shells (they detach), the tab menu has two extra rows
  plus the detached submenu, the header shows a detached count, and quit text
  changes when detached running terminals exist. Default no-terminal frames
  remain byte-identical. Test-only shared-shell release and reserved
  `pending_shells` behavior remain separate. No unrelated maintenance was
  investigated.
- Binary size: `gevh.exe` 2,678,784 → 2,686,464 (+7,680, +0.29%);
  `bench.exe` 1,603,584 → 1,616,384 (+12,800, +0.80%); `inspect.exe` 501,760 →
  501,760 (unchanged). Before/after command: `cargo build --release` at
  `4faa877` (source identical to `tasks/l4-1d1-final/`) and the final worktree;
  measurements in `tasks/l4-1d2-final/sizes.txt`.

## Requirements

- [x] Terminal lifecycle: detach removes the tab without destroying its process; attach displays a detached terminal in the focused panel; terminate removes the resource and shuts down its process.
  - Where: `src/app/terminals.rs` (`detach_terminal`, `detach_active_terminal`, `attach_terminal`, `terminate_terminal`; `remove_unused_shell` now delegates to `terminate_terminal`); `src/app/tabs.rs` (`remove_tab` visibility, `open_tab_for_kind` refuses private/detached placement).
  - Evidence: `app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`, `panel_closure_detaches_every_terminal_in_the_panel`, `explicit_termination_removes_only_the_target_terminal`.
- [x] Required behavior: closing a Terminal tab terminates; closing a panel detaches its terminals; applying a layout or preset detaches displaced terminals; opening a new Terminal tab spawns an independent process; exiting gevh terminates workspace-owned processes.
  - Where: `src/app/tabs.rs` (`close_focused_tab`), `src/app/panes.rs` (`close_focused_pane`), `src/app/persist.rs` (`replace_layout`), `src/app/terminals.rs` (`open_shell_with`/`insert_shell`), existing `PtyTab` drop path.
  - Evidence: existing `closing_one_terminal_keeps_the_other_running` and `terminal_tabs_reference_shells_and_occupy_one_strip`; updated `closing_a_pane_detaches_its_owned_shell_and_only_unselected_active_shared_shell`, `splitting_opens_one_real_shell_tab_and_closing_the_pane_detaches_it`, layout/preset tests; `application_exit_terminates_detached_processes` (delayed marker file absent after drop).
- [x] Derive detached status from absence of tab placement; no separate authoritative detached collection or implicit terminal sharing.
  - Where: `src/app/terminals.rs` (`shell_placed`, `detached_terminals`, `detached_count`, `detached_terminal_entries`, `detached_running_count`); `src/app/tabs.rs` (`open_tab_for_kind` excludes detached/private shells); `src/app/workspace.rs` unchanged resource maps.
  - Evidence: `tasks/l4-1d2-final/detachment-audit.txt` (no detached resource field; `detached_terminals` scans `shell_placed`); `app::detached_tests::layout_replacement_detaches_old_processes_and_spawns_fresh_slots` (reserved slots not detached); `app::tab_strip_tests::every_terminal_tab_resolves_its_own_shell_without_mirroring` and `terminal_tabs_reference_shells_and_occupy_one_strip` still pass.
- [x] Distinguish the test-only sharing mechanism from real detachment; rename misleading helpers.
  - Where: `src/app/terminals.rs` (`insert_shared_shell`; comment distinguishes test-only sharing from detached absence); `src/app/layout_tests.rs` (`shared_terminal` helper); `src/app/shell_identity_tests.rs` comment/helper.
  - Evidence: audit has no `insert_detached_shell`, `detached_terminal` helper or detached resource field matches; `layout_tests`/`shell_identity_tests` shared-shell lifecycle tests pass.
- [x] Recovery interface in existing tab menu: list detached terminals by identity, title and status; attach; terminate or dismiss; explicitly detach an attached terminal; count in an existing status area; detached running terminals in quit confirmation; retain exited output until explicitly dismissed.
  - Where: `src/ui.rs` (tab menu rows, detached submenu, `×` cell, header `· N detached`, quit confirmation); `src/app/input_key.rs`/`input_mouse.rs` (`d`/`t`/Enter/`x`/Delete/Backspace and mouse rows); `src/app/terminals.rs` (`open_detached_menu`, `choose_detached`, `detach_from_tab_menu`, `detached_terminal_entries`); `src/app.rs` (`DetachedMenu`, `HitRects.detached_menu`).
  - Evidence: `tab_menu_lists_detached_terminals_and_attaches_and_dismisses` (keyboard, identity/title/status, detach row, x dismiss), `tab_menu_mouse_paths_attach_and_dismiss_detached_terminals` (row attach, `×` dismiss, detach row click), `exited_output_is_retained_until_dismissed_and_reported_in_status_and_quit` (status running/exited, header `2 detached`, quit `1 detached terminal running`, output retained until dismissal).
- [x] Reattachment preserves original ShellId, process, emulator state and available scrollback.
  - Where: `src/app/terminals.rs` (`attach_terminal` only adds a fresh tab; no spawn/reset); `src/app/ui.rs` PTY rendering unchanged.
  - Evidence: `process_and_output_survive_detachment_and_reattachment_recovers_the_terminal` asserts same `ShellId`, live process, same stored dimensions, pre/post output, emulator scrollback history, and reattachment through identity lookup.
- [x] Background operation and persistence: detached terminals continue PTY output and retain last effective dimensions; managed monitoring continues across detach/reattach; termination preserves recorded session history and drain semantics; layout format and validation-before-spawn preserved; saved slots spawn fresh processes; detached processes not persisted across restarts.
  - Where: `src/app/terminals.rs` (`has_terminals` includes detached; no detach draw/resize path), `src/app/managed.rs` (`poll_managed` polls workspace shell by `ShellId`), `src/app/persist.rs` (`replace_layout` retains resources, `restore_layout`/`open_restored_terminals` unchanged format/validation), `src/app/workspace.rs` (`LiveBinding` shell association unchanged).
  - Evidence: `process_and_output...` (detached output + dimensions), `managed::tests::monitoring_continues_while_detached_and_after_reattachment` (snapshot updates while detached, same binding after attach, ends with preserves snapshot), `managed::tests::sequential_and_disconnected` (terminate drains to Disconnected, current session/snapshot preserved), `invalid_layouts_leave_attached_and_detached_resources_unchanged`, existing layout format/round-trip suites pass, `layout_replacement...` asserts fresh processes/IDs and detached not in saved layout/new app.
- [x] Focused real-PTY verification: process/output survive detachment; reattachment recovers original terminal; panel closure and layout replacement preserve processes; explicit termination affects only intended terminal; managed monitoring continues while detached; invalid layouts leave resources unchanged; app exit cleans up detached processes; reserved restoration slots distinct from detached resources.
  - Where: new `src/app/detached_tests.rs` (nine tests) and `src/app/managed.rs` (one new test).
  - Evidence: `cargo test --all-targets` final log: lib 319 passed / 0 failed / 10 ignored; main 4 passed; `duration_terminal` 1 passed; bench/inspect 0. Focused run logs retained for repeat checks (`tasks/l4-1d2-final/`).
- [x] Final gate: `cargo test --all-targets`, strict Clippy, formatting, release build, eight benchmark comparisons; document intentional rendering and lifecycle changes.
  - Where: `tasks/l4-1d2-final/{test.log,clippy.log,fmt.log,build.log,dump-final.sha256,sizes.txt,test-inventory.txt}`; docs updated in `README.md`, `docs/TERMINAL.md`, `docs/SESSION-IMPORT.md`, `MAP.md`.
  - Evidence: tests exit 0 (lib 319/0/10, main 4, duration_terminal 1); Clippy exit 0; fmt check exit 0; release build exit 0; eight dump SHA-256 hashes identical to `tasks/l4-1d1-final/dump-final.sha256` (diff empty); inventory 319 → 329 (10 added, 4 renamed, none deleted); sizes recorded above.
- [x] Update MAP.md, PLAN.md and task record with physical acceptance checklist; commit and push; stop at awaiting evaluation.
  - Where: `MAP.md` (L4.1d.2 checkpoint, module/contract notes, footprint), `PLAN.md` (L4.1d.2 line), this record, physical checklist below.
  - Evidence: implementation/docs commit `50618de` on `l4-1a-session-ownership` pushed to `origin` (`4faa877..50618de`) plus this status update commit; working tree clean; no merge to `main`; L4.1e not started.

## Deliverable details

### Lifecycle and ownership

- `Workspace` keeps owning `shells: BTreeMap<ShellId, PtyTab>`,
  `missing_shells: BTreeMap<ShellId, MissingShell>`, monotonic `ShellId`
  allocation and the test-only `shared: BTreeSet<ShellId>`. No detached
  resource collection was added.
- `App::detached_terminals` derives the list from `Workspace` resources with no
  `TabKind::Shell(ShellId)` placement in `WindowState.tabs`; `pending_shells`
  restoration slots are intentionally not resources and never appear.
- Detach removes one explicit Shell tab (adding a Detail fallback if the strip
  becomes empty) and preserves the `PtyTab`, parser, scrollback offset and last
  size. Attach adds and activates a fresh explicit tab in the focused pane for
  an unplaced existing resource without spawning. Terminate removes every
  explicit tab for the id and drops the workspace resource, which kills the
  child through `PtyTab`'s existing `Drop`.
- Closing a Terminal tab still calls the terminate path. Closing a panel
  removes its strip and leaves pane-owned terminals (including hidden and
  failed-start resources) detached; the test-only shared set keeps its
  unselected-release rule. Layout replacement clears strips without dropping
  terminal resources or `missing_shells`; saved terminal slots reserve fresh
  `ShellId`s and `open_restored_terminals` spawns fresh processes, while
  detached processes are omitted from serialization and never persist.
- Managed monitoring keeps following the same `LiveBinding.shell`; detaching
  leaves polling active, reattaching does not replace the binding, and
  termination makes the existing poll path observe a missing shell and drain
  while leaving the `SessionRecord`, snapshot and recorded history intact.

### Recovery interface and rendering changes

- Existing tab menu gains two rows: `d Detach` (active terminal in the pane;
  dimmed when the active tab is not a terminal) and `t Detached (N)`. The
  detached submenu lists `#<ShellId> <title> · <status>` for running, exited
  and unavailable resources; Enter or row click attaches, `x`/Delete/Backspace
  or the row's `×` terminates/dismisses, Up/Down/scroll move the selection.
- Header appends ` · N detached` only while detached resources exist. Quit
  confirmation changes to `Quit? N detached terminal(s) running · Enter/Y yes ·
  N/Esc cancel` when any detached process is still running. Exited output stays
  in the workspace PTY and is shown again after attachment until dismissed.
- Default frames with no detached resources and existing menu layouts remain
  byte-identical across the eight benchmark dumps; the new rows/submenu, header
  suffix and quit text are the intentional rendering changes.

### Verification evidence

Final gate in `tasks/l4-1d2-final/`:
- `cargo test --all-targets` exit 0: lib `319 passed; 0 failed; 10 ignored` across `329 tests`; `main` `4 passed`; `duration_terminal` `1 passed`; bench/inspect 0.
- `cargo clippy --all-targets -- -D warnings` exit 0.
- `cargo fmt -- --check` exit 0.
- `cargo build --release` exit 0; sizes `gevh.exe` 2,686,464, `bench.exe` 1,616,384, `inspect.exe` 501,760.
- Eight `bench --dump` configurations (`defaults`, `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`) match `tasks/l4-1d1-final/dump-final.sha256` byte for byte (`diff -u` empty).
- Inventory 319 → 329 names: nine `app::detached_tests::*` and one managed-monitoring test added; four existing contract tests renamed for the detachment lifecycle; none deleted (`test-inventory.txt`).
- `detachment-audit.txt` records the absence of a detached resource collection and misleading helper names, and the derived-status/terminate/attach implementation.

## Physical acceptance checklist

1. Build/run `cargo run --release`, open a terminal (`Ctrl+R`), run `echo KEEP_ME`. Right-click a tab and press `d` (or click `d Detach`). The tab disappears, the header shows `· 1 detached`, and no error occurs.
2. Right-click a tab, press `t` (or click `t Detached (1)`). The popup lists the terminal as `#<id> <title> · running`; press Enter or click the row. It reattaches in the focused pane with the same output and scrollback.
3. Run `exit` in that shell, detach it again, and inspect `t`: status shows `exited` and `KEEP_ME` remains visible when reattached. Press `x` (or click the row's `×`) to dismiss it; the header count drops and the entry disappears.
4. Split a pane with `Alt+L`, run a marker in the split shell, then press `Ctrl+W` to close the pane. The shell process remains alive and appears in the detached list; attach it and verify the marker output is still present.
5. Save a layout preset with a terminal tab, apply the built-in **Single** layout (old terminal detaches), then apply the saved preset. A fresh shell opens with a different identity; the old detached terminal keeps its own output and the detached list shows it.
6. Attempt an invalid layout file/preset. The current layout, attached terminals and detached entries remain unchanged.
7. With a detached running terminal, press `Ctrl+G`, then `Ctrl+C`: the quit prompt reports the detached running count. Confirm quit and verify the detached child process is gone (no orphan in Task Manager/process list).
8. In a managed session (`gevh --gev FILE`, or ordinary gev recording), detach the shell tab and append activity to its recording: polling/status continues. Reattach it, then terminate it by closing its tab or dismissing the detached entry; the recorded snapshot remains readable and the binding drains/disconnects as before.

## Original prompt (verbatim)

# L4.1d.2 — Terminal Detachment and Recovery

Continue from the completed L4.1d.1 tip on `l4-1a-session-ownership`, implementation commit `a640852` or its documentation descendant.

Read the previous task record, MAP.md and PLAN.md.

## 1. Objective

Allow terminal processes to survive the removal of their presentation while remaining accessible and explicitly terminable.

Use the existing Workspace terminal resources and explicit TabStrip placement. Do not introduce another ownership layer.

## 2. Terminal lifecycle

Implement three distinct operations:

- Detach: remove the terminal tab without destroying its process.
- Attach: display an existing detached terminal in the focused panel.
- Terminate: remove the terminal resource and shut down its process.

Required behavior:

- Closing a Terminal tab terminates its process.
- Closing a panel detaches its terminals.
- Applying a layout or preset detaches displaced terminals.
- Opening a new Terminal tab spawns an independent process.
- Exiting gevh terminates workspace-owned processes.

Derive detached status from the absence of tab placement.

Do not introduce a separate authoritative detached-terminal collection or implicit terminal sharing.

Distinguish the existing test-only sharing mechanism from actual terminal detachment. Rename misleading helpers where necessary.

## 3. Recovery interface

Extend the existing tab menu with minimal functionality:

- List detached terminals by identity, title and status.
- Attach an existing terminal.
- Terminate or dismiss a detached terminal.
- Explicitly detach an attached terminal.

Display a detached-terminal count in an appropriate existing status area.

Include detached running terminals in quit confirmation.

Retain exited terminal output until explicitly dismissed.

Reattachment must preserve the original ShellId, process, emulator state and available scrollback.

## 4. Background operation and persistence

Detached terminals must continue processing PTY output and retain their last effective dimensions.

Managed-session monitoring must continue through detachment and reattachment.

Terminal termination must preserve recorded session history and existing drain semantics.

Preserve layout format and validation-before-spawn behavior.

Saved terminal slots continue spawning fresh processes. Do not silently reuse detached terminals.

Do not persist detached processes across application restarts.

## 5. Verification and delivery

Use focused real-PTY tests to prove:

- Process and output survive detachment.
- Reattachment recovers the original terminal.
- Panel closure and layout replacement preserve running processes.
- Explicit termination affects only the intended terminal.
- Managed-session monitoring continues while detached.
- Invalid layouts leave existing resources unchanged.
- Application exit cleans up detached processes.

Separate reserved restoration slots from actual detached terminal resources.

Run the final all-target tests, strict Clippy, formatting, release build and eight benchmark comparisons. Document intentional rendering and lifecycle changes.

Reuse L4.1d.1 verification artifacts where applicable.

Update MAP.md, PLAN.md and the task record. Include a physical acceptance checklist.

Commit and push.

Stop at awaiting evaluation. Do not merge or begin L4.1e.

Out of scope: session retention, concurrent ingestion, terminal recording, multi-window support, IPC and native gev integration.
