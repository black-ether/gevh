Agent: Codex
Start time: 2026-12-30 20:54:27 +08:00
End time: 2026-12-30 21:08:56 +08:00
- Outcome: Gev transcript slicing, NDJSON, and byte caps are implemented and verified. The changes are committed locally on `feat/transcript-bundle`. The working tree is clean.

## Requirements checklist

- [x] Select turns, rounds, and inclusive ranges in both Gev export modes.
- [x] Filter narration, tools, and failed rounds in combination with selection.
- [x] Export Markdown or NDJSON to stdout or a file with safe byte limits.
- [x] Preserve default output and verify with focused tests and a manual smoke.

## What changed

Gev exports accept `--select` and `--only`. Filtered bundles retain the original round and call addresses and record the selectors and filter in the manifest. Single-file output accepts `--format markdown|ndjson` and `--max-bytes`. The new single-file options default to stdout and accept a named output file.

## How

Both formats reuse the verified Gev model and call evidence. Selectors are validated against the complete recording, and overlapping selectors emit each round once in recording order. Failure filtering keeps the whole implicated round. Markdown includes thinking links and NDJSON emits recorded text, usage, tool evidence, errors, and source IDs. Missing source IDs are null. If a cap requires truncation, the writer reserves the marker before cutting at a UTF-8 boundary or complete NDJSON line. It reports an error if the cap cannot fit the marker.

## Verification

- `cargo test --test transcript_bundle --test session_discovery --bin gevh` passed 28 tests. The focused library checks `cargo test --lib session::bundle` and `cargo test --lib session::transcript_tests` passed eight more.
- The release smoke combined `--select t1-r2..r3 --only failures --format ndjson`. It returned seven valid records for the session and round `t1-r2`, including exit code 5 and error event sequence 15.
- Compared release outputs with `fc1181a` artifacts. Both default single-file transcripts and all ten default bundle files matched byte-for-byte. Removed the task scratch directory.
- `cargo build --release --bin gevh` measured 8,691,712 bytes before and 8,861,184 bytes after. Targeted rustfmt and the staged whitespace check passed.

## Left over

The full test suite is a separate merge gate. No task-owned changes or scratch files remain.

## Original prompt
