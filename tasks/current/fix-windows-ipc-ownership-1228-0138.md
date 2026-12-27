Agent: Pi
Start time: 2026-12-28T01:38:48+08:00
End time:

- Outcome:

## Requirements checklist

- [x] Confirm the ownership rejection from the CI error output, including the new terminal new/kill tests.
- [x] Fix Windows IPC object ownership by explicitly setting the current user's SID as owner when creating objects.
- [x] Do not accept the Administrators group or weaken ownership checks.
- [ ] Verify locally and on CI that ownership failures are gone.
- [ ] List any remaining Windows failures with their causes.
- [ ] Stop after CP2; do not merge.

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

- Local Windows checks:
  - `cargo test --locked --no-run` compiled all targets.
  - `cargo test --locked --lib ipc::transport::windows::tests`: 2 passed.
  - `cargo test --locked --lib ipc::tests`: 26 passed, 2 ignored, 0 failed.
  - `cargo test --locked --lib temp::tests`: 6 passed, 0 failed.
  - `cargo test --locked --lib app::ipc_integration_tests`: 14 passed,
    1 concurrent-saturation recovery failure on one local run; the test
    passed 3/3 individually immediately afterward.
  - Full local `cargo test --locked --lib`: 1193 passed, 2 failed, 27
    ignored. Remaining local failures were shell/timing tests unrelated to
    IPC ownership (`recording_settings_apply_immediately_to_active_and_detached_terminals`
    and `shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`).
    All IPC ownership-related and new/kill tests passed concurrently.
- CI pending after commit/push/dispatch.

## Left over

- Pending CI verification and remaining Windows failure classification.

## Original prompt
