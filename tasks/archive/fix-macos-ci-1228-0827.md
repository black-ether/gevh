Agent: Pi
Start time: 2026-12-28T08:27:41+08:00
End time: 2026-12-28T08:41:24+08:00

- Outcome: Added evidence-supported macOS fixes (Unix half-close handling, deterministic recording discovery, portable backlog-saturation test setup) plus targeted diagnostics for the remaining unconfirmed macOS EINVAL and timing failures; committed and pushed once; stopping without merging.

## Requirements checklist

- [x] Read latest finished macOS CI logs and Hana's analysis; start from actual macOS errors.
- [x] Fix causes supported by the evidence; add targeted diagnostics where evidence is insufficient instead of guessing.
- [x] Do not weaken or skip tests; keep Windows and Linux behavior intact.
- [x] Verify locally as far as the Windows environment allows.
- [x] Commit and push once at the end; do not dispatch, watch or poll CI.
- [x] Report what was fixed, what is unconfirmed, and what to check in the next run.
- [x] Stop after CP3; do not merge.

## What changed

- `src/ipc/transport/unix.rs`: `peer_status` no longer treats a POLLHUP-style
  event as a full close before checking whether the peer can still receive;
  read-side EOF is decided from `peer_can_receive()`. This preserves the
  documented half-close contract on Darwin. Added stage/endpoint diagnostics
  preserving `io::ErrorKind` for connect/read/write errors, including socket
  address metadata, connect errno sequence, timeout and buffer length.
- `src/ipc/transport/unix.rs`, `src/ipc/transport/mod.rs`: exposed the
  production `socket_address` builder to Unix tests so the stalled-listener
  setup cannot drift from production sockaddr layout on macOS.
- `src/ipc/tests.rs`: fixed the Unix stalled-listener test helper to use the
  production sockaddr builder, std nonblocking flags, platform errno values,
  and macOS backlog-refusal behavior; added diagnostics for unexpected
  errno/attempt/pending/endpoint.
- `src/ipc/discovery.rs`, `src/ipc/server.rs`: test-only diagnostics print
  underlying probe connect/write/read errors and listener accept errors that
  were previously discarded into opaque outcomes.
- `src/session/gev.rs`: sort discovered recording paths for deterministic
  duplicate-identity selection across filesystems (APFS readdir order
  exposed the catalog test failure).
- `src/app/shell_identity_tests.rs`, `src/app/terminal_paste_tests.rs`,
  `src/pty.rs`, `src/pty/resource_tests.rs`: added targeted failure output
  for the remaining macOS timing/behavior failures (zoom screen contents,
  recording-gap records, PtyTab drop phase timings, detached-reader snapshot
  and pre-drop reader state).

## How

Latest completed CI run examined: `52148345776` (`47ed3bc`, record-only
commit on top of implementation `9b59cf0`). Results: Linux x64 all passed;
Windows x64 1188 passed/7 failed (ownership failures gone, including new/kill);
macOS ARM64 1159 passed/40 failed; macOS x64 1159 passed/40 failed.

Evidence from the latest macOS logs:
- Direct IPC failures are `Io(Os { code: 22, InvalidInput })` on clients.
  Several failures are specifically inside `raw_read_response` after connect
  and write succeeded (for example `src/ipc/tests.rs:216`), so the evidence
  supports a read-path/stage problem more than a connect-only problem.
  Downstream discovery reports `transport unavailable while probing N
  candidate endpoint(s)`.
- The two stalled-listener tests fail at the test helper's nonblocking
  connect with errno 61 (`ECONNREFUSED`); inspection also found the helper
  used Linux `sockaddr_un` bytes and Linux `O_NONBLOCK`/errno constants on
  macOS.
- `half_closed_request_receives_response_after_delayed_dispatch` uses std
  `UnixStream::connect`, sends the framed request, shuts down its write side,
  then gets `UnexpectedEof`; `peer_status` treated POLLHUP as closed before
  checking that the peer could still receive.
- `catalog::tests::persistent_managed_legacy_and_configured_roots_discover_without_duplicates`
  missed the standalone path while retaining its duplicate identity; directory
  iteration order is filesystem-dependent.

Implemented above fixes and targeted diagnostics without relaxing ownership,
security, IPC, or test assertions. Unix transport EINVAL root cause remains
unconfirmed because no macOS host/target is available locally; diagnostics
now record the exact failing stage and errno/address details for the next run.

## Verification

- `cargo test --locked --all-targets --no-run`: compiled all local targets.
- `cargo test --locked --lib`: 1195 passed, 0 failed, 27 ignored on Windows.
- Targeted: `ipc::` 36 passed/2 ignored; catalog persistent test passed;
  shell zoom test passed; blocked paste and app-shutdown tests passed; pty
  non-reading termination test passed.
- `git diff --check`: clean.
- Unix-only changes (`src/ipc/transport/unix.rs`, Unix test helper) could not
  be typechecked/executed locally because only `x86_64-pc-windows-msvc` is
  installed; syntax was parsed with rustfmt, and shared changes were tested
  on Windows. They need CI/macOS/Linux compile confirmation.

## Left over

Unconfirmed / next-run checks:
- Confirm macOS compile of Unix transport/test changes.
- Check macOS failure output for `Unix IPC <stage> endpoint=...` to identify
  whether EINVAL comes from `set_read_timeout`, `write`, `read`, or connect
  polling; discovery probe failures should now print the underlying error.
- Confirm half-close test passes after `peer_status` change and stalled-listener
  tests either saturate correctly or print the exact unexpected errno/attempt.
- Confirm catalog duplicate-path test now deterministically retains the
  standalone path.
- For remaining non-IPC macOS failures, inspect new diagnostics: zoom screen,
  PtyTab drop phase timings, recording-gap records, and detached-reader
  pre-drop/after snapshot. Existing macOS failures were timing/behavior-shaped
  (shell zoom, paste termination/recording gap, detached reader reservation)
  and are not yet confirmed fixed.
- No CI dispatch, watch, or polling performed for CP3; next CI run is
  owner-monitored. Do not merge.

## Original prompt
follow Flowork.

 Proceed with CP3 (macOS) on ci/cross-platform. Start from the actual errors in the latest macOS CI logs and Hana's
 analysis; reading finished logs is fine. Fix the causes the evidence supports. Where it's insufficient, add targeted
 diagnostics rather than guessing. Do not weaken or skip tests, and keep Windows and Linux behavior intact. Commit and push
 once at the end; do not dispatch, watch or poll CI. Report what was fixed, what's unconfirmed, and what to check in the
 next run. Stop after CP3.