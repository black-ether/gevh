# L4.1f — Integrated acceptance

- Agent: Coder S
- Started: 2026-12-15T20:11:17+08:00
- Completed: 2026-12-15T20:20:24+08:00
- Baseline revision: `bd5a5efdc115dfdf5df4edd12b4c27c8a75d94e2` on `l4-1a-session-ownership` (source identical to L4.1e implementation commit `12129d1`; task/evidence tree differs only by archived records).

## Report

- Outcome: done — integrated acceptance complete, all final gates pass; awaiting independent evaluation. Nothing merged into `main`; L4.2 not started.
- What changed: no production or test source changes. Added this record and the `tasks/archive/l4-1f-final/` evidence tree only.
- How: audited the ownership boundaries against source, mapped every integrated scenario to existing tests (all 11 scenarios already covered, no new tests needed), ran one integrated gate (`cargo test --all-targets`, strict Clippy, fmt check, release build, eight `bench --dump` comparisons against the pre-L4.1 baseline), and enumerated the single-session boundaries L4.2 must change.
- Left over: two full-suite runs hit the known PTY settle-flake pattern (`app::detached_tests::wait_quiet`: "the shell never settled", two tests — new in L4.1d.2 and first observed during L4.1e, with the same helper/panic pattern at baseline in `shell_identity_tests`; `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`: "terminal never printed AFTER_A", the recorded L4.0e flake); every isolated rerun and the third full run passed. The launch-directory collision stays tracked in `tasks/fix-pty-launch-collision-1215-0018.md`. Ten `#[ignore]` opt-in tests were not run (prerequisites unchanged from the L4.0e review; listed below). The agent performed no interactive run; the physical checklist is for the user. No unexplained product defects found.
- Binary size: unchanged from L4.1e final (`gevh.exe` 2,745,344, `bench.exe` 1,664,000, `inspect.exe` 510,976; source identical), measured with `cargo build --release`; see `tasks/archive/l4-1f-final/sizes.txt`.

## Requirements

- [x] Record the exact starting revision.
  - Where: Baseline revision line above.
  - Evidence: `git rev-parse HEAD` = `bd5a5efdc115dfdf5df4edd12b4c27c8a75d94e2`, clean worktree before edits.
- [x] Ownership audit: workspace, window, view, terminal placement, session-qualified targets, identity reuse.
  - Where: "Ownership audit" below; source contracts in `src/app/workspace.rs`, `src/app/window.rs`, `src/session_view.rs`, `src/app/tab_strip.rs`, `src/app/detail.rs`, `src/app/terminals.rs`.
  - Evidence: code inspection plus named ownership tests in the final green run.
- [x] Integrated behavior: map all eleven scenarios to existing tests; add coverage only for meaningful gaps.
  - Where: "Integrated behavior acceptance matrix" below.
  - Evidence: every scenario maps to passing tests in the final `cargo test --all-targets`; no gap remained, so no tests were added.
- [x] Final verification gate: all-target tests, strict Clippy, fmt, release build, eight benchmark dumps.
  - Where: `tasks/archive/l4-1f-final/{test.log,clippy.log,fmt.log,build.log,sizes.txt,dump-*.txt,dump-final.sha256,test-inventory.txt,test-inventory-all.txt}`.
  - Evidence: test exit 0 (lib 330 passed / 0 failed / 10 ignored, main 4, duration_terminal 1); Clippy exit 0; fmt exit 0; release build exit 0; all eight dump hashes match `tasks/archive/l4-1a-baseline/dump-baseline.sha256`.
- [x] Account for intentional behavior changes, test inventory differences and binary size changes.
  - Where: "Final verification" below.
  - Evidence: no source changes → no intentional rendering changes; lib inventory 340 → 340 names (0 added/removed); total all-target inventory 345 names; release sizes unchanged.
- [x] L4.2 readiness: every remaining single-session restriction and exact boundaries to change; not implemented.
  - Where: "L4.2 prerequisites" below.
  - Evidence: production code untouched; boundaries cite current file/function locations.
- [x] Delivery: acceptance record, outstanding defects/limitations, physical checklist; MAP.md not expanded; commit and push; stop at awaiting evaluation.
  - Where: this record, `tasks/archive/l4-1f-final/`.
  - Evidence: docs-only commit on `l4-1a-session-ownership` and push to `origin`; no merge to `main`.

## Ownership audit

| Requirement | Evidence from source | Guarding tests |
|---|---|---|
| Workspace owns session and terminal resources independently of presentation | `Workspace` (`src/app/workspace.rs:111`) owns `Sessions`, `monitored`, `Discovery`, `shells`, `missing_shells`, `shared`, `next_shell_id`; no `PaneId`/`TabId`/`SessionViewId` appears in `workspace.rs`. `SessionRecord` owns source, snapshot, projection, reader/playback. | `app::workspace_tests::workspace_owns_terminals_without_window_identities`, `the_record_is_the_only_owner_of_session_resources`, `app::window_state_tests::window_state_owns_presentation_not_session_resources`, `window_state_replacement_leaves_terminals_and_next_shell_ids_in_the_workspace`, `window_state_reset_leaves_a_live_reader_owned_by_the_record` |
| WindowState owns layouts, tabs and inspection state | `WindowState` (`src/app/window.rs:31`) holds `layout`, `tabs`, `next_tab_id`, `zoom`, `views`, `session_focus`, `details`, `answers`, `pending_shells`, window render knobs; no snapshot, reader, playback engine or projection. | `app::window_state_tests::window_state_owns_presentation_not_session_resources`, `window_allocates_unique_monotonic_tab_ids_and_never_reuses_them`, `app::tab_strip_tests::closing_a_session_tab_destroys_its_view_not_its_session` |
| SessionView references its SessionId without duplicating session resources | `SessionView` (`src/session_view.rs:49`) stores `session: SessionId` plus presentation/inspection fields only; no snapshot/projection/reader/playback fields. Rendering/input resolve the record through `view_record`/`ws.get(view.session)`. | `app::session_target_tests::two_views_of_one_session_share_its_authoritative_projection`, `every_session_view_binds_to_a_valid_session`, `app::workspace_tests::every_view_of_the_session_reads_one_projection`, `the_record_is_the_only_owner_of_session_resources` |
| Terminal placement is determined exclusively by explicit tab references | Only `TabKind::Shell(ShellId)` tabs place a process; `shell_placed`/`shell_placed_elsewhere`/`detached_terminals` derive placement from `win.tabs` (`src/app/terminals.rs:22-44, 220-233`). No `PtyTab.owner` or detached collection exists; `pending_shells` is restoration state. | `app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`, `panel_closure_detaches_every_terminal_in_the_panel`, `layout_replacement_detaches_old_processes_and_spawns_fresh_slots`, `explicit_termination_removes_only_the_target_terminal`, `app::shell_identity_tests` (11 tests) |
| Stored inspection targets cannot resolve across unrelated sessions | `DetailTarget` carries `session: SessionId` (`src/app/detail.rs:31`); pins, viewports, saved selections and anchors store `DetailTarget`; resolution starts with `ws.get(target.session)?` and never falls back to `monitored` (`target_event_index`, `resolve_target`, `detail_id`, `prepare_detail`). Missing session stays unavailable. | `app::session_target_tests::matching_activity_ids_in_two_records_never_resolve_across_sessions`, `a_removed_session_id_never_resolves_against_a_newly_allocated_session`, `projection_updates_only_reindex_views_bound_to_the_updated_session`, `detail_follows_the_source_view_and_its_session`, `pins_remain_correct_across_playback_seek_and_restart`, `app::retention_tests::removing_a_session_invalidates_references_without_cross_session_fallback`, `pins_survive_subsequent_registrations` |
| Resource identities remain independent and are never reused | Monotonic allocators: `SessionId` (`workspace.rs:42`, `Sessions::allocate`), `ShellId` (`Workspace::allocate_shell_id`), `TabId` (`WindowState::allocate_tab_id`), `SessionViewId` (`Views::allocate`). `ShellId` insertion debug-asserts non-reuse; removing a terminal does not rewind allocation. | `app::workspace_tests::session_ids_are_monotonic_and_never_reused`, `session_identity_is_independent_of_view_and_shell_identity`, `app::window_state_tests::window_allocates_unique_monotonic_tab_ids_and_never_reuses_them`, `app::tab_strip_tests::closing_a_session_tab_destroys_its_view_not_its_session`, `session_view::tests::allocation_gives_each_view_a_distinct_live_identity` |

## Integrated behavior acceptance matrix

Evidence basis: final `cargo test --all-targets` exit 0 — lib 330 passed / 0 failed / 10 ignored across 340 names; main 4 passed; `duration_terminal` 1 passed. Every test named below is in that run.

| Scenario | Existing tests proving it | Result |
|---|---|---|
| Multiple views of one session maintain independent inspection state | `app::nav_tests::two_session_tabs_in_one_panel_navigate_independently`, `two_session_panels_navigate_selection_scroll_and_follow_independently`, `app::view_tests::two_session_tabs_in_one_pane_keep_their_own_modes`, `app::session_target_tests::two_views_of_one_session_share_its_authoritative_projection`, `app::live_tests::a_playing_recording_reaches_every_view_and_only_following_walls_advance` | Pass. Views share one record/projection; mode, selection, scroll, Follow, pan and brick size stay per view. |
| Closing all Session views does not stop monitoring | `app::session_target_tests::closing_every_session_view_leaves_the_session_monitored`, `app::workspace_tests::closing_every_view_keeps_a_live_session_monitored`, `app::tab_strip_tests::closing_a_session_tab_destroys_its_view_not_its_session` | Pass. Views drop; record, reader and 50 ms wakeup remain. |
| Sequential recordings retain independently accessible history | `app::retention_tests::sequential_recordings_remain_independently_inspectable`, `disconnected_sessions_retain_snapshots_and_projections_across_registration`, `app::workspace_tests::registering_a_second_recording_retains_the_first_session`, `the_installed_live_snapshot_survives_reader_teardown` | Pass. Distinct `SessionId`s, distinct snapshots/projections retained; each view resolves its own. |
| Starting a new session does not disturb existing historical views or pins | `app::retention_tests::new_registration_does_not_rebind_existing_real_session_views`, `pins_survive_subsequent_registrations`, `app::managed::tests::a_second_registration_keeps_existing_real_session_views_and_positions` | Pass. Real-session views keep bindings and inspection positions; only placeholder views auto-bind; pins stay qualified to retained session. |
| Selecting a historical session does not interrupt live monitoring | `app::retention_tests::selecting_historical_sessions_does_not_stop_live_monitoring`, `app::retention_tests::binding_one_view_resets_only_that_view` | Pass. Monitored pointer stays on live session; reader keeps advancing while view inspects history; binding resets only that view. |
| Terminal detachment and reattachment preserve processes and output | `app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`, `app::managed::tests::monitoring_continues_while_detached_and_after_reattachment`, `app::detached_tests::exited_output_is_retained_until_dismissed_and_reported_in_status_and_quit` | Pass with real PTYs. Same process/output survives; monitoring keeps same live binding across detach/attach. |
| Panel closure and layout replacement preserve displaced terminals | `app::detached_tests::panel_closure_detaches_every_terminal_in_the_panel`, `layout_replacement_detaches_old_processes_and_spawns_fresh_slots`, `invalid_layouts_leave_attached_and_detached_resources_unchanged`, `app::layout_tests::built_in_layout_replacement_releases_pane_shells_and_keeps_shared_shells`, `saved_layout_replacement_releases_shells_even_when_it_reuses_pane_ids` | Pass. Removed placements leave running resources detached in workspace; invalid layouts change nothing. |
| Explicit terminal termination preserves session history | `app::managed::tests::sequential_and_disconnected` (after `terminate_terminal(id)`: `current_session_id` unchanged, `snapshot().is_some()` with "recorded history is preserved"), `app::detached_tests::explicit_termination_removes_only_the_target_terminal` | Pass. Process and placements drop; session record/snapshot survive; other terminals unaffected. |
| Session removal safely invalidates references | `app::retention_tests::removing_a_session_invalidates_references_without_cross_session_fallback`, `removing_a_live_session_record_keeps_its_terminal`, `session_picker_lists_identity_harness_status_and_binds_and_removes`, `app::session_target_tests::a_removed_session_id_never_resolves_against_a_newly_allocated_session` | Pass. View/pin stay unresolved, unavailable state rendered; terminal untouched. |
| Existing playback, input routing and layout persistence remain functional | `app::playback_tests` (full module, incl. `seek_and_play_render_the_same_wall_colors_boundaries_and_references`, `restart_completion_and_replacement_have_distinct_reset_rules`), `app::nav_tests::wheel_dispatch_at_every_split_cell`, `wheel_ignores_chrome_and_never_retargets_keyboard`, `text_selection_stays_in_its_pane_in_both_split_directions`, `pty::input` (2), `app::layout_tests` (layout/preset persistence), `app::persist_tests` (`panel_tabs_survive_a_relaunch`, `layout_preferences_restore_splits_focus_and_panel_tabs`, legacy layouts), `tests/duration_terminal.rs` | Pass. Existing playback transport, seeking, input byte routing and layout round-trips all green. |
| Single-reader operation remains enforced | `app::retention_tests::duplicate_registration_does_not_create_duplicate_readers_or_records`, `at_most_one_live_reader_exists_and_busy_registration_is_refused`, `app::managed::tests::competing_panes` | Pass. Canonical duplicate returns `Duplicate`; different path while reader active returns `Busy`; at most one reader; single-winner discovery preserved. |

No coverage gaps found, so no new tests were added.

## Final verification

Starting revision `bd5a5efdc115dfdf5df4edd12b4c27c8a75d94e2`; logging in `tasks/archive/l4-1f-final/`.

- `cargo test --all-targets` → exit 0 (`test.log`): lib 340 tests, **330 passed / 0 failed / 10 ignored**; `bench` 0; `main` 4 passed; `inspect` 0; `tests/duration_terminal.rs` 1 passed.
  - First full run failed two `app::detached_tests` tests at `wait_quiet` ("the shell never settled", empty screens): `process_and_output_survive_detachment_and_reattachment_recovers_the_terminal` and `tab_menu_mouse_paths_attach_and_dismiss_detached_terminals`; both passed in isolated reruns (`intermediate/targeted-rerun-{1,2}.log`). That first run's log was overwritten by the final run and its panic text survives only as prose in this record; `intermediate/targeted-rerun.log` is a cargo usage error, not a rerun. The valid reruns are `targeted-rerun-{1,2,3}.log`.
  - Second full run failed `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` ("terminal never printed AFTER_A"; child at `$ sleep 30`, identical to the recorded L4.0e observation) — `intermediate/test-rerun-1.log`; isolated rerun passed (`intermediate/targeted-rerun-3.log`). Third full run green (`test.log`). The `wait_quiet` failure is the known PTY settle-flake pattern first observed in the new L4.1d.2 tests during L4.1e, not a pre-L4.1 flake (those tests did not exist); the baseline evidence is the identical settle-failure mechanism and panic in `shell_identity_tests`. The second failure is the recorded pre-existing L4.0e flake. Neither is an ownership regression.
  - Evidence limitations: the gate logs record `Finished ...` lines, not command exit codes, so exit-0 rests on this record's word; all gate evidence is Windows-only (sizes are `gevh.exe` figures).
- `cargo clippy --all-targets -- -D warnings` → exit 0 (`clippy.log`).
- `cargo fmt -- --check` → exit 0, empty diff (`fmt.log`).
- `cargo build --release` → exit 0 (`build.log`).
- Benchmark dumps: all eight `bench --dump` configurations (`defaults`, `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`) match `tasks/archive/l4-1a-baseline/dump-baseline.sha256` byte for byte; hashes in `dump-final.sha256`. No intentional rendering changes (source unchanged).
- Test inventory: lib 340 names identical to `tasks/archive/l4-1e-final/test-inventory.txt` (0 added, 0 removed); all-target list 345 names (`test-inventory-all.txt`: lib 340 + main 4 + duration_terminal 1; bench/inspect 0). No test inventory change.
- Binary sizes (`sizes.txt`): `gevh.exe` 2,745,344; `bench.exe` 1,664,000; `inspect.exe` 510,976 — unchanged from L4.1e final (no source change).

### Opt-in (`#[ignore]`) tests — verdict

Ten ignored tests, unchanged since the L4.0e review; none were run in this acceptance (prerequisites not set up; unrelated to L4.1 acceptance gate):

| Test | Prerequisite | Verdict |
|---|---|---|
| `app::managed::tests::terminal_input_bytes` | Python 3 on PATH, VT-capable native PTY | Not run here |
| `app::managed::tests::discovery_cost` | release timing run | Not run here |
| `app::managed::tests::installed_gev`, `installed_gev_ordinary` | installed `gev` with environment-enabled editor registration | Not run here (same reason as L4.0e) |
| `app::playback_tests::private_reference_walls_and_live_detail`, `measure_seek_latency` | `GEVH_REFERENCE` → private rollout | Not run here |
| `execution::tests::tool_interval_reference_coverage` | `GEVH_REFERENCE` → private rollout | Not run here |
| `session::live::tests::idle_probe` | manual idle resource measurement | Not run here |
| `session::playback::tests::private_reference` | `GEVH_REFERENCE` → private rollout | Not run here |
| `session::semantic::response::tests::private_reference_response_intervals` | `GEVH_REFERENCE` → private rollout | Not run here |

## Outstanding defects and limitations

- **Known PTY launch/settle flakiness (unresolved maintenance; cross-platform PTY reliability deferred to a separate maintenance task).** Observed under full-suite load in two of three gate runs: `detached_tests::wait_quiet` (new L4.1d.2 tests; the settle-failure pattern is pre-existing and reproduced at baseline in `shell_identity_tests`) and `shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` (pre-existing, recorded at L4.0e). Both pass in isolation; launch-directory collision tracked in `tasks/fix-pty-launch-collision-1215-0018.md`, not investigated here.
- **Ten opt-in tests unrun** (table above); no prerequisite added for this acceptance.
- **No interactive/visual run by the agent.** Acceptance evidence is headless rendering, real key/mouse dispatch through `App`, and real child processes; the checklist below covers pointer/glyph feel.
- **By design in L4.1 (L4.2 prerequisites):** single live reader, single monitored pointer, single-winner discovery policy, single window. Removing a record is the only way to stop its reader; no background session server or automatic eviction.
- **Known pre-existing UI limitation:** `App::answer_event`/`answer_session` use the default Session view (demo-only Answer tab has no Session view of its own); `App` retains current-session accessors for workspace policy as documented in `docs/SESSION-IMPORT.md`.

## L4.2 prerequisites (boundaries to change, not changed here)

1. **Registration policy / single-reader guard** (`src/app/workspace.rs:248-278`, `308-314`): `Workspace::register_live` returns `Busy` when `live_reader_count() > 0` and debug-asserts `<= 1`. Lift into an explicit capacity/policy decision; keep canonical-path duplicate dedupe first (already per path in `Sessions::by_recording`). `App::register` (`src/app/managed.rs:98-108`) currently discards `Busy`/`Duplicate` silently — define refusal/queue/registration outcome handling.
2. **Discovery gating** (`src/app/workspace.rs:76-80, 231, 239, 299-301, 358-372, 410-415, 429-435`; `src/app/discovery.rs:40-83`; `src/app/terminals.rs:322`; `src/app/managed.rs:72-96`):
   - `Discovery.enabled` is one workspace-wide bool set by installing/removing the monitored source and read by `spawn_shell` to choose private discovery roots. Replace with per-root/per-session gating so concurrent launches can coexist.
   - `discovery_scan_due` and `scan_discovery` restrict candidates to `monitored_live_waiting_shell() -> Option<ShellId>`; `discovery::scan` takes `waiting: Option<ShellId>` and returns scalar `waiting_exited`; `discovery::policy` encodes single-winner/ambiguity-skip (`Selection::{None, Register(ShellId, PathBuf), Error(String)}`). L4.2 needs a set/list of waiting roots, per-shell candidate association, and a register-all/per-root policy (including per-root errors instead of folding into `monitored_mut().live_mut().status` or the single `Discovery.error`).
3. **Reader polling and wakeups** (`src/app/workspace.rs:377-408`; `src/app/managed.rs:110-134`; `src/app.rs:1349-1356, 1387-1391`):
   - `Workspace::poll_live_readers` already iterates every record with a reader and `App::poll_managed` already loops `polls` calling `sync_session(session)` per record.
   - But `App::poll_managed` only reaches that loop when the *monitored* record has `live().reader.is_some()`; otherwise it only runs `scan()` (and gates scanning on monitored snapshot/playback being free). L4.2 must poll all live readers unconditionally and decouple discovery from monitored snapshots.
   - `App::next_wakeup` checks only the monitored record's `live()` reader for the 50 ms wakeup; it must consider any live reader in the workspace.
4. **Session lifecycle isolation** (`src/app/workspace.rs:111-130, 218-241, 262-264, 283-304, 330-356`; `src/app/managed.rs:22-38, 51-56`; `src/app/tabs.rs:219, 321, 351, 357`; `src/app/persist.rs:391`; `src/app/playback.rs:39, 70, 151`; `src/app.rs:709-830` demo/restart/playback accessors):
   - Single `Workspace.monitored` pointer is set by every `install`/`register_live`; `current()/current_mut()/current_id()/monitored_mut()` drive snapshot/projection access, demo, playback transport, restart, new-tab allocation, restore binding, and managed discovery error routing. Define multi-live monitoring semantics (which sessions are monitored, which drives demo/playback/new-tab/restore) and stop assuming one pointer.
   - `insert_session` retires every demo/waiting placeholder and `App::adopt_placeholders` auto-binds all views/pins qualified to retired placeholders. With concurrent launches, retire/bind only the placeholder owned by the registering launch/shell (per-shell waiting association), not all waiting placeholders.
   - `App::attach_gev` overwrites the current record's source with `LiveBinding::waiting(shell, "gev")`; `launch_gev` refuses while the current record is live/playing. Each managed launch needs its own waiting record/shell association rather than clobbering the monitored record; `register_live`'s `binding.adopt_start(previous)` must match the waiting binding by shell, not only the monitored record.
   - `remove_session` picks latest remaining record or creates a fresh demo placeholder and recomputes `discovery.enabled`; define removal policy when multiple sessions are live/monitored.
   - Playback remains single-transport over `current_id()`; per-session playback can be deferred, but transport/restore/new-tab target selection must not silently follow whichever session registered last.

No ownership refactor is needed: records, views, tabs, shells and stored targets are already session/id-qualified and workspace/window separated.

## Physical verification checklist

Build: `cargo build --release`; run `target\release\gevh.exe` or `target\release\gevh.exe --session codex tests\fixtures\codex.jsonl`.

1. Split a pane (Alt+L); open two Session tabs (Ctrl+T). Give each a different mode, selection and scroll; switch tabs and resize/zoom — each keeps its own mode, selection, scroll and brick size.
2. Open a recording (`--session codex ...` or managed launch). Close every Session tab (Alt+W). Append to the recording or let the managed shell write; confirm monitoring/status still advances. Reopen a Session tab: it binds the still-retained session.
3. Register/finish one recording, then start a second. In the tab menu press `s Sessions (N)`: both sessions are listed with harness/status and `monitored` on the live one. Bind a view to the first (historical) session; append to the live recording (or use picker on another Session tab) — the historical view stays put while live status/reader advances.
4. Pin a Detail item in the historical session, then start/register another recording. The pin still shows the original session's item; selecting the other row in `s Sessions` rebinds only the clicked Session tab and resets its inspection position while keeping mode/brick size.
5. Open a shell pane, print a marker, detach the terminal (`d` in the tab menu), print more, reattach via `t` detached row (`#id title · running`). Same process and output survive. Close a pane holding a terminal or apply another layout preset: the terminal appears under Detached (`t`) instead of dying. Terminate one detached terminal (`x`); no other terminal/session history is lost.
6. Remove a retained session in the picker (`x`/Delete or row `×`). Its bound Session view and any pinned Detail show the unavailable state rather than another session's content; its associated terminal remains open. While a reader is active, trying to register a different recording path is refused (no second reader/record); registering the same path through another spelling creates no duplicate.

## Original prompt (verbatim)

# L4.1f — Integrated Acceptance

Continue from the completed L4.1e and documentation cleanup revision on `l4-1a-session-ownership`.

Record the exact starting revision.

## Objective

Verify the complete L4.1 implementation as one coherent architecture before enabling concurrent session monitoring.

## 1. Ownership audit

Verify that:

- Workspace owns session and terminal resources independently of presentation.
- WindowState owns layouts, tabs and inspection state.
- SessionView references its SessionId without duplicating session resources.
- Terminal placement is determined exclusively by explicit tab references.
- Stored inspection targets cannot resolve across unrelated sessions.
- Resource identities remain independent and are never accidentally reused.

## 2. Integrated behavior

Verify the combined implementation against these scenarios:

- Multiple views of one session maintain independent inspection state.
- Closing all Session views does not stop monitoring.
- Sequential recordings retain independently accessible history.
- Starting a new session does not disturb existing historical views or pins.
- Selecting a historical session does not interrupt live monitoring.
- Terminal detachment and reattachment preserve processes and output.
- Panel closure and layout replacement preserve displaced terminals.
- Explicit terminal termination preserves session history.
- Session removal safely invalidates references.
- Existing playback, input routing and layout persistence remain functional.
- Single-reader operation remains enforced.

Map each scenario to existing tests. Add targeted coverage only where a meaningful gap exists.

## 3. Final verification

Run one integrated verification gate:

- cargo test --all-targets
- cargo clippy --all-targets -- -D warnings
- cargo fmt -- --check
- cargo build --release
- Eight established benchmark dump comparisons against the pre-L4.1 baseline

Account for intentional behavior changes, test inventory differences and binary size changes.

Do not repeat full suites unnecessarily or investigate unrelated maintenance issues.

## 4. L4.2 readiness

Identify every remaining restriction enforcing single-session monitoring.

Document the exact boundaries L4.2 needs to change, including discovery gating, registration policy, reader polling and session lifecycle isolation.

Do not implement those changes.

## 5. Delivery

Produce a concise integrated acceptance record containing:

- Acceptance matrix and supporting evidence.
- Outstanding defects or limitations.
- Physical verification checklist.
- L4.2 prerequisites.

Respect the new documentation responsibility rules. Do not expand MAP.md with implementation details, test counts or verification history.

Commit and push.

Stop at awaiting independent evaluation. Do not merge into main or begin L4.2.
