# fix-code-mode-string-decoding-1219-2104

- Agent: Pi coding assistant
- Started: 2026-12-19 21:04:27 +0800
- Completed: 2026-12-19 21:09:30 +0800

## Original prompt

Independent verification established that the five unresolved CommandExecution records at lines 71, 78, 132, 326 and 362 have unique exact command-text matches after Python invocation decoding, corresponding to invocation lines 69, 76, 130, 324 and 360.

Investigate JavaScript string decoding first. All five invocations contain escaped newlines. Preserve the existing correlation safeguards and avoid introducing broader matching heuristics where exact decoded matching suffices.

## Requirements checklist

- [x] Investigate JavaScript/escaped invocation string decoding first
- [x] Decode escaped newlines so the listed invocation lines produce exact command-text matches
- [x] Correlate the five CommandExecution records at lines 71, 78, 132, 326 and 362 with invocations at lines 69, 76, 130, 324 and 360
- [x] Preserve existing correlation safeguards; no broader heuristics where exact decoded matching suffices
- [x] Add regression coverage for escaped-newline invocation decoding and reference correlation
- [x] Run targeted tests, formatting, strict Clippy, and full suite with --test-threads=4

## Report

- Outcome: done.
- What changed: Added standard JavaScript string escape decoding for quoted tool-input literals in `src/session/codex.rs` (`decode_js_string`, used by `quoted_literals`). Escaped newlines, quotes, backslashes, line continuations and common escapes are decoded before the existing exact/template/contains checks. Existing correlation safeguards and the code-mode matching flow are otherwise unchanged.
- How: Investigation confirmed all five unresolved invocations encode `tools.exec_command({cmd:"..."})` command text with literal `\n` sequences (plus `\"`/`\\` escapes). `quoted_literals` previously returned the raw escaped text, which could not equal the recorded CommandExecution script containing real newlines. Decoding yields an exact match for all five, with no new matching heuristic. A negative test confirms a near-miss decoded script still remains uncorrelated.
- Verification: Focused `cargo test --lib session::tests::escaped_code_mode_command_string_matches_exact_decoded_script` passed (including near-miss mismatch safeguard); `cargo test --lib session:: -- --test-threads=4` passed (107 passed, 4 ignored). Private reference run with `GEVH_REFERENCE` passed: 4 turns, 45 rounds, 39 executions, 41 commands, 39/39 executions owned, 41/41 commands owned, 0 unassociated, 0 ambiguous; asserted the five line pairs (71<-69, 78<-76, 132<-130, 326<-324, 362<-360). `cargo fmt --all -- --check` passed. Full `cargo test --all-targets -- --test-threads=4` passed (621 library passed, 14 ignored; 9 main; 1 duration_terminal). Strict `cargo clippy --all-targets --all-features -- -D warnings` exits nonzero only on pre-existing untouched findings: `src/session/codex.rs:273,675`, `src/app/shell_identity_tests.rs:145,151`, `src/session/group.rs:1395`, `src/app/round_normalization_tests.rs:873`.
- Left over: Pre-existing strict Clippy findings listed above were not changed. No broader matching heuristics or recording-format changes were introduced.

