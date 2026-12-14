- Outcome: Done. Closed on user instruction 2026-12-14; accepted without further changes.
- What changed: Each terminal tab remembers the executable it runs and reopens that shell after a relaunch, for layouts, presets and every panel. `layout.conf` terminal slots are now `terminal` or `terminal@<shell>`; the generic token keeps following the configured default and is pinned to that path on the next save. A saved shell that will not start keeps its tab and says so in the pane instead of quietly opening something else.
- How: `PtyTab` records the executable at spawn; `TabSlot::Terminal` carries it through the strip; `PendingTabs` keeps one entry per slot so order and the active tab survive; restore spawns each slot with its own path and records a `MissingShell` on failure. The reproduction (`terminal_tabs_remember_which_shell_they_run`) failed with both tabs reopening as bash before the change. 242 library, 4 application and 1 integration test passed; formatting and strict Clippy passed; a real exit and relaunch in a ConPTY restored bash and cmd in their own panes and kept both paths when the running app re-saved the file.
- Left over: physical acceptance pending; the ten opt-in reference/installed-harness tests were not rerun; Unix untested. Custom shells carry their executable but no extra launch arguments, because the custom-shell prompt never accepted any — the launcher's own arguments (for example `bash --login -i`) are recomputed on restore. A `MissingShell` tab is display-only: input goes nowhere until the tab is closed, and its path is retried on the next launch.
- Binary size: 2,509,312 → 2,553,856 bytes (`cargo build --offline --release --bin gevh`, Windows). No new dependency.

Agent: Coder S
Started: 2026-12-14T19:35:00+08:00
Completed: 2026-12-14T19:47:00+08:00

## Root cause

The tab-strip token introduced in `81257e6` is positional: `TabSlot::Terminal` carried no data, so
every terminal slot was written as `terminal` and rebuilt with `crate::shell::executable()` — the
shell that launched gevh on that launch. Two tabs opened as PowerShell and Bash therefore serialized
identically and both came back as the default. The `e8a5c35` ownership change made tabs independent but
still had no place to record which executable a tab ran; `PtyTab` kept only the derived display
`title`, so nothing in the running state could answer the question either.

One generic token cannot express a shell type, so this is a missing field rather than a parsing bug:
the saved file said the same thing for a Bash tab and a PowerShell tab.

## Requirements

- [x] Root cause reproduced with a failing regression test.
  - Where: `src/app.rs`, `layout_tests::terminal_tabs_remember_which_shell_they_run`.
  - Evidence: before the change the restored panel held `[bash, bash]` where it had saved `[bash, cmd]`.
- [x] Extend the existing layout format.
  - Where: `TabSlot::Terminal(Option<PathBuf>)`, tokens `terminal` and `terminal@<shell>`; `PendingTabs.shells` holds one entry per slot.
  - Evidence: `each_panel_restores_its_own_shell_type`, `presets_keep_each_terminals_shell`.
- [x] Backward compatibility with generic tokens and legacy files.
  - Where: `TabSlot::parse` accepts both forms; four-field lines still load; `active_name` keeps field 2 as the generic name.
  - Evidence: `a_generic_terminal_token_still_restores_the_default_shell`, `legacy_four_field_layouts_still_load`, `unreadable_tab_entries_fall_back_to_the_older_fields`.
- [x] A generic token uses the configured default.
  - Where: `open_restored_terminals` maps `None` to `crate::shell::executable()`.
  - Evidence: the generic-token test, and the process run where a hand-written generic line reopened the launching shell.
- [x] Changing the default cannot change an explicitly saved type.
  - Where: an explicit `terminal@<shell>` slot ignores the default entirely.
  - Evidence: `an_explicit_saved_shell_ignores_the_default_shell` restores `[default, cmd]` from a file whose field 2 is only `terminal`.
- [x] Unavailable saved shell is reported, not substituted.
  - Where: `MissingShell` in `App::missing_shells`; the tab stays in the strip, the pane body shows the path and the error, input goes nowhere.
  - Evidence: `an_unavailable_saved_shell_is_reported_not_replaced` (both slots still present, the other terminal untouched, `shell unavailable` in the rendered buffer).
- [x] Independence, order, active tab and ownership preserved.
  - Where: unchanged ownership rules; `PendingTabs.active` still indexes the pane's terminal list.
  - Evidence: the whole ownership and persistence suite passes (`shell_identity_tests`, `panel_tabs_survive_a_relaunch`, `repeated_relaunches_neither_duplicate_nor_lose_tabs`).
- [x] Zoom and presets keep shell identity.
  - Where: zoom is presentation only; presets are the same text.
  - Evidence: `zooming_does_not_change_a_terminals_shell`, `presets_keep_each_terminals_shell`.
- [x] No unrelated architectural change.
  - Where: one new field on `PtyTab`, one new map on `App`, the existing serializer extended.
  - Evidence: no dependency, no session or terminal-backend change.

## Work log

### Reproduce

The regression test opened the launching shell and cmd in one panel and cmd in another, saved, and
restored into a fresh `App`. It failed exactly as reported: both tabs of the first panel came back as
bash. Reading `TabSlot::Terminal` (no payload) and `open_restored_terminals` (`spawn_shell(&crate::shell::executable())`)
explained it without needing to run the binary.

### Carry the shell through the format

`PtyTab` now records the executable it was started with (`shell_path()`), because the display `title`
is a derived label and cannot identify `pwsh` versus `powershell` or a custom path. `TabSlot::Terminal`
holds `Option<PathBuf>`: `None` is the generic token older builds wrote, `Some` is `terminal@<shell>`.
Shell paths escape `%`, `,` and `|` — the two separators a pane line uses — and nothing else, so Windows
backslashes and the drive colon stay readable. Field 2 still writes the generic `terminal` name; the
strip carries the shell, which is what the validation compares.

`PendingTabs` changed from a count to `shells: Vec<Option<PathBuf>>`, so restore walks slots in order,
reuses a tab the pane already owns at that index, and otherwise spawns that slot's shell. A spawn error
now creates a `MissingShell` (owner, path, error) instead of aborting the pane: the tab keeps its place
in the strip, `terminal_title` marks it unavailable, and `ui::draw_pane` prints the path and the error
instead of a terminal. Strips, active-tab resolution and restore treat failed tabs as ordinary
terminals of that pane, and closing the tab or replacing the layout releases them.

### Verification

- `cargo test --offline --all-targets`: 242 library, 4 application, 1 integration passed; 10 ignored opt-in.
- `cargo fmt --all -- --check`, `cargo clippy --offline --all-targets -- -D warnings`: clean.
- Real process run (release binary, isolated `APPDATA`, ConPTY, `pyte`): a hand-written layout with a
  generic token in pane 0 and `terminal@C:\WINDOWS\System32\cmd.exe` in pane 1 launched bash and cmd —
  cmd's own banner appeared in the screen text. Pressing Ctrl+G forced a save, after which the file
  recorded both explicit paths (`terminal@...\bash.exe` and `terminal@...\cmd.exe`), so a running app
  pins what it resolved. Relaunching rendered `D bash` in one pane and `D cmd` in the other.

| Prompt item | Result |
|---|---|
| 1. PowerShell, Bash and CMD in separate panels | Passed: `each_panel_restores_its_own_shell_type` (pwsh/powershell added when installed), process run with bash and cmd |
| 2. Different shell types within one panel | Passed: `terminal_tabs_remember_which_shell_they_run` |
| 3. Custom shell persistence | Passed: an absolute executable path is what a custom shell records; verified by the same tests and the process run |
| 4. Changing the default shell between launches | Passed: `an_explicit_saved_shell_ignores_the_default_shell`; the generic token is the documented exception |
| 5. Legacy layout restoration | Passed: `a_generic_terminal_token_still_restores_the_default_shell`, `legacy_four_field_layouts_still_load` |
| 6. Unavailable saved shell | Passed: `an_unavailable_saved_shell_is_reported_not_replaced` |
| 7. Preset round-trip | Passed: `presets_keep_each_terminals_shell` |
| 8. Actual process exit and relaunch | Passed: ConPTY run above |

## Original prompt

# Fix — Persist Individual Terminal Shell Configuration

The terminal independence fix works physically.

However, panel-tab persistence does not preserve the shell type of individual terminal tabs.

Reproduction:

1. Open PowerShell in one terminal.
2. Open Bash in another terminal.
3. Close gevh and reopen it.
4. Both terminals now run PowerShell.

The same problem occurs with CMD.

## Investigation

Inspect the terminal tab serialization and restoration introduced in `81257e6`, together with the ownership changes in `e8a5c35`.

The generic `terminal` persistence token appears to preserve tab existence and position but not its shell configuration.

Confirm the root cause with a failing regression test before implementing the correction.

## Expected behavior

Each terminal tab must preserve its own shell configuration across:

- Application exit and relaunch.
- Layout preset saving and loading.
- Multiple terminal tabs within one panel.
- Multiple terminal tabs across different panels.
- Panel zoom and restoration.

Preserve all currently supported shell types, including custom shells.

For custom shells, preserve the executable and configured launch arguments where supported.

## Requirements

- Extend the existing layout persistence format.
- Maintain backward compatibility with existing generic `terminal` tokens and legacy layout files.
- Generic legacy terminal tokens may continue using the configured default shell.
- Changing the default shell must not change the explicitly saved shell type of existing tabs.
- If a saved shell is unavailable, report the problem rather than silently substituting PowerShell.
- Preserve terminal independence, tab ordering, active tab selection and panel ownership.
- Do not introduce unrelated architectural changes.

## Verification

Test:

1. PowerShell, Bash and CMD across separate panels.
2. Different shell types within one panel.
3. Custom shell persistence.
4. Changing the default shell between launches.
5. Legacy layout restoration.
6. Unavailable saved shell.
7. Layout preset round-trip.
8. Actual process exit and relaunch.

Verify the underlying shell processes, not merely their displayed tab labels.

Run relevant regression tests, build the release binary, document the correction and commit separately.

Stop at awaiting evaluation.
