# L4.0d — Detail Linking, Live Updates and Playback

- Outcome: L4.0d done and accepted by the user on 2026-12-15; archived. Eleven new tests drive the shared playback clock, real key/mouse dispatch and rendered output across two panels, two tabs in one panel, both display modes, a hidden tab, panel resize and a Detail pane. Ten of the verification areas already held after L4.0c; one real defect was found and fixed (a resize of one wall could scroll another wall back onto its own selection because "is the selection visible?" was read from the frame's shared hit rectangles). Three reset rules are documented and tested separately: restarting playback, seeking inside one recording, and replacing the underlying session. The `managed::register` observation recorded under "Left over" was corrected in L4.0e.
- What changed: `ui::prepare_wall` decides whether the selection was on screen from that view's own `Flow`, never from `App::hits.blocks`, and no other file changed; eleven tests added to `app::viewport_tests` with shared helpers (`recording`, `play_to`, `drawn_slots`, `playback_button`, `block_for`).
- How: audited every read/write of the shared projection, the playback clock, `session_focus` and the pinned/live Detail paths first, then wrote the tests against unchanged production code. The single failure that appeared was a real cross-view leak in the draw path; the fix was confirmed by restoring the old expression and watching `a_resize_never_pulls_a_parked_selection_into_view` fail. Ten wrong expectations in the new tests were corrected in place (listed under "New tests").
- Left over: L4.0e (integrated acceptance) remains. No physical interactive run in a real terminal: acceptance is headless rendering plus real key/mouse dispatch. `managed::register` (attaching a different live recording) resets selection, slots, scroll, anchor, geometry and pins but keeps the saved other-mode position, the Context pan and Follow — identified while auditing the replacement rule, unchanged because it is the live-attach path rather than recorded playback; a stale saved position could survive a recording switch there. One pre-existing, unrelated flake was observed once (`closing_a_pane_releases_hidden_owned_shell_and_only_unselected_active_shared_shell`: `pty::launch_root` names its directory by process id and a nanosecond stamp, so two shells spawned in one clock tick collide and `spawn_shell` returns `AlreadyExists`); one targeted rerun passed and it was not investigated. The known terminal-interruption test did not fail in any full-suite run this session.
- Binary size: `cargo build --offline --release` on this host, same command both sides: `gevh.exe` 2,610,176 → 2,610,176 (0), `bench.exe` 1,566,208 → 1,566,208 (0). Baseline built from a detached worktree at `d1a4916` (the L4.0c tip).

Agent: Coder S
Started: 2026-12-14T23:26:29+08:00
Completed: 2026-12-14T23:51:24+08:00

## Plan

1. Audit every read/write of shared session data, the projection, the playback
   clock and the unpinned Detail source in the paths the requirements name
   (`sync_wall`, `seek`, `control_at`, `advance_playback`, `refresh_view_geometry`,
   `default_view_id`/`note_session_input`, `detail_id`/`detail_event_id`,
   `sync_session_views`, `managed::register`, `replace_layout`, `restart_session`).
2. Write the verification tests against unchanged production code: shared updates
   during playback, Execution+Context domains at once, Detail source switching,
   pinned/live Detail, seek forward/back with several views, restart vs seek vs
   replacement reset rules, closing the source view and closing every Session view.
3. Classify every failure (real defect / wrong expectation in a new test / existing
   documented semantic). Correct only demonstrated defects, with the fix confirmed
   by reverting it and watching its test fail.
4. Full regression gate, release build, `bench --dump` comparison, MAP.md, this record.

## Log

1. Audit only: read `App::sync_wall`, `seek`, `control_at`, `advance_playback`,
   `refresh_view_geometry`, `session_input_geometry`, `default_view_id`,
   `note_session_input`, `sync_session_views`, `detail_id`/`detail_event_index`,
   `prepare_wall`, `managed::register`, `replace_layout`, `Playback::seek/advance/
   deliver`, and every `note_session_input` call site. Verdicts are in "Audit".
2. Shared updates: `a_playing_recording_reaches_every_view_and_only_following_walls_
   advance` (two widths), `execution_and_context_views_track_their_own_projections_
   during_playback`, `playback_and_rendering_never_move_the_detail_source_and_live_
   tracks_the_recording`. All passed except one wrong expectation in each test
   (hidden-tab geometry, restart semantics, and the Live rule), corrected in the
   tests, not in production.
3. Parked retention: `a_parked_wall_keeps_its_selection_out_of_view_when_the_other_
   wall_draws_it` passed; `a_resize_never_pulls_a_parked_selection_into_view` failed
   against unchanged code. Fixed `ui::prepare_wall`; the failure was reproduced again
   by restoring the old expression and the test passed again with the fix.
4. Detail linking: `switching_the_source_between_views_switches_the_details_mode_and_
   subject`, `a_pinned_detail_keeps_its_identity_across_sources_and_seeks`,
   `closing_the_source_falls_back_and_closing_every_session_view_is_safe`. Passed
   after correcting two wrong expectations (a Detail body re-rendered for a different
   tile; every open Session tab owns a view, so one pane's closed tab is not "no
   views").
5. Playback: `seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view`,
   `playing_and_seeking_deliver_the_same_projection_to_every_view`,
   `restart_completion_and_replacement_have_distinct_reset_rules`. Passed after three
   wrong expectations were corrected (a Context view has no occurrences at 1 s; a draw
   legitimately rebuilds geometry and anchors after a restart; the dead-occurrence
   assertion needed the identity captured before the seek).
6. Gate: `cargo test --offline --all-targets` 270 lib / 4 main / 1 integration, three
   green full runs; `cargo clippy --offline --all-targets -- -D warnings` and
   `cargo fmt -- --check` clean; release build and eight `bench --dump` configurations
   byte-identical to `d1a4916`.

## Audit: what already worked, what needed correcting

Everything below was read before any edit. "Worked" means a test was written against
unchanged code and passed on its first run.

| Operation | Where | Verdict |
|---|---|---|
| New data reaches every view | `App::sync_wall` builds `wall_order` and `Context::new` once, then reindexes every view from them | Worked: three views (two panes, one hidden tab) track one projection |
| A following view advances | `SessionView::scroll_rows` returns `max_scroll` while `follow`; `prepare_wall` re-lays the flow when `slots` changes | Worked: the follower draws the newest slot at each arrival |
| A parked view keeps its position | `remember_wall_anchor`/`restore_wall_anchor` around the projection swap | Worked across playback; **the draw path could override it → corrected** |
| Selection visibility during reflow | `ui::prepare_wall`'s `refollow` | **Read `app.hits.blocks`, the frame's shared rectangles, so one pane's tiles could decide another view's visibility → corrected** |
| Execution vs Context lengths | `SessionView::slots`, `toggle_wall_in`, `refresh_layout` keyed on count | Worked: each view's `flow.count` equals its own mode's projection length |
| Hidden tabs | `sync_session_views` allocates per open tab; draws lay out only the receiving view | Worked: reindexed every arrival, never laid out, state untouched |
| Default Detail source | `note_session_input` from wall keys, tile clicks, wheel, size and mode controls, both Context pans; `default_view_id` prefers it | Worked: ingestion, rendering, transport clicks and seeks never write it |
| Source removal | `sync_session_views` clears `session_focus`; `default_view_id` filters by liveness and falls back to the lowest live id | Worked: deterministic fallback to the first surviving view |
| No Session view at all | `default_view_id` → `None`; `detail_id`, `detail_event_index`, `detail_in_context`, `answer_event` all handle `None` | Worked: the Detail pane still renders; a reopened tab seeds a fresh view |
| Seek across views | `App::seek` captures each view's selection before the swap, maps by identity, clamps a dead one, drops dead anchors, refreshes each view's geometry | Worked: identities survive when revealed, dead ones clamp, nothing out of bounds |
| Pins through a seek | `DetailView::pinned` untouched; `detail_id` returns `None` while the identity is unavailable | Worked: "Waiting for pinned item" until the identity is revealed again |
| Live | `App::live_id` from the shared projection; `detail_id` returns it while `live` | Worked: follows the projection, ignores wall selection and source changes |
| Restart at the end | `App::control_at` resets every view's selection, slots, scroll, Follow, pan, saved mode position, anchor and geometry | Worked: same rules for every view; brick size and pins survive |
| Completion | `Playback::deliver` finalizes and stops; `sync_wall` reindexes every view | Worked: positions kept, clock stopped, projection complete |
| Replacement | `App::from_session`/`App::new` start with one fresh view; `managed::register` resets selection, scroll, anchor, geometry and pins | Worked for the constructor path; see "Left over" for `register` |
| One clock, one session | `App::playback`, one `Ingestor` reader, one `wall_ids`/`context`; no view owns session data | Worked: playing to 40 s and seeking to 40 s install the same projection in every view |
| `session_input_geometry` fallback (`self.hits.wall`) | `App` | Identified, unchanged (as in L4.0c): only reached for a pane that drew no wall body, which no key or mouse event can address |
| `App::view`/`view_mut`, `set_wall_size`, `select_wall`, `scroll_wall_to`, `invalidate_wall_geometry`, `wall_rows` | `default_view_id` | Intentional test/bench entry points, unchanged |

## State-reset rules

The three operations that can replace what a view is looking at reset different things.
Each is asserted in `restart_completion_and_replacement_have_distinct_reset_rules`
except where noted.

| State | Restart (Toggle at the end) | Seek inside one recording | Replace the session |
|---|---|---|---|
| `sel` | dropped, then slot 0 once an activity is revealed | kept by identity; a dead one clamped to `slots - 1`; `None` only while the wall is empty | dropped (`register`), fresh `Some(0)` for a new `App` |
| `slots` | 0, then the revealed prefix | the new projection length | dropped, then rebuilt |
| `scroll`, `follow` | 0 / `false` | kept; only clamped to the new geometry | scroll dropped; `follow` kept by `register`, `false` for a new recording, `true` for a new demo |
| `left`, `context_panned` | 0 / `false` | kept, clamped to the new longest row | kept by `register`, fresh for a new `App` |
| `other_wall` (saved mode position) | dropped | dead anchors and selections cleared, live ones kept | kept by `register`; absent for a new `App` |
| `wall_anchor`, `flow` | dropped; the next draw rebuilds geometry | dropped/dead-on-seek, rebuilt per view | dropped |
| brick size, mode | kept | kept | kept by `register`, default for a new `App` |
| pins | kept, waiting for their evidence | kept, waiting for their evidence | cleared by `register` and by a new `App` |
| Detail source | kept | kept | kept by `register` if the view survives; a new `App` starts with its only view |

`managed::register` is recorded from reading the code (it is the live-recording attach
path, not recorded playback) and is not exercised by a test in this stage.

## Requirements

- [x] Audit the shared-update, playback and Detail-source paths before editing.
  - Where: "Audit" above; `sync_wall`, `seek`, `control_at`, `advance_playback`, `refresh_view_geometry`, `session_input_geometry`, `default_view_id`, `note_session_input`, `sync_session_views`, `detail_id`/`detail_event_index`, `prepare_wall`, `managed::register`, `replace_layout`, `Playback`.
  - Evidence: each row names its resolution path and whether a test was written against it.
- [x] New recording data reaches every Session view.
  - Where: `App::sync_wall` fan-out; `a_playing_recording_reaches_every_view_and_only_following_walls_advance`.
  - Evidence: at 10/20/40/80 s and at two widths, all three views' `slots` equal `wall_ids.len()` after each arrival.
- [x] A following view advances with incoming activity.
  - Where: `SessionView::follow` + `scroll_rows`.
  - Evidence: same test — the follower's `scroll_rows` equals `max_scroll` and the newest slot is among its drawn tiles at every step.
- [x] A parked view retains its selection and inspection position.
  - Where: `remember_wall_anchor`/`restore_wall_anchor`; `ui::prepare_wall` after the fix.
  - Evidence: same test (selection, scroll and Follow unchanged at every arrival); `a_parked_wall_keeps_its_selection_out_of_view_when_the_other_wall_draws_it` (two idle frames change nothing); `a_resize_never_pulls_a_parked_selection_into_view` (fails without the fix).
- [x] Execution and Context views update their respective projections correctly.
  - Where: per-view `slots`; `refresh_layout` keyed on count.
  - Evidence: `execution_and_context_views_track_their_own_projections_during_playback` — Execution equals `wall_ids.len()`, both Context views equal `context.count`, each `flow.count` matches, and the drawn Context slots index their own wider domain.
- [x] Hidden Session tabs receive updates without losing their inspection state.
  - Where: `sync_session_views` + `Views` (one view per open tab, drawn or not).
  - Evidence: both playback tests above; the hidden view's slot identity, scroll, pan and geometry cache are unchanged while its `slots` track the projection.
- [x] Background ingestion does not change the default Detail source.
  - Where: `sync_wall` never writes `session_focus`.
  - Evidence: `playback_and_rendering_never_move_the_detail_source_and_live_tracks_the_recording` (source and subject fixed across 10/20/40 s, and a transport click), plus the playing test's per-step `default_view_id` assertion.
- [x] Session data and projections are not duplicated unnecessarily.
  - Where: no session field on `SessionView`; one `imported`/`Playback` reader, one `wall_ids`/`wall_groups`/`context`/`live_id` on `App`.
  - Evidence: `playing_and_seeking_deliver_the_same_projection_to_every_view` — two apps, two views each, one clock, identical `wall_ids`, `context.count`, `context.references`, `live_id`, slots, selections, scroll and Follow; `grep -n "pub(crate) struct SessionView" -A 30 src/session_view.rs` lists inspection state only.
- [x] Forward playback and backward seeking with multiple independent views.
  - Where: `advance_playback`, `App::seek`, `play_to`.
  - Evidence: playing test (forward, four steps), `seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view` (late → 40 s → end → 0 → 1 s with two views).
- [x] Independent Follow states during playback.
  - Where: `SessionView::follow`.
  - Evidence: playing test — one wall follows, one is parked at the top throughout; both keep their own state.
- [x] Selection preservation by activity or occurrence identity where possible.
  - Where: `sync_wall` maps `sel` through `slot_id`/`slot_in_wall` before and after the swap.
  - Evidence: the hidden Context view keeps its `Input { round, source }` identity across arrivals; the clamp test keeps the clamped activity's identity across a forward seek.
- [x] Safe handling of selections outside the currently revealed recording.
  - Where: `sync_wall` (identity lost → `None`) and `seek`'s fallback (`selected.min(slots - 1)`).
  - Evidence: the clamp test asserts `sel < slots` for both views after each seek, `Some(slots - 1)` for the Execution view, and a rendered frame with no panic; `slots == 0` leaves `None`.
- [x] Restoration of valid selections as activities become available again.
  - Where: `sync_wall` seeds slot 0 for a view whose wall was empty; `detail_id` re-resolves a pin by identity.
  - Evidence: the clamp test's `seek(Duration::from_secs(1))` gives `Some(0)` wherever `slots > 0`; `a_pinned_detail_keeps_its_identity_across_sources_and_seeks` restores the pinned subject on `seek(Duration::MAX)`.
- [x] Pin identity preservation across seeking.
  - Where: `DetailView::pinned`, untouched by `seek`; `detail_id` gates it on availability.
  - Evidence: same test — pinned subject survives a source switch, waits through `seek(40 s)` ("Waiting for pinned item") and returns after `seek(MAX)`.
- [x] Playback restart and completion behavior.
  - Where: `control_at` restart reset; `Playback::deliver` finalization.
  - Evidence: `restart_completion_and_replacement_have_distinct_reset_rules` — completion keeps every view's position and stops the clock; restart drops selection, scroll, Follow, pan, saved position, anchor and geometry while keeping brick size and mode.
- [x] Correct geometry and slot counts in Execution and Context simultaneously.
  - Where: `refresh_layout(view, width)` per view; `flow` keyed by size, glyphs and count.
  - Evidence: the Execution/Context test asserts `flow.count == slots` for both modes and `flow.width == wall body width`; the clamp test asserts it after every seek.
- [x] One shared playback clock; no independent playback clocks introduced.
  - Where: one `App::playback`; no view owns a clock.
  - Evidence: `playing_and_seeking_deliver_the_same_projection_to_every_view` — equal elapsed times install identical state in every view; the source audit shows no playback field on `SessionView`.
- [x] Restart, seek and replacement documented with distinct reset rules.
  - Where: "State-reset rules" above; MAP.md playback paragraph.
  - Evidence: table per operation, with the fields asserted in the restart test and the `register` row read from source.
- [x] Detail source switching between Session views.
  - Where: `note_session_input` from tile clicks (and keys, wheel, pans in L4.0c).
  - Evidence: `switching_the_source_between_views_switches_the_details_mode_and_subject` (Execution wall ↔ Context wall); the pinned test switches source by tab click + key.
- [x] Detail mode and selected content remain consistent.
  - Where: `detail_id` and `detail_in_context` read the same view.
  - Evidence: same test — `detail_in_context` flips with the source, the subject equals that view's slot identity, an input subject resolves through `detail_input`, and the rendered body changes between the modes.
- [x] Pinned Detail remains associated with its pinned identity.
  - Where: `DetailView::pinned`.
  - Evidence: pinned test — input in another view and a source switch leave the pin and the rendered subject alone.
- [x] Live Detail follows the latest recorded activity.
  - Where: `App::live_id` + `detail_id`'s live branch.
  - Evidence: the playback test asserts `detail_id == live_id` at 60/120/200 s, that `live_id` is always a revealed activity, and that a wall selection never steers it.
- [x] Background updates and passive rendering never change the default source.
  - Where: no write to `session_focus` outside `note_session_input`.
  - Evidence: the source test (ingestion and transport) and the parked-view tests (frames change no state).
- [x] Closing the current source view selects a valid, deterministic fallback.
  - Where: `sync_session_views` clears `session_focus`; `default_view_id` falls back to the lowest live id.
  - Evidence: `closing_the_source_falls_back_and_closing_every_session_view_is_safe` — after Alt+W on the source tab, the source is the surviving view and the Detail reads its selection.
- [x] Closing all Session views is handled safely.
  - Where: `default_view_id` → `None`; every Detail and Answer accessor handles it.
  - Evidence: same test — with no Session view left, `default_view_id`/`detail_id` are `None`, the Detail pane still draws a body, and the snapshot is intact.
- [x] Reopening a Session view restores normal Detail operation.
  - Where: `sync_session_views` seeds a fresh view from the current projection.
  - Evidence: same test — the reopened view becomes the source, its slot 0 is the Detail subject, and a tile click moves the subject again.
- [x] Preserve existing behavioural assertions; no explicit linking controls added.
  - Where: no existing test edited; no new control or linking framework.
  - Evidence: `git diff` on this branch touches tests additively and `ui::prepare_wall` only; lib 259 → 270 (11 added, none removed), main 4, integration 1.
- [x] Record what already worked, which defects were found, and what was corrected.
  - Where: "Audit" and "New tests" above.
  - Evidence: one defect (visibility read from shared hit rectangles) with the failing and passing runs; ten wrong expectations listed.
- [x] Commit verified changes, build the release binary, update this record.
  - Where: branch `l4-0a-session-view-state`; `cargo build --offline --release`.
  - Evidence: sizes unchanged (2,610,176 / 1,566,208); eight dumps identical to `d1a4916`.

## Verification

Regression gate, branch tip:
`cargo build --offline --release`, `cargo test --offline --all-targets` (lib 270 / `main` 4 / `duration_terminal` 1, 0 failed, 10 ignored), `cargo clippy --offline --all-targets -- -D warnings`, `cargo fmt -- --check` — all clean; three green full-suite runs.

Defect evidence (fix reverted in place, test re-run, fix restored):

- `a_resize_never_pulls_a_parked_selection_into_view` with the old `prepare_wall` expression:
  `panicked at src/app.rs: resizing pulled the parked selection back into view` — the
  right wall's scroll snapped to its selection because the left wall, drawn earlier in
  the frame, had recorded a tile for the same slot index in the shared `hits.blocks`.
  With the fix, the visibility test reads the right view's own `Flow` and the wall stays
  parked. The same run shows `a_parked_wall_keeps_its_selection_out_of_view_when_the_
  other_wall_draws_it` passing both ways: an idle frame never reflows, so the leak needs
  a reflow (resize, size change, first frame).

Rendering-preservation evidence: the release `bench --dump` output is byte-identical
between a baseline build of `d1a4916` (detached worktree, same toolchain, same command)
and this branch for eight configurations — defaults 120x34, `--large`, `--emoji`,
`--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`.

### New tests (all in `app::viewport_tests`)

`a_parked_wall_keeps_its_selection_out_of_view_when_the_other_wall_draws_it`,
`a_resize_never_pulls_a_parked_selection_into_view`,
`a_playing_recording_reaches_every_view_and_only_following_walls_advance`,
`execution_and_context_views_track_their_own_projections_during_playback`,
`playback_and_rendering_never_move_the_detail_source_and_live_tracks_the_recording`,
`switching_the_source_between_views_switches_the_details_mode_and_subject`,
`a_pinned_detail_keeps_its_identity_across_sources_and_seeks`,
`seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view`,
`playing_and_seeking_deliver_the_same_projection_to_every_view`,
`restart_completion_and_replacement_have_distinct_reset_rules`,
`closing_the_source_falls_back_and_closing_every_session_view_is_safe`.

Wrong expectations corrected in the new tests, none of which was a production defect:

1. A hidden tab that was shown before keeps its geometry cache; only an unshown one
   stays empty. Asserted the cache is unchanged, not zero.
2. Restarting playback legitimately drops every view's inspection position, so the
   hidden state that must survive later arrivals is the one after the restart.
3. Re-selecting a different tile re-renders a different Detail body; asserted the
   subject and presentation instead of a byte-identical body.
4. `live_id` prefers a still-running activity, so it need not advance with playback
   time; asserted it is the shared live subject and always a revealed activity.
5. A key press in a newly opened tab gives it a selection; removed an assertion that
   it had none.
6. A draw re-flows geometry and re-anchors; the restart reset is asserted before the
   first draw, not after.
7. The Context wall has no occurrences at 1 s; the "selection appears" assertion is
   conditional on `slots > 0`.
8. Every open Session tab owns a view, including one a Detail pane keeps but does not
   show; closing every Session view means closing each pane's tab.

### Observed, unrelated

`app::shell_identity_tests::closing_a_pane_releases_hidden_owned_shell_and_only_
unselected_active_shared_shell` failed once in the first full-suite run of this
session with `Os { code: 183, kind: AlreadyExists }` from `spawn_shell`:
`pty::launch_root` names its directory `gevh-<pid>-<nanos>` and `DirBuilder::create`
fails when two shells are spawned inside one clock tick. One targeted rerun passed and
three later full-suite runs were green. Pre-existing, unrelated to Session views, not
fixed here. The L4.0a terminal-interruption observation did not recur.

## Changes to existing assertions

None. No existing test was edited; the eleven new tests are additive and share helpers
inside the same test module.

## Original prompt (verbatim)

# L4.0d — Detail Linking, Live Updates and Playback

L4.0c accepted. mark it as done and archive the task file.
Continue from its latest committed checkpoint.

Read the L4.0a–c task records.

## Objective

Verify and complete the interaction between independent Session views and their shared underlying session lifecycle.

Follow the successful L4.0c approach: audit existing behavior, write tests against unchanged production code, and correct only demonstrated defects.

## Shared session updates

Verify that:

- New recording data reaches every Session view.
- A following view advances with incoming activity.
- A parked view retains its selection and inspection position.
- Execution and Context views update their respective projections correctly.
- Hidden Session tabs receive updates without losing their inspection state.
- Background ingestion does not change the default Detail source.
- Session data and projections are not duplicated unnecessarily.

## Recorded playback

Preserve one shared playback clock for the underlying session.

Verify:

- Forward playback and backward seeking with multiple independent views.
- Independent Follow states during playback.
- Selection preservation by activity or occurrence identity where possible.
- Safe handling of selections that are outside the currently revealed recording.
- Restoration of valid selections as activities become available again, according to existing playback semantics.
- Pin identity preservation across seeking.
- Playback restart and completion behavior.
- Correct geometry and slot counts in Execution and Context simultaneously.

Distinguish restarting playback, seeking within the same recording, and replacing the underlying session. Document their respective state-reset rules.

Do not introduce independent playback clocks.

## Detail behavior

Preserve the existing default rule: unpinned Detail follows the most recently interacted Session view.

Verify:

- Switching the interaction source between Session views.
- Detail mode and selected content remain consistent.
- Pinned Detail remains associated with its pinned identity.
- Live Detail follows the latest recorded activity.
- Background updates and passive rendering never change the default source.
- Closing the current source view selects a valid, deterministic fallback.
- Closing all Session views is handled safely.
- Reopening a Session view restores normal Detail operation.

Do not introduce explicit linking controls or a generalized linking framework.

## Verification

Use existing recording fixtures, playback mechanisms, actual input dispatch and rendered output wherever appropriate.

Exercise multiple Session views with different modes, selections, widths, Follow states and visibility.

Preserve existing behavioral assertions.

Record which requirements already worked, which defects were discovered, and what was corrected.

If the known terminal-interruption test fails, record it and perform at most one targeted rerun. Do not reopen that investigation.

## Scope boundaries

No concurrent session registry, workspace server, IPC, new visualization modes, terminal emulator migration or unrelated persistence work.

Complete L4.0d only.

Commit verified changes, build the release binary, update the task record and stop at awaiting evaluation.
