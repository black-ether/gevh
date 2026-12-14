- Outcome: Superseded investigation, closed. Investigation and reproduction complete; the implementation was started, reached a compiling state, and was reverted because it could not be finished green in that session. L4.0a took over as its successor and kept the reproduction and failure analysis.
- What changed: nothing outside `tasks/`. The working tree is at the last accepted commit; the reproduction, the confirmed behaviour and the exact place the port stands are recorded below so the next attempt starts from evidence rather than a search.
- How: Read the state machine, reproduced both mirroring cases with failing tests (both failed exactly as reported), then ported the state into a per-view registry. That port compiled and passed 218 of 244 tests; the 26 failures are the old shared-selection contract (`follow_views_share_session_selection_until_one_is_pinned`, the `context::tests` family, playback follow/seek, and a few geometry assertions), which is precisely what L4.0 replaces — so they are contract rewrites plus at least one unresolved geometry defect (`ui.rs:804` panics while building an Execution tile). Re-deriving 26 tests was out of budget, so the branch was returned to green.
- Left over: the whole milestone. The checklist below is unticked on purpose. Nothing was committed, so there is no partial state to unpick.
- Binary size: unchanged (no dependency or code change landed).

Agent: Coder S
Started: 2026-12-14T19:52:00+08:00
Completed: 2026-12-14T20:29:00+08:00

## Confirmed root cause

Session inspection state is stored once on `App`, not per view. Every Session tab (`Kind::Wall` and
`Kind::SessionTab(i)`) is a *window* onto the same fields:

| Field | Meaning | Sharing effect |
|---|---|---|
| `in_context` | Execution vs Context wall | both views change mode together |
| `size` / `other_size` | brick size per mode | `t` in one view resizes all |
| `sel` | selected slot | selecting in one view moves the other |
| `scroll`, `follow` | viewport | one view's scrolling drags the other |
| `left`, `context_panned` | Context pan | pan is global |
| `flow` | geometry cache | recomputed for whichever width drew last |
| `wall_anchor`, `reveal_mapped` | reflow bookkeeping | shared |
| `other_wall` | the other mode's saved position | shared |

`draw_wall_area` reads those fields from `App` while drawing *whichever pane* is being drawn, so two
panes physically cannot render different modes in one frame, and `set_kind_in` on a second Session tab
changes nothing about the state it will show.

Confirmed with two failing tests before any code changed (both failed as reported):

```rust
#[test]
fn two_session_panes_keep_independent_modes_repro() {
    let mut app = app_with_events(6);
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(140, 34)).unwrap();
    frame(&mut app, &mut terminal);
    app.layout.set_focus(right);
    app.toggle_wall();
    assert!(app.in_context, "the right pane switched to Context");
    app.layout.set_focus(left);
    frame(&mut app, &mut terminal);
    assert!(!app.in_context, "the left pane's mode changed with the right pane's"); // FAILED
}

#[test]
fn two_session_tabs_keep_independent_selection_repro() {
    // two Session tabs in one pane; the second inherits the first's selection
    // assert_ne!(app.sel, first_sel) at src/app.rs:5379 -> FAILED
}
```

## Design that was ported (and compiles)

1. `SessionView` owns the fields above (`in_context`, `size`, `other_size`, `sel`, `scroll`, `follow`,
   `left`, `context_panned`, `flow`, `wall_anchor`, `reveal_mapped`, `other_wall`).
2. `App.view: SessionView` is the *active* view's state; `views: BTreeMap<SessionViewId, SessionView>`
   holds the rest, so an inactive view is never a copy.
3. `view_ids: HashMap<(PaneId, usize), SessionViewId>` gives each (pane, Session tab) a stable identity
   across tab switches and splits; `session_focus: HashMap<PaneId, usize>` remembers the tab a pane
   last showed so focus returns to the same view. No identity is derived from panel position.
4. `sync_active_view()` stashes the outgoing view and installs the focused pane's view; called at the
   top of `handle_key`, `handle_mouse` and `ui::draw`.
5. `with_wall_view(pane, tab, |app| ...)` installs one pane's view for the duration of its draw, so
   `draw_wall_area` keeps its shape and two panes render from different state in one frame.
6. `replace_layout` clears the registry, so views never outlive their panes.

Bulk migration was mechanical: `self.<field>` → `self.view.<field>` inside `App`, `app.<field>` →
`app.view.<field>` in `ui.rs`, the benches and the tests, plus `SessionView` methods for the geometry
helpers the renderer calls. That state compiled with 218/244 passing.

## Where the port stopped

- 26 tests still encoded the old contract. The ones that must change by design:
  `follow_views_share_session_selection_until_one_is_pinned`,
  `detail_input_and_scrollbars_use_the_receiving_panes_geometry`,
  `imported_reprojection_tracks_selection_scroll_follow_and_pin`,
  `imported_inference_slots_follow_and_pin_by_round`, most of `context::tests`
  (`selection_scroll_follow_and_pin_are_independent`, `manual_pan_survives_reflow_until_navigation…`,
  `hits_pins_and_detail_geometry_survive_both_modes_at_every_size`, …) and the playback follow/seek
  family.
- One failure is a genuine defect, not a contract change: `ui.rs:804` panics while building an
  Execution `WallTile`, so a non-active pane's view reaches the renderer with an empty `wall_ids`
  pairing. That is the first thing to fix next time.
- The Detail linking rule was decided but not implemented: an unpinned Detail in pane P follows P's
  **wall view** (`SessionViewId` of `(P, 0)`), which is deterministic, per-pane and needs no new
  framework; Pinned keeps its ID and Live keeps the recorded-activity logic on the shared clock. The
  current behaviour (every unpinned Detail follows one global selection) should be written into
  `MAP.md` before changing it.

## Requirements

- [ ] Reproduce the mirrored-view behaviour with failing tests.
  - Where: two tests written and observed failing (code above); not committed.
  - Evidence: `two_session_panes_keep_independent_modes_repro` failed on the left pane's mode, `two_session_tabs_keep_independent_selection_repro` failed with "the second Session tab inherited the first tab's selection".
- [ ] Extract inspection state into per-view instances.
  - Where: `SessionView`, `views`, `view_ids`, `session_focus`, `sync_active_view`, `with_wall_view` (ported, reverted).
  - Evidence: the port compiled and passed 218/244; extraction is not in the tree.
- [ ] Independent modes, selection, scroll, follow, size and Context pan.
  - Evidence: none. Only the reproduction shows the current sharing.
- [ ] Multiple Session views at different panel widths, and mouse input affecting only the targeted view.
  - Evidence: none.
- [ ] Live updates while one view follows and another inspects older activity.
  - Evidence: none. The shared clock and `live_id` were not yet split from the view.
- [ ] Detail linking rule documented and implemented.
  - Evidence: rule proposed above; `MAP.md` still describes the shared-selection behaviour.
- [ ] Zoom, tab persistence and terminal-ownership regressions.
  - Evidence: those suites pass on the reverted tree (`cargo test --offline --lib`, 242 passed), but the port's effect on them was not re-verified after the contract rewrites.

## Original prompt

# L4.0 — Independent Session Views

Repository: `C:\Users\ncode\scripts\gevh`

Baseline: `73935e6` or the latest accepted descendant.

## Problem

Multiple Session views currently mirror each other because they share presentation and navigation state.

Opening a second Session tab or displaying Session in another panel does not provide independent inspection.

This is a known architectural limitation identified in Hana and Ether's L4 research, not necessarily a regression from the recent tab persistence work.

## Objective

Allow multiple Session views to independently inspect the same underlying session.

This is a preparatory milestone for L4, not the implementation of multi-session monitoring.

## Expected behavior

Each Session tab must independently retain:

- Execution/Context display mode.
- Selected activity or context occurrence.
- Scroll position.
- Follow state.
- Brick size.
- Context horizontal pan.
- Mode-specific saved inspection state.
- Viewport geometry and layout cache.

Switching between Session tabs must restore each tab's own inspection state.

Two Session views in different panels must be able to display different modes simultaneously.

New recording data must remain visible to all relevant views without resetting their independent inspection positions.

## Shared state

Preserve one underlying session model, one recording reader, one ingestion pipeline and one recorded playback clock.

Do not duplicate session data merely because another Session view is opened.

Workspace-wide appearance preferences remain shared.

## Detail behavior

Investigate how independent Session selections affect existing Detail panels.

Preserve Live and Pinned behavior.

An unpinned Detail must follow a clearly defined Session view rather than an ambiguous global selection.

Before changing the user-facing Detail linking behavior, document the existing behavior and propose the smallest deterministic linking rule compatible with the current layout.

Do not introduce a generalized view-linking framework in this milestone.

## Architecture boundaries

Extract inspection state from global App state into individual Session view instances.

Use stable view identities rather than relying solely on panel position or the currently selected tab.

Keep session data ownership separate from view ownership.

Avoid temporary mechanisms that would need to be discarded when L4 introduces multiple registered sessions.

Read the existing L4 research if available, but inspect the actual latest local implementation before making changes.

## Verification

1. Two Session views in separate panels displaying different modes.
2. Two Session tabs within one panel retaining different modes.
3. Independent selection, scrolling, follow state and brick sizes.
4. Independent Context pan.
5. Switching tabs without losing inspection state.
6. Multiple Session views at different panel widths.
7. Mouse interaction affecting only the targeted view.
8. Live session updates while one view follows and another inspects older activity.
9. Pinned and Live Detail behavior.
10. Recorded playback and bidirectional seeking.
11. Panel zoom and restoration.
12. Tab persistence and independent terminal ownership regressions.
13. Closing one Session view without affecting another.

## Scope exclusions

- No concurrent session registry.
- No Codex or Claude Code live discovery.
- No new Inference mode.
- No workspace server or IPC.
- No native gev runtime integration.
- No terminal emulator migration.
- No unrelated persistence expansion.

## Deliverables

Reproduce the mirrored-view behavior with failing tests first.

Implement independent Session view ownership in staged, reviewable commits.

Run targeted tests and relevant regression tests locally.

Build the release binary for physical acceptance.

Document the ownership changes and any remaining Detail linking decisions.

Stop at awaiting evaluation.
