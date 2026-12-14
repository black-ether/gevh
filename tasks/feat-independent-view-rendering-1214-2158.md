- Outcome: in progress.
- What changed: (pending)
- How: (pending)
- Left over: (pending)
- Binary size: (pending)

Agent: Coder S
Started: 2026-12-14T21:58:00+08:00
Completed:

## Log

1. Views registry owns allocation. `Views` (src/session_view.rs) no longer names a
   primary view: it allocates monotonically increasing identities that are never
   reused, drops one by id, and reports its ids in allocation order. Tests:
   `allocation_gives_each_view_a_distinct_live_identity`.
2. Identity per Session tab. `App::view_ids: HashMap<(PaneId, Option<usize>),
   SessionViewId>` maps a pane's Session tab (`None`) and each extra Session tab
   (`Some(n)`) to its own view; `App::view_id` returns `Option`, so a pane that owns
   no Session tab resolves to nothing instead of someone else's view. `session_view`
   and `focused_session_view` are the pane-scoped conveniences.
   `sync_session_views` derives the mapping from open tabs and drops views of closed
   tabs, closed panes and replaced layouts. It runs from `workspace`,
   `set_kind_in` (add tab, tab click, kind change), `close_focused_tab`,
   `close_focused_pane`, `restore_layout` and `choose_layout`; `replace_layout` clears
   the registry. A view allocated after a snapshot is installed starts on the current
   projection (slots, first selection, parked Follow), matching the initial view.
3. Shared projection, per-view state. `sync_wall` builds `wall_ids`, `wall_groups`,
   `context` and `live_id` once, then reindexes every view from it: each keeps its own
   slot count for its own mode, its selection by identity, its anchor and its geometry.
   `seek`, recording restart and demo restart reset per view instead of one view, and
   `refresh_view_geometry` re-lays out each view at the width of the pane that draws it.
4. No view swapping. Rendering and input still take the view id resolved from the
   receiving pane; nothing is installed for a frame. `ui::draw_detail_tab` takes the
   mode from `App::detail_in_context`, i.e. the same view its unpinned selection comes
   from, so mode and selection cannot disagree.
5. Detail default source. `session_focus` records the Session view that last received
   keys or mouse input; `default_view_id` prefers it and falls back to the first view
   allocated. Unpinned Detail, its `in_context` presentation and the bottom-bar status
   use it. Pinned and Live are untouched.
6. Tests. The temporary shared-view contract test is replaced by five independent-view
   tests; `session_navigation_uses_the_receiving_pane_width` now asserts each pane's
   own view instead of one shared selection.

## Requirements

- [ ] Allocate a distinct, stable SessionView identity for each Session tab.
- [ ] Handle view creation, tab closure, panel closure, splitting, layout restoration and layout replacement.
- [ ] Preserve existing independent terminal ownership, panel zoom and tab persistence.
- [ ] Keep session data, recording ingestion and playback ownership shared.
- [ ] Build shared projections once and maintain view-specific slot counts and geometry.
- [ ] Ensure Execution and Context views can render simultaneously at different panel widths.
- [ ] Refresh every relevant view when the underlying session changes.
- [ ] Do not reintroduce temporary active-view swapping.
- [ ] Preserve existing Detail behaviour; implement only the minimal Detail-source routing prerequisite.
- [ ] Use the most recently interacted Session view as the intended default unpinned Detail source.
- [ ] Replace the temporary single-shared-view contract test with independent-view tests.
- [ ] Verify: different modes in separate panels.
- [ ] Verify: different modes in tabs within the same panel.
- [ ] Verify: mode retention across tab switches.
- [ ] Verify: correct rendering at different panel widths.
- [ ] Verify: view creation and removal without affecting other views.
- [ ] Verify: projection and geometry consistency during session updates.
- [ ] Verify: existing behavioural regressions.
- [ ] Do not reopen the terminal-interruption investigation; record and rerun at most once if it recurs.

## Original prompt (verbatim)

# L4.0b — Independent Session Rendering and Display Modes

L4.0a is provisionally accepted.

Continue from branch `l4-0a-session-view-state`, checkpoint `753203c`, with the implementation at `72ccf15`.

Read the L4.0a task record and its documented future stage boundaries.

## Objective

Enable independent SessionView instances for individual Session tabs and panels.

Two visible Session panels must be able to render different modes simultaneously. Switching between Session tabs must retain their respective modes.

## Requirements

- Allocate a distinct, stable SessionView identity for each Session tab.
- Handle view creation, tab closure, panel closure, splitting, layout restoration and layout replacement.
- Preserve existing independent terminal ownership, panel zoom and tab persistence.
- Keep session data, recording ingestion and playback ownership shared.
- Build shared projections once and maintain view-specific slot counts and geometry.
- Ensure Execution and Context views can render simultaneously at different panel widths.
- Refresh every relevant view when the underlying session changes.
- Do not reintroduce temporary active-view swapping.

Preserve existing Detail behaviour. If independent rendering requires minimal Detail-source routing, implement only that prerequisite.

Use the most recently interacted Session view as the intended default unpinned Detail source.

## Verification

Replace the temporary single-shared-view contract test with independent-view tests.

Verify:

1. Different modes in separate panels.
2. Different modes in tabs within the same panel.
3. Mode retention across tab switches.
4. Correct rendering at different panel widths.
5. View creation and removal without affecting other views.
6. Projection and geometry consistency during session updates.
7. Existing behavioural regressions.

Do not weaken existing behavioural assertions.

The terminal-interruption test failure recorded during L4.0a remains an unresolved verification observation. If it recurs, record the failure and perform at most one targeted rerun. Do not reopen the investigation in this milestone.

## Scope

Complete L4.0b only.

Do not undertake the complete navigation, Detail linking, playback or multi-session refactor.

Preserve coherent intermediate commits. Run targeted tests and the relevant regression suite, build the release binary, update the task record and commit.

Stop at awaiting evaluation, including if verification remains incomplete.
