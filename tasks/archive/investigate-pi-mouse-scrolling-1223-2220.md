# investigate — Pi 1.11.0 mouse scrolling inside gevh on Windows

Agent: Pi
Started: 2026-12-23 22:20:02 +0800
Completed: 2026-12-23 22:38:43 +0800

## Report

- Outcome: Investigation complete. Confirmed root cause at the Windows ConPTY mode-negotiation boundary, before gevh's host-input decode, routing, encoding or input delivery.
- Tested revisions:
  - Current `d3d4fb614f1b64da97063ff4a0f6fb0b90ea42da` (`q3-terminal-recording`).
  - Pre-corrections `42f5d9d4749205912bcba3f18265b3f9e3f48d60`, before `eb9393f` Windows host-input parsing and `1860b55` asynchronous PTY delivery.
  - Environment: Windows 10.0.26300.10251 (MSYS2/Git Bash shell under Windows Terminal), Rust/Cargo 1.100.0, Node 24.12.0, portable-pty 0.9.0 using kernel32 `CreatePseudoConsole` (no sideloaded `conpty.dll` found), `@earendil-works/pi-coding-agent` 1.11.0 and nested `@earendil-works/pi-tui` 1.11.0, Codex CLI 0.179.0, Windows PowerShell 5.1.26100.10248. Hermes was v1.0.6 but its isolated non-interactive launch exited before entering the TUI, so it supplied no evidence.
  - Temporary instrumentation: env-gated trace output in `host_input`/main routing/`send_mouse`/`PtyTab::mouse`/`InputDelivery` writer, a temporary outer ConPTY probe binary, and a temporary Node preload logger. All production changes and probe sources were reverted/removed.

### Reproduction conditions

- Outer probe: portable-pty ConPTY 120x40, answered ConPTY's startup `ESC[6n` with `ESC[1;1R`, wrote outer SGR mouse reports at 3.5 s / 3.7 s / 3.9 s: `ESC[<64;40;15M`, `ESC[<64;40;15M`, `ESC[<65;40;15M` (one-based outer coordinates). gevh itself enabled outer mouse reports `1000/1002/1003/1015/1006`.
- gevh: isolated `HOME`/`APPDATA`/`GEV_TMP_DIR`, one-pane `layout.conf` with one terminal tab executing Node directly on `.../@earendil-works/pi-coding-agent/dist/bundle/cli.js` with `--offline --no-session --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes --no-context-files --no-approve --agent-dir <scratch>` and scratch cwd. This matches the installed `pi` bundle.
- Equivalent controls: same gevh ConPTY with Codex `--no-daemon` and isolated `CODEX_HOME`; same gevh with PowerShell 5.1 printing 200 numbered lines. Direct Pi/Node/Python probes used the same kernel32 ConPTY under the outer probe.

### Actual mode negotiation through ConPTY

- Normal Pi inside current gevh: gevh's terminal output recording contained `ESC[?1049h`, `ESC[?2004h`, `ESC[?2031h`, synchronized-output and query sequences, but **no** `ESC[?1000h`, `ESC[?1002h`, `ESC[?1003h`, or `ESC[?1006h`. Emulator snapshot at wheel time: `tracking: None, encoding: Default, alternate: true, alternate_scroll: false, paste: true`.
- Pi's own stdout write was verified by preload: `beforeTerminalStart()` writes one string containing `ESC[?1049h ESC[?7l ESC[?1000h ESC[?1002h ESC[?1003h ESC[?1004h ESC[?1006h ESC[2J ESC[H ESC[?25l`. Preload timestamps showed that write happened at 1514/1515 ms, **before** `ProcessTerminal.start` called `setRawMode(true)` at 1516 ms and `enableVirtualTerminalInput()` at 1529 ms (native helper returned `true`). Pi emits its mouse modes only once, before enabling Windows VT input.
- Controlled kernel32 ConPTY tests: default child console input mode (`0x1f7`, no `ENABLE_VIRTUAL_TERMINAL_INPUT 0x200`) caused ConPTY to omit `1000/1002/1003/1004/1006` from child output; with `0x200` set (or helper enabled before writing), all mouse modes passed through exactly. ConPTY also always omitted `?7l`, unrelated to mouse tracking.
- With a temporary preload that called Pi's native `enableVirtualTerminalInput()` immediately before Pi's `beforeTerminalStart` write, gevh's recording contained the exact `1000/1002/1003/1006` modes; emulator state became `tracking: AnyMotion, encoding: Sgr, alternate: true`; all wheel events then flowed through gevh and reached Pi.
- Codex control: gevh recording preserved Codex's `ESC[?1049h`, `ESC[?1007l`, `ESC[?1003;1006h` through the same ConPTY. (Codex later itself emitted `?1003;1006l` and `?1007h` on its onboarding screen; gevh correctly honored alternate scroll and sent `ESC[A`/`ESC[B`.)

### Wheel trace at each boundary (normal Pi, current d3d4fb6)

1. Outer terminal input: probe wrote `1b5b3c36343b34303b31354d` = `ESC[<64;40;15M`.
2. Host input decode: `HOST_MOUSE kind=ScrollUp col=39 row=14 mods=NONE` (correct zero-based conversion).
3. App routing: target `ShellId(0)`, terminal text rect `x=1 y=3 width=117 height=34`, relative `x=38 y=11` (correct; wheel does not steal focus).
4. PtyTab mode/encoding: emulator modes `tracking=None, encoding=Default, alternate=true, alternate_scroll=false`; encoded bytes `None`; branch `fallback=history_wheel`; `handled=true`. No `InputDelivery` enqueue, no writer record, no child bytes.
5. InputDelivery: no mouse enqueue/write occurred on the normal path; only startup protocol reply `ESC[1;1R` was written.
6. Child side (preload on Pi stdin): only startup DA reply arrived; none of the three wheel reports arrived.
7. Pi parser/handler: inspected and direct-tested `parseWheelEvent`: `ESC[<64;39;12M` -> `{direction:-1,x:38,y:11,button:64}`; `ESC[<65;39;12M` -> `{direction:1,x:38,y:11,button:65}`; `ESC[<35;40;13M` (motion) -> `undefined` (handled as non-wheel); button 68 still parses as wheel up with Alt. `StdinBuffer` emits each SGR sequence intact.

With the temporary preload enabling VT input before Pi's mode write, the same probe at the same cell produced: modes `AnyMotion/Sgr`; `PtyTab::mouse` encoded `ESC[<64;39;12M` (`64` up, `65` down); `ENQUEUE origin=Mouse result=Ok(())`; writer `written=12 write_err=None`; child stdin received the exact 12-byte sequences (`1b5b3c36343b33393b31324d`, etc.) as separate data events; Pi emitted render frames immediately after each wheel. A prior all-motion report `ESC[<35;40;13M` was also delivered and did not prevent following wheel reports.

### First divergence and root cause

- First divergence is **boundary 3: actual emulator mode state after launching Pi through ConPTY**. Pi writes `?1000h/?1002h/?1003h/?1006h` before enabling Windows VT input; kernel32 ConPTY (used by portable-pty 0.9.0) suppresses those mouse-mode sequences in the output stream while child input lacks `ENABLE_VIRTUAL_TERMINAL_INPUT`. gevh never sees the modes, so its emulator stays `tracking: None`. Consequently gevh's standard-mode fallback treats vertical wheel as host history (`history_wheel`) and does not forward it; Pi never receives wheel input.
- gevh host_input decoding, target hit-testing, coordinate translation, SGR button/modifier encoding, InputDelivery acceptance/write, and Pi's SGR wheel parser are all correct. All-motion reports do not interfere. No evidence of input coalescing loss: each mouse operation was written as one complete sequence and arrived at Pi intact in the working probe.
- Ordinary PowerShell under gevh: `tracking: None`, no child mouse input recorded; wheel redrew earlier history lines (LINE166/LINE180 after wheel versus LINE200 tail), so ordinary host scrollback behavior is intact.
- No Pi-specific routing workaround, wheel-to-PageUp translation, standard mode change, or production implementation was applied.

### Predates recent corrections?

- Yes. The pre-corrections revision `42f5d9d` reproduced identically: recording had `ESC[?1049h` but no mouse modes, only startup mouse/protocol reply input, and Pi preload received no wheel reports. The defect originates at the Pi/ConPTY ordering boundary and is independent of `eb9393f` host-input parsing, `1860b55` asynchronous delivery, and `d3d4fb6` resource containment.

### Smallest generic correction supported by evidence

- Ensure the child console has `ENABLE_VIRTUAL_TERMINAL_INPUT` enabled before the child can emit terminal mode negotiations, or use a ConPTY host/configuration that forwards child mouse-mode sequences regardless of the child's current VT-input mode (e.g. the Windows Terminal ConPTY implementation, not verified here). The temporary pre-enablement probe proves this restores the complete generic path with no Pi-specific routing or standard-mode changes. Actual production implementation choice (pseudoconsole initialization/backend versus a ConPTY host upgrade) remains for follow-up; no production code was changed.

### Remaining uncertainties

- Did not physically launch Pi directly in a real Windows Terminal PowerShell or Git Bash window in this environment. Under the same kernel32 ConPTY probe, direct Pi also lost its mouse modes; the observed direct-working difference is plausibly Windows Terminal's bundled ConPTY or Git Bash pty behavior versus inbox kernel32 ConPTY, but that specific comparison was not executed.
- Did not test `PSEUDOCONSOLE_PASSTHROUGH_MODE`, a sideloaded `conpty.dll`, or portable-pty flag changes; the exact minimal ConPTY fix needs a prototype.
- Hermes did not reach its TUI in isolated testing.
- Writing an incomplete `ESC[<` prefix into the outer probe's ConPTY input before the remainder was converted into ordinary key bytes by the outer ConPTY before gevh; complete sequences from normal terminal input are the relevant path. Internal gevh parser fragmentation is covered by existing unit tests, and delivery did not fragment complete mouse sequences.
- Pi live scroll distance was not measured against a long transcript; direct parser execution plus render frames after delivered wheels confirm the handler was reached.

## Original prompt

# Investigate Pi 1.11.0 mouse scrolling inside gevh on Windows

Follow AGENTS.md.

Investigation only. Do not modify production behavior.

## Problem

Mouse-wheel scrolling works in Pi 1.11.0 when launched directly in PowerShell or Git Bash on Windows, but does not work correctly when launched inside gevh.

Codex and Hermes are comparison controls.

## Established evidence

Hana initially investigated the wrong Pi package/version. Disregard the conclusions based on Pi 0.73.1.

The installed harness is `@earendil-works/pi-coding-agent` version 1.11.0.

Hana subsequently confirmed that Pi 1.11.0:

- Enables alternate screen mode 1049.
- Enables mouse tracking modes 1000, 1002 and 1003.
- Enables SGR mouse encoding 1006.
- Implements wheel parsing for SGR buttons 64 and 65.

Feeding Pi's captured startup sequences directly into gevh's emulator produces the expected mouse-tracking and encoding state.

The actual Windows ConPTY path remains unverified.

## Investigation

Trace the complete wheel-event path on Windows:

1. Outer terminal input and host_input decoding.
2. Application-level mouse routing and target selection.
3. Actual emulator mode state after launching Pi through ConPTY.
4. PtyTab mouse encoding or host-history fallback.
5. InputDelivery acceptance and actual written bytes.
6. Child-side bytes received through ConPTY.
7. Pi's wheel parser and scroll handler.

Identify the first boundary at which actual behavior diverges from expected behavior.

Use temporary instrumentation and controlled probes where necessary.

Compare Pi against Codex and an ordinary shell under equivalent conditions.

Specifically investigate:

- Whether ConPTY suppresses or transforms Pi's mode negotiation.
- Whether gevh consumes wheel events before forwarding.
- Whether coordinates, button codes or modifiers are incorrect.
- Whether all-motion reports interfere with wheel parsing.
- Whether input coalescing or fragmentation affects Pi's parser.
- Whether the issue reproduces before the recent host-input and asynchronous-delivery changes.

Do not assume that successful enqueue proves successful child-side delivery.

## Constraints

- No Pi-specific mouse-routing workaround.
- No wheel-to-PageUp translation unless explicitly negotiated by the child.
- No changes to ordinary shell scrollback behavior.
- No changes to standard terminal mode semantics.
- No production implementation.
- No new dependencies.
- No documentation expansion.
- No full regression suite.
- No push or merge.

Use `--jobs 1` and the existing Cargo target directory.

## Deliverable

Report:

- Exact tested revisions and harness versions.
- Reproduction conditions.
- Actual mode negotiation observed through ConPTY.
- Wheel-event trace at each boundary.
- Confirmed root cause, or the narrowest unresolved boundary.
- Whether the defect predates recent corrections.
- Smallest generic correction supported by evidence.
- Remaining uncertainties.
- Actual start and completion timestamps.

Remove temporary instrumentation after collecting evidence.
