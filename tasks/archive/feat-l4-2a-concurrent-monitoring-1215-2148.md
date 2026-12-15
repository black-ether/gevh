# L4.2a — Concurrent discovery and monitoring

- Agent: Coder S
- Started: 2026-12-15T21:48:09+08:00
- Completed: 2026-12-15T22:52:53+08:00

## Report

- Outcome: done — implemented, verified, committed and pushed; awaiting evaluation.
- What changed: Ordinary terminal discovery now scans every recording root independently and registers every valid distinct recording concurrently instead of one winner or an ambiguity skip. Each live recording owns its own `SessionId`, reader, snapshot, projection and lifecycle; every active reader is polled and wakes the loop, independent of the default inspection target, recorded playback, detached terminals or closed views. Per-root discovery errors, post-success seen marking, 500 ms retry cooldown and explicit-removal suppression replace the single-reader/busy policy. The default inspection target is distinct from active monitoring; new registrations never steal real-view bindings, pins, focus or the single playback transport; new views follow the focused Session binding else the default; removing the default promotes the newest remaining record or a fresh demo. Managed launches stay single-launch and preserve unrelated waiting records.
- How: `src/app/discovery.rs` per-root scan + register-all policy; `src/app/workspace.rs` concurrent registration, per-root errors/retry cooldown, removed-path suppression, default/playback pointers and matching-shell waiting retirement; `src/app/managed.rs` unconditional all-reader polling/discovery and outcome-based seen marking; `src/app.rs`/`tabs.rs`/`panes.rs`/`playback.rs` default-vs-playback and focused-binding inspection policy; 12 focused monitoring tests plus updated retention/managed expectations. Final gate: fmt check exit 0; strict Clippy exit 0; `cargo test --all-targets` exit 0 (lib 344 passed / 0 failed / 11 ignored, main 4, duration_terminal 1); release build exit 0; all eight `bench --dump` hashes match `tasks/archive/l4-1a-baseline/dump-baseline.sha256`; evidence in `tasks/archive/l4-2a-final/`.
- Left over: physical acceptance instructions are documented in `docs/SESSION-IMPORT.md` (manual interactive run was not performed by the agent). Reader scaling probe measured in release: 1/2/5/10 readers kept the 50 ms wakeup and 150 ms worker poll; 99–100 ticks per 5 s, average tick 132/129/181/226 µs, max 0.87/0.70/1.53/1.13 ms, reader polls/s 19.8/39.6/99.1/197.9, CPU 0.00/1.55/0.31/0.94% of one core (timer-granularity noisy, no optimization applied), loaded working set 8.87/8.92/9.04/8.98 MB and idle growth after load 44/36/104/108 KiB. Release sizes against reused L4.1f baseline: gevh.exe 2,745,344 → 2,804,224; bench.exe 1,664,000 → 1,679,360; inspect.exe 510,976 → 502,784. Known Linux evaluator PTY flakes were not rechecked on this Windows host. Decisions: pre-existing uncommitted PLAN.md `Current` edit was preserved and included; default still advances to each newly registered real recording (existing behavior); explicit re-registration of a removed path remains possible while automatic rediscovery is suppressed; explicit managed launch restrictions stay for L4.2b.
- Binary size: before L4.1f `gevh.exe` 2,745,344 → after 2,804,224 (+58,880); `bench.exe` 1,664,000 → 1,679,360 (+15,360); `inspect.exe` 510,976 → 502,784 (−8,192). Measured with `cargo build --release` on Windows; baseline reused from `tasks/archive/l4-1f-final/sizes.txt`.

## Requirements

- [x] Confirm L4.1 evaluation close-out and documentation commits are complete with evidence recorded; merge the accepted L4.1 branch into main and push; create `l4-2a-concurrent-monitoring`.
  - Where: `d702e60`, `c8fa541`, `42c62d5`; local `main` fast-forwarded to `42c62d5`.
  - Evidence: `tasks/archive/evl-l4-1g-closeout-1215-2101.md`; `git push origin main` returned `5bb511a..42c62d5 main -> main`, remote `refs/heads/main` confirmed `42c62d5`; branch created `l4-2a-concurrent-monitoring`.
- [x] Read MAP.md, PLAN.md, the L4.1f acceptance record (L4.2 prerequisites) and Hana/Ether reports.
  - Where: `MAP.md`, `PLAN.md`, `tasks/archive/evl-l4-1f-acceptance-1215-2011.md`, `tasks/archive/l4-1g-evaluation/Hana-L4.1g-EVALUATION.md`, `tasks/archive/l4-1g-evaluation/Ether-REPORT.md`.
  - Evidence: all read in this session before edits; deferred observations used for scope.
- [x] Remove the workspace-wide single-reader restriction for ordinary terminal discovery; continue discovery while other readers are active.
  - Where: `src/app/workspace.rs` (`register_live` no `Busy`/assert; `poll_live_readers`), `src/app/managed.rs` (`poll_managed` always polls and scans), `src/app/discovery.rs`.
  - Evidence: `cargo test --lib app::monitoring_tests -- --test-threads=1`, 11 passed (0 failed); full lib 344 passed / 0 failed / 11 ignored.
- [x] Scan eligible terminal recording roots independently; isolate discovery errors to their originating roots.
  - Where: `src/app/discovery.rs` (`scan` continues after each root error; `Selection.errors`), `src/app/managed.rs` (`scan` loops per root), `src/app/workspace.rs` (`record_discovery_error`/`record_root_error`/`clear_discovery_error` keyed by `ShellId`).
  - Evidence: `app::monitoring_tests::a_failed_discovery_root_does_not_block_other_roots` passed; `app::managed::tests::discovery_boundary` passed.
- [x] Register every valid, distinct recording rather than selecting a single winner; preserve canonical-path deduplication and trusted recording-root boundaries.
  - Where: `src/app/discovery.rs` (`scan`/`policy` register-all), `src/app/workspace.rs` (`register_live` canonical `by_recording` dedupe unchanged), `src/session/gev.rs` (trusted-root validation unchanged).
  - Evidence: `two_and_five_recordings_register_and_monitor_concurrently`, `interleaved_updates...`, `duplicate_registration_does_not_create_duplicate_readers_or_records`, `competing_panes_register_every_recording` passed.
- [x] Do not mark a candidate as successfully processed before registration succeeds; allow recoverable registration failures to be retried without a tight retry loop.
  - Where: `src/app/discovery.rs` no seen mutation in `scan`; `src/app/managed.rs` marks processed only for `Registered`/`Duplicate`/suppressed; `src/app/workspace.rs` `candidate_retry_ready`/`registration_failed` (500 ms cooldown), `LiveBinding::attach` validates open before inserting; test hook `fail_next_registrations`.
  - Evidence: `app::monitoring_tests::failed_registration_keeps_the_candidate_recoverable_with_a_cooldown` passed (failure kept unseen, 300 ms retry skipped, eventual registration and error clear).
- [x] Do not automatically resurrect explicitly removed session records.
  - Where: `src/app/workspace.rs` (`removed_recordings`, `remove_session`, `is_removed_recording`), `src/app/managed.rs` suppression branch.
  - Evidence: `app::monitoring_tests::explicitly_removed_recording_is_not_revived_by_discovery` passed.
- [x] Do not implement resumed-session reattachment or concurrent explicit managed launches.
  - Where: `launch_gev`/`attach_gev` restrictions preserved in `src/app/managed.rs`; no reattachment path added.
  - Evidence: existing `managed::tests::growing_pty` and `installed_gev_ordinary` (ignored opt-in) behavior preserved; full suite passes.
- [x] Decouple discovery and reader polling from the singular monitored-session pointer; poll every active reader and schedule wakeups whenever any reader requires polling.
  - Where: `src/app/managed.rs` `poll_managed`; `src/app.rs` `next_wakeup` uses `ws.has_live_reader()`; `src/app/workspace.rs` `has_live_reader`/`has_waiting_live`.
  - Evidence: `two_and_five...`, `session_lifecycle_changes_stay_isolated`, `detaching_a_terminal...`, `monitoring_continues_with_zero_visible_session_views`, `historical_inspection_and_playback...` passed; all assert 50 ms wakeup while readers exist.
- [x] Synchronize only the projection and views belonging to the updated session.
  - Where: `src/app/managed.rs` polls return `(SessionId, LivePoll)` and call `sync_session` only for `polled.installed`; `sync_session` per-session.
  - Evidence: `interleaved_updates_reach_their_own_sessions_and_views` passed (alpha update leaves beta snapshot/view inspection unchanged and vice versa).
- [x] Preserve monitoring when all Session views are closed; continue polling detached terminals and their sessions.
  - Where: `poll_managed` runs without window views; `ws.shells` keeps detached `PtyTab`s; `poll_live_readers` checks every shell.
  - Evidence: `monitoring_continues_with_zero_visible_session_views`, `detaching_a_terminal_keeps_its_session_monitored` passed.
- [x] Distinguish the default inspection target from active monitoring; new registrations must not steal existing view bindings, Detail pins, focus or playback transport.
  - Where: `Workspace.default_session`/`default_id`/`default_session_id` vs `live_reader_count`/`has_live_reader`; `SessionEntry.default` and picker `· default` marker; `WaitingRetirement::MatchingShell`; `Workspace.playback_session`; registration only syncs the new id.
  - Evidence: `historical_inspection_and_playback_survive_concurrent_ingestion` (view/pin/snapshot/playback pointer preserved while default updates to live), `ordinary_discovery_keeps_unrelated_waiting_launch_record`, existing `pins_survive_subsequent_registrations` and `a_second_registration_keeps_existing_real_session_views_and_positions` all passed.
- [x] Use the focused Session view's binding when creating another inspection view where applicable; otherwise use a stable default session; deterministic valid replacement when default removed; removed references stay unavailable.
  - Where: `App::inspection_session_in` (`src/app.rs`), `tabs.rs` (`add_default_strip`, `add_session_tab`, `open_tab_for_kind`), `panes.rs` (`split_focused_layout` copies focused binding), `workspace.rs` `remove_session` promotes highest remaining id or fresh demo; `bind_session_view` leaves removed references unresolved.
  - Evidence: `new_views_follow_focused_binding_or_default_and_default_removal_is_deterministic` passed; existing `recording_replacement_rebinds_views...`, `selecting_historical...` passed.
- [x] Preserve existing single-playback behavior; do not let a newly discovered live session redirect an active playback transport.
  - Where: `Workspace.playback_session` selected on recorded install and only changed on playback-target removal; `App::playback`, `playback.rs` transport operations use `playback_id`; live registration never touches it.
  - Evidence: `historical_inspection_and_playback_survive_concurrent_ingestion` passed (playback pointer/identity/playing state unchanged); full playback/live tests passed.
- [x] Keep explicit managed-launch restrictions until L4.2b; ordinary discovery must not overwrite or retire unrelated waiting-launch records.
  - Where: `launch_gev`/`attach_gev` unchanged restrictions; `WaitingRetirement::MatchingShell`; `register_live` adopts `start` only from matching-shell waiting live binding.
  - Evidence: `ordinary_discovery_keeps_unrelated_waiting_launch_record` passed; existing managed tests passed.
- [x] Add focused tests for concurrency, interleaved updates, duplicate paths, per-root failure isolation, failed-registration recovery, isolated lifecycle completion/disconnect/removal, detached monitoring, historical inspection/pins, and zero-view monitoring.
  - Where: `src/app/monitoring_tests.rs` (12 tests including ignored scaling probe), updated `src/app/retention_tests.rs`, `src/app/managed.rs`.
  - Evidence: `cargo test --lib app::monitoring_tests -- --test-threads=1`: 11 passed, 0 failed; full `cargo test --all-targets` exit 0 (344 lib passed / 0 failed / 11 ignored, main 4, integration 1).
- [x] Measure basic CPU, memory and polling behavior with 1, 2, 5 and 10 readers; report observations without speculative optimization; reuse existing baseline artifacts.
  - Where: ignored `app::monitoring_tests::reader_scaling_probe` (`src/app/monitoring_tests.rs`), `tasks/archive/l4-2a-final/perf.txt`; reused `tasks/archive/l4-1a-baseline/dump-baseline.sha256`, `tasks/archive/l4-1f-final/sizes.txt`, `tasks/archive/l4-1f-final/test-inventory.txt`.
  - Evidence: `GEVH_PROBE_READERS=1/2/5/10 GEVH_PROBE_SECONDS=5 cargo test --release --lib app::monitoring_tests::reader_scaling_probe -- --ignored --exact --nocapture`; ticks 100/100/100/99 per ~5 s, avg tick 131.7/128.5/180.9/225.6 µs, max 869/697/1533/1131 µs, polls/s 19.8/39.6/99.1/197.9, CPU 0.00/1.55/0.31/0.94% one core, loaded working set 8.87/8.92/9.04/8.98 MB, post-load idle growth 44/36/104/108 KiB; 50 ms wakeup preserved for all. No optimization applied.
- [x] Run targeted intermediate checks and one final integrated verification gate.
  - Where: targeted `cargo test --lib app::monitoring_tests -- --test-threads=1`; final gate artifacts `tasks/archive/l4-2a-final/` (`fmt.log`, `clippy.log`, `test.log`, `build.log`, `dump-final.sha256`, `sizes.txt`, `test-inventory.txt`).
  - Evidence: fmt exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `cargo test --all-targets` exit 0; `cargo build --release` exit 0; all eight dump hashes byte-identical to baseline.
- [x] Provide physical acceptance instructions for two actual gev sessions in separate terminal panels and the existing session picker.
  - Where: `docs/SESSION-IMPORT.md#physical-acceptance-for-concurrent-monitoring` (5-step checklist covering two panels, picker, independent views, lifecycle/detach, zero views).
  - Evidence: documented; agent did not perform the manual interactive run.
- [x] Record remaining single-session assumptions for L4.2b.
  - Where: see "Remaining single-session assumptions for L4.2b" below.
  - Evidence: recorded.
- [x] Update PLAN.md and the task record; update MAP.md only if architectural relationships change.
  - Where: `PLAN.md` (L4.2a entry), `MAP.md` (Workspace invariant, discovery/module relationships, picker/monitoring descriptions), `docs/SESSION-IMPORT.md`, `README.md`, task record archived.
  - Evidence: diffs in feature commit; MAP updated because default/monitoring/playback/discovery relationships changed.
- [x] Commit and push; stop at awaiting evaluation.
  - Where: branch `l4-2a-concurrent-monitoring`.
  - Evidence: feature commit `1bb20a4` pushed; `git push -u origin l4-2a-concurrent-monitoring` created the remote branch and `git ls-remote` confirmed `1bb20a4... refs/heads/l4-2a-concurrent-monitoring`; closing/archive commit follows on the same branch.

## Remaining single-session assumptions for L4.2b

- Explicit managed launch (`launch_gev`/`attach_gev`) still refuses while the default session is live, has playback, or has no installed snapshot; it mutates the default record into the waiting binding and allows only one managed waiting launch. Concurrent explicit managed launches and resumed-session reattachment remain unimplemented.
- Removing the last record still creates a fresh Demo hard-coded to `Mode::Live`, ignoring `App.mode`; removal of the default promotes the highest-id remaining record regardless of source/lifecycle rather than choosing by session policy.
- `App::snapshot()`, `wall_ids()`, `context()`, `live()`, `demo()`, `demo_clock()`, `restart_session()`, `sync_wall()` and the headless bench still expose/operate on the default inspection record; the demo prompt reveal and some restore paths use that default. L4.2b should define lifecycle-aware default/replacement and multi-session interface behavior.
- There is one recorded playback transport selected when a recorded source installs; retained recorded sessions do not have independent playback selection, and selecting another recorded session through the picker does not switch the transport.
- `open_prompt_workspace`/legacy `sync_wall` and layout restoration still bind fresh views to the default when no focused Session view exists; automatic session tabs, live Codex, multi-window, IPC, terminal recording and native gev integration remain out of scope.

## Original prompt (verbatim)

# L4.2a — Concurrent Discovery and Monitoring

## 1. Starting point

Confirm the L4.1 evaluation close-out at `d702e60` and subsequent documentation commits are complete, with verification evidence recorded.

Merge the accepted L4.1 branch into main and push. Create a new branch `l4-2a-concurrent-monitoring`.

Read:

- MAP.md and PLAN.md.
- L4.1f integrated acceptance record, particularly L4.2 prerequisites.
- Hana's and Ether's independent evaluation reports.

Respect the updated documentation and task archival rules.

## 2. Objective

Recognize, register and monitor multiple ordinary gev sessions launched from separate terminal tabs concurrently.

Each recording must have its own SessionId, reader, snapshot, projection and lifecycle state.

Use the existing session picker to inspect different running sessions independently.

Do not introduce another ownership refactor.

## 3. Discovery and registration

Remove the workspace-wide single-reader restriction for ordinary terminal discovery.

- Continue discovery while other readers are active.
- Scan eligible terminal recording roots independently.
- Register every valid, distinct recording rather than selecting a single winner.
- Preserve canonical-path deduplication.
- Isolate discovery errors to their originating roots.
- Do not mark a candidate as successfully processed before registration succeeds.
- Allow recoverable registration failures to be retried without creating a tight retry loop.
- Do not automatically resurrect explicitly removed session records.

Preserve trusted recording-root boundaries.

Do not implement resumed-session reattachment or concurrent explicit managed launches yet.

## 4. Polling and default-session policy

Decouple discovery and reader polling from the singular monitored-session pointer.

- Poll every active reader.
- Schedule wakeups whenever any reader requires polling.
- Synchronize only the projection and views belonging to the updated session.
- Preserve monitoring when all Session views are closed.
- Continue polling detached terminals and their sessions.

Distinguish the default inspection target from active monitoring.

New registrations must not steal existing view bindings, Detail pins, focus or playback transport.

Use the focused Session view's binding when creating another inspection view where applicable; otherwise use a stable default session.

When that default is removed, select a deterministic valid replacement. Existing references to removed sessions remain unavailable.

Preserve existing single-playback behavior. Do not let a newly discovered live session silently redirect an active playback transport.

Keep explicit managed-launch restrictions until L4.2b. Ordinary discovery must not overwrite or retire unrelated waiting-launch records.

## 5. Verification and delivery

Add focused tests proving:

- Two and five distinct recordings can be registered and monitored concurrently.
- Interleaved recording updates reach their correct sessions and views.
- Duplicate paths never create duplicate readers.
- A failed discovery root does not prevent other roots from registering.
- Failed registration does not permanently lose a recoverable candidate.
- Completing, disconnecting or removing one session does not interrupt another.
- Detaching a terminal does not stop its session monitoring.
- Historical inspection and existing pins remain unaffected by concurrent ingestion.
- Monitoring continues with zero visible Session views.

Measure basic CPU, memory and polling behavior with 1, 2, 5 and 10 readers. Report observations without introducing speculative optimization.

Reuse the existing baseline artifacts. Run targeted intermediate checks and one final integrated verification gate.

Provide physical acceptance instructions for launching two actual gev sessions in separate terminal panels and displaying each through the existing session picker.

Record remaining single-session assumptions for L4.2b.

Update PLAN.md and the task record. Update MAP.md only if architectural relationships change.

Commit and push. Stop at awaiting evaluation.

Out of scope: concurrent explicit managed launches, automatic session tabs, live Codex integration, multi-window support, IPC, terminal recording and native gev integration.
