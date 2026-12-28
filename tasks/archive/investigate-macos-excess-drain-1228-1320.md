Agent: Pi
Start time: 2026-12-28T13:32:23+08:00
End time: 2026-12-28T13:36:34+08:00

- Outcome: The listener does not stall on Darwin in this path. The exact `local IPC deadline exceeded` error comes from frame read/write deadline mapping after connect succeeds, not from the connect backlog-refusal retry path. The test had a scheduling race: fixed sleeps did not guarantee that the slow connection's slot was released (or that all excess clients were classified as excess) before the new connection was accepted, allowing the new request to be queued behind four silent excess drains (~800ms) and exceed its 500ms client deadline. Fixed the test with deterministic test-only server state waits and added timing/state diagnostics; timeouts and assertions were not weakened.

## Requirements checklist

- [x] Investigate whether the Darwin listener stalls on backlog refusals/retry path or whether the test deadline assumption is wrong.
- [x] Fix the supported cause without raising timeouts or weakening assertions; added timing diagnostics.
- [x] Verify locally as possible; commit and push once; do not watch or poll CI.

## What changed

- `src/ipc/server.rs` (test-only instrumentation):
  - `ServerThreadTracker` now tracks the count of connections classified as excess; `reject_excess_connection` records each one when the listener rejects it for a full connection slot.
  - Added `TerminalServer::active_connection_count()` under `cfg(test)` reading the existing `active_connections` slot counter.
  - No production behavior changes.
- `src/ipc/tests.rs`:
  - Added `wait_for_ipc_state` condition wait with timeout and diagnostic state output.
  - `excess_connection_drain_does_not_stall_listener_or_new_requests` now waits for: slow client accepted and occupying the slot (`active == 1`), all four excess clients accepted and classified excess while the slot is occupied (`excess >= 4`), and slow client close releasing the slot (`active == 0`) before issuing the new request. Removed the fixed 40ms/30ms sleeps.
  - Kept the 500ms client deadline and `< 350ms` served assertion unchanged. Request failure and elapsed diagnostics now include request elapsed time, setup wait durations, active/excess connection counts, and the underlying error.

## How

- `local IPC deadline exceeded` is produced only by `ClientError::map_frame_error(FrameError::Deadline)` from `protocol::write_frame`/`read_frame` after a successful connect. A Darwin full-backlog refusal takes `connect_stream`'s annotated retry path and returns `Unix IPC connect ...` context instead. The listener backlog is 128 and the test uses only five clients, so full-backlog saturation is not reached here.
- The listener loop only performs nonblocking accept/poll(20ms), lock-free slot acquisition, and nonblocking `try_send` into the bounded reject queue; it has no Darwin-specific blocking path.
- Race mechanism in the test:
  - If the new connection is accepted before the slow connection's worker observes peer close and releases the slot, it is classified as excess and queued behind four silent excess connections.
  - `handle_excess_connection` sends the busy response and then drains up to one frame using `EXCESS_CONNECTION_DRAIN_TIMEOUT = 200ms` per connection. Four silent excess clients ahead in the single reject worker can delay the new connection's response up to ~800ms, longer than the new request's 500ms client deadline, producing the exact `local IPC deadline exceeded` panic.
  - If an excess client is still unaccepted when the slow slot frees, it could instead acquire the slot and hold it silently. The deterministic waits close both windows.
- macOS runtime is unavailable locally, so timing/state diagnostics are included in setup and request failure messages for any remaining Darwin-specific issue.

## Verification

- `ipc::tests::excess_connection_drain_does_not_stall_listener_or_new_requests`: passed 21 consecutive isolated runs plus a final run after message formatting cleanup.
- `ipc::tests`: 26 passed, 2 ignored.
- `app::ipc_integration_tests -- --test-threads=1`: 15 passed.
- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (pre-existing dead-code warnings only).
- `rustfmt --edition 2021 --check src/ipc/server.rs`: clean; `src/ipc/tests.rs` retains only its pre-existing rustfmt diffs at lines 109 and 1221 outside the changed areas.
- `git diff --check`: clean. No CI dispatch, watch, or polling performed.

## Left over

- Owner-monitored macOS CI confirmation remains; if the failure recurs, the new diagnostics will report setup wait timings, active/excess counts, and the exact underlying error.

## Original prompt
