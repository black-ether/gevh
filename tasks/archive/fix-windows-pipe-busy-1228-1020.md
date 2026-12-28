Agent: Pi
Start time: 2026-12-28T10:20:13+08:00
End time: 2026-12-28T10:23:16+08:00

- Outcome: Located error 231 in Windows named-pipe replacement (`CreateNamedPipeW` returns ERROR_PIPE_BUSY when all configured instances are occupied), made replacement retry while keeping the accepted instance and honoring stop, corrected pipe-instance capacity accounting, and added a focused transport regression test. Local tests and Linux cross-check pass; committed and pushed once.

## Requirements checklist

- [x] Find where Windows accept error 231 ("All pipe instances are busy") arises.
- [x] Make the listener recover from it without weakening connection limits or the test.
- [x] Add a focused regression test if possible.
- [x] Verify locally and commit and push once; do not watch or poll CI.
- [x] Stop after this task.

## What changed

- `src/ipc/transport/windows.rs`: `Acceptor::replace_listening` now retries when `create_pipe_instance` returns ERROR_PIPE_BUSY (231), sleeping 1ms between attempts and checking the stop flag, instead of returning the error and causing `listener_loop` to stop. The accepted pipe handle remains open while waiting so the endpoint does not disappear; stop while waiting disconnects/closes the accepted instance and returns `Ok(None)`. Added test-only busy-retry counter.
- `src/ipc/server.rs`: raised Windows pipe-instance capacity from `max_connections + excess_queue + 2` to `+ 3`. Connection limits (`max_connections`, worker/reject/request/response bounds) are unchanged; the extra slot accounts for the accepted instance held during replacement plus the reject worker already draining one excess stream. Exact worst-case concurrent server handles: active connections + reject queue + reject worker + accepted handle + replacement listener.
- `src/ipc/transport/windows.rs` tests: added `pipe_busy_during_listener_replacement_recovers`, which fills both configured instances, forces a replacement attempt to hit ERROR_PIPE_BUSY, releases one instance, and verifies recovery and a connectable replacement listener.

## How

Error 231 (`ERROR_PIPE_BUSY`, "All pipe instances are busy.") was originating in `Acceptor::replace_listening` -> `create_pipe_instance` -> `CreateNamedPipeW` while the listener held a newly connected pipe handle. There are two contributing causes:
- The server's `max_pipe_instances` calculation undercounted allowed concurrent server-side handles by one: with `max_connections=4` and excess queue 8, up to 4 active + 8 queued excess + 1 excess in the reject worker + 1 accepted handle + 1 replacement listener = 15 handles can coexist, while the old formula allowed 14. The pipe capacity now accounts for all of them without changing connection limits.
- If all instances are still momentarily busy (including any external/short-term saturation), the listener previously returned the error and `listener_loop` permanently stopped accepting, so later clients saw the endpoint as a stale/unknown instance. Replacement now waits/retries on ERROR_PIPE_BUSY while holding the accepted handle open, then resumes normally.

## Verification

- `cargo test --locked --lib ipc::transport::windows::tests::pipe_busy_during_listener_replacement_recovers -- --test-threads=1`: passed, and the test asserted that transient ERROR_PIPE_BUSY was actually encountered.
- `cargo test --locked --lib ipc::transport::windows::tests -- --test-threads=1`: 3 passed (includes existing ownership/DACL policy tests).
- `cargo test --locked --lib app::ipc_integration_tests -- --test-threads=1`: 15 passed, including `concurrent_cli_capture_saturation_reports_accurate_failures_and_recovers` (connection saturation/limits still exercised).
- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (warnings only), Linux target unaffected.
- `rustfmt --edition 2021 --check src/ipc/transport/windows.rs src/ipc/server.rs`: clean; `git diff --check`: clean.
- No CI dispatch, watch, or polling performed.

## Left over

- Next owner-monitored Windows CI run remains the end-to-end confirmation under full parallel test load; no known remaining failure in `concurrent_cli_capture_saturation_reports_accurate_failures_and_recovers`.

## Original prompt
