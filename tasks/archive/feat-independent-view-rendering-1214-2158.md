- Outcome: L4.0b done and accepted by the user on 2026-12-14 (physical acceptance confirms independent display modes across Session tabs). Archived. Every open Session tab owns its own `SessionView`, so two panels or two tabs in one panel render and inspect independently, and switching tabs restores each tab's mode. Session data, projection, ingestion and the recording clock stay shared.
- What changed: `Views` allocates never-reused identities and no longer names a primary view; `App::view_ids` maps `(pane, Session tab)` to a view and `App::view_id` returns `Option`; `sync_session_views` allocates on tab display, split and layout restore and drops views with closed tabs, closed panes and replaced layouts; `sync_wall` builds the projection once and reindexes every view; `seek`, recording restart, live-recording attach and demo restart reset every view; `refresh_view_geometry` lays each view out at its own pane's width; `session_focus` records the last Session view that received input and is the default unpinned Detail source (`detail_in_context` uses the same view); `ui::draw_detail_tab` no longer takes a view id; five independent-view tests replace the shared-view contract test.
- How: identity and lifecycle first, then the fan-out reads, then the renderer/input `Option` plumbing, verified against the full suite after each step. No view is installed or swapped; every operation names the view it acts on.
- Left over: L4.0c–e (selection/navigation routing, Detail linking and playback across views, integrated acceptance). Physical interactive acceptance in a real terminal was not performed (headless rendering and `bench --dump` only). The L4.0a terminal-interruption observation recurred once; recorded below, not investigated.
- Binary size: `cargo build --offline --release` on this host, same command both sides: `gevh.exe` 2,575,872 → 2,610,176 (+34,304, +1.33%), `bench.exe` 1,529,856 → 1,566,208 (+36,352, +2.38%). Baseline measured from a detached worktree at `753203c`.

Agent: Coder S
Started: 2026-12-14T21:58:00+08:00
Completed: 2026-12-14T22:41:45+08:00

## Log

1. Views registry owns allocation. `Views` (src/session_view.rs) no longer names a
   primary view: it allocates monotonically increasing identities that are never
   reused, drops one by id, and reports its ids in allocation order. Tests:
   `allocation_gives_each_view_a_distinct_live_identity`.
2. Identity per Session tab. `App::view_ids: HashMap<(PaneId, Option<usize>),
   SessionViewId>` maps a pane's Session tab (`None`) and each extra Session tab
   (`Some(n)`) to its own view; `App::view_id` returns `Option`, so a pane that owns
   no Session tab resolves to nothing instead of someone else's view. `session_view`
   and `focused_session_view` are the pane-scoped conveniences.
   `sync_session_views` derives the mapping from open tabs and drops views of closed
   tabs, closed panes and replaced layouts. It runs from `workspace`,
   `set_kind_in` (add tab, tab click, kind change), `close_focused_tab`,
   `close_focused_pane`, `restore_layout` and `choose_layout`; `replace_layout` clears
   the registry. A view allocated after a snapshot is installed starts on the current
   projection (slots, first selection, parked Follow), matching the initial view.
3. Shared projection, per-view state. `sync_wall` builds `wall_ids`, `wall_groups`,
   `context` and `live_id` once, then reindexes every view from it: each keeps its own
   slot count for its own mode, its selection by identity, its anchor and its geometry.
   `seek`, recording restart and demo restart reset per view instead of one view, and
   `refresh_view_geometry` re-lays out each view at the width of the pane that draws it.
4. No view swapping. Rendering and input still take the view id resolved from the
   receiving pane; nothing is installed for a frame. `ui::draw_detail_tab` takes the
   mode from `App::detail_in_context`, i.e. the same view its unpinned selection comes
   from, so mode and selection cannot disagree.
5. Detail default source. `session_focus` records the Session view that last received
   keys or mouse input; `default_view_id` prefers it and falls back to the first view
   allocated. Unpinned Detail, its `in_context` presentation and the bottom-bar status
   use it. Pinned and Live are untouched.
6. Tests. The temporary shared-view contract test is replaced by five independent-view
   tests; `session_navigation_uses_the_receiving_pane_width` now asserts each pane's
   own view instead of one shared selection.

## Requirements

- [x] Allocate a distinct, stable SessionView identity for each Session tab.
  - Where: `src/session_view.rs` (`Views::allocate`, `remove`, `ids`), `src/app.rs` (`view_ids`, `view_id`, `session_view`, `sync_session_views`).
  - Evidence: `cargo test --offline --lib each_session_tab_and_pane_owns` — two extra tabs and a split pane all get distinct ids, and `wall != first_extra != second_extra`; `allocation_gives_each_view_a_distinct_live_identity` asserts identities are never reused after removal.
- [x] Handle view creation, tab closure, panel closure, splitting, layout restoration and layout replacement.
  - Where: `sync_session_views` called from `workspace`, `set_kind_in`, `close_focused_tab`, `close_focused_pane`, `restore_layout`, `choose_layout`; `replace_layout` clears `views` and `view_ids`.
  - Evidence: same test — closing Session tab 2 drops only its view (S1's view and mode survive), closing the right pane drops only its view; `imported_gev_workspace_and_shell` passes through `choose_layout` + `restore_layout` (a restored tab gets a fresh view seeded from the current projection).
- [x] Preserve existing independent terminal ownership, panel zoom and tab persistence.
  - Where: no change to `insert_shell`, `pane_areas`/`zoomed`, or layout serialization.
  - Evidence: `cargo test --offline --lib shell_identity` — 11 passed (terminal ownership, split, close, zoom, restore), plus `zoom_rebuilds_mouse_hit_regions_before_during_and_after`, `panel_tabs_survive_a_relaunch`, `session_tab_duplicates_and_active_index_survive` and `named_presets_round_trip_and_restore_geometry`.
- [x] Keep session data, recording ingestion and playback ownership shared.
  - Where: `App` still owns `session`, `imported`, `playback`, `playback_frame`, `clock_ms`, `arrived`, `wall_ids`, `wall_groups`, `context`, `live_id`; no view owns any of them.
  - Evidence: no new field on `SessionView`; `managed.rs` and `seek` reset per view but read the same recording.
- [x] Build shared projections once and maintain view-specific slot counts and geometry.
  - Where: `App::sync_wall` (one `wall_order` + one `Context::new`, then a per-view reindex), `SessionView::slots`, `refresh_layout(view_id, width)`.
  - Evidence: `a_session_update_reindexes_every_view_without_moving_its_position` — both views' `slots` follow the new projection, their selections keep the same identity, and each `flow.count` equals its own `slots`.
- [x] Ensure Execution and Context views can render simultaneously at different panel widths.
  - Where: `ui::draw_pane` resolves `view_id(pane, tab)` per pane and passes it to `draw_wall_area`; every number in `draw_wall_area`/`prepare_wall` comes from that view.
  - Evidence: `two_panes_render_different_modes_in_one_frame` — left `in_context == false`, right `in_context == true` at the two different widths of a 0.67 split, `flow.width` equals each body's width, the Context pane's text starts with `01`, and drawn slots reach past `wall_ids.len()` but stay under `context.count`.
- [x] Refresh every relevant view when the underlying session changes.
  - Where: `sync_wall`, `seek`, `control_at` restart, `managed::attach`, `restart_session` iterate `views.ids()`; `refresh_view_geometry` re-lays each view at its own pane width.
  - Evidence: same update test, plus the unchanged playback suite (`seek_preserves_pins_…`, `rendered_playback_states`, `session_progress_*`).
- [x] Do not reintroduce temporary active-view swapping.
  - Where: no field installs or stashes a view. `grep -n session_focus src/app.rs` shows one field, one read in `default_view_id`, one write in `note_session_input`, and two clears (view removal and layout replacement).
  - Evidence: rendering and input take the id resolved from the receiving pane; `prepare_wall` mutates one named view before the paint pass.
- [x] Preserve existing Detail behaviour; implement only the minimal Detail-source routing prerequisite.
  - Where: `detail_id`/`detail_event_index`/`answer_event`/`detail_in_context` read `default_view_id()`; Pinned and Live paths untouched.
  - Evidence: `follow_views_share_session_selection_until_one_is_pinned`, `detail_input_and_scrollbars_use_the_receiving_panes_geometry`, `imported_reprojection_tracks_selection_scroll_follow_and_pin`, `pinned_running_event_updates_without_animation_or_selection` pass.
- [x] Use the most recently interacted Session view as the intended default unpinned Detail source.
  - Where: `App::note_session_input` from Session-tab keys and Session mouse input (blocks, wheel, size and mode controls); `default_view_id` prefers it and falls back to the first allocated view.
  - Evidence: `an_unpinned_detail_reads_the_session_view_input_last_reached` — both unpinned Details show `Brick 1` after a click in the lower wall and `Brick 0` after a click in the newly split wall.
- [x] Replace the temporary single-shared-view contract test with independent-view tests.
  - Where: `every_session_tab_and_pane_resolves_to_the_one_shared_view` removed; `each_session_tab_and_pane_owns_a_distinct_session_view`, `two_panes_render_different_modes_in_one_frame`, `two_session_tabs_in_one_pane_keep_their_own_modes`, `a_session_update_reindexes_every_view_without_moving_its_position`, `an_unpinned_detail_reads_the_session_view_input_last_reached` added.
  - Evidence: the lib suite is 249 passed / 0 failed — 245 before this milestone, minus the retired contract test, plus the five new ones.
- [x] Verify: different modes in separate panels.
  - Where: `two_panes_render_different_modes_in_one_frame`.
  - Evidence: per-view `in_context`, per-view `slots`, per-view `flow`, rendered Context gutter in the right pane only.
- [x] Verify: different modes in tabs within the same panel.
  - Where: `two_session_tabs_in_one_pane_keep_their_own_modes` (S1 → Context, Wall stays Execution).
  - Evidence: both views' `in_context` and `slots` asserted after the switch.
- [x] Verify: mode retention across tab switches.
  - Where: same test, clicking the Wall tab and then S1's tab through `hits.tabs`.
  - Evidence: S1 returns with `in_context == true`, `slots == context.count`, `flow.count == context.count`; the Wall view keeps `wall_ids.len()`.
- [x] Verify: correct rendering at different panel widths.
  - Where: the two geometry assertions in the modes test and in the update test.
  - Evidence: `flow.width` equals each pane's own body width (38 vs 78 columns, ratios 0.67), and `flow.count == slots` for both.
- [x] Verify: view creation and removal without affecting other views.
  - Where: `each_session_tab_and_pane_owns_a_distinct_session_view`.
  - Evidence: closing a Context Session tab drops its view only; S1's view keeps `in_context == false`; closing a pane drops its views and keeps the others.
- [x] Verify: projection and geometry consistency during session updates.
  - Where: `a_session_update_reindexes_every_view_without_moving_its_position`.
  - Evidence: after appending records and `sync_wall`, `wall_ids.len()` and `context.count` match a fresh projection, both selections resolve to their original identities, and both flows match their slots at their own widths.
- [x] Verify: existing behavioural regressions.
  - Where: full suite plus release `bench --dump` comparison against `753203c`.
  - Evidence: `cargo test --offline --all-targets` — lib 249 passed / 0 failed / 10 ignored, `main` 4 passed, `duration_terminal` 1 passed, three consecutive runs. All eight `bench --dump` configurations byte-identical to the baseline build (see Verification).
- [x] Do not reopen the terminal-interruption investigation; record and rerun at most once if it recurs.
  - Where: "Verification" below.
  - Evidence: one failure observed in a full-suite run, one targeted rerun passed; investigation not reopened.

## Verification

Canonical project checks, branch tip `bd9a7cb`:
`cargo build --offline --release`, `cargo test --offline --all-targets` (lib 249 passed / 0 failed / 10 ignored, `main` 4 passed, `duration_terminal` 1 passed), `cargo clippy --offline --all-targets -- -D warnings`, `cargo fmt -- --check` — all clean, three consecutive full-suite runs.

Behaviour-preservation evidence beyond the suite: the release `bench --dump` output is byte-identical between a baseline build of `753203c` (detached worktree, same toolchain, same command) and this branch for eight configurations — defaults 120x34, `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`. Single-pane rendering therefore did not change.

Independent rendering is demonstrated headlessly by the five new tests above; a physical run in a real terminal was not performed, so two Session tabs side by side with different modes remain a manual-acceptance item.

### Terminal-interruption observation (recurred once)

`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` failed once during this milestone's first full-suite run, in the same way recorded in L4.0a: after Ctrl+C the child was still running.

```
thread 'app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone' panicked at src\app.rs:7559:13:
terminal never printed "AFTER_A"; it shows:
ncode@ButterFlash MSYS ~/scripts/gevh (l4-0a-session-view-state)
$ sleep 30
```

One targeted rerun was performed and passed (`cargo test --offline --lib interrupting_one_terminal_leaves_the_other_alone` → 1 passed), and three later full-suite runs passed. The investigation was not reopened, per the assignment. This remains an unresolved verification observation, not a confirmed regression; L4.0b does not touch PTY creation, key delivery or `pump_shells`.

## Changes to existing assertions

No existing behavioural assertion was weakened, and only one was rewritten:

- `session_navigation_uses_the_receiving_pane_width`: its final `app.view().sel == Some(expected)` encoded one shared selection. It is now three assertions — the receiving pane's `flow.width`, the receiving view's own selection (untouched by a wheel elsewhere), and the other pane's preserved selection.
- `follow_views_share_session_selection_until_one_is_pinned` is unchanged and passes: until the wall is clicked, the newly split wall pane's unpinned Detail falls back to the first allocated view, so it still opens on `Brick 0`.
- `detail_input_and_scrollbars_use_the_receiving_panes_geometry`, the `context::tests` family and the playback family needed no assertion change; they read `app.view()`, which still resolves to the pane-0 view until a Session view receives input.

## Original prompt (verbatim)

# L4.0b — Independent Session Rendering and Display Modes

L4.0a is provisionally accepted.

Continue from branch `l4-0a-session-view-state`, checkpoint `753203c`, with the implementation at `72ccf15`.

Read the L4.0a task record and its documented future stage boundaries.

## Objective

Enable independent SessionView instances for individual Session tabs and panels.

Two visible Session panels must be able to render different modes simultaneously. Switching between Session tabs must retain their respective modes.

## Requirements

- Allocate a distinct, stable SessionView identity for each Session tab.
- Handle view creation, tab closure, panel closure, splitting, layout restoration and layout replacement.
- Preserve existing independent terminal ownership, panel zoom and tab persistence.
- Keep session data, recording ingestion and playback ownership shared.
- Build shared projections once and maintain view-specific slot counts and geometry.
- Ensure Execution and Context views can render simultaneously at different panel widths.
- Refresh every relevant view when the underlying session changes.
- Do not reintroduce temporary active-view swapping.

Preserve existing Detail behaviour. If independent rendering requires minimal Detail-source routing, implement only that prerequisite.

Use the most recently interacted Session view as the intended default unpinned Detail source.

## Verification

Replace the temporary single-shared-view contract test with independent-view tests.

Verify:

1. Different modes in separate panels.
2. Different modes in tabs within the same panel.
3. Mode retention across tab switches.
4. Correct rendering at different panel widths.
5. View creation and removal without affecting other views.
6. Projection and geometry consistency during session updates.
7. Existing behavioural regressions.

Do not weaken existing behavioural assertions.

The terminal-interruption test failure recorded during L4.0a remains an unresolved verification observation. If it recurs, record the failure and perform at most one targeted rerun. Do not reopen the investigation in this milestone.

## Scope

Complete L4.0b only.

Do not undertake the complete navigation, Detail linking, playback or multi-session refactor.

Preserve coherent intermediate commits. Run targeted tests and the relevant regression suite, build the release binary, update the task record and commit.

Stop at awaiting evaluation, including if verification remains incomplete.
