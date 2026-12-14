# L4.0e — Integrated acceptance

- Outcome: L4.0 done and accepted by the user on 2026-12-15 after physical verification of the checklist below; the whole L4.0 milestone is closed and this record is archived. Two defects of the same class were reproduced and corrected in the reset path (`managed::register` and the demo restart both let positions that named a replaced session survive), and ten opt-in tests were reviewed, of which three ran on this host and a fourth ran with a fixture substituted for the private rollout. No production behaviour outside the reset path changed, and the eight `bench --dump` configurations are byte-identical to the checkpoint.
- What changed: `SessionView::reset_for_replacement(follow)` in `src/session_view.rs` (replaces `reset_inspection`); its three call sites in `src/app.rs` (`control_at` restart, `restart_session`) and `src/app/managed.rs` (`register`, which also clears an in-flight Context drag); two new tests; `MAP.md`, `docs/TERMINAL.md`, `PLAN.md` and this record.
- How: reproduced both defects with failing tests against unchanged code first, then replaced three partial reset loops with one method whose only variance is Follow, then ran the L4.0 contract as an acceptance matrix, the ten opt-in tests, and a byte-level render comparison.
- Left over: the three private-rollout opt-in tests and both `installed_gev` tests are unverified here (prerequisites recorded below); the agent performed no interactive run, and the user's physical run of the checklist below accepted the milestone on 2026-12-15; PTY launch failures under full-suite load produced two unrelated test failures (recorded, isolated reruns green, and the new test no longer spawns a child it does not need); the launch-directory collision stays a separate maintenance item.
- Binary size: `cargo build --offline --release`, same command both sides: `gevh.exe` 2,610,176 → 2,610,688 (+512, +0.02%), `bench.exe` 1,566,208 → 1,566,720 (+512, +0.02%). Baseline built from a detached worktree at `71681d0` with its own target directory.

Agent: Coder S
Started: 2026-12-15T00:05:00+08:00
Completed: 2026-12-15T00:33:00+08:00

## Plan

1. Reproduce the recorded `managed::register` observation with a test against
   unchanged code: attaching a different live recording keeps the saved
   other-mode position, the Context pan and the pending mapped reveal, so those
   records name slots of the recording that is no longer loaded.
2. Correct only demonstrated defects, with the fix confirmed by reverting it and
   watching its test fail. Keep one reset method per lifecycle operation so the
   table below has one implementation per row.
3. Run the L4.0 contract as an acceptance matrix: existing tests plus the ten
   opt-in tests whose prerequisites are available on this host; record the rest
   as unavailable with the reason.
4. Release binary, `bench --dump` preservation check, PLAN.md / MAP.md / records,
   commits, push, stop at awaiting evaluation.

## Log

1. Reproduction (unchanged code). Two failing tests written before any fix:

   - `app::managed::tests::attaching_a_different_recording_drops_positions_that_name_the_old_one`
     attaches recording `first`, finishes it, gives the view a Context pan (`left = 6`,
     `context_panned`), a saved Execution position (`other_wall`) that names activity
     `stale-activity`, a `wall_anchor` on that identity and a pending `reveal_mapped`,
     then attaches recording `second`. Observed failure:

     ```
     panicked at src\app\managed.rs:380:9:
     assertion `left == right` failed: a Context pan survived the replacement
       left: 6
      right: 0
     ```

     `managed::register` reset `sel`, `slots`, `scroll`, `wall_anchor` and `flow` only, so the
     Context pan, the saved other-mode position (selection, anchor, scroll, Follow) and the
     pending mapped reveal all survived into a different recording. Imported activity IDs can
     repeat across recordings, so a surviving `DetailId::Imported` resolved to a slot of the
     new recording: a saved position that named an unrelated activity.

   - `app::viewport_tests::restarting_the_demo_stream_drops_positions_that_name_the_old_session`
     sets the same positions and calls `restart_session` (the demo's `r` and `s` keys). Observed
     the same failure shape: `a Context pan survived the restart`, `left: 6`, `right: 0`.
     `SessionView::reset_inspection` reset only `sel`, `scroll`, `follow` and `flow.width`, so a
     demo restart kept the pan, the saved other-mode position, the anchor and the mapped reveal.

2. Correction. One method, `SessionView::reset_for_replacement(follow)`, drops `sel`, `slots`,
   `scroll`, `wall_anchor`, `other_wall`, `reveal_mapped`, `left`, `context_panned` and `flow`;
   the caller decides Follow. It replaces `reset_inspection` and is used by all three call sites:
   `managed::register` (keeps each view's current Follow), `App::control_at` restart (`false`)
   and `App::restart_session` (`true`, a live stream keeps following). `managed::register` also
   clears an in-flight Context drag. View identity, display mode and both brick sizes are
   untouched, and pins stay per Detail (cleared by `register` as before).

3. Gate after the correction: `cargo test --offline --all-targets` — lib 272 passed / 0 failed /
   10 ignored, `main` 4, `duration_terminal` 1; `cargo clippy --offline --all-targets --
   -D warnings` and `cargo fmt -- --check` clean. Both new tests pass; both failed against
   unchanged code (logs above).

4. Release build and render preservation: `bench --dump` for the eight configurations used by
   L4.0a–d is byte-identical between a baseline build of `71681d0` (detached worktree on `D:`
   with its own target directory) and this branch. Sizes above.

5. Opt-in tests: reviewed all ten, ran the three whose prerequisites this host has
   (`terminal_input_bytes`, `discovery_cost`, `idle_probe`) plus the seek-latency harness with a
   fixture substituted for the private rollout; recorded the rest as unavailable.

6. Suite stability (finding). The new `managed` test first drove the real path, splitting a pane
   and spawning a `cmd.exe` shell through `ordinary()`. With that version, five full-suite runs
   failed three times on PTY-launch-dependent tests: `interrupting_one_terminal_leaves_the_other_alone`
   (captured below) and `close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere`, whose
   panic is only the downstream symptom of `split_focused` swallowing a `spawn_shell` error
   (`Err(_) => self.set_kind_in(id, Kind::Detail)`). The baseline worktree `71681d0` was green in
   three of three runs, and both failing tests passed in isolation (the `close_tab` test five times,
   the interrupt test on its one targeted rerun). The new test's shell is not used for anything —
   `register` only stores the id — so the test now passes a label id and spawns no child. Five
   consecutive full-suite runs are then green (272 passed / 0 failed / 10 ignored each). This is a
   correlation between one extra concurrent ConPTY child per suite run and the existing launch
   flake, not a proven cause; the flake itself stays a recorded maintenance item.

## Requirements

- [x] Reproduce the `managed::register` stale-inspection-state observation before correcting it.
  - Where: `app::managed::tests::attaching_a_different_recording_drops_positions_that_name_the_old_one`.
  - Evidence: `left: 6, right: 0` on `71681d0` (log entry 1); the same test passes after the fix.
- [x] Consistent reset rules across seek, restart, recorded replacement and live attach; documented as a table.
  - Where: "Reset rules" below; `SessionView::reset_for_replacement`.
  - Evidence: one implementation covers restart, demo restart and live attach; seek is unchanged and separately tested by `seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view`.
- [x] View identity and presentation preferences preserved where appropriate.
  - Where: `reset_for_replacement` touches no field that identifies or configures the view.
  - Evidence: both new tests assert the display mode and brick size are unchanged across the reset, and the view id is untouched (`SessionViewId` is not part of the reset).
- [x] Selection anchors, saved inspection positions and Context pan never name an unrelated recording.
  - Where: `reset_for_replacement` clears `wall_anchor`, `other_wall`, `left`, `context_panned`, `reveal_mapped`.
  - Evidence: the two new tests assert all five after a replacement and after a demo restart.
- [x] Existing pin and Follow semantics preserved unless a demonstrated defect requires a change.
  - Where: pins stay per `DetailView` and `register` still clears them; `control_at` still restarts with Follow off, `restart_session` still follows the live stream, `register` still keeps each view's Follow.
  - Evidence: `restart_completion_and_replacement_have_distinct_reset_rules`, `a_pinned_detail_keeps_its_identity_across_sources_and_seeks`, `removed_event_and_session_restart_clear_pins` pass; the new tests assert Follow is kept where it was kept before.
- [x] PTY launch-directory collision recorded as a separate maintenance item; not investigated.
  - Where: `tasks/fix-pty-launch-collision-1215-0018.md`.
  - Evidence: observation and existing output only; no reproduction attempted in this task.
- [x] L4.0 contract verified item by item with evidence.
  - Where: "Acceptance matrix" below.
  - Evidence: each of the fifteen contract areas names its tests and the run that covers them.
- [x] Ten opt-in tests reviewed; applicable ones run once; unavailable prerequisites recorded.
  - Where: "Opt-in tests" below.
  - Evidence: three ran and passed, one timing harness ran with a substituted fixture, six recorded as unavailable with the missing prerequisite.
- [x] Acceptance matrix, limitations, release binary, physical checklist.
  - Where: "Acceptance matrix", "Remaining limitations", "Physical acceptance checklist"; `target/release/gevh.exe`, `target/release/bench.exe`.
  - Evidence: sizes above; the checklist is written for the user to run.
- [x] PLAN.md, MAP.md and task records updated; commits pushed; nothing merged into main.
  - Where: `PLAN.md`, `MAP.md`, `docs/TERMINAL.md`, this record, `tasks/archive/feat-live-detail-playback-1214-2326.md` (L4.0d accepted and archived).
  - Evidence: commits below; branch pushed to `origin/l4-0a-session-view-state`; `main` untouched.

## Reset rules

Four operations can leave a view looking at something it is no longer showing. Each row is the
contract the tests assert; the fourth column is the one this stage corrected.

| State | Seek inside one recording | Restart at the end | Replace the recording | Attach a live recording (`register`) |
|---|---|---|---|---|
| `sel` | kept by identity; a dead one clamped to `slots - 1`; `None` while empty | dropped, then slot 0 on the first arrival | fresh view (`App`) | dropped |
| `slots` | the new prefix length | 0, then the revealed prefix | fresh | 0, then the revealed prefix |
| `scroll`, `follow` | kept, clamped | 0 / off | fresh | 0 / **kept** |
| `left`, `context_panned` | kept, clamped | 0 / off | fresh | **0 / off** |
| `other_wall` (saved mode position) | dead parts cleared, live parts kept | dropped | fresh | **dropped** |
| `wall_anchor`, `flow` | dead anchor dropped, geometry rebuilt per view | dropped | fresh | dropped |
| `reveal_mapped` | dropped | dropped | fresh | **dropped** |
| brick size, display mode | kept | kept | kept where the view survives | kept |
| pins | kept, waiting for their evidence | kept, waiting | cleared | cleared |
| Detail source (`session_focus`) | kept | kept | fresh app | kept where the view survives |

`App` also clears an in-flight Context drag and the frame's hit rectangles on a restart or a
live attach, because both refer to the geometry of the recording that is gone.

## Acceptance matrix

Evidence basis: five consecutive full-suite runs on `l4-0a-session-view-state` at the final tip —
272 lib tests passed / 0 failed / 10 ignored, `main` 4 passed, `duration_terminal` 1 passed, every
run. An earlier version of the new `managed` test spawned a shell it did not need, and in that
state three of five runs failed on PTY-launch-dependent tests (see log entry 6). Focused runs for
per-area counts: `app::viewport_tests` 56, `app::layout_tests` 25, `app::shell_identity_tests` 11,
`app::playback_tests` 16 passed / 2 ignored, `app::close_tests` 9, `app::question_tests` 7,
`context::tests` 24, `pty::input` 2, `ui::tests` 20 — all 0 failed.

| # | L4.0 contract | Verified by | Result |
|---|---|---|---|
| 1 | Independent Session view identities and lifecycles | `each_session_tab_and_pane_owns_a_distinct_session_view`, `closing_and_reopening_a_session_tab_leaves_surviving_views_alone`, `closing_the_source_falls_back_and_closing_every_session_view_is_safe`, `session_view::tests::allocation_gives_each_view_a_distinct_live_identity` | Pass. Two panes and two tabs resolve to distinct, never-reused ids; closing a tab drops exactly its view; with no view left the workspace still renders. |
| 2 | Different display modes across panels and tabs | `two_panes_render_different_modes_in_one_frame`, `two_session_tabs_in_one_pane_keep_their_own_modes`, `execution_and_context_panes_navigate_and_pan_independently` | Pass. One frame draws Execution and Context simultaneously from separate views. |
| 3 | Independent selection, scrolling, Follow, brick size, Context pan | `two_session_panels_navigate_selection_scroll_and_follow_independently`, `two_session_tabs_in_one_panel_navigate_independently`, `brick_size_and_follow_stay_per_view`, `execution_and_context_panes_navigate_and_pan_independently`, `switching_display_mode_restores_each_views_saved_position`, `context::tests::selection_scroll_follow_and_pin_are_independent`, `context::tests::manual_pan_survives_reflow_until_navigation_and_stays_in_context`, `context::tests::toolbar_cycle_and_preferences_are_mode_local` | Pass. Each attribute changes in the receiving view only; the neighbour's `sel`/`scroll`/`follow`/`size`/`left` are asserted unchanged. |
| 4 | Correct keyboard and mouse targeting | `session_navigation_uses_the_receiving_pane_width`, `wheel_dispatch_at_every_split_cell`, `wheel_ignores_chrome_and_never_retargets_keyboard`, `text_selection_stays_in_its_pane_in_both_split_directions`, `close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere`, `removing_first_middle_and_last_keeps_survivor_order_and_input_routing` | Pass. Keys follow focus, mouse follows the recorded rect under the pointer; hover and wheel never retarget the keyboard. |
| 5 | Different panel widths, resizing and zoom | `resizing_and_zoom_keep_each_views_geometry_and_position`, `a_resize_never_pulls_a_parked_selection_into_view`, `zoom_maximizes_the_focused_pane_and_restores_the_nested_split`, `zoom_ends_when_focus_leaves_the_maximized_pane`, `zoom_follows_window_resizing`, `zoom_leaves_a_single_pane_workspace_valid`, `zoom_rebuilds_mouse_hit_regions_before_during_and_after`, `zoom_resizes_the_terminal_pty_and_restores_its_dimensions`, `repeated_zoom_toggles_restore_the_layout_and_never_persist_the_override`, `saving_while_zoomed_keeps_the_split_layout`, `a_zoomed_pane_keeps_its_tabs_and_switches_them`, `closing_the_zoomed_pane_restores_a_valid_workspace`, `pane_zoom_owns_its_shortcut_without_disturbing_the_others` | Pass. Each view re-flows at its own pane's width; zoom is a draw-time override that never reaches the saved layout. |
| 6 | Tab closure, recreation and layout persistence | `closing_and_reopening_a_session_tab_leaves_surviving_views_alone`, `closing_session_hides_its_tab_and_keeps_the_pane_open`, `closing_a_tab_returns_to_session_without_closing_its_pane`, `session_tab_duplicates_and_active_index_survive`, `panel_tabs_survive_a_relaunch`, `closed_default_tabs_stay_closed_across_a_relaunch`, `named_presets_round_trip_and_restore_geometry`, `the_wall_pane_survives_a_restart`, `repeated_relaunches_neither_duplicate_nor_lose_tabs`, `layout_preferences_restore_splits_focus_and_panel_tabs`, `legacy_four_field_layouts_still_load`, `unreadable_tab_entries_fall_back_to_the_older_fields` | Pass. A reopened Session tab gets a fresh view seeded from the current projection; tab order, duplicates, active index and closed defaults survive a relaunch. |
| 7 | Shared session data and projection ownership | `a_session_update_reindexes_every_view_without_moving_its_position`, `drawn_tiles_index_the_projection_of_the_mode_they_draw`, `playing_and_seeking_deliver_the_same_projection_to_every_view`, `rendering_and_ingestion_leave_other_views_and_the_detail_source_alone` | Pass. One `wall_ids`/`wall_groups`/`context`/`live_id` per app; each view keeps only its slot count, position and geometry, and the drawn slots always come from its own mode's domain. |
| 8 | Live updates with following and parked views | `a_playing_recording_reaches_every_view_and_only_following_walls_advance`, `a_parked_wall_keeps_its_selection_out_of_view_when_the_other_wall_draws_it`, `execution_and_context_views_track_their_own_projections_during_playback` | Pass. The follower's `scroll_rows == max_scroll` and the newest slot is among its drawn tiles at every step; the parked view keeps selection, scroll and Follow and is not re-scrolled by the neighbour's frame. |
| 9 | Hidden Session tab updates | `a_playing_recording_reaches_every_view_and_only_following_walls_advance` (hidden tab), `typing_a_prompt_reveals_the_question_in_the_visible_session_view` | Pass. A hidden tab's slots track the projection while its selection, scroll, pan and geometry cache stay unchanged; a demo reveal never lands in a hidden tab. |
| 10 | Shared playback clock and bidirectional seeking | `playing_and_seeking_deliver_the_same_projection_to_every_view`, `seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view`, `seek_clamps_both_walls_and_keeps_input_pin_by_source`, `seek_preserves_pins_selection_and_progress_but_restarts_reveal_only_for_new_content`, `track_click_drag_and_release_freeze_the_clock_until_commit`, `millisecond_track_clicks_are_time_based`, `timeline_visibility_clock_and_display_preferences`, `timeline_controls_across_splits_resize_and_replaced_tabs`, `empty_execution_after_seek_has_no_selectable_slot`, `seek_and_play_render_the_same_wall_colors_boundaries_and_references`, `session_progress_follows_the_target_not_the_playhead`, `playback_animation_clock_pause_speed_and_accounting` | Pass. Playing to `t` and seeking to `t` install identical state in every view; seeks run in both directions (`10 s → 40 s → end → 0 → 1 s`) with one clock. |
| 11 | Recording replacement and restart | `restart_completion_and_replacement_have_distinct_reset_rules`, `restarting_the_demo_stream_drops_positions_that_name_the_old_session` (new), `attaching_a_different_recording_drops_positions_that_name_the_old_one` (new), `removed_event_and_session_restart_clear_pins`, `empty_execution_after_seek_has_no_selectable_slot` | Pass after correction. Before it, both new tests failed with a stale Context pan and saved position; the reset table above has one implementation for all three paths. |
| 12 | Default Detail source routing | `an_unpinned_detail_reads_the_session_view_input_last_reached`, `switching_the_source_between_views_switches_the_details_mode_and_subject`, `playback_and_rendering_never_move_the_detail_source_and_live_tracks_the_recording`, `closing_the_source_falls_back_and_closing_every_session_view_is_safe`, `detail_input_and_scrollbars_use_the_receiving_panes_geometry`, `question_tests::detail_shows_context_and_keeps_the_model_answer_in_a` | Pass. The source is the view input last reached (keys, tile click, wheel, size and mode controls, both Context pans), Detail mode and subject come from that same view, ingestion and rendering never move it, and closing it falls back to the first surviving view. |
| 13 | Pinned and Live Detail behaviour | `pinned_and_live_details_ignore_input_in_another_session_view`, `a_pinned_detail_keeps_its_identity_across_sources_and_seeks`, `follow_views_share_session_selection_until_one_is_pinned`, `live_follows_late_results_across_modes_and_pin_waits_for_evidence`, `live_prefers_explicit_activity_and_does_not_move_a_panned_wall`, `pinned_running_event_updates_without_animation_or_selection`, `imported_inference_slots_follow_and_pin_by_round` | Pass. A pin survives source switches and seeks, waits for its evidence, and is unaffected by input elsewhere; Live reads the shared newest item regardless of any view's selection. |
| 14 | Independent terminal ownership and shell persistence | `app::shell_identity_tests` (11), `a_hidden_shell_keeps_running_while_its_neighbour_is_zoomed`, `terminal_tabs_remember_which_shell_they_run`, `each_panel_restores_its_own_shell_type`, `an_explicit_saved_shell_ignores_the_default_shell`, `an_unavailable_saved_shell_is_reported_not_replaced`, `a_generic_terminal_token_still_restores_the_default_shell`, `presets_keep_each_terminals_shell`, `zooming_does_not_change_a_terminals_shell`, `built_in_layout_replacement_releases_pane_shells_and_keeps_shared_shells`, `saved_layout_replacement_releases_shells_even_when_it_reuses_pane_ids`, `rejected_layout_replacement_preserves_pane_shells`, `restored_and_preset_terminals_stay_with_their_pane` | Pass with real child processes. Every shell belongs to one pane (own cwd, environment, interrupt and scrollback); a saved shell reopens as itself, a missing one is reported rather than replaced. |
| 15 | T1 input-routing regressions | `pty::input` (2), `wheel_dispatch_at_every_split_cell`, `wheel_ignores_chrome_and_never_retargets_keyboard`, `text_selection_stays_in_its_pane_in_both_split_directions`, `text_selection_yields_to_controls_and_shift_drag`, `text_selection_copies_with_ctrl_c_then_restores_interrupt`, `text_selection_invalidates_before_copy_after_view_changes`, `terminals_in_two_panes_keep_working_directory_and_environment_separate`, `closing_one_terminal_keeps_the_other_running`, `interrupting_one_terminal_leaves_the_other_alone`, `app::managed::tests::terminal_input_bytes` (opt-in, ran), `duration_terminal` integration test | Pass. Raw child bytes match across cross-pane gestures and a recording transition; selection copy and Ctrl+C interrupt keep their order; incremental Crossterm output is unchanged. |

## Opt-in tests

Ten `#[ignore]` tests exist. Reviewed and run once where this host has the prerequisite:

| Test | Prerequisite | Result here |
|---|---|---|
| `app::managed::tests::terminal_input_bytes` | Python 3 on PATH, VT-capable native PTY | **Ran, passed** (1.04 s). Expected raw byte string matched, including the wheel, drag, paste, Ctrl+C and Escape sequence and the recording transition. |
| `app::managed::tests::discovery_cost` | release timing run | **Ran, passed**. 156 µs per scan with no recordings seen, 176 µs with 10 seen (2000 scans each). |
| `session::live::tests::idle_probe` | manual idle measurement | **Ran, passed**. Reader shutdown 239.8 µs; snapshot received after the idle wait. |
| `app::playback_tests::measure_seek_latency` | release run with `GEVH_REFERENCE` | **Ran with the private rollout substituted** by `tests/fixtures/codex.jsonl` (`GEVH_REFERENCE=tests/fixtures/codex.jsonl`), because the private rollout is not on this host. Median / p95 seek latency at 50 %, 90 % and 100 %: Codex fixture 2.88/4.06 ms, 2.33/3.92 ms, 1.22/2.10 ms; `gev direct` 29/40 µs, 10/13 µs, 8/10 µs; `gev need` 49/85 µs, 40/82 µs, 11/21 µs; `broken` 13/21 µs, 8/13 µs, 11/15 µs. The "private" row is the same fixture and is not evidence about the private rollout. |
| `app::managed::tests::installed_gev` | installed gev whose editor extension is registered with environment inheritance | **Not run.** `gev.exe` is installed (`AppData/Local/gev/bin`), but the prerequisite is the editor registration, and the test drives an interactive editor session (`gev open Cargo.toml`, then Escape/`a`/`q`). Changing that registration is unrelated environment setup. |
| `app::managed::tests::installed_gev_ordinary` | same | **Not run**, same reason. |
| `app::playback_tests::private_reference_walls_and_live_detail` | `GEVH_REFERENCE` → the private rollout | **Not run.** The variable is unset and the test asserts that rollout's own counts and labels (`89/171`, `15:26`, `request_user_input_async`), which no fixture here reproduces. |
| `execution::tests::tool_interval_reference_coverage` | `GEVH_REFERENCE` → the private rollout | **Not run**, same reason (coverage over that rollout). |
| `session::playback::tests::private_reference` | `GEVH_REFERENCE` → the private rollout | **Not run**, same reason. |
| `session::semantic::response::tests::private_reference_response_intervals` | `GEVH_REFERENCE` → the private rollout | **Not run**, same reason. |

The public-fixture parts of those tests are already covered by the non-ignored suite
(`imported_codex_navigation_and_pin`, `seek_and_play_render_the_same_wall_colors_boundaries_and_references`,
`rendered_playback_states`, `playback_with_a_real_shell_and_resized_workspace`,
`timeline_controls_across_splits_resize_and_replaced_tabs`, `imported_gev_workspace_and_shell`).

## Remaining limitations and deferred issues

1. **No interactive run by the agent.** Every L4.0 claim is verified by headless rendering
   (`TestBackend`), real key/mouse dispatch through `App::handle_key`/`handle_mouse`, real child
   processes, and the raw-byte PTY test. Pointer feel, font/glyph widths in the user's terminal
   and window-manager resizing behaviour still need the physical checklist.
2. **`session_input_geometry` fallback.** With no drawn wall body for the receiving pane it falls
   back to `self.hits.wall`. Unchanged since L4.0c: no key or mouse event can address such a
   pane.
3. **`App::answer_event` reads the workspace default view.** By design: the Answer tab is
   demo-only and has no Session view of its own.
4. **Follow on a live attach is kept.** `register` preserves each view's Follow, so a following
   wall jumps to the newest activity of the new recording while a parked wall stays at the top.
   This is the existing semantic and was not changed; pins are still cleared on attach.
5. **Pins are per Detail, not per view.** A pin is cleared when the recording is replaced,
   because an activity ID from one recording is not evidence about another.
6. **Hidden-tab geometry.** A view that was shown before keeps its geometry cache; only an
   unshown one stays empty. Nothing reads a hidden view's geometry, so this is a cache, not a
   position.
7. **PTY launch failures under load (pre-existing, unresolved).** The recorded launch-directory
   collision (`tasks/fix-pty-launch-collision-1215-0018.md`) is one mechanism; `split_focused` also
   swallows any `spawn_shell` error by showing Detail in the new pane, so a failed launch can look
   like a workspace bug. Both are recorded, neither is fixed here. See "Observed, unrelated" below
   for the two test failures this produced and their isolated reruns.
8. **Out of scope by instruction:** module decomposition, L4.1, multi-session registration and
   the workspace server. Nothing in this stage depends on them, and none was started.

## Physical acceptance checklist

Build: `cargo build --release`, then run any row from PLAN.md's "Trying the Session walls" list.
Suggested session: `.\target\release\gevh.exe --session codex tests/fixtures/codex.jsonl`.

1. Split with Alt+L. Click **Execution / Context** in the right pane. Both walls are on screen
   with different modes; the left pane's selection and scroll do not move.
2. In the left pane hold `t` until the size changes, then wheel the right pane. Sizes stay
   different and only the wheeled pane moves.
3. Add a second Session tab (Ctrl+T on the Session tab strip), set it to Context, scroll it, then
   switch back. Each tab returns to its own mode, selection and scroll.
4. Drag the divider and press Alt+Z. Text reflows at each width and the zoom badge shows only
   while zoomed; press Alt+Z again and the split and both positions are still there.
5. Click a brick, then click the other pane's wall. The Detail pane follows the wall you clicked
   (unpinned), then press `p` to pin and click the other wall: the Detail stays on the pinned item.
6. Click **Live** in Detail, then play, pause and drag the timeline, forwards and backwards. The
   Detail follows the latest activity; a wall parked by hand stays where it was put.
7. Close the tab that fed the Detail (Alt+W on its strip). The Detail falls back to the remaining
   Session view instead of going blank; reopen a Session tab and it drives Detail again.
8. With a recording open, press `r` (demo only) or reopen a session file. No stale selection or
   horizontal pan comes back from before the restart.
9. In a shell run `cd ..` in one pane and `cd` in another. Each pane's shell keeps its own
   directory, and closing one tab leaves the other running.

## Verification

Regression gate, branch tip:

```
cargo build --offline --release
cargo test --offline --all-targets        # lib 272 passed / 0 failed / 10 ignored, main 4, duration_terminal 1
cargo clippy --offline --all-targets -- -D warnings
cargo fmt -- --check
```

Five consecutive full-suite runs at the final tip: all green (272 / 4 / 1, 10 ignored). Focused
per-area runs quoted in the matrix; opt-in runs quoted in "Opt-in tests".

Defect evidence (both new tests failed on `71681d0`, both pass after the fix):

- `app::managed::tests::attaching_a_different_recording_drops_positions_that_name_the_old_one`
  — `assertion left == right failed: a Context pan survived the replacement`, `left: 6`, `right: 0`.
- `app::viewport_tests::restarting_the_demo_stream_drops_positions_that_name_the_old_session`
  — `assertion left == right failed: a Context pan survived the restart`, `left: 6`, `right: 0`.

Rendering preservation: `bench --dump` output is byte-identical between a baseline build of
`71681d0` (detached worktree `D:/l4-0e-base`, own target directory `D:/l4-0e-base-target`) and this
branch for eight configurations — defaults, `--large`, `--emoji`, `--select 5`, `--scroll 9`,
`--split h`, `--split v --detail --select 2`, `--stress`.

### Observed, unrelated: PTY launches fail under full-suite load

Two tests failed inside full-suite runs while the new `managed` test still spawned a shell it did
not need; neither failed in isolation, and the baseline worktree `71681d0` was green in three of
three runs. Both are launch failures, not Session-view behaviour.

`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` (captured):

```
thread 'app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone' panicked at src\app.rs:9277:13:
terminal never printed "AFTER_A"; it shows:
...
ncode@ButterFlash MSYS ~/scripts/gevh (l4-0a-session-view-state)
$ sleep 30
```

The foreground `sleep 30` was still running when the test sent Ctrl+C, so the interrupt did not
reach the child in that episode. This is the L4.0a observation recurring with a different child
(`bash`/`sleep` rather than `cmd.exe`/`ping`), recorded there as pre-existing and unresolved. One
targeted rerun passed.

`app::close_tests::close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere` (captured):

```
thread 'app::close_tests::close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere' panicked at src\app.rs:3746:13:
expected a shell in the focused pane
```

That panic is the only visible trace of `split_focused` swallowing a failed `spawn_shell`
(`Err(_) => self.set_kind_in(id, Kind::Detail)`). The test passed five of five isolated runs.

With the unnecessary child removed from the new test, five consecutive full-suite runs were green.
The spawn failure itself is the recorded maintenance item (`tasks/fix-pty-launch-collision-1215-0018.md`);
it was not investigated further here.

### Changes to existing assertions

None. The two tests are additive; no existing test was edited, weakened or deleted.

## Original prompt (verbatim)

# L4.0e — Integrated Acceptance

L4.0d accepted.

Continue from checkpoint `71681d007b917e03c8999eadcdb18b0ed1547ed6` on `l4-0a-session-view-state`.

The branch has already been published to origin.

## Objective

Complete integrated acceptance of L4.0a–d and close the independent Session view milestone.

This is primarily an evaluation and verification assignment, not another architectural refactor.

## Outstanding correction

Investigate the recorded observation that `managed::register` retains recording-specific inspection state across session replacement.

Establish consistent reset rules across:

- Seeking within the same recording.
- Restarting the same recording.
- Replacing the underlying recording.
- Attaching a different live recording.

Preserve view identity and presentation preferences where appropriate, but prevent selection anchors, saved inspection positions and Context pan from referring to an unrelated recording.

Reproduce the defect before correcting it. Preserve existing pin and Follow semantics unless a demonstrated defect requires a change.

Record the PTY launch-directory collision as a separate maintenance item. Do not investigate it during this assignment.

## Integrated verification

Verify the complete L4.0 contract:

- Independent Session view identities and lifecycles.
- Different display modes across panels and tabs.
- Independent selection, scrolling, Follow, brick size and Context pan.
- Correct keyboard and mouse targeting.
- Different panel widths, resizing and zoom.
- Tab closure, recreation and layout persistence.
- Shared session data and projection ownership.
- Live updates with following and parked views.
- Hidden Session tab updates.
- Shared playback clock and bidirectional seeking.
- Recording replacement and restart.
- Default Detail source routing.
- Pinned and Live Detail behavior.
- Independent terminal ownership and shell persistence.
- T1 input-routing regressions.

Review the existing ten opt-in tests. Run applicable tests once where their prerequisites are available. Record unavailable prerequisites rather than undertaking unrelated environment setup.

Use existing fixtures and verification infrastructure. Do not duplicate tests unnecessarily.

## Final deliverables

- Complete L4.0 acceptance matrix with evidence.
- Remaining limitations and deferred issues.
- Release binary.
- Short physical acceptance checklist for the user.
- Updated PLAN.md, MAP.md and task records.
- Final implementation and documentation commits.

Push the completed development branch to origin.

Do not merge into main.

Do not begin module decomposition, L4.1, multi-session registration or workspace-server implementation.

Stop at awaiting evaluation, regardless of whether every verification check passes.
