Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-28T19:39:28+08:00
End time: 2026-12-28T19:41:58+08:00

- Outcome: done — fixed Unix signal-description parsing so macOS numeric suffixes (`Hangup: 1`, `Killed: 9`) take the signal number from the suffix and derive the canonical signal name from that number, while existing Linux description parsing remains intact. Added a platform-independent parser unit test covering literal Linux and macOS strings; committed once and pushed once without watching CI.

## Requirements checklist

- [x] Parse macOS descriptions with a numeric suffix (`Hangup: 1`, `Killed: 9`), taking the number from the suffix and deriving the canonical name from it; Linux description behavior preserved.
- [x] Added parser unit test with literal Linux and macOS strings compiled/run on every platform (`#[cfg(any(unix, test))]` parser; test not Unix-gated).
- [x] Verified focused test on Windows and Linux all-targets compile check; committed once and pushed once, no CI polling.
- [x] Completed and archived this Flowork task record; reported evidence, leftovers, and no conflicts.

## What changed

- `src/pty.rs`:
  - Added a numeric-suffix branch in `parse_unix_signal` (`rsplit_once(':')`, trim, ASCII-digit suffix, parse `u32`), returning the canonical signal derived from the suffix number. Handles macOS `strsignal` strings such as `Hangup: 1`, `Killed: 9`, `Abort trap: 6`, etc. Linux descriptions without a numeric suffix continue through the existing description match.
  - Split signal-name-to-number and number-to-canonical-name mappings into `signal_number_for_name` and `signal_name_for_number`; the reverse mapping is target-OS aware for macOS/Linux differing signal numbers, with fallback `SIG<number>` for unknown numbers. Existing `"Signal N"` numeric fallback also derives the canonical name via the same helper.
  - Scoped parser helpers with `#[cfg(any(unix, test))]` so production Windows builds keep no unused parser code while the parser test compiles/runs on all platforms.
  - Added `exit_status_tests::unix_signal_parser_handles_linux_and_macos_descriptions` with literal Linux descriptions (`Hangup`, `Killed`, `Terminated`, etc.) and macOS suffix descriptions (`Hangup: 1`, `Killed: 9`, `Terminated: 15`, etc.), plus derivation tests (`Hangup: 15` -> `SIGTERM`, unknown description number mapping).

## How

- The numeric suffix is checked before the Linux description table. When present and purely numeric, it is authoritative: the parser looks up the canonical name from the suffix number using the platform-specific reverse signal table, preserving macOS's distinct numbering for signals that differ from Linux (for example `SIGBUS`, `SIGUSR1`, `SIGUSR2`, `SIGSTOP`/`SIGCHLD` ordering). Without a numeric suffix, the existing lowercase description/name match and forward number table are unchanged.
- Literal mac/Linux test cases use signals whose numbers agree across platforms (`1,2,3,9,11,13,14,15`), so the test is platform-independent and runs on Windows, Linux, and macOS hosts without cfg gates.

## Verification

- Repository/branch: started clean on `feat/headless-server` at `fc3e72b2166c9832fa390f10ca102ddbf1610063` (only new untracked task record); staged only `src/pty.rs` and the task record.
- Windows focused test: `cargo test --lib --jobs 1 --offline -- --test-threads=1 pty::exit_status_tests` → **3 passed, 0 failed, 0 ignored** (1249 filtered out), finished in 0.14s. This ran `unix_signal_parser_handles_linux_and_macos_descriptions` on Windows (every-platform coverage), plus the existing natural-exit and kill-path tests.
- Cross-target compile: `cargo check --target x86_64-unknown-linux-gnu --all-targets --jobs 1 --offline` passed with only pre-existing Linux `host_input` dead-code warnings; parser/helpers compile under Unix production cfg.
- Formatting: `rustfmt --edition 2021 --config skip_children=true src/pty.rs`; `git diff --check` clean.
- Not run: macOS runtime test (no macOS host locally); Linux test execution (Linux all-targets compile only). Windows host ran the cross-platform parser test with literal macOS strings. CI was not watched or polled.

## Left over

- macOS-specific runtime verification remains for CI; the parser logic is covered on Windows by literal macOS strings and compiled for Linux, with the reverse table using macOS numbering when built for macOS.
- Signal descriptions with non-ASCII-digit suffixes or formats other than `: <digits>` keep the existing description/fallback behavior; suffix numbers unknown to the table fall back to `SIG<number>` with the number retained.

## Original prompt
