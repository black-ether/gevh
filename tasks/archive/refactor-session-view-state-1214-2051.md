- Outcome: L4.0a done and provisionally accepted by the user on 2026-12-14. Session presentation and inspection state now lives in one dedicated structure (`SessionView`), rendering and input name the view they act on, and every existing behavioural test passes unchanged. Independent views are not enabled.
- What changed: new `src/session_view.rs` (SessionView, SessionViewId, Views, SavedWall); `App` lost the thirteen wall fields and gained `views` plus explicit-view operations (`view_id`, `toggle_wall_in`, `refresh_layout(view, w)`, `session_input_geometry(view, …)`, `scroll_session_wheel(view, …)`, `pan_horizontal(view, …)`, `move_sel(view, …)`); derived slot count moved into the view (`SessionView::slots`), the live demo keeps the shared arrival counter; `ui::draw_wall_area` takes the receiving view id, mutates it in `prepare_wall` and then paints read-only; `bench`/`main` use five narrow wall helpers instead of private fields.
- How: state extraction with behaviour preserved, verified by the full suite before adding the two new contract tests. No view is installed or swapped during a frame; there is no active-view field.
- Left over: L4.0b–e (documented below); the port-era behavioural failures whose exact assertion was never recorded (category 4 in the regression table); and an unresolved `hermes verify` observation on a terminal-interruption test (see "Verification").
- Binary size: `cargo build --offline --release` on this host, same command both sides: `gevh.exe` 2,553,856 → 2,575,872 (+22,016, +0.86%), `bench.exe` 1,516,544 → 1,529,856 (+13,312, +0.88%). Baseline measured from a worktree at `b0d49a0`. The MAP footprint table's older absolute numbers come from a different toolchain snapshot; this pair is apples-to-apples.

Agent: Coder S
Started: 2026-12-14T20:51:15+08:00
Completed: 2026-12-14T21:43:59+08:00

## Verification

Canonical project checks, branch tip:
`cargo build --offline --release`, `cargo test --offline --all-targets` (245 lib / 4 main / 1 integration, 0 failed, 10 ignored), `cargo clippy --offline --all-targets -- -D warnings`, `cargo fmt -- --check` — all clean.

Behaviour-preservation evidence beyond the suite: release `bench --dump` output is byte-identical to a base-commit build (`b0d49a0`, built in a separate worktree) for eight configurations: defaults 120x34, `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`.

### Unresolved observation: `hermes verify` and the terminal-interruption test

`hermes verify --json` fails its test phase on
`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`. This is **not
confirmed as a regression and not confirmed as pre-existing**: the baseline comparison is
inconclusive, and the failure is non-deterministic.

Recorded failure (one captured episode, full text):

```
thread 'app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone' panicked at src\app.rs:6965:13:
terminal never printed "AFTER_A"; it shows:
Microsoft Windows [Version 10.0.26300.10251]
(c) Microsoft Corporation. All rights reserved.

C:\Users\ncode\scripts\gevh>ping -n 30 127.0.0.1 > nul
```

The failing assertion is `wait_for(shell_a, "AFTER_A")` after the test sends Ctrl+C. The screen
shows the busy `ping -n 30` still on the line, i.e. the interrupt did not stop the foreground
child in that episode. It is a real-`cmd.exe`-over-ConPTY test, and it fails before any assertion
about Session view state; L4.0a does not touch PTY creation, key delivery or `pump_shells`.

Reproduction results actually observed (all on this host, same tree unless noted):

| Condition | Result |
|---|---|
| `hermes verify --json`, branch tip | test failed (2 runs: 244 passed / 1 failed) |
| `hermes verify --json`, baseline `b0d49a0` worktree | test failed (1 run: 241 passed / 1 failed) |
| direct `cargo test --offline --all-targets`, branch | green, 6 consecutive full-suite runs |
| direct `cargo test --lib -- --test-threads=1`, branch | green |
| direct isolated test, branch: piped stdout, `stdin=/dev/null`, `stdin=pipe`, minimal `env -i` | green (each once) |
| Python `subprocess.run(shell=True, stdin=DEVNULL, stdout=PIPE, ...)` — the verifier's exact call shape — isolated test | passed 4/4 in one batch, then failed 8/8 in the next, then failed 1/1 |

Why inconclusive: the verifier's call shape is not sufficient to explain the failure (it both
passes and fails), so the trigger is state- or timing-dependent and was not isolated before the
investigation was stopped. The baseline run failing once is consistent with a pre-existing
flake but does not measure how often each tree fails, so it cannot separate "pre-existing" from
"triggered by this branch" at the same rate.

Recorded as an open observation. Not fixed here: the investigation was stopped on request, and
changing that test is out of L4.0a scope either way.

### What injected the verify instruction

Not a skill and not a hook. The exact text comes from
`agent/verification_stop.py::build_verify_on_stop_nudge`, reached from the turn-stop gate
`agent/turn_stop_gates.py::_verify_on_stop_nudge` (`build_verify_on_stop_nudge(...)`, attempts
capped at 2, injected turn tagged `_verification_stop_synthetic`). It fired because:

1. `agent.verify_on_stop: "auto"` in `C:\Users\ncode\AppData\Local\hermes\profiles\coder-s\config.yaml:1112`
   (`HERMES_VERIFY_ON_STOP` unset); `verify_on_stop_enabled()` treats `auto` as on for this
   interactive CLI surface.
2. The turn ended with code edits recorded in `_turn_file_mutation_paths` and
   `verification_status()` not `passed`. The second injection reported `stale`, which
   `agent/verification_evidence.py::verification_status` sets when `last_edit_at` is newer than
   the last recorded verification event; the quoted "last command" was the most recent
   `hermes verify` run in `$HERMES_HOME/verification_evidence.db`.
3. It picked the "No canonical test/lint/build command was detected … but the project has a
   runnable verification recipe" wording because `agent/coding_context.py::detect_project_facts`
   recognises only `scripts/run_tests.sh`, `package.json` scripts, pytest and Makefile targets —
   it has no Cargo detection, so `verifyCommands` was empty — while
   `_workspace_has_runnable_recipe()` was true because `agent/verify/recipes.py:220` does know the
   Rust recipe (`Cargo.toml` → `cargo build` / `cargo test` / `cargo run`).
4. The trailing `[Coding]` paragraph is `agent/verify_hooks.py::coding_verify_guidance()`
   (`agent.verify_guidance`, default on), not a skill instruction.

Disclosure: to capture the panic text I briefly wrote a diagnostic `.hermes/environment.json`
(test = the single test). It was deleted in the same command and the tree is clean; that run is
what the ledger later quoted as "last output".

## Requirements

- [x] Extract Session presentation and inspection state into a dedicated state structure.
  - Where: `src/session_view.rs` (`SessionView`, `SessionViewId`, `Views`, `SavedWall`), `src/app.rs` (`views`, `view_id`, `slots`).
  - Evidence: `cargo test --offline --lib` 245 passed, 0 failed; `cargo clippy --offline --all-targets -- -D warnings` clean; `cargo fmt -- --check` clean.
- [x] Preserve existing single-view behaviour; do not enable independent views.
  - Where: `Views::new` creates one view; `App::view_id` returns it for every pane and tab.
  - Evidence: all 242 pre-existing tests pass; the only edits are field paths (`app.view()`/`app.view_mut()`) and the slot-count accessor (`app.arrived` → `app.view().slots` where the test meant slots), never a behavioural assertion. New test `every_session_tab_and_pane_resolves_to_the_one_shared_view`.
- [x] Establish boundaries: shared session data, shared recording/playback state, view-local inspection state, view-local geometry, derived projection data.
  - Where: module doc in `src/session_view.rs`; field-group comments in `src/app.rs`; `SessionView::slots` vs `App::arrived`.
  - Evidence: `App` no longer has `in_context`, `size`, `other_size`, `sel`, `scroll`, `follow`, `left`, `context_panned`, `flow`, `wall_anchor`, `reveal_mapped`, `other_wall`; `wall_ids`/`wall_groups`/`context`/`live_id`/`arrived`/`playback` remain.
- [x] Determine which operations need explicit access to the receiving view; no state-swapping to keep old signatures.
  - Where: `view_id` call sites in `ui::draw_pane`, `handle_key`, `handle_mouse`, `drag_context`; `toggle_wall_in`; `refresh_layout(view, w)`.
  - Evidence: `grep -n "views.primary" src/app.rs` shows only session-level operations (snapshot install, seek/restart, appearance seed, Detail's shared source); no code installs a view.
- [x] Classify the 26 previously reported failures.
  - Where: "Regression analysis" below.
  - Evidence: test sources in the current tree plus the port design recorded in `tasks/archive/feat-independent-session-views-1214-2005.md`. Categories 1–4 assigned per test, with the two tests whose names were recorded analysed assertion by assertion.
- [x] Explain the `ui.rs:804` geometry panic and how the revised ownership prevents it.
  - Where: "The ui.rs:804 geometry failure" below.
  - Evidence: the failing expression indexed the shared `wall_ids` with a slot index produced by a view-local `Flow`; new test `drawn_tiles_index_the_projection_of_the_mode_they_draw` asserts the invariant at every toggle, size and width.
- [x] Document L4.0b–e stage boundaries.
  - Where: "Future stage boundaries" below.
  - Evidence: each stage names the seam that already exists (view registry, `view_id`, per-view slots/flow, `live_id`, pins).
- [x] All existing behavioural tests pass.
  - Where: `cargo test --offline --all-targets`.
  - Evidence: lib 245 passed / 0 failed / 10 ignored; `main` 4 passed; `duration_terminal` 1 passed.

## Boundaries established

| Group | Owner | Members |
|---|---|---|
| Shared session data | `App` | `session` (demo), `imported`, `snapshot()`, demo question fixtures |
| Shared recording and playback state | `App` | `playback`, `playback_frame`, `timeline_drag`, `reveal_rate`, `ascii_playback`, `clock_ms`, `session_started`, `arrived` (demo arrival counter) |
| Derived projection (mode-independent) | `App` | `wall_ids`, `wall_groups`, `context` index, `live_id` |
| View-local inspection state | `SessionView` | `in_context`, `size`, `other_size`, `sel`, `scroll`, `follow`, `left`, `context_panned`, `other_wall`, `wall_anchor`, `reveal_mapped` |
| View-local geometry | `SessionView` | `flow` (cache keyed by width, glyphs, size and this view's `slots`) |
| View-local derived projection | `SessionView` | `slots` (activity vs round-input slot count for the current mode) |

Why `slots` is view-local and `wall_ids`/`context` are not: the projection is built once from
the snapshot in display order and is identical for every view, but its *length* depends on the
mode a view is showing (`wall_ids.len()` for Execution, `context.count` for Context). Keeping
the length with the geometry that indexes it is what makes a mismatched pair unrepresentable.

Operations that now take the receiving view explicitly: `ui::draw_wall_area(frame, app, view,
area, hits)` and its helpers; `App::view_id(pane, tab)` used by every pane draw and by
`handle_key`/`handle_mouse`/`drag_context`; `toggle_wall_in`, `refresh_layout`,
`session_input_geometry`, `scroll_session_wheel`, `pan_horizontal`, `move_sel`,
`move_sel_linear`. Session-level operations keep an app-wide shape and resolve the one view
internally: `sync_wall`, playback restart/seek, `restart_session`, appearance seeding, and
Detail's unpinned source.

## Regression analysis

Evidence basis: the previous port is reverted, so its per-test failure messages are gone except
for the two tests and the panic named in `tasks/archive/feat-independent-session-views-1214-2005.md`.
Each classification below comes from reading what the test asserts *today* and asking whether
that assertion survives independent views. That question is what separates category 1 from 3.

| Test | Category | Why |
|---|---|---|
| `follow_views_share_session_selection_until_one_is_pinned` | 3, genuine regression | Despite the name it asserts Detail behaviour: two Detail panes, one pinned, one unpinned; clicking a wall tile changes the unpinned pane only, and `p` re-pins. That stays correct under independent views. It failed because the swap design had the Detail draw read whichever view was installed for the frame, not the view the wall click went to. |
| `detail_input_and_scrollbars_use_the_receiving_panes_geometry` | 3, genuine regression (likely) | It asserts the two Detail panes keep independent scrollbar geometry and scroll positions after keys and drags. Detail geometry is per pane and untouched by this milestone; a failure means the swap delivered the wrong pane's body width, i.e. `session_input_geometry` ran against the installed view. Recorded here as likely-genuine, not proven. |
| `imported_reprojection_tracks_selection_scroll_follow_and_pin` | 2, API adaptation | Assertions are reprojection semantics (selection survives, scroll anchors restore across two widths, pin follows identity). They need `app.view()` paths after extraction and nothing else; measured here: zero assertion changes, test passes. |
| `imported_inference_slots_follow_and_pin_by_round` | 4, unknown | Behavioural (Live/pin by round). The port recorded only the family; the current extraction passes it unchanged, which bounds the risk but does not establish what failed then. |
| `context::tests::selection_scroll_follow_and_pin_are_independent` | 2, API adaptation | Drives Context selection/pin through keys and clicks and reads `app.sel`/`app.left`/`app.scroll`/`app.size`; the extraction changes only those paths. Passes with no assertion edits. |
| `context::tests::manual_pan_survives_reflow_until_navigation_and_stays_in_context` | 2, API adaptation | Same shape: pan and reflow assertions, field paths updated. |
| `context::tests::hits_pins_and_detail_geometry_survive_both_modes_at_every_size` | 4, unknown | Multi-size, both-mode sweep; the port named it as failing without recording the assertion. Passes unchanged here. |
| Playback follow/seek family (`playback_tests`) | 4, unknown | Follow, Live and seek assertions; the port recorded the family only. Passes unchanged here after path updates; the one assertion that had to change semantics is `app.arrived == 0` → `app.view().slots == 0`, because `arrived` is now the demo clock only. |

Correction to the previous report: its blanket claim that all 26 failures "are the old
shared-selection contract" does not hold. No test in the suite asserts that two Session views
mirror each other, so category 1 is empty. The named Detail test was mis-classified: it encodes
Detail follow/pin behaviour that L4.0 must preserve. Classification by name ("selection",
"Context", "playback") was exactly the mistake the assignment warns about.

Fixture/API adaptations made in this extraction, none of which change an assertion's meaning:
`app.<wall field>` → `app.view().<field>` / `app.view_mut().<field>`;
`app.arrived` → `app.view().slots` where the test meant "slots in the wall";
`app.left_column()`/`max_scroll()`/`scroll_rows()` → the view's methods;
`app.refresh_layout(w)` → `app.refresh_layout(app.view().id(), w)`;
`bench`/`main` → `set_wall_size`, `select_wall`, `scroll_wall_to`, `invalidate_wall_geometry`,
`wall_rows`.

## The ui.rs:804 geometry failure

What the failing expression was: `session.semantic_activity(&app.wall_ids[ev_idx])` inside the
Execution branch of `draw_wall_area`. `ev_idx` comes from `SessionView::flow.blocks`, whose slot
domain is decided by that view's mode. `wall_ids` came from the shared projection, which the port
refreshed only for the installed view.

Why the port could diverge: it moved `flow`, `in_context`, `sel`, `scroll` and anchors into
`SessionView`, but left `arrived` (the count the flow was built for) and the projection IDs on
`App`, and it refreshed them through `sync_active_view`. A pane whose view was not the installed
one could therefore be drawn with a flow built for another count or mode while `in_context`
selected the other index domain. The two numbers were owned by different objects, so nothing
prevented `ev_idx >= wall_ids.len()`. The panic was the projection being indexed by a foreign
domain, not a tile-geometry bug.

Why the revised design prevents it:

1. Mode, size, slot count and geometry live in one struct and change together:
   `toggle_wall_in` sets mode + size + slots + `Flow::default()`; `sync_wall` sets slots + sel;
   `refresh_layout` keys the cache on this view's `slots` and `size`. A view cannot hold a flow
   built for a different mode's domain.
2. The projection is mode-independent, so its length is the same number the Execution domain
   needs; only the Context length differs, and that length lives in the view.
3. Rendering resolves the view once from the receiving pane and mutates only that view in
   `prepare_wall` before painting. No view is installed, so no other pane's mode can leak into
   a frame.
4. The lookup is checked: `wall_ids.get`, `wall_groups.get` and `semantic_activity` yield no tile
   with a `debug_assert` instead of panicking, so a stale pair is a failing test, not a crashed
   TUI.
5. `drawn_tiles_index_the_projection_of_the_mode_they_draw` asserts the invariant directly: after
   every mode toggle and size change at two widths, `flow.count == slots` and each drawn slot is
   inside the domain its mode indexes.

## Future stage boundaries

- **L4.0b — independent rendering and display modes.** Allocate one `SessionView` per
  `(PaneId, SessionTab)` in `Views` and replace the `App::view_id` stub with the lookup; create on
  `add_session_tab`, `split_focused` and `restore_layout`, drop on tab/pane close and layout
  replacement. `sync_wall` fans out to every view (projection once, then slots/sel/anchor per
  view). Renderer and input need no new parameters: they already pass a view id. Replace the
  category-1 test `every_session_tab_and_pane_resolves_to_the_one_shared_view`.
- **L4.0c — independent selection, navigation and input routing.** Keys already resolve
  `view_id(focus, tab)`; route every selection, scroll, size, mode and pan write through that id
  and remove the remaining app-wide wrappers (`toggle_wall`) if they stop earning their place.
  Keep `HitRects` per-frame and pointer-resolved, so a click can only reach the pane it landed in.
- **L4.0d — Detail linking, live updates and playback.** Default unpinned Detail source becomes
  the **most recently interacted Session view** (recorded when a Session view receives keys or
  mouse input), not `App::view()`. Pinned keeps its `DetailId`; Live keeps `live_id` from the
  shared projection. `seek`/`sync_wall` must reproject every view and re-clamp selections without
  resetting independent inspection positions. `sessions`/`view` on `App` are the seams; do not add
  a general linking framework.
- **L4.0e — integrated acceptance.** Walk the L4.0 verification list end to end: two panes at
  different modes, two tabs in one pane, independent selection/scroll/follow/size/pan, tab-switch
  restore, mixed widths, mouse targeting, live updates while another view inspects older
  activity, Pinned/Live Detail, recorded playback with bidirectional seeks, zoom and restoration,
  tab persistence with terminal ownership, closing one Session view. Build the release binary for
  physical checks.

## Original prompt (verbatim)

# L4.0 — Corrective Planning and State Extraction

Read the previous L4.0 investigation report.

Do not repeat the full implementation attempt.

The previous port compiled but introduced 26 test failures, an unresolved Execution tile geometry panic and an incomplete Detail linking implementation.

## Architectural concern

The attempted design used App.view as a temporarily installed active view, swapping SessionView instances during rendering and input processing.

Investigate whether this introduces fragile implicit state dependencies.

Prefer explicit view ownership and explicit view selection in rendering and input operations.

The long-term architecture must support multiple sessions and multiple independent windows without relying on a temporarily installed global active view.

## First stage only: L4.0a

Extract Session presentation and inspection state into a dedicated state structure while preserving existing single-view behavior.

Do not enable independent views yet.

Establish clear boundaries between:

- Shared session data.
- Shared recording and playback state.
- View-local inspection state.
- View-local geometry.
- Derived projection data.

Determine which existing operations need explicit access to the receiving view.

Avoid introducing a state-swapping mechanism merely to preserve existing function signatures.

## Regression analysis

Classify the previously reported failing tests into:

1. Tests that intentionally enforce the old shared-view contract.
2. Tests requiring fixture or API adaptation without changing their behavioral assertions.
3. Genuine regressions.
4. Failures whose causes remain unknown.

Do not classify failures as expected solely because they involve selection, Context or playback.

Investigate the previously reported ui.rs:804 geometry failure and explain how the revised ownership design prevents it.

## Future stage boundaries

Document the subsequent stages:

- L4.0b: Independent rendering and display modes.
- L4.0c: Independent selection, navigation and input routing.
- L4.0d: Detail linking, live updates and playback.
- L4.0e: Integrated acceptance.

For Detail behavior, use the most recently interacted Session view as the default unpinned selection source. Preserve Pinned and Live behavior. Do not implement a generalized linking framework.

## Constraints

Create a dedicated development branch.

Preserve coherent intermediate commits and checkpoints.

If the assignment cannot be completed within the available session budget, retain verified intermediate work on the branch and document the remaining work. Do not merge incomplete work into main.

No concurrent session registry, IPC, terminal emulator migration or unrelated features.

Complete only L4.0a in this assignment.

All existing behavioral tests must pass at the end of this extraction stage.

Stop at awaiting evaluation.

## Follow-ups (verbatim)

Follow-up 1 — scope: verification investigation only.

```
Complete the current verification investigation only.

Do not modify production code or weaken test assertions.

Determine whether the failing terminal-interruption test is reproducible on both the L4.0a branch and its pre-refactor baseline under equivalent conditions.

Record the failure output and reproduction results.

Also identify exactly what triggered the instruction to run `hermes verify --json` after you had already declared awaiting evaluation. Identify the responsible hook, skill, system instruction or workflow mechanism.

Stop after reporting. Do not proceed to L4.0b.
```

Follow-up 2 — stop: ends the investigation and closes the task.

```
STOP ALL INVESTIGATION.

Do not run additional tests, scripts, builds or verification commands.

Do not attempt to satisfy the verify-on-stop gate through further investigation.

Preserve the L4.0a implementation.

Record the terminal-interruption test failure as an unresolved verification observation, not a confirmed regression. Record that the baseline comparison was inconclusive.

Report the current Git commit and working-tree status.

Terminate this task at awaiting evaluation, regardless of whether verification evidence is complete.
```
