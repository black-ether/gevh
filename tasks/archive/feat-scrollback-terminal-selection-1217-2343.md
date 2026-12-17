# feat-scrollback-terminal-selection-1217-2343

## Report

- Outcome: done
- What changed: Added a grid/scrollback-coordinate selection API to the emulator boundary (`src/pty/emulator/mod.rs`, `alacritty.rs`, `vt100.rs`). Alacritty now owns selection anchors/ranges and extraction (forward/backward, soft-wrap joining, Unicode, eviction clamping, height-resize rotation, width/alternate-screen clearing) and marks selected snapshot cells; vt100 keeps no-op selection methods and the existing rendered-buffer fallback. Added `TerminalSelection` target state in `src/selection.rs` separate from rendered `Selection`. PtyTab exposes selection begin/extend/finish/clear/extract and history scrolling (`src/pty.rs`, `src/pty/input.rs`). Mouse gestures in `src/app/input_mouse.rs` now keep the originating pane/terminal, clamp to its content rect, autoscroll beyond edges, preserve selection through wheel events, and honor Shift-drag override while preserving child mouse reporting. Lifecycle/validation hooks clear stale targets on closure, detachment, tab/layout changes, width changes and alternate-screen transitions (`src/app.rs`, `src/app/tabs.rs`, `src/app/terminals.rs`, `src/ui.rs`, `src/main.rs`). Keyboard/clipboard handling gives Ctrl+C priority only for valid selection text and otherwise preserves terminal interrupt (`src/app/input_key.rs`, `src/app.rs`). Added focused emulator and app regressions in `src/pty/emulator/tests.rs` and `src/app/shell_identity_tests.rs`.
- How: Alacritty `Selection` with `SelectionType::Simple` is driven from viewport coordinates translated to absolute `Line` coordinates (`row - display_offset`), rebuilt from the anchor so backward/forward drags include both endpoints, and left in `Term::selection` so Alacritty rotates/clamps/clears it with feed, resize and alternate-screen transitions. App gesture state stores only pane/shell/area/dragging/cached copy text; `PtyTab` and UI snapshots never expose Alacritty types. Highlight is rendered from a generic `Cell.selected` flag. Default backend remains vt100 and non-terminal selection remains in `selection.rs`.
- Verification:
  - `cargo check --offline --quiet` and `cargo check --offline --no-default-features --features alacritty --quiet` passed.
  - `cargo test --offline --quiet -- --test-threads=4` passed: lib 446 passed, 12 ignored; integration `duration_terminal` 1 passed.
  - `cargo test --offline --no-default-features --features alacritty --quiet -- --test-threads=4` passed: lib 453 passed, 12 ignored; integration `duration_terminal` 1 passed.
  - Focused runs passed: `cargo test --offline --quiet pty::emulator::tests` (8), `cargo test --offline --no-default-features --features alacritty --quiet pty::emulator::tests` (12), `cargo test --offline --no-default-features --features alacritty --quiet scrollback_selection` (2), `cargo test --offline --no-default-features --features alacritty --quiet child_mouse_tracking` (1), `cargo test --offline --quiet --test duration_terminal` (1), and alacritty `duration_terminal` (1).
  - Regressions added cover multi-viewport selection, wheel during active drag, scrolling after completion, forward/backward, live output, partial/full eviction, wrapped lines and Unicode/combining, pane isolation, child mouse tracking with Shift override, height/width resize, alternate screen, detach/tab/closure lifecycle, clipboard extraction and Ctrl+C priority.
  - Physical testing commands: build/run alacritty backend `cargo run --offline --no-default-features --features alacritty`; press Ctrl+R, produce scrollback (POSIX `seq 1 200`, Windows `for /L %i in (1,1,200) do @echo LINE_%i`); left-drag selection, hold and wheel/drag past content edge, release for auto-copy, wheel after release, Shift-drag while a child captures mouse (e.g. `less`/`vim`, or POSIX `printf '\033[?1000h\033[?1006h'`), then Ctrl+C to copy selection vs interrupt after clearing. Default fallback check: `cargo run --offline` with the same visible selection checks.
- Left over: Interactive TUI physical verification was not performed in this session (commands above). A default full-suite run at unlimited test parallelism hit an unrelated existing real-shell `wait_quiet` timeout; rerunning with `--test-threads=4` passed both backends. Pre-existing modified `tasks/archive/feat-terminal-engine-migration-1217-2325.md` and untracked `experiments/` were left untouched and excluded from the commit. Decisions: preserve selection through height-only resize in the emulator; clear on width change and alternate-screen transitions as requested; full scrollback eviction clears the selection rather than copying unrelated content.

## Record

- Agent: pi
- Started: 2026-12-17 23:43:08 +0800
- Completed: 2026-12-18 00:06:01 +0800
↑199k ↓113k R16M CH99.8% 29.6%/1.0M

### Original prompt (verbatim)

# Q1.1b — Scrollback-aware Terminal Selection

Repository: gevh

Branch: `q1-terminal-engine-migration`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Context

Q1.1a is implemented. Production now has a narrow emulator boundary under `src/pty/emulator/`, with vt100 as the default backend and alacritty_terminal 0.26.0 available through the `alacritty` Cargo feature.

Both backends passed focused emulator, workspace, lifecycle, monitoring and integration tests.

The Q1.0 experiment is available on branch `experimental/q1-terminal-engine`, under `experiments/q1-terminal-engine/`.

Its Alacritty prototype demonstrated multi-viewport selection, scroll preservation, live-output preservation, wrapped-text extraction and eviction handling.

The original user complaint remains: holding the left mouse button to select terminal text while scrolling with the mouse wheel loses the selection and prevents selecting beyond the visible viewport.

## Objective

Implement robust scrollback-aware terminal selection using the Alacritty backend in actual gevh.

## Relevant production locations

- `src/pty/emulator/mod.rs`
- `src/pty/emulator/alacritty.rs`
- `src/pty/emulator/vt100.rs`
- `src/pty.rs`
- `src/pty/input.rs`
- `src/selection.rs`
- `src/app/input_mouse.rs`
- `src/ui.rs`
- Existing keyboard and clipboard handling.

## 1. Selection architecture

Separate terminal selection from general rendered-buffer text selection.

Terminal selection must reference emulator grid/scrollback coordinates rather than visible Ratatui cells.

Keep gesture handling in the presentation layer and coordinate tracking, range extraction and wrapped-line handling inside the terminal emulator boundary.

Do not expose Alacritty-specific types to workspace or UI modules.

Preserve the existing selection behavior for non-terminal panels and the existing vt100 fallback behavior.

Do not implement a duplicate vt100 history engine.

## 2. Mouse interaction

Support:

- Left-button drag selection.
- Wheel scrolling while holding the selection gesture.
- Extending selection across multiple viewport lengths in either direction.
- Selection highlight correctly following the visible scrollback range.
- Automatic scrolling when dragging beyond the terminal content boundary.
- Shift-drag override when the child application captures mouse input.

Keep the gesture associated with the originating terminal and pane. Never select text from adjacent panes.

Preserve existing child mouse reporting when host selection is not active.

## 3. Selection lifecycle

Preserve selection during ordinary viewport scrolling.

Preserve valid selected content when new terminal output arrives.

Handle scrollback eviction without copying unrelated text.

Preserve selection through height-only resize where the content remains valid.

Clear selection safely during width changes and alternate-screen transitions for this initial implementation.

Handle terminal closure, detachment, tab changes and layout changes without stale selection targets.

## 4. Clipboard

Extract selected text from the underlying emulator, including off-screen selected rows.

Preserve Unicode and combining characters.

Join soft-wrapped lines correctly while retaining real line breaks.

Do not include rendered UI borders, scrollbars or selection markers.

Preserve existing automatic copy-on-selection-completion and Ctrl+C selection-copy behavior.

Ctrl+C without a valid selection must retain its existing terminal interrupt behavior.

## 5. Verification

Add focused regressions covering:

- Selection spanning several viewport lengths.
- Wheel events during active selection.
- Scrolling after selection completion.
- Forward and backward selection.
- Live output and partial/full scrollback eviction.
- Wrapped lines and Unicode.
- Pane boundary isolation.
- Child mouse tracking and Shift override.
- Resize and alternate-screen transitions.
- Clipboard extraction and Ctrl+C priority.

Reuse Q1.0 experimental fixtures where practical.

Verify both backend builds. Run focused tests and a relevant integration gate.

Report exact commands for physical testing.

## Constraints

Use the existing cached dependencies and offline builds.

Do not change workspace resource ownership, terminal lifecycle or persistence architecture.

Do not switch the default backend yet.

Do not implement Detail Copy, Markdown export, terminal recording or command semantic analysis.

No permanent documentation changes. Update only the task record.

Commit locally. Do not push or merge.

Stop after reporting.

### Requirements checklist

- [x] Selection architecture separated from rendered-buffer selection; emulator-coordinate tracking/extraction
- [x] Mouse interaction (drag, wheel during gesture, multi-viewport, autoscroll, Shift override, pane isolation, child mouse reporting)
- [x] Selection lifecycle (scroll/output preservation, eviction, height resize, width/alt-screen clear, closure/detachment/tab/layout)
- [x] Clipboard extraction (off-screen, Unicode/combining, wrapped lines, no UI chrome, copy completion/Ctrl+C priority)
- [x] Focused regressions covering all listed scenarios, both backend builds, integration gate
- [x] Physical testing commands reported
- [x] Local commit only
