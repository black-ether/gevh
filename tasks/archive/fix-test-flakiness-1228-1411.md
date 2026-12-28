Agent: Pi
Start time: 2026-12-28T14:11:14+08:00
End time: 2026-12-28T14:39:24+08:00

- Outcome: Audited and fixed the shared-state and synchronization races behind the flaky tests as a class. No product bug was found. Root causes were: tests sharing the production process-wide terminal and live-worker registries (exhausting the 32-resource cap under parallel load); asynchronous recording-writer artifact creation and asynchronous input delivery racing assertions and drops; a test-only `wait_until_writer_finished` signal observed before the writer thread dropped its companion lock; and a wait for one live reader ending before asserting that all readers had drained. Assertions and production behavior were not weakened; no suite serialization or new sleeps were added.

## Requirements checklist

- [x] Audit test flakiness as a class for shared process-wide state and timing assumptions, starting with `external_creation_resource_limit_leaves_no_root_and_recovers` (Windows) and `shutdown_timeout_preserves_queued_event_and_never_commits_complete` (macOS ARM64).
- [x] Run the suite repeatedly locally to reproduce.
- [x] Isolate tests where interference is the cause; report any real product bugs separately.
- [x] Do not weaken assertions or serialize the whole suite.
- [x] Commit and push once; do not watch or poll CI.

## What changed

- `src/pty/delivery.rs`: under `cfg(test)`, each test thread now gets its own default `WorkerRegistry` with the production limit instead of sharing `GLOBAL_WORKERS`; explicit `registry_scope` overrides still work. Production still uses the process-wide `GLOBAL_WORKERS`.
- `src/session/live.rs`: same per-test-thread default `LiveWorkerRegistry` isolation under `cfg(test)`; production still uses `GLOBAL_LIVE_WORKERS`.
- `src/pty/recording.rs`:
  - Added test-only `wait_for_recording_artifacts` to wait until live recorders have created both their recording file and companion lock before directory-entry baselines are captured.
  - Added a test helper to wait for companion-lock removal before asserting the lock is gone after writer completion.
- `src/app/terminal_access_tests.rs` and `src/app/ipc_integration_tests.rs`: wait for existing live terminal recording artifacts before taking directory-entry baselines for spawn-failure/resource-limit cleanup assertions.
- `src/app/notepad_paste_tests.rs`, `src/app/terminal_paste_tests.rs`, `src/app/terminal_recording_tests.rs`, `src/pty.rs`: wait for accepted asynchronous input delivery to become idle before dropping/terminating a terminal or asserting recorded input (including shared helpers `paste_and_wait` and `run_marker`, and the real-PTY recording test).
- `src/app/retention_tests.rs`: wait for both that the first reader ended and `live_reader_count() == 0` before asserting no readers remain.

## How

- Reproduced locally on Windows with repeated full-suite runs and targeted isolated runs, and inspected the finished CI logs for run 52232920464 at HEAD `5e77dfb`.
- CI evidence at `5e77dfb`:
  - Windows `external_creation_resource_limit_leaves_no_root_and_recovers` failed at `src/app/terminal_access_tests.rs:1171` with recordings entry count 2 vs 1. The live first terminal's recording writer thread asynchronously creates its `.jsonl` and `.jsonl.lock` files after `create_terminal` returns, so the baseline count was captured mid-creation. The resource-limit rejection itself worked correctly.
  - macOS ARM64 `shutdown_timeout_preserves_queued_event_and_never_commits_complete` failed at `src/pty/recording.rs:2387` because `lock_path` still existed after `wait_until_writer_finished`. `terminal_end_cleanup` sets `state.writer_finished = true` and wakes the handle before returning to `writer_main`, where the local `RecordingLock` is dropped/unlinked. The lock was still held and removed immediately afterward; the test's wait signal only covered the state flag, not lock cleanup. No product bug: production finalization joins the writer thread, and retention probes safely see the held lock until removal.
- Locally reproduced additional instances of the same classes:
  - `external_creation_validates_and_leaves_nothing_on_spawn_failure` failed at its recordings count assertion for the same asynchronous recorder-file baseline race.
  - `layout_tests::terminal_names_stay_unique_and_preserved_across_layout_switches` restored terminals as `"bash unavailable"` because parallel tests shared the production 32-resource terminal registry and exhausted it. Test-only per-thread default registries remove cross-test cap interference without serializing tests.
  - `notepad_paste_tests::selector_deduplicates_shared_shell_and_routes_by_shell_id` read empty recorded inputs because the test dropped the app immediately after accepting a paste, racing async input delivery/recording writer against terminal finalization. Waiting for input idle first makes delivery deterministic; the same ordering assumption existed in other paste and recording assertions and was fixed there too.
  - `retention_tests::duplicate_registration_does_not_create_duplicate_readers_or_records` asserted zero live readers after waiting only for the first record's reader to end; the second reader's finish update could be processed on a later tick. Waiting for both facts removes the race.
- Local full-suite runs 3–5 initially hit the known Windows Cygwin console limit from orphaned `bash.exe --login -i` processes (`too many consoles in use, max 32`); cleaned only orphaned test processes and reran. This was environmental noise, not a test failure.

## Verification

- Isolated baseline: named Windows and macOS tests each passed 30/30 isolated runs before changes, confirming the failures were parallel-suite interference/races rather than deterministic defects.
- Targeted after changes:
  - `app::terminal_access_tests`: 14 passed.
  - `pty::recording::tests`: 29 passed, 1 ignored.
  - `app::notepad_paste_tests`: 8 passed.
  - `app::terminal_paste_tests`: 7 passed.
- Repeated full suite after final changes (`cargo test --locked --all-targets`):
  - Runs 9 and 10 clean: lib `1196 passed; 0 failed; 27 ignored` (~86s each); `gevh` bin `11 passed`; `duration_terminal` `1 passed`; bench/inspect `0 passed`.
  - Earlier post-fix run 8 passed all except the known pre-existing local Windows `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` ConPTY Ctrl+C issue, which is unchanged, not reported by CI, and unrelated to this task.
- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (pre-existing dead-code warnings only).
- `rustfmt --edition 2021 --check`: clean on the changed files except pre-existing formatting diffs in `src/app/terminal_paste_tests.rs` (line 176) and `src/app/notepad_paste_tests.rs` (lines 367, 417, 468) retained to avoid unrelated reformatting.
- `git diff --check`: clean. No CI dispatch, watch, or polling performed.

## Left over

- Owner-monitored CI confirmation on macOS/Windows remains. No real product bugs were identified or left unfixed; production behavior is unchanged.

## Original prompt
