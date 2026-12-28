Agent: Pi
Start time: 2026-12-28T12:45:30+08:00
End time: 2026-12-28T12:49:32+08:00

- Outcome: Determined that cross-instance active-recording detection works and the failure was a test setup race: the test aged an active recording whose recorder still had startup output to flush, so the later write reset the file mtime to recent and retention reported `preserved_recent` before checking the companion lock. Fixed the test fixture to wait for controlled startup output to be flushed before aging the file, with all assertions preserved.

## Requirements checklist

- [x] Determine whether active-recording detection fails across app instances or the test sets up the wrong conditions.
- [x] Fix the cause without weakening assertions; added no speculative product changes because the cause was confirmed.
- [x] Verify locally, commit and push once; do not watch or poll CI.
- [x] Leave the Mac failure for the next task.

## What changed

- `src/app/terminal_recording_tests.rs`:
  - Added `recorded_output_text` to read only complete output records already flushed to an active recording.
  - Added `recorded_fixture_command` for a quiet-after-startup shell fixture (`cmd.exe /d /c "echo READY & ping -n 30 127.0.0.1 >nul"` on Windows; `/bin/sh -c "printf READY; exec sleep 30"` elsewhere).
  - Updated `retention_preserves_active_recording_from_another_app_instance` to spawn that fixture, wait for `READY` to appear in flushed output records, then age the file and trigger the first app's retention cleanup.
  - Preserved the `deleted == 0`, `preserved_active >= 1`, and file-exists assertions; also added an explicit `recording_end` `complete: true` assertion.

## How

- A temporary diagnostic probe with a deliberately delayed recorder writer (`writer_delay = 300ms`) reproduced the CI report exactly: after `set_old` the file age was ~11 days, but 500ms later it was ~33ms old, and the retention report was `preserved_active: 0, preserved_recent: 1, ignored: 3`. Re-aging the same stable file produced `preserved_active: 1, preserved_recent: 0, ignored: 3`, proving the companion lock is detected across app instances on Windows.
- The original test waited only for the recording file to exist and then aged it; the recorder writer was still flushing startup output or the shell later emitted startup output, updating the mtime. Retention checks mtime before checking the companion lock, so the file was classified as recent and `preserved_active` stayed zero.
- Waiting for a known output record to be flushed while the fixture produces no further output makes the aged file remain old, so the test genuinely exercises cross-instance active lock detection.

## Verification

- `app::terminal_recording_tests::retention_preserves_active_recording_from_another_app_instance`: passed 6 consecutive isolated runs on the final revision after the fixture argument cleanup; full `app::terminal_recording_tests` module passed 15/15.
- `pty::retention::tests`: passed 12/12, including `active_recorder_is_protected_even_when_file_is_old`, `active_recording_is_protected_across_instances_and_direct_locks`, and Windows lock/delete tests.
- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (pre-existing dead-code warnings only).
- `rustfmt --edition 2021 --check src/app/terminal_recording_tests.rs`: clean.
- `git diff --check`: clean. No CI dispatch, watch, or polling performed.

## Left over

- Owner-monitored CI remains end-to-end confirmation.
- The macOS failure was intentionally left for the next task.

## Original prompt
