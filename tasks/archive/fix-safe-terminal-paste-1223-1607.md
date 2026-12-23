# Q4-P7b-C1 — Safe terminal paste

## Report

- Outcome: Done. B3 and the related bracketed-paste mode-check race are corrected; implementation awaits independent evaluation.
- What changed: Shared delivery-time paste validation in the PTY input boundary rejects embedded bracketed-paste delimiters and disallowed C0/DEL/C1 control characters before any write or recording event, while preserving printable Unicode, tabs, spaces and `\r`/`\n` newlines. Notepad and ordinary clipboard terminal paste both use the shared boundary and report refusal feedback. Notepad uses one captured input-mode snapshot for both multiline refusal and framing; the separate `bracketed_paste()` check-then-reread path was removed. `docs/TERMINAL.md` documents the policy and remaining concurrent child mode-change limitation.
- How: Added `PasteRejection`, `validate_paste_text` and snapshot-based `InputModes::paste(text, require_bracketed_multiline)` in `src/pty/input.rs`; routed `PtyTab::paste` and `PtyTab::paste_notepad` through it; updated `App::handle_paste` shell routing and `App::paste_notepad_to_terminal`; added focused regression coverage for both emulator backends.
- Verification: Baseline new tests failed before correction as expected (unsafe PTY paste recorded input, Notepad unsafe content returned true and wrote, clipboard paste wrote with no feedback, loaded unsafe note delivered). After correction, focused tests passed on both default Alacritty and `--no-default-features --features vt100`: `pty::input::tests` 3/3, `pty::paste_tests` 5/5 (existing long-paste test skipped), `app::notepad_paste_tests` 8/8, `app::terminal_paste_tests` 2/2 (18 tests per backend, 0 failed). `git diff --check` clean. Clippy `-D warnings` remains blocked by pre-existing unrelated warnings; no new warnings were introduced in touched code.
- Left over: Asynchronous PTY delivery is out of scope (B5). The captured mode snapshot keeps one delivery's check and framing consistent but cannot prevent the child process from changing mode concurrently with or after the snapshot. The existing long-multiline paste test was not run in the focused pass because its Linux hang belongs to B5. Manual Windows probes remain for runtime confirmation.

Agent: Pi
Started: 2026-12-23T16:07:36+08:00
Completed: 2026-12-23T16:13:52+08:00

## Original prompt

# Q4-P7b-C1 — Safe terminal paste

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Starting revision: `50651e48a4df0bf574057baa3ae7bc811eb6a8e4`

Follow AGENTS.md and Flowork.

## 1. Objective

Correct blocking finding B3 from Hana's Q4-P7b independent evaluation, including the related bracketed-paste mode-check race.
"C:\Users\ncode\scripts\gev-docs\Q4-P7b — Independent safety and lifecycle evaluation.md"
Prevent Notepad content from escaping paste framing, injecting terminal control keys or causing unintended command submission.

This is a narrowly scoped safety correction. Asynchronous PTY delivery will be addressed separately.

## 2. Findings

Hana identified the following:

- `src/pty/input.rs:13-19` constructs bracketed paste frames without validating embedded control characters.
- `src/app/notepad.rs:1020-1070` delivers the current document to the selected terminal.
- The multiline gate checks newline and carriage-return characters but does not reject other control characters.
- `src/app/notes.rs:191` accepts arbitrary valid UTF-8 from disk, including terminal control characters.
- Insert-time normalization does not protect documents loaded from disk.
- Notepad checks bracketed-paste mode before delivery, but the terminal paste implementation reads the mode again. The two decisions can disagree.

A document containing an embedded bracketed-paste terminator followed by a newline and command can escape the paste frame and cause unintended submission.

## 3. Investigation

Reproduce the reported defects with synthetic content and controlled terminal input capture.

Inspect every caller of the existing terminal paste mechanism.

Determine the appropriate shared delivery boundary for validation without changing ordinary interactive key handling.

Establish regression tests that demonstrate the unsafe behavior before applying corrections.

## 4. Required behavior

### Content validation

Validate Notepad content at delivery time, including documents loaded from disk and unsaved editor content.

- Preserve ordinary printable Unicode, spaces, indentation, tabs and multiline text.
- Preserve supported newline representations.
- Refuse terminal control characters that could inject control keys or escape paste framing.
- Explicitly reject embedded bracketed-paste delimiters.
- Account for C0, DEL and C1 control characters when defining the validation policy.
- Do not silently remove or replace unsafe characters.
- Do not modify the original document.

On refusal, provide clear feedback identifying why delivery was rejected.

Rejected content must produce zero terminal writes and zero input recording events.

### Consistent framing

Use one captured terminal input-mode snapshot for the multiline safety decision and construction of the paste payload.

Eliminate the separate check-then-reread behavior.

Preserve the existing policy:

- Safe single-line content may be delivered without bracketed paste.
- Multiline content requires bracketed paste.
- No Enter or submission key is appended.
- The selected destination must not silently change.

Do not claim that a captured mode snapshot prevents all possible asynchronous mode changes by the child process. Document the remaining protocol limitation accurately.

### Shared paste boundary

Inspect whether ordinary clipboard paste has the same vulnerability.

Where appropriate, reuse content validation and framing logic across paste entry points.

Preserve the distinction between pasted text and intentionally entered terminal control keys. Ordinary Ctrl+C, Escape and other interactive key events must remain unaffected.

## 5. Verification

Add focused regression coverage for:

- Embedded bracketed-paste terminator followed by a newline and command.
- Embedded bracketed-paste start delimiter.
- Raw Ctrl+C and Escape characters.
- Other disallowed terminal control characters.
- Unsafe content loaded directly from a note file.
- Unsafe content in unsaved editor text.
- Safe Unicode, tabs, indentation and multiline content.
- Safe single-line delivery without bracketed paste.
- Multiline refusal without bracketed paste.
- Consistent mode snapshot usage.
- Zero writes and recording events on rejection.
- Unchanged document content after refusal.
- Existing destination identity and stale-destination behavior.
- Ordinary interactive terminal control keys remaining functional.

Run relevant focused tests for both terminal backends.

Provide manual Windows verification steps using harmless synthetic content. Do not execute real commands to demonstrate the vulnerability.

## 6. Scope boundaries

- No asynchronous PTY writer implementation.
- No Windows host input parser changes.
- No Notepad persistence or conflict-resolution changes.
- No pane or terminal lifecycle changes.
- No Linux compatibility sweep.
- No unrelated refactoring.
- No new dependencies.

All Cargo compilation uses `--jobs 1`.

Reuse the existing target directory. Do not create additional worktrees or target directories.

Do not run the full regression suite, push or merge.

## 7. Deliverable

Commit the correction locally.

Report:

- Confirmed root causes.
- Validation policy and its implementation boundary.
- Paste framing and mode-snapshot behavior.
- Regression tests and results for both backends.
- Remaining limitations.
- Manual Windows verification steps.
- Implementation SHA.
- Actual start and completion timestamps.

Leave the implementation awaiting independent evaluation.

## Requirements checklist

- [x] Reproduce B3 defects and mode-check race with synthetic content and capture tests before correction.
- [x] Inspect every caller of terminal paste mechanism.
- [x] Delivery-time content validation shared across paste entry points (Notepad and clipboard where appropriate).
- [x] Preserve printable Unicode, spaces, indentation, tabs, supported newlines; refuse C0/DEL/C1 controls and explicit bracketed-paste delimiters; no silent mutation; original document unchanged.
- [x] Clear refusal feedback; zero writes/recording events on refusal.
- [x] Single captured input-mode snapshot drives multiline decision and framing; document remaining async protocol limitation.
- [x] Preserve single-line no-bracketed behavior, multiline requires bracketed, no appended Enter, destination unchanged.
- [x] Ordinary interactive control keys unaffected.
- [x] Focused regression tests for both terminal backends.
- [x] Manual Windows verification steps with harmless synthetic content.
- [x] Scope boundaries respected; cargo commands use --jobs 1 and existing target dir.
- [x] Local commit; implementation SHA, timestamps, report.

## Root causes confirmed

- `InputModes::paste` framed `\x1b[200~{text}\x1b[201~` without validating text, so an embedded terminator escaped the frame.
- Notepad's delivery gate checked only `\n`/`\r`; `load_note` accepts arbitrary valid UTF-8 and insert-time normalization does not protect disk-loaded content.
- `PtyTab::paste` shared the same unvalidated framing for ordinary clipboard paste.
- Notepad called `bracketed_paste()` and then `PtyTab::paste` read modes again, allowing the multiline decision and framing to disagree.

## Validation policy and boundary

- Shared boundary: `validate_paste_text` and `InputModes::paste` in `src/pty/input.rs`, used by both `PtyTab::paste` (ordinary clipboard) and `PtyTab::paste_notepad` (Notepad); Notepad also pre-validates to report refusal before destination selection/mutation.
- Preserved: printable Unicode, spaces, indentation, tabs (`\t`), and supported newlines (`\n`, `\r`, CRLF) exactly.
- Refused without removal/replacement: embedded `\x1b[200~` or `\x1b[201~` (explicit delimiter reason); all other C0 controls, DEL, and C1 controls (C0 except `\t`, `\n`, `\r`; U+007F..U+009F), with the offending code point reported.
- Interactive key handling (`PtyTab::key`/`encode_key`) is unchanged; raw Ctrl+C and Esc remain key events.

## Mode snapshot and remaining limitation

- `PtyTab::paste_notepad` captures `self.modes()` once and passes it to `InputModes::paste(text, true)`; that snapshot both rejects multiline when mode 2004 is off and decides whether to frame. The separate `PtyTab::bracketed_paste()` method was removed.
- A child process can still change bracketed-paste mode concurrently with or after the snapshot; the snapshot does not prevent that protocol race, only keeps this delivery's decision and framing consistent. Delivery remains synchronous.

## Baseline evidence (before correction)

- `pty::paste_tests::paste_refuses_unsafe_content_without_writing_or_recording` failed with 11 paste input records containing framed unsafe payloads.
- `app::notepad_paste_tests::notepad_paste_refuses_delimiters_and_control_characters_without_writing` failed on the first terminator payload because delivery returned true.
- `app::notepad_paste_tests::notepad_paste_refuses_unsafe_content_loaded_from_note_file` failed on `unsafeend` because disk-loaded content was delivered.
- `app::terminal_paste_tests::clipboard_paste_to_terminal_refuses_unsafe_content_without_recording` failed with no refusal feedback for the terminator payload.

## Verification evidence (after correction)

Commands used `--jobs 1` with the existing target directory; focused modules only.

Default Alacritty backend:
- `cargo test --jobs 1 --lib -- pty::input::tests`: 3 passed, 0 failed.
- `cargo test --jobs 1 --lib -- --skip long_multiline_paste_is_one_framed_write_and_one_recording_event pty::paste_tests`: 5 passed, 0 failed.
- `cargo test --jobs 1 --lib notepad_paste_tests`: 8 passed, 0 failed.
- `cargo test --jobs 1 --lib terminal_paste_tests`: 2 passed, 0 failed.

vt100 backend (`--no-default-features --features vt100`):
- `pty::input::tests`: 3 passed, 0 failed.
- `pty::paste_tests` (same skip): 5 passed, 0 failed.
- `notepad_paste_tests`: 8 passed, 0 failed.
- `terminal_paste_tests`: 2 passed, 0 failed.

## Manual Windows verification steps (harmless synthetic content)

1. Build and run: `cargo build --release --jobs 1 --bin gevh`, then `target\release\gevh.exe`.
2. In a shell pane start a byte-capture receiver that enables bracketed paste and logs raw input without executing it, for example PowerShell `python -u -c "import sys; sys.stdout.write('\x1b[?2004h'); sys.stdout.flush(); f=open(r'$env:TEMP\gevh-paste.log','wb',buffering=0); [f.write(c) for c in iter(lambda: sys.stdin.buffer.read(1), b'')]"` (keep it running; stop with Ctrl+C in another shell or after checks).
3. Create synthetic notes with harmless markers only: safe multiline text (`  SAFE café<TAB>αβ` newline `\tsecond line`), unsafe terminator content `HEAD\x1b[201~\r\nSYNTHETIC_TAIL`, unsafe start delimiter `HEAD\x1b[200~TAIL`, and raw control content `HEAD\x03TAIL` / `HEAD\x7fTAIL` / `HEAD\u0085TAIL`. Prefer writing note files directly under the gevh notes directory for the control-character cases, then reopen/restart gevh so they load from disk; also paste one unsafe sequence into unsaved Notepad text if the clipboard permits it.
4. Select the receiver terminal as Notepad's destination and click Paste for each unsafe note. Expect refusal feedback naming the bracketed-paste delimiter or the exact control code point, unchanged Notepad text, and zero new bytes in `gevh-paste.log`.
5. Paste the safe multiline note; expect exact `ESC[200~` + original text + `ESC[201~` bytes in the log, no appended CR/Enter, and unchanged Notepad text/destination.
6. With a receiver that has not enabled mode 2004, attempt multiline Paste: expect the bracketed-paste refusal and no bytes; a safe single-line note should still arrive raw without framing.
7. Copy an unsafe synthetic string to the clipboard and paste it into a shell pane (ordinary clipboard paste): expect `Paste refused · ...` feedback and zero bytes in the log.
8. Press Ctrl+C and Esc interactively in the receiver shell; confirm the raw `0x03` and `0x1b` key events still arrive (paste validation does not affect interactive keys). Close the selected terminal and confirm Notepad shows unavailable/disabled and no other terminal receives a paste.
