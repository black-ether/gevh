- Outcome: Done. Closed on user instruction 2026-12-14; accepted without further changes.
- What changed: Every Terminal tab now belongs to the pane that opened it. Ctrl+R gives the focused pane its own shell; splitting gives the new pane its own; a saved layout or preset restores one owned shell per terminal slot. No user action creates a shell that two panes share.
- How: `App::insert_shell` now takes the owning pane and sets it, so no creation path can forget. Creation sites updated: Ctrl+R / custom shell, split, restore, and the managed launch. Pane strips, saved layouts and restore only count owned shells; an owner-less shell stays the explicit-attachment model for tests and future multi-window work. 235 library, 4 application and 1 integration test passed; formatting and strict Clippy passed; a release run showed each pane's `layout.conf` line listing only its own terminals and a relaunch restoring them unchanged.
- Left over: the ten opt-in reference/installed-harness tests were not rerun; Unix untested; physical acceptance pending. Behaviour change to confirm: because Ctrl+R terminals are now pane-owned, switching to a built-in layout or applying a preset releases them (layout replacement only preserves unowned shells, which nothing creates any more).
- Binary size: 2,508,800 → 2,509,312 bytes (`cargo build --offline --release --bin gevh`, Windows). No new dependency.

Agent: Coder S
Started: 2026-12-14T19:10:00+08:00
Completed: 2026-12-14T19:33:00+08:00

## Root cause

Pre-existing, not a regression from `81257e6`. The same code is present at `a46d6ab` (immediately
before tab persistence) and at `b9305e7` (before the presentation work):

```rust
fn try_open_shell(&mut self, shell: &Path) -> io::Result<()> {
    let tab = self.spawn_shell(shell)?;
    let shell_id = self.insert_shell(tab);      // tab.owner stays None
    self.set_kind(pane::Kind::Shell(shell_id));
    Ok(())
}
```

`PtyTab::owner` is `Option<PaneId>`, and `App::tab_is_open` treats `None` as "visible in every
pane" (`owner.is_none_or(|owner| owner == id)`). So a Ctrl+R shell — the only shell created without
an owner — was drawn in every pane's tab strip and, because the strip stores `Kind::Shell(ShellId)`
and input goes to `self.shells[&shell]`, every pane showing it typed into the same child process.
Splitting was never affected: `split_focused` sets `owner` on the shell it spawns.

Every user action that created or attached a shell, before this fix:

| Action | Path | Owner |
|---|---|---|
| `Alt+L` / `Alt+J` split | `split_focused` | new pane (independent) |
| `Ctrl+R` new shell | `try_open_shell` | **none — shared with every pane** |
| Shell type → Custom… | `submit_custom_shell` → `try_open_shell` | **none — shared** |
| `gevh --gev FILE` managed launch | `app/managed.rs` | pane (independent) |
| Restored/preset terminal slot | `open_restored_terminals` | pane (independent) |

Because the pane id stays the same when a pane is reopened, the symptom reads as "Terminal tabs in
different panels show and interact with the same shell": two panes each listed the same
`Shell(ShellId)` and both typed into one PTY.

`81257e6` did not create the sharing but added one path that leaned on it: `open_restored_terminals`
reused any shell the pane could see, including an owner-less one, instead of only shells the pane
owned. That reuse is gone.

## Requirements

- [x] Behaviour reproduced before changing code.
  - Where: `app::shell_identity_tests::every_terminal_tab_belongs_to_the_pane_that_opened_it`.
  - Evidence: failed with `pane A shows only the terminal it opened: left: 2, right: 1` — pane A listed pane B's Ctrl+R shell.
- [x] Compared against `a46d6ab` and `b9305e7`.
  - Where: `git show <rev>:src/app.rs`.
  - Evidence: `try_open_shell`, `insert_shell` and the `owner.is_none_or(...)` display rule are identical in both revisions and in HEAD before the fix.
- [x] Every newly created Terminal tab is independent.
  - Where: `App::insert_shell(tab, owner)` now demands the pane; `try_open_shell`, `split_focused`, `open_restored_terminals` and `app/managed.rs` pass it.
  - Evidence: `every_terminal_tab_belongs_to_the_pane_that_opened_it`, `nested_splits_each_own_their_terminal`.
- [x] Splitting cannot make two views share a shell.
  - Where: `split_focused` passes the new pane id.
  - Evidence: `nested_splits_each_own_their_terminal` checks `open_shell_tabs(pane) == [own shell]` for three nested panes.
- [x] Commands, working directories, environment and scrollback stay isolated.
  - Where: separate `PtyTab` per tab, plus the ownership rule.
  - Evidence: `terminals_in_two_panes_keep_working_directory_and_environment_separate` (real PTYs: `cd` to different temp dirs, `export` in one, no cross-visible output).
- [x] Independent foreground processes and interruption.
  - Where: keyboard routing unchanged; each pane's Ctrl+C reaches only its own child.
  - Evidence: `interrupting_one_terminal_leaves_the_other_alone` (`sleep 30` interrupted in one pane, the other keeps answering).
- [x] Closing one terminal leaves the other running.
  - Where: `close_focused_tab` → `remove_unused_shell`.
  - Evidence: `closing_one_terminal_keeps_the_other_running` (the closed shell is released, the other still echoes).
- [x] Restored layouts and presets keep independent ownership.
  - Where: `open_restored_terminals` reuses only `pane_terminals(pane)` (owned), and spawns the rest owned.
  - Evidence: `restored_and_preset_terminals_stay_with_their_pane`.
- [x] Zoom does not change terminal identity.
  - Where: `App::pane_areas` is presentation only.
  - Evidence: `zooming_a_pane_does_not_change_its_terminal` (same `ShellId`, same kind, scrollback intact across zoom).
- [x] Tab persistence and panel zoom preserved.
  - Where: unchanged formats and zoom state.
  - Evidence: the full suite passes, including `panel_tabs_survive_a_relaunch`, the preset and legacy-layout tests, and the zoom tests.
- [x] No new shared-terminal interface.
  - Where: the owner-less path is kept only as the existing internal model, created by `#[cfg(test)] insert_detached_shell`.
  - Evidence: no UI, key or command reaches it.

## Work log

### Reproduce and confirm the history

Built the regression first: split a pane, Ctrl+R twice, focus the other pane, Ctrl+R again, then
compare each pane's shell tabs. It failed with pane A listing two terminals. `git show` at `a46d6ab`
and `b9305e7` shows the same owner-less `insert_shell` call and the same `owner.is_none_or(...)`
display rule, so the implicit sharing predates both the presentation work and tab persistence. The
only thing persistence added was a restore path that could adopt such a shell, now removed.

### Make ownership structural

`App::insert_shell` now takes the owning `PaneId` and sets `PtyTab::owner` itself, so a caller cannot
create a shell without deciding who owns it. `split_focused` stopped setting the field by hand,
`try_open_shell` passes `self.layout.focus()`, `open_restored_terminals` passes the pane, and the
managed launch passes its pane. `#[cfg(test)] App::insert_detached_shell` is the only way to build an
owner-less shell, which keeps the existing explicit-attachment regressions meaningful without giving
any user action access to it.

`App::pane_terminals` now means "the terminals this pane owns", so pane strips, saved layouts and
restore reuse all count only owned shells. A detached shell is still displayed everywhere (that is
the explicit-attachment model), but it is never saved as a pane tab, never adopted on restore, and
never counted as one of a pane's terminals — a relaunch can no longer turn one shared shell into N
private copies.

The two layout-replacement tests that depended on `Ctrl+R` producing a shared shell now attach one
explicitly through `detached_terminal`, so they still cover the `retain(owner.is_none())` contract.

### Tests and verification

Seven tests were added: the ownership reproduction, working directory and environment isolation,
interrupt isolation, closing one terminal, nested splits, restore plus preset ownership, and zoom
identity. Two needed iteration while writing them: ConPTY drops input typed before a child settles,
so the tests wait for the terminal to go quiet (`wait_quiet`) before typing, and the working-directory
assertion now matches the directory name rather than the shell's path flavour.

- `cargo test --offline --all-targets`: 235 library, 4 application, 1 integration passed; 10 ignored opt-in.
- `cargo fmt --all -- --check` and `cargo clippy --offline --all-targets -- -D warnings`: clean.
- Release run (isolated `APPDATA`, real ConPTY, `pyte`): Ctrl+R in the Session pane, `Alt+L`, Ctrl+R in the new pane produced `0|terminal|||session,detail,answer,system,terminal|4` and `3|terminal||session,detail,answer,system|terminal,terminal|1`; the two prompt panes list no terminal at all. Relaunch rendered `bash` in the Session pane and `+ bash bash` in the split pane, with the other panes empty, and the file came back unchanged.

| Prompt item | Result |
|---|---|
| 1. Different ShellIds and shell processes | Passed: distinct ids and independent real PTYs |
| 2. Independent working directories | Passed: `cd` to two temp dirs, each pane reports its own |
| 3. Independent environment variables | Passed: `GEVH_PANE_VAR` set in one, empty in the other |
| 4. Independent output and scrollback | Passed: neither pane shows the other's output |
| 5. Independent foreground processes and interruption | Passed: `sleep 30` interrupted in one pane only |
| 6. Closing one while the other stays active | Passed: shell released, survivor echoes |
| 7. Multiple terminals across nested splits | Passed: three panes, one owned shell each |
| 8. Layout restoration and preset application | Passed: one owned shell per pane, not the same shell |
| 9. Panel zoom and restoration | Passed: same `ShellId` and scrollback across zoom |
| 10. Existing T1 input routing | Passed: the whole T1 regression set is in the green suite |

## Original prompt

# Fix — Independent Terminal Ownership

I discovered that Terminal tabs in different panels sometimes display and interact with the same underlying shell instead of operating independently.

## Investigation

Determine whether this behavior existed before the recent panel-tab persistence implementation (`81257e6`) or was introduced or expanded by it.

Compare the current implementation against:

- `a46d6ab` — immediately before tab persistence.
- `b9305e7` — before the recent presentation improvements.

Inspect terminal creation, shell ownership, panel splitting, Ctrl+R, tab creation, shell reuse, and layout restoration.

Reproduce the behavior and identify every user action that creates or attaches to a shared PTY.

Do not assume the persistence implementation is responsible.

## Desired behavior

Every newly created Terminal tab should represent an independent shell by default, regardless of which panel contains it.

- Opening Terminal in another panel creates an independent shell.
- Creating multiple Terminal tabs within one panel creates independent shells.
- Splitting a panel must not implicitly cause two Terminal views to share a shell.
- Switching between terminals must preserve their independent state.
- Commands, working directories, environment changes and scrollback must remain isolated.
- Closing one terminal must not terminate another.
- Restoring saved layouts and presets must preserve independent terminal ownership.
- Zooming and restoring panels must not change terminal identity.

Sharing an existing terminal may eventually be supported as an explicit attachment operation, particularly for future multi-window workspaces. It must not happen implicitly.

Do not introduce a new shared-terminal interface in this task.

## Verification

Use actual PTY processes to establish independence, not just distinct tab labels.

Verify:

1. Different ShellIds and underlying shell processes.
2. Independent working directories.
3. Independent environment variables.
4. Independent command output and scrollback.
5. Independent foreground processes and interruption.
6. Closing one terminal while another remains active.
7. Multiple terminals across nested splits.
8. Layout restoration and preset application.
9. Panel zoom and restoration.
10. Existing T1 input-routing behavior.

Preserve the newly implemented tab persistence and panel zoom features.

Do not begin the multi-session refactor or workspace-server implementation.

Record whether this was a pre-existing design issue, a recent regression, or both.

Commit the correction separately, build the release binary, and stop at awaiting evaluation.
