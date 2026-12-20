# feat — Detail configuration and session chrome

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-20 21:19:28 +0800
Completed: 2026-12-20 21:56:44 +0800

Baseline: `9cb0b2824fc320dc9612a5f44daff8fd6392c94f` on `q3-terminal-recording` (current local HEAD after the Detail simplification task). Final implementation commit is the HEAD reported in the closing reply; local commit only, not pushed or merged.

## Report

- Outcome: done. Compact Round header, session bottom bar, recording-path clipboard access and persistent Detail settings are implemented and verified. Flow mode was not implemented.
- What changed:
  - Round Detail now renders the compact two-line summary (`#5 Turn 01 · Round 05 · ≈5.984 s` and `41057 input · 36864 cached input · 242 output`) from semantic summary parts. Duplicate identity, model/status routine labels, abbreviated spend, separate Duration/Tokens labels, Round-mode playback progress, permanent navigation hints and the permanent Metadata control were removed; uncertainty markers, partial token accounting, exceptional response states, file links, pin and Live remain.
  - Session bottom bar uses recorded observation timestamps (`Session::recorded_span`), formats the local start as `YY/MM/DD/HH/MM` via one shared local-time conversion, and shows decimal minutes with one decimal when both endpoints exist. Round/position count, `read only` and diagnostics were removed; mode, title, identifier and dropdown/timeline controls remain. Missing timestamps/durations are not fabricated.
  - Displayed session identifiers are clickable only when `SessionRecord::recording_path()` resolves a source through the common session interface (static adapters, playback and live bindings). Clicking copies the canonical/absolute path through the existing OSC 52 clipboard transport (`take_clipboard_copy` consumed in `main.rs`), with an exact hit rectangle, `(copy path)` hint when room permits, and concise `Copied recording path` feedback. No path means no clickable target.
  - Detail settings popup opened by the `U+F1DE` gear beside pin, with keyboard (arrows/Tab/Enter/Space/Hide-Fold-Open keys/Esc), mouse row and direct state-cell interaction, focus and outside-click dismissal. Summary and command-execution toggles are independent; all supported semantic sections (User Input, Steering, Harness Input, Thinking, Progress, Execution, Tool Result, Final Answer, Native expressions, Previous Context, Metadata) have Hide/Fold/Open, identified by `SectionKind` at document construction rather than rendered headings. Settings compose into `appearance.conf` (`detail.*`, `detail.section.*`), missing keys keep compact defaults, Reset defaults restores them, and manual disclosure stays per-view temporary.
  - Metadata is a configurable section with Hide default, and remains explicitly reachable via `Enter`, the popup `View original evidence` action and `Copy metadata`/Copy when expanded, even when ordinary Metadata display is hidden.
- How: added `src/detail_settings.rs`; tagged semantic document blocks (`Summary`, `ExecutionOutcome`, section kinds/depths) and added `Document::apply_detail_settings` pre-pass; added shared recorded span/local-time helpers in `src/session/mod.rs`; added settings-aware execution/markdown entry points; wired popup/hits/input/persistence in `src/app.rs`, `src/app/detail.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/app/persist.rs`, `src/ui.rs`, `src/main.rs`; enabled the existing `time` crate `local-offset` feature (no new package, `Cargo.lock` unchanged); added focused regression module `src/app/detail_settings_tests.rs` and updated existing expectations for the intentional header/bottom/metadata changes.
- Verification:
  - `cargo fmt --all -- --check`: exit 0.
  - Focused: `detail_settings_tests` 7 passed; `app::round_detail_tests` 3 passed / 3 ignored; `app::playback_tests` 18 passed / 2 ignored.
  - Full suite once with `--test-threads=4`: `cargo test -- --test-threads=4` exit 0 — lib 685 passed / 0 failed / 17 ignored, main 9 passed, `duration_terminal` 1 passed, binaries/doc 0.
  - Focused coverage includes exact header, missing/partial timing/tokens, independent summary/execution toggles, local start/duration and missing-value behavior, codex/gev/playback/live path copy, no-path and narrow hit testing, popup keyboard/mouse/reset/persistence/narrow layout, Hide/Fold/Open and temporary overrides, metadata routes/copy, retained-history contract, plus existing pin/follow/Context/reveal tests in the full suite.
- Samples (actual TestBackend frames from `codex.jsonl`, 112×24 fixture):
  - Before (baseline `9cb0b28`, playback preview):
    ```
    #1 Round 01 · Model inference  Response recorded  tokens 21
    j/k scroll · Home/End                    ▸ Metadata [Enter]
    Observed · 1/1 (100%) · 00:00:07 / 00:11:09
    Turn 01 · Round 01 · Response recorded
    Duration · ≈7.164 s · Inferred
    Tokens · 21065 input · 12928 cached input · 121 output
    ...
    text Provider: -- ▾ Model: -- ▾ Profile: -- ▾  codex · id1 · Untitled · Round · 1/1 · read only · 0 diagnostics
    ```
  - After (final):
    ```
    #1 Turn 01 · Round 01 · ≈7.164 s
    21065 input · 12928 cached input · 121 output
    ...
    ▾ User
    example 8
    ▾ Steering
    example 12
    ▾ Progress
    example 16
    ...
    text Provider: -- ▾ Model: -- ▾ Profile: -- ▾   id1 · (copy path) · Untitled · Round · 26/12/12/19/48 · 0.1 min
    ```
- Windows manual verification:
  1. `cargo run --release -- --session codex tests/fixtures/codex.jsonl` in Windows Terminal (and once with `--no-osc8`). Select a round in Session and confirm the two compact header lines, no `Model inference`/`Response recorded`/`Duration ·`/`Tokens ·`/navigation hints/progress line, and the gear glyph `\u{f1de}` beside pin. Pin/Live and file link clicks still work.
  2. Check the bottom bar: timestamp `YY/MM/DD/HH/MM` in local time, duration `X.Y min`, mode, id/title, no position count/`read only`/diagnostics; hover/click id copies the absolute recording path and shows `Copied recording path`; test a live-created recording and a no-path/demo session.
  3. Open the gear popup; use arrows/Tab, Space/Enter, Left/Right, `h/f/o`, Esc and mouse clicks including direct Hide/Fold/Open cells; resize to 80×24 and 40×12. Toggle summary and execution fields; hide/fold/open User Input, Execution, Native expressions, Previous Context and Metadata; verify retained history never appears in ordinary Round Detail even with Previous Context Open.
  4. Set Metadata Hide, verify no permanent header control, then use `Enter`, popup `View original evidence`, popup `Copy metadata`, and Copy when expanded; verify clipboard contains metadata/`Activity ID`. Manually fold/expand a section, switch targets, confirm persisted default was not rewritten; restart to verify `appearance.conf`, then Reset defaults.
  5. In Context mode verify Context behavior and progress remain; with playback running verify reveal gating, pin/follow, and timeline; inspect `%USERPROFILE%\.gev\gevh\appearance.conf` for `detail.*`/`detail.section.*`.
- Left over: none changing requested behavior. Session timing uses recorded observation timestamps and the OS local offset per timestamp; filesystem mtime is never read. Ignored private-reference tests were not run (no `GEVH_REFERENCE`). Existing docs/README were not updated per AGENTS.md documentation rule; no private recordings or untracked artifacts were committed.

## Original prompt

# Q4.1d — Detail configuration and session chrome

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: current local HEAD after the Detail simplification task. Record exact revision.

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Objective

Simplify Detail headers and the session bottom bar, add recording-path clipboard access, and introduce persistent Detail presentation settings.

Do not implement Flow mode in this task.

## 1. Compact Round header

Replace the existing duplicated summary with:

#5 Turn 01 · Round 05 · ≈5.984 s
41057 input · 36864 cached input · 242 output

Remove from the default header:

- Duplicate round and turn identity.
- Model inference label.
- Routine Response recorded label.
- Abbreviated token count.
- Separate Duration and Tokens labels.
- Observed/playback position.
- Permanent navigation hints.
- Permanent Metadata control.

Preserve duration uncertainty markers and accurate token accounting.

Exceptional response states remain visible in relevant content.

Keep existing pin functionality.

## 2. Session bottom bar

Remove:

- Round count.
- Read-only label.
- Diagnostics count.

Add:

- Recorded session start timestamp formatted YY/MM/DD/HH/MM.
- Session duration in decimal minutes, one decimal place.

Use recorded session timestamps, not filesystem modification timestamps.

Use a consistent local-time conversion. Do not fabricate missing timestamps or durations.

Preserve mode indication and unrelated bottom-bar controls.

## 3. Session source path clipboard

Make the displayed session identifier clickable.

- Clicking copies the absolute recording source path.
- Provide a concise interaction hint.
- Use the existing clipboard transport.
- Resolve the path through the common session source interface.
- Support all current harness adapters.
- Support live-bound recordings.
- No path available: no misleading clickable target.
- Ensure correct hit testing when the identifier is truncated or hidden.
- Provide concise copy feedback.

Do not introduce Codex-specific path discovery into the UI.

## 4. Detail settings popup

Add a settings button next to the existing pin button.

Glyph: U+F1DE ().

Use the existing popup, keyboard, mouse and focus conventions.

Provide three default presentation states for supported sections:

- Hide.
- Fold.
- Open.

Include applicable sections such as User Input, Steering, Harness Input, Thinking, Progress, Execution, Tool Result, Final Answer, native expressions, Previous Context and Metadata.

Use the existing semantic section identities rather than matching rendered heading text.

Settings must not cause retained history to appear in ordinary Round Detail when it is outside that resource's presentation contract.

Provide independent visibility settings for:

Summary:
- Turn/round identity.
- Duration.
- Token usage.
- Response status.

Command execution information:
- Execution status.
- Exit code.
- Duration.
- Yielded session.
- Native process identity.

Keep the current compact presentation as the default.

Persist settings across launches using the existing configuration infrastructure. Existing configurations must load with sensible defaults.

Manual section disclosure is a temporary override and must not silently rewrite persisted defaults.

Provide Reset defaults.

Move Metadata into the configurable disclosure system. Preserve an explicit route to original evidence and Metadata Copy even when ordinary Metadata display is hidden.

## 5. Verification

Verify:

- Exact compact header layout.
- Missing and partial usage/timing.
- Narrow terminal widths.
- Correct session start and duration.
- Harness-agnostic path copy.
- Live-bound source paths.
- Popup keyboard and mouse interaction.
- Settings persistence and reset.
- Hide/Fold/Open behavior.
- Temporary disclosure overrides.
- Metadata access and Copy.
- Playback reveal gating.
- Existing pin/follow behavior.
- Existing Context mode behavior.

Run formatting, focused tests and the full suite once with --test-threads=4.

Provide actual before/after samples and Windows manual verification instructions.

## Constraints

- No Flow mode.
- No new wall modes.
- No parser expansion.
- No semantic projection redesign.
- No file watching or Changes tab.
- No recording-format changes.
- No new dependencies.
- No unrelated styling changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recordings.
- Commit locally; do not push or merge.

Report exact SHA, implementation details, tests and limitations.

Stop after this task.

## Requirements checklist

- [x] Compact Round header with exact summary and removed default chrome; duration uncertainty/token accounting preserved; exceptional states still visible; pin kept.
- [x] Session bottom bar removes round/read-only/diagnostics, adds recorded local start `YY/MM/DD/HH/MM` and duration in decimal minutes without fabricated values.
- [x] Session identifier copies absolute recording source path via existing clipboard transport + common session source interface (all adapters, live-bound); hint, truncation/hidden hit-testing, no-path behavior, feedback.
- [x] Detail settings popup (U+F1DE) with Hide/Fold/Open per semantic section identity, summary and execution sub-settings, compact defaults, persisted via config, temporary disclosure overrides, Reset defaults, Metadata configurable with explicit evidence/copy access.
- [x] Verification: formatting, focused tests, full suite `--test-threads=4`, before/after samples, Windows manual instructions.
- [x] Constraints honored; local commit only.
