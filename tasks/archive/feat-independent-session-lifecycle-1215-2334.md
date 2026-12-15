# L4.2b — Independent session lifecycle

- Agent: Coder S
- Started: 2026-12-15T23:34:10+08:00
- Completed: 2026-12-16T00:04:07+08:00

## Report

- Outcome: done — implemented, verified locally, committed and pushed as `d04b13c`; awaiting evaluation.
- What changed: default selection is now separate from registration: the first real session replaces the demo, later registrations keep an existing valid real-session default, and explicit install/managed launch selects its new record. Removing the default promotes the newest active live session over retained history or restores a demo in the configured application mode; removed references stay unavailable. Managed launches create independent waiting records with their own shell association and lifecycle; registration attaches in place to the waiting record owned by the recording's shell, preserving its `SessionId`, resolves shell exits and recoverable failures independently, and coexists with ordinary discovery and canonical-path dedup. Playback targeting switches only when a recorded session is selected through the picker, pauses the previous transport in place, keeps one active transport, and is never redirected by live discovery or inspection; timeline/wakeup/status/seek/restart follow the active target and combined frame deadlines.
- How: `src/app/workspace.rs` default policy, waiting start/adopt-in-place, removal replacement, playback switching and pause; `src/app/managed.rs` launch restriction removal, waiting record creation and registration error routing; `src/app/sessions.rs` picker target switch and removal handling; `src/app.rs`/`src/session/playback.rs`/`src/ui.rs` accessors, pause and frame deadline handling; tests in `src/app/lifecycle_tests.rs` and `src/app/managed.rs`, updated default expectations in retention/monitoring/workspace tests; docs in `docs/SESSION-IMPORT.md`, `README.md` and `MAP.md`. Gate: fmt check exit 0; strict Clippy exit 0; `cargo test --all-targets` exit 0 (lib 352 passed / 0 failed / 11 ignored, main 4, duration_terminal 1); release build exit 0; all eight `bench --dump` hashes match `tasks/archive/l4-1a-baseline/dump-baseline.sha256`; evidence in `tasks/archive/l4-2b-final/`.
- Left over: physical interactive acceptance was not performed by the agent; checklist is documented in `docs/SESSION-IMPORT.md#physical-acceptance-for-independent-session-lifecycle`. Concurrent managed launches and multiple retained recordings currently have no separate UI entry points (one `--gev` CLI launch and one loaded recording); those paths are covered by focused regression tests. Known Linux evaluator PTY flakes were not rechecked on this Windows host. Decisions: explicit managed launch selects its waiting record as default; active live replacement includes Waiting/Following/Draining and picks the newest active live, else newest remaining record; retained recorded sessions are inserted via library/test fixtures only today.
- Binary size: before L4.2a final `gevh.exe` 2,804,224 → 2,806,784 (+2,560); `bench.exe` 1,679,360 → 1,679,872 (+512); `inspect.exe` 502,784 → 502,784 (unchanged). Measured with `cargo build --release` on Windows; baseline `tasks/archive/l4-2a-final/sizes.txt`.

## Requirements

- [x] Separate default selection from session registration and monitoring; first real session may replace demo; subsequent discoveries keep an existing valid real-session default.
  - Where: `src/app/workspace.rs` (`DefaultPolicy`, `insert_session`, `prefer_real_default`, `start_waiting`), `src/app/managed.rs`.
  - Evidence: `app::lifecycle_tests::default_replaces_demo_once_and_stays_stable_across_concurrent_registrations`, updated `retention_tests` and `monitoring_tests` passed; full lib 352 passed.
- [x] New Session views inherit the focused Session binding where applicable, otherwise the default.
  - Where: `src/app.rs` (`inspection_session_in`), `src/app/tabs.rs`/`panes.rs` unchanged policy.
  - Evidence: `app::monitoring_tests::new_views_follow_focused_binding_or_default_and_default_removal_is_deterministic` passed.
- [x] Removing the default selects a deterministic replacement preferring active live sessions over retained history; removing the final session restores demo in the configured mode; removed references stay unavailable.
  - Where: `src/app/workspace.rs` (`remove_session`, `replacement_default`), `src/app/sessions.rs` (`remove_session_record`).
  - Evidence: `app::lifecycle_tests::default_replacement_prefers_active_live_over_retained_history`, `removing_the_final_session_restores_demo_in_configured_mode`, existing removal tests passed.
- [x] Remove single-launch restrictions in `launch_gev`/`attach_gev`; each managed launch owns a waiting record, terminal association and lifecycle.
  - Where: `src/app/managed.rs` (`launch_gev`, `attach_gev`), `src/app/workspace.rs` (`start_waiting`).
  - Evidence: `app::managed::tests::two_concurrent_managed_launches_register_out_of_order_and_preserve_identity` passed.
- [x] Never transform an unrelated existing session into a waiting record; associate registration with the correct waiting launch; preserve waiting-session identity; resolve failed launches independently; coexist with ordinary discovery; preserve canonical-path dedup; isolated completion/termination/removal.
  - Where: `src/app/workspace.rs` (`start_waiting`, `register_live` in-place adopt, `record_registration_error`), `src/app/managed.rs` (`attach_gev`, `scan`).
  - Evidence: `two_concurrent...preserve_identity`, `independent_launch_failure_and_termination`, `ordinary_discovery_coexists_with_managed_launch`, existing `duplicate_registration_does_not_create_duplicate_readers_or_records`, `ordinary_discovery_keeps_unrelated_waiting_launch_record` passed.
- [x] No resumed-session reattachment.
  - Where: no reattachment code added; waiting records attach only to their own shell's new recording.
  - Evidence: source review and full suite.
- [x] Playback operations target the intended recorded session; picker selection of another recorded session makes its transport active; one active transport; switching pauses previous preserving position; live discovery/inspection never redirects playback; independent inspection state and pins preserved.
  - Where: `src/app/workspace.rs` (`select_playback_session`, `switch_playback`), `src/session/playback.rs` (`pause`), `src/app/sessions.rs` (`choose_session`, `select_playback_target`), `src/ui.rs` frame deadline combination.
  - Evidence: `app::lifecycle_tests::picker_switches_recorded_playback_target_without_resetting_previous_position`, `concurrent_live_monitoring_and_inspection_do_not_redirect_playback` passed; existing playback suite passed.
- [x] Audit restart, seek, timeline, wakeup and playback status resolution.
  - Where: `src/app/playback.rs` target resolution via `playback_id`, `src/app.rs` `next_wakeup`/status via active target, `src/ui.rs` timeline and detail deadline merge.
  - Evidence: picker lifecycle test asserts seek, timeline render, wakeup `None`/`Some`, status `playing`/`recorded`, restart at EOF; full suite passed.
- [x] Add focused regression tests for stable default, deterministic replacement, two concurrent managed launches, out-of-order registration, independent failure/termination, ordinary discovery alongside managed launches, playback targeting across multiple retained recordings, concurrent live monitoring during playback.
  - Where: `src/app/lifecycle_tests.rs` (5 tests), `src/app/managed.rs` tests (3 new managed-launch tests).
  - Evidence: targeted `cargo test --lib app::lifecycle_tests` 5 passed; `cargo test --lib app::managed` 9 passed (4 ignored); full `cargo test --all-targets` exit 0.
- [x] Run targeted intermediate checks and one final verification gate.
  - Where: `tasks/archive/l4-2b-final/` (`fmt.log`, `clippy.log`, `test.log`, `build.log`, `dump-final.sha256`, `sizes.txt`, `test-inventory.txt`, dump files).
  - Evidence: fmt exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `cargo test --all-targets` exit 0; release build exit 0; all eight dump hashes byte-identical to baseline.
- [x] Provide a physical acceptance checklist.
  - Where: `docs/SESSION-IMPORT.md#physical-acceptance-for-independent-session-lifecycle` (5 steps covering default stability, removal/demo mode, managed launch plus ordinary discovery, playback coexistence, multi-recording test note).
  - Evidence: documented; agent did not perform manual interactive run.
- [x] Update MAP.md only if architectural relationships change; update docs/task record; archive task file; commit and push; stop at awaiting evaluation.
  - Where: `MAP.md`, `README.md`, `docs/SESSION-IMPORT.md`, task record archived under `tasks/archive/`.
  - Evidence: feature commit `d04b13c` pushed to `origin/l4-2a-concurrent-monitoring` (`492edf0..d04b13c`); `git ls-remote` confirmed `d04b13c588ff23638adc559e5f9cdffacf8cd17c refs/heads/l4-2a-concurrent-monitoring`; stop at awaiting evaluation.

## Original prompt (verbatim)

# L4.2b — Independent Session Lifecycle

Continue from the completed L4.2a revision on `l4-2a-concurrent-monitoring`.

L4.2a is provisionally accepted. Physical testing confirms concurrent gev discovery.

Follow AGENTS.md. Read the L4.2a task record, particularly the remaining single-session assumptions.

## 1. Default inspection policy

Separate default selection from session registration and monitoring.

- The first real session may replace the demo as the default.
- Subsequent discoveries must not automatically change an existing valid real-session default.
- New Session views inherit the focused Session view's binding where applicable; otherwise use the default.
- Removing the default selects a deterministic replacement, preferring active live sessions over retained history.
- Removing the final session restores the demo using the configured application mode.
- Existing views and pins referencing removed sessions remain unavailable.

Do not introduce another global selection mechanism.

## 2. Independent managed launches

Remove the remaining single-launch restrictions in `launch_gev` and `attach_gev`.

Each managed launch must have its own waiting record, terminal association and lifecycle.

- Never transform an unrelated existing session into a waiting record.
- Associate registration with the correct waiting launch.
- Preserve waiting-session identity where practical.
- Resolve failed launches independently.
- Allow ordinary discovery and managed launches to coexist.
- Preserve canonical-path deduplication.
- Completing, terminating or removing one session must not affect another.

Do not implement resumed-session reattachment yet.

## 3. Playback targeting

Resolve remaining current/default-session assumptions in playback controls.

- Playback operations must target the intended recorded session.
- Selecting another recorded session through the picker makes its playback controls accessible.
- Retain one active playback transport at a time.
- Explicitly switching playback targets pauses the previous transport without resetting its position.
- Live discovery and inspection must not silently redirect playback.
- Preserve independent inspection state and session-qualified pins.

Audit restart, seek, timeline, wakeup and playback status resolution.

## 4. Verification

Add focused regression tests covering:

- Stable default across concurrent registrations.
- Deterministic default replacement after removal.
- Two concurrent managed launches.
- Out-of-order registration of waiting launches.
- Independent launch failure and termination.
- Ordinary discovery alongside managed launches.
- Playback targeting across multiple retained recordings.
- Concurrent live monitoring during recorded playback.

Run targeted intermediate checks and one final verification gate.

Provide a physical acceptance checklist.

Follow the existing task recording, commit and archival protocol.

Do not read or modify PLAN.md.

Update MAP.md only if architectural relationships change.

Commit and push. Stop at awaiting evaluation.

Out of scope: automatic session tabs, session metadata presentation, live Codex integration, simultaneous recorded playback, IPC, multi-window support, terminal recording and native gev integration.
