# Q4-P7b-C4 — Windows host input correctness

## Report

- Outcome: Done. Corrected B1 and the directly related Windows VT host input parser defects; the implementation awaits independent evaluation. The accepted large multiline paste performance path and C1 paste validation are unchanged.
- Confirmed root causes:
  - `parse_escape` returned `NeedMore` for a lone ESC and neither Windows `poll`/`read` nor the parser ever expired it; polling could also wait past the moment Escape should have been delivered.
  - New printable bytes were combined with an arbitrarily old pending ESC into an Alt chord because there was no monotonic arrival timestamp.
  - Two consecutive ESCs were consumed as one `Esc` event, leaving a following CSI sequence (`ESC ESC [ A`) to be decoded as literal `[` and `A`.
  - CSI scanning treated the first `0x40..=0x7e` byte as final even when it was `[` belonging to the next `ESC [ A` sequence (`ESC [ ESC [ A` dropped four bytes and emitted `A`), and unsupported/malformed CSI grammar was not recovered deterministically.
  - Incomplete control sequences had no length bound and unterminated bracketed paste had no payload bound; paste rejection had no feedback channel and could grow without limit.
  - Windows Terminal VT input sends `0x08` for both Ctrl+Backspace and Ctrl+H (legacy Crossterm distinguished them), so Ctrl+Backspace was decoded as Ctrl+h and the application/Notepad word-delete shortcut was unreachable.
- Escape disambiguation behavior and interval:
  - A lone ESC is held for `ESCAPE_DISAMBIGUATION = 40 ms`, centralized in `src/host_input.rs` and documented in `docs/TERMINAL.md`. The deadline uses monotonic `Instant`; tests drive it with simulated `Instant` values and no sleeps.
  - Complete sequences and Alt+printable bytes arriving within 40 ms decode normally. On expiry the ESC is delivered as `KeyCode::Esc` with no modifiers, without blocking for additional bytes: `poll` caps its wait at the parser deadline and returns ready once the Escape event is produced; `read` also waits no longer than the deadline. An expired ESC is flushed before newly arrived bytes are parsed, so it cannot modify a later printable.
  - `ESC ESC` emits the first Escape without consuming the second; the second resolves as Escape after the interval. This keeps consecutive Escapes distinct and makes `ESC ESC [ A` decode as Escape followed by Up.
  - Unavoidable ambiguity, documented in source and `docs/TERMINAL.md`: standalone Escape followed quickly by a printable character has the same bytes as Alt+character and decodes as Alt+character; double Escape has the same bytes as Alt+Escape and decodes as two Escapes. `ESC [`/`ESC O` is treated as an incomplete control sequence rather than an Alt prefix once recognized, and is preserved across read boundaries without the Escape timeout.
- Parser recovery rules and buffer limits:
  - CSI/SS3 parsing validates parameter/intermediate/final grammar; ESC inside a malformed sequence aborts only the prefix before ESC, preserving the next valid sequence. CAN/SUB cancel deterministically; a malformed grammar consumes through its final without leaking protocol bytes; complete unsupported sequences are dropped while following ordinary input is preserved.
  - Incomplete control sequences are capped at `MAX_CONTROL_SEQUENCE_BYTES = 256`. On overflow the buffered prefix is dropped and an overflow discard consumes through the next final byte, ESC, CAN or SUB; a new ESC starts normal parsing immediately.
  - Bracketed-paste payloads are capped at `MAX_PASTE_BYTES = 16 MiB`. An oversized/unterminated paste is discarded through `ESC[201~` while retaining only the 5-byte terminator tail, is never emitted as partial key events, reports `Paste rejected · host paste exceeds ... byte limit` through `HostInput::take_notice` to the bottom feedback line, and resumes parsing after the closing delimiter. No inactivity timeout applies to paste: the 10,000-line test advances simulated time 100 ms per 4 KiB chunk and still yields one `Event::Paste`.
- Windows modifier-key compatibility matrix (actual captures from Windows Terminal Preview 1.26.3552.0 with a VT-input Raw `ReadFile` probe, `SetConsoleMode` raw|0x200; legacy column from Crossterm 0.29 `ReadConsoleInputW` key-record mapping):

| Combination | Legacy path | Measured VT bytes | Classification / handling |
|---|---|---|---|
| Escape | Esc NONE | `1b` | Correctly represented; now decoded after 40 ms timeout |
| Alt+printable (`Alt+X`) | Char('x') ALT | `1b78` | Correctly decoded as ALT; identical to fast Esc then `x` (documented ambiguity) |
| Double Escape | two key records | `1b1b` | Decoded as two Escapes, not collapsed |
| Esc then Up | two events | `1b1b5b41` | Correctly decoded as Escape + Up after recovery fix |
| Alt+Left | Left ALT | `1b5b313b3344` (`CSI 1;3D`) | Correctly represented and decoded |
| Ctrl+Backspace | Backspace CONTROL | `08` | Not distinguishable from Ctrl+H; decoded as Backspace CONTROL (preserves word-delete shortcut) |
| Ctrl+H | Char('h') CONTROL | `08` | Shares Ctrl+Backspace bytes; owner decision if a distinct Ctrl+H is required |
| Ctrl+Enter | Enter CONTROL | `0a` | Not distinguishable from Ctrl+J; decoded Ctrl+J, forwarded to children as `0a`; no app handler |
| Ctrl+J | Char('j') CONTROL | `0a` | Same bytes as Ctrl+Enter; decoded as Ctrl+J |
| Shift+Enter | Enter SHIFT | `0d` | Not distinguishable from Enter; decoded Enter NONE; Shift+Enter previous-match shortcut cannot be preserved |
| Ctrl+Tab | Tab CONTROL | empty | Host (Windows Terminal) intercepted it in the probe; no byte delivered |
| Shift+Tab | BackTab SHIFT | `1b5b5a` (`CSI Z`) | Correctly represented and decoded |
| Ctrl+Home / Ctrl+End | Home/End CONTROL | `CSI 1;5H` / `CSI 1;5F` | Correctly represented and decoded |
| Shift+Home/End/Left/Up | modified navigation | `CSI 1;2H/F/D/A` | Correctly represented and decoded |
| Shift+PageUp | PageUp SHIFT | `CSI 5;2~` | Correctly represented and decoded |
| Ctrl+Shift+Left | Left CONTROL\|SHIFT | `CSI 1;6D` | Correctly represented and decoded |
| Alt+Backspace | Backspace ALT | `1b7f` (`ESC DEL`) | Correctly represented and decoded |
| CSI-u / modifyOtherKeys | unsupported | not emitted by measured default host | Not negotiated; unsupported complete sequences dropped without printable leakage |

- Production changes:
  - `src/host_input.rs`: added monotonic escape deadline state and `push_at`/`advance_at`/`deadline`; bounded CSI/SS3 recovery; bounded control overflow discard; bounded paste accumulation with rejection notice and tail-only discard; `take_notice`; Windows poll/read deadline-aware waiting and notice collection; Ctrl+Backspace/LF/Enter ambiguity decoding as documented; 19 focused parser tests.
  - `src/main.rs`: pumps host notices into application feedback.
  - `src/app.rs`: added `App::show_feedback` for host notices.
  - `docs/TERMINAL.md`: documented Escape interval/ambiguity, parser limits/rejection behavior, and measured Windows modifier matrix.
- Regression tests and results:
  - Baseline reproduction before correction: `baseline_reproduction_lone_escape_stalls` failed (`[]`), `baseline_reproduction_double_escape_is_collapsed` failed (1 Escape instead of 2), `baseline_reproduction_escape_then_arrow_is_corrupted` failed (`[Esc, Char('['), Char('A')]` instead of `[Esc, Up]`), `baseline_reproduction_malformed_csi_does_not_eat_next_sequence` failed (`[Char('A')]` instead of `[Up]`).
  - After correction, focused tests on the default backend with existing target and `--jobs 1`: `host_input::tests` 19 passed (lone ESC timeout, before/after-timeout printable including split UTF-8, double ESC, ESC+arrow, fragmented sequences, malformed CSI recovery, unsupported complete sequences, control buffer limit, unterminated paste limit, oversized paste recovery, 10,000-line paste across simulated time, UTF-8 chunks, split paste delimiters, mouse/focus forms, supported modifier sequences); `pty::input::tests` 3 passed; `pty::paste_tests` 5 passed with the known hanging `long_multiline_paste_is_one_framed_write_and_one_recording_event` skipped; `app::notepad_paste_tests` 8 passed; `app::terminal_paste_tests` 2 passed; `app::notepad_usability_tests` 9 passed; `app::search_tests` 11 passed; `app::shortcut_tests` 6 passed. All passed (63 focused tests, 0 failed).
  - `cargo check --jobs 1 --all-targets` passed. `git diff --check` clean; `rustfmt --check src/host_input.rs` clean. Repository-wide strict Clippy still fails on pre-existing unrelated findings in `ui.rs`, `session/*`, and other files; no Clippy finding was reported in touched files. Non-Windows `HostInput` delegation is unchanged.
- Manual Windows verification results and steps:
  - Performed: actual Windows Terminal host byte capture via a foreground-checked new `wt.exe` window running a Python VT-input probe and key injection for all combinations in the matrix; captured bytes are recorded above. Alt+Esc was not injected because it is an OS window-switch shortcut; its ambiguous `1b1b` encoding is documented. Ctrl+Tab produced no bytes at the application because the host handled it. Full gevh UI acceptance below was not physically executed in this environment; only the host byte capture and synthetic parser tests were run.
  - Steps using the actual Windows terminal host: build/run `cargo build --release --jobs 1 --bin gevh` then `target\release\gevh.exe` in Windows Terminal. (1) Open Settings or a dialog with F12/menu, press Esc once and confirm it closes promptly; open/close twice to confirm repeated Escapes are distinct. (2) Exercise Alt shortcuts (`Alt+Z`, `Alt+L`, `Alt+J`, `Alt+W`), then focus a shell and press Esc followed by an arrow; confirm Esc reaches the child and the arrow moves without literal `[A` injection. (3) In Notepad verify Ctrl+Backspace word delete, Ctrl+Home/End, Shift+Home/End/Left/Right/Up/Down selection, Shift+Tab/BackTab, Ctrl+S/A/C/X/Z/Y and multiline editing; note Shift+Enter cannot be distinct from Enter under this protocol. (4) In a shell verify terminal mouse click/drag/wheel and Ctrl+C (with and without a selection), plus Ctrl+G then Ctrl+C quit. (5) Copy a synthetic 10,000-line prompt from outside gevh and paste into Pi/Codex and into Notepad; confirm one logical multiline paste with no early submit and unchanged text. (6) Paste synthetic unsafe content containing `ESC[201~`, `0x03`, `ESC` and DEL into Notepad/terminal and confirm C1 refusal feedback with zero writes; paste a synthetic >16 MiB payload to confirm `Paste rejected · host paste exceeds ...` feedback and no truncated key injection. (7) Use a raw VT receiver to inspect Ctrl+Backspace/Ctrl+H, Ctrl+Enter/Ctrl+J, Shift+Enter and Ctrl+Tab bytes against the matrix; do not expect distinctions the host does not provide.
- Unavoidable protocol limitations and unresolved shortcut decisions:
  - Fast Esc+printable is indistinguishable from Alt+printable; double Esc is indistinguishable from Alt+Esc.
  - Ctrl+Backspace and Ctrl+H share `0x08`; this correction prioritizes Ctrl+Backspace so the existing Notepad/prompt word-delete shortcut is reachable. Owner decision if Ctrl+H must remain distinct.
  - Shift+Enter shares `0x0d` with Enter, so the existing Notepad/search Shift+Enter previous-match shortcut cannot be preserved without a negotiated keyboard protocol; owner decision whether to rebind or accept. Ctrl+Enter shares `0x0a` with Ctrl+J and has no application handler. Ctrl+Tab was intercepted by the measured Windows Terminal host. CSI-u/modifyOtherKeys are not negotiated and unsupported complete sequences are dropped. No speculative protocol negotiation or shortcut remapping was introduced.
  - B5 and async PTY writes remain out of scope. No Windows application-level manual UI acceptance was claimed beyond the host byte probe; synthetic parser tests cover the decode contract.
- Implementation SHA: reported in closing reply after local commit.
- Started: 2026-12-23 20:05:56 +0800
- Completed: 2026-12-23 20:20:30 +0800

Agent: Pi (DeepSeek-V4.1-Flash-1214)

## Original prompt

# Q4-P7b-C4 — Windows host input correctness

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Accepted starting implementation:
`4bd9fe05bb9fb1e07f667ab615e7634d69ae35c0` or its current descendant.

Evaluation reference:
`Q4-P7B-EVALUATION.md`

Follow AGENTS.md and Flowork.

## 1. Objective

Correct blocking finding B1 and directly related Windows VT host input parser defects identified during Q4-P7b.

Preserve the accepted multiline paste performance improvement and C1 paste safety guarantees.

Do not redesign terminal input delivery or introduce asynchronous PTY writes.

## 2. Confirmed findings

In `src/host_input.rs`:

- A lone ESC remains buffered indefinitely because parse_escape returns NeedMore and the polling path never resolves it.
- A subsequent printable character can incorrectly combine with the pending ESC into an Alt-modified event.
- Consecutive ESC sequences can consume or corrupt subsequent valid sequences.
- Malformed CSI sequences can consume bytes belonging to the next valid sequence.
- Incomplete escape sequences and unterminated bracketed paste can accumulate without an explicit bound.
- Some modifier combinations may no longer be distinguishable through Windows VT input.

Reproduce the confirmed parser defects before correcting them.

## 3. Escape disambiguation

Implement bounded Escape disambiguation using the existing input polling architecture.

Required behavior:

- A standalone ESC produces one Escape key event after a short bounded interval.
- Complete escape sequences received within that interval decode normally.
- Alt-modified printable input remains supported.
- Consecutive Escape events are not silently collapsed.
- ESC followed by a valid arrow or other recognized sequence preserves both intended events where distinguishable.
- An expired pending ESC cannot modify a later unrelated printable character.
- Polling must remain responsive and must not block waiting for additional bytes.

Use a monotonic clock.

Keep the disambiguation interval centralized and documented. Select it based on actual input behavior and responsiveness rather than introducing a user-facing setting in this correction.

Document unavoidable ambiguity between standalone Escape and Alt-prefixed input.

## 4. Parser recovery and buffering

Correct malformed-sequence recovery.

- Malformed or unsupported sequences must not consume subsequent valid independent sequences.
- Preserve incomplete valid sequences across read boundaries.
- Do not emit unsupported protocol bytes as accidental printable input.
- Recover deterministically from malformed input.
- Bound incomplete control-sequence buffering.
- Bound unterminated bracketed-paste accumulation.
- Never deliver a truncated or partially recovered bracketed paste as ordinary key events.
- Report rejected oversized or malformed paste where practical.

Choose and document reasonable buffer limits.

Preserve legitimate large multiline paste, including the previously verified 10,000-line use case.

Do not introduce a short inactivity timeout that incorrectly rejects legitimate large paste arriving across multiple reads.

## 5. Windows modifier-key investigation

Inspect actual Windows VT input behavior rather than assuming that all legacy Crossterm key combinations have distinct VT encodings.

Compare the previous legacy input path and current VT path for:

- Escape and Alt combinations.
- Ctrl+Backspace.
- Ctrl+Enter and Shift+Enter.
- Ctrl+Tab and Shift+Tab.
- Ctrl+Home and Ctrl+End.
- Shift-modified navigation.
- Existing application shortcuts using these combinations.

Inspect CSI modifier forms, CSI-u and modifyOtherKeys only where supported by the actual host input environment.

Classify each combination as:

- Correctly represented and decoded.
- Distinctly represented but incorrectly decoded.
- Not distinguishable under the current input protocol.
- Unverified on the available host.

Correct decoding defects for sequences the host actually provides.

Do not invent distinctions between identical byte sequences.

Do not introduce speculative terminal keyboard protocol negotiation or broadly remap application shortcuts.

Report any important shortcut that cannot be preserved under the current protocol as an explicit owner decision.

## 6. Regression coverage

Add focused deterministic parser tests for:

- Lone ESC followed by timeout.
- ESC followed by a printable character before timeout.
- ESC followed by a printable character after timeout.
- Double Escape.
- ESC followed by a complete arrow sequence.
- Valid sequences fragmented across multiple reads.
- Malformed CSI followed by a valid CSI sequence.
- Unsupported complete sequences followed by ordinary input.
- Incomplete sequence buffer limits.
- Unterminated bracketed paste buffer limits.
- Recovery after rejected oversized paste.
- Large valid multiline paste.
- UTF-8 split across read boundaries.
- Bracketed paste delimiters split across read boundaries.
- Existing mouse, focus and resize behavior.
- Supported modifier-key sequences.

Prefer deterministic simulated time over real sleeps for parser timeout tests.

Verify that accepted paste content still reaches the existing delivery path as one Event::Paste, without unintended Enter events or per-character delivery.

Verify that C1 unsafe-paste rejection remains intact.

Run focused host-input, terminal-input, paste and directly affected application input tests.

Do not run the known hanging long-multiline PTY write test. Blocking writes remain assigned to C5.

## 7. Manual Windows verification

Provide reproducible verification steps using the actual Windows terminal host.

Include:

- Escape closing application dialogs immediately enough for normal use.
- Repeated Escape.
- Alt shortcuts.
- Arrow keys following Escape.
- Notepad navigation and editing shortcuts.
- Terminal mouse interaction.
- Ctrl+C and other interactive control keys.
- Large multiline clipboard paste into an agent harness.
- Large multiline paste into Notepad.
- Safe rejection of malformed or oversized paste.

Where possible, capture actual input bytes for ambiguous modifier combinations.

Do not claim runtime verification for combinations that were only tested synthetically.

## 8. Scope boundaries

- No asynchronous PTY writer.
- No shell execution lifecycle redesign.
- No changes to C1 paste validation policy.
- No Notepad persistence changes.
- No Linux compatibility sweep.
- No general terminal keyboard protocol redesign.
- No new dependencies unless explicitly approved.
- No unrelated refactoring.
- No full regression suite.

Preserve Windows console mode restoration and the existing legacy fallback.

Non-Windows input behavior must remain unchanged.

All Cargo compilation uses `--jobs 1`.

Reuse the existing target directory. Do not create additional worktrees or target directories.

Do not push or merge.

## 9. Deliverable

Commit the correction locally.

Report:

- Confirmed root causes.
- Escape disambiguation behavior and selected interval.
- Parser recovery rules and buffer limits.
- Windows modifier-key compatibility matrix.
- Production changes.
- Regression tests and results.
- Manual Windows verification results or steps.
- Unavoidable protocol limitations and unresolved shortcut decisions.
- Implementation SHA.
- Actual start and completion timestamps.

Leave the implementation awaiting independent evaluation.

B5 remains outside this correction.

C1, C2 and C3 remain accepted.

## Requirements checklist

- [x] Reproduce confirmed parser defects before correcting them.
- [x] Bounded Escape disambiguation with centralized documented monotonic interval.
- [x] Standalone ESC, Alt printable, double ESC, ESC+arrow behavior; expired ESC cannot modify later printable.
- [x] Non-blocking responsive polling.
- [x] Malformed/unsupported sequence recovery without consuming later valid input or injecting printable bytes.
- [x] Bound incomplete control buffer and unterminated paste; report rejected oversized/malformed paste; never emit partial paste as keys.
- [x] Preserve large valid multiline paste (including 10,000 lines) without inactivity timeout.
- [x] Inspect actual Windows VT input and compare legacy path for listed modifier combinations; classify and fix decoding defects actually provided.
- [x] Focused deterministic regression tests listed in section 6, simulated time, paste/C1 intact.
- [x] Run focused host-input, terminal-input, paste, affected app input tests; skip hanging long PTY write test.
- [x] Manual Windows verification steps/results with actual byte captures where possible.
- [x] Preserve console mode restoration/legacy fallback/non-Windows behavior; no scope creep; --jobs 1 existing target.
- [x] Local commit with report, root causes, interval, limits, compatibility matrix, tests, limitations, SHA, timestamps.
