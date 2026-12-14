# R1 application decomposition — before / after responsibility map

What the R1 programme (R1.1–R1.3) changed structurally, and what deliberately did not
change. Baseline: the accepted L4.0 tip `03afb68`; result: `r1-app-test-module-relocation`
(R1.3 awaiting evaluation). Behaviour, state ownership and the public API are unchanged —
this is a physical decomposition proved by token-level comparison, not a redesign.

## Before — `03afb68`

`src/app.rs` was 10,023 lines: the `App` state, every operational cluster, and six inline
`#[cfg(test)]` modules (5,745 lines, 114 tests). Beside it: `src/app/managed.rs` (845) and
`src/app/playback_tests.rs` (879).

## After — R1.3

| File | Lines | Responsibility | Origin |
|---|---:|---|---|
| `src/app.rs` | 1,488 | `App` struct and fields, construction (`new`/`from_session`/`load_recording`/`workspace`), `snapshot`, view registry, shared wall projection, frame loop, prompt submission, glyphs, selection copy, settings/shell menus, `pane::Kind` | stayed |
| `src/app/input_key.rs` | 541 | keyboard dispatch: `handle_key`, `handle_settings_key` | R1.2 |
| `src/app/input_mouse.rs` | 774 | mouse dispatch and gestures: `handle_mouse`, `child_gesture`, `send_mouse`, `scroll_session_wheel`, `pan_horizontal`, `drag_context`, `session_input_geometry`, `Drag`, `ContextDrag`, `grabs`, `drag_axis` | R1.2 |
| `src/app/terminals.rs` | 245 | terminal ownership and lifecycle: spawn/insert/allocate/restore, terminal queries, `MissingShell` | R1.2 |
| `src/app/persist.rs` | 593 | layout and appearance persistence, saved-layout parser (`TabSlot`, `PendingTabs`, `PaneTabs`, escape/parse helpers) | R1.2 |
| `src/app/tabs.rs` | 205 | tab operations: cycling, open/close policy, `tab_is_open`, pane-kind accessors | R1.2 |
| `src/app/panes.rs` | 143 | pane operations: split, close, nudge, zoom, `pane_areas`, `open_prompt_workspace` | R1.2 |
| `src/app/detail.rs` | 224 | Detail/Answer coordination: `detail_*`, `prepare_detail`, `toggle_*`, `answer_*`, with `DetailId`, `TextViewport`, `DetailView` | R1.3 |
| `src/app/playback.rs` | 133 | playback transport: `playback_control`, `control_at`, `timeline_preview`, `seek`, `advance_playback`, `TimelineDrag` | R1.3 |
| `src/app/managed.rs` | 845 | managed `gev` binding and PTY lifecycle | pre-R1 |

Tests (all child modules of `app`, so every test keeps private-`App` access):

| File | Lines | Tests | Responsibility | Origin |
|---|---:|---:|---|---|
| `src/app/layout_tests.rs` | 841 | 25 | layout save/restore and presets | R1.1 |
| `src/app/playback_tests.rs` | 879 | 18 | playback UI and timing | pre-R1 |
| `src/app/viewport_tests.rs` | 952 | 19 | viewport geometry, rendering and zoom | R1.1, split R1.3 (was 3,517 / 56) |
| `src/app/view_tests.rs` | 644 | 10 | Session view ownership and lifecycle | R1.3 |
| `src/app/nav_tests.rs` | 750 | 12 | navigation and input | R1.3 |
| `src/app/detail_tests.rs` | 464 | 10 | Detail behaviour | R1.3 |
| `src/app/live_tests.rs` | 455 | 5 | live updates and playback | R1.3 |
| `src/app/test_support.rs` | 218 | — | the 21 fixtures several modules share, plus the `Inspection` fixture | R1.3 |
| `src/app/close_tests.rs` | 284 | 9 | pane and tab close | R1.1 |
| `src/app/question_tests.rs` | 263 | 7 | manual questions and prompt input | R1.1 |
| `src/app/shell_identity_tests.rs` | 652 | 11 | per-pane terminal identity | R1.1 |
| `src/app/shortcut_tests.rs` | 158 | 6 | shortcut rebinding | R1.1 |

## Kept centralized (deliberately)

These were named "keep centralized" for this round and stay in `src/app.rs`; L4.1 will
reconsider them.

| Responsibility | Where it lives now |
|---|---|
| Shared session projection construction | `sync_wall`, `slot_id`, `slot_in_wall`, `refresh_view_geometry`, `slots` |
| Session source selection and snapshot ownership | `snapshot`, `events`, `restart_session`, `advance_session`, `imported`/`session` fields |
| Recording registration and replacement | `load_recording`, `restart_session` (playback *transport* moved; replacement stayed) |
| View-to-session binding | `views`, `view_ids`, `session_focus`, `view_id`, `session_view`, `sync_session_views`, `default_view_id` |
| Application initialization | `new`, `from_session`, `load_recording`, `workspace`, `Default for App` |
| Frame scheduling and redraw coordination | `tick`, `next_wakeup`, `advance_session`, `spinner_phase_at`, `next_detail_completion`, `current_running`, `pump_shells`, `any_running` |

Two clusters were inspected and left in place with a reason: `submit_question` /
`submit_prompt` mutate the shared session and the receiving Session view's selection
(session source plus view binding); `status_glyph` / `kind_glyph` / `tile_glyph` render
wall tiles, tab labels and the status column for every pane kind and own no Detail state.

## Visibility

`pub(super)` — visible in `app` and therefore in every child module and test module — is the
only widening in the whole programme.

- R1.2: 30 methods, 3 types (`Drag`, `ContextDrag`, `PendingTabs`), 2 fields
  (`PendingTabs::shells`, `active`).
- R1.3: 20 production items — `detail_event`, `detail_id`, `toggle_metadata`,
  `open_imported_file`, `toggle_live`, `toggle_detail_pin`, `seek`, `advance_playback`,
  `control_at`, `TimelineDrag::update`, `struct TimelineDrag` + 3 fields, `TextViewport`
  fields `event`/`scroll`/`page`/`max_scroll` + `scroll_by`/`handle_scroll_key`.
- Test-only: 21 shared helpers, `struct Inspection` and its 13 fields.
- No `App` field changed visibility, no `pub` item was narrowed, and three types are
  re-exported from `app.rs` (`DetailId`, `DetailView`, `TextViewport`) so existing paths in
  `ui.rs`, `managed.rs` and the tests keep resolving.

## Proof

- 174 function blocks and 33 top-level items from the pre-R1 `src/app.rs` + `managed.rs`
  are present exactly once and token-identical (only `pub(super) ` and rustfmt re-wraps
  differ).
- Test inventory: 282 names before and after; the multiset of test leaf names is identical
  and the only path changes are the 37 tests that moved into `view_tests`, `nav_tests`,
  `detail_tests` and `live_tests`.
- Eight `bench --dump` configurations byte-identical to a `03afb68` worktree.
- `cargo test --all-targets` 272 passed / 0 failed / 10 ignored (plus 4 and 1 in the other
  targets), strict clippy and `cargo fmt -- --check` clean, `cargo build --release` clean.
- Binaries: `gevh.exe` 2,610,688 → 2,609,664, `bench.exe` 1,566,720 → 1,565,184,
  `inspect.exe` 501,248 unchanged. Source: 29,530 lines / 37 files → 29,534 / 56;
  `src/app.rs` 10,023 → 1,488.
