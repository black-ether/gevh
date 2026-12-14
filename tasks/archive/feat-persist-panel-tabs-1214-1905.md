- Outcome: Done. Closed on user instruction 2026-12-14; evaluation accepted without changes.
- What changed: A saved layout now carries every panel's whole tab strip — order, duplicates, the active tab and the default tabs that were closed — and terminal tabs come back as fresh shells in the same positions. `layout.conf` lines gained two fields; the original four keep their meaning.
- How: The old writer recorded only the active tab's name, the extra Session-tab indices and the closed defaults, so terminals (which have no name) and any inactive terminal were unrepresentable. `panel_tabs_survive_a_relaunch` reproduced that before the fix. Restore is now two steps: `App::restore_layout` parses, and `App::open_restored_terminals` starts the shells, so preset validation still never spawns a process. 228 library, 4 application and 1 integration test passed; formatting and strict Clippy passed; a real exit-and-relaunch of the release binary came back tab for tab and re-saved the identical file.
- Left over: physical acceptance in the user's own terminal, and the ten opt-in reference/installed-harness tests were not rerun. A shell shared across panes (`Ctrl+R`, no owner) is restored as one private shell per pane: the file records tabs per pane, so it cannot express sharing. Unix untested.
- Binary size: 2,441,216 → 2,508,800 bytes (`cargo build --offline --release --bin gevh`, Windows). No new dependency.

Agent: Coder S
Started: 2026-12-14T18:47:00+08:00
Completed: 2026-12-14T19:11:00+08:00

## Root cause

`App::current_layout_preferences` wrote one line per pane as `id|active|extra|hidden`:

- `active` was the *name* of the configured tab, from `pane::Kind::config_name`;
- `extra` was the list of extra Session-tab indices;
- `hidden` was the list of closed default tabs.

`pane::Kind::Shell` deliberately returns no config name, so a terminal could not be named at all. The
consequences, reproduced by `panel_tabs_survive_a_relaunch` before the fix:

1. Terminals were never written. Panels B and C came back with `["detail"]` and `["session","detail"]`
   instead of `["detail","terminal","terminal"]` and `["session","detail","terminal"]`.
2. A pane whose active tab was a terminal fell back to another tab's name (`configured_kind()
   .config_name().or_else(first open tab)`), so the active tab silently became Detail after a relaunch.
3. Even the *set* of open terminals was lost, not just their identity: nothing in the format could say
   "this pane owns two terminals".
4. `App::restore_layout` only rebuilt `kinds`, `session_tabs` and `closed_tabs`, and nothing spawned
   shells, because `restore_layout` is also used to validate preset bodies in a throwaway `App` and must
   not start processes.

Split geometry, ratios, focus and the closed-default set were already correct; the loss was confined to
the tab strip, which is why the layout looked "mostly" restored.

## Requirements

- [x] Root cause reproduced before changing code.
  - Where: `src/app.rs`, `layout_tests::panel_tabs_survive_a_relaunch`.
  - Evidence: the pre-fix failure showed `["detail"]` and `["session","detail"]` where the saved strips were `["detail","terminal","terminal"]` and `["session","detail","terminal"]`.
- [x] Extend the existing persistence mechanism.
  - Where: `layout.conf` pane lines only; no new file, key or config system.
  - Evidence: `App::current_layout_preferences` / `App::restore_layout` remain the single reader and writer.
- [x] Preserve backward compatibility with existing layout files.
  - Where: `parse_pane_tabs` accepts 4-field or 6-field lines; the original fields keep their meaning.
  - Evidence: `legacy_four_field_layouts_still_load`, plus `main::legacy_layout_only_seeds_a_missing_shared_workspace` and the existing preset/layout tests.
- [x] Manually closed tabs do not reappear.
  - Where: `closed_tabs` is derived from the strip (defaults absent from it) and still written in field 4.
  - Evidence: `closed_default_tabs_stay_closed_across_a_relaunch` checks two closed defaults across two cycles.
- [x] Multiple tabs of the same type within one panel.
  - Where: any number of `terminal` tokens per line; Session tabs listed by index.
  - Evidence: `session_tab_duplicates_and_active_index_survive` (two Session views and two terminals), `panel_tabs_survive_a_relaunch` (two terminals).
- [x] Default tabs distinguished from user-created tabs.
  - Where: defaults are recognised by name and remembered by absence; user tabs are explicit tokens.
  - Evidence: the closed-default test and the duplicate test run together in the suite.
- [x] Panel zoom cannot overwrite the saved layout.
  - Where: `current_layout_preferences` reads `layout`, `kinds`, `session_tabs`, `closed_tabs` and `shells` only; it never consults `zoom` or `pane_areas`.
  - Evidence: `saving_while_zoomed_keeps_the_split_layout`, and the process run below where `layout.conf` was byte-identical while zoomed.
- [x] Invalid or missing entries handled gracefully.
  - Where: `parse_pane_tabs` falls back to fields 2-4 when the strip is unreadable; a line that is neither 4 nor 6 fields still rejects the file as before.
  - Evidence: `unreadable_tab_entries_fall_back_to_the_older_fields`.
- [x] Presets persist the same way.
  - Where: preset bodies are the same text; `App::choose_layout` now calls `open_restored_terminals` after applying one.
  - Evidence: `presets_carry_their_panels_tabs`.
- [x] No terminal process, scrollback, recording, selection or multi-session persistence.
  - Where: only tab slots are restored; scroll offsets, selections, pins and playback state stay per launch.
  - Evidence: the diff touches no scrollback, reader or session code; `restored` shells are ordinary `spawn_shell` processes.

## Work log

### Reproduce the loss

A regression test built three nested panes — `[session,detail,answer,system]`, `[detail,terminal,terminal]`, `[session,detail,terminal]` — saved, restored into a fresh `App`, and compared the strips. It failed with `["detail"]` and `["session","detail"]`, and the active tab of the terminal pane had become `detail`. Two earlier iterations of the test were wrong about the default tab set (a split pane starts with every default closed, and a fresh pane 0 keeps all four open), which the failure output corrected.

### Serialize the whole strip

`TabSlot` writes each tab as `session`, `session-N`, `detail`, `answer`, `system` or `terminal`. Every terminal shares one token because a shell identity is per launch; order carries the rest. `App::pane_tab_slots` builds the list from open state, not from the drawn set, so a read-only import still remembers Answer and System and the same file restores its demo tabs. `App::active_tab_index` resolves the active position by shell identity, which is what keeps the *second* terminal active rather than the first.

Pane lines became `id|active|extra|hidden|tabs|active_index`. Fields 2-4 are unchanged so an older file reads exactly as before, and a save upgrades those lines in place.

### Restore without starting processes

`App::restore_layout` validates the strip against fields 2-4 (active name, Session indices, closed set) and stores `pending_shells`. `App::open_restored_terminals` then spawns the terminals in strip order, reusing shells that already serve the pane (shared tabs with no owner) so a relaunch cannot duplicate them, and binds the active one. `main` calls it after restoring the workspace file; `App::choose_layout` calls it after applying a preset. Structural changes and `invalidate_pane_geometry` clear the plan.

Two existing tests encoded the old behaviour and were updated rather than weakened: layout restoration now has a visible second step (`open_restored_terminals`), and applying a preset that contains terminals is expected to create them.

### Verification

- `cargo test --offline --all-targets`: 228 library, 4 application, 1 integration passed; 10 ignored opt-in.
- `cargo fmt --all -- --check` and `cargo clippy --offline --all-targets -- -D warnings`: clean.
- Real process run (release binary, isolated `APPDATA`, real ConPTY, `pyte` screen):
  1. Launched, `Alt+L` split, `Ctrl+R` extra terminal, `Ctrl+D` Detail: `layout.conf` wrote four panes with six-field lines, the focused one `3|detail||session,answer,system|detail,terminal,terminal|0`.
  2. `Alt+Z` painted the zoom badge and left the file byte-identical; quitting wrote nothing either.
  3. Relaunched: the screen showed `+  D   bash   bash` in that pane and the other three panes with their strips, no `ZOOM`.
  4. Relaunch re-saved a byte-identical `layout.conf`, so nothing was duplicated or lost by the round trip.

| Prompt item | Result |
|---|---|
| 1. Multiple panels with different tab types | Passed: `panel_tabs_survive_a_relaunch`, process run |
| 2. Multiple tabs of the same type | Passed: two terminals and two Session views |
| 3. Custom tab ordering | Passed: creation order preserved for Session views and terminals |
| 4. Active tab in every panel | Passed: active token compared per pane, including the second terminal |
| 5. Closed default tabs stay closed | Passed: two cycles, no resurrection |
| 6. Nested split layouts | Passed: horizontal over vertical over horizontal, 4 panes in the process run |
| 7. Save and restore while zoomed | Passed: identical file while zoomed, split restored |
| 8. Preset round-trip | Passed: preset keeps tabs, terminals respawn on apply |
| 9. Legacy layout configurations | Passed: 4-field files load and upgrade on save |
| 10. Repeated close-and-reopen cycles | Passed: four cycles, byte-identical each time |

## Original prompt

# Feature — Persistent Panel Tabs

Repository: `C:\Users\ncode\scripts\gevh`

## Objective

gevh currently remembers the workspace layout across launches, but does not correctly restore all opened tabs and their types within each panel.

Investigate the root cause and implement complete panel-tab persistence.

## Expected behavior

When gevh is closed and reopened, restore:

- Panel arrangement and split ratios.
- All opened tabs within each panel.
- Tab types.
- Tab order.
- The active tab in each panel.
- The focused panel.
- Previously closed or removed default tabs, without unexpectedly recreating them.

For example:

Before closing:

    Panel A: [Session] [Detail]
    Panel B: [Terminal] [Terminal] [Detail]
    Panel C: [Detail] [Session]

After reopening, the same configuration should be restored, including duplicate tab types and their order.

## Investigation

Trace the complete workspace persistence lifecycle:

1. Layout and tab state serialization.
2. Configuration file writing.
3. Configuration loading.
4. Panel and tab reconstruction.
5. Startup initialization and default tab creation.
6. Layout preset saving and loading.

Determine whether tab information is missing from the saved configuration, incorrectly restored, or overwritten during startup.

Reproduce the defect before implementing a correction.

## Requirements

- Extend the existing persistence mechanism rather than introduce a separate configuration system.
- Preserve backward compatibility with existing layout files.
- Ensure manually closed tabs do not unexpectedly reappear.
- Support multiple tabs of the same type within one panel.
- Preserve the distinction between default tabs and user-created tabs.
- Ensure the recently implemented panel zoom does not overwrite the normal saved layout.
- Handle invalid or missing configuration entries gracefully.
- Apply consistent persistence behavior to workspace presets.

## Scope boundaries

This task concerns workspace presentation persistence only.

Do not implement:

- Terminal process restoration.
- Terminal scrollback persistence.
- Session recording restoration.
- Context or activity selection persistence.
- Multi-session architecture.
- Background workspace servers.

Restored terminal tabs may launch fresh shells according to the existing terminal lifecycle rules.

Do not introduce unrelated refactoring.

## Verification

Test the following:

1. Multiple panels with different tab types.
2. Multiple tabs of the same type.
3. Custom tab ordering.
4. Active tab restoration in every panel.
5. Closed default tabs remaining closed.
6. Nested split layouts.
7. Save and restore while panel zoom is active.
8. Layout preset round-trip.
9. Existing legacy layout configurations.
10. Repeated close-and-reopen cycles without tab duplication or loss.

Verify persistence through actual process exit and relaunch, not only in-memory serialization tests.

Run targeted tests and relevant regressions locally. Build a release binary for physical acceptance.

Document the confirmed root cause, implementation changes and verification results.

Commit this feature separately and stop at awaiting evaluation.
