# Q4-P7b-C5b — Bounded asynchronous PTY input delivery

Agent: Pi
Started: 2026-12-23 20:53:09 +0800
Completed: 2026-12-23 21:28:34 +0800
Repository: black-ether/gevh
Branch: q3-terminal-recording
Baseline: eb9393f3a5b05ce8e4f70f73f6d746b5e56f3d96

## Report

Outcome: done — implemented alternative B and committed locally, awaiting independent evaluation.

What changed:
- Added one `InputDelivery` worker per terminal resource (`src/pty/delivery.rs`) with a single bounded FIFO and exclusive ownership of the portable-pty writer. Keys, clipboard paste, Notepad paste, mouse reports and protocol replies all enqueue; UI and reader threads never write synchronously or wait for capacity. Shared placements and detached/recovered terminals retain the same authority because ownership stays on `PtyTab`.
- Limits: base byte budget 16,842,752 bytes (16 MiB host paste cap + 12-byte bracketed framing + 64 KiB interactive headroom); 1024 operations; plus a dedicated protocol-reply reserve of 64 KiB and 64 operations at the FIFO tail (not priority). Queued plus in-flight payloads are accounted for all origins, including disk-loaded Notepad text (checked at maximum framed size before cloning). Excess is rejected before acceptance with existing paste/key/mouse/reply feedback.
- Input modes: C1 validation remains before acceptance. Keys, mouse and clipboard paste keep existing enqueue-time snapshot/encoding. Notepad validates before acceptance, then the writer captures a fresh emulator mode snapshot immediately before delivery, unlocks the emulator, rechecks multiline eligibility and frames from that same snapshot; rejection surfaces as feedback without writing, redirecting or appending Enter. Remaining asynchronous child-side mode-change race is documented in `src/pty/input.rs`.
- Outcomes/recording: tracks rejected-before-acceptance, queued, in-flight, written, partial, failed (including flush failure and zero write), delivery-rejected, cancelled and unknown-at-shutdown. Writer records only confirmed written prefixes using the existing recorder meaning; one successful paste is one input event. Recorder handle is attached to delivery; late writer `record_input` calls are ignored once recorder close begins, so finalized recordings are neither corrupted nor reopened.
- Lifecycle: closure stops acceptance, cancels queued operations with report, and marks any in-flight operation unknown. Idle writer joins; blocked writer is detached and registered as abandoned with retained bytes. Process-wide registry bounds live/abandoned writers to 32 (worst retained in-flight payload bounded by base budget per parked worker) and reclaims the slot when the writer exits; writer limit failure returns understandable text surfaced on terminal open/replacement. Kill/wait and master destruction stay as before; reader join is bounded to 500 ms with late output ignored after recorder close. No unsafe termination.

How:
- `src/pty/delivery.rs` (+ deterministic fake-writer tests in `src/pty/delivery/tests.rs`), `src/pty.rs`, `src/pty/input.rs`, `src/app/{terminals,notepad,terminal_recording}.rs`, real PTY/app regressions in `src/pty/paste_tests.rs` and `src/app/terminal_paste_tests.rs`.

Verification:
- `cargo check --jobs 1 --lib --bins` passed.
- Focused tests (`--jobs 1`, `--test-threads=1`): `pty::delivery::tests` 12/12; `pty::paste_tests` 11/11; `pty::recording_transport_tests` 4/4; `app::terminal_paste_tests` 7/7; `app::notepad_paste_tests` 8/8; `app::resource_lifecycle_tests` 18/18; `app::terminal_recording_tests` 15/15.
- Detached/lifecycle spot checks: `app::detached_tests` 8/9 passed; `process_and_output_survive_detachment_and_reattachment_recovers_the_terminal` failed because this Windows host's default PowerShell is treated as cmd by the pre-existing test helper (unrelated shell command syntax). `app::terminal_replace_confirmation_tests` 9/10 passed; `final_running_terminal_requires_confirmation_and_cancel_esc_leave_it_unchanged` raced PowerShell profile startup/echo in its existing fixture (command echoed before profile completed then screen reset; unrelated to input delivery).
- Baseline confirmation: existing 50 KiB long-paste fixture passed on this Windows host before edits (ConPTY pipe absorbed it, matching C5a's platform note); C5a's Linux hang remains the recorded B5 reproduction. New separate non-reading-child regression (8 MiB paste) verifies prompt enqueue, writer parking, responsive termination and process-wide resource tracking; 10,000-line fixture now uses a consuming child and verifies byte-exact one-event recording.
- Clippy run with project toolchain reported no warnings in new/changed delivery code; full `-D warnings` is blocked by pre-existing warnings in unrelated modules with Clippy 1.100. Formatting of new files is clean; repo-wide `cargo fmt --check` still has pre-existing diffs in untouched files.

Performance (release test build unless noted; enqueue completion distinguished from delivery completion):
- Small key enqueue (100): avg 583 ns, max 9.3 µs; delivery of 100 keys 226.2 µs.
- 50 KiB framed paste: enqueue 192.8 µs; delivery to consuming child 122.9 ms.
- 10,000-line (~209 KB) paste: enqueue 732.5 µs; delivery to slow consuming child 762.4 ms; byte-exact single recording event.
- Non-reading child 8 MiB paste: enqueue 15.6 ms release (256 ms debug debug-build fixture), termination 23.6 ms release (84 ms debug); child exit observed alive/dead independently at ~0.9–1.24 s while writer blocked.
- Blocked-delivery UI tick 297.2 µs, termination 62.9 ms, application shutdown 293.1 ms (debug measurement build).
- Repeated blocked-terminal termination (3 cycles × 4 MiB): each response <3 s bound (observed tens of ms); release run retained 3 abandoned workers / 12,582,948 bytes from the cycles (process total 4/20,971,568 with an earlier parked test worker), below limit 32; deterministic local-registry test verifies exact reclamation to zero and 2/2 limit rejection.

Manual Windows verification:
1. `cargo run --release --jobs 1` (or build then run `target/release/gevh.exe`), open a terminal, run PowerShell `Start-Sleep -Seconds 30`, paste an 8 MiB text from Notepad/clipboard; confirm tab switching/typing/redraw stay responsive, output reader remains alive, and recording has no input yet.
2. Terminate that terminal from the tab menu while paste is blocked; confirm return is immediate and bottom feedback reports cancelled queued/in-flight bytes rather than claiming full delivery or discard.
3. Run a consuming child (`cmd`: `findstr /r /c:.* >nul`; Git Bash: `cat >/dev/null`), paste 50 KiB and a 10,000-line note; confirm eventual byte-exact delivery and one `paste` input event in the recording with no gaps.
4. Repeat blocked terminal create/terminate until the 32-writer process bound is reached; confirm another terminal open reports the writer-limit feedback and restart gevh to recover.
5. With notepad multiline paste, verify refusal when bracketed paste is off; with bracketed paste on, queue a multiline note behind blocked input, disable bracketed paste in the child before delivery, and confirm delivery refusal feedback without redirect or appended Enter.

Left over:
- Blocking portable-pty writes have no portable cancellation/timeout; parked abandoned writers retain only the one in-flight operation and handle until the OS write returns or process exit, bounded process-wide at 32 workers (hard retained-payload ceiling ~514 MiB worst case). No platform-specific nonblocking I/O added.
- Child-side mode changes racing the final write remain (Notepad recheck narrows the window; keys/mouse/clipboard keep acceptance-time snapshots).
- A descendant that keeps the slave open could leave a bounded-wait reader detached after terminal close; late output cannot corrupt the recorder.
- Two unrelated Windows-host fixture failures noted above (PowerShell/cmd flavor and PowerShell profile timing); Linux compatibility work remains C6.

## Original prompt

# Q4-P7b-C5b — Bounded asynchronous PTY input delivery

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Accepted baseline:
`eb9393f3a5b05ce8e4f70f73f6d746b5e56f3d96` or its current descendant.


Follow AGENTS.md and Flowork.
Design reference:
"C:\Users\ncode\scripts\gev-docs\Q4-P7B-C5A-PTY-DELIVERY-DESIGN.md"

## 1. Objective

Correct the blocking PTY input delivery component of B5.

A slow, non-reading or terminated child must not freeze the workspace UI or stall terminal output processing through the input writer.

Implement alternative B from the C5a investigation, subject to the amendments below.

## 2. Delivery architecture

Introduce one dedicated input writer per terminal resource.

Replace synchronous shared writer access with a bounded FIFO delivery mechanism.

Route all existing input sources through the same delivery authority:

- Interactive keys.
- Clipboard paste.
- Notepad paste.
- Mouse reports.
- Terminal-generated protocol replies.

The UI and reader threads must never perform blocking PTY writes or wait for queue capacity.

The writer exclusively owns the underlying portable-pty writer.

Preserve ordering across accepted operations. A bracketed paste remains one logical operation, with no interleaving inside its framing.

Shared placements and detached/recovered terminals retain the same delivery authority.

Do not introduce one worker per operation.

## 3. Resource bounds and backpressure

Use a hard payload budget supporting the existing 16 MiB host paste limit plus necessary framing overhead.

Account for both queued and in-flight payloads.

Apply the limit to every input source, including disk-loaded Notepad documents.

Also bound operation count to prevent excessive allocation overhead from small operations.

Reserve a small bounded allowance for terminal protocol replies. Preserve FIFO ordering; reserved capacity must not imply priority reordering.

Reject operations that exceed available capacity before acceptance.

Surface rejection through existing feedback mechanisms.

Do not silently drop accepted operations, wait for capacity or repeatedly clone large payloads.

Document selected limits and their rationale.

## 4. Input-mode correctness

Preserve C1 content validation.

Validate paste content before acceptance.

Do not rely exclusively on an enqueue-time mode snapshot for delayed multiline Notepad delivery.

Immediately before delivering a Notepad paste:

- Capture the current input-mode snapshot.
- Recheck multiline eligibility.
- Construct framing from that same snapshot.
- Reject delivery if multiline content is no longer eligible.

Preserve destination identity.

Never redirect a rejected operation or append Enter.

Do not hold the emulator lock during blocking writes.

Document the remaining asynchronous child-side mode-change race.

Preserve existing interactive key and mouse semantics. Explain any delivery-time encoding decisions.

## 5. Delivery outcomes and recording

Distinguish:

- Rejected before acceptance.
- Accepted and queued.
- In flight.
- Successfully written.
- Partially written.
- Failed.
- Cancelled before delivery.
- Unknown delivery outcome at shutdown.

Reuse the existing recording meaning: record successfully written bytes, not attempted or merely queued input.

Preserve one logical recording event for a successfully delivered paste.

On partial failure, record only the confirmed written prefix.

Coordinate recorder lifetime with outstanding input delivery.
Do not allow a late writer to corrupt or reopen a finalized recording.
Do not claim that an unresolved in-flight operation was fully delivered or fully discarded.

Surface write failures and undelivered input through existing feedback mechanisms.
Avoid introducing an unrelated recording format redesign.

## 6. Terminal lifecycle

When a terminal closes or is terminated:

- Stop accepting input.
- Cancel queued operations.
- Report cancelled queued input.
- Preserve existing child termination semantics.
- Release idle writer workers.
- Never indefinitely join a blocked writer from the UI thread.

Observe child exit independently of whether a blocked writer returns.
Inspect the complete shutdown path, including child wait, master destruction, reader join and recorder finalization.
Moving writes off the UI thread is insufficient if termination still freezes through another blocking lifecycle operation.

Portable-pty may not provide cancellable blocking writes.

If a writer must remain parked after terminal termination:
- Retain only the resources necessary for the outstanding operation.
- Track the abandoned worker.
- Reclaim accounting when it eventually exits.
- Establish a process-wide bound preventing unlimited accumulation of abandoned workers, retained payloads and handles.
- Provide understandable feedback when the resource limit prevents creating or using another terminal.

Do not use unsafe thread termination.

If a bounded portable lifecycle cannot be implemented within this architecture, report the blocker rather than silently accepting unbounded resource leakage.

Explicit terminal termination must remain responsive even when Ctrl+C is queued behind a blocked paste.
Do not interleave control keys inside a paste.

## 7. Regression tests

Use deterministic fake writers for delivery-state and queue tests, supplemented by real PTY integration tests.

Cover:
- FIFO ordering across keys, paste, mouse and protocol replies.
- One logical paste operation without interleaving.
- Partial writes and Interrupted handling.
- Write failure and flush failure.
- Queue byte and operation-count limits.
- In-flight payload accounting.
- Protocol reply reserve and overflow.
- Rejection without recording.
- Successful and partial delivery recording.
- Recording shutdown with unresolved delivery.
- Mode change between enqueue and Notepad delivery.
- C1 unsafe-paste rejection.
- Shared placements using one delivery authority.
- Detach and recover preserving delivery order.
- Non-reading child without UI freeze.
- Slow child with eventual exact delivery.
- Child exit during blocked delivery.
- Terminal termination during blocked delivery.
- Repeated blocked-terminal creation and termination.
- Bounded abandoned-worker resources.
- Application shutdown without indefinite joins.

Use bounded external timeouts for real PTY tests.
Correct the existing long-multiline-paste fixture to use a consuming child for byte-exact delivery verification.
Add a separate non-reading-child regression that demonstrates the original production responsiveness defect is closed.
Do not simply remove or weaken the hanging test.

## 8. Performance verification

Measure:
- Enqueue latency for small interactive input.
- Enqueue latency for 50 KiB and large multiline paste.
- End-to-end delivery to a consuming child.
- UI responsiveness during blocked delivery.
- Termination latency during blocked delivery.
- Retained resources after repeated termination.

Preserve the previously accepted 10,000-line paste behavior.
Distinguish enqueue completion from actual delivery completion.
Run focused PTY, paste, recording, Notepad delivery, shared-terminal, detached-terminal and lifecycle tests.
Provide manual Windows verification steps and report actual runtime measurements where available.

## 9. Scope boundaries
- No platform-specific asynchronous I/O implementation.
- No new dependencies.
- No Windows host input parser redesign.
- No keyboard protocol negotiation.
- No terminal emulator replacement.
- No Notepad persistence changes.
- No general Linux compatibility sweep.
- No documentation reorganization.
- No unrelated refactoring.
- No full regression suite.
Do not expand docs/TERMINAL.md. Keep implementation invariants in relevant source comments and investigation evidence in the task record.
All Cargo compilation uses `--jobs 1`.
Reuse the existing target directory. Do not create additional worktrees or target directories.
Do not push or merge.

## 10. Deliverable
Commit the correction locally.
Report:
- Implemented architecture and ownership.
- Queue limits and backpressure semantics.
- Input-mode handling.
- Delivery and recording semantics.
- Shutdown and abandoned-worker resource bounds.
- Confirmed reproduction and regression results.
- Performance measurements.
- Manual Windows verification.
- Remaining platform limitations.
- Implementation SHA.
- Actual start and completion timestamps.
Leave the implementation awaiting independent evaluation.
The remaining Linux compatibility failures are assigned to C6.

## Requirements checklist

- [x] Per-terminal dedicated input writer, single exclusive portable-pty writer.
- [x] Bounded FIFO for keys, clipboard paste, Notepad paste, mouse, protocol replies.
- [x] Hard byte budget covering queued + in-flight, >=16 MiB + framing; bounded event count.
- [x] Small bounded protocol-reply reserve preserving FIFO order.
- [x] Non-blocking enqueue; upfront rejection surfaced via existing feedback.
- [x] C1 validation before acceptance; Notepad delivery-time mode snapshot/recheck/framing.
- [x] Preserve destination identity and existing key/mouse encoding semantics.
- [x] Delivery states and recording semantics incl. partial/failure/unknown/cancel.
- [x] Recorder lifetime coordinated with outstanding delivery; no late reopen.
- [x] Shutdown stops input, cancels queued, reports bytes, never UI-joins blocked writer/reader.
- [x] Process-wide bounded abandoned writers/payloads/handles with feedback.
- [x] Deterministic fake-writer tests plus real PTY regressions incl. fixed long-paste fixture and non-reading child.
- [x] Focused tests and performance measurements; Windows manual steps.
- [x] Task record completed/archived, local commit, report delivered.
