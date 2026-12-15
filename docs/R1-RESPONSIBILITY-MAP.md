# R1 application decomposition — before / after responsibility map

What the R1 programme (R1.1–R1.3) changed structurally, and what deliberately did not
change. Baseline: the accepted L4.0 tip `03afb68`; result: `r1-app-test-module-relocation`
(R1 accepted; see [Acceptance](#acceptance) for the verdicts and the close-out
corrections). Behaviour, state ownership and the public API are unchanged —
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

**L4.1a outcome:** the session rows below (projection construction, source selection and
snapshot ownership, registration/replacement, and the session half of initialization and
frame scheduling that reads it) now live on `SessionRecord`/`LiveBinding` in
`src/app/workspace.rs`; `App` keeps delegating accessors. View-to-session binding, the
view registry and window presentation stay in `src/app.rs` for L4.1b. See
[the L4.1a task record](../tasks/feat-l4-1a-session-ownership-1215-1030.md).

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
- Test-only: 21 shared helpers, and `struct Inspection` with the four fields other modules
  read (`mode`, `size`, `sel`, `follow`).
- No `App` field changed visibility, no `pub` item was narrowed, and three types are
  re-exported from `app.rs` (`DetailId`, `DetailView`, `TextViewport`) so existing paths in
  `ui.rs`, `managed.rs` and the tests keep resolving.

## Counting conventions

Every count in this document has a defined scope — a bare `grep -c 'fn '` over the tree is a
different and less useful number.

- **Function blocks (174).** Every `fn` declared at 4-space indentation inside an `impl`
  block, in the pre-R1 production slice of `src/app.rs` (lines 1–4268, i.e. everything before
  the first inline `#[cfg(test)] mod`), plus `src/app/managed.rs`. That counts `App` methods
  *and* the methods of the types that later moved with them (`impl TabSlot`, `impl
  TimelineDrag`, `impl TextViewport`, `impl PaneTabs`, `impl Scrollbar`, `impl PromptInput`,
  `impl SettingsPage`, `impl BottomField`). Free functions at column 0 are top-level items,
  not blocks; test functions are outside the slice and are accounted for by the test
  inventory instead.
- **Top-level items (33).** Column-0 `struct`, `enum`, `const`, `static`, `type` and `fn`
  declarations in the same slice, plus the same kinds in `managed.rs`. `impl` blocks are
  containers, not items — their contents are the function blocks above — and `mod`
  declarations are not counted.
- **Test inventory (282).** Names from `cargo test --lib -- --list`, module prefix stripped
  for the leaf-name comparison; the 10 ignored tests are inside the 282. The 4 tests in
  `tests/duration_terminal.rs` and the 1 in the bench target are counted separately.
- **Lines** are `wc -l` on the working tree, and `git show <rev>:<path> | wc -l` for a
  baseline revision.

## Proof

With the scope above:

- 174 function blocks and 33 top-level items from the pre-R1 `src/app.rs` + `managed.rs` are
  present exactly once and token-identical (only `pub(super) ` and rustfmt re-wraps differ).
- Test inventory: 282 names before and after; the multiset of test leaf names is identical
  and the only path changes are the 37 tests that moved into `view_tests`, `nav_tests`,
  `detail_tests` and `live_tests`.
- Eight `bench --dump` configurations byte-identical to a `03afb68` worktree.
- `cargo test --all-targets` 272 passed / 0 failed / 10 ignored (plus 4 and 1 in the other
  targets), strict clippy and `cargo fmt -- --check` clean, `cargo build --release` clean.
- Binaries: `gevh.exe` 2,610,688 → 2,609,664, `bench.exe` 1,566,720 → 1,565,184,
  `inspect.exe` 501,248 unchanged. Source: 29,530 lines / 37 files → 29,534 / 56;
  `src/app.rs` 10,023 → 1,488.

## Acceptance

- Independent evaluation by Hana and Ether on `3437dac` (branch
  `r1-app-test-module-relocation`): no blocking defects. R1 is accepted; the close-out
  corrections below landed after that revision.
- Close-out corrections: **59** baseline comment lines restored beside their tests (the
  evaluation counted 53 explanatory lines; the baseline has 59 comment lines the split
  dropped — 27 comment blocks plus the two `// ---- L4.0x` region markers); counting
  conventions written down above; visibility narrowed — `insert_missing_shell` is private
  again, and nine of `Inspection`'s thirteen fields lose `pub(super)`. The compiler shows
  only `mode`, `size`, `sel` and `follow` are read outside `test_support.rs`; the evaluation
  had named five by scanning field names, which is a subset of the nine (`other_size`,
  `panned`, `anchor`, `saved`, `reveal` and four more whose names also belong to
  `SessionView` fields).
- Known pre-existing conditions, kept as separate maintenance observations rather than
  acceptance items: the ten shell/PTY tests that fail on the evaluators' Linux host, one
  integration failure on that host, and the absence of cross-platform CI. None were
  reopened.
