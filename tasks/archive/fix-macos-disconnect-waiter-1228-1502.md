Agent: Pi
Start time: 2026-12-28T15:02:41+08:00
End time: 2026-12-28T15:11:03+08:00

- Outcome: The failure was a test synchronization race, not a Darwin disconnect-detection product race. The test dropped the raw client and then slept a fixed 80 ms before responding, assuming the connection worker had already polled peer status. On a loaded macOS x64 runner the worker could be delayed past 80 ms, so `respond` saw the waiter still active and returned `Delivered`. The test now waits for a test-only per-server counter proving the worker actually observed `PeerStatus::Closed` before responding; assertions are unchanged and `Delivered` is still rejected. Committed and pushed once without watching or polling CI.

## Requirements checklist

- [x] Investigate the macOS x64 failure in `ipc::tests::response_for_disconnected_waiter_is_discarded_without_blocking_dispatcher` (`src/ipc/tests.rs:1604`, outcome `Delivered`).
- [x] Determine whether disconnect detection has a product race on Darwin or the test does not wait for disconnection to be observed.
- [x] Fix the cause without accepting `Delivered`.
- [x] Commit and push once; do not watch or poll CI.

## What changed

- `src/ipc/server.rs`: added test-only `ServerThreadTracker::disconnected_waiters` counter, `disconnected_waiters()`, and `record_disconnected_waiter()`. The wait loop records it only when `stream.peer_status()` returns `PeerStatus::Closed` and the queued operation is cancelled. Deadline/stop cancellation does not increment it.
- `src/ipc/tests.rs`: `response_for_disconnected_waiter_is_discarded_without_blocking_dispatcher` now waits via `wait_for_ipc_state` until `server_threads.disconnected_waiters() >= 1` instead of sleeping 80 ms. Added diagnostics for active connections, recorded disconnects, cancellation, and deadline expiry, plus the observed wait duration in the outcome assertion. The accepted outcomes remain `Cancelled | Disconnected`, the 200 ms non-blocking assertion is unchanged, and `Delivered` is still rejected.

## How

- Evidence and diagnosis:
  - Owner-provided macOS x64 failure: `response_for_disconnected_waiter_is_discarded_without_blocking_dispatcher` panicked at `src/ipc/tests.rs:1604` with `unexpected respond outcome for disconnected waiter: Delivered`, 1198 passed / 1 failed / 28 ignored.
  - `PendingOperation::respond` returns `Cancelled` if the cancelled flag is set, `Expired` at deadline, `Busy` if no permit/channel full, `Disconnected` if the worker's reply receiver is gone, and `Delivered` only when the waiter is still active and the response was enqueued. Thus `Delivered` means the connection worker had not yet observed the closed peer or hit its deadline when `respond` ran.
  - When the raw client `Arc<dyn LocalStream>` is dropped, its Unix socket fd closes and the server's peer-status check becomes `Closed`; the worker sets `cancelled` before returning/dropping the receiver. The wait loop polls every `WAIT_POLL_INTERVAL = 10 ms`. There is no Darwin-specific disconnect-detection race in this path; prior macOS runs passed this test, the failure was intermittent under full-suite load, and the code path is host-independent.
  - The test's fixed 80 ms sleep was the flaw: under heavy parallel macOS x64 suite scheduling, the worker could be descheduled before its next peer-status poll (including between queueing the request and entering the wait loop). Waiting for the explicit observed-disconnect counter removes that timing assumption. Because the counter increments only on the `Closed` branch (not on deadline/stop), a real detection failure cannot be masked by the connection deadline expiring.
- Baseline evidence: the test passed 20/20 isolated runs on the local Windows host before the change, consistent with a load-sensitive race; macOS runtime is unavailable locally, so the owner-provided macOS x64 failure is the direct baseline. The structural outcome analysis above isolates the only reachable `Delivered` path.

## Verification

- Targeted isolated after fix: `ipc::tests::response_for_disconnected_waiter_is_discarded_without_blocking_dispatcher` passed 30/30 consecutive runs.
- `cargo test --locked --lib ipc::tests`: 26 passed, 0 failed, 2 ignored.
- Repeated full suite after fix (`cargo test --locked --all-targets`):
  - Run 1: lib `1196 passed; 0 failed; 27 ignored` (94.19s); `gevh` bin 11 passed; `duration_terminal` 1 passed.
  - Run 2: lib `1196 passed; 0 failed; 27 ignored` (88.43s); `gevh` bin 11 passed; `duration_terminal` 1 passed.
- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (25 pre-existing dead-code warnings only).
- `rustfmt --edition 2021 --check src/ipc/server.rs`: clean. `src/ipc/tests.rs` has only pre-existing formatting diffs at lines 109 and 1225 outside the changed region.
- `git diff --check`: clean. No CI dispatch, watch, or polling performed.

## Left over

- Owner-monitored macOS x64 CI confirmation remains. No product code behavior changed.
- Pre-existing untracked `bash.exe.stackdump` (timestamp 2026-12-28T14:42:28+08:00, before this task) was left untouched.

## Original prompt
