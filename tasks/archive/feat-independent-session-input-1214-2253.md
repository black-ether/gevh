# L4.0c — Independent Session Navigation and Input

- Outcome: L4.0c done and accepted by the user on 2026-12-14; archived. Ten new tests drive keys and mouse events through the real dispatchers at two panels, two tabs in one panel, both modes at once, resizing, zoom, tab close/reopen and Detail routing. Eight of the twelve verification items already held after L4.0b; two real defects were found and fixed (a Context pan did not become the Detail source; the demo prompt reveal targeted a hidden Session tab), and one implicit default-view read in an input path was left alone with its reason recorded.
- What changed: `App::submit_prompt` reveals a new question only in a Session view the workspace is showing; the two mouse Context-pan paths (middle drag in `drag_context`, Shift+wheel) record the panned view with `note_session_input`; `SavedWall` derives `Clone, Debug, PartialEq` so tests can compare a view's saved position; ten tests added to `app::viewport_tests` with shared helpers (`wall_body`, `tile`, `wheel`, `shift_wheel`, `mode_button`, `tab_rect`, `empty_cell`, `position`, `Inspection`).
- How: audited every read and write of Session inspection state first, then wrote the verification tests against unchanged production code; the three failures that appeared were classified (two real defects, one wrong expectation in the new test about the existing reveal-mapped behaviour), the two defects were fixed, and the fix for each was confirmed by reverting it and watching its test fail.
- Left over: L4.0d (playback and live-update semantics) and L4.0e (integrated acceptance) remain. No physical interactive run in a real terminal: acceptance is headless rendering plus real key/mouse dispatch. `session_input_geometry`'s fallback to the focused pane's wall body is unchanged (see the audit table); `App::answer_event` still reads the default view by design. The L4.0a terminal-interruption observation did not recur in five full-suite runs.
- Binary size: `cargo build --offline --release` on this host, same command both sides: `gevh.exe` 2,610,176 → 2,610,176 (0), `bench.exe` 1,566,208 → 1,566,208 (0). Baseline built from a detached worktree at `87735e2` (the L4.0b tip).

Agent: Coder S
Started: 2026-12-14T22:53:41+08:00
Completed: 2026-12-14T23:17:00+08:00

## Audit: what already worked, what needed correcting

Everything below was read before any edit. "Worked" means a test was written
against unchanged code and passed on the first run.

| Operation | Where | Verdict |
|---|---|---|
| Local keys (j/k, arrows, Home/End, PageUp/Down, `t`, Shift+arrows) | `handle_key`: `view = session_view(focus)`, then every arm indexes `views.get_mut(view)` | Worked: the focused pane's own view, including the tab on display |
| Tile click (selection, and clearing it on an empty cell) | `handle_mouse`: `target` → `wall` → `session_view(pane)` | Worked: the pointer's pane |
| Wheel scrolling and Follow | `handle_mouse` → `scroll_session_wheel(view, pane, …)` | Worked: the pointer's pane; Follow drops only there |
| Brick size (`t`) and size buttons | `size_buttons` carry the pane id; `t` uses the focused view | Worked |
| Mode control (`Execution / Context`) | `mode_buttons` carry the pane id → `toggle_wall_in(view)` | Worked |
| Mode toggle save/restore | `SessionView::other_wall` (`SavedWall`) | Worked: each view keeps its own saved position; a mapped selection still wins over the saved one, which is the existing reveal behaviour and was not changed |
| Middle-drag Context pan | `drag_context`: resolves `context_drag.pane`'s view | Targeted the right view but **did not record it as the Detail source → corrected** |
| Shift+wheel and horizontal-wheel pan | `handle_mouse` pan branch: `wall` → `session_view(pane)` | Targeted the right view but **did not record it as the Detail source → corrected** |
| Rendering | `draw_wall_area(frame, app, view_id, …)`, `prepare_wall(app, view_id, …)` | Worked: one named view mutated before the paint pass; nothing installed |
| Geometry | `refresh_layout(view, width)`, `refresh_view_geometry(view)`, `session_input_geometry(view, pane, …)` | Worked: each view re-flows at its own pane's width, per pane |
| Resize, split drag, panel zoom | `pane_areas` + per-pane `view_id` | Worked: a hidden or zoomed-away view keeps its state |
| Tab close and reopen | `sync_session_views` | Worked: the closed tab's view goes, survivors are untouched, a reopened tab gets a fresh never-reused view |
| Default unpinned Detail source | `note_session_input` from keys, tile clicks, wheel, size and mode controls; `default_view_id` | Worked, and rendering, `sync_wall`, `seek` and `refresh_view_geometry` never write it |
| Pinned and Live Detail | `detail_id`/`DetailView` | Worked: unaffected by Session input elsewhere |
| Demo prompt reveal | `submit_prompt`: `session_view(focus).or_else(default_view_id)` | **Wrong view: the demo's System pane owns a hidden Session tab, so the reveal landed in an invisible view → corrected** |
| `session_input_geometry` fallback (`self.hits.wall`) | `App` | Identified, unchanged: it is only reached for a pane that drew no wall body, which no key or mouse event can address (`main` also passes exactly that height as the fallback). Changing it would alter no reachable behaviour. |
| `answer_event` | `App` | Identified, unchanged: the Answer tab is demo-only and reads the workspace selection, not a pane's own Session tab; routing it per pane would give the Answer pane no view at all. |
| `App::view`/`view_mut`/`toggle_wall` | `#[cfg(test)]` only | Test fixtures, unchanged |
| `set_wall_size`, `select_wall`, `scroll_wall_to`, `invalidate_wall_geometry`, `wall_rows`, `appearance_preferences` | `default_view_id` | Intentional: headless bench entry points and workspace-wide appearance, documented on each |

## Requirements

- [x] Audit every operation that reads or modifies Session inspection state.
  - Where: "Audit" above; `handle_key`, `handle_mouse`, `drag_context`, `toggle_wall_in`, `refresh_layout`, `sync_wall`, `seek`, `managed::register`, `ui::draw_wall_area`/`prepare_wall`.
  - Evidence: each row names its resolution path and whether a test was written against it.
- [x] Keyboard operations target the focused Session view.
  - Where: `handle_key` resolves `session_view(focus)` once and every arm uses it.
  - Evidence: `two_session_panels_navigate_selection_scroll_and_follow_independently`, `two_session_tabs_in_one_panel_navigate_independently`.
- [x] Mouse operations target the Session view receiving the event.
  - Where: `handle_mouse` resolves the view from `hits.bodies`/`hits.blocks`/control rects, never from focus.
  - Evidence: same two tests (a click in the right pane leaves the left selection at slot 0); `execution_and_context_panes_navigate_and_pan_independently` (wheel and both pan gestures).
- [x] Two Session tabs within one panel navigate independently.
  - Where: `view_ids[(pane, Some(n))]`, `session_tab_of`.
  - Evidence: `two_session_tabs_in_one_panel_navigate_independently` — S1 ends on slot 1, the Wall tab on slot 1 from its own keys, then S1 returns to 1 and moves to 2.
- [x] Two visible Session panels navigate independently.
  - Where: `view_ids[(pane, None)]` per pane.
  - Evidence: `two_session_panels_…` (selection, scroll, Follow per pane).
- [x] Execution and Context render and navigate simultaneously.
  - Where: per-view `in_context`, `slots`, `flow`.
  - Evidence: `execution_and_context_panes_navigate_and_pan_independently`; the L4.0b `two_panes_render_different_modes_in_one_frame` still passes.
- [x] Activity and context selection is per view.
  - Where: `SessionView::sel`, `move_sel`/`move_sel_linear`.
  - Evidence: `two_session_panels_…`, `switching_display_mode_restores_each_views_saved_position`.
- [x] Vertical scrolling and Follow are per view.
  - Where: `SessionView::scroll`/`follow`, `scroll_session_wheel`, Home/End.
  - Evidence: `two_session_panels_…`, `brick_size_and_follow_stay_per_view`.
- [x] Brick size is per view.
  - Where: `SessionView::size`/`other_size`; `t` acts on the focused view.
  - Evidence: `brick_size_and_follow_stay_per_view` — one wall's drawn tiles are 2 rows high, the other's 1.
- [x] Context horizontal pan is per view.
  - Where: `SessionView::left`/`context_panned`, `pan_horizontal`, `drag_context`.
  - Evidence: `execution_and_context_panes_navigate_and_pan_independently` — Shift+wheel and middle-drag move the Context pane's `left` and leave the Execution pane at 0.
- [x] Switching display mode restores that view's saved inspection position.
  - Where: `toggle_wall_in` + `SavedWall`.
  - Evidence: `switching_display_mode_restores_each_views_saved_position` — a parked, unselected Execution position and a parked Context position each come back exactly.
- [x] Viewport anchors and geometry stay per view across widths, resizing and panel zoom.
  - Where: `refresh_layout(view, width)`, `refresh_view_geometry`, `wall_anchor`.
  - Evidence: `resizing_and_zoom_keep_each_views_geometry_and_position` — after a divider drag each `flow.width` equals its own pane body; zoom re-flows the focused pane at the tree width and leaves the hidden view's whole inspection state equal.
- [x] Closing and reopening a Session tab leaves surviving views alone.
  - Where: `sync_session_views`; `Views::allocate` never reuses an id.
  - Evidence: `closing_and_reopening_a_session_tab_leaves_surviving_views_alone`.
- [x] Rendering one view never modifies another view's inspection state.
  - Where: `prepare_wall` mutates one view; hit rectangles are rebuilt per frame.
  - Evidence: `rendering_and_ingestion_leave_other_views_and_the_detail_source_alone` — three views with different modes, sizes and Follow states are unchanged after two identical frames.
- [x] Default unpinned Detail source stays the most recently interacted Session view; rendering, ingestion and geometry refresh do not change it.
  - Where: `session_focus`, `note_session_input`, `default_view_id`.
  - Evidence: same test (source survives two frames, `sync_wall` after ingestion, and a `refresh_view_geometry` of another view) plus `execution_and_context_panes_…` (keys, wheel and both pans each become the source).
- [x] Pinned and Live Detail behaviour unchanged.
  - Where: no change to `detail_id`, `DetailView`, `toggle_detail_pin`, `toggle_live`.
  - Evidence: `pinned_and_live_details_ignore_input_in_another_session_view` plus the unchanged L4.0b `follow_views_share_session_selection_until_one_is_pinned`.
- [x] Remove unnecessary implicit default-view access from production navigation and input paths.
  - Where: `submit_prompt` no longer prefers a pane's hidden Session tab; pans now name their view.
  - Evidence: `typing_a_prompt_reveals_the_question_in_the_visible_session_view` fails without the change; the pan assertions fail without theirs.
- [x] Use actual input dispatch and rendered output.
  - Where: `handle_key`, `handle_mouse` with `KeyEvent`/`MouseEvent`, `terminal.draw`, `hits.blocks`/`wall_bodies` rectangles.
  - Evidence: every new test dispatches keys or mouse events and asserts on recorded draw output or on state reached through that dispatch.
- [x] Preserve existing behavioural assertions and pass the relevant regression suite.
  - Where: no existing assertion edited.
  - Evidence: `cargo test --offline --all-targets` — lib 259 passed (249 + 10) / 0 failed / 10 ignored, `main` 4 passed, `duration_terminal` 1 passed; three consecutive runs.
- [x] Build the release binary and update this record.
  - Where: `cargo build --offline --release`.
  - Evidence: `gevh.exe` 2,610,176 and `bench.exe` 1,566,208, both unchanged from the baseline build.

## Verification

Regression gate, branch tip:
`cargo build --offline --release`, `cargo test --offline --all-targets` (lib 259 / `main` 4 / `duration_terminal` 1, 0 failed, 10 ignored), `cargo clippy --offline --all-targets -- -D warnings`, `cargo fmt -- --check` — all clean; the full suite ran five times this session, three of them consecutively at the end.

Rendering-preservation evidence: the release `bench --dump` output is byte-identical between a baseline build of `87735e2` (detached worktree, same toolchain, same command) and this branch for eight configurations — defaults 120x34, `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`.

Defect evidence (each fix reverted in place, test re-run, fix restored):

- `typing_a_prompt_reveals_the_question_in_the_visible_session_view`: without the `submit_prompt` change the wall view's selection stays `None` while the System pane's hidden view takes the question.
- `execution_and_context_panes_navigate_and_pan_independently`: without the two `note_session_input` calls, `default_view_id()` stays `SessionViewId(0)` after a Shift+wheel pan over the Context pane (`left: Some(SessionViewId(0))`, `right: Some(SessionViewId(1))`).

New tests (all in `app::viewport_tests`): `two_session_panels_navigate_selection_scroll_and_follow_independently`,
`two_session_tabs_in_one_panel_navigate_independently`,
`execution_and_context_panes_navigate_and_pan_independently`,
`brick_size_and_follow_stay_per_view`,
`rendering_and_ingestion_leave_other_views_and_the_detail_source_alone`,
`switching_display_mode_restores_each_views_saved_position`,
`resizing_and_zoom_keep_each_views_geometry_and_position`,
`closing_and_reopening_a_session_tab_leaves_surviving_views_alone`,
`pinned_and_live_details_ignore_input_in_another_session_view`,
`typing_a_prompt_reveals_the_question_in_the_visible_session_view`.

### Terminal-interruption observation

The L4.0a/L4.0b flake `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`
did not recur: five full-suite runs, all green. The investigation was not reopened.

## Changes to existing assertions

None. No existing test was edited; the ten new tests are additive, and the
helpers they share live in the same test module.

## Original prompt (verbatim)

# L4.0c — Independent Session Navigation and Input

L4.0b accepted. Physical acceptance confirms independent display modes across Session tabs. Mark it done and achive it.

Continue from the latest L4.0b checkpoint (`bd9a7cb` or its documentation-only descendant).

Read the L4.0a and L4.0b task records before implementation.

## Objective

Complete independent inspection behavior for every SessionView.

L4.0b established independent ownership, rendering and display modes. L4.0c must ensure that navigation and input consistently respect that ownership.

## Investigation

Audit every operation that reads or modifies Session inspection state.

Identify remaining implicit default-view accessors, pane-scoped assumptions and input paths that could target the wrong view.

Some requirements may already work because of the L4.0a and L4.0b changes. Verify existing behavior before modifying code. Do not rewrite functioning mechanisms unnecessarily.

## Expected behavior

Each Session tab independently maintains:

- Activity and context selection.
- Vertical scrolling.
- Follow state.
- Brick size.
- Context horizontal pan.
- Saved inspection position when switching display modes.
- Viewport anchors and geometry.

Switching tabs preserves their respective inspection states.

Keyboard operations target the focused Session view.

Mouse operations target the Session view receiving the event, according to the existing input-routing rules.

Rendering one view must never modify another view's inspection state.

## Detail behavior

Preserve the L4.0b default source: the most recently interacted Session view.

Passive rendering, background ingestion and geometry refresh must not change that source.

Pinned and Live Detail behavior must remain unchanged.

Do not introduce explicit view-linking controls yet.

## Architecture

Use the existing SessionView registry and explicit SessionViewId operations.

Remove unnecessary implicit default-view access from production navigation and input paths.

Do not introduce active-view swapping, duplicate session projections or additional session readers.

## Verification

Test independent behavior across:

1. Two Session tabs within one panel.
2. Two visible Session panels.
3. Execution and Context modes simultaneously.
4. Selection and keyboard navigation.
5. Mouse selection and wheel scrolling.
6. Different brick sizes.
7. Follow enabled in one view and disabled in another.
8. Independent Context horizontal pan.
9. Switching modes and restoring previous inspection positions.
10. Different panel widths, resizing and panel zoom.
11. Closing and reopening Session tabs without affecting surviving views.
12. Detail source routing without unintended changes to Pinned or Live behavior.

Use actual input dispatch and rendered output where appropriate, not only direct mutation of view fields.

Preserve existing behavioral assertions and run the relevant regression suite.

## Scope boundaries

Complete L4.0c only.

Do not undertake L4.0d playback and live-update semantics, multi-session registration, workspace IPC, terminal emulator migration or unrelated persistence work.

The known terminal-interruption verification observation remains open. If it recurs, record it and perform at most one targeted rerun. Do not reopen that investigation.

## Deliverables

Document which behaviors already worked before implementation, which required corrections, and the corresponding evidence.

Commit verified changes, build the release binary, and update the task record.

Stop at awaiting evaluation, regardless of whether verification is complete.
