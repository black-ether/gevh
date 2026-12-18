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
