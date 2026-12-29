Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-28T20:30:00+08:00
End time: 2026-12-28T20:49:06+08:00

- Outcome: done — Unix signal numbers now come from waitid(WNOWAIT)/si_status instead of parsing portable-pty descriptions; description parser removed. All Unix reap paths record the peeked signal before reaping, real-child/signal/race/SIGSTOP and Linux 16/34 tests pass locally (Windows native and Linux under WSL), Linux target check passes, and changes are committed/pushed once with no CI polling. macOS runtime verification remains for CI.

## Requirements checklist

- [x] Verify current code first: signal numbers were derived via `ExitStatus::signal()` → `parse_unix_signal`; Unix reap sites were `PtyTab::exited`, both `terminate_unix_child` loops, and `StartupChildGuard::drop` (portable-pty `kill` internally `try_wait`s, then `wait`).
- [x] Peek before every Unix reap with `waitid(P_PID, WEXITED | WNOHANG | WNOWAIT)`, zeroing `siginfo_t` before each call, treating `si_pid == 0` as running, and only accepting `CLD_EXITED`/`CLD_KILLED`/`CLD_DUMPED` as exits (stopped/continued/trapped remain running).
- [x] No race: `child.try_wait()` is called only after the peek reports an exit; the zombie observed with `WNOWAIT` is stable and reread/reaped next.
- [x] Preserved termination bounds/escalation (200 ms SIGHUP grace, 500 ms SIGKILL wait for PtyTab kill/drop; startup rollback retains blocking reap after SIGKILL) and covered every Unix reap path.
- [x] Canonical signal name derived from OS signal number per platform; unknown number reports `unknown` with no guessed name; unnamed/real-time numbers fall back to `SIG<number>` while retaining the number.
- [x] Removed description parser and its test; no Windows behavior or JSON shape changes.
- [x] Added Unix real-child tests for SIGHUP/SIGKILL/SIGTERM and normal non-zero exit, repeated exit-between-peek-and-reap race test, SIGSTOP non-exit test (macOS CI), and Linux CLI tests for signals 16/34 exiting 144/162.
- [x] Local verification (Windows native + Linux WSL runtime + Linux target check), archived Flowork record, single commit, single push, no CI watching/polling.

## What changed

- `Cargo.toml` / `Cargo.lock`: added direct Unix-only `libc = "0.2.191"` (already present in lock via portable-pty) for portable `waitid`/`siginfo_t` definitions.
- `src/pty.rs`:
  - Added `unix_wait::peek` using zero-initialized `MaybeUninit<libc::siginfo_t>` on every call/retry and `libc::waitid(P_PID, pid, ..., WEXITED | WNOHANG | WNOWAIT)`. `si_pid == 0` → running; `CLD_EXITED` → normal exit; `CLD_KILLED`/`CLD_DUMPED` → positive `si_status` as OS signal number (invalid/negative becomes unknown `None`); all other `si_code` values (including `CLD_STOPPED`/`CLD_CONTINUED`) remain running. EINTR retries with a freshly zeroed struct.
  - Added `try_reap_unix_child`: peeks first, returns `None` without calling `try_wait` unless the peek reported an exit; only then calls `child.try_wait()` to reap and returns `ObservedExit` carrying status + `ExitSignalObservation::{Exited, Signaled(Option<u32>)}`.
  - Added `terminate_unix_child_impl(child, kill_wait)`: keeps SIGHUP then 200 ms grace then SIGKILL escalation; bounded 500 ms kill wait for `PtyTab::kill`/Drop via `terminate_unix_child`, and `None` (blocking until reaped) for startup rollback while avoiding portable-pty `Child::kill()`'s internal `try_wait`.
  - `PtyTab::kill`, `PtyTab::exited`, `PtyTab::Drop` and `StartupChildGuard::drop` now route Unix reaping through the observed helper; non-Unix (`cfg(not(unix))`) branches remain the existing portable-pty `try_wait`/`kill`/`wait` behavior.
  - Replaced description parser (`signal_number_for_name`, `parse_unix_signal`, `terminal_exit_from_status`) with number-based `signal_name_for_number`, `terminal_signal_for_number`, and `terminal_signal_for_optional_number`. `terminal_signal_for_optional_number(None)` returns `TerminalSignal { name: "unknown", number: None }`; known numbers map per `target_os = "macos"` vs Linux (`SIGSTKFLT` added for Linux 16; other unnamed/real-time numbers use `SIG<number>` with `number: Some(n)`).
  - `ObservedExit` preserves the legacy `exited: <portable-pty status>` display string and builds `TerminalExit` using the OS signal observation (code remains portable-pty raw `u32`), preserving JSON shape.
  - Added Unix tests in `exit_status_tests`: `unix_real_children_record_os_signal_numbers_and_normal_exit` (real `/bin/sh` children killed by HUP/KILL/TERM plus normal exit 7), `repeated_exit_between_waitid_peek_and_reap_keeps_signal` (24 iterations; test-only hook kills with SIGKILL and waits for zombie after a running peek, asserts first poll does not reap and next poll records 9), and `stopped_child_is_not_reported_exited` (SIGSTOP polls stay running, SIGCONT stays running, stopped kill escalates to SIGKILL 9). Removed old description parser test.
- `src/app/ipc_integration_tests.rs`: added `#[cfg(target_os = "linux")] cli_wait_linux_unnamed_and_realtime_signals_keep_number_and_code`, spawning `/bin/sh -c "kill -16 $$"` and `"kill -34 $$"`, asserting canonical/fallback names and numbers, and CLI `wait` plain/JSON exit codes 144 and 162 with signal receipts.

## How

- Every Unix child reap now has a single path: `try_reap_unix_child` peeks with `waitid(WNOWAIT)` (non-reaping) and only calls portable-pty `try_wait()` once the peek reports `CLD_EXITED`/`CLD_KILLED`/`CLD_DUMPED`. A child exiting after a running peek remains a zombie until a later peek observes it, so its `si_status` signal is never lost. `PtyTab::exited` polls this helper; termination loops poll it for bounded escalation; startup rollback polls it until reaped after SIGKILL.
- `ExitSignalObservation::Exited` records no signal; `Signaled(Some(n))` maps `n` through the platform table to a canonical name and retains `number: Some(n)` (fallback `SIG<n>` for unnamed/real-time numbers); `Signaled(None)` records name `unknown`, number `None`. The portable-pty description is used only for the legacy `exit` display string, never for structured signal identity/number.
- Reap path audit: Unix production reaps only via `try_reap_unix_child` (called by `PtyTab::exited`, `terminate_unix_child_impl` grace loop, and its SIGKILL loop; startup guard calls `terminate_unix_child_impl(..., None)`). Non-Unix cfg branches retain prior `try_wait`/`kill`/`wait`. `waitid` itself does not reap because of `WNOWAIT`.

## Verification

- Start state: branch `feat/headless-server`, HEAD `2e5b350933187b4caa75ec0d48a585cb73b5fe48`, clean except new untracked Flowork record; no unrelated changes.
- Windows native:
  - `cargo test --lib --jobs 1 --offline -- --test-threads=1 pty::` → **124 passed, 0 failed, 2 ignored**.
  - `cargo test --lib --jobs 1 --offline -- --test-threads=1 app::ipc_integration_tests` → **21 passed, 0 failed**.
  - `cargo check --all-targets --jobs 10 --offline` → passed.
- Linux runtime (WSL Debian, same source; compiled from scratch, then temporary WSL target removed):
  - `cargo test --lib --offline --jobs 1 -- --test-threads=1 pty::` → **125 passed, 0 failed, 2 ignored**, including all five `pty::exit_status_tests` (real signals/normal exit, repeated race, SIGSTOP) and resource startup-rollback tests.
  - `cargo test --lib --offline --jobs 1 -- --test-threads=1 app::ipc_integration_tests` → **23 passed, 0 failed**, including Linux signals 16/34 CLI wait tests showing exit codes 144/162.
  - `cargo check --target x86_64-unknown-linux-gnu --all-targets --jobs 1 --offline` → passed with only pre-existing `host_input` dead-code warnings.
- Formatting/diff: `rustfmt --edition 2021 --check --config skip_children=true src/pty.rs src/app/ipc_integration_tests.rs` passed; `git diff --check` clean.
- Not verified locally: macOS compile/runtime (no macOS host/target). `stopped_child_is_not_reported_exited`, real-signal/race tests, and waitid CLD_STOPPED/siginfo behavior need macOS CI.

## Left over

- macOS CI must verify waitid behavior on Darwin beyond the documented quirks (zeroed siginfo / `si_pid == 0`, `CLD_STOPPED` treated as running) and run the SIGSTOP test plus the Unix real-signal/race tests and existing CLI signal integration test; also confirm macOS target compiles.
- No local macOS runtime evidence; no waitid unreliability beyond the two documented quirks was observed on Linux. No PTY/termination invariant weakening was needed (startup rollback remains blocking after SIGKILL; PtyTab bounds preserved).

## Original prompt
Follow Flowork.
Replace description-based signal numbers with the OS value on Unix.

Branch: feat/headless-server, base 2e5b350. Report branch, HEAD
and git status before editing; preserve unrelated changes.

Goal: the signal number comes from the OS, never from parsing
portable-pty's description string.

Approach: before reaping, peek with
waitid(P_PID, WEXITED | WNOHANG | WNOWAIT). For CLD_KILLED or
CLD_DUMPED, take the number from si_status. Verify this against
the current code first.

Requirements:
- Zero the siginfo before each peek; si_pid == 0 means still
  running (Darwin leaves the struct untouched on no-event).
- Only CLD_EXITED, CLD_KILLED and CLD_DUMPED count as exit.
  macOS waitid can report CLD_STOPPED despite WEXITED; treat
  stopped/continued as still running.
- No race: a child that exits between the peek and try_wait must
  not be reaped without its signal recorded. Only reap once the
  peek has reported the exit.
- Keep existing termination bounds and escalation behavior, and
  cover every path that reaps a child.
- Derive the canonical signal name from the number, per platform.
- If the number cannot be obtained, report it as unknown; never
  guess. Remove the description parser once nothing needs it.
- No change to Windows behavior or the JSON shape.

Tests: on Unix, spawn real children killed by SIGHUP, SIGKILL and
SIGTERM, plus one normal non-zero exit. Include a repeated test
for the exit-during-poll race, and a test that SIGSTOPs a child
and asserts it is not reported exited (must run in macOS CI).

This fixes the blocker found at 2e5b350: Linux signals 16 and 34
lose their number. Add Linux tests showing wait exits 144 and 162
for them. Unnamed and real-time signals must keep their number.

Verify locally and run the Linux target check. Commit and push
once; do not watch or poll CI.

Stop and report, without working around it, if waitid gives
unreliable results on macOS beyond the two documented quirks
above, or this needs a change that weakens PTY or termination
invariants.

Report: changes, every reap path found and how each records the
signal, verification, and what still needs CI.