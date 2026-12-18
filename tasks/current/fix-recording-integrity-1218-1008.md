# Q3.2a — Recording Integrity and Persistence Corrections

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18T10:08:58+08:00
- Completed: TBD

## Original prompt

Repository: gevh

Branch: `q3-terminal-recording`

Starting revision: `583c6adaecdbf62dfad44c0858a8e6fe0403360b`

## Context

previuos task
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-terminal-recording-retention-1218-0321.md" read only the report section(L138-L165)

Ether independently evaluated Q3 and returned Not-yet.
"C:\Users\ncode\Downloads\2026-12-18_ether-q3-evl\2026-12-18_ether-q3-evl\REPORT.md"

The recording architecture is accepted. Two reproduced defects and several narrowly scoped reliability concerns require correction.

Use the supplied Q3-EVL evaluation report as the evidence basis.

Relevant source:

- `src/pty/recording.rs`
- `src/pty/retention.rs`
- `src/pty.rs`
- `src/app/terminal_recording_tests.rs`

Do not redesign the recording format, ownership model or writer architecture without demonstrating necessity.

## B1 — Shutdown timeout integrity

Ether reproduced silent loss of an accepted queued event followed by an on-disk `recording_end.complete: true`.

The timeout path in `TerminalRecorder::close_inner` detaches the writer and clears shared queued events through `mark_writer_finished`, without reliably communicating the resulting loss to the detached writer.

Correct the underlying ownership and state-transition semantics.

Requirements:

- Any discarded accepted event must make recording completeness false.
- A writer that resumes after the shutdown deadline must not falsely report a complete recording.
- The detached writer must not overwrite an established incomplete status with Complete.
- Account for discarded events through explicit gap or loss information where representable.
- Preserve file and lock ownership while a writer can still access the recording.
- Preserve bounded shutdown waiting.
- Do not require an indefinitely blocked writer to finish before the terminal closes.
- Define what happens when a timeout races with normal finalization.
- Distinguish terminal termination evidence from recording completeness.

Add a deterministic regression using a test-only writer gate or equivalent controlled mechanism.

Block the writer beyond the shutdown deadline, enqueue an accepted event behind it, finalize, release the writer and inspect the final on-disk recording.

Assert that no accepted event can disappear while the recording claims completeness.

Test both ordinary terminal closure and relevant shutdown-state races.

## B2 — Live persistence after saturation

Ether reproduced retained output and a recording_gap remaining invisible on disk after the queue drained.

Correct the writer flushing policy:

- Flush after writing a recording_gap.
- Ensure pending gaps cannot prevent retained events from becoming visible.
- Preserve prompt start-record flushing.
- Preserve prompt visibility of capture-state transitions.
- Establish a maximum ordinary buffering interval of approximately one second under healthy storage conditions, including sustained output.
- Avoid unnecessary idle writes or busy polling.
- Keep all disk operations on the writer thread.
- Do not introduce fsync on every event.

Add a deterministic saturation regression:

- Pause the writer.
- Fill a small bounded test queue.
- Produce dropped events.
- Resume the writer.
- Verify retained events and gap records become readable while the recorder remains active, before finalization.

Verify small interactive workloads and continuous output separately.

## Retention hardening

Address the check/delete race identified in `src/pty/retention.rs`.

Requirements:

- Validate that the object being deleted is the same object whose identity, age and inactivity were checked.
- Revalidate filesystem identity and modification time immediately before deletion.
- Preserve cooperative locking throughout the deletion operation wherever supported.
- Account explicitly for Windows file-sharing and deletion semantics.
- Never weaken active-recording protection to make deletion succeed.
- If safe deletion cannot be established, preserve the file and report the limitation.
- Review companion lock-file unlink behavior for replacement races.

Do not claim absolute race-free deletion based solely on a path re-stat.

Add focused replacement-race and active-lock regressions where practical.

## Additional narrow hardening

Review Ether's torn-line failure-marker finding.

Ensure partial writes cannot result in a misleading valid completeness marker. If reliable failure-marker recovery is impossible, leave the recording recognizably incomplete.

Document:

- Single events exceeding the queue capacity are currently dropped and represented as gaps.
- BufWriter flushing establishes ordinary filesystem visibility, not power-loss durability.
- Writer and lock ownership after shutdown timeout.

No compression, new recording UI or general performance redesign.

## Verification

Run:

- Focused recording and retention regression tests.
- Existing transport tests.
- Relevant terminal lifecycle tests.
- Formatting and strict Clippy.
- Optional vt100 compilation.
- One relevant integration gate.

Use bounded test parallelism.

Do not investigate or repair unrelated existing Linux real-PTY app-test failures.

Use isolated temporary recording directories. Never operate on the maintainer's recordings.

## Deliverables

Report each evaluation finding individually:

- Root cause.
- Correction.
- Exact regression test.
- Measured result.
- Remaining limitations.

Include exact commit hash and any Windows-specific verification limitations.

Update the task record only.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] B1: discarded accepted events make completeness false; detached writer cannot overwrite incomplete with complete; gaps/loss recorded; bounded shutdown; lock/file ownership preserved; timeout/finalization race defined; regression tests.
- [x] B2: flush gaps; pending gaps don't hide retained events; prompt flushing and capture-state visibility preserved; <= ~1s ordinary buffering incl. sustained output; no idle writes/busy poll; writer-thread disk ops; no per-event fsync; saturation regression and interactive/continuous checks.
- [x] Retention: same-object validation; identity + mtime revalidation before delete; cooperative locking; Windows sharing/deletion semantics; no weakened active protection; safe preserve/report fallback; lock-file unlink race review; regressions.
- [x] Additional hardening: torn-line failure marker review/prevention; document oversized-event drops as gaps, BufWriter visibility vs durability, writer/lock ownership after timeout.
- [x] Verification suite incl. focused, transport, lifecycle, fmt/clippy, optional vt100, one integration gate; bounded parallelism.
- [x] Deliverables report per finding; commit locally; task record only.

## Report

TBD.
