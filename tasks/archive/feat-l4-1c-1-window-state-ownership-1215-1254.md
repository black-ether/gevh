# feat/l4-1c1 — Explicit WindowState ownership

- Agent: Coder S
- Started: 2026-12-15T12:54:31+08:00
- Completed: 2026-12-15T13:17:09+08:00

Baseline: `4f4beca374c6b9aea9bc10c7d24eb5d77580f004` (L4.1b documentation tip, branch `l4-1a-session-ownership`).

## Report

- Outcome: done, awaiting evaluation. L4.1c.1 implemented and verified; no
  L4.1c.2 tab-representation or terminal work started.
- What changed: window-local layout, panes/tabs, views, Detail/Answer, focus,
  zoom, pending restoration, wall window rows and Detail render knobs now live
  in `WindowState` (`src/app/window.rs`) beside `Workspace`; `App` remains the
  coordinator for shared preferences, temporary terminal/discovery state and
  transient input/frame state. Callers in `src/app/*`, `src/ui.rs`, tests and
  the headless bench migrated to `win.*`; two narrow public bench methods
  replace the removed public `App.layout` field.
- How: one extraction checkpoint with mechanical field-access migration,
  comment updates, two focused ownership tests, formatting/compilation/clippy
  and eight byte-identical `bench --dump` checks; final full-suite gate and
  documentation at the end.
- Left over: terminal processes/shells remain owned by `App` with
  `PtyTab.owner`/`MissingShell.owner` still storing pane placement, and
  `pending_shells` is a pane-keyed window restore plan; explicit tab strips and
  TabIds are still absent. Both are documented below for L4.1c.2/L4.1d.
- Binary size: `gevh.exe` 2,664,960 → 2,664,960 (unchanged); `bench.exe`
  1,590,784 → 1,590,272 (−512, −0.03%); `inspect.exe` 495,104 → 495,104
  (unchanged).

## Deliverable details

### Before/after field ownership map

All 58 fields of `App` at baseline `4f4beca` are accounted for below. `App`
gained the new `pub(crate) win: WindowState` coordinator field.

| Before (`App` at `4f4beca`) | After | Classification |
|---|---|---|
| `ws` | `App.ws: Workspace` | Session resources and lifecycle (unchanged from L4.1a) |
| `next_scan`, `discovery_error` | `App` | Workspace discovery coordination; not window-local |
| `layout` | `WindowState.layout` | BSP layout and focus |
| `kinds` | `WindowState.kinds` | Panel kinds / active tab per pane |
| `session_tabs`, `closed_tabs` | `WindowState.session_tabs`, `closed_tabs` | Existing tab collections and active-tab state |
| `zoom` | `WindowState.zoom` | Panel zoom |
| `views`, `view_ids` | `WindowState.views`, `view_ids` | SessionView registry and view mappings |
| `session_focus` | `WindowState.session_focus` | Session interaction focus |
| `details`, `answers` | `WindowState.details`, `answers` | Detail and Answer inspection state |
| `pending_shells` | `WindowState.pending_shells` | Pending layout restoration state |
| `window_rows` | `WindowState.window_rows` | Stored wall window dimension |
| `ascii_playback`, `reveal_rate` | `WindowState.ascii_playback`, `reveal_rate` | Other genuinely window-local Detail render presentation |
| `shells`, `next_shell_id`, `missing_shells` | `App` | Terminal processes/IDs/placeholders; ownership stays temporarily on `App` until L4.1d (documented coupling) |
| `mode`, `glyphs`, `animate`, `theme`, `session_colors`, `brick_weight`, `show_top_bar`, `show_timeline`, `show_bottom_bar`, `show_shortcut_hints`, `shortcuts`, `layout_presets`, `system_metrics`, `osc8` | `App` | Shared preferences and process configuration; not window-local, persistence unchanged |
| `timeline_drag`, `playback_frame` | `App` | Transient playback gesture and frame deadline |
| `drag`, `context_drag`, `detail_scroll_drag`, `child_drag`, `shell_scroll_drag` | `App` | Transient input gestures |
| `hits` | `App` | Transient hit rectangles from the last draw |
| `selection`, `copy_selection` | `App` | Transient text selection and deferred clipboard flag |
| `bottom_values`, `bottom_menu`, `layout_menu`, `layout_name`, `settings_open`, `tab_menu`, `shell_menu`, `custom_shell`, `settings_page`, `prompt` | `App` | Transient menus, dialogs and Request prompt |
| `quit`, `confirm_quit`, `last_tick`, `spinner_phase` | `App` | Transient event-loop coordination and frame scheduling |

Boundary decisions: shared preferences were left on `App` as workspace-wide
configuration rather than moved into `Workspace` or `WindowState`, and
preference saving/loading through `main`, `appearance.conf`, `shortcuts.conf`
and `layout.conf` is untouched. `ascii_playback` and `reveal_rate` are not
persisted and only shape one window's Detail rendering, so they join
`WindowState`; `timeline_drag`/`playback_frame` describe an input gesture and a
frame deadline and stay transient on `App`.

### WindowState structure and responsibilities

`src/app/window.rs` (child module of `app`, `pub(crate) use window::WindowState`
in `app.rs`):

- `WindowState` is a concrete struct with `pub(crate)` fields except
  `pending_shells` (`pub(super)`, matching `PendingTabs` visibility):
  `layout: bsp::Layout`, `kinds: HashMap<PaneId, pane::Kind>`,
  `session_tabs: HashMap<PaneId, Vec<usize>>`,
  `closed_tabs: HashSet<(PaneId, pane::Kind)>`, `zoom: Option<PaneId>`,
  `views: Views`, `view_ids: HashMap<(PaneId, Option<usize>), SessionViewId>`,
  `session_focus: Option<SessionViewId>`, `details: HashMap<PaneId, DetailView>`,
  `answers: HashMap<PaneId, TextViewport>`,
  `pending_shells: HashMap<PaneId, PendingTabs>`, `window_rows: u16`,
  `ascii_playback: bool`, `reveal_rate: u32`.
- `WindowState::new()` carries the previous defaults: pane 0 `Kind::Wall` layout,
  5 wall rows, empty tabs/views/details/answers/pending restore, zero focus and
  zoom, and env-driven `GEVH_ASCII`/`GEVH_REVEAL_CPS` values. No other
  initialization path changed; `App::with_source` holds `win: WindowState::new()`.
- Responsibilities: everything one window decides about showing workspace
  resources — BSP geometry/focus, panel kinds and tab collections, zoom,
  SessionView registry and pane/tab mappings, interaction focus, per-pane
  Detail/Answer inspection, pending terminal restore plan, wall window height
  and Detail render knobs. Coordinator operations stay on `App` where they need
  both owners (`sync_session_views`, `sync_session`, replacement rebinds,
  layout restore/replace, input routing).
- Ownership audit: `WindowState` contains no `SessionRecord`/`SessionSource`,
  `Session` snapshot, `Reader`, `Playback` or `Projection` field and no method
  reads one; it references sessions only through `SessionView.session:
  SessionId` and qualified `DetailTarget`s inside `DetailView`/`TextViewport`.
  Session data, readers, playback engines, demo clocks, installed snapshots and
  projections remain owned by `Workspace`/`SessionRecord` (`src/app/workspace.rs`).
  No authoritative state is duplicated: the fields moved once and all
  `App`/UI/test callers read them through `App.win`; `Workspace` has no copy of
  layout/tab/view/Detail state and `WindowState` has no copy of session data.

### Caller migrations

- `src/app.rs`: `App` struct and `with_source` construction now hold `ws` and
  `win`; `view_id`, `default_view_id`, `sync_session_views`, `slots`,
  `refresh_view_geometry`, `refresh_layout`, `toggle_wall_in`, `sync_session`,
  `remember_wall_anchor`/`restore_wall_anchor`, `restart_session`, `submit_prompt`
  and presentation helpers read/write `self.win.*` while session resolution still
  goes through `self.ws`/`self.view_record`.
- `src/app/{detail,input_key,input_mouse,managed,panes,persist,playback,tabs,terminals}.rs`:
  every moved-state access qualified with `win.`; method signatures, dispatch,
  geometry rules and session resolution unchanged. `panes.rs` gained the two
  narrow headless-bench methods (`focused_pane`, `split_focused_layout`).
- `src/ui.rs`: rendering and inline UI tests read moved state through
  `app.win.*`; pixel output unchanged (all eight dumps byte-identical).
- `src/bin/bench.rs`: direct `app.layout` access replaced by
  `App::focused_pane()` / `App::split_focused_layout(dir, 0.55)`; dump fixtures
  identical.
- `src/app/*_tests.rs`, `src/app/test_support.rs`, `src/context/tests.rs`,
  `src/selection.rs` test fixture: only field paths changed to `win.*`; test
  names and expectations preserved (300 names before, 302 after adding two).
- `src/bsp.rs`: removed the now-unreachable `Layout::ratio_of_focused` helper
  (no callers in the tree; its public reachability disappeared with the
  `App.layout` field).
- `src/app/workspace.rs`, `src/session_view.rs` comments now name `WindowState`
  and `SessionRecord` boundaries accurately.

### Public API changes

- Unavoidable ownership moves: public fields `App.layout`, `App.kinds` and
  `App.window_rows` are removed; the values live in crate-private
  `WindowState` reached via `pub(crate) App.win`. No in-repo or CLI consumer used
  `App.kinds`/`App.window_rows`; `src/bin/bench.rs` was the only consumer of
  `App.layout`.
- Added narrow public methods `App::focused_pane(&self) -> PaneId` and
  `App::split_focused_layout(&mut self, Dir, f32) -> Option<PaneId>` for the
  headless bench fixture build, replacing that direct field access.
- Removed `bsp::Layout::ratio_of_focused` (dead after `App.layout` stopped being
  public/api-reachable).
- Everything else public (`App::kind`, `kind_in`, `set_kind_in`,
  `set_detail_scroll`, `PaneKind`, `Dir`, `Size`, `Glyphs`, `Mode`, preference
  formats and CLI flags) is unchanged. No public visibility was widened;
  `WindowState` and `App.win` are crate-visible only.

### Remaining Workspace-to-window coupling

- `Workspace` (`src/app/workspace.rs`) contains no `PaneId`, tab, `SessionViewId`
  or window reference. It owns only session records and their sources,
  projections, readers/playback/demo clocks. Its one reference toward terminals
  is the `ShellId` association on `LiveBinding.shell` (workspace identity, no
  pane/window placement).
- `App` coordinator methods join both owners: `sync_session_views` binds new
  window views to `ws.current_id()`; `sync_session` rebuilds the record's
  projection and reindexes bound views; `managed::register` and test snapshot
  installation reset/rebind window views and qualified Detail/Answer state
  around `ws.install`; `replace_layout` clears window presentation and views
  without touching session records. These are operations, not stored
  back-references.
- Terminal placement coupling (deliberately retained until L4.1c.2/L4.1d):
  - `App.shells: BTreeMap<ShellId, PtyTab>`, `next_shell_id` and `missing_shells`
    remain on `App`, not in `Workspace`; `PtyTab.owner: Option<PaneId>`
    (`src/pty.rs`) and `MissingShell.owner: Option<PaneId>`
    (`src/app/terminals.rs`) store window-scoped pane placement on the terminal
    resource.
  - Window-side tab/placement logic reads or mutates that owner:
    `terminal_owner`, `pane_terminals`, `tab_is_open`, `remove_unused_shell`,
    `close_focused_pane`, `split_focused`, `replace_layout`
    (`shells.retain(|_, shell| shell.owner.is_none())`) and
    `open_restored_terminals`.
  - `WindowState.pending_shells` is a pane-keyed restore plan;
    `open_restored_terminals` turns it into `App.shells` entries and calls
    `set_kind_in`, while layout persistence writes terminal tokens from
    `App.shells`.
  - Discovery throttle/error (`next_scan`, `discovery_error`) and per-terminal
    recording roots/seen paths remain `App`/`PtyTab` state; discovery policy is
    untouched.
- Shared preferences (`layout_presets`, appearance, shortcuts, etc.) remain on
  `App` and layout persistence still writes/reads the same `layout.conf`; only
  layout state itself moved into `WindowState`.

### Prerequisites for explicit tab representation in L4.1c.2

- All window tab state is now one owner (`WindowState`): `layout`, `kinds`,
  `session_tabs`, `closed_tabs`, `pending_shells`, `views`, `view_ids`,
  `session_focus`, `zoom`. A `TabStrip`/`TabId` replacement is localized to
  `window.rs` plus the `App` methods in `tabs.rs`, `persist.rs`, `panes.rs`,
  `input_key.rs`, `input_mouse.rs` and `ui.rs`.
- Current tab representation is still derived and ordinal-based:
  `pane::Kind::{Wall, SessionTab(usize), Detail, Answer, System, Shell(ShellId)}`;
  `SessionTab(usize)` is a per-pane ordinal reused after close; `kinds` holds
  the active/configured kind per pane; `session_tabs` holds extra Session
  ordinals; `closed_tabs` hides closed default tabs; open strip order is derived
  by `open_tabs`/`pane_tab_slots` (Wall, extra Session tabs, Detail, Answer,
  System, owned terminals); `view_ids` is keyed by `(PaneId, Option<usize>)`.
  L4.1c.2 must introduce stable tab identities/order/active index while
  preserving one view per open Session tab, SessionId binding, `set_kind_in`
  open/close semantics and `sync_session_views` lifetime rules.
- Persistence prerequisites: `layout.conf` currently stores tree/focus plus
  six-field pane lines (`id|active|extra-session|hidden|tabs|index`) parsed by
  `TabSlot`/`parse_pane_tabs`/`parse_tab_strip` (4-field legacy lines accepted
  and upgraded on save), and `PendingTabs` restores terminal slots by position
  with an active index, using a `Kind::Detail` placeholder until
  `open_restored_terminals` binds the shell. An explicit strip needs a persisted
  format that preserves compatibility and the "restore never spawns processes
  by itself" rule; `layout_presets` are shared `App` preferences applied to the
  window.
- Terminal prerequisites (do not pull L4.1d work early): `PtyTab.owner:
  Option<PaneId>`, `MissingShell.owner`, pane-owned release on close/replace and
  `pending_shells` placement must keep terminal ownership/lifecycle unchanged in
  L4.1c.2; a `TabKind::Shell(ShellId)` tab should reference workspace terminals
  without moving detachment/parking/recovery or changing process lifetime.
- Input/rendering prerequisites: `ui.rs` records `hits.tabs` as
  `(pane::Kind, PaneId, Rect)` and the tab menu/cycling routes through
  `set_kind_in`, `kind_in`, `tab_is_open`, `open_tabs` and `cycle_tab`;
  L4.1c.2 must migrate these together with the tab model while preserving
  keyboard/mouse routing and the public `PaneKind` re-export surface (or
  explicitly version that API). Detail/Answer and per-view inspection stay
  keyed by pane/view identity and must not acquire session resources.

### Verification evidence

- Baseline `4f4beca` in `tasks/l4-1c1-baseline/`: `cargo test --all-targets`
  exit 0 (lib 290 passed / 0 failed / 10 ignored, main 4 passed,
  `duration_terminal` 1 passed); inventory 300 names; clippy/fmt clean; release
  sizes `gevh.exe` 2,664,960, `bench.exe` 1,590,784, `inspect.exe` 495,104;
  eight `bench --dump` SHA-256 hashes in `dump-baseline.sha256`.
- Intermediate gate (`tasks/l4-1c1-baseline/check3.log`,
  `clippy-cp1b.log`, `build-cp1.log`, `test-cp1.log`): `cargo check
  --all-targets` clean, clippy `-D warnings` exit 0, lib suite 290 passed / 10
  ignored before the new tests, `window_state_tests` 2 passed, eight dumps
  byte-identical, sizes after checkpoint `gevh.exe` 2,664,960, `bench.exe`
  1,590,272, `inspect.exe` 495,104.
- Final gate (`tasks/l4-1c1-final/`):
  - `cargo test --all-targets` exit 0 — lib `292 passed; 0 failed; 10 ignored`,
    main `4 passed`, `duration_terminal` `1 passed`, bench/inspect 0 tests.
  - `cargo clippy --all-targets -- -D warnings` exit 0.
  - `cargo fmt -- --check` exit 0.
  - `cargo build --release` exit 0; sizes as recorded above.
  - Eight `bench --dump` outputs byte-identical to `4f4beca`
    (`dump-final.sha256` matches baseline hashes exactly: defaults, large,
    emoji, select5, scroll9, split-h, split-v-detail, stress).
  - Test inventory 300 → 302 names: only
    `app::window_state_tests::window_state_owns_presentation_not_session_resources`
    and
    `app::window_state_tests::window_state_reset_leaves_a_live_reader_owned_by_the_record`
    added; no names renamed or removed.
  - `WindowState` ownership audit: struct fields and methods contain no
    `SessionRecord`, `SessionSource`, snapshot, `Reader`, `Playback` or
    `Projection`; only `SessionView`/`DetailTarget` carry session references.
- Source footprint: 59 → 61 `.rs` files and 31,315 → 31,555 lines; `app.rs`
  1,661 → 1,644 lines; new `window.rs` 88 and `window_state_tests.rs` 69;
  `bsp.rs` 732 → 706; binary sizes above.

### Deviations and unresolved decisions

- Shared preferences stay on `App` (not moved to `Workspace`) because this
  round's Workspace scope is session resources/lifecycle and preference
  persistence must remain unchanged; distinction is documented in the map and
  this record.
- `ascii_playback`/`reveal_rate` were moved to `WindowState` as window-local
  render presentation; `timeline_drag`/`playback_frame` remain transient on
  `App` as gesture/frame scheduling.
- `bsp::Layout::ratio_of_focused` was removed as dead code exposed by removing
  the public `App.layout` field.
- Terminal placement coupling is intentionally unresolved until L4.1c.2/L4.1d
  and documented above; no terminal lifecycle or tab representation behavior
  changed.

## Original prompt (verbatim)

# L4.1c.1 — Explicit WindowState Ownership

Continue from the completed L4.1b revision on `l4-1a-session-ownership`.

Record the exact starting commit.

Read the L4.1a and L4.1b task records, MAP.md, PLAN.md and the relevant Workspace/WindowState sections of Hana's and Ether's design reports.

## Objective

Separate window-local presentation ownership from workspace resource ownership.

This round is an ownership extraction, not a tab representation redesign or terminal lifecycle change.

## Target structure

App becomes the coordinator of:

- Workspace: session resources and their lifecycle.
- WindowState: layout and presentation state.
- Transient application coordination where appropriate.

Everything continues running in one process with one window.

## WindowState responsibilities

Audit and relocate applicable fields:

- BSP layout.
- Panel kinds.
- Existing tab collections and active-tab state.
- SessionView registry and view mappings.
- Detail and Answer inspection state.
- Session interaction focus.
- Panel zoom.
- Window dimensions.
- Pending layout restoration state.
- Other genuinely window-local presentation state.

Classify input, gestures, hit rectangles, menus and frame scheduling explicitly. Move them only where doing so establishes a coherent ownership boundary.

Do not move session snapshots, readers, playback engines or projections into WindowState.

Shared preferences and window-specific display state must be distinguished. Do not change preference persistence behavior.

## Constraints

- Preserve current tab representation.
- Preserve current terminal ownership and lifecycle temporarily.
- Preserve SessionId and DetailTarget resolution.
- Preserve independent Session views.
- Preserve existing keyboard and mouse routing.
- Preserve layout persistence and restoration.
- Preserve panel zoom.
- Preserve all existing visible behavior.
- Do not duplicate authoritative state.
- Avoid unnecessary public visibility widening.
- Do not introduce architectural abstractions beyond the concrete ownership boundary.

WindowState must not become a second owner of session resources.

The existing terminal placement coupling may remain until L4.1c.2 and L4.1d. Document it explicitly rather than attempting to resolve it during this round.

## Out of scope

- Explicit TabStrip and TabId.
- Terminal parking, detachment or recovery.
- Session retention and picker.
- Discovery redesign.
- Concurrent session ingestion.
- Multi-window synchronization.
- Background server and IPC.
- Native gev integration.
- Terminal recording or workspace context access.

## Verification

Capture the starting baseline.

Use compilation, formatting and focused tests during intermediate changes.

At the final checkpoint:

- Run cargo test --all-targets.
- Run strict all-target Clippy.
- Run cargo fmt -- --check.
- Build release binaries.
- Compare all eight established benchmark dumps.
- Verify test inventory preservation.
- Record binary size changes.

Add focused ownership tests only where existing coverage does not establish the new boundary.

Audit WindowState to confirm it owns no session reader, snapshot, playback engine or projection.

Do not repeatedly run the complete suite without a specific need.

## Deliverables

Produce:

- Before/after field ownership map.
- WindowState structure and responsibilities.
- Remaining Workspace-to-window coupling.
- Caller migrations.
- Public API changes, if unavoidable.
- Verification evidence.
- Prerequisites for explicit tab representation in L4.1c.2.

Update MAP.md, PLAN.md and the task record.

Commit coherent checkpoints and push the branch.

Stop at awaiting evaluation.

Do not merge into main or begin L4.1c.2.

## Checklist

- [x] Baseline captured: commit, release sizes, test inventory, eight benchmark dumps and hashes.
  - Where: `tasks/l4-1c1-baseline/` (`commit.txt`, `sizes.txt`, `test-inventory.txt`, `dump-*.txt`, `dump-baseline.sha256`).
  - Evidence: `4f4beca`; 300 names; sizes 2,664,960 / 1,590,784 / 495,104; eight hashes recorded.
- [x] `WindowState` owns the window-local layout/presentation/inspection fields; field audit classifies every `App` field.
  - Where: `src/app/window.rs`; `App { ws, win, ... }` in `src/app.rs`; before/after map above.
  - Evidence: 14 fields moved; all 58 baseline fields classified; `cargo check --all-targets` clean.
- [x] Callers migrated (App modules, `ui.rs`, tests, bench); no duplicate authoritative state; no unnecessary visibility widening.
  - Where: `src/app*.rs`, `src/ui.rs`, `src/bin/bench.rs`, `/tests` fixtures; `pending_shells` `pub(super)`.
  - Evidence: all legacy `App.<moved field>` accesses eliminated (grep); `bench` public surface narrowed to two methods; full suite passes.
- [x] WindowState owns no session snapshot, reader, playback engine or projection (audit + focused test).
  - Where: field audit `tasks/l4-1c1-final/window-audit.txt`; `src/app/window_state_tests.rs`.
  - Evidence: two ownership tests pass; window fields contain no session resource type; only `SessionId`/`DetailTarget` references.
- [x] Shared preferences versus window-specific display state distinguished; preference persistence unchanged.
  - Where: `App` shared-preference fields and `WindowState.ascii_playback`/`reveal_rate`; `persist.rs`/`main.rs` untouched formats.
  - Evidence: eight dumps identical; layout/preset/appearance tests pass; no persistence file format changed.
- [x] Remaining Workspace-to-window coupling documented, including terminal placement coupling deferred to L4.1c.2/L4.1d.
  - Where: "Remaining Workspace-to-window coupling" above; `MAP.md` Window ownership contract.
  - Evidence: `Workspace` has no window types; `PtyTab.owner`/`MissingShell.owner`/`pending_shells` coupling recorded.
- [x] Final gate: test --all-targets, strict clippy, fmt --check, release build, eight dumps identical, inventory preserved, size changes recorded.
  - Where: `tasks/l4-1c1-final/` (`test.log`, `clippy.log`, `fmt.log`, `build.log`, `sizes.txt`, `dump-final.sha256`, `test-inventory.txt`).
  - Evidence: all exit 0; lib 292 passed / 10 ignored, main 4, integration 1; eight hashes identical; inventory 300 → 302 with only two added; sizes −0/−512/−0.
- [x] MAP.md, PLAN.md and this record updated with all deliverables including L4.1c.2 prerequisites.
  - Where: `MAP.md`, `PLAN.md`, this record.
  - Evidence: ownership map, WindowState structure, migrations, coupling, API changes, L4.1c.2 prerequisites, verification evidence included.
- [x] Branch committed and pushed; awaiting evaluation; no L4.1c.2 work.
  - Where: branch `l4-1a-session-ownership`, functional commit `8f7fce6` plus documentation/verification commit.
  - Evidence: pushed to `origin/l4-1a-session-ownership`; no merge to main and no L4.1c.2 work.

## Log

### Checkpoint 1 — WindowState extraction and caller migration

Created `src/app/window.rs` with `pub(crate) struct WindowState` owning the 14
window-local fields: `layout`, `kinds`, `session_tabs`, `closed_tabs`, `zoom`,
`views`, `view_ids`, `session_focus`, `details`, `answers`, `pending_shells`,
`window_rows`, `ascii_playback`, `reveal_rate`. `App` now holds `pub(crate) ws:
Workspace` and `pub(crate) win: WindowState` plus shared preferences, temporary
terminal ownership, discovery coordination and transient input/frame state.
Every `App` field access to the moved state in `src/app.rs`, `src/app/*.rs`,
`src/ui.rs` and the test modules was migrated to `win.*`; `pending_shells` stays
`pub(super)` so the restore plan's `PendingTabs` type does not widen.
`WindowState::new()` initializes the same defaults (pane 0 wall, 5 wall rows,
env-driven `GEVH_ASCII`/`GEVH_REVEAL_CPS`), so construction is unchanged.

Public API change (reported): the public fields `App.layout`, `App.kinds` and
`App.window_rows` are gone with the ownership move; the headless bench's direct
layout access is replaced by two narrow public methods on `App`,
`focused_pane()` and `split_focused_layout(dir, ratio)`. Only
`src/bin/bench.rs` needed them. Removing public reachability exposed one dead
`bsp::Layout` method (`ratio_of_focused`, no callers in the tree), which is
removed so strict clippy stays clean. `src/selection.rs`'s test fixture follows
`App::new().win.layout`.

Focused ownership tests added in `src/app/window_state_tests.rs` (2):
replacing the whole `WindowState` with a fresh one over a recording leaves the
same session id, snapshot pointer, playback engine pointer and projection
intact, and fresh views rebind to that session; resetting window state over a
live session leaves its reader and lifecycle owned by the record and scheduled
by `next_wakeup`.

Gate: `cargo check --all-targets` clean, `cargo fmt` applied, `cargo clippy
--all-targets -- -D warnings` exit 0, `cargo test --lib window_state_tests` 2
passed, full lib suite before the new tests 290 passed / 0 failed / 10 ignored,
`cargo build --release` exit 0, eight `bench --dump` configurations
byte-identical to the baseline, sizes `gevh.exe` 2,664,960 (unchanged),
`bench.exe` 1,590,272 (−512), `inspect.exe` 495,104 (unchanged).

### Baseline

`4f4beca` (before any edit), `tasks/l4-1c1-baseline/`: `cargo test --all-targets`
exit 0 (lib 290 passed / 0 failed / 10 ignored, main 4 passed,
`duration_terminal` 1 passed); `cargo test --lib -- --list` 300 names;
clippy `-D warnings` and fmt clean; `cargo build --release` sizes
`gevh.exe` 2,664,960, `bench.exe` 1,590,784, `inspect.exe` 495,104; eight
`bench --dump` outputs saved with SHA-256 in `dump-baseline.sha256`,
byte-identical to the L4.1b final manifest.

### Checkpoint 2 — integrated verification and documentation

Final gate (`tasks/l4-1c1-final/`): `cargo test --all-targets` exit 0 (lib 292
passed / 0 failed / 10 ignored, main 4 passed, `duration_terminal` 1 passed,
bench/inspect 0 tests); `cargo clippy --all-targets -- -D warnings` exit 0;
`cargo fmt -- --check` exit 0; `cargo build --release` exit 0; sizes
`gevh.exe` 2,664,960 (unchanged), `bench.exe` 1,590,272 (−512),
`inspect.exe` 495,104 (unchanged); all eight `bench --dump` SHA-256 hashes
identical to `4f4beca`; test inventory 300 → 302 names with only the two
`app::window_state_tests` tests added, none renamed/removed. Updated `MAP.md`
(intro, app/window map, Window ownership contract, footprint, test list),
`PLAN.md` (L4.1c.1 entry and this task), and this record (report, ownership
map, WindowState structure, coupling, caller migrations, public API changes,
L4.1c.2 prerequisites, verification evidence, checklist). Stopped before
L4.1c.2 and without merging `main`.
