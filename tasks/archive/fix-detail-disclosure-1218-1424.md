# Fix interactive detail sections

## Report

- Outcome: done.
- What changed:
  - Grouped inference Detail section headers are now interactive disclosures. Clicking any header toggles its content; repeated same-titled sections use distinct stable keys and toggle independently.
  - Expansion state and focused section live in each Detail tab's `TextViewport`, reset when the Detail target changes and survive redraws, scrolling, Metadata switches, pinning and view toggles. Keyboard access uses Tab/Shift+Tab to focus headers, Space to toggle, and Left/Right to collapse/expand the focused header; `Enter` still toggles Metadata.
  - Ordinary grouped Markdown Copy uses the active view's expansion state and serializes expanded sections in full regardless of viewport scroll. Metadata Copy still includes every collapsed section and metadata independently.
  - Wrapped and scrolled header hit rectangles map the rendered paragraph rows to each section's logical line.
- How:
  - `src/session/document.rs`: assigned stable per-title occurrence keys to semantic sections and added expansion override application.
  - `src/session/markdown.rs`, `src/session/mod.rs`: added grouped content serialization with per-view expansion while retaining existing default serialization.
  - `src/execution.rs`: interactive grouped rendering returns section header line metadata, applies expansion state and focused-header styling, and keeps standalone document formatting unchanged.
  - `src/app/detail.rs`: per-view section state/operations and Copy integration; `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/app.rs`: keyboard/mouse dispatch and hit storage; `src/ui.rs`: section hits and header focus rendering.
  - `src/app/round_normalization_tests.rs`: three focused regressions covering click toggling/independence/Copy/offscreen/Metadata, keyboard navigation and per-view/pinned state, and wrapped/scrolled hit accuracy.
- Verification:
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --all-targets -- -D warnings` passed.
  - `cargo test --locked --all-targets -- --test-threads=2` passed: 570 library tests (13 ignored), 9 main tests, 1 duration terminal test, 0 failures. (An initial parallel run hit an unrelated Cygwin console limit in `recorder_failure_does_not_affect_terminal_and_feedback_is_not_repeated`; that test passed in isolation and in the serialized full run.)
- Left over:
  - Interactive physical terminal verification was not performed; instructions are below.

## Session

- Agent: pi
- Started: 2026-12-18 14:24 +0800
- Completed: 2026-12-18 14:42 +0800

## Prompt

> # Q4.0b Follow-up — Interactive Detail Sections
>
> Repository: gevh
>
> Baseline: `78062eb`
>
> before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else
>
> previuos task for refernce only
> "C:\Users\ncode\scripts\gevh\tasks\archive\feat-round-normalization-1218-1318.md"
> L1-L53, don't read the full file
>
> Physical verification confirms that grouped inference Detail displays collapsed sections, but clicking them does not expand their content.
>
> Make grouped Detail disclosure sections interactive.
>
> - Clicking a section header toggles its expansion.
> - Sections expand and collapse independently.
> - Provide keyboard-accessible expansion through existing Detail navigation conventions where applicable.
> - Preserve expansion state within each Detail view.
> - Preserve independent Metadata visibility.
> - Markdown Copy includes expanded semantic sections in full, regardless of viewport position.
> - Preserve pinned and following Detail behavior.
> - Reuse existing semantic document formatting.
>
> Do not change round grouping, standalone shell/tool bricks, Context projection, session export or ingestion.
>
> Add focused regression tests and provide physical verification instructions.
>
> Commit locally with the task record. No push or merge. No permanent documentation changes.

## Requirements

- [x] Clicking a section header toggles its expansion
- [x] Sections expand and collapse independently
- [x] Keyboard-accessible expansion via existing Detail navigation conventions
- [x] Preserve expansion state within each Detail view
- [x] Preserve independent Metadata visibility
- [x] Markdown Copy includes expanded semantic sections in full regardless of viewport position
- [x] Preserve pinned and following Detail behavior
- [x] Reuse existing semantic document formatting
- [x] Focused regression tests
- [x] Physical verification instructions

## Physical verification

1. Run `cargo run --release --locked -- --session codex tests/fixtures/greeting-codex.jsonl` in a terminal with Session and Detail visible.
2. In the grouped inference Detail, click **Base instructions**; confirm `Base greeting rules` appears while **Harness configuration** and **Injected instructions** stay collapsed. Expand **Injected instructions** independently, then click **Base instructions** again to confirm it collapses without closing **Injected instructions**.
3. Click the **User message** header to confirm a default-expanded section collapses and restores independently.
4. In Detail, press `Tab` repeatedly to focus section headers (visual reverse highlight), `Space` to toggle the focused section, and `Left`/`Right` to collapse/expand it. Confirm `j`/`k`, `PageUp`/`PageDown` and `Home`/`End` still scroll.
5. Press `Enter` to open Metadata and `Enter` again to return; confirm Metadata content is unchanged and section expansion state is preserved. Use **Copy** while scrolled away from an expanded section and confirm the copied Markdown includes that section in full; with Metadata enabled confirm the copy still includes collapsed sections and metadata.
6. Split to two Detail panes (or open Detail in another pane), expand different sections in each and confirm they remain independent. Pin a Detail target (`p`), move the Session selection/seek, and confirm pin/follow behavior is unchanged while the pinned view keeps its expansion state.
7. Resize narrow so a header wraps and scroll it into view; click its wrapped header line to confirm the correct section toggles.

## Follow-up round (2)

- Agent: pi
- Started: 2026-12-18 15:03 +0800
- Completed: 2026-12-18 15:16 +0800

### Prompt

> keyboard select works but only in the infernce dot not the bricks, and it doesn't work with mouse click. need another round, you can just log this in the previuos task file

### Requirements

- [x] Grouped Detail disclosure interaction works for inference bricks as well as inference dots
- [x] Mouse click toggles section headers physically on screen
- [x] Preserve existing keyboard, Copy, Metadata, pinned/following and formatting behavior
- [x] Add focused regression coverage and update physical verification instructions

### Report

- Outcome: done.
- Root causes:
  - Section hit rectangles were computed with per-line `Paragraph::line_count` calls that omitted the wrapping configuration. Wrapped rows above a header shifted click targets upward and wrapped headers only exposed a one-row hit area, so physical mouse clicks missed or only partly hit headers.
  - Section line offsets were adjusted before the progress line was inserted, shifting every grouped section hit by one row.
  - Keyboard focus stayed on the logical section without bringing an off-screen focused header/content into view in short Detail panes.
- What changed:
  - `src/ui.rs` now measures each logical line with the same `Wrap { trim: false }` as the rendered paragraph, adjusts section lines after all timing/progress prefix lines are inserted, and maps each visible section header to its full wrapped row span.
  - Keyboard section focus now scrolls the focused header and leading content rows into view when needed, including short Detail panes.
  - Regression coverage now asserts mouse clicks on the actual rendered wrapped row (including the second visual row), keyboard expansion for both an Execution inference brick and a Context inference dot, and keyboard focus reveal in a short Detail pane.
- Verification:
  - `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets -- --test-threads=2` passed: 573 library tests (13 ignored), 9 main tests, 1 duration terminal test, 0 failures.
- Left over:
  - Physical terminal verification remains manual; use the updated steps below.

### Physical verification (follow-up round)

1. Run `cargo run --release --locked -- --session codex tests/fixtures/codex.jsonl` in a terminal with Session and Detail visible. Also repeat with `--session codex tests/fixtures/greeting-codex.jsonl`.
2. Select an Execution inference brick, focus Detail, and press `Tab` then `Space`: the focused header (and its leading content when expanded) should be visible even in a short or narrow Detail pane. Repeat after switching the wall to Context and selecting an inference dot.
3. With the Detail pane focused, click directly on a collapsed section header's visible text, including the second wrapped row of a narrow wrapped header: it should expand immediately and focus the Detail pane. Click again to collapse.
4. Confirm scrolling, Metadata (`Enter`), Copy, pin/follow, and independent per-view expansion still behave as before.

## Follow-up round (3)

- Agent: pi
- Started: 2026-12-18 15:33 +0800
- Completed: 2026-12-18 15:42 +0800

### Prompt

> okay you got it, do it now

(Following clarification from the previous exchange: make standalone brick Detail sections such as `──── Input ────`, `──── Result ────`, and `──── Output ────` interactive with the same disclosure behavior.)

### Requirements

- [x] Standalone brick Detail semantic sections fold and expand on mouse click
- [x] Keyboard disclosure navigation works for standalone brick sections
- [x] Independent expansion state per Detail view, Metadata, Copy, pin/follow and existing formatting preserved
- [x] Focused regression tests and physical verification instructions

### Report

- Outcome: done.
- What changed:
  - `src/session/document.rs`: standalone `document::content` semantic documents now get stable per-title section keys just like grouped inference documents.
  - `src/execution.rs`: added interactive content rendering that applies per-view disclosure state and returns section header metadata, while preserving the existing default playback/detail formatting wrapper.
  - `src/ui.rs`: standalone brick Detail now renders through the interactive content path, so `Input`, `Result`, `Output`, `Command`, file and retrieval sections share the same mouse/keyboard hit geometry as grouped inference sections.
  - `src/app/detail.rs`, `src/session/markdown.rs`, `src/session/mod.rs`: standalone brick Detail section discovery and ordinary Copy now follow per-view expansion state; Metadata Copy and library per-activity Markdown APIs stay complete and unchanged.
  - `src/app/round_normalization_tests.rs`: added regression coverage for a standalone tool brick toggling `Input` by mouse, keyboard and copy independently from `Result`/`Output`, with Metadata independence.
- Verification:
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --all-targets -- -D warnings` passed.
  - `cargo test --locked --all-targets -- --test-threads=2` passed: 574 library tests (13 ignored), 9 main tests, 1 duration terminal test, 0 failures.
- Left over:
  - Physical terminal verification remains manual; use the round 3 steps below.

### Physical verification (round 3)

1. Run `cargo run --release --locked -- --session codex tests/fixtures/codex.jsonl` with Session and Detail visible.
2. Select an Execution tool/shell brick (not a round dot). Confirm Detail shows expandable `Input`, `Result`, and `Output` sections.
3. Click `Input`, confirm it collapses to `Input · collapsed` while `Result` and `Output` remain open; click again to expand. Repeat with `Result` and `Output`.
4. Focus Detail and press `Tab` then `Space`; confirm the focused standalone header toggles and is scrolled into view in a short pane.
5. Collapse a section, use Copy, and confirm the copied semantic body omits it while other expanded sections remain complete. Press `Enter` for Metadata, confirm Copy includes the collapsed section and metadata, then return and confirm the section remains collapsed.
6. Confirm standalone brick formatting, pin/follow behavior, scrolling, and independent per-view expansion remain intact.
