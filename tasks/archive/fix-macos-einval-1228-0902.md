Agent: Pi
Start time: 2026-12-28T09:02:39+08:00
End time: 2026-12-28T09:08:33+08:00

- Outcome: Used the new stage diagnostics from run `52196749862` to identify macOS `setsockopt` socket-timeout EINVAL and Darwin backlog `ECONNREFUSED`; replaced Unix socket-timeout I/O with nonblocking poll-deadline I/O and bounded fresh-socket retry for Darwin backlog refusals. Committed and pushed once; unrelated timing failures left for CP4.

## Requirements checklist

- [x] Read finished CI logs for e6b3e38 and use the Unix IPC stage diagnostics to identify the exact EINVAL cause.
- [x] Fix the identified macOS EINVAL cause; leave unrelated timing failures for CP4.
- [x] Do not weaken or skip tests; keep Windows and Linux behavior intact.
- [x] Verify locally as far as the Windows environment allows.
- [x] Commit and push once at the end; do not dispatch, watch or poll CI.
- [x] Report the evidence, the fix, and what remains unconfirmed.
- [x] Stop after CP3 follow-up; do not merge.

## What changed

- `src/ipc/transport/unix.rs`: removed all socket-level timeout setup
  (`set_read_timeout`/`set_write_timeout`) from Unix streams. Streams now stay
  nonblocking for their lifetime and `read`/`write` apply absolute deadlines
  with `poll` plus nonblocking retry loops. This removes the Darwin
  `setsockopt` EINVAL path entirely while preserving existing deadline error
  kinds and cancellation behavior.
- `src/ipc/transport/unix.rs`: connect now opens a fresh nonblocking socket
  per retry attempt and treats Darwin `ECONNREFUSED` (in addition to Linux
  `EAGAIN`) as a full-backlog retry until the absolute deadline. Existing
  connect/error diagnostics remain in place.

## How

Latest completed CI run: `52196749862` for revision `e6b3e38`
(https://github.com/black-ether/gevh/actions/runs/52196749862). macOS ARM64 and
x64 each reported 1161 passed/38 failed/28 ignored; latest logs were read from
the finished run.

EINVAL evidence from the new diagnostics:
- Dozens of IPC failures show the exact stage:
  `Unix IPC set_read_timeout endpoint=... timeout=299.809375ms len=154:
  Invalid argument (os error 22)` (also `1.998...s`, `499...ms`, etc.).
- A listener accept diagnostic shows the shared stream setup path itself:
  `Unix IPC stream setup ... nonblocking=false timeout=None: Invalid argument
  (os error 22)` (the diagnostic grouped `set_nonblocking(false)` and the two
  `None` timeout calls).
- The half-close test, which calls std `UnixStream::set_read_timeout` with an
  exact 2-second duration, passes on both macOS legs, while every failing
  application timeout carries fractional microseconds. Removing all socket
  timeout setup and keeping the stream nonblocking eliminates both EINVAL
  candidates.
- The discovery probe diagnostics show `set_read_timeout` failures on probe
  reads, explaining the downstream `transport unavailable while probing...`
  failures.
- A second supported transport-isolation finding:
  `client_connect_deadline_bounds_accept_backlog_saturation` reports
  `Unix IPC connect ... sun_len=80 sun_family=1 connect_errnos=[61]: Connection
  refused (os error 61)`, proving Darwin reports a full listen backlog as
  `ECONNREFUSED`. The discovery aggregate test consequently saw `stale: 3`
  instead of a deadline.

Fix: poll-driven nonblocking I/O avoids all socket timeout option calls; macOS
backlog refusal retries on a fresh socket until the caller's deadline, matching
Linux backlog retry semantics. No assertions, timeouts, or tests were weakened
or skipped. Timing failures remain for CP4.

## Verification

- `cargo test --locked --all-targets --no-run`: all local targets compiled.
- Unix-only change syntax-parsed with rustfmt; cannot compile/run Unix code
  locally because only `x86_64-pc-windows-msvc` is installed.
- `git diff --check`: clean.
- Read-only verification against finished CI run `52196749862`; no CI
  dispatch, watch, or polling was performed.

## Left over

- Next owner-monitored Linux/macOS CI run needs to confirm:
  - Unix transport compiles on Linux/macOS.
  - All `Unix IPC set_read_timeout` EINVAL failures are gone.
  - Backlog saturation produces a bounded timeout instead of immediate
    `ConnectionRefused`, and discovery aggregate returns Deadline rather than
    wrong stale classification.
  - Whether any residual non-timeout IPC failures remain after EINVAL removal.
- Unrelated timing/behavior failures left for CP4 (evidence from this run):
  zoom test shows `ZOOM_KEEPS` wrapped across screen rows; blocked-delivery
  records an 8,388,608-byte queue-saturation gap; `kill_wait` is ~1.5s in
  blocked paste; detached-reader fixture reports `reader_finished_before_drop=true`;
  `input_request_lost_response` measured 2.009s against a 2s bound; x64
  `bounded_lightweight...` timing; recording shutdown lock timing.

## Original prompt
