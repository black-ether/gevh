- Outcome: Done. Manual acceptance was waived by the user on 2026-12-14; no further work is expected.
- What changed: `Alt+Z` maximizes the focused pane, tab strip and all, over the workspace, and the same key restores the split. The indicator reads `ZOOM` on the maximized pane's top border.
- How: Zoom is one `Option<PaneId>` of presentation state. `App::pane_areas` returns either the BSP panes or the single zoomed pane, and the draw pass records every hit rectangle from that list, so keyboard focus, mouse routing and PTY sizing keep one geometry source. 220 library, 4 application and 1 integration test passed; formatting and strict Clippy passed.
- Left over: manual acceptance (zoom/restore, resize, tab switching, terminal dimensions) was waived, and the ten opt-in reference/installed-harness tests were not rerun. Unix untested. The proposed `Ctrl+G`, then `Z` chord was rejected: `Ctrl+G` is already Show Session and the shortcut table resolves single chords only, so the default is `Alt+Z` (rebindable).
- Binary size: 2,440,192 → 2,441,216 bytes (+1,024; `cargo build --offline --release --bin gevh`, Windows). No new dependency.

Agent: Coder S
Started: 2026-12-14T18:35:40+08:00
Completed: 2026-12-14T18:42:54+08:00

## Requirements

- [x] Toggle zoom from the keyboard and restore the previous split with the same shortcut.
  - Where: `src/shortcuts.rs` (`Toggle pane zoom`), `src/app.rs`, `handle_key`, `App::toggle_zoom`.
  - Evidence: `pane_zoom_owns_its_shortcut_without_disturbing_the_others`, `zoom_maximizes_the_focused_pane_and_restores_the_nested_split`.
- [x] Proposed `Ctrl+G`, then `Z` checked against existing shortcuts.
  - Where: `src/shortcuts.rs`, binding table; `src/app.rs`, `handle_key`.
  - Evidence: `Ctrl+G` is `Show Session`, and `Shortcuts::resolve` matches one chord at a time, so a `Ctrl+G` prefix would collide and a two-key prefix does not exist. `Alt+Z` was free and is the default; `Ctrl+Z` stays unbound for terminals. Asserted by the shortcut test above.
- [x] Every existing panel type zooms, including Session, Detail, Feedback, Request and shell tabs.
  - Where: `src/ui.rs`, `draw` plus `draw_pane`; the zoomed pane keeps its own kind and tab strip.
  - Evidence: `zoom_maximizes_the_focused_pane_and_restores_the_nested_split` (Session, Detail, Feedback), `a_zoomed_pane_keeps_its_tabs_and_switches_them`, `zoom_resizes_the_terminal_pty_and_restores_its_dimensions` (shell).
- [x] The panel zooms with its tab bar, not an individual tab, and tabs still switch while zoomed.
  - Where: `src/ui.rs`, `draw` (one `draw_pane` call for the zoomed id at the tree area).
  - Evidence: the zoomed test asserts every `hits.tabs` rectangle belongs to the zoomed pane and sits inside its area; `a_zoomed_pane_keeps_its_tabs_and_switches_them` clicks the Session tab and presses `Ctrl+→` while staying zoomed.
- [x] Original BSP layout, split ratios, tabs and panel identities preserved.
  - Where: `src/app.rs` (`zoom` is never written into `layout`), `App::pane_areas`.
  - Evidence: ratio pair and `layout_preferences()` compared before, during and after zoom; `repeated_zoom_toggles_restore_the_layout_and_never_persist_the_override` repeats four toggles and compares pane rectangles.
- [x] Selection, scroll, pins and follow state preserved subject to normal resizing.
  - Where: no zoom path touches `selection`, `scroll`, `follow`, `details`, `answers`; only the drawn size changes.
  - Evidence: `zoom_rebuilds_mouse_hit_regions_before_during_and_after` reads the Detail viewport scroll across the toggle; the existing selection/pin/follow regressions in `cargo test --lib` still pass.
- [x] Hidden terminal processes and live readers keep running.
  - Where: `src/app.rs`; zoom only filters the draw list, so `shells`, readers and `managed::Binding` are untouched.
  - Evidence: `a_hidden_shell_keeps_running_while_its_neighbour_is_zoomed` types into the hidden PTY while its neighbour is maximized and waits for the echoed marker from the background reader; `app::managed` and `session::live` regressions pass in the 220-test run.
- [x] Window resizing works while zoomed.
  - Where: `src/app.rs`, `pane_areas(area)` uses the current tree area each frame.
  - Evidence: `zoom_follows_window_resizing` at 80x24, 150x40 and 64x20.
- [x] Terminal dimensions and mouse hit regions are correct after leaving zoom.
  - Where: `src/ui.rs`, `draw_pane` shell arm (PTY resize follows the drawn body); `src/app.rs`, `current_geometry` compares against `pane_areas`.
  - Evidence: `zoom_resizes_the_terminal_pty_and_restores_its_dimensions` (`(cols, rows)` equals the drawn body before, during and after; restored exactly), `zoom_rebuilds_mouse_hit_regions_before_during_and_after`.
- [x] Closing the zoomed panel is safe.
  - Where: `src/app.rs`, `invalidate_pane_geometry` clears the override; `App::zoomed` also requires the pane to exist.
  - Evidence: `closing_the_zoomed_pane_restores_a_valid_workspace` (`Ctrl+W` on the maximized pane leaves one valid pane, no zoom, no dividers).
- [x] A single-panel workspace stays valid.
  - Where: `App::toggle_zoom` no-ops when `pane_count() == 1`.
  - Evidence: `zoom_leaves_a_single_pane_workspace_valid` presses the key three times and compares the layout each time.
- [x] Zoom is transient: the maximized layout is never persisted.
  - Where: `src/app.rs`, `current_layout_preferences` reads `layout` only.
  - Evidence: `layout_preferences()` is identical while zoomed; a layout saved while zoomed restores the split geometry in a fresh `App`.
- [x] A small indicator shows when zoom is active.
  - Where: `src/ui.rs`, `draw_zoom_badge`, drawn on the maximized pane's top border.
  - Evidence: the rendered top row contains `ZOOM` while zoomed and does not after restoring.
- [x] Presentation-only implementation: no panel destruction, no saved-tree mutation.
  - Where: `src/app.rs`, `zoom` field plus `pane_areas`; `src/ui.rs`, draw list.
  - Evidence: diffs touch no `bsp::Layout` mutator; the zoom tests assert the tree text is byte-identical before and after.
- [x] T1 keyboard focus, mouse routing, negotiated terminal input and wheel batching preserved.
  - Where: `src/app.rs`, `handle_key` (unchanged ordering, new arm beside the other global chords), `handle_mouse` (unchanged), `current_geometry` (now compares the drawn list).
  - Evidence: full suite passes, including `wheel_dispatch_at_every_split_cell`, `wheel_ignores_chrome_and_never_retargets_keyboard`, `terminal_input_bytes` helpers and the selection/copy tests.
- [x] No multi-session refactor, emulator migration or workspace server.
  - Evidence: no dependency or `Cargo.toml` change; `cargo test --offline --all-targets` unchanged in scope.

## Work log

### Verify the proposed shortcut before adding it

`Ctrl+G` is the default for `Show Session` (`src/shortcuts.rs`), and `Shortcuts::resolve` matches exactly one `Chord` per event with no pending-prefix state, so `Ctrl+G`, then `Z` would either fire Show Session or need a new two-key mechanism. Adding a prefix system was out of scope, so the default became `Alt+Z`: unbound in the shipped table, in the same family as the other `Alt` pane chords, and claimed before the terminal sees it (`Ctrl+Z` stays free). The choice is rebindable in Settings and documented.

### Implement zoom as a presentation override

`src/bsp.rs` gained `Layout::contains` so stale presentation state can be detected. `src/app.rs` gained a private `zoom: Option<PaneId>`:
`App::zoomed()` returns the override only while that pane is still in the tree and still owns layout focus; `App::pane_areas(area)` returns the BSP panes or that one pane over the whole tree area; `App::toggle_zoom()` toggles it and no-ops for a single pane; `App::settle_zoom()` drops an override whose pane lost focus, which is what makes `Esc` back to Session and any focus change leave the zoom cleanly.

`src/ui.rs` draws `app.pane_areas(tree_area)` instead of `app.layout.panes(tree_area)`, records no dividers while zoomed, and paints `ZOOM` on the maximized pane's top border. Because every hit rectangle (`pane_rects`, `bodies`, `tabs`, `text_areas`, `wall_bodies`) is pushed by `draw_pane` from that same list, mouse routing, wheel routing, selection and PTY sizing follow the zoom without a second geometry path. `App::current_geometry` now compares against `pane_areas` as well, which is what keeps wheel dispatch alive while zoomed.

Structural changes drop the override: `invalidate_pane_geometry` (pane close and layout replacement) and `split_focused` clear it, so a split while maximized returns to the workspace first.

`src/pty.rs` gained `PtyTab::dimensions` (a read-only size accessor) so the PTY-size test can assert exact `(cols, rows)` values.

### Tests and housekeeping

Ten zoom tests were added to `app::viewport_tests` plus one shortcut-ownership test; three of them needed correction during the run (the saved-layout comparison must exclude the focus line, a horizontal split does not change rows, and the "hidden cell" had to come from the pane zoom hides). `cargo fmt --all`, `cargo clippy --offline --all-targets -- -D warnings` and `cargo test --offline --all-targets` all pass (220 library, 4 application, 1 integration; 10 ignored opt-in).

### Release smoke run

`target/release/gevh.exe` was driven through `winpty.PTY` at 120x34: Alt+L produced the split redraw (11 KiB), Alt+Z painted `ZOOM` on the maximized pane, resizing the outer ConPTY to 150x40 and back to 120x34 repainted 9.7 KiB and 7.3 KiB without an error, Alt+Z restored the split with the badge gone and the pane border repainted, and Ctrl+G, Ctrl+C, Enter exited the process. The scratch driver lives outside the repository.

Documentation: the README key table and reserved-chord paragraph, `docs/TERMINAL.md` key ownership note, and `MAP.md` (app/ui/bsp entries and the rendering contract).

## Verification summary

| Prompt item | Result |
|---|---|
| 1. Zoom/restore for Session, Detail, Terminal | Passed: `zoom_maximizes_…`, `zoom_resizes_the_terminal_pty_…` |
| 2. Nested splits and ratios preserved | Passed: ratio pair and tree text compared across the toggle |
| 3. Repeated toggling | Passed: four cycles with rectangles and preferences compared |
| 4. Tab switching while zoomed | Passed: tab click and `Ctrl+→`, zoom retained |
| 5. Window resizing while zoomed | Passed: three sizes, rectangle equals the tree area |
| 6. Mouse hit-testing before/during/after | Passed: focus moves, wheel scrolls the maximized viewport, regions restored |
| 7. Terminal PTY dimensions after zoom/restore | Passed on a real shell: exact `(cols, rows)` match before, during, after |
| 8. Background process execution, live ingestion | Background PTY run confirmed; live readers untouched, `app::managed` regressions pass |
| 9. Closing the zoomed panel | Passed: one valid pane, override cleared |
| 10. Layout persistence while zoomed | Passed: saved text identical while zoomed; restore yields split geometry |

Release binary built for acceptance. A ConPTY run of `target/release/gevh.exe` split with Alt+L, zoomed with Alt+Z (the `ZOOM` badge appeared in that frame), survived a 30x6 window grow and a shrink while zoomed, restored the split with the badge repainted away and the border back, then quit through Ctrl+G, Ctrl+C, Enter with the process exiting. Physical key/mouse acceptance in the user's own terminal is the remaining step.

## Original prompt

# Feature — Panel Zoom

Repository: `C:\Users\ncode\scripts\gevh`

Read the current project instructions, shortcut definitions and layout implementation before making changes.

## Objective

Add a toggleable pane-zoom feature that temporarily maximizes the focused panel to occupy the available workspace area.

Pressing the same shortcut again must restore the previous split layout.

## Behavior

- Proposed shortcut: Ctrl+G, then Z. Verify that this does not conflict with existing shortcuts.
- Support every existing panel type.
- Zoom the panel, including its tab bar, rather than an individual tab.
- Allow normal tab switching within the zoomed panel.
- Preserve the original BSP layout, split ratios, tabs and panel identities.
- Preserve selection, scroll, pins and follow state, subject to normal viewport resizing.
- Hidden terminal processes and live recording readers must continue running.
- Window resizing must work correctly while zoomed.
- Restore correct terminal dimensions and mouse hit regions when leaving zoom.
- Handle closing the zoomed panel safely.
- A single-panel workspace must remain valid when the shortcut is used.
- Zoom is transient presentation state. Do not persist the temporary maximized layout as the normal workspace layout.
- Display a small indicator when zoom is active.

## Implementation boundaries

Implement zoom as a temporary presentation override over the existing layout.

Do not destroy and reconstruct panels or mutate the saved split tree merely to maximize a panel.

Preserve T1 keyboard focus, mouse routing, negotiated terminal input and wheel batching behavior.

Do not undertake the multi-session refactor, terminal emulator migration or workspace-server implementation.

## Verification

Test:

1. Zoom and restore for Session, Detail and Terminal panels.
2. Exact preservation of nested split layouts and split ratios.
3. Repeated zoom toggling.
4. Tab switching while zoomed.
5. Window resizing while zoomed.
6. Correct mouse hit-testing before, during and after zoom.
7. Terminal PTY dimensions after zoom and restoration.
8. Continued background process execution and live session ingestion.
9. Closing the zoomed panel.
10. Layout persistence while zoom is active.

Run targeted tests and relevant regression tests locally. Build a release binary for physical acceptance.

Update the shortcut documentation and task record. Commit the completed feature separately.

Stop at awaiting evaluation.
