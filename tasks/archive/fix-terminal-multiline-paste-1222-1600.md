# Fix terminal multiline paste correctness and performance

## Report

- Outcome: Done. Corrected the Windows outer-terminal input path that converted multiline pastes into per-key events and synthetic Enter submissions; the existing inner PTY paste path now receives one logical paste event and respects each child terminal's negotiated bracketed-paste mode.
- What changed:
  - Added `src/host_input.rs`: on Windows, enables `ENABLE_VIRTUAL_TERMINAL_INPUT` when supported, reads the outer VT byte stream with `ReadFile`, and incrementally parses bracketed paste (`CSI 200~ ... CSI 201~`) as one `Event::Paste` across arbitrary read chunks. Also parses ordinary keys, UTF-8/Unicode, SGR/normal/RXVT mouse and focus events, polls host resize, and falls back to Crossterm if VT input is unavailable. Mouse capture switches to ANSI SGR sequences on the VT path.
  - Wired `HostInput` into `src/main.rs` startup/cleanup and the event loop.
  - Preserved `PtyTab::paste` as the reusable single-write/single-flush delivery mechanism; existing child-mode tracking selects framed or raw payloads.
  - Added focused regressions in `src/host_input.rs`, `src/pty/paste_tests.rs`, and `src/app/terminal_paste_tests.rs`; documented the Windows host input path in `docs/TERMINAL.md`.
- How (root cause):
  - The pre-existing PTY paste code was already one write/flush and already respected mode 2004 on both Alacritty and vt100; the pre-Alacritty backend used the same paste logic, so the backend migration was not the cause.
  - On Windows, Crossterm 0.29 reads legacy console input records via `ReadConsoleInputW`, not the VT input stream. The host terminal's bracketed paste markers were stripped by the console host, and a controlled ConPTY probe observed each pasted character as a `KEY_EVENT_RECORD` and each newline as `VK_RETURN` (`K:1:13:0x8000a`). Crossterm therefore emitted per-key events, `encode_key` turned newline Enter keys into `\r`, and `main` called `Tab::key` once per character (one write, one flush, one recording event, one redraw per key). The child never received one paste operation and Pi/Codex treated newlines as submissions.
  - With `ENABLE_VIRTUAL_TERMINAL_INPUT` and `ReadFile`, the same ConPTY probe observed raw `\x1b[200~alpha\nbeta\x1b[201~`, which the new parser turns into one `Event::Paste`; `PtyTab::paste` then emits one framed or raw write/flush according to the child's negotiated mode.
- Before/after input path:
  - Before (Windows external/Notepad paste): outer terminal -> ConPTY strips paste markers -> Crossterm `ReadConsoleInputW` -> N `Event::Key` (newlines become `KeyCode::Enter`) -> `main` redraws per key -> `PtyTab::key` -> `encode_key` -> N `write()` + `flush()` + N recorder input events (queue saturation gaps) -> child receives per-character stream with CR submission keystrokes.
  - After: outer terminal -> VT input bytes -> `HostInput`/`InputParser` buffers until `CSI 201~` -> one `Event::Paste` -> `App::handle_paste` routes once to focused shell -> `PtyTab::paste` reads child modes -> one framed `CSI 200~payloadCSI 201~` (mode 2004) or exact raw payload -> one `write()` + `flush()` + one recorder input event -> one redraw. Ordinary keys still follow `send_terminal_key`/`PtyTab::key`.
- Before/after measurements (same synthetic payload family: repeated block with blank lines, indentation, tabs, BMP Unicode `café`/`αβ`; tested at 1 KiB / 10 KiB / 50 KiB bytes):
  - Before (demonstrated Windows per-key path): 982 / 9,796 / 48,974 incoming key events and PTY write+flush operations; sequential write-loop time 4.23 ms / 34.5 ms / 170.4 ms (excludes per-key UI redraws); recording retained 392 / 476 / 1,245 key records and produced 170 / 1,057 / 5,207 `recording_gap` records dropping 590 / 9,320 / 47,729 events; 42 / 444 / 2,226 newlines were converted to synthetic `\r` Enter keystrokes; controlled child received exact bytes only because the simulation intentionally converted LF to CR.
  - Before, explicit `Event::Paste` path (already present inner path): 1 event, 1 write+flush, 0 gaps, exact framed bytes (1,036 / 10,252 / 51,212 bytes), write time 31.6 µs / 14.4 ms / 278.8 ms (50 KiB timing varies with ConPTY drain).
  - After (outer VT parser + paste delivery): 1 outer paste event for every size; parser 0.30 ms / 0.36 ms / 1.88 ms for 1/10/50 KiB in 4 KiB chunks; 1 PTY write+flush, 0 recording gaps, exact framed bytes delivered (1,036 / 10,252 / 51,212 bytes); PTY write time 37 µs / 22.4 ms / 179.9 ms. Controlled Python/ConPTY receiver matched expected bytes exactly for all three sizes.
- Verification:
  - Contained ConPTY probe verified both the old defect (per-character `KEY_EVENT_RECORD` plus `VK_RETURN` and stripped 200~/201~) and the corrected end-to-end path (one exact `Event::Paste` from bracketed VT input).
  - Default backend focused tests passed (`--jobs 1`): `host_input::tests` 3 passed; `pty::input::tests` 2 passed; `pty::paste_tests` 3 passed; `app::terminal_paste_tests` 1 passed. Covered mode enabled/disabled/changes, exact payload preservation, long multiline paste, Unicode/tabs/blank lines, multi-pane destination and differing modes, no synthetic submission, recording compatibility, and ordinary key encoding.
  - vt100 backend focused tests passed (`--no-default-features --features vt100 --jobs 1`): same 3 + 2 + 3 + 1 tests passed.
  - `cargo check --locked --offline --all-targets --jobs 1` passed on the default backend. `rustfmt` applied to touched files; repository-wide `cargo fmt --check` still reports pre-existing formatting differences in unrelated files (`src/app/input_mouse.rs`, `src/app/notepad.rs`, `src/app/notepad_tests.rs`).
- Manual Windows verification steps (not physically performed by this task):
  1. Build `cargo build --release --locked --jobs 1 --bin gevh` and run `target\release\gevh.exe` in Windows Terminal. Use synthetic 60+ line text with blank lines, tabs, indentation, BMP Unicode and emoji.
  2. Pi: run `pi` in a shell pane, paste the prompt from external clipboard and then from gevh Notepad copy; confirm the entire prompt stays in the single editable input (scroll inside input), no line-by-line arrival, no execution or steering messages until explicitly submitting with Pi's normal submit key.
  3. Codex: run `codex`, paste the same prompt both ways; confirm it remains one editable composer input and no turn starts until explicit Enter; check no steering messages.
  4. Git Bash: run a Git Bash shell, paste multiline text into an interactive command/editor; verify it arrives once and preserves tabs/blank lines. If the shell does not negotiate mode 2004, verify it receives the raw payload with raw LF semantics (no injected bracketed markers).
  5. PowerShell: run `pwsh`/PowerShell with PSReadLine, paste multiline text; verify it remains one editable buffer where bracketed paste is negotiated, and compare raw behavior if mode 2004 is not requested.
  6. gevh Notepad: open a Notepad tab, paste the synthetic prompt (verify exact text), Ctrl+A/Ctrl+C, focus the Pi/Codex terminal, Ctrl+V; confirm one logical paste and no early submission.
  7. External clipboard: copy the same prompt from outside gevh and paste directly with Windows Terminal Ctrl+V into Pi/Codex, Git Bash and PowerShell; repeat with two split panes (one mode-2004 child and one without) to confirm destination and per-pane mode handling.
- Time spent by phase (approx.): investigation, ConPTY probes and baseline measurements 8 min; implementation and wiring 6 min; focused tests, vt100 check and after measurements 12 min; record and close 2 min (about 28 min total; target 10–20 min exceeded due to feature-change rebuilds).
- Left over / limitations:
  - Physical manual acceptance above remains for the user; only deterministic ConPTY/host and controlled child probes were run here.
  - Legacy Windows consoles that cannot enable `ENABLE_VIRTUAL_TERMINAL_INPUT` fall back to Crossterm's legacy input and therefore retain the old bracketed-paste limitation.
  - The Python child probe under ConPTY converted emoji to replacement characters in its raw console input; gevh parser/recording tests cover emoji preservation at the gevh boundary, and real agent Unicode behavior should be confirmed manually.
  - Full regression suite and Clippy were not run per task constraints.
  - `docs/Flowork.md` has an unrelated pre-existing uncommitted edit that was left untouched and not included in the task commits.

Agent: Pi

Started: 2026-12-22T16:00:43+08:00

Implementation commit: c7b8630eae9fcaf16d9bc6dbefc40545a9687686
Completed: 2026-12-22T16:24:59+08:00

## Original prompt

# Q4-P6h — Terminal multiline paste correctness and performance

Repository: `black-ether/gevh`

Branch: `q3-terminal-recording`

Starting implementation: `fd0a2c92934657c0a3e4aad003a8884acddd8f78`

Follow FLOWORK.md.

## Observed defects

Pasting a long multiline agent prompt into Pi running inside gevh causes two problems:

1. The prompt appears to arrive slowly, line by line.
2. Pi submits individual lines as separate messages. Execution begins before the complete prompt arrives, and subsequent lines become steering messages.

The defect reproduces both when copying from gevh Notepad and when pasting directly from an external clipboard into the gevh terminal.

Notepad is not required to reproduce it.

## Objective

Identify and correct the terminal paste path so multiline prompts arrive efficiently as one logical paste operation, respecting the receiving application's negotiated terminal input mode.

This is a prerequisite for future Notepad-to-agent Send functionality.

## 1. Investigation

Trace the complete paste path:

- Outer terminal input and bracketed-paste negotiation.
- Crossterm paste and keyboard events.
- Clipboard-related input handling.
- Application event routing.
- Terminal backend input-mode tracking.
- Alacritty and vt100 backend behavior.
- PTY input writing and flushing.
- Terminal input recording.
- Rendering and event-loop scheduling.

Determine:

- Whether gevh receives one Paste event or many keyboard events.
- Whether the outer terminal has bracketed paste enabled.
- Whether the child application requests bracketed paste.
- Whether that requested mode is tracked and respected.
- Whether multiline text is converted into individual key or Enter events.
- Whether writes, flushes, recording operations or redraws occur per character or line.
- Whether the observed slowness originates in gevh or the receiving application.

Compare the current implementation with the pre-Alacritty terminal backend where relevant. Do not assume the backend migration caused the defect.

Capture evidence before changing behavior.

## 2. Reproduction and measurement

Use synthetic multiline prompts rather than private task content.

Test approximately:

- 1 KiB.
- 10 KiB.
- 50 KiB.

Include blank lines, indentation, tabs and Unicode.

Where practical, measure:

- Number of incoming paste/key events.
- Number of PTY write and flush operations.
- Time from paste event receipt to completion of PTY delivery.
- Recording overhead.
- UI responsiveness during paste.
- Exact bytes received by a controlled child process.

Use a deterministic receiving-process probe rather than relying solely on an AI harness.

Avoid expensive repeated builds or long-running benchmarks.

## 3. Correction

Fix the demonstrated root causes.

Requirements:

- Preserve the complete logical paste payload.
- Respect the child application's negotiated bracketed-paste mode.
- When bracketed paste is enabled, deliver one correctly framed logical paste operation.
- Do not unconditionally inject bracketed-paste sequences into applications that have not requested them.
- Do not synthesize submission keystrokes from pasted newlines.
- Avoid unnecessary per-character or per-line writes, flushes and redraws.
- Preserve existing terminal recording semantics.
- Prevent unrelated keyboard input from interleaving with a paste operation.
- Preserve existing ordinary keyboard input behavior.
- Maintain compatibility with both supported terminal backends.

Keep the corrected paste mechanism reusable for future programmatic text delivery.

Do not implement Notepad Send or automatic prompt submission in this task.

## 4. Verification

Add focused permanent regression tests covering:

- Multiline paste with bracketed-paste mode enabled.
- Paste with bracketed-paste mode disabled.
- Mode changes during terminal operation.
- Exact payload preservation under the applicable terminal input semantics.
- Long multiline paste.
- Unicode, tabs and blank lines.
- Multiple terminal panes with different negotiated input modes.
- Correct destination terminal.
- No synthetic submission event.
- Terminal recording compatibility.
- Existing keyboard input behavior.

Report before/after measurements using the same synthetic payloads.

Provide manual Windows verification steps for:

- Pi.
- Codex.
- Git Bash.
- PowerShell.
- Paste from gevh Notepad.
- Paste directly from an external clipboard.

For Pi and Codex, verify that a long prompt remains one editable input and execution does not begin until explicitly submitted.

If the receiving application has different documented paste semantics, report those differences rather than imposing agent-specific behavior on all terminals.

## Scope boundaries

Do not implement:

- Notepad Send button.
- Agent-specific dispatch protocols.
- Agent discovery or busy-state detection.
- Workspace content-access APIs.
- Notepad persistence changes.
- Unrelated terminal rendering improvements.
- Session interpretation changes.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies without approval.
- No PLAN.md or MAP.md access or modification.
- No full regression suite.
- No push or merge.

Target duration: 10–20 minutes.

If investigation reveals multiple independent defects or a substantial terminal architecture problem, report the findings before expanding implementation scope.

Commit locally and report exact implementation SHA, demonstrated root causes, before/after input path, performance measurements, focused test results, manual verification steps, limitations and time spent by phase.

## Requirements checklist

- [x] Trace and document paste path before changes.
- [x] Reproduce and measure baseline with synthetic 1/10/50 KiB probes.
- [x] Correct paste path respecting negotiated bracketed-paste mode.
- [x] Preserve payload, recording, keyboard behavior, pane routing, both backends.
- [x] Add focused permanent regression tests.
- [x] Verify before/after measurements and focused tests.
- [x] Provide manual Windows verification steps and report limitations.
- [x] Commit locally with task record.
