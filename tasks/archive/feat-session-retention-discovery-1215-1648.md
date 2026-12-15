# feat/session-retention-discovery

- Agent: Coder S
- Started: 2026-12-15T16:48:57+08:00
- Completed: 2026-12-15T18:05:59+08:00

Baseline: `83f657b` on `l4-1a-session-ownership` (L4.1d.2 documentation tip; source identical to `50618de` and the verified `tasks/l4-1d2-final/` baseline). Reused `tasks/l4-1d2-final/` artifacts: lib inventory 329 names, release sizes `gevh.exe` 2,686,464, `bench.exe` 1,616,384, `inspect.exe` 501,760, eight `bench --dump` hashes, lib `319 passed / 0 failed / 10 ignored`.

## Report

- Outcome: partly done — implementation, verification, docs and local commit
  complete, awaiting evaluation; push to `origin` is blocked by current network
  connectivity (`github.com:443` unreachable/reset). `main` is not merged and
  L4.2 is not started.
- What changed: `Workspace` now retains real `SessionRecord`s (snapshots,
  projections, path keys and picker metadata) and keeps one `monitored` pointer
  distinct from per-view inspection. `register_live` assigns fresh SessionIds,
  deduplicates by canonical recording path, retires demo/waiting placeholders,
  and concentrates the single-live-reader guard plus debug assert. Discovery
  coordination moved into `Workspace` (`Discovery`), with `discovery::scan`,
  `discovery::policy` and `Workspace::register_live` separate;
  `Workspace::poll_live_readers` iterates live records. The tab menu gains a
  minimal session picker (`s Sessions (N)`), and per-pane imported/read-only
  decisions resolve through the pane's SessionId. Removed sessions invalidate
  views/pins without cross-session fallback and render unavailable; associated
  terminals are never touched.
- How: retained records instead of clearing the registry; placeholder-only
  auto-bind/adoption in `install_snapshot`; view-targeted reset in
  `sessions.rs`; `DetailTarget` pin retention with monitored fallback only for
  unpinned Detail/Answer; discovery state moved from `App` to `Workspace`;
  focused tests cover every required retention/discovery/picker behavior and
  the existing playback/terminal/layout suites remain green. All eight
  `bench --dump` hashes are byte-identical to L4.1d.2.
- Left over: push to `origin` failed repeatedly (`git push` exit 128:
  `Failed to connect to github.com:443 after 21105 ms`, then `Recv failure:
  Connection was reset`; `curl https://github.com` also fails; DNS resolves to
  `20.6.7.17`). Local commit `12129d1` is complete on
  `l4-1a-session-ownership`; remote remains at `83f657b` until connectivity
  returns. No unverified product requirements or final-gate failures. One
  earlier full-suite run hit the pre-existing PTY launch-directory collision
  (`app::layout_tests::terminal_tabs_remember_which_shell_they_run`,
  `AlreadyExists` at launch root creation; tracked in PLAN as
  `tasks/fix-pty-launch-collision-1215-0018.md`) and the rerun passed. Reused
  L4.1d.2 artifacts only for the unchanged baseline pieces; all final evidence
  was regenerated in `tasks/l4-1e-final/`. Decisions made without guidance:
  demo/waiting placeholders are not retained and are retired on the first real
  install (a fresh demo placeholder appears only when the last real record is
  removed); removing the monitored record points monitoring at the latest
  remaining record or a fresh placeholder; the picker lists all retained
  records including the monitored one and marks it `monitored`.
- Binary size: `gevh.exe` 2,686,464 → 2,745,344 (+58,880, +2.19%);
  `bench.exe` 1,616,384 → 1,664,000 (+47,616, +2.95%); `inspect.exe` 501,760 →
  510,976 (+9,216, +1.84%). Before/after command: `cargo build --release` at
  baseline `83f657b` and the final worktree; measurements in
  `tasks/l4-1e-final/sizes.txt`.

## Requirements

- [x] Retained session records: sequential registration retains snapshots/projections; new recording gets a new SessionId; existing real-session views keep their binding; pins survive; demo/empty placeholder views may auto-bind to the first real session; closing views/terminals never erases history; canonical recording path dedupe.
  - Where: `src/app/workspace.rs` (`insert_session`, `register_live`, `remove_session`, `poll_live_readers`, `Sessions::by_recording`, `SessionRecord`), `src/app.rs` (`install_snapshot`, `adopt_placeholders`), `src/app/detail.rs` (pin retention).
  - Evidence: `app::retention_tests::sequential_recordings_remain_independently_inspectable`, `disconnected_sessions_retain_snapshots_and_projections_across_registration`, `new_registration_does_not_rebind_existing_real_session_views`, `pins_survive_subsequent_registrations`, `duplicate_registration_does_not_create_duplicate_readers_or_records`; renamed retention contracts `workspace_tests::registering_a_second_recording_retains_the_first_session` and `managed::tests::a_second_registration_keeps_existing_real_session_views_and_positions`; closing view/terminal history preserved by existing close/lifecycle suites.
- [x] One live reader only; no concurrent ingestion or automatic eviction; monitored session distinct from inspection session.
  - Where: `Workspace::register_live` (canonical dedupe before busy guard, `live_reader_count() > 0 => Busy`, `debug_assert!(live_reader_count() <= 1)`), `Workspace::monitored`/`monitored_id`, `App::poll_managed` delegating to `Workspace::poll_live_readers`.
  - Evidence: `retention_tests::at_most_one_live_reader_exists_and_busy_registration_is_refused`, `selecting_historical_sessions_does_not_stop_live_monitoring`, `duplicate_registration_does_not_create_duplicate_readers_or_records`; existing `managed::tests::monitoring_continues_while_detached_and_after_reattachment`.
- [x] Minimal session picker in tab menu: list identity/harness/lifecycle, bind Session tab, inspect completed history while monitoring, explicitly remove retained session; binding change resets only that view; removal invalidates references without cross-session fallback; removed pinned session shows unavailable; terminal not terminated.
  - Where: `src/app/sessions.rs` (`session_entries`, `open_session_menu`, `choose_session`, `bind_session_view`, `bind_pane_session`, `remove_session_record`), `src/app/input_key.rs`/`input_mouse.rs` (`s` menu, Enter/`x`/Delete/Backspace, clicked-tab tracking), `src/ui.rs` (session popup title/rows, unavailable Detail text), `src/app.rs` (`tab_menu_tab`, `pane_imported`).
  - Evidence: `retention_tests::session_picker_lists_identity_harness_status_and_binds_and_removes`, `binding_one_view_resets_only_that_view`, `removing_a_session_invalidates_references_without_cross_session_fallback`, `removing_a_live_session_record_keeps_its_terminal`; `session_target_tests::a_removed_session_id_never_resolves_against_a_newly_allocated_session`.
- [x] Discovery ownership: workspace-wide discovery coordination in Workspace; separate candidate scanning, policy and registration; preserve single-reader/single-winner; concentrate single-session restrictions; audit current-session accessors.
  - Where: `src/app/workspace.rs` (`Discovery`, `scan_discovery`, `discovery_scan_due`, `set_discovery_enabled`, `record_discovery_error`, `discovery_error`, `monitored_live_waiting_shell`, `register_live`), `src/app/discovery.rs` (`scan`, `policy`, `Selection`), `src/app/managed.rs` (`discover`, `scan`, `poll_managed`), `src/app/tabs.rs`/`panes.rs`/`input_key.rs`/`input_mouse.rs`/`ui.rs` (`pane_imported` per-pane decisions).
  - Evidence: full lib suite includes existing discovery/ambiguity/competing-pane/managed-monitoring tests; `retention_tests::duplicate_registration_does_not_create_duplicate_readers_or_records` and `at_most_one_live_reader_exists_and_busy_registration_is_refused` prove concentrated guards; accessor audit below.
- [x] Focused tests for all listed retention/discovery/removal/terminal/monitoring behaviors.
  - Where: new `src/app/retention_tests.rs` (11 tests); updated `src/app/managed.rs`, `workspace_tests.rs`, `session_target_tests.rs`.
  - Evidence: `tasks/l4-1e-final/test-inventory.txt` (329 → 340 names, +11 tests, 3 renamed, none deleted); final `cargo test --all-targets` exit 0 (lib 330 passed / 0 failed / 10 ignored, main 4, duration_terminal 1).
- [x] Final gate: all-target tests, strict Clippy, fmt, release build, eight benchmark dumps; document rendering changes.
  - Where: `tasks/l4-1e-final/{test.log,clippy.log,fmt.log,build.log,sizes.txt,test-inventory.txt,dump-final.sha256}`; docs in `README.md`, `docs/SESSION-IMPORT.md`, `MAP.md`.
  - Evidence: test exit 0; Clippy exit 0; fmt check exit 0; release build exit 0; all eight dump SHA-256 hashes match `tasks/l4-1d2-final/dump-final.sha256` (`diff -u` empty); intentional rendering changes are the tab-menu `s Sessions (N)` row/submenu and unavailable removed-view/pinned-Detail text; default frames are byte-identical.
- [x] Update MAP.md, PLAN.md, task record; commit locally; stop at awaiting evaluation.
  - Where: `MAP.md` (L4.1e checkpoint, module/contract updates, footprint line), `PLAN.md` (L4.1e line), this record with deliverables and physical checklist.
  - Evidence: implementation/docs commit `12129d1` on `l4-1a-session-ownership` plus this status commit; working tree clean; no merge to `main`; L4.2 not started.
- [ ] Push branch `l4-1a-session-ownership` to `origin`; blocked by network connectivity (see Left over), not yet verified.

## Deliverable details

### Ownership changes

- `Workspace` owns the retained `Sessions` registry (`BTreeMap<SessionId,
  SessionRecord>` plus canonical-path `by_recording` dedupe), the single
  `monitored: Option<SessionId>` pointer, `Discovery { next_scan, error,
  enabled }`, `SessionEntry`/`RegisterOutcome`, and live-reader polling
  (`poll_live_readers`). `App.ws` is the only owner.
- `SessionView.session: SessionId` remains the inspection binding; the session
  picker (`src/app/sessions.rs`) binds one view at a time with
  `reset_for_replacement` on that view only. `tab_menu_tab` records the tab
  under a right-click so the picker can bind a specific Session tab; direct
  menu entry falls back to the pane's active/primary Session view.
- Unpinned Detail/Answer resolution falls back to `monitored_id()` only when
  the source view has no explicit session record; pinned targets resolve only
  through their own `SessionId`. `pane_imported` and pane-scoped
  `tab_types_in`/`supports_tab_in`/bottom options resolve imported read-only
  behavior per pane instead of via a global snapshot check.
- `src/app/discovery.rs` contains the candidate scan and the single-winner
  policy; `Workspace::register_live` is registration. `App::discover` only runs
  the tick gate.

### Retention policy

- A new recording receives a fresh monotonic `SessionId`; real records
  (sequential, completed, disconnected) keep their installed snapshot and
  projection until explicitly removed. No automatic eviction occurs.
- Initial demo and waiting pre-recording records are placeholders: they are
  retired when the first real record installs, and only demo/waiting
  placeholder views auto-bind to that first real session (using the existing
  reset and clearing pins qualified to the retired placeholder). A fresh demo
  placeholder is created only if the last real record is removed.
- Existing views bound to real sessions keep their bindings and inspection
  positions; Detail pins qualified to retained sessions stay valid across
  subsequent registrations. Closing a view or terminal never erases session
  history.
- `Workspace::register_live` deduplicates by canonical recording path (missing
  path falls back to an absolute path), returns duplicate without a new reader
  or record, and refuses a different path while any live reader exists (`Busy`).
  The single-reader guard and its debug assertion are concentrated in
  `register_live`/`live_reader_count`.
- `Workspace::remove_session` removes only the record; associated terminals
  (`shells`/`missing_shells`) are untouched. Views and pinned Detail targets
  naming the removed identity stay unresolved with no fallback to another
  session; a removed pinned Detail renders `Session unavailable · pinned item
  unavailable`.

### Discovery boundaries

- `Discovery` state (250 ms throttle, last error, root-generation enable
  flag) lives in `Workspace`. `discovery::scan` gathers unseen candidates and
  marks `seen` before policy; `discovery::policy` is the sole single-winner and
  ambiguity-skip rule; `Workspace::register_live` performs dedupe, busy refusal
  and record creation.
- `App::discover` delegates to `Workspace::scan_discovery` and maps policy
  outcomes (`Selection::{None, Register, Error}`); `App::poll_managed` polls
  `Workspace::poll_live_readers` and syncs each installed snapshot through
  `App::sync_session`, so polling is already per-session for L4.2.
- Single-reader and single-winner behavior is preserved for this milestone;
  no concurrent discovery, register-all behavior or new harness adapter was
  added.

### Accessor audit and remaining single-session assumptions

- Audited production session accessors: view/pane/Detail operations resolve
  through `SessionView.session`/`DetailTarget.session`/`pane` session lookup;
  pane import/read-only decisions use `pane_imported`; projection accessors
  (`wall_ids`, `wall_groups`, `context`, `live_id`) are test-only.
- Remaining monitored-session (`ws.current()`/`current_id()`) accessors are
  workspace-level policy: main/bench `snapshot` and demo input/clocks;
  `restart_session`; new Session tab/open-tab/restore binding allocation;
  global playback transport; spawn flavour/discovery waiting-shell gate; demo
  prompt target qualification; and `App::poll_managed`'s monitored-live early
  check.
- Remaining single-session assumptions for L4.2: the one-live-reader guard and
  debug assert in `Workspace::register_live` (and `live_reader_count`);
  `discovery::policy` single-winner/ambiguity-skip rule and `Discovery.enabled`
  root-generation gating; `monitored_live_waiting_shell`/discovery gate based on
  one monitored live launch; `App::poll_managed` only polling when the
  monitored record has a live reader; one global playback transport and
  single-monitored `snapshot()`-based calibration; one monitored pointer for
  new-tab and restore binding; no persistent workspace server or multi-window
  semantics.
- L4.2 prerequisites: lift the `register_live` busy guard/assert (and replace
  `live_reader_count` with capacity policy), extend `discovery::policy` for
  concurrent/multiple winners and per-root association, make polling trigger
  per live reader and discovery gating per waiting root, define monitoring
  semantics for multiple live sessions and optional per-session playback, and
  add trusted harness/session-path association plus reliable completion
  signals; no ownership refactor is required.

### Verification evidence

Final gate in `tasks/l4-1e-final/` (baseline `83f657b`, source identical to
`50618de` and `tasks/l4-1d2-final/` artifacts):
- `cargo test --all-targets` exit 0: lib `330 passed; 0 failed; 10 ignored`
  across 340 names; main 4 passed; `duration_terminal` 1 passed; bench/inspect
  0 passed. One earlier run hit the known pre-existing PTY launch-directory
  collision (`layout_tests::terminal_tabs_remember_which_shell_they_run`,
  `AlreadyExists`) and the rerun passed.
- `cargo clippy --all-targets -- -D warnings` exit 0.
- `cargo fmt -- --check` exit 0.
- `cargo build --release` exit 0; sizes `gevh.exe` 2,745,344, `bench.exe`
  1,664,000, `inspect.exe` 510,976.
- Eight `bench --dump` configurations (`defaults`, `--large`, `--emoji`,
  `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`,
  `--stress`) match `tasks/l4-1d2-final/dump-final.sha256` byte for byte
  (`diff -u` empty). Intentional rendering changes: tab-menu `s Sessions (N)`
  row and session picker submenu, and unavailable removed-view/pinned Detail
  state; default no-menu frames are unchanged.
- Inventory 329 → 340 names: eleven `app::retention_tests::*` added; three
  existing contract tests renamed for retention/picker semantics; none deleted
  (`test-inventory.txt`).

## Physical acceptance checklist

1. Build/run `cargo run --release`. Right-click a tab: the menu shows `s Sessions (1)` (demo placeholder before any import). Press `s`; the Sessions popup lists `#<id> demo · idle · monitored`. Press Esc twice.
2. Import a recording (`--session gev`/`codex FILE` or `--gev FILE`): the demo placeholder view becomes the imported session, picker lists it by identity/harness/lifecycle, and a new Recording/registration gets a different `#id`.
3. Run a managed `gev` recording to completion, then start a second managed recording in another terminal/pane. After the first ends and the second attaches, open `s Sessions`: both records are listed; the first still shows `ended` and remains bindable; the second is `following`/`monitored`.
4. With the first view still showing the completed session, open the picker, select the second row and press Enter: the tab switches to the live session with fresh selection/scroll while the picker's `monitored` marker and live status remain on the second session. Append output to the live recording and confirm its view updates; switch the tab back to the completed session via the picker and confirm the live session still advances.
5. Pin a Detail item in a completed session, then register another recording. Reopen the pin: it still shows the original session's activity. Use the picker to bind another Session tab to the completed session; only that view's selection/scroll resets, its mode/brick size stays, and other views are untouched.
6. Remove a retained session with `x`/Delete in the picker (or click `×`). A view bound to it shows the unavailable state rather than another session's content; a pinned Detail for it shows `Session unavailable · pinned item unavailable`; any terminal associated with that session stays open and running. Remove the last real session and confirm a fresh demo placeholder appears.
7. With a live recording active in a real shell, detach its terminal (`d`), let the recording advance, and confirm monitoring continues; reattach with `t` and confirm same terminal/binding. While a reader is active, try registering a second path: no second reader/record appears (busy); register the same canonical path through another spelling: no duplicate record/reader.
8. Confirm all eight `bench --dump` commands still match the recorded hashes and that default frames with no tab menu open are unchanged.

## Original prompt (verbatim)

# L4.1e — Session Retention and Discovery

Continue from the completed L4.1d.2 tip on `l4-1a-session-ownership`, implementation commit `50618de` or its documentation descendant.

Read MAP.md, PLAN.md, the preceding task records and the relevant session retention and discovery sections of Hana's and Ether's reports.

## 1. Session retention

Replace destructive sequential session registration with retained session records.

- A new recording receives a new SessionId.
- Completed or disconnected sessions retain their snapshots and projections.
- Existing views remain bound to their original sessions.
- Existing Detail pins remain valid against retained sessions.
- Demo or empty placeholder views may automatically bind to the first real session.
- Closing a view or terminal must not erase session history.
- Deduplicate registration by canonical recording path under the existing one-recording-per-session contract.

Keep exactly one live reader. Do not enable concurrent ingestion or introduce automatic session eviction.

Distinguish the monitored session from the session selected for inspection. Switching to historical content must not interrupt monitoring.

## 2. Minimal session picker

Provide a simple session selection surface through the existing tab menu.

Allow the user to:

- Enumerate registered sessions with identity, harness and lifecycle status.
- Bind a Session tab to a selected session.
- Inspect completed history while another session is monitored.
- Explicitly remove a retained session.

Changing a view's binding resets only that view's inspection state according to the established replacement rules.

Removing a session invalidates references to it without resolving them against another session. An explicitly removed pinned session must show an unavailable state rather than silently displaying unrelated content.

Do not terminate an associated terminal when removing a session record.

Keep the interface minimal. No automatic session tabs or broader session-management redesign.

## 3. Discovery ownership and policy

Move workspace-wide discovery coordination into Workspace.

Separate candidate scanning, candidate selection policy and registration.

Preserve the current single-reader and single-winner discovery behavior for this milestone.

Concentrate the single-session restrictions so L4.2 can lift them without another ownership refactor.

Audit remaining current-session accessors. Operations concerning a particular view or record must resolve through its SessionId.

Do not implement concurrent discovery, register-all behavior or new harness adapters.

## 4. Verification

Reuse L4.1d.2 verification artifacts when the source revision matches.

Add focused tests proving:

- Sequential recordings remain independently inspectable.
- New registration does not rebind existing real-session views.
- Pins survive subsequent registrations.
- Selecting historical sessions does not stop live monitoring.
- Duplicate registration does not create duplicate readers or records.
- Explicit session removal safely invalidates references.
- Detached terminals continue monitoring.
- At most one live reader exists.

Preserve existing playback, terminal lifecycle, layout persistence and independent-view behavior.

Run targeted intermediate checks and the final all-target tests, strict Clippy, formatting, release build and eight benchmark comparisons. Document intentional rendering differences.

## 5. Delivery

Report ownership changes, retention policy, discovery boundaries, remaining single-session assumptions and L4.2 prerequisites.

Update MAP.md, PLAN.md and the task record.

Commit and push. Stop at awaiting evaluation.

Do not merge into main or begin L4.2.

Out of scope: concurrent ingestion, automatic session tabs, live Codex integration, persistent workspace server, multi-window support, terminal recording and native gev integration.
