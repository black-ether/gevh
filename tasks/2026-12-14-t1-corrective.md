- Outcome: Partly done. Three physical logs compared: no gevh-side divergence in any layout. Physical coordinates, relative coordinates, dimensions, routing and forwarded bytes are identical for every in-body cell the user probed. The shared workspace input path is exonerated at the routing level; Session scrolls, Detail had no content to scroll, and the Codex question remains child-side.
- What changed: `GEVH_WHEEL_LOG` diagnostics now also record the target workspace pane's scroll offset, maximum and follow/live state before and after routing, and name the non-shell policies. No behaviour change.
- How: 290 + 112 + 44 physical events compared; an exact local replay of the multi-split layout (same stress session, same 103x38 frame) reproduced the logged pane rectangles and showed the Session offset moving while both Detail views had `max_scroll` 0 with no selection and 224 with one.
- Left over: a Detail run with an event selected, and the outstanding Codex up/down test plus screenshot. Neither can be settled by dispatch alone.
- Binary size: 2,440,192 → 2,475,520 bytes (+35,328, +1.4%) for the diagnostic build (before the offset fields).

Agent: Hermes (DeepSeek-V4.1-flash)
Started: 2026-12-14T09:27:21+08:00
Completed: 2026-12-14T10:40:12+08:00

## Requirements

- [x] Phase 1: trace the whole wheel path in the current source, not earlier reports.
  - Where: `src/main.rs`, `src/app.rs`, `src/ui.rs`, `src/pty.rs`, `src/pty/input.rs`, `src/bsp.rs`, crossterm 0.29 `src/event/sys/windows/parse.rs`.
  - Evidence: every hop read; the static chain is 1:1 in cell coordinates and no scaling, offset or stale-size step was found. Details under *Phase 1*.
- [x] Phase 2: diagnostic build, opt-in, outside the rendered interface, no keyboard/conversation/environment logging.
  - Where: `src/wheel_diag.rs`, `App::handle_mouse`, `PtyTab::mouse`/`history_wheel`, `App::frame_area`.
  - Evidence: `target/release/gevh.exe`; outer-ConPTY harness produced 54 valid JSON records with raw cells, pane/content rects, PTY and screen sizes, modes, policy, exact bytes and host offsets.
- [x] Phase 3 instructions: 3 x 3 grid over the five scenarios, with the composer caveat.
  - Where: [docs/TERMINAL.md](../docs/TERMINAL.md#physical-wheel-diagnostics-opt-in).
- [x] Phase 3 first result: physical log received and compared region by region.
  - Where: `$env:TEMP\gevh-wheel-1.jsonl`, 290 events, single Codex pane at 109x41.
  - Evidence: see *Physical log analysis*; no gevh-side difference between responsive and unresponsive cells.
- [ ] Phase 3: split-pane run (no log was written for it) and the child-side discriminator.
- [ ] Phase 4: first verified point of failure.
- [ ] Phase 5: minimal correction, regression test, repeated physical test, diagnostics disabled or removed.

## Phase 1 — what the current implementation does

- Outer capture: `EnableMouseCapture` + `EnableBracketedPaste`, then `ratatui::init()` (raw mode, alternate screen) — `src/main.rs:142-143`.
- Event loop: `event::read()`; up to 32 queued vertical wheels are dispatched in one frame, each with its own hit test and current modes — `src/main.rs:302-323,466-479`.
- Crossterm coordinates: on Windows, X is `dwMousePosition.X` unchanged and Y is `dwMousePosition.Y - srWindow.Top` — crossterm 0.29 `parse.rs:298-312`. Both are viewport cells, 0-based.
- Frame geometry: `ui::draw` starts from `frame.area()` and rebuilds every hit rectangle each frame; input uses the last frame's rects — `src/ui.rs:18-25,77-101`.
- Pane rects: one divider cell per split; `inner` = pane minus border; `body` = inner minus the tab row; shell content = body minus one reserved gutter column — `src/bsp.rs` `split_rect`, `src/ui.rs:1549-1561`.
- Child geometry: `draw_pty_tab` resizes the PTY to that same shell content rectangle; `PtyTab::resize` sets the parser and then the master, and skips unchanged sizes — `src/ui.rs:1187-1195`, `src/pty.rs:269-285`. A new shell is spawned at the focused body size and corrected on the next frame — `src/app.rs:3163-3178`.
- Translation and encoding: `send_mouse` subtracts the content origin and clamps to the rect; `PtyTab::mouse` clamps to the last PTY size; the encoder adds one and emits SGR/X10 — `src/app.rs:2573-2579`, `src/pty/input.rs:87-104,130-156`.
- Routing: a wheel inside a shell content rect goes to `PtyTab::mouse` (child report, alternate-scroll arrow keys, or host history); only the reserved gutter reaches `App`'s `history_wheel`; other pane kinds have their own branches — `src/app.rs:3049-3100`.

Static conclusion: nothing in gevh scales or offsets coordinates, and the synthetic sweep in T1 exercised this same code. The remaining untested hop is the host terminal's translation of real pointer pixels into console cells (Windows Terminal → ConPTY → `MOUSE_EVENT_RECORD` → Crossterm), which no in-process injection touches. The diagnostic records both the raw cell and the pane geometry so that hop can be judged from one log.

## Work log

### Record opt-in physical wheel diagnostics

`src/wheel_diag.rs` appends one JSON line per vertical wheel when `GEVH_WHEEL_LOG` names a file: sequence, unix ms and elapsed ms, direction, modifiers, raw cell, `terminal::size` and `window_size`, last frame, tree rect and chrome flags, keyboard focus, every pane body, resolved pane and content rect, pane-relative cell, PTY and emulator sizes, tracking mode and encoding, routing policy, exact forwarded bytes (text and hex), and host scroll offset before and after. The first line describes the frame and panes. `PtyTab` records the child-side facts only while the variable is set; `App::handle_mouse` captures the event before routing, so a log line exists even when no pane accepts it. Logging is append-only and never rendered.

Verified with a temporary `examples/wheel_probe.rs` (deleted): a 140x38 ConPTY ran the release binary, answered ConPTY's `CSI 6n`, opened a shell with Ctrl+R and swept 54 SGR wheel positions. Raw cells were 1:1 (sent `17;8`, Crossterm saw `[16,7]`); the user's saved demo layout resolved to panes 5/7/8; the shell pane `(1,15,63,21)` logged content `(1,15,62,21)`, PTY and screen `62x21`, policy `host-history` and host offsets `[0,0]`; off-pane and chrome cells logged `target: null`. All 55 lines parse as JSON.

`cargo test --all-targets`: 212 library (3 new), 4 application and 1 integration test passed. `cargo fmt -- --check` and `cargo clippy --all-targets -- -D warnings` clean. The throwaway harness and its logs were removed.

### Analyse the first physical wheel log

`gevh-wheel-1.jsonl`: 290 wheel events over 57.0 s in a 109x41 terminal with one shell pane, body `(1,3,107,36)`, content `(1,3,106,36)`. The child negotiated any-motion, SGR, alternate screen, no alternate-scroll, for every event. Terminal size and frame area were constant; there was no resize, no second pane, no layout change.

| Quantity | Working-region events | Unresponsive-region events |
|---|---|---|
| Physical cell | `raw` inside `(1,3,106,36)` | identical, e.g. `(82,33)`, `(95,40)`, `(108,20)` |
| Pane-relative cell | `raw - (1,3)` exactly | identical |
| Dimensions | PTY = emulator = content = 106x36 | identical where a pane was resolved |
| Routing | 169 x child report, 11 x gutter host-history, 0 x wrong pane | same rules; 81 border, 37 bottom bar, 2 bottom border |
| Forwarded bytes | `ESC[<64|65;rel+1>M`, no modifiers | identical form; 0 mismatches, 0 clamps, 0 empty reports |

Every event inside the pane body produced exactly one child report, at rel x 0..105 and rel y 0..35, with report coordinates equal to `relative + 1` in all 169 cases. No event inside the body was dropped, mistargeted, clamped or encoded differently. The only spatial cutoffs on gevh's side are the designed ones: the last content column `x=107` is the reserved host-scroll gutter (11 events, no child report) and the border/bottom bar receive nothing (110 events, all at `x=108`, `y=40` or `y=39`). Host scrollback stayed `0/0` throughout.

Conclusion: physical coordinates, pane-relative coordinates, terminal dimensions, routing decisions and forwarded reports do not differ between responsive and unresponsive regions. The first divergence is after the bytes are written to the PTY: the child receives the same report everywhere and chooses whether to act. The observation that a split pane has a smaller responsive region than a single pane fits a child-side region that scales with its viewport, not a stale fixed-size child console.

Open: whether the child ignores those cells (its transcript/composer rectangles) or the view was simply at an end during one-way wheeling. One screenshot of Codex in the pane plus one up/down test at a working and a non-working point discriminates them.

### Compare the three physical logs across layouts

`gevh-wheel-single-pane.jsonl` (103x38, shell body `(1,3,101,33)`, content and PTY `100x33`, two launches): 112 wheel events, 93 inside the body, 19 at `x=102` (right border) or `y=36/37` (bottom border and bottom bar). Every in-body event produced one child report; every report equalled `relative + 1`; tracking was any-motion/SGR and host offsets stayed `0/0`. Both directions were exercised at most points (50 up / 47 down in launch 1). No spatial difference exists in the log.

`gevh-wheel-multi-split-pane-stress_mode_...jsonl` (103x38, Session `(1,3,101,8)`, Detail 7 `(1,15,47,21)`, Detail 8 `(51,15,51,21)`, focus 0): 44 events. Six inside the Session resolved to `session-wall`, eighteen inside the two Details resolved to `detail-viewport`, and twenty were chrome - all at `x=102` (border) or `y=37` (bottom bar), never inside a pane body. No event resolved to the wrong pane and none was missing. Relative cells and content rectangles were exact.

The log records dispatch, not effect, so the same layout was replayed locally against the same deterministic stress session and the same 103x38 frame (temporary inline test, removed). The replayed pane rectangles matched the log exactly. Results: wheel over the Session moved its offset `0 -> 144 -> 141 -> 138` (up) and back (down) with `max` 147 and `follow` clearing on the first notch; both Detail panes had `max_scroll` 0 because no event was selected - the panes render "no event selected" - so no cell over them could scroll anything. After selecting an event, Detail 7 had `max_scroll` 224 and the wheel moved `0 -> 3 -> 6 -> 9` (down) and back to 6 (up). So the Detail silence in the physical run is content, not position, and the host path itself has no spatial dependency at any of the tested pane sizes (101x33, 101x8, 47x21, 51x21).

The diagnostic was extended to close the "dispatch is not a visible scroll" gap: each record now carries `view` = `[scroll, max, follow/live]` before and after for the target workspace pane, and non-shell policies are named (`session-wall`, `detail-viewport`, `answer-viewport`, `ignored-system`, `no-pane`, `not-dispatched`). Shells still report through `policy`/`report`/`host`.

No correction is justified by these logs: there is no verified gevh-side failure to fix. What remains is to make the physical tests able to fail - select an event before wheeling over Detail, and run the bidirectional Codex test.

## Original prompt

# T1 corrective investigation — Physical mouse coordinates

Work on the existing experimental branch `fix/physical-wheel-routing`.

Read the current terminal documentation, T1 task reports, previous scrolling investigation and Hana's research report before starting.

## Background

Previous implementations corrected keyboard ownership, mouse forwarding, terminal-aware encoding, hit-testing and wheel-event scheduling.

Automated tests passed, including exhaustive synthetic mouse-coordinate sweeps and actual Codex transcript scrolling through synthetic ConPTY input.

However, physical manual testing continues to fail.

The user has now identified a specific spatial pattern:

- Scrolling works near the top-left region of the terminal pane.
- It becomes unreliable as the pointer moves right.
- It becomes completely unresponsive in most middle and bottom regions.

This is new evidence that previous synthetic tests did not reproduce.

## Objective

Identify the actual cause of spatially dependent physical scrolling failure and implement the smallest justified correction.

Do not assume this is an emulator problem.

## Phase 1 — Inspect the existing implementation

Trace:

- Outer terminal mouse capture.
- Crossterm event coordinates.
- Actual outer terminal dimensions.
- Ratatui viewport dimensions.
- Workspace pane rectangles.
- Terminal content rectangles.
- Pane-relative coordinate conversion.
- Actual PTY dimensions.
- Emulator screen dimensions.
- Encoded child mouse reports.
- Wheel-routing decisions.

Inspect the latest implementation rather than relying on earlier reports describing older revisions.

Check for coordinate indexing inconsistencies, clipping, incorrect dimensions, stale geometry, viewport offsets and discrepancies between rendered content and child application geometry.

## Phase 2 — Physical diagnostic build

Before attempting a fix, provide a temporary diagnostic-enabled build.

For every wheel event, record:

- Sequence number and timestamp.
- Scroll direction.
- Raw Crossterm column and row.
- Outer terminal dimensions.
- Resolved pane identity.
- Pane and terminal-content rectangles.
- Calculated pane-relative coordinates.
- Actual PTY dimensions.
- Emulator dimensions.
- Child mouse tracking mode and encoding.
- Selected wheel-routing policy.
- Exact forwarded mouse-report bytes, if applicable.
- Host scroll offset before and after.

Record diagnostic data outside the rendered interface.

Do not log unrelated keyboard input, conversation contents, credentials or private environment variables.

Make diagnostics opt-in through an environment variable or temporary build flag.

Build the actual executable the user will launch. Provide its absolute path.

## Phase 3 — Interactive physical testing

The user is available to perform physical mouse tests.

Stop after preparing the diagnostic executable and provide instructions for testing a 3×3 grid across the visible terminal pane.

Use a populated Codex transcript, preferably an existing local session without new provider requests.

The nine positions are:

- Top-left, top-center, top-right.
- Middle-left, middle-center, middle-right.
- Bottom-left, bottom-center, bottom-right.

Use approximately the same number of wheel notches at each position.

Record whether visible scrolling occurs.

Repeat with:

1. Codex directly in the outer terminal.
2. Codex inside a single gevh pane.
3. Codex inside a multi-split gevh workspace.
4. An ordinary shell with sufficient scrollback.
5. Session and Detail panes, where applicable.

Account for Codex's composer and other intentionally non-scrollable regions.

Do not classify a position as broken solely because the application intentionally ignores wheel input there.

After the user completes testing, inspect the resulting diagnostic logs.

## Phase 4 — Establish the root cause

Determine where working and non-working events first diverge.

Possibilities include:

- Physical events never reach gevh.
- Physical coordinates are incorrect.
- Workspace target resolution is incorrect.
- Child-relative coordinates are incorrect.
- PTY or emulator dimensions disagree with rendered geometry.
- Incorrect terminal mode or wheel-routing decision.
- Valid mouse reports reach the child but are ignored because of its internal scroll regions.

Identify the first verified point of failure.

If needed, use a controlled mouse-report receiver that displays the coordinates it actually receives inside the pane.

Do not introduce speculative coordinate scaling or offsets.

Do not multiply wheel reports to compensate for unexplained failures.

## Phase 5 — Correct and verify

Implement only corrections justified by the physical evidence.

Add regression tests reproducing the discovered failure.

Preserve:

- Accepted Ctrl+C and Escape behavior.
- Mouse click forwarding.
- Text selection and copying.
- Keyboard focus ownership.
- Gesture ownership.
- Live session discovery.
- Session observability.
- Playback and seeking.
- Existing wheel scheduling improvements.

Repeat physical testing after the correction.

Remove temporary diagnostics or retain them only behind an explicitly disabled diagnostic option.

## Constraints

- Work only on `fix/physical-wheel-routing`.
- Do not merge into main.
- Keep vt100 and portable-pty.
- No Alacritty or Ghostty migration.
- No dependency changes without approval.
- No broad refactoring.
- No paid provider requests from applications under test.
- Reuse one build directory.
- Preserve unrelated working-tree changes.
- Commit verified corrections separately.
- Do not declare the task complete based solely on synthetic tests.

The first deliverable is a diagnostic executable and precise physical testing instructions. Stop there and await the user's test results before modifying the scrolling implementation.

## Follow-up

Hana report is here C:\Users\ncode\scripts\gevh-Hana.md

## Follow-up 2

Physical testing completed. Scrolling still works only within a limited region. A single pane has a larger responsive region than a split pane, but scrolling becomes unreliable toward the right and unresponsive below the middle section.

Inspect the diagnostic log at $env:TEMP\gevh-wheel-1.jsonl.

Determine whether the physical mouse coordinates, pane-relative coordinates, terminal dimensions, routing decisions and forwarded reports differ between working and non-working regions.

Do not repeat the synthetic tests as a substitute for investigating this physical evidence. Identify the first point of divergence before implementing a correction.

## Follow-up 3

Physical diagnostic testing completed. The following logs are available in $env:TEMP:

- gevh-wheel-1.jsonl — original single-pane diagnostic.
- gevh-wheel-single-pane.jsonl — subsequent single-pane tests. This file contains two launches.
- gevh-wheel-multi-split-pane-stress_mode_in Session_window_on_top_and_two_detailed_panel_at_bottom.jsonl — multi-split workspace with Session above two Detail panels, using stress mode.

The probe3–probe7 logs are from previous diagnostic probes. Keep those separate from my physical tests.

Compare the physical logs and investigate:

1. Whether the single-pane results support the scrolling-limit hypothesis or a spatially dependent failure.
2. Whether scrolling in Session and Detail exhibits the same spatial dependency as Codex.
3. Whether the resolved pane, geometry, scroll direction, routing decision and scroll offsets remain consistent across layouts.
4. Whether the responsive region changes with pane dimensions or absolute terminal coordinates.

The multi-split test is particularly important because Session and Detail scrolling do not depend on vt100 or child PTY mouse forwarding.

If these panels exhibit the same problem, investigate the shared workspace input path rather than concentrating exclusively on Codex or ConPTY.

Distinguish what the logs establish from what requires my visual observations. Do not assume that successfully dispatching an event means the panel visibly scrolled.

Identify the first verified point of failure. If the evidence is sufficient, implement a minimal correction on the current experimental branch. Otherwise, specify the smallest additional experiment needed.

Do not repeat the broad synthetic tests or migrate the terminal emulator.
