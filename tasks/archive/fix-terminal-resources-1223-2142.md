# Q4-P7b-C5b-C1 — Terminal resource containment and recording completeness

Agent: Pi
Started: 2026-12-23 21:42:42 +0800
Completed: 2026-12-23 22:01:02 +0800
Repository: black-ether/gevh
Branch: q3-terminal-recording
Baseline: 1860b55d85c4338be5aaf3511aced4fdbbd67a90

## Report

Outcome: done — corrected D1 and D2 locally on `q3-terminal-recording`, awaiting independent evaluation.

Root causes and corrections:
- D1: `WorkerRegistry` counted only live writer worker ids; the reader was detached after the 500 ms bounded wait without any reservation, so repeated slave-holding descendant cycles accumulated emulator/scrollback state, recorder handles and delivery shared state without a process-wide bound.
- Correction: extended the existing registry into one process-wide terminal resource reservation (still limit 32) covering both reader and writer lifetimes. A reservation starts with two pending worker slots, each worker claims a RAII guard/token, and the reservation is released only when `live_workers == 0 && pending_workers == 0` (or startup rollback cancels never-started pending slots). Writer/reader guards drop on actual thread exit, including detached threads after workspace removal; no second resource authority was introduced.
- Reservation ownership: held by `PtyTab` and cloned into `InputDelivery`, with guards moved into the reader and writer threads. `PtyTab::Drop` passes the delivery close report to recorder finalization, marks a timed-out detached reader abandoned with its token retained until exit, and never performs an indefinite join. The writer is marked abandoned with its retained payload bytes while parked. Active-token checks make concurrent mark/exit idempotent, and final exit decrements occupancy exactly once.
- Startup/rollback: reservation acquired before writer/recorder/child creation; reader uses fallible `thread::Builder`. Writer spawn failure, reader spawn failure (including test-injected failures), or child/startup failure drops spawned guards and cancels pending slots; if a blocked worker is still alive, the reservation stays occupied until it exits. Limit rejection maps to existing terminal-open feedback: `Cannot open terminal · terminal resource limit reached (N/32 live terminal resources, M pending shutdown); wait for terminated terminals whose readers or input writers are still finishing before opening another terminal`.
- Bounds: 32 occupied terminal reservations process-wide bound both workers, detached readers, parked writers, retained in-flight payloads/writer handles, 2000-line emulator scrollback per reader, recorder handles and delivery shared state. Shared placements and detach/recover reuse the same `PtyTab`, reservation id and reservation.
- D2: `PtyTab::Drop` discarded `InputDelivery::close()`'s unknown-in-flight report and finalized the recorder without any delivery outcome, so unresolved input could claim a complete recording or omit evidence when a late writer returned after closure.
- Correction: recorder finalization now accepts an input-incomplete outcome from delivery closure (`finalize_with_input_outcome`). When set, `recording_end` carries `complete: false`, an explanatory `reason`, and the explicit optional marker `input_evidence: "unknown_in_flight"`. This is distinct from confirmed recording loss (`recording_gap`/failure reasons) and from confirmed non-delivery (cancelled queued or failed suffix: no unknown marker, confirmed prefix recorded only). It records no invented delivered-byte count and does not turn unknown input into confirmed lost payload; no `recording_gap` dropped-byte claim is fabricated.
- Shutdown races: the marker is captured from the delivery close report before kill/master/reader wait/recorder finalization and stored in recorder close state before the writer processes close, so queue saturation, write-failure markers and shutdown-timeout end rewrites preserve it. Late writer `record_input` remains ignored once recorder close starts; tests cover writer completion before finalization (conservative marker plus confirmed event), racing finalization, and after finalization (file byte-identical, marker retained). Existing recordings without the optional field and readers ignoring unknown JSON fields remain compatible; retention recognizes marked recordings and `RecordingState::Incomplete` reports the reason.

Verification (Windows host, existing target, `--jobs 1`, focused filters with `--test-threads=1`):
- Baseline before edits: code inspection confirmed reader detachment had no registry accounting and Drop ignored close reports; baseline focused `pty::delivery::tests` 12/12 and `pty::recording::tests` 25 passed/1 ignored (defects were not covered by baseline tests).
- `cargo check --jobs 1 --lib --bins` passed.
- Focused suites after correction: `pty::delivery::tests` 26/26; `pty::recording::tests` 29 passed, 1 ignored (manual benchmark); `pty::resource_tests` 6/6; `pty::paste_tests` 11/11; `pty::recording_transport_tests` 4/4; `pty::retention::tests` 12/12; `pty::input::tests` 3/3; `app::terminal_paste_tests` 7/7; `app::notepad_paste_tests` 8/8; `app::resource_lifecycle_tests` 20/20; `app::terminal_recording_tests` 15/15.
- Deterministic resource tests cover blocked reader with completed writer, blocked writer with completed reader, both blocked on one reservation, final exit exactly once, repeated abandoned-reader cycles at limit/rejection/recovery, rollback with live vs unstarted workers, concurrent exits, detached writer exit, startup spawn/child failures, terminal limit rejection, shared placements, detach/recover, responsive termination, and user-level limit feedback. A bounded real PTY descendant-retaining-slave regression is included for Unix (`detached_reader_retains_reservation_until_descendant_exits`); it skips on this Windows host and awaits Unix evaluation.
- Deterministic recording tests cover successful delivery, cancelled queued input without unresolved op, unresolved in-flight shutdown, partial failure confirmed prefix only, writer completion before/racing/after finalization, marker persistence through queue saturation/write failure/shutdown timeout rewrite, old/new compatibility and retention reader tolerance; existing paste tests retain one logical paste event and confirmed-prefix semantics. Integration `blocked_delivery_keeps_ui_responsive...` now also verifies durable `unknown_in_flight` marker on real PTY termination.
- Clippy focused output has no new warnings in changed files (pre-existing repo Clippy/fmt warnings remain); changed implementation lines were rustfmt-checked. No new dependencies, no platform async I/O, no docs/TERMINAL expansion, no full suite, no push/merge.

Left over / limitations:
- Blocking portable writes remain non-cancellable; parked writers and detached readers hold their reservation and retained resources until the OS operation/descendant exits. This is intentionally bounded at 32 reservations rather than joined indefinitely; no platform-specific async I/O added.
- Real detached-reader timing was not executable on this Windows host; the bounded Unix regression is present but requires Unix verification. Broader Linux shell-settle failures remain C6.
- Existing child-side mode-change race and pre-existing Windows PowerShell fixture quirks remain outside this correction.
- Recorder writer shutdown remains independently deadline-bounded (2 s) as before; the terminal reservation covers reader/writer lifetimes and the state they retain, not a wedged detached recorder writer beyond its existing bounded queue/shutdown behavior.

## Requirements checklist

- [x] D1: unified process-wide terminal resource reservation covering reader and writer lifetimes (limit 32).
- [x] D1: reservation remains occupied while either worker lives, including after workspace removal; release only when both exited or startup rollback proves none alive.
- [x] D1: bounded retained reader resources and responsive shutdown without indefinite joins; clear terminal-open feedback at limit.
- [x] D1: verify normal create/terminate, reader/writer exit orders, both blocked, detached exit, concurrent exit/termination, partial startup failure, spawn failure, limit rejection, shared/detach-recover single reservation.
- [x] D2: persist explicit incomplete input-evidence marker at recording finalization for unresolved in-flight delivery, distinct from confirmed non-delivery and confirmed recording loss; no false delivered bytes/loss counts; late writer cannot modify finalized recording.
- [x] D2: coordinate delivery closure and recorder finalization across races so marker cannot be lost; existing readers tolerate marker; completeness reporting accurate.
- [x] Focused deterministic regression tests for resource containment and recording completeness; bounded real PTY regression where reliable.
- [x] Preserve C1–C4 behavior, FIFO/bounds/in-flight/reply reserve/nonblocking/termination/confirmed-prefix recording.
- [x] Scope: D1/D2 only, no new deps, no platform async I/O, no docs/TERMINAL expansion, compile --jobs 1 existing target, commit locally (no push/merge), archive record.

## Original prompt

# Q4-P7b-C5b-C1 — Terminal resource containment and recording completeness

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Implementation baseline:
`1860b55d85c4338be5aaf3511aced4fdbbd67a90`

Evaluation reference:
`Q4-P7B-C5B-E1.md`

Follow AGENTS.md and Flowork.

## 1. Objective

Correct the two blocking findings from C5b-E1:

- D1: independently unbounded detached reader resources.
- D2: missing durable recording evidence for unknown in-flight input delivery at shutdown.

Preserve the independently verified asynchronous input-delivery architecture.

## 2. D1 — Unified terminal resource accounting

Extend the existing process-wide worker containment mechanism to cover both reader and writer lifetimes.

Prefer a single terminal resource reservation over independently configured reader and writer limits.

Retain the existing limit of 32 terminal resource reservations.

A reservation must remain occupied while either the terminal's reader or writer remains alive, including after terminal removal from the workspace.

Release the reservation only when both workers have exited, or when startup rollback establishes that neither worker remains alive.

Verify:

- Normal terminal creation and termination.
- Reader exits before writer.
- Writer exits before reader.
- Both workers remain blocked after termination.
- Detached reader eventually exits.
- Detached writer eventually exits.
- Concurrent worker exit and terminal termination.
- Partial startup failure.
- Worker thread spawn failure.
- Terminal creation rejection at the resource limit.
- Shared terminal placements and detach/recover do not acquire additional reservations.

Ensure accounting reflects actual worker lifetime rather than workspace visibility.

Bound retained reader resources, including emulator state, scrollback, recorder handles and delivery shared state.

Preserve responsive shutdown. Do not solve resource accounting by introducing indefinite reader or writer joins.

Provide understandable terminal-open feedback when outstanding terminal resources prevent another terminal from being created.

If the existing registry cannot support unified reservations cleanly, explain the alternative before introducing a second resource authority.

## 3. D2 — Durable recording completeness

Inspect existing recording gap and incomplete-recording semantics.

When terminal recording is finalized while input delivery has an unresolved in-flight outcome, persist an explicit indication that input evidence may be incomplete.

Prefer the existing recording representation where semantically appropriate.

The marker must distinguish unknown delivery from confirmed non-delivery and confirmed recording loss.

Do not:

- Record attempted input as successfully delivered.
- Invent a delivered-byte count.
- Treat the entire attempted payload as confirmed lost input.
- Reopen or modify a finalized recording when a late writer returns.
- Introduce a general recording format redesign.

Coordinate delivery closure and recorder finalization so the incomplete-evidence marker cannot be silently lost through normal shutdown ordering.

Inspect races between writer completion, recording publication, delivery-state completion and recorder closure.

A conservative incomplete marker is acceptable when the delivery outcome cannot be established safely. A false claim of complete evidence is not.

Verify that existing recording readers tolerate the marker and that any affected completeness reporting accurately reflects its meaning.

## 4. Regression tests

Add focused deterministic tests for:

### Resource containment

- Blocked reader with completed writer retains reservation.
- Blocked writer with completed reader retains reservation.
- Both workers blocked retain one reservation.
- Final worker exit releases reservation exactly once.
- Repeated abandoned-reader cycles cannot exceed the process-wide limit.
- Startup rollback does not leak or prematurely release reservations.
- Shared placements preserve one reservation.
- Termination remains responsive with blocked workers.

Use controlled fake workers where appropriate.

Supplement with a bounded real PTY regression for a descendant retaining the slave, where reliably reproducible.

### Recording completeness

- Successful delivery followed by shutdown.
- Cancelled queued input without an unresolved operation.
- Shutdown with an unresolved in-flight operation.
- Partial delivery failure before shutdown.
- Writer completion racing recorder finalization.
- Writer returning after recorder finalization.
- Marker persistence under existing recording queue and shutdown behavior.
- Existing recording compatibility.

Verify that successful paste remains one logical input recording event.

## 5. Preservation requirements

Do not regress:

- FIFO ordering.
- Queue byte and operation-count bounds.
- In-flight payload accounting.
- Protocol reply reserve.
- C1 validation.
- C4 host input behavior.
- Notepad delivery-time mode validation.
- Non-blocking enqueue.
- Responsive terminal termination.
- Accurate confirmed-prefix recording.

## 6. Scope

- D1 and D2 only.
- No platform-specific asynchronous I/O.
- No new dependencies.
- No general terminal architecture redesign.
- No Linux compatibility sweep.
- No documentation reorganization.
- No expansion of docs/TERMINAL.md.
- No full regression suite.
- No push or merge.

Use `--jobs 1` for compilation and reuse the existing target directory.

Use bounded external timeouts for real PTY tests.

## 7. Deliverable

Commit the correction locally.

Report:

- Root causes and implemented corrections.
- Terminal reservation ownership and lifecycle.
- Process-wide resource bounds.
- Recording marker semantics and compatibility.
- Shutdown race handling.
- Focused regression results.
- Remaining limitations.
- Implementation SHA.
- Actual start and completion timestamps.

Leave the correction awaiting independent evaluation.

C1 through C4 remain accepted. C6 remains outside this correction.
