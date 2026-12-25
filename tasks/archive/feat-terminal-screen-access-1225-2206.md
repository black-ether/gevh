Agent: Pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-25T22:06:56+08:00
End time: 2026-12-25T22:31:18+08:00

- Outcome: done — implemented and verified plain-text capture of the live terminal screen and transport-neutral terminal discovery/capture operations over existing workspace resources. No IPC or external CLI commands were added. Implementation committed locally at `6142225`; closing record/owner-doc commit follows.

## Requirements checklist

- [x] Add emulator-boundary plain-text capture and expose it through `PtyTab`.
- [x] Extract live active grid under one emulator lock, independent of viewport scrollback, with observable errors.
- [x] Preserve overwritten/cursor state, carriage returns, alternate screen, wide/combining text, whitespace, physical rows, soft wraps, dimensions, and cursor state; trim trailing blank spaces.
- [x] Bound capture geometry and text allocation without silent truncation.
- [x] Add transport-neutral `list_terminals` and `capture_terminal` over Workspace maps and `ShellId`.
- [x] Cover attached, detached, shared-once, renamed, running, exited-retained, unavailable placeholders, stale/closed IDs, and hidden pending restoration reservations.
- [x] Expose identity, title, lifecycle status, dimensions, and placement without inferring command status.
- [x] Keep operations independent of CLI, IPC, presentation, and gev-ai; no second registry or capability framework.
- [x] Add focused tests for required capture and workspace cases and invariant preservation.
- [x] Measure capture latency, allocation volume, and emulator-lock duration for representative dimensions.
- [x] Run focused tests and complete serial Windows regression suite (`--jobs 1`, one compilation at a time).
- [x] Record implementation, verification, measurements, and limitations in primary task record; commit locally, no push/merge.

## What changed

- Added the emulator-boundary `ScreenText`/`ScreenTextRow`/`TextDimensions`/`TextCursor`/`TextCaptureError` API in `src/pty/emulator/mod.rs` and its Alacritty implementation in `src/pty/emulator/alacritty.rs`.
- Added `Emulator::capture_text` and `PtyTab::capture_text`, extracting directly from the live active grid under one emulator lock. Trailing blank spaces are trimmed by deferring spaces until a non-blank cell; physical rows, leading/interior whitespace, wide/combining text, soft-wrap `WRAPLINE` flags, active-screen alternate mode, dimensions, and cursor coordinates/visibility are retained. Capture reads `Line(0..rows)` independently of `display_offset` and does not touch selection, scroll offset, or dimensions.
- Added hard capture bounds `MAX_CAPTURE_COLUMNS = 4096`, `MAX_CAPTURE_ROWS = 2048`, and `MAX_CAPTURE_TEXT_BYTES = 4 MiB`; geometry or text overflow and allocation failure return errors and never truncate. Poisoned emulator locks return `TextCaptureError::EmulatorUnavailable`.
- Added `src/app/terminal_access.rs` with public transport-neutral types (`TerminalSummary`, `TerminalCapture`, `TerminalStatus`, `TerminalPlacement`, dimensions/cursor/rows, and `TerminalAccessError`) and `App::list_terminals`/`App::capture_terminal`.
- Workspace operations read existing `Workspace::shells` and `Workspace::missing_shells` maps, derive placement counts from explicit `TabKind::Shell(ShellId)` tabs, list each shared resource once, expose live/renamed/exited/unavailable state and dimensions, and exclude pending restoration reservations. Capture propagates emulator/bounds errors with terminal identity and leaves placement, dimensions, selection, and scroll position unchanged.
- Re-exported the public types and `ShellId` from `src/lib.rs`. Added focused emulator and workspace tests, plus an ignored reproducible measurement test.
- Included the owner-authorized `docs/Flowork.md` line removal (obsolete `docs/ENGINEERING.md` reference) in the closing commit at the owner's request; no other documentation changed.

## How

- Kept Alacritty as the sole emulator and did not alter `ScreenSnapshot`, rendering, selection, recording, lifecycle, input delivery, CLI parsing, or IPC (none added).
- Extraction holds the existing `Arc<Mutex<Emulator>>` once, walks the active grid rows directly, skips wide spacer cells, appends primary plus zero-width characters, tracks UTF-8 byte budget with checked arithmetic and `try_reserve`, and builds only plain-text rows.
- Title/status resolution stays in the workspace operation layer: live titles use `PtyTab::tab_title`; unavailable placeholders use configured title or shell label without UI suffix. `exited` reports terminal process lifecycle only.
- Placement is computed on demand from strip tabs; no resource registry or secondary terminal map was added. Pending reservations are visible only through restoration state and return `UnknownTerminal` from capture.
- Formatted only new/changed regions; preserved unrelated pre-existing repository formatting.

## Verification

Focused tests on Windows (`--jobs 1`, `--test-threads=1`):

- `cargo test --lib --jobs 1 -- --test-threads=1 app::terminal_access_tests pty::emulator::tests pty::capture_tests`: 26 passed, 0 failed, 1 ignored (measurement). Covers overwrite/erase, carriage-return progress, alternate screen, Unicode/whitespace, soft wraps/resize, scrollback independence, selection preservation, lock poisoning, concurrency coherence, capture limits, shared/detached/renamed/exited/unavailable/pending/stale workspace cases, live PTY output while capturing, and running progress/alternate/resize.
- Complete serial Windows regression suite `cargo test --all-targets --jobs 1 -- --test-threads=1`: passed at implementation revision `6142225` (working tree differed only by the owner's `docs/Flowork.md` edit and pending task-record update). Results: lib 1103 passed / 0 failed / 25 ignored; bench 0; main 10 passed / 0 failed; inspect 0; `duration_terminal` 1 passed / 0 failed.
- `cargo build --release --jobs 1`: passed. Release binary size unchanged at 6,405,120 bytes (pre-existing baseline measured before the change: 6,405,120 bytes).
- `rustfmt --edition 2021 --check` clean for all new/changed task files; `git diff --check` clean.
- No final test failures. Initial focused-test expectations were adjusted during development (alternate-screen cursor origin and last-visible-line indexing) before committing; no production behavior change resulted.

Measurements (`measure_text_capture_latency_and_allocation`, 50 samples each, uncontended emulator mutex, representative UTF-8 screens):

- Release: 80x24 — mean latency 65.1 µs, mean lock hold 64.8 µs, max hold 101.7 µs, retained allocation 3,840 bytes (1,920 text bytes); 200x60 — 209.8 µs / 209.6 µs / 509.0 µs max, 17,280 bytes (12,000 text); 400x120 — 400.1 µs / 400.0 µs / 484.2 µs max, 65,280 bytes (48,000 text).
- Debug: 80x24 — 304.8 µs / 303.2 µs / 489.9 µs max, 3,840 bytes; 200x60 — 994.2 µs / 993.9 µs / 1,112.3 µs max, 17,280 bytes; 400x120 — 4,094.3 µs / 4,093.4 µs / 6,565.6 µs max, 65,280 bytes.
- Concurrency/streaming tests observed coherent full-frame captures while another thread fed frames and complete PTY output while captures ran.

## Left over

- Capture returns visible active-screen rows only; scrollback extraction, joined-wrap formatting, IPC, and CLI subcommands remain out of scope.
- Measurements are uncontended debug/release figures; lock contention with a busy reader was exercised functionally but not benchmarked.
- Cross-platform runtime verification beyond Windows was not performed.
- Final working tree after closing commit: clean except the pre-existing untracked Q6-D report `docs/Q6-D-TERMINAL-ACCESS-ARCHITECTURE.md`, which was not modified or committed by this task.
- No push or merge performed.

## Original prompt
