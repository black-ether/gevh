# Q3.1 — Persistent Terminal Recording Foundation

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18 02:58:07 +0800 (CST)
- Completed: 2026-12-18 03:15:42 +0800 (CST)

## Report

- Outcome: done.
- What changed: Added the isolated recorder in `src/pty/recording.rs`; attached it to `PtyTab` in `src/pty.rs` and threaded reliable input origins through `src/pty/input.rs`. PTY reads record output before emulator processing, all user and protocol writes converge on one successful-write recorder boundary, and successful resizes record dimensions. Added focused recorder, transport, real-PTY and terminal-lifecycle tests in `src/pty/recording.rs`, `src/pty.rs` and `src/app/terminal_recording_tests.rs`.
- Format and encoding: JSONL with one self-describing event per line: `format: "gevh-terminal-recording"`, `version: 1`, `seq`, `timestamp_unix_ms`, `kind` and event fields. Kinds are `terminal_start` (recording identity, base64 encoding, shell path/title/argv, initial columns/rows, working directory), `input` (`origin`: `key`, `paste`, `mouse` or `protocol_reply`), `output`, `resize`, `recording_gap` (reason, dropped event/byte counts and first/last timestamps), `recording_failure` (operation/message), `terminal_end` (only when process exit/kill wait was confirmed, with status) and `recording_end` (`complete`, preceding `event_count`, `terminal_end_confirmed`, optional reason). Arbitrary bytes use standard padded base64 per transport chunk without UTF-8 interpretation, preserving invalid UTF-8, split Unicode, NULs and escape sequences. Sequence numbers are assigned in FIFO writer order, so concurrent input/output/lifecycle events retain one total order.
- Identity, ownership and storage: Each terminal gets a 32-hex SHA-256-derived identity from time, PID, process counter and hash randomness, stored as `<id>.jsonl` with exclusive creation. Recordings live under the platform application-data convention matching preferences (`APPDATA`, `Library/Application Support`, or `XDG_CONFIG_HOME`/`~/.config`) in `gevh/terminal-recordings/`, never in a shell's working directory. The recorder is a field of `PtyTab` in the workspace resource, not a pane/tab; detach/attach keeps the same recorder and path. Closing the terminal kills/waits for the child, closes the master, joins the PTY reader, drains queued events, writes the confirmed `terminal_end` only when process status is known, writes `recording_end`, flushes and joins the writer. A new terminal process always receives a new identity.
- Buffering, performance and failure semantics: One bounded writer thread per terminal was chosen over a shared writer so closure/failure stay isolated and release resources with the terminal. The hot path only copies bytes into a mutex-protected FIFO bounded to 256 events and 2 MiB of payload; no hot-path disk I/O occurs. A 64 KiB `BufWriter` flushes when the queue drains and at finalization. Queue saturation drops new events but records a `recording_gap`, marks the recording incomplete and writes `recording_end.complete = false`; open/permission failure marks `Failed` with no file and the terminal continues; mid-stream write failure attempts `recording_failure` and an incomplete end, otherwise the missing end and failed status make incompleteness explicit. Readers must require a matching start, contiguous sequence and `recording_end.complete = true`; a gap, failure, missing/truncated end or unconfirmed process end is never presented as complete. Input and output capture are independent options, both enabled by default; no filtering, redaction, upload, settings UI or retention cleanup was added.
- Measured overhead (`cargo test --release --locked --offline --lib pty::recording::tests::measure_recording_overhead -- --ignored --nocapture`): 4.0 MiB payload in 512 x 8192-byte transport chunks with the writer queue sized above the producer burst; hot-path enqueue 2.659 ms (1504.3 MiB/s), end-to-end including base64/JSON/disk 28.015 ms (142.8 MiB/s), recording file 5,654,924 bytes (1.348x payload), complete with 0 gaps. Default per-terminal memory bound is the 2 MiB payload queue plus up to 256 event/queue headers, a 64 KiB writer buffer, a transient per-event base64 buffer, and the writer thread stack; disk use is base64 plus JSON metadata overhead. The default queue saturation behavior is deterministically covered by the saturation test.
- Sample (sanitized; input decodes to `echo hi\r`, output to `hi\r\n\x1b[32mok\x1b[0m\r\n`):

```jsonl
{"format":"gevh-terminal-recording","version":1,"seq":1,"timestamp_unix_ms":1797534000000,"kind":"terminal_start","recording_id":"0f4c2a9e8b7d41c6a3e5f9012b6c8d7e","encoding":"base64","shell":{"path":"/bin/sh","title":"sh","argv":["/bin/sh"]},"initial_columns":80,"initial_rows":24,"working_directory":"/home/user/project"}
{"format":"gevh-terminal-recording","version":1,"seq":2,"timestamp_unix_ms":1797534000100,"kind":"input","origin":"paste","bytes":"ZWNobyBoaQ0="}
{"format":"gevh-terminal-recording","version":1,"seq":3,"timestamp_unix_ms":1797534000120,"kind":"output","bytes":"aGkNChtbMzJtb2sbWzBtDQo="}
{"format":"gevh-terminal-recording","version":1,"seq":4,"timestamp_unix_ms":1797534000150,"kind":"resize","columns":100,"rows":30}
{"format":"gevh-terminal-recording","version":1,"seq":5,"timestamp_unix_ms":1797534000200,"kind":"terminal_end","confirmed":true,"status":"exited: 0"}
{"format":"gevh-terminal-recording","version":1,"seq":6,"timestamp_unix_ms":1797534000201,"kind":"recording_end","complete":true,"event_count":5,"terminal_end_confirmed":true}
```

- Verification: `cargo fmt --all -- --check` and `git diff --check` clean; `cargo clippy --locked --offline --all-targets -- -D warnings` passed; default `cargo test --locked --offline --lib pty::` 30 passed, 1 ignored (measurement helper); `cargo test --locked --offline --lib app::terminal_recording_tests` 4 passed; `cargo test --locked --offline --lib app::detached_tests` 9 passed; integration gate `cargo test --locked --offline --test duration_terminal` 1 passed; `cargo check --locked --offline --no-default-features --features vt100 --all-targets` passed and the vt100 `pty::` suite passed 26 tests (1 ignored measurement helper). The bounded real-PTY test used local `cmd.exe`/`/bin/sh` with a short output command, recorded output, paste, key, one successful resize, confirmed end and complete end with no gaps. No full test suite or long benchmark was run.
- Left over: Q3 starts from accepted Q2 branch tip `411fb51` rather than `main` (`0d061ef`) because Q2 is not merged on `main`; no merge or push was performed. Q3.2 settings UI and retention cleanup remain intentionally out of scope. No failures or unverified requirements.

## Starting revision

- Branch: `q3-terminal-recording`.
- Starting commit: `411fb51` (`q2-session-content-access` tip: `Keep Detail header and progress in collapsed copy`).
- Local `main` is `0d061ef` and does not contain the seven accepted Q2 commits. Because Q2 was not merged on `main` and this task says not to merge, the branch was created from the accepted Q2 tip; no merge or push was performed.

## Requirements checklist

- [x] Versioned append-only JSONL format with ordered sequence and timestamp on every event.
- [x] Persistent recording identity independent of ShellId, pane and tab.
- [x] Start, input, output, resize, confirmed terminal end, gaps and failures.
- [x] Lossless base64 byte encoding for arbitrary bytes, split Unicode and escape sequences.
- [x] Dedicated platform application-data `gevh/terminal-recordings` directory; never shell cwd.
- [x] Output recorded at the PTY read boundary before emulator processing.
- [x] Input recorded once at the shared write boundary, with reliable origins and successful-byte accounting.
- [x] Resize recorded only for changed, successful PTY resize operations.
- [x] Recorder attached to terminal resource and preserved through detach/reattach and placement changes.
- [x] Terminal closure drains output, finalizes the recorder and releases resources; new terminals get new identities.
- [x] Bounded asynchronous per-terminal writer with buffered writes and explicit saturation/failure behavior.
- [x] Independent input/output capture controls, defaulting on; no filtering, retention UI or upload.
- [x] Focused tests for format, identity, origins, lossless bytes, concurrency, partial writes, resize, independence, detach/reattach, closure, saturation, disk failure and incomplete recording.
- [x] Bounded real PTY check, overhead measurement, both emulator compilations, formatting, strict Clippy and integration gate.
- [x] Local commit only; no push or merge.

## Original prompt

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

# Q3.1 — Persistent Terminal Recording Foundation

Repository: gevh

Create branch `q3-terminal-recording` from main after Q2 has been accepted and merged.

Confirm the starting revision. Follow AGENTS.md.

## Context

Gevh now uses Alacritty as its default terminal emulator, with vt100 retained as an optional compile-time fallback.

Terminal resources have stable runtime ShellIds and independent workspace ownership. Detached terminals can continue running without an attached pane.

Q2 established structured session resource access and Markdown serialization. Terminal recording is separate from AI session recording.

## Objective

Implement persistent, lossless terminal I/O recording at the PTY transport boundary, independent of terminal emulation, rendering and pane placement.

Every terminal should have its own recording containing timestamped input, output and lifecycle events.

## Relevant source locations

Inspect the relevant portions of:

- `src/pty.rs`
- `src/pty/input.rs`
- `src/pty/emulator/`
- `src/app/terminals.rs`
- `src/app/workspace.rs`
- `src/app/tabs.rs`
- Existing terminal lifecycle and detached-resource tests.
- Existing application data-directory and persistence conventions.

Locate all actual PTY read, write, resize and shutdown paths before implementing.

## 1. Recording identity and format

Define a versioned append-only JSONL recording format.

Each recording must have a persistent unique identity independent of runtime ShellId, pane identity and tab identity.

Support:

- Terminal start.
- Input bytes.
- Output bytes.
- Resize.
- Terminal end when confirmed.
- Explicit recording gaps or failures where representable.

Each event must contain an ordered sequence number and timestamp.

The start record should include available shell information, initial terminal dimensions and working directory.

Preserve arbitrary bytes losslessly. Select and document an encoding that handles invalid UTF-8, fragmented Unicode and terminal escape sequences.

Do not treat transport chunks as logical commands, lines or messages.

Use existing application data-directory conventions and a dedicated terminal-recordings directory. Never write recordings into arbitrary shell working directories.

## 2. PTY integration

Record output at the transport boundary before emulator processing.

Record successfully written input bytes at the shared PTY write boundary.

Include keyboard input, paste, generated mouse input and terminal protocol replies. Distinguish origins where the existing transport paths reliably expose them; do not infer origins from byte patterns.

Ensure input is not recorded twice when multiple paths converge.

Record only successful writes, accounting for partial writes where relevant.

Record resize events according to actual successful terminal resize operations.

Preserve existing terminal behavior and both emulator backends.

Do not implement command semantic classification.

## 3. Writer isolation and performance

Disk I/O must not block terminal rendering, the PTY reader or interactive input.

Use a bounded asynchronous recording mechanism with buffered writes.

Evaluate whether a shared writer or per-terminal writer best fits the current architecture. Avoid unnecessary threads, dependencies and unbounded queues.

Preserve event ordering across input, output and lifecycle events.

Define explicit behavior for queue saturation, disk-full conditions, permission failures and writer failure.

Never silently present an incomplete recording as complete.

Recording failure must not terminate or corrupt the underlying terminal session.

Do not introduce synchronous disk writes into the terminal hot path.

## 4. Resource ownership

Attach the recorder to the terminal resource rather than its pane.

The same recording must continue across:

- Tab switches.
- Pane movement.
- Maximize and restore.
- Detach and reattach.
- Temporary absence of a visible terminal view.

Independent terminals must have independent recordings.

Closing a terminal must finalize its recorder and release recording resources.

A newly created terminal after application restart receives a new recording identity.

Do not claim that process termination was confirmed if only recording termination is known.

## 5. Privacy and configuration boundaries

For this foundation, enable recording of input and output by default.

Do not implement automatic secret filtering or redaction.

Do not upload recordings or send their content to an external service.

Keep input and output capture independently controllable within the recording architecture. User-facing settings and retention cleanup belong to Q3.2.

## 6. Verification

Add focused deterministic tests covering:

- Recording format and version.
- Persistent identity uniqueness.
- Input/output distinction.
- Lossless arbitrary-byte round trips.
- Fragmented Unicode and escape sequences.
- Event ordering under concurrent input/output.
- Partial writes and write failures.
- Resize events.
- Independent concurrent terminal recordings.
- Detach and reattach preserving recording identity.
- Terminal closure and recorder finalization.
- Queue saturation and disk failure.
- Absence of silent recording loss.

Perform a bounded real PTY verification with an existing local shell.

Measure recording overhead using representative terminal output. Report throughput, queue behavior, additional memory and disk usage.

Verify both Alacritty and vt100 compilation and relevant terminal regressions.

Use offline locked builds where practical. Run formatting, strict Clippy, focused tests and one relevant integration gate.

Do not perform long-running benchmarks or repeatedly execute comprehensive test suites.

## Deliverables

- Isolated terminal recorder implementation.
- Versioned recording schema.
- PTY and terminal-resource lifecycle integration.
- Focused regression tests.
- Representative sanitized recording sample.
- Concise report documenting format, ownership, byte encoding, buffering, performance and failure semantics.

## Constraints

No automatic retention cleanup or settings UI yet.

No unrelated emulator changes.

Commit locally. Do not push or merge.

Stop after reporting.


## Starting revision

- Branch: `q3-terminal-recording`.
- Starting commit: `411fb51` (`q2-session-content-access` tip: `Keep Detail header and progress in collapsed copy`).
- Local `main` is `0d061ef` and does not contain the seven accepted Q2 commits. Because Q2 was not merged on `main` and this task says not to merge, the branch was created from the accepted Q2 tip; no merge or push was performed.

## Requirements checklist

- [x] Versioned append-only JSONL format with ordered sequence and timestamp on every event.
- [x] Persistent recording identity independent of ShellId, pane and tab.
- [x] Start, input, output, resize, confirmed terminal end, gaps and failures.
- [x] Lossless base64 byte encoding for arbitrary bytes, split Unicode and escape sequences.
- [x] Dedicated platform application-data `gevh/terminal-recordings` directory; never shell cwd.
- [x] Output recorded at the PTY read boundary before emulator processing.
- [x] Input recorded once at the shared write boundary, with reliable origins and successful-byte accounting.
- [x] Resize recorded only for changed, successful PTY resize operations.
- [x] Recorder attached to terminal resource and preserved through detach/reattach and placement changes.
- [x] Terminal closure drains output, finalizes the recorder and releases resources; new terminals get new identities.
- [x] Bounded asynchronous per-terminal writer with buffered writes and explicit saturation/failure behavior.
- [x] Independent input/output capture controls, defaulting on; no filtering, retention UI or upload.
- [x] Focused tests for format, identity, origins, lossless bytes, concurrency, partial writes, resize, independence, detach/reattach, closure, saturation, disk failure and incomplete recording.
- [x] Bounded real PTY check, overhead measurement, both emulator compilations, formatting, strict Clippy and integration gate.
- [x] Local commit only; no push or merge.

## Report

- Outcome: done.
- What changed: Added the isolated recorder in `src/pty/recording.rs`; attached it to `PtyTab` in `src/pty.rs` and threaded reliable input origins through `src/pty/input.rs`. PTY reads record output before emulator processing, all user and protocol writes converge on one successful-write recorder boundary, and successful resizes record dimensions. Added focused recorder, transport, real-PTY and terminal-lifecycle tests in `src/pty/recording.rs`, `src/pty.rs` and `src/app/terminal_recording_tests.rs`.
- Format and encoding: JSONL with one self-describing event per line: `format: "gevh-terminal-recording"`, `version: 1`, `seq`, `timestamp_unix_ms`, `kind` and event fields. Kinds are `terminal_start` (recording identity, base64 encoding, shell path/title/argv, initial columns/rows, working directory), `input` (`origin`: `key`, `paste`, `mouse` or `protocol_reply`), `output`, `resize`, `recording_gap` (reason, dropped event/byte counts and first/last timestamps), `recording_failure` (operation/message), `terminal_end` (only when process exit/kill wait was confirmed, with status) and `recording_end` (`complete`, preceding `event_count`, `terminal_end_confirmed`, optional reason). Arbitrary bytes use standard padded base64 per transport chunk without UTF-8 interpretation, preserving invalid UTF-8, split Unicode, NULs and escape sequences. Sequence numbers are assigned in FIFO writer order, so concurrent input/output/lifecycle events retain one total order.
- Identity, ownership and storage: Each terminal gets a 32-hex SHA-256-derived identity from time, PID, process counter and hash randomness, stored as `<id>.jsonl` with exclusive creation. Recordings live under the platform application-data convention matching preferences (`APPDATA`, `Library/Application Support`, or `XDG_CONFIG_HOME`/`~/.config`) in `gevh/terminal-recordings/`, never in a shell's working directory. The recorder is a field of `PtyTab` in the workspace resource, not a pane/tab; detach/attach keeps the same recorder and path. Closing the terminal kills/waits for the child, closes the master, joins the PTY reader, drains queued events, writes the confirmed `terminal_end` only when process status is known, writes `recording_end`, flushes and joins the writer. A new terminal process always receives a new identity.
- Buffering, performance and failure semantics: One bounded writer thread per terminal was chosen over a shared writer so closure/failure stay isolated and release resources with the terminal. The hot path only copies bytes into a mutex-protected FIFO bounded to 256 events and 2 MiB of payload; no hot-path disk I/O occurs. A 64 KiB `BufWriter` flushes when the queue drains and at finalization. Queue saturation drops new events but records a `recording_gap`, marks the recording incomplete and writes `recording_end.complete = false`; open/permission failure marks `Failed` with no file and the terminal continues; mid-stream write failure attempts `recording_failure` and an incomplete end, otherwise the missing end and failed status make incompleteness explicit. Readers must require a matching start, contiguous sequence and `recording_end.complete = true`; a gap, failure, missing/truncated end or unconfirmed process end is never presented as complete. Input and output capture are independent options, both enabled by default; no filtering, redaction, upload, settings UI or retention cleanup was added.
- Measured overhead (`cargo test --release --locked --offline --lib pty::recording::tests::measure_recording_overhead -- --ignored --nocapture`): 4.0 MiB payload in 512 x 8192-byte transport chunks with the writer queue sized above the producer burst; hot-path enqueue 2.659 ms (1504.3 MiB/s), end-to-end including base64/JSON/disk 28.015 ms (142.8 MiB/s), recording file 5,654,924 bytes (1.348x payload), complete with 0 gaps. Default per-terminal memory bound is the 2 MiB payload queue plus up to 256 event/queue headers, a 64 KiB writer buffer, a transient per-event base64 buffer, and the writer thread stack; disk use is base64 plus JSON metadata overhead. The default queue saturation behavior is deterministically covered by the saturation test.
- Sample (sanitized; input decodes to `echo hi\r`, output to `hi\r\n\x1b[32mok\x1b[0m\r\n`):

```jsonl
{"format":"gevh-terminal-recording","version":1,"seq":1,"timestamp_unix_ms":1797534000000,"kind":"terminal_start","recording_id":"0f4c2a9e8b7d41c6a3e5f9012b6c8d7e","encoding":"base64","shell":{"path":"/bin/sh","title":"sh","argv":["/bin/sh"]},"initial_columns":80,"initial_rows":24,"working_directory":"/home/user/project"}
{"format":"gevh-terminal-recording","version":1,"seq":2,"timestamp_unix_ms":1797534000100,"kind":"input","origin":"paste","bytes":"ZWNobyBoaQ0="}
{"format":"gevh-terminal-recording","version":1,"seq":3,"timestamp_unix_ms":1797534000120,"kind":"output","bytes":"aGkNChtbMzJtb2sbWzBtDQo="}
{"format":"gevh-terminal-recording","version":1,"seq":4,"timestamp_unix_ms":1797534000150,"kind":"resize","columns":100,"rows":30}
{"format":"gevh-terminal-recording","version":1,"seq":5,"timestamp_unix_ms":1797534000200,"kind":"terminal_end","confirmed":true,"status":"exited: 0"}
{"format":"gevh-terminal-recording","version":1,"seq":6,"timestamp_unix_ms":1797534000201,"kind":"recording_end","complete":true,"event_count":5,"terminal_end_confirmed":true}
```

- Verification: `cargo fmt --all -- --check` and `git diff --check` clean; `cargo clippy --locked --offline --all-targets -- -D warnings` passed; default `cargo test --locked --offline --lib pty::` 30 passed, 1 ignored (measurement helper); `cargo test --locked --offline --lib app::terminal_recording_tests` 4 passed; `cargo test --locked --offline --lib app::detached_tests` 9 passed; integration gate `cargo test --locked --offline --test duration_terminal` 1 passed; `cargo check --locked --offline --no-default-features --features vt100 --all-targets` passed and the vt100 `pty::` suite passed 26 tests (1 ignored measurement helper). The bounded real-PTY test used local `cmd.exe`/`/bin/sh` with a short output command, recorded output, paste, key, one successful resize, confirmed end and complete end with no gaps. No full test suite or long benchmark was run.
- Left over: Q3 starts from accepted Q2 branch tip `411fb51` rather than `main` (`0d061ef`) because Q2 is not merged on `main`; no merge or push was performed. Q3.2 settings UI and retention cleanup remain intentionally out of scope. No failures or unverified requirements.
