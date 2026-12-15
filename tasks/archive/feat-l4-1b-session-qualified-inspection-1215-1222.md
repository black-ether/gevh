# feat/l4-1b — Session-qualified inspection

- Agent: Coder S
- Started: 2026-12-15T12:21:44+08:00
- Completed: 2026-12-15T12:45:53+08:00

Baseline: `24a9cb1` (L4.1a documentation tip, branch `l4-1a-session-ownership`).

## Report

- Outcome: done, awaiting evaluation.
- What changed: `SessionView` now carries its `SessionId`; stored inspection references are session-qualified `DetailTarget { session, id }`; rendering, navigation, geometry, Detail resolution and projection sync resolve through the receiving view's session record. Projection sync and replacement reset touch only bound/affected views, and stale-session/activity resolution never falls back to the current session.
- How: four coherent checkpoint commits on `l4-1a-session-ownership` after `24a9cb1`: (1) qualified target types and stored references, (2) `SessionView` session binding, (3) view-resolved rendering/navigation/Detail/projection caller migration, (4) nine focused isolation tests plus regression coverage for replacement, playback and live monitoring; final gates and documentation follow.
- Left over: none required for L4.1b. Pins to an old session after new registration remain L4.1e work as specified; no session revision counter was needed (session-scoped `sync_session` identifies affected views). `prepare_detail` keeps the existing L4.0 rule that a pin whose target disappeared with no playback becomes Follow, including a pin naming a missing session; direct resolution returns no target and never falls back.
- Binary size: `gevh.exe` 2,658,304 → 2,664,960 (+6,656, +0.25%); `bench.exe` 1,588,736 → 1,590,784 (+2,048, +0.13%); `inspect.exe` 495,104 → 495,104 (unchanged).

## Deliverable details

### New identity and reference structures

- `SessionView.session: SessionId` (`src/session_view.rs`): required by `Views::allocate(session)`; views copy no session data or projection.
- `DetailTarget { session: SessionId, id: DetailId }` (`src/app/detail.rs`): used by `DetailView.pinned`, `TextViewport.event`, `SessionView.wall_anchor`, `SavedWall.selected`/`SavedWall.anchor`, and `App::slot_id`/`detail_id`.
- Bare `DetailId` remains only in `SessionRecord::Projection` (`live_id`, context/slot construction) and session-local lookup helpers such as `SessionRecord::slot_in_wall`/`slot_id`.

### Migrated callers

- Binding and ownership: `Views::allocate`, `App::sync_session_views`, `App::view_record`, `App::view_session`, `App::rebind_views`, `managed::register`, test-only `App::install_snapshot`, `Workspace::get`/`get_mut`, `SessionRecord::events`/`demo_clock`/`current_running`.
- View resolution: `App::slots`, `refresh_layout`, `refresh_view_geometry`, `toggle_wall_in`, `remember_wall_anchor`/`restore_wall_anchor`, `move_sel`/`move_sel_linear`, `submit_prompt`, `sync_session` (reindexes only views whose `session` matches), `restart_session`.
- Detail/Answer: `detail_event_index`, `target_event_index`, `detail_event`, `detail_id`, `detail_session`, `resolve_target`, `detail_input`, `prepare_detail`, `open_imported_file`, `answer_viewport`, `answer_event`, `answer_clock`.
- Rendering and navigation: `ui::draw_wall_area`, `ui::draw_input_references`, `ui::draw_pane`, `ui::draw_detail_tab`, `ui::draw_answer`, bottom-bar status/position; `input_key` detail/open/animate guards and view record lookup.
- Playback/live: `playback::control_at`, `seek`, `advance_playback` call `sync_session`; `managed::poll_managed` syncs only the live record's bound views; `register` scopes resets/pin clearing to the replaced session.

### Remaining current-session accessor uses and justification

- Workspace-level policy only: `App::snapshot`/`installed_snapshot` (main/bench source choice, tab-open policy, prompt/runtime guards, spawn flavour, layout/window tests), `App::playback`/`live`/`demo`/`demo_clock`/`demo_arrived`/`current_running` (single active transport/clock/demo prompt and wakeup scheduling), `App::tab capabilities` (`tabs.rs`), `panes::open_prompt_workspace`, bottom-bar read-only dropdown policy, and `App::route`/`next_wakeup` timers.
- `wall_ids`, `wall_groups`, `context`, `live_id` are `#[cfg(test)]` current-session projection views retained for existing assertions; production rendering, navigation, Detail and projection reads use `view_record(view)` / `ws.get(view.session)`.
- No view-specific rendering, navigation, geometry, Follow/live update or Detail resolution substitutes a current-session accessor for the view binding.

### Ownership and resolution invariants

- Every live `SessionView` names an existing `SessionRecord` through `SessionView.session`; allocation requires the id, replacement rebinds affected views, and `view_record` resolves the bound record.
- `SessionRecord` remains sole owner of its projection; `sync_session(session)` rebuilds once and reindexes only views bound to `session`, preserving each view's independent mode, sizes, selection/scroll/Follow/anchors except L4.0 reset rules.
- Resolution order is target `SessionId` first, then activity/input identity in that record's projection; a missing session returns `None` and never resolves against `active`. Matching IDs in two records resolve in their own record only.
- Replacement (`register`, demo-to-static test helper): affected views rebind to the new `SessionId`, apply existing `reset_for_replacement`, preserve mode/brick sizes/Follow; pins/viewports qualified to the replaced session clear; unrelated sessions' state untouched. Playback restart/seek retain pins and wait for evidence as before.

### Verification evidence

- Baseline: `tasks/l4-1b-baseline/` (release sizes, 291-test inventory baseline, eight dumps and SHA-256 manifest at `24a9cb1`).
- Focused tests: `src/app/session_target_tests.rs` 9 passed (`cargo test --lib session_target_tests`, log `tasks/l4-1b-baseline/test-cp4c.log`), plus existing `workspace_tests` 9 passed and full lib suite preserved.
- Final gate: `cargo test --all-targets` exit 0 — lib 290 passed / 0 failed / 10 ignored, main 4 passed, duration_terminal 1 passed, bench/inspect 0 tests; strict `cargo clippy --all-targets -- -D warnings` exit 0; `cargo fmt -- --check` exit 0; `cargo build --release` exit 0; all eight `bench --dump` outputs byte-identical (SHA manifest diff matches; `tasks/l4-1b-final/`).
- Inventory: 291 → 300 lib test names (nine added, none renamed/removed). Binary sizes above; source changed from 58 to 59 `.rs` files and 30,437 → 31,315 lines (`session_target_tests.rs` 402 lines added; production migrations documented in MAP).

### Deviations or unresolved concerns

- No material checkpoint deviation: implementation followed 1→4 order; resolution helpers in checkpoint 1 temporarily qualified with the current session and were switched to the view binding in checkpoint 2/3 as dependency order required. A session-local revision counter was not needed because sync is invoked for the affected session and filters views by `SessionView.session`.
- No new public API added; `SessionId` gained a `#[cfg(test)]` constructor for the registry unit test and `Workspace` gained a `#[cfg(test)]` synthetic insert helper for isolation tests. Production remains single-current-session with no retained history or concurrent readers.
- Existing L4.1a pre-existing conditions and opt-in verification prerequisites remain unchanged.

## Original prompt (verbatim)

# L4.1b — Session-Qualified Inspection

L4.1a provisionally accepted following reported verification and physical launch testing.

Continue from:

Branch: `l4-1a-session-ownership`

Revision: `24a9cb1` or its documentation-only descendant.

Read the L4.1a task record, current MAP.md and PLAN.md, and the relevant identity, view-binding and Detail sections of Hana's and Ether's design reports.

Where recommendations conflict, follow this assignment.

## 1. Objective

Make Session views and inspection references explicitly identify the session they inspect.

Remove implicit dependence on the globally current session from view-specific rendering, navigation and Detail resolution.

Preserve single-session operation and existing observable behavior.

## 2. SessionView binding

Add a SessionId binding to SessionView.

Every allocated Session view must identify its underlying session resource.

Migrate relevant operations to resolve the session through the receiving view:

- Execution rendering.
- Context rendering.
- Selection and activity lookup.
- Navigation and scrolling.
- Geometry preparation.
- Follow and live updates.
- Saved positions across display-mode changes.
- View-specific projection access.

Preserve independent view inspection state.

Do not duplicate session data or projections inside views.

Current-session accessors may remain where the operation genuinely concerns workspace-level current-session policy. They must not be used as an implicit substitute for a view's session binding.

## 3. Session-qualified inspection targets

Introduce a session-qualified target approximately equivalent to:

```rust
struct DetailTarget {
    session: SessionId,
    id: DetailId,
}
```

Use qualified references wherever an inspection target can outlive a particular projection or session replacement.

Audit:

- Detail pins.
- TextViewport targets.
- Saved selections.
- Wall anchors.
- SavedWall positions.
- Pending mapped reveals.
- Other stored activity or input references.

Bare DetailId values remain appropriate inside a session-owned projection or during strictly session-local resolution.

Do not unnecessarily duplicate SessionId where the containing structure already guarantees the identity boundary.

## 4. Resolution rules

Resolve the session identity first, then the activity or input identity within that session.

A target naming a missing session must never fall back to the current session.

A target naming an unavailable activity must retain the appropriate existing waiting or unavailable behavior.

Matching activity IDs in two sessions must never cause cross-session resolution.

Preserve playback seek and restart behavior.

## 5. Detail behavior

Preserve the accepted L4.0 interaction model:

- Unpinned Detail follows the last interacted Session view.
- Pinned Detail remains fixed to its qualified target.
- Live Detail uses the appropriate session's live target.
- Rendering and background updates do not steal interaction focus.

Do not replace Follow with permanent explicit linking.

Explicit linking UI and additional Detail modes remain future work.

## 6. Projection updates

SessionRecord remains the sole owner of its projection.

Projection changes must update only the views bound to the affected session.

Preserve selection, anchors and Follow behavior using the established L4.0 reset and reindexing rules.

Use a simple session-local revision counter if needed to identify projection changes. Do not introduce an observer framework or unnecessary cache infrastructure.

## 7. Recording replacement

L4.1b retains the current single-session replacement policy.

When the current recording is replaced:

- Bind affected views to the new session identity.
- Apply the existing replacement reset rules.
- Preserve mode, brick sizes and the established Follow policy.
- Prevent stale references from resolving against the new recording.

Do not implement retained sequential history yet.

Preserving pins to an old session after new registration belongs to L4.1e, when that old session actually remains in the registry.

## 8. Implementation checkpoints

Commit coherent changes independently:

1. Introduce qualified target types and migrate stored references.
2. Bind SessionView to SessionId.
3. Migrate rendering, navigation, Detail and projection resolution.
4. Verify recording replacement, playback and live-update semantics.
5. Integrated verification and documentation.

Adapt the order where Rust dependencies require it. Document material deviations.

## 9. Verification

Preserve the existing test suite and behavioral expectations.

Add focused tests proving:

- Every Session view binds to a valid session.
- Two views of one session share its authoritative projection.
- Identical activity IDs in two session records cannot cause cross-session resolution.
- A stale SessionId cannot resolve against a newly allocated session.
- Projection updates affect only views associated with the updated session.
- Detail follows the correct view and session.
- Pins remain correct across playback seek and restart.
- Recording replacement clears or resets stale inspection state according to existing rules.
- Closing every Session view leaves monitoring intact.

Use synthetic session records where necessary to test identity isolation. Do not enable concurrent production ingestion or retained-history behavior merely to construct tests.

For intermediate checkpoints, use compilation, formatting and focused subsystem tests.

At the final checkpoint:

- Run cargo test --all-targets.
- Run strict all-target Clippy.
- Run cargo fmt -- --check.
- Build release binaries.
- Compare all eight established benchmark dumps against 24a9cb1.
- Record test inventory and binary size changes.

At most one targeted rerun for a known intermittent PTY failure. Do not reopen unrelated investigations.

## 10. Out of scope

Do not implement:

- Multiple concurrent readers.
- Retained sequential history.
- Session picker.
- Explicit TabStrip or TabId.
- WindowState extraction.
- Terminal parking or detachment.
- Discovery policy redesign.
- Workspace server or IPC.
- Native gev integration.
- Terminal recording.
- Workspace-aware model context tools.

Do not introduce new public API changes without documenting the necessity and affected consumers.

## 11. Deliverables

Update the task record, MAP.md and PLAN.md.

Report:

- New identity and reference structures.
- Migrated callers.
- Remaining current-session accessor uses and their justification.
- Ownership and resolution invariants.
- Verification evidence.
- Any deviations or unresolved concerns.

Commit and push the development branch.

Stop at awaiting evaluation.

Do not merge into main or begin L4.1c.

## Checklist

- [x] Baseline captured: release binary sizes, lib test inventory, eight `bench --dump` outputs/hashes at `24a9cb1`.
  - Where: `tasks/l4-1b-baseline/` (`sizes.txt`, `test-inventory.txt`, eight `dump-*.txt`, `dump-baseline.sha256`)
  - Evidence: release sizes `2658304/1588736/495104`; `291 tests, 0 benchmarks`; eight SHA-256 hashes recorded
- [x] `DetailTarget { session, id }` introduced and all stored inspection references migrated.
  - Where: `src/app/detail.rs` (`DetailTarget`, `DetailView`, `TextViewport`), `src/session_view.rs` (`SavedWall`, `wall_anchor`), `src/app.rs` (`slot_id`, `slot_in_wall`)
  - Evidence: `cargo check --all-targets`; checkpoint-1 focused `detail` 21 passed / 1 ignored; final full suite 290 passed / 10 ignored
- [x] `SessionView` binds `SessionId`; every allocation path binds valid session; replacement rebinds.
  - Where: `src/session_view.rs` (`session`, `Views::allocate`), `src/app.rs` (`sync_session_views`, `view_record`, `view_session`, `rebind_views`), `src/app/managed.rs` (`register`)
  - Evidence: `session_target_tests::every_session_view_binds_to_a_valid_session`, `recording_replacement_rebinds_views_and_clears_stale_inspection_state` (9 focused passed)
- [x] View-specific rendering, navigation, selection, geometry, live updates and projection access resolve through the view's session.
  - Where: `src/app.rs` (`slots`, `refresh_layout`, `refresh_view_geometry`, `toggle_wall_in`, anchors, `sync_session`), `src/ui.rs` (`draw_wall_area`, `draw_detail_tab`, bottom bar), `src/app/playback.rs`, `src/app/managed.rs`, `src/app/input_key.rs`
  - Evidence: full lib suite 290 passed / 0 failed; `cargo check --all-targets`; eight dumps byte-identical
- [x] Detail resolution resolves session first, never falls back; missing session/activity behavior preserved.
  - Where: `src/app/detail.rs` (`detail_id`, `target_event_index`, `detail_session`, `resolve_target`, `prepare_detail`)
  - Evidence: `matching_activity_ids_in_two_records_never_resolve_across_sessions`, `a_stale_session_id_never_resolves_against_a_newly_allocated_session`, `detail_follows_the_source_view_and_its_session`; existing detail/context/nav/viewport tests pass
- [x] Projection updates affect only views bound to the updated session.
  - Where: `src/app.rs` (`sync_session` filters `view.session`), `src/app/managed.rs` (`poll_managed`)
  - Evidence: `projection_updates_only_reindex_views_bound_to_the_updated_session`; `recording_replacement...` asserts unrelated view inspection unchanged; full suite passes
- [x] Recording replacement rebinds affected views, applies reset rules and prevents stale resolution.
  - Where: `src/app/managed.rs` (`register`), `src/app.rs` (`rebind_views`, test `install_snapshot`), `src/app/session_view.rs` (`reset_for_replacement`)
  - Evidence: `recording_replacement_rebinds_views_and_clears_stale_inspection_state` verifies rebinding, mode/brick/Follow preservation, cleared pins/viewports/positions, stale targets unresolved, unrelated session untouched
- [x] Focused tests added for all verification bullets.
  - Where: `src/app/session_target_tests.rs` (9 tests)
  - Evidence: `cargo test --lib session_target_tests` 9 passed / 0 failed; existing `workspace_tests` 9 passed
- [x] MAP.md, PLAN.md and task record updated.
  - Where: `MAP.md`, `PLAN.md`, this task record
  - Evidence: updated session ownership/detail/rendering/playback/test sections, L4.1b plan entry and this report
- [x] Final gate: test --all-targets, clippy -D warnings, fmt --check, release build, eight dumps identical.
  - Where: `tasks/l4-1b-baseline/final-test.log`, `final-clippy.log`, `final-fmt.log`, `final-build.log`, `final-sizes.txt`; `tasks/l4-1b-final/dump-final.sha256`
  - Evidence: exit 0 for all; lib 290 passed / 10 ignored, main 4 passed, duration_terminal 1 passed; clippy and fmt clean; eight SHA hashes match baseline; sizes +6656/+2048/0
- [x] Committed and pushed; awaiting evaluation.
  - Where: branch `l4-1a-session-ownership`, commits `8a0707e`, `13f26ea`, `78b876c`, `5d3b36b` and documentation/verification commit
  - Evidence: pushed to `origin/l4-1a-session-ownership`; no merge into main and no L4.1c work

## Log

### Checkpoint 1 — detailed target types and stored references

Introduced `DetailTarget { session: SessionId, id: DetailId }` in `src/app/detail.rs`
and migrated every stored inspection reference: `DetailView.pinned`, `TextViewport.event`,
`SessionView.wall_anchor`, and `SavedWall.selected`/`anchor`. `App::slot_id` and
`detail_id` return qualified targets; `target_event_index` and `slot_in_wall` resolve the
session first through `Workspace::get`, returning `None` for a missing session. Existing
tests updated to construct qualified expectations; no expectations relaxed.

Gate: `cargo check --all-targets` clean (one unused `get_mut` warning to be used in
checkpoint 3), `cargo fmt` applied, `cargo test --lib detail` 21 passed / 0 failed /
1 ignored.

### Checkpoint 2 — SessionView session binding

`SessionView` now carries `session: SessionId`; `Views::allocate(session)` requires it, so
every allocated view names its record. `App::sync_session_views` binds new views to the
workspace's current session, `App::slot_id` resolves its projection through the view's
session, and `App::view_record`/`view_session` expose the binding. Replacing the current
record (`managed::register` and the test-only demo-to-static `install_snapshot` path)
rebinds views bound to the old identity to the replacement, so no view keeps a stale
reference after replacement. `SessionId` gains a test-only constructor for the view
registry unit test; production allocation remains monotonic in `Sessions`.

Gate: `cargo check --all-targets` clean (two helper warnings resolved by checkpoint 3),
`cargo fmt` applied, `workspace_tests` 9 passed / 0 failed and `view_tests` 10 passed /
0 failed.

### Checkpoint 3 — view-resolved rendering, navigation, Detail and projection

Execution and Context rendering (`draw_wall_area`, `draw_input_references`, toolbar
controls), selection/navigation/geometry (`refresh_layout`, `refresh_view_geometry`,
`slots`, `move_sel*`, `toggle_wall_in`), Detail resolution (`detail_id`,
`target_event_index`, `detail_session`, `detail_input`, `open_imported_file`,
`prepare_detail`), Answer lookup/clock and live/playback projection updates now resolve
through `SessionView.session` and that session's record. `sync_session` rebuilds one
record and reindexes only its bound views; focus/input routing, follow updates, seek,
restart and managed polling use it. `restart_session` resets only the demo session's
bound views and clears only its Detail/Answer state; `register` resets only the replaced
session's views and qualified pins. Remaining current-session accessors are workspace
policy: main/bench snapshot, tab capability, demo prompt/clock, playback transport,
discovery/spawn flavour and bottom-bar fallback when no Session view exists. Test-facing
current projection accessors are `#[cfg(test)]` and production rendering no longer uses
them.

Gate: `cargo check --all-targets` clean, `cargo fmt` applied, full lib suite 281 passed /
0 failed / 10 ignored.

### Checkpoint 4 — replacement, playback and live-update semantics tests

Added `src/app/session_target_tests.rs` (9 tests, 300 lib tests total) using synthetic
second records inserted through a test-only `Workspace::insert_synthetic`:
view binding validity across allocation/replacement/reopen; shared authoritative
projection between two views; identical activity IDs resolving at distinct slots in two
sessions without cross-resolution; stale `SessionId` against a newly allocated session;
projection update reindexing only bound views; Detail follow and pin fixing to the
source view's session; pins surviving playback restart and seeks; recording replacement
rebinding affected views, clearing stale pins/viewports/positions while preserving mode,
brick size and Follow, and leaving an unrelated session's view untouched; closing every
Session view keeping a live session monitored. No production retention or concurrent
ingestion was enabled.

Gate: `cargo fmt` applied, `cargo test --lib session_target_tests` 9 passed / 0 failed.

### Checkpoint 5 — integrated verification and documentation

Updated `MAP.md` (session ownership, SessionView binding, DetailTarget resolution, rendering,
playback, managed polling, test list, binary footprint), `PLAN.md` (L4.1b entry) and this
record (report, deliverables, checklist). Final gate evidence:

- `cargo test --all-targets`: exit 0; lib `290 passed / 0 failed / 10 ignored`, main `4
  passed`, `tests/duration_terminal.rs` `1 passed`, bench/inspect 0 tests.
- `cargo clippy --all-targets -- -D warnings`: exit 0.
- `cargo fmt -- --check`: exit 0.
- `cargo build --release`: exit 0; sizes `gevh.exe 2,664,960`, `bench.exe 1,590,784`,
  `inspect.exe 495,104` (baseline 2,658,304 / 1,588,736 / 495,104).
- Eight `bench --dump` SHA-256 hashes identical to `24a9cb1` (`tasks/l4-1b-final/dump-final.sha256`
  compared against `tasks/l4-1b-baseline/dump-baseline.sha256`; paths differ only).
- Lib test inventory `291 → 300` names (nine new tests, none renamed/removed).

