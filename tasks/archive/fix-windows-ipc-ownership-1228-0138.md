Agent: Pi
Start time: 2026-12-28T01:38:48+08:00
End time: 2026-12-28T01:54:21+08:00

- Outcome: Windows IPC objects now explicitly created with the current user SID as owner; implementation committed and pushed as `9b59cf0`; local verification complete; CI verification remains pending under owner monitoring.

## Requirements checklist

- [x] Confirm the ownership rejection from the CI error output, including the new terminal new/kill tests.
- [x] Fix Windows IPC object ownership by explicitly setting the current user's SID as owner when creating objects.
- [x] Do not accept the Administrators group or weaken ownership checks.
- [x] Verify locally that ownership checks pass and ownership-related tests work, including new/kill tests.
- [ ] CI verification of the ownership fix (owner instruction: do not dispatch, watch or poll CI; owner will monitor and provide results).
- [x] List locally observed remaining Windows failures with their causes; CI remaining failures await owner-provided results.
- [x] Stop after CP2; do not merge.

## What changed

- `src/ipc/transport/windows.rs`: private SDDL now includes an explicit
  owner `O:<current-user-SID>` alongside the protected single-user DACL
  `D:P(A;;GA;;;<current-user-SID>)`. Named pipes use that descriptor.
  Added Windows creation helpers for directories (single and recursive) and
  new files using the same explicit owner/DACL descriptor. Ownership and
  DACL verification checks remain unchanged and still require exact
  current-user SID equality.
- `src/ipc/transport/mod.rs`, `src/ipc/mod.rs`: expose the Windows-owned
  creation helpers crate-internally.
- `src/temp.rs`, `src/ipc/discovery.rs`, `src/ipc/server.rs`: runtime roots,
  artifact directories, marker/lock files and descriptor temporary files are
  created through the explicit-owner helpers on Windows. Unix creation and
  mode/permission paths are unchanged.
- `src/ipc/tests.rs`, `src/app/ipc_integration_tests.rs`, `src/temp.rs`
  tests: test-owned runtime roots/artifacts use the same explicit-owner
  helpers on Windows, preserving the ownership validation in tests.
- `src/ipc/server.rs`, `src/ipc/tests.rs`: moved the startup-failure test
  injection from a process-global flag to the per-server test tracker (from
  CP1), so concurrent IPC tests cannot consume another test's injected
  failure.
- `src/ipc/transport/windows.rs` tests: extended wrong-SID checks to include
  `BUILTIN\Administrators` (`S-1-5-32-544`) and added a directory/file
  explicit-owner verification test.

## How

Baseline confirmation from dispatched CP1 run `52144329920` on Windows x64
(`bd0fe96`): 1153 passed, 41 failed, 27 ignored. The CI output contains:

- 34 direct `Io(Custom { kind: PermissionDenied, error: "path is not owned by the current user" })`
  failures plus 1 `named pipe is not owned by the current user` in the
  explicit-security pipe test.
- The new terminal new/kill tests are among them:
  `app::ipc_integration_tests::cli_terminal_new_and_kill_round_trip_with_external_recording`
  (`path is not owned by the current user`),
  `app::ipc_integration_tests::cli_terminal_new_rejects_multiple_instances_as_ambiguous`
  (`path is not owned by the current user`),
  `app::ipc_integration_tests::cli_terminal_new_without_instance_uses_no_instance_diagnostic`
  (downstream exit 7 vs expected 3 from discovery ownership rejection),
  `ipc::tests::new_and_kill_request_validation_and_error_codes_are_structured`
  (`path is not owned by the current user`), and
  `ipc::tests::new_and_kill_round_trip_and_old_wire_requests_get_unknown_operation`
  (`path is not owned by the current user`).

Root cause: elevated Windows tokens default new objects' owner to
`BUILTIN\Administrators`, while the checks compare against the token user SID.
The fix explicitly sets the owner SID to the current user on every IPC object
creation path rather than accepting the Administrators group or relaxing the
checks.

## Verification

- Local Windows checks on final code (Windows x64, non-elevated local account;
  explicit-owner creation is covered by the new unit test because the elevated
  runner condition itself cannot be reproduced locally):
  - `cargo test --locked --all-targets --no-run`: all targets compiled.
  - `cargo test --locked --lib ipc::transport::windows::tests`: 2 passed.
    Includes explicit directory/file owner verification and rejection of
    `S-1-5-18` and `BUILTIN\Administrators` (`S-1-5-32-544`) for pipes.
  - `cargo test --locked --lib ipc::tests`: 26 passed, 2 ignored, 0 failed,
    including both new/kill tests and startup-failure rollback.
  - `cargo test --locked --lib temp::tests`: 6 passed, 0 failed.
  - `cargo test --locked --lib app::ipc_integration_tests -- --test-threads=1`:
    15 passed, 0 failed.
  - `cargo test --locked --lib app::ipc_integration_tests` in parallel:
    14 passed, 1 failed on repeated runs
    (`concurrent_cli_capture_saturation_reports_accurate_failures_and_recovers`,
    exit 6 stale/unknown instance during saturation recovery); the test passes
    3/3 individually and in the serial suite.
  - Full local `cargo test --locked --lib`: 1193 passed, 2 failed, 27
    ignored. The two failures were shell/PTY timing tests unrelated to IPC
    ownership: `app::terminal_recording_tests::recording_settings_apply_immediately_to_active_and_detached_terminals`
    (shell prompt/output timing) and
    `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`
    (PTY interrupt/output timing). No ownership errors occurred.
- Commit/push: implementation and initial record committed/pushed together as
  `9b59cf01d5e548e432c4394b169d47d1489ca947`; before the owner instruction
  change a push CI run (`52147471938`) and dispatched run (`52147476341`) were
  created for that revision. Per the later owner instruction, neither was
  watched or polled; CI results will be supplied by the owner.

## Remaining Windows failures and causes (local evidence)

- `app::ipc_integration_tests::concurrent_cli_capture_saturation_reports_accurate_failures_and_recovers`
  under parallel local test load: exit 6 stale/unknown instance during
  saturation recovery; passes serially and individually. Suspected
  concurrency/saturation timing interaction in existing IPC discovery/CLI
  behavior, not ownership; needs CI confirmation.
- Shell/PTY timing failures in the full local parallel run:
  `recording_settings_apply_immediately_to_active_and_detached_terminals`
  and `shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`.
  These are existing local shell-behavior/timing differences, not ownership.
- CI Windows remaining failures (after ownership removal) are unknown until
  owner-provided CI results.

## Left over

- Owner-monitored CI results for revision `9b59cf0` are needed to confirm the
  elevated Windows runner no longer emits ownership rejections and to classify
  any remaining CI Windows failures.
- No merge into feature branch.

## Original prompt
