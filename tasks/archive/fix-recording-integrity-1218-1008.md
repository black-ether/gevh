# Q3.2a — Recording Integrity and Persistence Corrections

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18T10:08:58+08:00
- Completed: 2026-12-18T10:26:26+08:00

## Report

- Outcome: done.
- What changed:
  - B1 shutdown timeout integrity: timeout now atomically records an abandoned/incomplete reason under the writer-state lock, leaves accepted queued events and pending gaps for the detached writer to drain, and lets the writer keep file/lock ownership until it finishes. The writer never commits Complete over an established incomplete state; it flushes prior records before `recording_end` and rewrites an already-flushed complete end to incomplete (truncating to the known record boundary) if timeout wins the finalization race. Terminal termination evidence (`terminal_end_confirmed`) remains independent from recording completeness.
  - B2 live persistence: writer flushes after `recording_gap`, flushes retained events when the queue empties even if a gap is pending, continues prompt start-record flushing, forces prompt capture-state flushing, and enforces a 1-second maximum ordinary buffering interval with condvar timeout (no idle writes, busy polling or fsync).
  - Retention hardening: opens the recording for delete with a handle, holds direct and companion locks through deletion, validates handle identity/mtime before and path identity/mtime immediately before delete, preserves replacements and reports limitations, uses Windows handle disposition (`SetFileInformationByHandle(FileDispositionInfo)`) with sharing/access failures preserved and reported, and keeps Unix path-unlink residual race documented. Companion lock removal now unlinks only when the path still names the locked lock object.
  - Torn-line hardening: records are serialized as complete lines; failure recovery flushes recoverable complete records, truncates any trailing partial line, never retries flushing a failed complete `recording_end`, and leaves the file recognizably incomplete if boundary recovery fails. Documented oversized-event gap drops, flush visibility vs power-loss durability, and detached writer/lock ownership after timeout.
- How: Updated `src/pty/recording.rs` and `src/pty/retention.rs` only; added deterministic gate/timer/sharing/replacement regression tests and module documentation. Commit `99c3a4e46b0e6879993eac91d1aea3284a80b0a2` contains the implementation and tests; final task-record archive is the closing documentation commit.
- Verification:
  - `cargo test --locked --offline --lib pty:: -- --test-threads=2`: 52 passed, 1 ignored (manual benchmark); includes recording, transport and retention suites.
  - `cargo test --locked --offline --lib app::terminal_recording_tests -- --test-threads=1`: 14 passed.
  - `cargo test --locked --offline --lib app::detached_tests -- --test-threads=1`: 9 passed.
  - `cargo test --locked --offline --test duration_terminal`: 1 passed.
  - `cargo check --locked --offline --no-default-features --features vt100 --all-targets`: passed.
  - `cargo fmt --all -- --check`, `git diff --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`: clean.
  - All tests used isolated temporary recording directories; maintainer recordings were untouched.

### B1 — Shutdown timeout integrity

- Root cause: `TerminalRecorder::close_inner` detached the writer at the 2-second deadline, cleared shared queue/pending-gap state through `mark_writer_finished`, but did not set `loss_reason` or protect final status. The detached writer later computed completeness from the empty loss reason, wrote `recording_end.complete: true`, and overwrote Incomplete with Complete while the cleared accepted event vanished.
- Correction: Timeout now linearizes under the writer-state lock, sets `abandoned_reason` and status Incomplete, and does not clear accepted queue/gap state or mark the writer finished. The detached writer drains accepted data, keeps file/companion-lock ownership, combines loss and abandonment reasons, and commits status under the same state lock. Finalization flushes before `recording_end`; if timeout wins after a complete end was flushed, the writer truncates to the pre-end boundary and rewrites an incomplete end. If the writer already marked finished before the deadline check, normal finalization wins.
- Exact regression tests: `pty::recording::tests::shutdown_timeout_preserves_queued_event_and_never_commits_complete`, `shutdown_timeout_without_confirmed_terminal_status_keeps_end_unconfirmed`, `shutdown_timeout_races_with_normal_finalization_paths`, `shutdown_timeout_rewrites_already_flushed_complete_end`.
- Measured result: Shutdown wait stayed bounded at ~2 s (asserted `>= SHUTDOWN_TIMEOUT` and `< SHUTDOWN_TIMEOUT + 1 s`); detached writer held the companion lock until completion; the accepted queued event was present on disk; exactly one `recording_end` remained with `complete: false`; status stayed Incomplete; terminal `terminal_end_confirmed` matched whether process status was actually confirmed.
- Remaining limitations: A detached writer cannot be forcibly killed; if it never resumes it retains the lock and leaves the file without a valid incomplete end. If a complete end was flushed before the deadline and the writer never resumes after timeout, the already-written data is complete but status/lock remain detached; when it does resume, it rewrites the end to incomplete.

### B2 — Live persistence after saturation

- Root cause: The gap branch never flushed, and the event flush condition required both `queue.is_empty()` and `pending_gap.is_none()`. After saturation a pending gap prevented retained events from flushing, and the gap itself stayed buffered indefinitely while the recorder remained active.
- Correction: Flush after every `recording_gap`; flush an event when the queue is empty regardless of a pending gap; force prompt flush for capture-state records and keep start-record flush; add a 1-second condvar-timed ordinary flush deadline that also applies while processing a never-empty queue, with indefinite waits when the buffer is clean and no fsync.
- Exact regression tests: `pty::recording::tests::saturating_queue_exposes_retained_events_and_gap_while_active`, `small_interactive_output_is_visible_before_finalize`, `sustained_output_flushes_while_queue_stays_busy`.
- Measured result: With the timer disabled for the saturation test (60 s test interval), retained `one`+`two` output and the `recording_gap` became parseable on disk while status was still Active, before finalization; small interactive output became visible within the test's 1 s bound while Active; under simulated slow sustained output (80 ms interval, queue busy) the first records became visible well within 400 ms while Active, and all 10 events finalized Complete with no gaps.
- Remaining limitations: Flushing establishes ordinary filesystem visibility only, not power-loss durability. A single event larger than the 2 MiB queue byte limit cannot fit and is dropped into `recording_gap` accounting (making the recording incomplete).

### Retention — Check/delete race hardening

- Root cause: Cleanup dropped the recording handle/direct lock before `remove_file`, did not revalidate that the path still named the opened object, and released the companion lock before unlinking its path.
- Correction: Hold companion and direct recording locks from validation through deletion; capture handle identity/mtime, revalidate handle and path identity/mtime immediately before delete, and abort/preserve/report on any mismatch. On Windows, open with DELETE access and delete the exact validated handle via `SetFileInformationByHandle(FileDispositionInfo)`; sharing/access failures preserve and report the file. Companion lock unlink is identity-checked and performed while still locked, in both recorder drop and retention cleanup.
- Exact regression tests: `pty::retention::tests::replacement_before_delete_revalidation_is_preserved`, `modification_after_lock_validation_is_preserved`, `companion_lock_replacement_is_preserved`, `windows_replacement_after_validation_is_preserved_by_handle_delete`, `windows_open_without_share_delete_is_preserved_and_reported`; `pty::recording::tests::companion_lock_unlink_preserves_replacement_path`; existing `active_recorder_is_protected_even_when_file_is_old` and `active_recording_is_protected_across_instances_and_direct_locks` still pass.
- Measured result: Replacement before revalidation preserved the replacement with `deleted: 0` and a reported limitation; mtime change preserved with `deleted: 0`; companion lock replacement survived cleanup with `deleted: 1`; Windows post-validation replacement preserved the new path while deleting only the validated handle; Windows share-delete restriction preserved/reported first, then deleted after the holder closed; active lock tests reported `preserved_active` and deleted nothing.
- Remaining limitations: On Unix, deletion remains path-based after revalidation, so a non-cooperative same-directory replacement race is narrowed but not atomically eliminated; no absolute race-free claim is made. Windows deletion depends on sharing/access semantics and preserves/reports rather than weakening protection when deletion is refused.

### Torn-line failure marker and documentation

- Root cause: Failure markers were appended directly after a possibly partial record in the same `BufWriter`, so a real partial write could leave the marker mid-line; a partially written complete end could also be made valid by naive recovery.
- Correction: Serialize each record as one line; on failure recover to the last complete newline boundary before writing failure/end markers, preserve recoverable buffered complete records except for a failed `recording_end` (never retried), and skip marker append if recovery cannot establish a boundary, leaving the file recognizably incomplete. Documented oversized single-event drops, flush-vs-power-loss durability, and detached writer/lock ownership after shutdown timeout in module documentation and this report.
- Exact regression test: `pty::recording::tests::torn_partial_record_is_truncated_before_failure_marker`.
- Measured result: A trailing partial `recording_end.complete: true` line was truncated; the resulting file parsed cleanly with `recording_failure` and one `recording_end.complete: false`, with no complete marker.
- Remaining limitations: Persistent storage failure during marker writes can still prevent writing a parseable failure marker; in that case the file is left without a valid complete marker, which is recognizably incomplete.

### Verification environment limitations

- Runtime verification was performed on this Windows host; Unix-only cfg branches (dev/inode path revalidation and path-based unlink) were not compiled or executed here.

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

## Follow-ups

- 2026-12-18T10:52:56+08:00: `push it`

## Requirements checklist

- [x] B1: discarded accepted events make completeness false; detached writer cannot overwrite incomplete with complete; gaps/loss recorded; bounded shutdown; lock/file ownership preserved; timeout/finalization race defined; regression tests.
- [x] B2: flush gaps; pending gaps don't hide retained events; prompt flushing and capture-state visibility preserved; <= ~1s ordinary buffering incl. sustained output; no idle writes/busy poll; writer-thread disk ops; no per-event fsync; saturation regression and interactive/continuous checks.
- [x] Retention: same-object validation; identity + mtime revalidation before delete; cooperative locking; Windows sharing/deletion semantics; no weakened active protection; safe preserve/report fallback; lock-file unlink race review; regressions.
- [x] Additional hardening: torn-line failure marker review/prevention; document oversized-event drops as gaps, BufWriter visibility vs durability, writer/lock ownership after timeout.
- [x] Verification suite incl. focused, transport, lifecycle, fmt/clippy, optional vt100, one integration gate; bounded parallelism.
- [x] Deliverables report per finding; commit locally; task record only.
