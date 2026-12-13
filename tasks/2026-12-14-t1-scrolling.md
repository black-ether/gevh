Agent: Codex
Started: 2026-12-14T02:38:50+08:00

## Requirements

- [x] Trace outer input and compare populated Codex directly, single and split without sending prompts.
  - Where: Temporary instrumented copies of `src/main.rs`, `src/app.rs`, `src/pty.rs` and `src/pty/input.rs` in target/wheel-check.
  - Evidence: Native ConPTY observations below. No physical device input.
- [x] Audit split geometry, chrome, focus and repeated dispatch.
  - Where: `src/app.rs`, handle_mouse and wheel_dispatch_at_every_split_cell.
  - Evidence: `cargo test --lib wheel` passed 3 tests. See cell coverage below.
- [ ] Measure pre-T1 and T1 routing, latency and scroll distance.
- [ ] Verify targeted fixes, compatibility and cleanup. Provide physical diagnostic steps.

## Investigation

Used portable-pty as a 140×38 outer terminal, answered the cursor query in a single write, and fed SGR into ConPTY, through the Windows console queue and Crossterm poll/read. A split cursor reply initially stalled even echo. Codex daemon lock access failed in the sandbox, so used --no-daemon. Isolated CODEX_HOME with a loopback-only provider and 50 numbered offline turns loaded by installed Codex 0.177.3 resume. Used a generated local rollout to avoid copying private conversations, no submitted input or paid requests. Only sampled test markers, modes and wheel metadata, with per-wheel records in files outside the display.

- Direct at (19,12) in one-based SGR, 12 up moved ROW0483 to ROW0474. At rows 38 and 35 over the composer, 12 each left ROW0483 in place. A single report over transcript shifted a marker one row. With --no-alt-screen, no reporting was negotiated and 673 lines were available to the outer host.
- T1 single and nested split received all 12 up and 4 down at zero-based (9,11). Pane 0 content (1,3,137,32) or (1,3,67,32), keyboard focus 0 or 1 respectively. Live AnyMotion, SGR, alternate screen throughout. Each sent exactly ESC[<64;9;9M or ESC[<65;9;9M. Host offset/history stayed 0/0. Both moved QUESTION049 to QUESTION048. Via PowerShell, 12 up then 12 down moved ROW0490 → ROW0480 → ROW0490. The last child row received ESC[<64;19;32M without movement, consistent with direct Codex. The reserved gutter at x=138 correctly chose host history, which was empty. No evidence for remapping coordinates or multiplying reports. The reported physical failure over transcript remains unconfirmed.

## Work log

### Preserve host scrollback when reporting passive pointer motion

In the outer probe, four up events at (138,7) moved 0 → 12 in primary history. One move to (121,7) reset the next starting offset to 0. T1 passed every report through the same return-to-live write as typing. Split passive writes in `src/pty.rs` and `src/pty/input.rs`. Native `cargo test --lib terminal_input_bytes -- --ignored` failed at 0 instead of 3, then passed with exact motion bytes, gutter round trip, clicks, selection, interrupt and session checks in `src/app/managed.rs`. Adjusted the test to repeat READY across the initial resize.

### Keep Detail action rows out of wheel dispatch across nested splits

T1 routed the Detail action strip as body content. The new test first failed at (1,3), pane 0 moved six rows instead of zero. Reused the rendered text area for Detail wheel ownership. Exercised 15,385 cells at 148×36, 114×29 and 157×43 with four nested Detail views, changed split ratios, different focus, timeline shown/hidden/shown, borders, tab rows, dividers and gutter column. Each cell received two down events without rendering. Forced scroll room in each viewport to isolate dispatch from limits. No other pane moved. Existing stale geometry and terminal tests cover replaced tabs, real child bytes and gutter exclusion. No general off-by-one or wrong-pane failure reproduced.

## Original prompt

# T1 — Manual acceptance follow-up: scrolling

Manual acceptance of T1 revealed the following:

Passed:
- Ctrl+C now reaches Codex without triggering gevh's exit confirmation.
- Mouse clicks inside gev editor now work.

Failed:
- Mouse-wheel scrolling inside Codex still does not work.
- Scrolling across multiple split panes remains unreliable at certain pointer positions.
- Scrolling generally feels less responsive than before T1.

T1 remains awaiting acceptance.

## Investigation

Trace the complete wheel-event pipeline, including the actual outer terminal input path rather than only injecting MouseEvents directly into App.

For each wheel event, establish:

- Whether Crossterm received the event.
- Absolute pointer coordinates.
- Resolved pane and content rectangle.
- Keyboard-focused pane.
- Child terminal mode and mouse encoding.
- Selected wheel-routing policy.
- Encoded bytes, if forwarded.
- Host scroll offset before and after, if applicable.

Introduce temporary diagnostic instrumentation if necessary. Keep diagnostic output outside the rendered TUI. Do not capture unrelated keyboard input, credentials or conversation contents.

### Codex scrolling

Investigate using an actual populated Codex transcript, preferably an existing local session without submitting new prompts.

Compare:

- Codex running directly in the outer terminal.
- Codex running inside a single gevh terminal pane.
- Codex running inside a split gevh workspace.

Determine whether events are lost, incorrectly routed, incorrectly encoded or received but ignored by Codex.

Verify that child mouse mode negotiation remains correct during the actual interactive session, not merely during the controlled ConPTY probe.

### Multi-split scrolling

Audit hit-testing across the entire visible workspace.

Use exhaustive cell-by-cell tests where practical to verify that every scrollable content cell resolves to its correct pane.

Include:
- Multiple panes of the same type.
- Nested horizontal and vertical splits.
- Pane edges and scrollbar gutters.
- Tab rows and dividers.
- Resizing.
- Timeline expansion and collapse.
- Different keyboard-focused and hovered panes.
- Consecutive wheel events before the next rendered frame.

Chrome should have explicit behavior. It must not silently redirect wheel events to an unrelated pane.

### Scroll responsiveness

Compare pre-T1 and post-T1 behavior using identical wheel-event sequences.

Measure:
- Events received.
- Events handled.
- Events forwarded.
- Host scroll distance.
- Unintentionally discarded events.

Distinguish deliberate one-report-per-event behavior from event loss or excessive input-processing latency.

Do not blindly multiply wheel reports to compensate for an unidentified defect.

## Implementation

Reproduce and establish the root causes before changing production code.

Implement targeted fixes supported by the findings.

Preserve the accepted Ctrl+C behavior, mouse clicking, selection bypass, keyboard focus policy and session functionality.

## Constraints

- Retain vt100 and portable-pty.
- No Ghostty migration.
- No dependency patches without approval.
- No session architecture changes.
- No unrelated refactoring.
- No paid provider requests.
- Reuse one verification build directory and clean temporary artifacts afterward.

## Completion

Provide evidence of the root cause of each remaining scrolling problem.

Run focused regressions and the final local test suite.

Clearly distinguish automated verification from actual application behavior and physical mouse verification.

Prepare a diagnostic-enabled build or concise manual diagnostic procedure if physical mouse interaction cannot be reproduced in your environment.

Commit the fixes separately and stop for manual acceptance.
