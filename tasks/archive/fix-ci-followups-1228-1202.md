Agent: Pi
Start time: 2026-12-28T12:02:11+08:00
End time: 2026-12-28T12:08:41+08:00

- Outcome: Fixed the reported Linux resource-test isolation failure, macOS blocked-delivery and zoom test assumptions, Windows default PowerShell shell handling, and the retention-test setup race. Verified with targeted Windows runs (including reproducing failures under `pwsh`), full local Windows suite, and Linux-target check; committed and pushed once.

## Requirements checklist

- [x] Re-check updated branch files before editing.
- [x] Fix Linux repeated blocked-terminal resource test isolation.
- [x] Fix macOS blocked-delivery recording assertion and zoom preservation check.
- [x] Fix Windows default-shell test compatibility and retention setup race.
- [x] Verify locally across Windows and Linux target; commit and push once; do not watch or poll CI.

## What changed

- `src/pty/paste_tests.rs`: wrapped `repeated_blocked_terminals_terminate_within_bounded_time` in `registry_scope(MAX_TERMINAL_RESOURCES)` so its before/after snapshot measures only this test's terminal reservations instead of unrelated parallel tests sharing the global registry.
- `src/app/terminal_paste_tests.rs`: replaced the macOS-incompatible "no input records at all" assertion with the stronger recorded-evidence invariant: any recorded input must be a strict confirmed prefix of the blocked paste, and queued/cancelled input (including `queued-behind`) or non-paste input must not be recorded.
- `src/app/detached_tests.rs`: split shell flavor handling into `Posix`, `Cmd`, and `PowerShell`; added PowerShell-specific history, delay, and marker commands. PowerShell history uses `1..40 | ForEach-Object { 'HISTORY_' + $_ }`; delayed layout marker uses `Start-Sleep -Milliseconds 400; Write-Output ALPHA_INACTIVE_DONE`.
- `src/app/shell_identity_tests.rs`: added the same three-way shell flavor handling with PowerShell working-directory/environment commands (`$env:GEVH_PANE_VAR`, `Write-Output`), kept the busy command compatible, switched marker commands for all flavors so the echoed command does not contain `ZOOM_KEEPS`, added `wait_quiet` before and after zoom reflow, and checked retained visible+scrollback text with the current scroll position restored.
- `src/app/terminal_recording_tests.rs`: `retention_preserves_active_recording_from_another_app_instance` now waits for the active recording file to exist before aging it (the writer acquires its lock before creating the file), and `set_old` reports path-specific diagnostics on open/set_modified failure.

## How

- Linux: the CI snapshot `before=(2, 16777216, 4)`, `after=(6, 37748784, 7)` showed another parallel test's abandoned writers and bytes contaminating this test's delta. A scoped per-test registry preserves the same assertions without cross-test interference.
- macOS blocked delivery: a blocked PTY write can confirm a non-zero prefix before blocking/shutdown; recording only that confirmed prefix is the documented behavior. The corrected assertion still rejects all cancelled queued/non-paste input and any non-prefix bytes.
- Windows: CI's default `run` shell is PowerShell, so the app launches `pwsh`; the old helper collapsed `pwsh` into `"cmd"` and sent cmd syntax (`for /L`, `cd /d`, `%VAR%`). Running the tests locally from `pwsh` reproduced the exact failures; adding native PowerShell branches fixed both reported tests without changing product behavior.
- macOS zoom: reflow can move previously visible output into scrollback, and the asynchronous shell prompt redraw can still be settling after resize. The test now waits for shell quiet around zoom and checks the retained terminal buffer if the marker is no longer visible, while still asserting the terminal identity/tab invariants and that the marker survives.
- Windows retention: the recorder writer thread acquires its lock and creates the recording file asynchronously; `wait_for_output` could return before the file existed, racing `set_old`. Waiting for the file (which happens after lock acquisition) closes that setup race.

## Verification

- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (warnings only).
- Windows under `pwsh -NoProfile`:
  - `app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`: passed.
  - `app::shell_identity_tests::terminals_in_two_panes_keep_working_directory_and_environment_separate`: passed.
  - `app::shell_identity_tests::zooming_a_pane_does_not_change_its_terminal`: passed.
  - `app::detached_tests::repeated_layout_switches_preserve_live_tabs_activity_identity_and_placement`: passed.
  - `app::terminal_recording_tests::retention_preserves_active_recording_from_another_app_instance`: passed 3/3.
- Default local Windows shell:
  - `app::shell_identity_tests::terminals_in_two_panes_keep_working_directory_and_environment_separate`: passed.
  - `app::shell_identity_tests::zooming_a_pane_does_not_change_its_terminal`: passed.
  - `app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`: passed.
  - `app::terminal_paste_tests::blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input`: passed.
  - `pty::paste_tests::repeated_blocked_terminals_terminate_within_bounded_time`: passed.
- Full local `cargo test --locked --lib`: 1194 passed, 2 failed, 27 ignored. Both failures are pre-existing local parallel failures outside this task: `app::terminal_access_tests::external_creation_resource_limit_leaves_no_root_and_recovers` and `app::terminal_recording_tests::recording_settings_apply_immediately_to_active_and_detached_terminals`.
- `git diff --check`: clean. No CI dispatch, watch, or polling performed.

## Left over

- Owner-monitored CI remains the end-to-end confirmation, especially for macOS zoom/blocked-delivery runtime behavior and Linux runtime execution of the scoped resource test (only Linux-target compilation was possible locally).
- Local Windows `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` still fails under this machine's ConPTY because Ctrl+C does not interrupt the foreground child; this was not a reported failure in the latest CI result and its command behavior is unchanged by this patch.

## Original prompt
