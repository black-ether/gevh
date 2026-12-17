# Q1.0 — Terminal Engine Assessment and Prototype

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-17 22:57 +0800
- Completed: 2026-12-17 23:17:24 +0800
- Branch: experimental/q1-terminal-engine (from main @ c00c606b0efd2ff30f2292ce4b4c8e9097d6a0f1)

## Report

- Outcome: done — engine assessment, isolated vt100 and alacritty_terminal experiments, deterministic comparison and recommendation are complete. No production engine was replaced; recommendation is to adopt alacritty_terminal in a future staged migration after resolving the listed compatibility gaps.
- What changed:
  - Branch `experimental/q1-terminal-engine` created from `main` at `c00c606b0efd2ff30f2292ce4b4c8e9097d6a0f1`.
  - Added standalone experimental crate `experiments/q1-terminal-engine/` with its own `[workspace]`, `Cargo.toml`/`Cargo.lock`, and `.gitignore`; production `Cargo.toml`, `Cargo.lock` and source were not modified.
  - Dependencies are isolated to the experiment: `vt100 = "=0.18.1"`, `alacritty_terminal = "=0.26.0"` (default features off), `portable-pty = "=0.9.0"`, `ratatui = "=0.30.2"`, `crossterm = "=0.29.0"`, `unicode-width = "0.2.3"`, plus target-only `windows-sys = "=0.61.2"` for ConPTY/VT-mode probes and memory readings. All builds used the existing cache (`--offline`).
  - Experiment library: `src/vt100_engine.rs` (normalized snapshots and timeline via public vt100 API), `src/alacritty_engine.rs` (Term/Grid adapter, selection and event listener), `src/input.rs` (mode-aware key/mouse/paste encoding), `src/demo.rs` (minimal vt100 shadow scrollback-selection demo), `src/mem.rs` (process memory helper), `src/lib.rs`.
  - Binaries: `replay` (deterministic byte-stream comparison), `alacritty_tui` (interactive Ratatui + portable-pty + alacritty_terminal prototype and `--self-test`), `escape_probe` and `quiet_probe` (ConPTY child probes), `measure` (throughput and selection extraction), `size_base`/`size_vt100`/`size_alacritty` (release size and memory/growth probes).
  - Regression tests: `experiments/q1-terminal-engine/tests/experiments.rs` (7 tests) plus input unit tests.
- How:
  - Existing gevh assessment: `src/selection.rs` selects rendered Ratatui buffer cells within a visible `TextArea`, validates them against the current frame's symbols in `Selection::render`, and is cleared by `ui.rs` when the frame changes or the area disappears. `src/app/input_mouse.rs` additionally clears selection on any `Down` or `ScrollUp`/`ScrollDown` (the immediate wheel cause), and selection has no viewport-independent coordinates. `src/pty.rs` snapshots only visible vt100 cells at the current `set_scrollback` offset and exposes only `scrollback`/`history` counts; `src/ui.rs` blits those visible cells. vt100 0.18.1 itself has no selection API, no absolute scrollback row API, no reflow on resize, and exposes the active grid only; its `on_scroll` callback reports discarded rows, not rows entering scrollback, so a history mirror must walk every viewport offset with `set_scrollback`.
  - vt100 demo: `Vt100SelectionDemo` models selection in absolute timeline row/column coordinates, re-snapshots the timeline by walking all `set_scrollback` offsets, tracks eviction via `on_scroll` counts to shift/clamp endpoints, joins wrapped rows using `row_wrapped`, clamps columns/rows on resize, and hides/clears extraction while the alternate grid is active. It matches alacritty selection results for multi-viewport selection, scroll preservation, live output, partial/full eviction, wrapped text and pure height resize, but column resize loses truncated content (vt100 does not reflow) and every extraction walks `history × cols` cells.
  - Alacritty prototype: `AlacrittyEngine` feeds bytes through `vte::ansi::Processor` into `Term<Listener>`; `Listener` forwards `Event::PtyWrite` replies (ConPTY `CSI 6n`) to the PTY writer and records other events. The background PTY reader uses portable-pty; the TUI uses Ratatui with engine grid rendering, cursor, selection highlight, scrollback status, mode-aware input, Shift+drag selection, wheel routing and `Ctrl+Shift+C` copy. Prototype input encoding implements the existing gevh key/mouse/paste contract from `TermMode` bits.
  - Windows ConPTY verification ran a real PowerShell child and scripted ConPTY probe children. VT input mode in the child is required for ConPTY to forward cursor/mouse mode sequences, matching existing gevh findings; `escape_probe` enables both VT output processing and VT input.
- Verification:
  - From `experiments/q1-terminal-engine` (Windows, Git Bash, rustc/cargo 1.100.0, offline cache):
    - `cargo test --offline` — all unit/integration tests pass (7 experiment integration tests, 2 input tests).
    - `cargo build --offline --release --bins` — success.
    - `./target/release/replay.exe` — deterministic replay report completed.
    - `./target/release/alacritty_tui.exe --self-test --copy-sink target/selftest-copy.txt` — `SELFTEST PASS` (13 checks): ConPTY PowerShell start, 120-line output/scrollback, command roundtrip, selection endpoints across scrollback, 97-line/872-byte multi-viewport selection, scroll preservation, live-output preservation, full-text copy to sink, row shrink selection preservation, column resize clearing selection and dimensions, shell survival across resize, alternate screen/input modes via ConPTY probe, Ratatui `TestBackend` render smoke.
    - `./target/release/measure.exe --throughput` and `./target/release/measure.exe --selection` — results below.
    - `./target/release/size_*.exe --mem` / `--growth` and `stat -c '%n %s' target/release/size_*.exe` — results below.
  - Interactive launch (not physically hand-driven in a terminal environment): `./target/release/alacritty_tui.exe --shell powershell.exe --copy-sink target/copy.txt` (or `cmd.exe`; keys shown in `--help`).
  - Deterministic replay results (`vt100 0.18.1` vs `alacritty_terminal 0.26.0`):
    - ASCII/SGR attributes and basic Unicode/wide/combining snapshots: 0 cell/text differences after normalization.
    - Wrapping before resize: identical; after 10→6 column resize vt100 truncates (`012345`,`ABCDEF`, no history; later 6→30 still truncated), alacritty reflows (`CDEFGH`,`IJ` + 2 history rows; 6→30 restores full line) and cursor differs by reflow.
    - Scrollback capacity/eviction and scroll offset: identical texts/history counts/offsets (`L` lines 1–12 at capacity 5; 2-row scroll).
    - Alternate screens: 1049 enters/exits both; alt content starts at row 0 in vt100 vs primary cursor row 2 in alacritty (placement difference; primary restored identically). 47 enters only vt100 (vte 0.15 maps only 1049); 1047 enters neither (vt100 known limitation, alacritty/vte also lacks 1047).
    - Modes: 1000/1002/1003/1005/1006, DECCKM (?1), keypad (`ESC =`), bracketed paste (2004), hide cursor all match; explicit 1007 matches. Defaults differ: vt100 callback `alternate_scroll=false`, alacritty `TermMode::default()` has `ALTERNATE_SCROLL=true`. Mode 9 (X10) is `press` in vt100 and `none` in alacritty. Focus 1004 is exposed by alacritty and unavailable in vt100. Kitty keyboard flag is false in vt100 and in alacritty with default `Config.kitty_keyboard=false`.
    - Selection conditions: multi-viewport text (154 bytes, L005–L035) equal; scroll, live output, partial eviction (L006–L018 → L009–L018), full eviction (`None`), wrapped concatenation equal; pure row resize 8→4→12 preserves both; width resize clears alacritty selection and reflows content while vt shadow clamps to truncated text; alternate screen hides vt primary selection (restorable after exit) while alacritty clears engine selection permanently.
- Measurements (same machine/run conditions; bounded workloads; single run — do not generalize beyond this comparison):
  - Release binary sizes (same profile, `--offline`, Windows): baseline `size_base.exe` 162,304 B; `size_vt100.exe` 237,568 B (+75,264 B); `size_alacritty.exe` 412,160 B (+249,856 B); full prototype `alacritty_tui.exe` 1,058,816 B; `replay.exe` 548,864 B; `measure.exe` 489,984 B. Existing production `target/release/gevh.exe` baseline was 3,120,640 B and was not rebuilt or changed.
  - Idle process memory (24×80, history 2000, after 20 filled lines): base working set 3.69 MiB/private 0.64 MiB; vt100 3.85/0.70 MiB; alacritty_terminal 3.91/2.75 MiB (Windows working set noisy; private includes runtime/allocator reservations).
  - Scrollback memory growth (filled 79-column lines, history capacity 2000): working set/private MiB:
    - vt100: lines 0 3.81/0.68; 250 4.54/1.38; 500 5.20/2.04; 1000 6.50/3.39; 2000 9.11/6.10; 3000 9.11/6.10; 4000 9.11/6.10.
    - alacritty_terminal: lines 0 3.87/2.75; 250 6.00/4.90; 500 6.00/4.90; 1000 6.00/4.90; 2000 7.85/6.81; 3000 7.85/6.81; 4000 7.85/6.81.
    - Both bound at history 2000 as configured; allocator retention makes intermediate readings non-linear.
  - Output processing throughput (identical prebuilt 2,822,766-byte stream, 40,000 styled/wrapped/Unicode lines, 4096-byte chunks, 24×80, history 2000, 3 fresh-engine rounds): vt100 70.1–89.2 ms (best 38.4 MiB/s); alacritty_terminal 34.4–56.2 ms (best 78.3 MiB/s).
  - Selection extraction (2001 retained rows; 160,000-byte full selection / 79-byte single-row selection, 5 repetitions): full selection vt100 110.8 ms/extraction vs alacritty 2.5 ms; single-row vt100 114.4 ms vs alacritty 1.1 µs. The vt100 demo walks/snapshots every scrollback offset per call (direct public-API cost); an incremental shadow cache could reduce time but requires duplicate history state and bookkeeping.
- Compatibility gaps:
  - Alternate-screen modes 47 and 1047 are not parsed by vte 0.15/alacritty_terminal 0.26 (only 1049); vt100 supports 47 but not 1047. A compatibility shim or explicit product decision is needed before migration.
  - X10 mouse mode 9 is ignored by alacritty/vte and its `TermMode` cannot distinguish press-only from 1000 press+release; current gevh input contract supports mode 9.
  - Default alternate-scroll differs (alacritty default true vs gevh/vt100 callback default false); gate on explicit 1007 or align defaults to avoid changing wheel behavior.
  - 1049 alternate cursor placement differs (vt100 row 0 vs alacritty copies primary cursor); verify expected behavior/acceptance tests.
  - Focus reporting 1004: alacritty exposes it, but Windows ConPTY requests focus on startup and suppresses child reset; gevh must continue omitting focus reports.
  - Engine selection is cleared on column resize and on alternate-screen swap; row resize preserves it. Selection policy across those transitions must be decided in the app/selection wrapper; live ConPTY row grow can also emit repaint/erase sequences (`ESC[H` + rows + `ESC[K`) that invalidate selection independent of engine.
  - Renderer/prototype maps only the current gevh attribute subset; alacritty additionally exposes underline variants/colors, strikeout, hidden, hyperlinks, zerowidth extras, cursor shapes and OSC52/title/clipboard events. Production migration must map or explicitly defer these, and preserve existing gevh OSC8/clipboard behavior.
  - Kitty keyboard protocol is available in alacritty only via `Config.kitty_keyboard` (default false) and is absent in vt100; gevh input encoding does not implement it.
- Recommendation and engine boundary:
  - Recommendation: **adopt alacritty_terminal** as the target emulation engine for a future approved migration, with the compatibility gaps above addressed first. Do not retain vt100 if robust scrollback selection is required: vt100 has no selection or absolute-history API, no reflow, and hides the primary grid on alternate screens; making it work requires a custom shadow history/selection engine plus duplicate memory and still loses width-resize content.
  - Smallest practical boundary: keep Workspace/`ShellId` ownership, portable-pty spawn/reader/writer, pane placement/tab strip, and future raw-byte recording outside the emulator. Isolate only the emulator inside the terminal resource (behind a narrow concrete adapter/module in `src/pty.rs`, not a broad trait): feed bytes and drain emulator replies/events; resize; display scroll offset/scroll-by; visible-cell/cursor/history rendering data; input-mode snapshot; and terminal-coordinate selection operations. No workspace, pane, tab, persistence or recording types cross this boundary.
  - Selection ownership: **combination**, with coordinates and survival rules in the engine adapter and gesture/UX policy in the presentation layer. The engine should own grid-coordinate anchors, wrapped text extraction, scroll/eviction/resize updates and range queries for highlighting; the app/presentation owns mouse-to-grid-coordinate translation, drag/auto-scroll gestures, clipboard policy, and explicit choices to save/restore or clear selection on alternate-screen/column-resize transitions. Rendered-buffer cell selection (current gevh) cannot survive scrollback or reflow.
- Migration scope and stages (not implemented):
  - Scope: production `src/pty.rs`, `src/pty/input.rs`, a terminal-selection module/`src/selection.rs`, `src/app/input_mouse.rs`, `src/ui.rs` terminal drawing, and their tests; no Workspace/TabStrip/Layout/persistence ownership changes. Estimated one focused migration task plus compatibility follow-ups; release baseline `gevh.exe` is 3,120,640 B on this machine for later size comparison.
  - Stages: (0) decide 47/1047, mode 9, 1007-default, focus-omit and resize/alt selection policy, and lock replay fixtures; (1) introduce the narrow emulator boundary with vt100 unchanged and conformance tests; (2) implement the alacritty_terminal adapter behind an approved isolated path, including event replies, resize/reflow, rendering and mode/input mapping; (3) add engine-coordinate terminal selection and update mouse/wheel/UI/copy paths, including scroll preservation, wrapped copy, eviction clamping/clearing, resize and alt policy; (4) validate Windows ConPTY modes/rules, selection/copy acceptance, performance/memory/binary size, then update docs and remove vt100 if clean.
- Left over:
  - Production engine was not replaced, and the recommendation was not implemented (per constraints).
  - Interactive `alacritty_tui` event loop was verified indirectly via the ConPTY self-test and Ratatui `TestBackend` render smoke; no physical terminal hand-driven acceptance was performed.
  - System clipboard copy (`clip.exe`) was not invoked to avoid overwriting the user clipboard; the selftest verified full 872-byte copy through `--copy-sink`.
  - Measurements are single-machine bounded runs with allocator/working-set noise; performance differences are reported only for identical stream/conditions and not as a universal claim.
  - ConPTY live row-grow repaint can alter/clear selection via emitted content edits; pure engine row resize preserves selection in deterministic tests.
  - No MAP.md, PLAN.md, README.md or permanent docs were modified.

## Original prompt

# Q1.0 — Terminal Engine Assessment and Prototype

Repository: gevh

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Create an experimental branch from the current main. Record the starting revision.

## Context

Gevh currently uses portable-pty for process management, vt100 0.18.1 for terminal emulation and Ratatui for rendering.

Terminal resources belong to Workspace independently of pane placement. Detaching and reattaching a terminal preserves its process, emulator state and scrollback.

The current terminal text selection is restricted to visible rendered cells. Scrolling clears the selection, preventing users from selecting and copying text across multiple viewport lengths.

An immediate cause was identified in src/app/input_mouse.rs: mouse-wheel events explicitly clear text selection. However, removing that call alone does not establish stable scrollback selection.

We are considering alacritty_terminal as an alternative emulation engine, not the graphical Alacritty application.

Relevant locations:

- src/pty.rs — PTY and terminal emulation.
- src/pty/input.rs — terminal input encoding.
- src/selection.rs — current text selection.
- src/app/input_mouse.rs — mouse routing and selection gestures.
- src/app/terminals.rs — terminal lifecycle and placement.
- src/ui.rs — terminal rendering.
- docs/TERMINAL.md — existing terminal behavior and known limitations.
- Cargo.toml — current dependencies.

## Objective

Determine whether vt100 can support robust scrollback-aware selection economically, or whether alacritty_terminal provides a better foundation.

Produce working experimental evidence for both approaches.

## 1. Assess the existing engine

Inspect the actual vt100 APIs and current gevh integration.

Determine how selection can survive:

- Scrolling while selecting.
- Viewport changes.
- New incoming output.
- Scrollback eviction.
- Wrapped lines.
- Terminal resizing.
- Alternate-screen transitions.

Identify which limitations originate in vt100 and which originate in gevh's selection and mouse-routing implementation.

Build a minimal experimental scrollback-selection demonstration using vt100 if feasible.

## 2. Prototype Alacritty

Build an isolated experimental terminal implementation using alacritty_terminal.

Keep the experimental dependency and implementation outside the production package's dependency graph where practical.

Reuse portable-pty for process management and Ratatui for presentation.

Demonstrate:

- Interactive shell input and output.
- Screen rendering and scrollback.
- Selection across multiple viewport lengths.
- Selection preservation during scrolling.
- Copying the full selected text.
- Resize behavior.
- Alternate screens and terminal input modes.

Run on Windows with the existing ConPTY environment.

Do not replace the production terminal engine.

## 3. Compare both approaches

Replay identical deterministic terminal byte streams through both engines.

Compare:

- Screen text and cell attributes.
- Unicode and wide characters.
- Wrapped lines and resizing.
- Scrollback behavior.
- Selection correctness.
- Alternate screens.
- Mouse tracking and keyboard modes.
- Integration complexity with current gevh.

Where practical, measure release binary size, idle memory, output-processing throughput and scrollback memory growth under equivalent workloads.

Use bounded workloads. Target a few minutes per experiment rather than long-running benchmarks.

Do not claim one engine is faster based on unlike workloads or measurement conditions.

## 4. Recommend the engine boundary

Identify the smallest practical boundary that would allow gevh to change terminal emulation engines without changing workspace ownership, PTY lifecycle, pane placement or future terminal recording.

Do not implement a broad abstraction prematurely.

Explain whether terminal selection should belong to the engine, the presentation layer or a combination of both.

## Deliverables

- Runnable experimental prototypes or test harnesses.
- Exact build and launch commands.
- Comparison results.
- Current compatibility gaps.
- Recommendation: retain vt100, adopt alacritty_terminal, or defer the decision.
- Estimated migration scope and proposed implementation stages if migration is justified.

## Constraints

No production engine replacement, unrelated refactoring, native agent integration or terminal recording implementation.

No MAP.md, PLAN.md, README.md or other permanent documentation changes.

Keep experimental code isolated and easy to discard.

Commit experimental work locally on the experimental branch. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Create experimental branch from main; record start revision
- [x] Assess vt100 APIs and current gevh integration; classify vt100 vs gevh limitations
- [x] Minimal vt100 scrollback-selection demonstration
- [x] Isolated alacritty_terminal prototype (portable-pty + Ratatui) on Windows ConPTY
- [x] Demonstrate interactive I/O, rendering/scrollback, multi-viewport selection, selection preservation, full copy, resize, alt screen/input modes
- [x] Deterministic byte-stream replay comparison through both engines
- [x] Comparison: text/attrs, Unicode/wide, wrap/resize, scrollback, selection, alt screen, mouse/keyboard modes, integration complexity
- [x] Bounded measurements: release binary size, idle memory, throughput, scrollback growth
- [x] Engine boundary recommendation and selection ownership analysis
- [x] Deliverables: build/launch commands, comparison results, gaps, recommendation, migration scope
- [x] Commit locally on experimental branch; do not push/merge

