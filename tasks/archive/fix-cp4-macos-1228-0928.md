Agent: Pi
Start time: 2026-12-28T09:28:58+08:00
End time: 2026-12-28T09:41:54+08:00

- Outcome: Inspected the finished macOS ARM64/x64 logs for a95305c (run 52200031741), separated the termination/blocked-delivery product bug from test-fixture assumptions, fixed the supported causes, and added targeted diagnostics/assertions for remaining Unix uncertainty. Committed and pushed once; no CI dispatch, watch, or polling.

## Requirements checklist

- [x] Read finished macOS ARM64 and x64 logs for a95305c (no dispatch/watch/poll).
- [x] Determine whether blocked-paste, termination, and detached-reader failures share a cause and whether it is a product bug or test assumption.
- [x] Fix what evidence supports without raising timeouts or weakening tests; add targeted diagnostics where evidence is insufficient.
- [x] Keep Windows and Linux behavior intact and verify locally as far as possible.
- [x] Commit and push once at the end.
- [x] Report findings and remaining failures, then stop.

## What changed

- `src/pty.rs`: replaced Unix `PtyTab::kill`'s ignored `ChildKiller::kill()` plus unbounded `wait()` with explicit SIGHUP -> 200ms grace -> SIGKILL escalation and bounded `try_wait` confirmation; added test diagnostics for slow/unconfirmed kill phases. Non-Unix kill/wait path unchanged.
- `src/pty/paste_tests.rs`, `src/app/terminal_paste_tests.rs`: Unix fixtures now run the terminal in raw/no-echo mode before signaling readiness (`stty raw -echo; printf READY; ...`) and wait for that marker; added assertions that blocked delivery is still in flight at 50ms rather than silently completed.
- `src/pty/resource_tests.rs`: removed the false non-Linux retention assumption for detached readers; now asserts exact release when the reader already finished before drop, and requires an active-at-drop reader to either complete/release or retain a single pending reservation.
- `src/app/shell_identity_tests.rs`: POSIX zoom test uses `printf 'ZOOM_%s\n' KEEPS` so the echoed command does not contain the marker and the short output survives narrow-pane reflow; Windows command unchanged.
- `src/ipc/tests.rs`: slow-worker test measures the deadline lower bound from slow-connection start (not client start after connection setup) and reports both elapsed values.

## How

Run `52200031741` for revision `a95305c` (https://github.com/black-ether/gevh/actions/runs/52200031741).

macOS ARM64 (4 failures): `zooming_a_pane_does_not_change_its_terminal`,
`blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input`,
`ipc::tests::slow_worker_does_not_starve_other_connections_beyond_deadline`,
`detached_reader_retains_reservation_until_descendant_exits`.

macOS x64 (7 failures): the same four plus
`application_shutdown_with_blocked_delivery_returns_promptly`,
`pty::paste_tests::interactive_control_keys_bypass_paste_validation`,
`pty::paste_tests::non_reading_child_does_not_block_enqueue_or_termination`,
`pty::paste_tests::repeated_blocked_terminals_terminate_within_bounded_time`.

Findings:
- Blocked-paste/termination failures share a product termination defect on Unix:
  drop prints `kill_wait=4.47..5.37s` (x64) or `1.38s` (ARM) while
  reader_wait/recorder_finalize stay microscopic. The time matches the
  remaining lifetime of the `sleep 5` fixture, so closing the tab waited for
  natural child exit. `PtyTab::kill` discarded `child.kill()` errors and then
  called unbounded `child.wait()`. Fix: explicit Unix SIGHUP with bounded
  grace, direct SIGKILL escalation, and bounded `try_wait` confirmation.
- ARM blocked-paste additionally reported a single `recording_gap` of
  `dropped_bytes=8388608` (`queue_saturation`, one event), exactly the 8 MiB
  input payload against the 2 MiB recorder queue. The fixture's canonical/echo
  terminal accepted the whole write instead of blocking, so the test was not
  actually exercising blocked delivery (and transient `in_flight` was caught
  only briefly). Raw/no-echo fixtures plus the 50ms in-flight assertion make
  the test genuine and prevent echo/input saturation.
- x64 `interactive_control_keys_bypass_paste_validation` recorded only
  Ctrl+C because the fixture's canonical terminal turned 0x03 into SIGINT,
  killing the `/bin/sh -c "sleep 5"` child before Esc/Enter were delivered.
  Raw mode disables signal generation, fixing the same fixture assumption.
- Detached-reader failures on both macOS architectures show
  `reader_finished_before_drop=true`, `before=(0,0,1)`, `after=(0,0,0)`,
  `termination=823µs/2ms`. Both macOS kernels end the master read at session
  leader exit even while a descendant holds the slave open, matching the
  previously verified Linux behavior. The non-Linux retention assertion was a
  false test assumption; the test now asserts exact release for a finished
  reader and enforces retention-or-clean-release for an active reader.
- Zoom failure was also a test assumption: the diagnostic screen shows the
  echoed `echo ZOOM` / `_KEEPS` wrapped across rows in the narrow split pane.
  `wait_for("ZOOM_KEEPS")` could match the echoed command rather than shell
  output. POSIX now waits for output generated by `printf 'ZOOM_%s\n' KEEPS`,
  whose echoed text differs and whose output is short enough not to wrap.
- Slow-worker failure measured 57.6ms against the 80ms lower bound, but the
  test started timing after slow-connection setup and client connect; that
  setup can consume part of the 150ms server deadline. The test now checks
  >=120ms since slow start (which includes the full server deadline) while
  keeping the <1s client-start upper bound and reporting both values.

## Verification

- `cargo test --locked --all-targets --no-run`: all local targets compile.
- Local Windows targeted tests passed: `app::terminal_paste_tests` (7),
  `pty::paste_tests` (13), `pty::resource_tests` (6),
  `ipc::tests::slow_worker_does_not_starve_other_connections_beyond_deadline`,
  `app::shell_identity_tests::zooming_a_pane_does_not_change_its_terminal`.
- Unix-only code was syntax-parsed with rustfmt; cannot compile or execute
  Unix targets locally because only `x86_64-pc-windows-msvc` is installed.
- `git diff --check`: clean.
- Read finished CI logs only; no dispatch, watch, or polling performed.

## Left over

- Unconfirmed until the next owner-monitored Linux/macOS CI run:
  - Unix compilation of explicit signal escalation and raw fixture helpers.
  - That raw/no-echo PTY input actually blocks the 8 MiB write on macOS and
    the new in-flight assertions pass; if not, their diagnostics identify the
    exact writer state.
  - That the custom Unix kill path terminates the fixtures promptly and the
    added signal-phase diagnostics are not triggered.
  - That detached-reader release/retention invariant matches Linux and macOS
    timing in both architectures.
- No known failures from the supplied macOS run remain intentionally
  unaddressed; remaining failures if any will be reported by the next CI run.

## Original prompt
