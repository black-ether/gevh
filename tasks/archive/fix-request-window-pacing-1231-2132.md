Agent: PI (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-31 21:32:42 +0800 CST
End time: 2026-12-31 21:46:22 +0800 CST

- Outcome: GEV request text sections now reveal inside the recorded request window (request_start + ttft through request_end) with one generation span split across the request's text sections; Codex fallback pacing, sequential reveal, instant tool results, catch-up, and seek/pause behavior are preserved.

## Requirements checklist

- [x] Keep sequential reveal, instant tool results, catch-up, and seek/pause behavior unchanged.
- [x] Schedule a gev request's text sections inside its request window: start at request_start + ttft and complete by request_end; reveal does not run past request_end into tool execution.
- [x] Split one generation span across the request's text sections instead of giving each the full span: thinking takes `reasoning_tokens / completion_tokens` when usage carries it, remaining span goes to content/tool-call arguments in document order, and usage-less requests share by grapheme count (derived/estimated; details in How).
- [x] Codex and other sources without recorded ttft/duration keep the current bounded fallback pacing.
- [x] Tests: GEV fixture verifies thinking + final + tool-call arguments complete by request_end and not during tool execution, thinking progress matches the token share within rounding, and existing sequential/catch-up tests pass unchanged. Existing GEV activity-Detail test updated to valid timestamps and the new window schedule.
- [x] Verification: Windows-native suites run once each, no WSL/Linux, including `cargo test --lib` and all four available integration targets; details below. Record updated, closing commit and push to `feat/ui-redesign-3a` follow.

## What changed

Touched files:
- `src/execution/reveal.rs`
- `src/execution.rs`
- `src/session/playback.rs`
- `src/app/search.rs`
- `src/session/playback/tests.rs`

Implementation:
- `Playback::record_time(line)` exposes the complete-capture scheduled offset even for not-yet-delivered records, and `Playback::revealed(line)` distinguishes seeked/finalized completion from an active prefix.
- `RevealSchedule::for_document` scans reveal groups in document order (honoring collapsed/filtered Detail bodies; search scans the unfiltered document) and maps groups whose record or linked ancestor belongs to a GEV model request with recorded `duration_ms` + `time_to_first_token_ms`.
- Request window is `[request_start + ttft, request_end]` in scheduled playback time, clamped to the request bounds. Each visible request text group receives a fixed share of `request_end - window_start`; groups start at `max(window_start, ready_at)`, advance sequentially, and are forced complete at `window_end` (and by existing catch-up/seek rules).
- Section split: usage-bearing request gives thinking section groups `reasoning_tokens / completion_tokens` of the span and splits the remainder among non-thinking groups (content, tool-call arguments) in document order by grapheme weight; without a usage split, all visible request text groups share the span by grapheme weight. Weights come from rendered-block source graphemes (`document::block_text`), an estimate of rendered grapheme units.
- `Reveal::pacing` and `generation_span` are unchanged for non-request groups, including Codex synthetic duration/ttft records and bounded gap fallback.
- `RevealRun` receives the document to build the same request schedule for playback search visibility; Body builds the schedule for each document render.

## How

- GEV response sidecars attach reasoning/content/tool-call occurrences at `request_end`; the request is identified from the owning Model activity's `request_start`/`request_end` records, including through linked tool/command activities. The window start uses `request_start` scheduled time + `time_to_first_token_ms`; the deadline is `request_end` scheduled time, so reveal cannot overlap subsequent tool execution.
- Sequential reveal stays pure: the schedule is precomputed per document render from playback position + document and consumed in order by the existing `ready_at`/`apply_plan` machinery; no persistent queue added. Hidden/folded sections are absent from the scan (or skipped as collapsed), so they do not reserve time or stall later sections.
- Pause keeps the same playback elapsed; seek forward marks records revealed via `Playback::revealed` and completes them, while backward seek re-derives the prefix/window state. Existing catch-up bound remains 2 delivered records.
- Split numbers (labels): **derived** GEV window start/end and span from scheduled record times; **derived** thinking share = `reasoning_tokens / completion_tokens` from usage (`semantic::tokens`, clamped to 0..1), remaining share = `1 - ratio`; **estimated** remaining content/tool-call allocation by grapheme weights in document order; **estimated** usage-less split by grapheme weights. These are estimates because GEV records no per-section timestamps or output-token counts beyond total completion/reasoning usage.
- Measured/derived fixture values: GEV fixture augmented with request_start 1000 ms, request_end 2000 ms, duration 1000 ms, ttft 200 ms -> window 1200–2000 ms, span 800 ms (**derived**); usage 60 reasoning / 100 completion -> thinking ratio 0.6, thinking share 480 ms, remainder 320 ms (**derived**); at 1600 ms (50% of span) test verified 37–42 of 47 thinking graphemes visible (**measured/derived with rounding**), at 1700 ms thinking full while content/args not full (**measured by test**), at 2000 ms and during execution at 2010 ms all three complete with `pending == false` (**measured by test**). Activity-Detail fixture with 12/24 usage -> 0.5 ratio, 1200 ms duration / 200 ms ttft -> 1000 ms span, 500 ms args share; test verified partial at 1450 ms and complete at 2200 ms (**measured/derived**).
- Before-state baseline reproduced on d94badd: the new regression test failed at 1100 ms (before request_start + ttft) showing full Thinking, Progress, and shell action text from the future response when rendered from the full snapshot; after the change the same assertion passes and sections stay unstarted until 1200 ms.

## Verification

Ran on Windows native (no WSL/Linux), once each after final code edits:
- `cargo check --all-targets`: passed, no warnings.
- `cargo test --lib`: **1325 passed, 0 failed, 27 ignored** (79.26 s; ignored includes pre-existing `private_reference` requiring `GEVH_REFERENCE` and other pre-existing ignored tests).
- `cargo test --test duration_terminal`: **1 passed, 0 failed**.
- `cargo test --test session_discovery`: **8 passed, 0 failed**.
- `cargo test --test transcript_bundle`: **20 passed, 0 failed**.
- `cargo test --test windows_console_input`: **1 passed, 0 failed**.
- Integration targets: all four available targets ran; none skipped (they cover terminal/playback CLI, session discovery/import, transcript/bundle document paths, and Windows console input).
- New/updated tests: `session::playback::tests::gev_request_text_stays_in_request_window_and_splits_thinking_share`; `session::playback::tests::gev_request_span_paces_tool_call_arguments_in_activity_detail` updated for valid timestamps and window schedule. Existing sequential, catch-up, seek, hidden/folded, tool-result, and Codex fallback tests all passed unchanged.
- Not run / not clean (pre-existing repository state): no WSL/Linux verification; no owner hands-on interactive TUI visual check; repo-wide `cargo fmt`/`clippy` are not clean due pre-existing unrelated files and were not made gates for this change.

## Left over

- Owner Windows hands-on check of GEV playback visual pacing in the real recording/TUI.
- Pre-existing untracked repository files (`bash.exe.stackdump`, `gev-change ...md`) remain untouched and uncommitted; not task-owned.
- Working tree after closing commit: clean apart from those two pre-existing untracked files.

## Original prompt
