- **Outcome** — Done in four local commits. Ready for manual visual acceptance.
- **What changed** — Duration coloring now covers 295/368 activities, up from 252. Selections follow matching activities across modes, Duration uses neutral highlights, and Detail shows selected-activity progress.
- **How** — Verified all six fixtures and the private recording. Formatting, strict Clippy and all 195 clean Windows tests passed with no skips. TestBackend and Windows ConPTY checks passed. [Rendered examples and manual checks](../docs/DURATION-PROFILE.md#manual-acceptance)
- **Left over** — Physical display appearance awaits your review. Call-to-result estimates include delivery delays. Replay percentages use observed activities. Unrelated edits are intact. Timeline and seeking remain deferred.
- **Binary size** — 2,306,048 → 2,324,992 bytes on Windows with `cargo build --release --bin gevh`.

Agent: Codex
Started: 2026-12-13T20:09:34+08:00
Completed: 2026-12-13T20:26:24+08:00

## Requirements

- [x] G1. Qualify correlated native response intervals, preserve stronger evidence and measure coverage.
  - Where: `semantic/response.rs`, `semantic/tools.rs` and `execution.rs` qualify and display native pairs independently of durations.
  - Evidence: Three tool_interval tests including the reference. Duration coloring rises from 252 to 295 of 368 activities, adding 41 public and two private pairs.
- [x] G2. Map and reveal reliable selections across modes without changing independent state or pins.
  - Where: `src/context.rs`, `src/app.rs`, `src/ui.rs`. Pins resolve by round ID, source line and ordinal within the source record.
  - Evidence: All 24 Context tests passed, including retained results, identical messages, replacement copies, command fallback, late round reveal and density preferences.
- [x] G3. Show neutral Duration selection and verify real and simulated rendering.
  - Where: `src/appearance.rs`, `src/ui.rs`, `tests/duration_terminal.rs`, `src/app/playback_tests.rs`. Use bright neutral fill with theme ink, restricted to the dot and outcome cells at inference boundaries.
  - Evidence: Six Duration tests, the incremental Crossterm test and eight playback UI tests including the reference passed. A previous Live pan assertion assumed every switch restored scroll even for mapped targets. It now tests an unmapped command alongside the separate reveal tests. Interactive Windows ConPTY exited normally after six profile toggles, density navigation, mouse input and two resizes. Captured neutral fill, no SGR 58, conceal or blink.
- [x] G4. Show selected activity and round progress with playback-safe counts and clocks.
  - Where: `src/session/playback.rs` retains clock validity alongside existing deadlines. `src/session/model.rs`, `src/execution.rs` and `src/ui.rs` resolve and format selected positions. Unavailable offsets use a dash and normalized fallback gaps carry ≈.
  - Evidence: 17 playback tests including pins, Live, Follow, missing and reversed observations, subsecond gev sessions, initial and retained content, pause and EOF. Codex round 03 is at 28 s, its retained result first appeared at 11 s.
- [x] Verify fixtures and reference, update milestone and examples, run formatting, strict Clippy and a clean suite.

  - Where: `PLAN.md`, `MAP.md`, `docs/DURATION-PROFILE.md`, `docs/duration-profile.svg`, Context and playback guides.
  - Evidence: Fresh HEAD export plus only this step's six Rust files matched the intended sources. `cargo fmt -- --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked --all-targets -- --include-ignored` with GEVH_REFERENCE passed (191 library, 3 application, 1 integration). Final ConPTY run displayed both progress labels during playback, with profile switching, mouse and keyboard input, resize and clean exit. No conceal, blink or SGR 58. SVG regenerated from TestBackend cells and parsed as XML. A truncated stdout pipe and missing fixture files in the separate capture directory were corrected before successful reruns. No paid requests or publication.

## Plan

- Qualify native call-to-result observations for Execution timing and Duration colors
- Carry semantic selection between Execution and Context
- Highlight Duration selections with neutral theme colors
- Show selected session progress in imported Detail and document visual checks

## Original request

# Timing fallback, selection continuity and session progress

The Duration rendering regression has been resolved and the profile is accepted.

Implement four focused improvements before proceeding to the playback timeline.

## G1 — Tool response interval fallback

Some imported tools lack an explicit duration despite having correlated call and result observations.

For example, request_user_input_async displays Duration unavailable between two timed model rounds.

Investigate and implement a qualified tool response interval using the existing native call/result correlation.

Timing precedence:

1. Existing supported activity duration.
2. Existing qualified wrapper duration.
3. Correlated call-to-result observation interval.
4. Unavailable.

Requirements:

- Use native timestamps associated with the same tool invocation.
- Preserve call identity, turn and session scope.
- Distinguish observed call-to-result intervals from exact execution durations.
- Handle multiple results, partial results, delayed results and ambiguous ownership conservatively.
- Preserve recorded zero.
- Reject invalid or reversed timing.
- Do not assume that adjacent model accounting records enclose the complete tool operation.
- Surrounding activity timestamps may describe a contextual gap, but must not automatically become the tool's duration.
- Keep unavailable timing when no defensible measurement exists.

Expose the qualified fallback in Detail using concise terminology such as:

Call to result · ≈1.284 s

Allow eligible tool response intervals to participate in Duration coloring.

Preserve existing model response intervals and independently recorded shell, wrapper and nested execution durations.

Report how much additional timing coverage this provides.

## G2 — Selection continuity across modes

When switching between Execution and Context, preserve the selected semantic target wherever a corresponding occurrence exists.

- Model inference dots map directly to the same round identity.
- Messages, calls and results map through their established content and activity relationships.
- Prefer the currently selected Context round if it contains the matching occurrence.
- Otherwise, use the earliest established matching occurrence.
- Context occurrences map back to their originating Execution activities where supported.
- Do not match by identical text or content hash alone.
- Do not map shell activities to unrelated tool results.
- Preserve destination selection when no reliable correspondence exists.
- Reveal the mapped selection within the destination viewport.
- Preserve independent mode scrolling and density preferences.
- Preserve Pinned and Live Detail behavior.

Use stable identities rather than positional indexes.

## G3 — Improve Duration selection visibility

The current underline is insufficiently visible, particularly at smaller densities.

Use a clearly distinguishable, high-contrast neutral selection highlight in Duration mode.

Prefer a bright neutral fill with contrasting glyphs, integrated with the existing theme system.

Preserve:

- Green selection in Rounds mode.
- Individual duration colors for unselected activities.
- The selected activity's actual timing color in Detail.
- Inference dot geometry.
- Failure and cancellation indicators.
- All four brick densities.

Do not reintroduce the previously resolved terminal rendering corruption.

Verify the actual terminal rendering path as well as TestBackend frames.

## G4 — Session progress in Detail

Add a compact session progress field to imported Detail.

Example:

Session · 89/171 (52%) · 00:08:15 / 00:15:27

Show:

- Selected activity position.
- Total activity count.
- Activity-position percentage.
- Selected activity's position in the playback timeline.
- Total recording playback duration.

Reuse the existing playback schedule and normalized observation timing.

Requirements:

- Progress describes the selected activity, not necessarily the current playback playhead.
- Activity-count progress and elapsed-time progress remain distinct.
- Use the first observation associated with the selected activity as its timeline position.
- Preserve unavailable timing rather than inventing a timestamp.
- For Context, distinguish the selected round position from the original introduction position of retained content.
- During incremental playback, do not expose future activity identities or content.
- Clearly distinguish observed activity counts from finalized recording totals where necessary.
- Keep the presentation compact and responsive to narrow Detail panes.
- Support Follow, Live and Pinned Detail.

Do not implement a progress chart or additional panel unless necessary.

## Verification

Verify against the existing Codex and gev fixtures and private reference recording.

Cover:

- Tool intervals with and without explicit durations.
- Ambiguous and delayed results.
- Additional timing coverage.
- Selection mapping in both directions.
- Repeated retained Context occurrences.
- Activities without Context counterparts.
- Duration selection contrast across themes and densities.
- Actual terminal rendering and repeated profile switching.
- Session progress during static inspection and playback.
- Independent activity position and elapsed-time calculations.
- Stable pins, identities and relationships.

Provide rendered examples and report remaining limitations.

## Constraints

No timeline bar or seeking implementation yet.

No new ingestion or timing architecture.

No fabricated timing or relationships.

No unrelated interface redesign.

Preserve unrelated workspace edits.

No paid model requests.

Commit timing, selection and progress changes separately.

Run focused regression tests, formatting, strict Clippy and one final clean local test suite.

Update milestone documentation and stop for manual visual acceptance.
