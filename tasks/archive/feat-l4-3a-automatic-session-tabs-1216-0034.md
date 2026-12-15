# L4.3a — Automatic Session Tabs

- Agent: Coder S
- Started: 2026-12-16T00:33:54+08:00
- Completed: 2026-12-16T00:53:44+08:00

## Follow-up: Automatic Session Tab Lifecycle

- Agent: Coder S
- Follow-up started: 2026-12-16T01:18:24+08:00
- Follow-up completed: 2026-12-16T01:35:31+08:00

### Follow-up report

- Outcome: done — implemented, verified locally, committed and pushed to `origin/l4-2a-concurrent-monitoring`; awaiting evaluation.
- What changed: automatic Session tabs (created by registration, default pane strips, and the restored default slot-0 Session tab) now close when their session reaches a confirmed terminal lifecycle state (`Ended` or `Disconnected`), including the initial demo view adopted by the first discovered session. Manually created or deliberately rebound Session views stay open; removal of an active automatic tab uses the existing tab fallback and never moves focus. Provenance is window-local on `SessionView::automatic` (not `SessionRecord`, not persisted). Completed records, snapshots, metadata, Detail pins and picker inspection remain; SessionIds remain monotonic; incomplete ingestion and inactivity never close a tab.
- How: `src/session_view.rs` adds `SessionView.automatic`; `src/app/tabs.rs` adds `allocate_session_view_with`, `prune_terminal_automatic_tabs`, `automatic_terminal_view`, `remove_automatic_session_tab` and marks automatic creation/default strips; `src/app/managed.rs` runs pruning after live polling and discovery scan; `src/app/sessions.rs` marks deliberate rebinds manual; `src/app/persist.rs` marks the restored slot-0 `Wall` view automatic (extra `session-n` views stay manual). New `src/app/automatic_tab_lifecycle_tests.rs` (6 tests) plus `ordinary_editor_exit_ends_following_while_shell_remains_running` in `src/app/automatic_tabs_tests.rs`; updated obsolete old-policy expectations in `automatic_tabs_tests.rs`, `managed.rs`, `retention_tests.rs`. Docs updated in `README.md`, `docs/SESSION-IMPORT.md` and `MAP.md`.
- Left over: physical acceptance was not performed by the agent; updated six-step checklist is in `docs/SESSION-IMPORT.md#physical-acceptance-for-automatic-session-tabs`. The 11 existing ignored tests were not changed and were not run. Pre-fix reproduction confirmed ordinary editor exit (`session_end` while the parent shell remains running) already transitions `Following` → `Ended` with the reader released and the shell still alive; no production ingestion change was needed. Automatic tabs that are the only displayed tab in a pane keep the existing close fallback rule (refuse to close the last tab). Extra `session-n` views restored from persisted layout are treated as manual because provenance is window-local and not persisted.
- Binary size: `bench.exe` 1,680,384 → 1,680,896 (+512); `gevh.exe` 2,815,488 → 2,820,608 (+5,120); `inspect.exe` 503,808 → 503,808 (0). Baseline `tasks/archive/l4-3a-final/sizes.txt`, measured with `cargo build --release` on Windows.

### Follow-up requirements

- [x] Reproduce and verify whether exiting an ordinary gev editor transitions its registered session out of `following` while the parent shell remains running.
  - Where: `src/app/automatic_tabs_tests.rs` `ordinary_editor_exit_ends_following_while_shell_remains_running`; existing `LiveBinding::poll` checks `gev::ended`.
  - Evidence: the test was run before any production change and passed (`1 passed`): after appending `session_end` while the shell is alive, state moved `Following` → `Ended`, reader `None`, shell not exited.
- [x] Automatically managed Session tabs disappear when their session reaches a confirmed terminal lifecycle state (`Ended` or `Disconnected`).
  - Where: `src/app/tabs.rs` `prune_terminal_automatic_tabs`, `automatic_terminal_view`, `remove_automatic_session_tab`; `src/app/managed.rs` `poll_managed` after polling and scan.
  - Evidence: `automatic_tab_lifecycle_tests::automatic_tabs_close_in_every_pane_without_focus_steal`, `disconnected_automatic_tab_closes_and_record_is_retained`, `automatic_tabs_tests::completed_session_closes_its_automatic_tab_and_removal_leaves_manual_views_unresolved`; targeted `cargo test --lib automatic_tab` 18 passed.
- [x] The initial demo view adopted by the first discovered session follows the same automatic lifecycle policy.
  - Where: `src/app/tabs.rs` `add_default_strip` and `persist.rs` restored `Wall` allocate with `automatic = true`; adoption preserves provenance.
  - Evidence: `initial_demo_view_adopted_by_first_session_follows_automatic_lifecycle` (fresh and restored layout flows) passes.
- [x] Manually created or deliberately rebound Session views remain available after session completion.
  - Where: `add_session_tab`/`open_tab_for_kind`/picker allocation default manual; `src/app/sessions.rs` `bind_session_view` sets `automatic = false` on rebind.
  - Evidence: `manual_and_rebound_views_survive_session_completion`, `completed_history_picker_pin_and_session_ids_survive`.
- [x] Do not remove tabs for temporary ingestion failures or inactivity.
  - Where: `automatic_terminal_view` matches only `Ended | Disconnected`; reader pending/incomplete input stays `Following`.
  - Evidence: `inactivity_and_partial_ingestion_do_not_close_the_automatic_tab`.
- [x] Preserve completed records, snapshots, metadata and historical inspection through the session picker.
  - Where: workspace registry untouched; picker creates a manual view bound to the retained record.
  - Evidence: `completed_history_picker_pin_and_session_ids_survive` asserts `ended` status, snapshot identity/turns, projection length, picker binding and slot count.
- [x] Preserve existing Detail pins while their underlying session records remain available.
  - Where: removing a Session tab drops only that tab's view/state; Detail state stays keyed by its own tab.
  - Evidence: `completed_history_picker_pin_and_session_ids_survive` asserts the pin survives auto-tab removal and `detail_id(pane)` still resolves.
- [x] Never reuse SessionIds.
  - Where: `Workspace` monotonic allocator unchanged.
  - Evidence: `completed_history_picker_pin_and_session_ids_survive` asserts the next registration id is numerically greater after explicit removal.
- [x] Do not interrupt other monitored sessions or steal focus.
  - Where: pruning touches only Session tabs/views; no `set_focus`; other readers keep polling.
  - Evidence: `automatic_tabs_close_in_every_pane_without_focus_steal`, `manual_and_rebound_views_survive_session_completion` assert focus, active kinds, and continued reader/snapshot updates.
- [x] Removing an active automatic tab uses the existing tab fallback behavior.
  - Where: `remove_automatic_session_tab` mirrors `close_focused_tab` (`open_tabs` first other kind → `set_kind_in`) before removal.
  - Evidence: `automatic_tabs_close_in_every_pane_without_focus_steal` asserts active pane falls back to `Detail` while other panes keep active tabs.
- [x] Preserve creating additional manual views of any retained session.
  - Where: manual allocation paths unchanged; `add_session_tab` / picker / `bind_session_view`.
  - Evidence: `manual_and_rebound_views_survive_session_completion`, `completed_history_picker_pin_and_session_ids_survive`.
- [x] Keep automatic/manual provenance in window-local presentation state, not `SessionRecord`.
  - Where: `SessionView.automatic` in `src/session_view.rs` (window `Views` registry), not persisted; `SessionRecord` unchanged.
  - Evidence: compiled/checked; `automatic_tabs_persist_as_existing_slots_without_runtime_session_ids` still passes, plus lifecycle tests assert provenance survives adoption/rebind.
- [x] Focused regression tests: ordinary editor exit, automatic tab removal, historical retention, manual view preservation, concurrent session isolation.
  - Where: `src/app/automatic_tab_lifecycle_tests.rs` (6 tests) and `src/app/automatic_tabs_tests.rs` (12 tests including ordinary exit and updated completion test); updated obsolete expectations in `managed.rs` and `retention_tests.rs` to use manual views for retained-history inspection after automatic tabs close.
  - Evidence: targeted `cargo test --lib automatic_tab` 18 passed; full `cargo test --all-targets` exit 0 (lib 370 passed / 0 failed / 11 ignored, main 4, duration_terminal 1).
- [x] Run targeted verification; update docs/MAP as needed; commit and push according to AGENTS.md.
  - Where: `tasks/archive/l4-3a-followup-final/` (`fmt.log`, `clippy.log`, `test.log`, `build.log`, `test-inventory.txt`, `sizes.txt`, `dump-final.sha256`, dump files); `README.md`, `docs/SESSION-IMPORT.md`, `MAP.md`.
  - Evidence: fmt/clippy/test/release build exits 0; all eight bench dump hashes identical to `tasks/archive/l4-3a-final/`; feature commit `41cef5f020a935a1d1ae37633a63181be4a44b01` ("fix: close automatic session tabs on terminal lifecycle") pushed to `origin/l4-2a-concurrent-monitoring` (`94107ca..41cef5f`); `git ls-remote origin refs/heads/l4-2a-concurrent-monitoring` confirmed `41cef5f020a935a1d1ae37633a63181be4a44b01`; stop at awaiting evaluation.

## Follow-up 2: Active Sessions and Historical Inspection

- Agent: Coder S
- Follow-up 2 started: 2026-12-16T01:57:46+08:00
- Follow-up 2 completed: 2026-12-16T02:22:46+08:00

### Follow-up 2 report

- Outcome: done — implemented, verified locally, committed and pushed to `origin/l4-2a-concurrent-monitoring`; awaiting evaluation.
- What changed: the existing tab menu now separates active live sessions (`s Sessions (N)`, waiting/following/draining only) from retained inactive sessions (`h History (N)`, completed, disconnected and imported/recorded records; the synthetic demo placeholder is in neither list). Both menus bind on Enter and remove on `x`. When the final automatic Session tab has no fallback tab, it stays as an empty Session presentation (`SessionView.session = None`) showing "No active sessions" with no stale record or synthetic `SessionRecord`; the next discovered live session adopts automatic empty views before creating any new tab. Manual or deliberately rebound historical views, retained records, Detail pins and monotonic SessionIds remain untouched.
- How: `src/session_view.rs` makes the view binding `Option<SessionId>`; `src/app/workspace.rs` adds `is_active_session`, `is_history_session`, `active_session_entries`, `history_session_entries`; `src/app/sessions.rs` opens active/history menus and resolves indices per list; `src/ui.rs` adds the `h History (N)` row, dynamic submenu title/data, empty presentation message and empty-header suppression; `src/app/tabs.rs` clears the final automatic view binding instead of keeping a stale one; `src/app/managed.rs` adopts automatic empty views on registration; `src/app.rs`/`detail.rs`/`panes.rs`/`playback.rs` handle optional bindings and nullable Detail/Answer sources; `src/app/input_key.rs`/`input_mouse.rs` route `s`/`h` and mouse rows. New `src/app/session_history_tests.rs` (3 focused tests); updated existing tests for optional bindings and the active/history picker split (`retention_tests.rs`, `automatic_tabs_tests.rs`, `automatic_tab_lifecycle_tests.rs`, `lifecycle_tests.rs`, `monitoring_tests.rs`, `session_target_tests.rs`, `managed.rs`, `session_view.rs`). Docs updated in `README.md` and `docs/SESSION-IMPORT.md`; `MAP.md` was restored to its concise maintainer baseline and `AGENTS.md` updated to make `MAP.md` maintainer-controlled.
- Left over: physical acceptance was not performed by the agent; updated seven-step checklist is in `docs/SESSION-IMPORT.md#physical-acceptance-for-automatic-session-tabs`. The 11 existing ignored tests were not changed and were not run. The empty presentation is window-local and is not persisted as an empty state (layout persistence keeps the existing `session`/`session-n` vocabulary and binds restored views to the default session as before). The demo placeholder is listed in neither picker list. One intermediate full-suite run hit the existing timing-sensitive `shell_identity_tests` test and another hit the existing `launch_root` same-timestamp temp-dir collision; targeted reruns and the final full gate passed. `MAP.md` remains concise and maintainer-controlled; a proposed correction for the maintainer: the line "`SessionView` binds one `SessionId` and lives in `WindowState`" can mention that a view may instead hold the empty Session presentation (`None`) when the final automatic tab has no fallback.
- Binary size: `bench.exe` 1,680,896 → 1,684,480 (+3,584); `gevh.exe` 2,820,608 → 2,823,680 (+3,072); `inspect.exe` 503,808 → 503,808 (0). Baseline `tasks/archive/l4-3a-followup-final/sizes.txt`, measured with `cargo build --release` on Windows.

### Follow-up 2 requirements

- [x] Separate active sessions from retained historical sessions in the existing tab menu.
  - Where: `src/ui.rs` tab menu rows and session submenu; `src/app/input_key.rs` `s`/`h`; `src/app/input_mouse.rs` mouse rows.
  - Evidence: `session_history_tests::active_and_history_lists_separate_sessions_and_imported_recordings` renders both rows and the two menus.
- [x] `s Sessions (N)` lists and counts active sessions only.
  - Where: `SessionRecord::is_active_session` (Waiting/Following/Draining), `Workspace::active_session_entries`, `App::active_session_entries`.
  - Evidence: test asserts count (3), active-only rows, no ended/imported entries in the Sessions menu.
- [x] `h History (N)` lists retained inactive sessions, including completed, disconnected and imported recordings.
  - Where: `SessionRecord::is_history_session`, `Workspace::history_session_entries`, `App::history_session_entries`.
  - Evidence: test asserts count (4), menu lists ended/disconnected/static/recorded entries and excludes active ones; `retention_tests::session_picker_lists_identity_harness_status_and_binds_and_removes` updated and passes.
- [x] Preserve historical inspection, explicit removal and manual view binding.
  - Where: `App::choose_session` per-list index; `bind_session_view` manual rebind; `remove_session_record` unchanged; History menu `x`.
  - Evidence: `manual_historical_inspection_survives_empty_presentation_and_new_sessions`, updated retention picker test, full suite.
- [x] When the final automatic Session tab cannot close because no fallback exists, replace its binding with an empty Session presentation.
  - Where: `src/app/tabs.rs` `remove_automatic_session_tab`/`clear_session_view_binding`; `src/session_view.rs` optional session binding.
  - Evidence: `final_automatic_tab_becomes_empty_and_next_discovered_session_adopts_it` asserts tab stays, `session` is `None`, automatic provenance stays.
- [x] Display "No active sessions" in that empty presentation rather than stale history or synthetic demo data.
  - Where: `src/ui.rs` `draw_wall_area` distinguishes `None` from removed-session `Some` ("Session unavailable"); header controls hidden for empty view.
  - Evidence: same test asserts rendered "No active sessions", no "Session unavailable", no old session label.
- [x] Allow the next discovered live session to adopt the empty presentation without creating a redundant tab.
  - Where: `App::adopt_empty_session_views` called from `App::register` before `ensure_session_tab_for`.
  - Evidence: same test registers the next live recording through discovery under a real shell root and asserts one tab, same `TabId`/view now bound to the second session, no focus change, active/history counts updated.
- [x] Preserve manually created or deliberately rebound historical views.
  - Where: `bind_session_view` sets `automatic = false`; pruning only touches automatic views; empty adoption only automatic empty views.
  - Evidence: `manual_historical_inspection_survives_empty_presentation_and_new_sessions` asserts manual historical view and its mode/size/scroll survive a new session and explicit removal.
- [x] Preserve session records, Detail pins and monotonic SessionIds.
  - Where: workspace registry, Detail/Answer state handling and allocator unchanged; nullable bindings don't remove records.
  - Evidence: `session_history_tests` and existing lifecycle/retention suites pass (records, pins, ids); full `cargo test --all-targets` exit 0.
- [x] Do not create synthetic SessionRecords solely to represent an empty presentation.
  - Where: empty presentation is `SessionView.session = None`; no workspace insertion.
  - Evidence: test asserts `session_count()` stays 1 (no extra record) while empty presentation is shown.
- [x] Focused regressions for active/history counts, final automatic tab cleanup, empty-view adoption and manual historical inspection.
  - Where: `src/app/session_history_tests.rs` (3 tests) plus updated existing tests; `src/app.rs` module registration.
  - Evidence: targeted `cargo test --lib session_history_tests` 3 passed; full `cargo test --all-targets` exit 0 (lib 373 passed / 0 failed / 11 ignored, main 4, duration_terminal 1).
- [x] Preserve concurrent monitoring and existing layout compatibility.
  - Where: no changes to polling/reader ownership or `layout.conf` vocabulary; restored default views keep automatic provenance.
  - Evidence: full suite passes; all eight bench dumps identical to `tasks/archive/l4-3a-followup-final/`; persistence test passes.
- [x] Run targeted verification, commit and push according to AGENTS.md.
  - Where: `tasks/archive/l4-3a-history-final/` (`fmt.log`, `clippy.log`, `test.log`, `build.log`, `test-inventory.txt`, `sizes.txt`, `dump-final.sha256`, dump files); `README.md`, `docs/SESSION-IMPORT.md`, `AGENTS.md`.
  - Evidence: fmt/clippy/test/release build exits 0; final full gate lib 373 passed / 0 failed / 11 ignored, main 4, duration_terminal 1; all eight dump hashes identical to follow-up 1 baseline; feature commit `917b1ab` (`docs` correction `a52f764`); `git push origin l4-2a-concurrent-monitoring` updated `7bf5765..917b1ab`; `git ls-remote` confirmed `917b1ab` on the remote branch.

## Report

- Outcome: done — implemented, verified locally, committed and pushed to `origin/l4-2a-concurrent-monitoring`; awaiting evaluation.
- What changed: successful live session registration now ensures one Session tab for the new session. Existing demo/waiting placeholder views (including a waiting launch's preserved identity) are reused; otherwise one Session tab is appended to the focused Session-containing pane, else the last-interacted valid Session pane, else an existing Session-containing pane, else the focused pane. The automatic tab never steals focus or changes an active tab, and duplicate registration, polling, rendering and continued ingestion never add or recreate it; closing it removes only its view while monitoring continues. Session tabs now display a compact label derived from `SessionRecord::harness()` (first five characters) and the workspace `SessionId`, e.g. `gev1`, `gev2`, `codex3`, `claud4`; every view of one session shows the same label, and layout persistence still stores only `session`/`session-n` slots, never runtime session ids.
- How: `src/app/workspace.rs` `SessionRecord::tab_label`; `src/app/tabs.rs` `ensure_session_tab_for`, open-view reuse check, pane preference and slot allocation; `src/app/managed.rs` registration hook; `src/ui.rs` dynamic Session tab labels with width-aware collapse and active-extra overflow based on actual label widths; new `src/app/automatic_tabs_tests.rs` (11 regression tests). Updated two obsolete expectations in `src/app/monitoring_tests.rs` and `src/app/retention_tests.rs`: they previously found the manual second view by excluding the first view id, which now returns the automatic registration tab, so they assert the automatic tab for the second session and identify the manual view as the newly allocated one (same coverage, new owner). Docs updated in `README.md`, `docs/SESSION-IMPORT.md` and `MAP.md`.
- Left over: physical acceptance was not performed by the agent; six-step checklist is in `docs/SESSION-IMPORT.md#physical-acceptance-for-automatic-session-tabs`. The 11 existing ignored tests were not changed and were not run. Label prefix rule is the first five characters of the existing harness name (`claude` → `claud`); a removed session's unresolved tab renders `?<SessionId>` because no harness record remains. Bench dump text intentionally changes on the Session tab label (`Session` → `demo0`); diffs against `tasks/archive/l4-2b-final/` show only tab-label/width changes, and new hashes are recorded in `tasks/archive/l4-3a-final/dump-final.sha256`.
- Binary size: `bench.exe` 1,679,872 → 1,680,384 (+512); `gevh.exe` 2,806,784 → 2,815,488 (+8,704); `inspect.exe` 502,784 → 503,808 (+1,024). Measured with `cargo build --release` on Windows; baseline `tasks/archive/l4-2b-final/sizes.txt`.

## Requirements

- [x] Automatically create one Session tab for each newly registered live session, triggered only through successful registration.
  - Where: `src/app/managed.rs` (`App::register` Registered branch), `src/app/tabs.rs` (`ensure_session_tab_for`).
  - Evidence: `cargo test --lib app::automatic_tabs_tests` 11 passed; `first_registration_adopts_demo_view_without_adding_a_tab`, `closed_automatic_tab_is_not_recreated_by_updates_or_duplicate_registration`.
- [x] Reuse an existing demo or waiting-session view that already represents the session; otherwise create one Session tab explicitly bound to the new `SessionId`.
  - Where: `src/app/tabs.rs` (`session_has_open_view`), called after `adopt_placeholders` and `sync_session` in `App::register`.
  - Evidence: `first_registration_adopts_demo_view_without_adding_a_tab`, `waiting_session_registration_adds_no_duplicate_tab`.
- [x] Pane preference: focused Session pane, then last-interacted valid Session pane, then any Session-containing pane; if none exists, append to the focused pane without replacing its active tab. No copies in every pane.
  - Where: `src/app/tabs.rs` (`automatic_tab_pane`, `pane_has_session_tab`), slot = 0 when the pane has no Session tab else max slot + 1.
  - Evidence: `registration_does_not_steal_focus_or_change_active_tabs`, `automatic_tab_prefers_session_panes_and_falls_back_to_the_focused_pane`, `concurrent_registrations_create_distinct_tabs_without_copies_in_other_panes`.
- [x] Do not steal keyboard focus or change an existing active tab.
  - Where: `src/app/tabs.rs` never calls `set_focus`/`activate_tab`; `insert_tab_canonical` only activates an empty strip.
  - Evidence: `registration_does_not_steal_focus_or_change_active_tabs` asserts focus, `session_focus` and active tab kind/id per pane unchanged.
- [x] Waiting session registering under the same identity receives no duplicate tab.
  - Where: `App::register` rebinds/adopts existing views first; waiting identity preserved by `Workspace::register_live`.
  - Evidence: `waiting_session_registration_adds_no_duplicate_tab` (one view, one Session tab, same `SessionId`).
- [x] Compact Session tab labels: harness prefix + workspace `SessionId` (`gev1`, `gev2`, `codex3`, `claud4`); same label for every view of one session; no separate allocator or metadata store.
  - Where: `SessionRecord::tab_label` (`src/app/workspace.rs`), rendered in `src/ui.rs` (`session_tab_label`).
  - Evidence: `session_tab_labels_use_harness_prefix_and_session_id_for_every_view` (gev/codex/claude prefixes and two rendered views of one session), `manual_views_of_one_session_share_label_and_stay_independent`.
- [x] Lifecycle: completed tabs stay; closing closes only its view; continued ingestion and duplicate registration never recreate a closed tab; manual additional views, picker/rebinding, independent view state and Detail behavior preserved; layout persistence compatible with no runtime SessionIds.
  - Where: removal in `App::remove_tab`; ingestion via `sync_session` only; picker unchanged in `src/app/sessions.rs`; persistence unchanged.
  - Evidence: `closing_an_automatic_tab_keeps_monitoring`, `closed_automatic_tab_is_not_recreated_by_updates_or_duplicate_registration`, `manual_views_of_one_session_share_label_and_stay_independent`, `completed_sessions_keep_tabs_and_explicit_removal_leaves_views_unresolved`, `automatic_tabs_persist_as_existing_slots_without_runtime_session_ids`; full suite exit 0.
- [x] Focused regression tests for all nine requested scenarios.
  - Where: `src/app/automatic_tabs_tests.rs` (11 tests) plus updated expectations in `src/app/monitoring_tests.rs`, `src/app/retention_tests.rs`.
  - Evidence: targeted `cargo test --lib app::automatic_tabs_tests` 11 passed; full `cargo test --all-targets` exit 0 (lib 363 passed / 0 failed / 11 ignored, main 4, duration_terminal 1).
- [x] Run targeted checks and one final verification gate.
  - Where: `tasks/archive/l4-3a-final/` (`fmt.log`, `clippy.log`, `test.log`, `build.log`, `test-inventory.txt`, `sizes.txt`, `dump-final.sha256`, dump files).
  - Evidence: `cargo fmt -- --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `cargo test --all-targets` exit 0; `cargo build --release` exit 0.
- [x] Provide a short physical acceptance checklist.
  - Where: `docs/SESSION-IMPORT.md#physical-acceptance-for-automatic-session-tabs` (6 steps).
  - Evidence: documented; agent did not perform manual interactive run.
- [x] Update MAP.md only if architectural relationships change; archive task record, commit and push, stop at awaiting evaluation.
  - Where: `MAP.md`, `README.md`, `docs/SESSION-IMPORT.md`, task record archived under `tasks/archive/`.
  - Evidence: feature commit `7b767abb8de464115d439d5e85fd56ded748f5ae` ("feat: create automatic session tabs for live sessions") pushed to `origin/l4-2a-concurrent-monitoring` (`b557767..7b767ab`); `git ls-remote origin refs/heads/l4-2a-concurrent-monitoring` confirmed `7b767abb8de464115d439d5e85fd56ded748f5ae`; stop at awaiting evaluation.

## Original prompt (verbatim)

# L4.3a — Automatic Session Tabs

Continue from the completed L4.2b revision (`d04b13c` and its documentation descendants) on `l4-2a-concurrent-monitoring`.

L4.2b is accepted based on reported verification and physical smoke testing.

Follow AGENTS.md.

## Objective

Automatically create an inspection tab for each newly registered live session.

Use the existing SessionRecord, SessionView, TabId and TabStrip architecture. Do not introduce another ownership layer.

## Requirements

### Automatic tab creation

- Reuse an existing demo or waiting-session view when it already represents the newly registered session.
- Otherwise create one Session tab explicitly bound to the new SessionId.
- Append it to an appropriate existing Session-containing pane.
- Prefer the focused Session pane, then the most recently interacted valid Session pane, then an existing Session-containing pane.
- If none exists, append a Session tab to the focused pane without replacing its active tab.
- Do not steal keyboard focus or change an existing active tab.
- Do not create automatic copies in every panel.

Trigger automatic tab creation through successful session registration, not repeated rendering or polling.

A waiting session becoming registered under the same identity must not receive a duplicate tab.

### Compact labels

Display Session tabs using a short harness prefix and workspace SessionId, for example:

- gev1
- gev2
- codex3
- claud4

The numeric suffix identifies the session, not the tab, pane, view or registration position.

Multiple views of the same session display the same short session label.

Keep full session titles, Git metadata and native harness identity presentation for L4.3b and L4.3c.

Do not introduce a separate label allocator or duplicate metadata storage.

### Lifecycle

- Completed sessions keep their tabs.
- Closing a Session tab closes only its view.
- Continued ingestion must not recreate a deliberately closed tab.
- Duplicate registration must not create another automatic tab.
- Explicitly creating additional views of the same session remains supported.
- Preserve the session picker and manual rebinding.
- Preserve independent view modes, selection, scroll, Follow and Detail behavior.

Maintain existing layout persistence compatibility. Do not persist runtime SessionIds.

## Verification

Add focused regression tests for:

- First-session placeholder adoption without duplicate tabs.
- Multiple concurrent registrations producing distinct tabs.
- Stable labels based on session identity.
- No focus theft during registration.
- Waiting-session registration without duplication.
- Closing an automatic tab while monitoring continues.
- No automatic recreation after subsequent recording updates.
- Independent manual views of the same session.
- Session completion and explicit removal.

Run targeted checks and one final verification gate.

Provide a short physical acceptance checklist.

Follow the task recording, commit and archival protocol.

Do not read or modify PLAN.md. Update MAP.md only if architectural relationships change.

Commit and push. Stop at awaiting evaluation.

Out of scope: full session titles, Git metadata, status bar redesign, automatic tab movement, live Codex integration, native gev AI tools and architectural restructuring.

## Follow-up prompt (verbatim)

# L4.3a — Automatic Session Tab Lifecycle

Continue from `7b767ab` on `l4-2a-concurrent-monitoring`.

Follow AGENTS.md.

Physical testing revealed that automatic Session tabs accumulate after exiting gev editors. This conforms to the previous assignment but is undesirable in ordinary use.

## Requirements

First reproduce and verify whether exiting an ordinary gev editor correctly transitions its registered session out of `following`, even when the parent shell remains running.

Change automatic tab retention policy:

- Automatically managed Session tabs disappear when their associated session reaches a confirmed terminal lifecycle state.
- The initial demo view adopted by the first discovered session must follow the same automatic lifecycle policy.
- Manually created or deliberately rebound Session views remain available after session completion.
- Do not remove tabs because of temporary ingestion failures or inactivity.
- Preserve completed session records, snapshots, metadata and historical inspection through the session picker.
- Preserve existing Detail pins while their underlying session records remain available.
- Never reuse SessionIds.
- Do not interrupt other monitored sessions or steal focus.
- When removing an active automatic tab, use the existing tab fallback behavior.
- Preserve the ability to create additional manual views of any retained session.

Keep automatic/manual provenance in window-local presentation state, not in SessionRecord.

Add focused regression tests covering ordinary editor exit, automatic tab removal, historical retention, manual view preservation and concurrent session isolation.

Run targeted verification. Commit and push according to AGENTS.md.

Do not read or modify PLAN.md. Do not begin L4.3b or redesign session metadata.

## Follow-up 2 prompt (verbatim)

# L4.3a — Active Sessions and Historical Inspection

Continue from the completed automatic tab lifecycle follow-up at `7bf5765`.

Follow AGENTS.md.

Physical testing reveals two remaining usability problems: completed sessions clutter the session picker, and the final automatic Session tab remains bound to an ended session because no fallback tab exists.

## Requirements

- Separate active sessions from retained historical sessions in the existing tab menu.
- `s Sessions (N)` lists and counts active sessions only.
- `h History (N)` lists retained inactive sessions, including completed, disconnected and imported recordings.
- Preserve historical inspection, explicit removal and manual view binding.
- When the final automatic Session tab cannot close because no fallback exists, replace its binding with an empty Session presentation.
- Display "No active sessions" in that empty presentation rather than stale history or synthetic demo data.
- Allow the next discovered live session to adopt the empty presentation without creating a redundant tab.
- Preserve manually created or deliberately rebound historical views.
- Preserve session records, Detail pins and monotonic SessionIds.
- Do not create synthetic SessionRecords solely to represent an empty presentation.

Add focused regressions for active/history counts, final automatic tab cleanup, empty-view adoption and manual historical inspection.

Preserve concurrent monitoring and existing layout compatibility.

Run targeted verification, commit and push.

Do not read or modify PLAN.md. Do not begin L4.3b.

## Documentation correction prompt (verbatim)

Stop expanding MAP.md. Restore the concise architectural descriptions and remove the accumulated implementation-level details.

Preserve genuinely useful technical contracts in concise comments beside the responsible code, where not already documented.

Update AGENTS.md to make MAP.md maintainer-controlled: agents may read it but must not modify it unless explicitly requested. Report material architectural inaccuracies instead.

Continue the current implementation assignment. Do not turn this documentation correction into a separate investigation or refactoring task.
