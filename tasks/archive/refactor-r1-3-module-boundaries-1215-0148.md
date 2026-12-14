# refactor — R1.3 remaining stable module boundaries

- Agent: Coder S
- Started: 2026-12-15T01:47:57+08:00
- Completed: 2026-12-15T02:08:47+08:00
- Repository: https://github.com/black-ether/gevh
- Branch: `r1-app-test-module-relocation` (continues from `cb8ac1c`)
- Baseline for this round: `cb8ac1c` — R1.2 accepted (`src/app.rs` 1,824 lines, 282 tests)

## Report

- Outcome: done. Detail/Answer coordination and the playback transport are now child modules,
  and `viewport_tests` is split by responsibility; behaviour, state ownership, public surface
  and every rendered frame are unchanged.
- What changed: new `src/app/detail.rs` (224 lines) and `src/app/playback.rs` (133);
  `src/app.rs` 1,824 → 1,488 lines. `src/app/viewport_tests.rs` 3,517 → 952 lines became
  `view_tests.rs` (10 tests), `nav_tests.rs` (12), `detail_tests.rs` (10), `live_tests.rs` (5),
  the narrowed `viewport_tests.rs` (19) and `test_support.rs` (21 shared fixtures).
  `docs/R1-RESPONSIBILITY-MAP.md`, `MAP.md`, `PLAN.md` and the R1.2 field-visibility wording
  updated.
- How: the same production cutter as R1.2 (verbatim block cut, `pub(super)` derived from call
  sites) and a test splitter that partitions items by name and proves each block byte-identical
  to `HEAD`. Verified per extraction with token comparisons, `cargo check`, `fmt`, strict clippy
  and `cargo test --lib`; one `--all-targets` checkpoint at the end.
- Left over: none failing. One known PTY flake observed and recorded. `main` untouched, no L4.1
  work started; the branch was pushed for independent evaluation.
- Accepted: R1.3 accepted as part of R1 at `3437dac`; Hana and Ether both reported no blocking
  defect. Close-out corrections applied after that revision: 59 baseline comment lines restored,
  counting conventions written into [the map](../../docs/R1-RESPONSIBILITY-MAP.md#counting-conventions),
  `insert_missing_shell` made private again and nine `Inspection` fields narrowed. Record
  archived at close-out.

## Original prompt (verbatim)

> # R1.3 — Remaining Stable Module Boundaries
>
> R1.2 accepted following reported verification and physical launch testing.
>
> Continue from `r1-app-test-module-relocation` at `cb8ac1c` or its documentation-only descendant.
>
> Reuse Ether's research and the extraction-and-verification procedure established during R1.1–2. Update the existing skill rather than creating an overlapping skill.
>
> ## Objectives
>
> Complete the behavior-preserving application decomposition before independent evaluation.
>
> ### A. Production extraction
>
> Extract:
>
> - Detail and Answer coordination, with related supporting types → `app/detail.rs`.
> - Playback transport and coordination → `app/playback.rs`.
>
> Inspect actual dependencies before deciding where prompt submission and glyph-related helpers belong.
>
> Settings keyboard handling has already moved to `input_key.rs`. Do not create another module unless a coherent responsibility justifies it.
>
> ### B. Test organization
>
> Review the 3,517-line `app/viewport_tests.rs`.
>
> Where existing test groups and helper dependencies permit, separate tests by responsibility:
>
> - Session view ownership and lifecycle.
> - Navigation and input.
> - Viewport geometry and rendering.
> - Detail behavior.
> - Live updates and playback.
>
> Reuse existing test modules where appropriate.
>
> Preserve shared helpers without duplication. Keep tightly coupled tests together rather than forcing artificial boundaries.
>
> Preserve test bodies, fixtures and assertions. Account explicitly for test-path changes.
>
> ## Keep centralized
>
> Do not extract or redesign:
>
> - Shared session projection construction.
> - Session source selection and snapshot ownership.
> - Recording registration and replacement.
> - View-to-session binding.
> - Application initialization.
> - Frame scheduling and redraw coordination.
>
> These responsibilities will be reconsidered during L4.1.
>
> ## Constraints
>
> - No production behavior changes.
> - No state ownership changes.
> - No new architectural abstractions.
> - Preserve public APIs and re-exports.
> - Use the narrowest necessary visibility.
> - Preserve terminal ownership, tab persistence, zoom and independent Session views.
> - Reconcile the R1.2 report's statement that two fields received visibility changes with its statement that no field changed visibility.
>
> ## Verification
>
> For intermediate extractions, use token-equivalence checks, compilation, formatting and targeted tests.
>
> At the final checkpoint:
>
> - Compare function and test inventories against the accepted pre-R1 baseline.
> - Account for every relocated function, supporting type and test.
> - Confirm equivalent implementation bodies and unchanged behavioral assertions.
> - Run the full regression suite, Clippy and release build.
> - Compare all eight established benchmark dump configurations.
> - Record final file sizes, line counts and binary sizes.
>
> Do not repeatedly run the full test suite without a specific verification need.
>
> Record known intermittent PTY failures without reopening their investigation.
>
> ## Deliverables
>
> Commit coherent extraction steps separately.
>
> Update MAP.md, PLAN.md and task records.
>
> Produce a consolidated R1 before/after responsibility map.
>
> Push the branch and stop at awaiting evaluation.
>
> Do not merge into main. Do not begin L4.1.
>
> The next assignment will be independent evaluation by Ether.

## Reconciliation — R1.2 visibility wording

The R1.2 record said both "3 types and 2 fields gained `pub(super)`" and "no field
visibility changed anywhere". Both were about the same two fields; the second sentence was
wrong as written. Corrected in
`tasks/refactor-r1-2-app-decomposition-1215-0110.md`: two fields did change
(`PendingTabs::shells`, `PendingTabs::active`, `pub(super)`, read by `terminals.rs`), and no
**`App`** field changed visibility at any point in R1.1–R1.2.

## Plan

### A. Production

1. `app/detail.rs` ← Detail/Answer coordination and its supporting types.
2. `app/playback.rs` ← playback transport.

Deliberately staying in `app.rs` (centralized, per the prompt), with the reason recorded:

- `submit_question` / `submit_prompt` — they mutate the shared session model
  (`session.submit_question`, `arrived`, `latest_question`, `session_started`) and then set
  a Session view's selection; that is session-source plus view-binding policy, not Detail
  coordination.
- `status_glyph` / `kind_glyph` / `tile_glyph` — they render wall tiles, tab labels and the
  status column for every pane kind and only read `self.glyphs`/`clock_ms`; they are not
  Detail-specific, and a `glyphs.rs` would be a module with no state of its own.
- `next_detail_completion` — a frame-scheduling deadline (`next_wakeup`, `advance_session`)
  that reads Detail state; frame scheduling is centralized by instruction.
- `restart_session`, `sync_wall`, `sync_session_views`, `tick`, `next_wakeup`,
  `advance_session` — centralized by instruction.

### B. Tests

Split `app/viewport_tests.rs` by responsibility where the groups are already separable,
keeping shared fixtures in one place rather than duplicating them. Plan refined against the
actual test list before the split; test names and bodies stay byte-identical apart from the
module path, and the path changes are listed explicitly in the record.

## Log

### Step A1 — `app/detail.rs`

- Moved: `detail_event_index`, `detail_event`, `detail_id`, `detail_input`,
  `prepare_detail`, `set_detail_scroll`, `toggle_metadata`, `open_imported_file`,
  `toggle_live`, `toggle_detail_pin`, `answer_viewport`, `answer_event`; items `DetailId`,
  `TextViewport` (+ `impl TextViewport`), `DetailView`.
  `src/app.rs` 1,824 → 1,605 lines; `detail.rs` 224 lines. All 16 blocks verified verbatim
  in `HEAD:src/app.rs` (cutter) and 15 re-checked by `verify_moved_blocks.py` after
  formatting — zero re-wraps, zero token differences.
- Visibility changes (all `pub(super)`, i.e. visible in `app` and its children):
  methods `detail_event` (called by `next_detail_completion` in `app.rs` and
  `input_key.rs`), `detail_id` (`managed.rs` plus the tests), `toggle_metadata` /
  `open_imported_file` (`input_key.rs`, `input_mouse.rs`), `toggle_live` (`managed.rs`,
  `input_mouse.rs`), `toggle_detail_pin` (`managed.rs`, `input_key.rs`, `input_mouse.rs`);
  `TextViewport` fields `event`, `scroll`, `page`, `max_scroll` and methods `scroll_by`,
  `handle_scroll_key` — the existing test modules read and drive them directly.
  - `content_scroll` stays private: only `detail.rs` touches it.
  - `detail_event_index`, `detail_input`, `prepare_detail`, `answer_viewport` keep
    `pub(crate)` (`ui.rs`); `set_detail_scroll`, `answer_event` keep `pub`; `DetailId`,
    `TextViewport`, `DetailView` keep `pub(crate)`.
- Re-export: `pub(crate) use detail::{DetailId, DetailView, TextViewport};` in `app.rs`
  keeps `crate::app::DetailId` (`managed.rs`) and `crate::app::TextViewport` (`ui.rs`)
  resolving, and keeps the test modules' `use super::*;` working. No other file changed.
- Kept in `app.rs` by decision: `submit_question`/`submit_prompt` (they mutate the shared
  session and the Session-view selection) and `status_glyph`/`kind_glyph`/`tile_glyph`
  (cross-cutting tile/tab/status rendering, not Detail-specific).
- Verification: `cargo check --all-targets`, `cargo fmt -- --check`, strict clippy clean;
  `cargo test --lib` 272 passed / 0 failed / 10 ignored.

### Step A2 — `app/playback.rs`

- Moved: `playback_control`, `control_at`, `timeline_preview`, `seek`, `advance_playback`;
  items `TimelineDrag` (+ `impl TimelineDrag`). `src/app.rs` 1,605 → 1,477 lines;
  `playback.rs` 133 lines. All 7 blocks verified verbatim in `HEAD:src/app.rs`, then
  re-checked after formatting: zero re-wraps, zero token differences.
- Visibility changes (all `pub(super)`): `seek` (`input_mouse.rs` releases a timeline drag
  through it), `advance_playback` (`tick` in `app.rs`), `control_at` and
  `TimelineDrag::update` (the playback tests drive the transport with an explicit `now`),
  `struct TimelineDrag` and its `track`/`total`/`target` fields (`input_mouse.rs` builds
  one and `timeline_preview`/the tests read `target`).
- Re-export: `use playback::TimelineDrag;` in `app.rs` for the `timeline_drag` field;
  `input_mouse.rs` and the test modules keep the name through `use super::*;`.
- Kept in `app.rs` by decision: `restart_session` (recording replacement), `tick`,
  `next_wakeup`, `advance_session` (frame scheduling), and the `playback`/`imported` fields.
- Note for the procedure: the caller grep that derives visibility must include the
  `#[cfg(test)]` modules. Filtering them out here missed `control_at`, `TimelineDrag::update`
  and three fields, which then surfaced as 33 compile errors instead of a derived list.
- Verification: `cargo check --all-targets`, `cargo fmt -- --check`, strict clippy clean;
  `cargo test --lib` 272 passed / 0 failed / 10 ignored.

### Step B — split `app/viewport_tests.rs` by responsibility

`viewport_tests.rs` (3,517 lines, 56 tests, 25 helpers) is now five modules plus one
shared fixture module. Every test block, helper block and the `Inspection` fixture moved
verbatim (column 0 stays column 0); `test_support` helpers and `Inspection` carry
`pub(super)` so siblings can import them.

| Module | Tests | Helpers | Lines |
|---|---:|---:|---:|
| `src/app/viewport_tests.rs` | 19 | 2 | 952 |
| `src/app/view_tests.rs` | 10 | 0 | 644 |
| `src/app/nav_tests.rs` | 12 | 1 | 750 |
| `src/app/detail_tests.rs` | 10 | 0 | 464 |
| `src/app/live_tests.rs` | 5 | 1 | 455 |
| `src/app/test_support.rs` | 0 | 21 | 198 |

Shared fixtures in `test_support.rs` (21): `app_with_events`, `two_panes`, `frame`,
`body_text`, `key`, `mouse`, `click`, `wheel`, `tile`, `position`, `identity`,
`inspection` (+ the `Inspection` fixture), `imported_session`, `wall_body`,
`mode_button`, `tab_rect`, `recording`, `play_to`, `drawn_slots`, `block_for`, `alt_z`.
Single-user helpers travel with their test: `shift_wheel` (nav), `empty_cell` and
`row_text` (wall/geometry), `playback_button` (live). No helper is duplicated.

Responsibility groups:

- `view_tests` — Session view ownership and lifecycle: per-tab/pane allocation, mode
  independence, projection reindexing, close/reopen, the four reset paths, the reveal
  target, follow-vs-pin selection ownership.
- `nav_tests` — navigation and input: per-view selection/scroll/follow, tab and mode
  navigation, wheel dispatch, text selection, width-dependent key navigation.
- `viewport_tests` (kept, narrowed) — viewport geometry and rendering: reprojection,
  drawn-slot indices, saved positions across mode switches and resizes, parked-wall
  selection, and the eleven pane-zoom tests.
- `detail_tests` — Detail behaviour: unpinned source, pin/live independence, source
  switching, identity across seeks, detail input/scrollbar geometry, redraw deadlines,
  state survival, pin clearing, Answer viewports.
- `live_tests` — live updates and playback: recorded playback reaching every view,
  projection tracking during playback, detail source under playback, seek clamping,
  play/seek equivalence.

Test-path changes (37; every other test keeps its path):

- `app::detail_tests` (10): `a_pinned_detail_keeps_its_identity_across_sources_and_seeks`, `an_unpinned_detail_reads_the_session_view_input_last_reached`, `answer_viewports_have_independent_wrap_limits_and_page_heights`, `clock_redraws_only_when_a_running_detail_is_visible`, `detail_input_and_scrollbars_use_the_receiving_panes_geometry`, `detail_state_survives_switching_and_is_discarded_by_close_or_replace`, `pinned_and_live_details_ignore_input_in_another_session_view`, `pinned_running_event_updates_without_animation_or_selection`, `removed_event_and_session_restart_clear_pins`, `switching_the_source_between_views_switches_the_details_mode_and_subject`
- `app::live_tests` (5): `a_playing_recording_reaches_every_view_and_only_following_walls_advance`, `execution_and_context_views_track_their_own_projections_during_playback`, `playback_and_rendering_never_move_the_detail_source_and_live_tracks_the_recording`, `playing_and_seeking_deliver_the_same_projection_to_every_view`, `seeking_keeps_live_selections_and_clamps_dead_ones_in_every_view`
- `app::nav_tests` (12): `brick_size_and_follow_stay_per_view`, `execution_and_context_panes_navigate_and_pan_independently`, `imported_codex_navigation_and_pin`, `imported_inference_slots_follow_and_pin_by_round`, `session_navigation_uses_the_receiving_pane_width`, `text_selection_invalidates_before_copy_after_view_changes`, `text_selection_stays_in_its_pane_in_both_split_directions`, `text_selection_yields_to_controls_and_shift_drag`, `two_session_panels_navigate_selection_scroll_and_follow_independently`, `two_session_tabs_in_one_panel_navigate_independently`, `wheel_dispatch_at_every_split_cell`, `wheel_ignores_chrome_and_never_retargets_keyboard`
- `app::view_tests` (10): `a_session_update_reindexes_every_view_without_moving_its_position`, `closing_and_reopening_a_session_tab_leaves_surviving_views_alone`, `closing_the_source_falls_back_and_closing_every_session_view_is_safe`, `each_session_tab_and_pane_owns_a_distinct_session_view`, `follow_views_share_session_selection_until_one_is_pinned`, `restart_completion_and_replacement_have_distinct_reset_rules`, `restarting_the_demo_stream_drops_positions_that_name_the_old_session`, `two_panes_render_different_modes_in_one_frame`, `two_session_tabs_in_one_pane_keep_their_own_modes`, `typing_a_prompt_reveals_the_question_in_the_visible_session_view`

Verification:

- Partition: 81 items before (56 tests + 25 helpers) and 81 after, split across six
  files; each item appears exactly once and every block equals the original byte for
  byte modulo the added `pub(super) ` (`r13_verify_tests.py`).
- `cargo test --lib -- --list`: 282 names; the multiset of test leaf names is identical
  to the pre-R1 baseline, and the only path differences are the 37 listed above.
- `cargo check --all-targets` with zero warnings (no unused imports survived the move),
  `cargo fmt -- --check` clean, strict clippy clean.
- `cargo test --lib`: one run hit the recorded pre-existing PTY flake
  (`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`);
  the targeted rerun was green (272 passed / 0 failed / 10 ignored). Not investigated.

Visibility added (test-only code): `pub(super)` on the 21 shared helpers, on
`struct Inspection` and its 13 fields (tests in other modules read `sel`, `slots`,
`flow`, `mode`, `follow`), and no production visibility change at all.

## Final verification (whole R1 range)

Baseline for every comparison: `03afb68`, the accepted L4.0 tip, built in a detached
worktree with its own target directory.

### Accounting

- **Functions and types.** `r13_account.py` walks the pre-R1 production slice of
  `src/app.rs` (lines 1–4268, before the first inline `#[cfg(test)]` module) plus
  `src/app/managed.rs`: 174 `fn` blocks and 33 top-level items. All 174 blocks are present
  exactly once across `src/app.rs` and its ten production child modules, token-identical
  apart from `pub(super) ` and three rustfmt re-wraps; all 33 types/consts/fns match. No
  pre-R1 production item is missing, duplicated or edited.
- **Tests.** 282 test names before and after. The multiset of test *leaf* names is
  identical, so no test was lost, renamed or duplicated; the only differences are the 37
  module-path changes listed under step B. `git diff 03afb68..HEAD -- 'src/app/*_tests.rs'`
  shows one insertion in `layout_tests.rs` (the `escape_shell` import, R1.2); every other
  test file is either new (byte-copies of the blocks it holds) or untouched.
- **Assertions.** No assertion, fixture or helper body was edited: test blocks were cut and
  pasted at column 0, and the only added text is `pub(super)` on shared test fixtures.

### Checks

- `cargo test --all-targets`: lib 272 passed / 0 failed / 10 ignored, plus 4 and 1 in the
  other targets. Exit 0.
- `cargo clippy --all-targets -- -D warnings`: clean.
- `cargo fmt -- --check`: clean.
- `cargo build --release`: clean.

### Bench `--dump` configurations

`bench --dump` from the `03afb68` worktree and from this tree, byte-compared: defaults
(120×34), `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`,
`--split v --detail --select 2`, `--stress` — **all eight identical**.

### Sizes

| Artifact | `03afb68` | now | Change |
|---|---:|---:|---:|
| `gevh.exe` | 2,610,688 | 2,609,664 | −1,024 (−0.04%) |
| `bench.exe` | 1,566,720 | 1,565,184 | −1,536 (−0.10%) |
| `inspect.exe` | 501,248 | 501,248 | 0 |
| `src/app.rs` | 10,023 lines | 1,488 lines | −8,535 |
| `src/` tree | 29,530 lines / 37 files | 29,534 lines / 56 files | +4 / +19 |

The +4 net lines are module wrappers (`use super::*;` + `impl App { }`), the module
declarations, the re-export lines and three rustfmt re-wraps; bodies are unchanged.

### Known intermittent failures

`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` failed once
during step B (`terminal never printed "AFTER_A"`) and passed on the targeted rerun; the
whole `--all-targets` checkpoint was green. Recorded, not investigated — it is the PTY
timing family from L4.0e, unaffected by moving files.

## Checklist

- [x] Detail and Answer coordination, with related supporting types, extracted
  - Where: `src/app/detail.rs` (12 methods; `DetailId`, `TextViewport` + impl, `DetailView`)
  - Evidence: 16 blocks verbatim in `HEAD`; `verify_moved_blocks.py` 15/15 unchanged
- [x] Playback transport extracted
  - Where: `src/app/playback.rs` (5 methods; `TimelineDrag` + impl)
  - Evidence: 7 blocks verbatim; 6/6 unchanged by the checker
- [x] Prompt submission and glyph helpers placed by dependency, not by convention
  - Where: `submit_question`/`submit_prompt`, `status_glyph`/`kind_glyph`/`tile_glyph` stay in `app.rs`
  - Evidence: reasons recorded under Plan; both mutate/read shared session and view state, neither owns Detail state
- [x] No additional module created without a coherent responsibility
  - Where: `src/app/` gained exactly `detail.rs`, `playback.rs`, `test_support.rs` and the four test modules
  - Evidence: `git diff --stat 03afb68..HEAD -- src/app/`
- [x] `viewport_tests` separated by responsibility, reusing existing modules where appropriate
  - Where: `view_tests`, `nav_tests`, `detail_tests`, `live_tests`, narrowed `viewport_tests`, shared `test_support`
  - Evidence: 81/81 items partitioned, 56 tests, no duplicates (`r13_verify_tests.py`)
- [x] Shared helpers preserved without duplication; coupled tests kept together
  - Where: 21 fixtures in `test_support.rs`; single-user helpers travel with their test
  - Evidence: every helper has exactly one definition; each test module's helper union computed from its own tests
- [x] Test bodies, fixtures and assertions preserved; path changes accounted for
  - Where: step B log, 37 named path changes
  - Evidence: leaf-name multiset identical; blocks byte-identical modulo `pub(super)`
- [x] Centralized responsibilities untouched
  - Where: `src/app.rs` (projection, session source, recording replacement, view binding, init, frame loop)
  - Evidence: those functions appear in the 174-block accounting as unchanged
- [x] No behaviour, state or API change; narrowest visibility
  - Where: 20 production `pub(super)` items, `pub` surface untouched, three type re-exports
  - Evidence: clippy clean across all targets; eight dumps identical; 282 tests green
- [x] Intermediate verification per extraction; full checkpoint once
  - Where: steps A1, A2, B
  - Evidence: per-step `check`/`fmt`/`clippy`/`test --lib` + token checks; one `--all-targets` run at the end
- [x] Function and test inventories compared with the accepted pre-R1 baseline
  - Where: this section
  - Evidence: 174 + 33 items and 282 tests accounted for
- [x] Full suite, Clippy, release build, eight dump comparisons, sizes recorded
  - Where: this section, `MAP.md`, `docs/R1-RESPONSIBILITY-MAP.md`
  - Evidence: tables above
- [x] `MAP.md`, `PLAN.md`, task records and the consolidated R1 responsibility map updated
  - Where: `MAP.md` (app entry, modules paragraph, checks, R1.3 sizes), `PLAN.md` (`# Application decomposition (R1)`), `docs/R1-RESPONSIBILITY-MAP.md`, this file, and the R1.2 record's field-visibility wording
  - Evidence: `git show --stat HEAD`
- [x] Branch pushed, awaiting evaluation; no merge to main, no L4.1 work
  - Where: `origin/r1-app-test-module-relocation`
  - Evidence: push output; `main` untouched
