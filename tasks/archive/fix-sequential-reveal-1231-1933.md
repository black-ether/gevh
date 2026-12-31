Agent: PI (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-31 19:33:05 +0800 CST
End time: 2026-12-31 20:08:05 +0800 CST

- Outcome: Recorded playback now reveals visible sections sequentially, shows Tool Result output whole at its due time, paces model text over recorded generation spans (including tool-call arguments in activity Detail), bounds fallback pacing and catch-up lag, and auto-unfolds the animating section in live recorded playback.

## Requirements checklist

- [x] Instant appearance: Tool Result output appears whole the moment it is due; user/steering input has no reveal pacing and does not stream.
- [x] Sequential reveal: only the earliest incomplete visible reveal group animates; waiting group headers may render but content is clipped to zero; section Hide/Fold filtering removes non-visible groups before sequencing; auto-unfold targets the animating section.
- [x] Real pacing: `generation_span` applies to text blocks across the owning/session activities and linked request parents, not just a matching record on the current activity; `2000 ms` span = `duration_ms - time_to_first_token_ms` applied in tests; fallback gap pacing bounded to effective speeds `[rate/4, rate]` (default 60 cps => 15–60 cps; duration `units/rate` to `4*units/rate`) with the 6 s cap retained.
- [x] Catch-up: lag bound is **2 delivered records** (`MAX_RECORD_LAG = 2`); when `delivered_records() - record > 2` the older group is completed immediately and the next group starts at the current playback elapsed time. Pausing freezes elapsed/reveal; seeking re-derives from the new prefix (backward resumes sequential animation, forward marks delivered content complete).
- [x] Purity: sequencing state is local to each document build from `Playback::elapsed`, `delivered_records`, record ages/gaps and rendered document lines; no persistent queue. Hidden/folded sections are filtered out before Body sequencing; manually folded auto-unfold suppression is respected.
- [x] Required coverage added: (a) adjacent sequential sections, (b) whole tool result at due time, (c) catch-up bound, (d) backward/forward seek state, (e) hidden/folded and manually folded sections do not stall later sections. Added GEV activity-Detail span test and live auto-unfold animating-section test.
- [x] Verification: Windows-native suites run once each (`cargo test --lib`, `duration_terminal`, `session_discovery`, `transcript_bundle`, `windows_console_input`); details below.
- [x] Push authorized by owner; pushed after closing commit.

## What changed

Touched files:
- `src/execution/reveal.rs`
- `src/execution.rs`
- `src/session/playback.rs`
- `src/app/search.rs`
- `src/app/live_tests.rs`
- `src/app/playback_tests.rs`
- `src/app/execution_wall_tests.rs`
- `src/app/turn_wall_tests.rs`
- `src/session/playback/tests.rs`

Implementation:
- `Reveal::plan_group` schedules visible groups in document order with local `ready_at`; `start = max(record_at, ready_at)`. `Output` and single-unit groups are instant. `Text` uses `span = duration_ms - time_to_first_token_ms` when found, otherwise gap since `record - 1` bounded to `[rate/4, rate]` effective speed; `Lines` stays 1 line per 65 ms. Cap is 6 s from group start (threshold `min(completion_time, 6s)`).
- `generation_span` checks matching records first, then owning activities/details and linked request parents, using `session` now passed by all Detail builders (including activity/Tool Detail).
- `Body::document` records group completion in order, clips to the sequential plan, defers gates until matching groups resolve, and removes invisible gate lines with section line reindexing. Search uses `RevealRun` with the same ordering/catch-up rules.
- `render_document` computes disclosure with a baseline pass; during recorded live auto-reveal it keeps the baseline when a visible animating section exists (so a waiting hidden section is not unfolded early), otherwise applies the existing delivered-frontier auto-unfold.
- `Playback::record_gap(line)` exposes the scheduled gap from the previous record; `MAX_REVEAL_RECORD_LAG` is exposed for the catch-up regression test.
- Updated old tests whose assertions encoded the replaced behaviour (instant Tool Result/outcome gate, bounded Codex fallback pacing, new GEV span timing).

## How

- Sequential first-incomplete ordering is a pure calculation inside one `Body::document` call; no mutable per-frame queue exists outside it. `start > now` clips later groups to zero while rendering their section headers; gates wait on all matching groups.
- Hidden/Fold sections are removed by existing document disclosure filtering before sequencing, so they cannot contribute blocking groups. Manually folded sections (`expansion = false`) suppress auto-unfold and are likewise excluded.
- Catch-up compares each visible group's `record` with `Playback::delivered_records()`; groups more than 2 records behind frontier complete immediately rather than extending the queue.
- Seek semantics reuse existing `Playback::age` (`line <= revealed_through` is complete) so forward seeks land complete and backward seeks rebuild the prefix before replaying sequentially.
- Numbers (labels): **derived** span threshold `span*(units-1)/units`; **derived** fallback duration bounds `units/rate .. 4*units/rate` and effective speed `rate/4 .. rate` (default 60 cps => 15–60 cps); **derived** lag bound 2 delivered record lines; **measured by tests** two 20-grapheme sections with 2000 ms recorded span (2200 ms - 200 ms) complete first at ~1900 ms, second shows 2 graphemes at playback 3000 ms and is complete by 5000 ms; **measured by test** 64-grapheme tool output is whole at age 0 when due; **measured by test** four 20-grapheme sections with 10000 ms span capped at 6 s show lag exactly 2 records for records 4/5/6 at frontier 6/7/8 and complete records 3 records behind; **measured by test** GEV 1200 ms - 200 ms = 1000 ms span paces Tool activity arguments (contains `printf` at ~493 ms while rate-1 fallback would be ~1 grapheme; full at ~1193 ms); **derived** 6 s cap per group start.

## Verification

Ran on Windows native (no WSL/Linux), one pass each:
- `cargo test --lib`: **1324 passed, 0 failed, 27 ignored** (83.95 s; ignored includes pre-existing `private_reference` requiring `GEVH_REFERENCE` and other pre-existing ignored tests).
- `cargo test --test duration_terminal`: **1 passed, 0 failed**.
- `cargo test --test session_discovery`: **8 passed, 0 failed**.
- `cargo test --test transcript_bundle`: **20 passed, 0 failed**.
- `cargo test --test windows_console_input`: **1 passed, 0 failed**.
- Required new/covered tests: `session::playback::tests::adjacent_text_sections_reveal_sequentially`, `tool_result_appears_whole_at_due_time`, `sequential_reveal_catches_up_to_delivered_record_frontier`, `seek_rederives_sequential_reveal_without_stale_queue`, `folded_or_hidden_sections_do_not_stall_the_reveal_queue`, `gev_request_span_paces_tool_call_arguments_in_activity_detail`; `app::live_tests::live_auto_unfold_targets_the_animating_section_not_a_waiting_hidden_one`.
- Updated old expectations for intentional behaviour changes: `playback_reveals_only_observed_content_and_flushes_at_eof`, `turn_detail_playback_reveals_gate_final_answers_without_future_leaks`, `execution_detail_playback_reveals_gate_output_without_future_leaks`, `round_detail_reveal_gates_operation_results_status_and_final_answers`.
- Not a clean pass (pre-existing repository state): `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check` report many pre-existing issues in untouched files (e.g. `src/session/codex.rs`, `src/ipc/server.rs`, unformatted unrelated tests); touched new logic has no new clippy diagnostics after fixing the new ones.
- Could not verify: owner's Windows hands-on visual TUI gate and private reference rollout (not available); no real interactive terminal playback session was run. No docs changed.

## Left over

- Owner Windows hands-on check of live playback visual pacing, sequential reveal, and auto-unfold across Flow/non-Flow and resize/refold.
- Pre-existing untracked repository files (`bash.exe.stackdump`, `gev-change ...md`) remain untouched and uncommitted; they are not task-owned.
- Working tree after task commit: clean apart from those two pre-existing untracked files.

## Original prompt
