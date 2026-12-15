# refactor/workspace-terminal-ownership

- Agent: Coder S
- Started: 2026-12-15T14:56:48+08:00
- Completed: 2026-12-15T15:27:31+08:00

Baseline: `2ad517946b3e1ccbf0b708a601e449d411c60775` (L4.1c.2 documentation tip, branch `l4-1a-session-ownership`). Source tree is unchanged from the verified `tasks/l4-1c2-final/` baseline: test inventory 315 names, release sizes `gevh.exe` 2,659,840, `bench.exe` 1,596,416, `inspect.exe` 501,760, eight `bench --dump` SHA-256 hashes, lib `305 passed / 0 failed / 10 ignored`.

## Report

- Outcome: done, awaiting evaluation. L4.1d.1 workspace terminal ownership is
  implemented and verified; `main` is not merged and L4.1d.2 is not started.
- What changed: `shells`, `next_shell_id` (now `Workspace::allocate_shell_id`)
  and `missing_shells` moved from `App` into `Workspace`; `MissingShell` moved
  there without a pane field. `PtyTab.owner` and `MissingShell.owner` are
  removed and explicit `TabKind::Shell(ShellId)` tabs in `WindowState.tabs` are
  the sole terminal placement authority. `pending_shells` stays window-local.
  Creation, input, rendering, polling, cleanup and persistence callers now read
  workspace terminal resources. Implicit mirroring is rejected by
  `App::shell_placed_elsewhere` / the `add_shell_tab` debug assertion, and
  `open_tab_for_kind` refuses to place another pane's private shell. The
  test-only explicit-attachment model is now an explicit workspace sharing set
  (ShellId only, no pane identity) rather than an ownerless terminal.
- How: added workspace terminal storage and methods, migrated `App`/`app/*`,
  `ui.rs`, `main.rs` and tests, replaced every owner check with strip membership
  plus the shared set, added four focused ownership/placement regressions, then
  ran the full gate: all-target tests, strict all-target Clippy, `cargo fmt --
  --check`, release build, eight byte-identical `bench --dump` comparisons,
  test-inventory and size measurements.
- Left over: none changing existing behavior. Detachment, reattachment, recovery
  menus and terminal recording were not implemented (pane close and layout
  replacement still terminate pane-owned shells exactly as before). Remaining
  couplings by design: `pending_shells` is a window-local `ShellId` → executable
  restore plan; the test-only shared terminal set is workspace lifecycle state,
  not placement; `App` keeps ShellId-keyed transient drag/selection state and
  the public `has_terminals()` polling query; `SessionSource::Live.shell`
  remains the session-to-terminal association. No unrelated maintenance was
  investigated.
- Binary size: `gevh.exe` 2,659,840 → 2,678,784 (+18,944, +0.71%);
  `bench.exe` 1,596,416 → 1,603,584 (+7,168, +0.45%); `inspect.exe` 501,760 →
  501,760 (unchanged). Before/after commands: `cargo build --release` at
  `2ad5179` (source identical to `tasks/l4-1c2-final/`) and the final worktree;
  measurements in `tasks/l4-1d1-final/sizes.txt`.

## Requirements

- [x] Move `shells`, `next_shell_id` and `missing_shells` into `Workspace`; workspace terminal resources carry no window-local identities.
  - Where: `src/app/workspace.rs` (`Workspace::{shells, missing_shells, next_shell_id, shared}`, `allocate_shell_id`, `insert_shell_process`, `record_missing_shell`, `remove_terminal`, `MissingShell`); `src/app.rs` fields removed.
  - Evidence: `cargo test --lib app::workspace_tests::workspace_owns_terminals_without_window_identities` (direct `Workspace::new()` allocation/record/remove and monotonic IDs); `app::window_state_tests::window_state_replacement_leaves_terminals_and_next_shell_ids_in_the_workspace` (terminal process survives `app.win = WindowState::new()`, no implicit placement, next ID continues); `tasks/l4-1d1-final/ownership-audit.txt` (no `PaneId`/`TabId`/`SessionViewId` in `workspace.rs`).
- [x] Remove `PtyTab.owner` and `MissingShell.owner`; explicit `TabKind::Shell(ShellId)` strip references are the sole terminal placement authority.
  - Where: `src/pty.rs` (field and initializer removed); `src/app/workspace.rs` (`MissingShell`); `src/app/terminals.rs` (`shell_placed_elsewhere`, `add_shell_tab`, `pane_terminals`, `serialized_strip` callers); `src/app/panes.rs` (`close_focused_pane` from strip membership); `src/app/persist.rs` (`serialized_strip`, `replace_layout`).
  - Evidence: audit shows no `.owner` field access under `src/` or `tests/`; `cargo test --lib app::tab_strip_tests::terminal_tabs_reference_shells_and_occupy_one_strip`, `app::tab_strip_tests::every_terminal_tab_resolves_its_own_shell_without_mirroring`; existing `layout_tests`/`shell_identity_tests` placement expectations updated to strip assertions and passing.
- [x] Keep `pending_shells` terminal restoration window-local; preserve parse/validate-before-spawn and monotonic `ShellId` allocation.
  - Where: `src/app/window.rs` (`pending_shells` unchanged field); `src/app/terminals.rs` (`reserve_shell_id`, `open_restored_terminals`, `terminal_shell`, `terminal_title`); `src/app/persist.rs` (`restore_layout` reserves via `Workspace::allocate_shell_id`); `src/app/workspace.rs` (`allocate_shell_id`).
  - Evidence: `app::layout_tests::restored_terminal_tabs_reserve_unique_shell_ids_before_spawning` (unique reserved IDs, pending executable mapping, no process before `open_restored_terminals`, correct shell per tab after spawn); existing `layout_tests` invalid-restore and legacy-layout tests pass; full suite green.
- [x] Migrate terminal creation, input, rendering, polling, cleanup and persistence callers to workspace ownership.
  - Where: `src/app.rs` (`pump_shells`, `handle_paste`, struct fields), `src/app/terminals.rs`, `src/app/panes.rs`, `src/app/managed.rs`, `src/app/input_mouse.rs`, `src/app/tabs.rs`, `src/app/persist.rs`, `src/ui.rs` (`app.ws.shells`), `src/main.rs` (`has_terminals()`), `tests` modules.
  - Evidence: `cargo check --all-targets`, `cargo test --all-targets` exit 0 (lib 309 passed / 0 failed / 10 ignored; main 4; duration_terminal 1); strict Clippy and fmt exit 0; `rg 'app\.shells|PtyTab\.owner|MissingShell\.owner' src tests` no matches in production/test fields.
- [x] Preserve terminal behavior: new tabs spawn independent shells, closing tabs terminates shells, pane close/layout replacement retain termination behavior, persistence stays backward compatible, invalid restores leave resources untouched, managed monitoring/termination semantics unchanged, keyboard/mouse routing unchanged.
  - Where: `src/app/terminals.rs`, `src/app/panes.rs` (`close_focused_pane`), `src/app/persist.rs` (`replace_layout`, `serialized_strip`, `restore_layout`), `src/app/managed.rs`, `src/app/input_mouse.rs`, `src/ui.rs`.
  - Evidence: existing lifecycle suites `app::shell_identity_tests` (six tests), `app::layout_tests` (legacy 4/6-field, presets, MissingShell, rejected replacement), `app::close_tests`, `app::managed` (`sequential_and_disconnected`, `growing_pty`), `app::viewport_tests` (pty resize/zoom/scroll), `app::context::tests` pass in final all-target run; all eight `bench --dump` hashes identical to `tasks/l4-1c2-final/dump-final.sha256`.
- [x] Prevent implicit terminal sharing; no duplicate placement or placement mirrors.
  - Where: `src/app/terminals.rs` (`shell_placed_elsewhere`, `add_shell_tab` debug assertion, `insert_shell`, `insert_detached_shell` explicit shared set); `src/app/tabs.rs` (`open_tab_for_kind` refuses another pane's private shell); `src/app/panes.rs`/`persist.rs`/`terminals.rs` strip-membership cleanup.
  - Evidence: `app::tab_strip_tests::every_terminal_tab_resolves_its_own_shell_without_mirroring` (one placement per shell, `set_kind_in` on another pane cannot mirror); `app::tab_strip_tests::terminal_tabs_reference_shells_and_occupy_one_strip` (unique strip count, closing one shell leaves the other); `shell_identity_tests` shared attachment tests still pass; audit no owner mirrors.
- [x] Add focused ownership and placement tests; preserve existing lifecycle test expectations.
  - Where: `src/app/workspace_tests.rs` (`workspace_owns_terminals_without_window_identities`); `src/app/window_state_tests.rs` (`window_state_replacement_leaves_terminals_and_next_shell_ids_in_the_workspace`); `src/app/tab_strip_tests.rs` (`every_terminal_tab_resolves_its_own_shell_without_mirroring`, renamed `terminal_tabs_reference_shells_and_occupy_one_strip`); `src/app/layout_tests.rs` (`restored_terminal_tabs_reserve_unique_shell_ids_before_spawning`).
  - Evidence: final lib inventory 315 → 319 names (4 added; 1 ownership-named tab test renamed to strip terminology; none deleted); existing lifecycle test bodies only migrated from removed `.owner` assertions to explicit strip assertions or workspace access.
- [x] Final gate: `cargo test --all-targets`, strict Clippy, `cargo fmt -- --check`, release build, eight byte-identical `bench --dump` comparisons, test inventory and binary sizes.
  - Where: `tasks/l4-1d1-final/{test.log,clippy.log,fmt.log,build.log,dump-final.sha256,sizes.txt,test-inventory.txt,ownership-audit.txt}`.
  - Evidence: test exit 0 — lib `309 passed; 0 failed; 10 ignored`, main `4 passed`, `duration_terminal` `1 passed`, bench/inspect `0`; clippy exit 0; fmt exit 0; release build exit 0; eight dump manifests byte-identical to `tasks/l4-1c2-final/dump-final.sha256` (diff empty); inventory 315 → 319; sizes recorded above (+18,944 / +7,168 / 0 bytes).
- [x] Update MAP.md, PLAN.md and task record; commit and push; stop at awaiting evaluation.
  - Where: `MAP.md` (verified checkpoint, App/terminals/workspace/window/shell-ownership contracts and L4.1d.1 footprint), `PLAN.md` (L4.1d.1 line), this record.
  - Evidence: implementation/docs commit `a640852` on `l4-1a-session-ownership` pushed to `origin` (`2ad5179..a640852`) plus this status update commit; working tree clean; no merge to `main`; L4.1d.2 not started.

## Deliverable details

### Ownership changes

- `Workspace` (`src/app/workspace.rs`) now owns terminal processes in
  `shells: BTreeMap<ShellId, PtyTab>`, failure placeholders in
  `missing_shells: BTreeMap<ShellId, MissingShell>`, a private monotonic
  `next_shell_id` allocator exposed through `allocate_shell_id()`, and a private
  test-only explicit-sharing `BTreeSet<ShellId>`. Terminal methods:
  `insert_shell_process(id, tab)`, `record_missing_shell(id, path, error)`,
  `missing_shell(id)`, `mark_shared_shell` (test only), `is_shared`,
  `shared_shells`, `retain_shared_shells`, `remove_terminal`. No terminal entry
  in `workspace.rs` carries a `PaneId`, `TabId`, `SessionId` or
  `SessionViewId`; `workspace_tests` proves a `Workspace` alone allocates
  monotonic `ShellId`s and records/removes missing shells without any window.
- `WindowState` owns terminal presentation: `TabKind::Shell(ShellId)` tabs in
  the explicit strips and the window-local `pending_shells: HashMap<ShellId,
  Option<PathBuf>>` restore plan. `insert_shell(tab, pane)` takes the placing
  pane and adds exactly one tab to that pane's strip; no placement is stored on
  the terminal or in the workspace.
- `App` dropped all three terminal ownership fields (`shells`,
  `next_shell_id`, `missing_shells`) and keeps only workspace/window
  coordination, discovery state, shared preferences and transient input state
  (including ShellId-keyed drag/selection state).

### Removed placement fields and authority rules

- `PtyTab.owner: Option<PaneId>` and `MissingShell.owner: Option<PaneId>` are
  removed (`src/pty.rs`, `src/app/workspace.rs`); no `.owner` field access
  remains under `src/` or `tests/`.
- Placement authority is only the explicit `TabKind::Shell(ShellId)` tab in
  `WindowState.tabs`. `App::shell_placed_elsewhere` scans strips;
  `add_shell_tab` debug-asserts a non-shared shell is not already in another
  pane's strip; `open_tab_for_kind` refuses to add another pane's private
  shell; `close_focused_pane`, `close_focused_tab`, `replace_layout`,
  `serialized_strip` and `pane_terminals` derive membership from strips.
- Explicit attachment (test-only) is a workspace sharing set, not an owner:
  `insert_detached_shell` marks the shell shared and explicitly places tabs in
  every current pane strip; shared shells survive layout replacement, are
  placed in default strips, and are never persisted. No production action
  creates one and no implicit mirroring exists.

### Migrated callers

- Workspace/data operations: `src/app/workspace.rs` (terminal storage/methods),
  `src/pty.rs` (field removal, test-only `dimensions`).
- Terminal lifecycle/commands: `src/app/terminals.rs` (spawn/insert/allocate/
  restore/close/title/missing/query/input/poll helpers, `has_terminals`),
  `src/app/panes.rs` (`split_focused`, `close_focused_pane`),
  `src/app/managed.rs` (attach/discover/scan/poll over `ws.shells`),
  `src/app/tabs.rs` (default strips, `open_tab_for_kind`), `src/app/persist.rs`
  (serialization, restore reservation/shared placement, layout replacement).
- Input and rendering: `src/app.rs` (`pump_shells`, `handle_paste`),
  `src/app/input_mouse.rs` (mouse send, scrollbar scroll/history wheel),
  `src/ui.rs` (live PTY render/missing-state render and text-area exclusion),
  `src/main.rs` (`has_terminals()` polling cadence).
- Tests: `src/app/{close_tests, layout_tests, managed, playback_tests,
  shell_identity_tests, shortcut_tests, tab_strip_tests, viewport_tests,
  window_state_tests, workspace_tests}.rs`, `src/context/tests.rs` migrated to
  `app.ws.shells` / `app.ws.missing_shells` and strip placement assertions.

### Remaining coupling

- `pending_shells` remains window-local by requirement: it maps reserved
  `ShellId` → executable until `open_restored_terminals`; parsing/validation
  never spawns, and accepted restores start into the reserved identity.
- The test-only shared-terminal set lives on `Workspace` because shared
  lifecycle survives layout replacement and is not placement; it stores only
  `ShellId`. Production never populates it.
- `App` still holds ShellId-keyed transient gesture state (`child_drag`,
  `shell_scroll_drag`) and the public polling query `has_terminals()`;
  `SessionSource::Live.shell` remains the session-to-terminal association in
  the workspace record and is unchanged.
- `Workspace` has no window types or back-references; `App` coordinator methods
  join workspace ownership and window placement. No detachment, reattachment,
  recovery UI or terminal recording was added.

### Public API and persistence

- Removed public field `App.shells`; added `pub fn App::has_terminals() -> bool`
  for `src/main.rs` polling. `ShellId` remains public and crate-root `PaneKind`
  interface unchanged. `PtyTab::dimensions` is now `#[cfg(test)]` (only test
  callers). `MissingShell` moved to `src/app/workspace.rs` as a crate-private
  type with `path` and `error` only.
- Layout persistence format, parser, vocabulary, active index, validation and
  terminal executable escaping are unchanged; four- and six-field files still
  round-trip, MissingShell placeholders still render/explain, invalid restores
  still leave resources untouched.

### Verification evidence

Final gate in `tasks/l4-1d1-final/`:
- `cargo test --all-targets` exit 0: lib `309 passed; 0 failed; 10 ignored`,
  `main` `4 passed`, `duration_terminal` `1 passed`, bench/inspect `0 tests`.
- `cargo clippy --all-targets -- -D warnings` exit 0.
- `cargo fmt -- --check` exit 0.
- `cargo build --release` exit 0; sizes `gevh.exe` 2,678,784, `bench.exe`
  1,603,584, `inspect.exe` 501,760 (`sizes.txt`).
- Eight `bench --dump` configurations byte-identical to
  `tasks/l4-1c2-final/dump-final.sha256` (manifest diff empty;
  `dump-final.sha256`).
- Test inventory 315 → 319 names: four ownership/placement tests added, one
  ownership-named tab test renamed, none deleted (`test-inventory.txt`).
- `ownership-audit.txt` confirms removed owner fields, workspace terminal
  storage, no window identities in `workspace.rs`, strip authority checks and
  window-local `pending_shells`.

## Log

### Baseline

`2ad517946b3e1ccbf0b708a601e449d411c60775`, branch `l4-1a-session-ownership`,
worktree clean. Reused `tasks/l4-1c2-final/` verification (source unchanged by
the L4.1c.2 documentation tip): 315-name lib inventory, sizes 2,659,840 /
1,596,416 / 501,760, eight dump hashes.

### Implementation

Moved terminal storage and allocation/missing methods into `Workspace`
(`src/app/workspace.rs`), defined `MissingShell` there without an owner field,
removed `PtyTab.owner`, and migrated `App`/`app/*`, `ui.rs`, `main.rs` and test
callers to workspace ownership. Replaced owner checks with strip membership and
an explicit workspace sharing set for the test-only attachment model; added
`shell_placed_elsewhere`/`add_shell_tab` placement invariant and
`open_tab_for_kind` mirror refusal; kept `pending_shells` on `WindowState`.
Added four focused ownership/placement tests (plus renamed the stale
owner-named tab test to `...occupy_one_strip`) and migrated existing owner
assertions to strip assertions. Targeted checks: `cargo check --all-targets`,
`cargo fmt`, and full lib suite passed at 309/0/10 (305 prior + 4 new).

### Final gate

Integrated verification in `tasks/l4-1d1-final/`: all-target tests exit 0 (lib
309 passed / 0 failed / 10 ignored; main 4; duration_terminal 1), strict
all-target Clippy exit 0, fmt check exit 0, release build exit 0, all eight
dump hashes identical to baseline, inventory 315 → 319 names, sizes recorded
above. Material deviations: the test-only explicit-attachment model is
represented by a `ShellId`-only workspace sharing set instead of an ownerless
terminal because the owner fields were removed; `PtyTab::dimensions` is
`#[cfg(test)]` after `App.shells` lost public reachability; one test was
renamed to remove stale owner terminology. No unrelated maintenance
investigations were opened; no merge to `main`; L4.1d.2 not started.

## Original prompt (verbatim)

# L4.1d.1 — Workspace Terminal Ownership

Continue from the completed L4.1c.2 tip on `l4-1a-session-ownership`.

L4.1c.2 is provisionally accepted. Physical launch passed.

Read the previous task record, MAP.md, PLAN.md and the terminal ownership sections of both L4.1 design reports.

## 1. Objective

Move terminal resources from App into Workspace without changing existing terminal behavior.

Workspace owns terminal processes. WindowState owns their presentation and placement.

## 2. Implementation

- Move `shells`, `next_shell_id` and `missing_shells` into Workspace.
- Remove `PtyTab.owner` and `MissingShell.owner`.
- Make explicit TabStrip references the sole authority for terminal placement.
- Keep pending terminal restoration window-local.
- Migrate terminal creation, input, rendering, polling, cleanup and persistence callers.
- Preserve monotonic ShellId allocation.
- Remove temporary placement mirrors.
- Prevent implicit terminal sharing.
- Preserve existing session-to-terminal associations.

Do not duplicate authoritative state.

## 3. Behavior preservation

Keep existing behavior unchanged:

- New Terminal tabs spawn independent shells.
- Closing Terminal tabs terminates their shells.
- Closing panels and replacing layouts retain their current termination behavior.
- Layout persistence remains backward-compatible.
- Invalid restores leave resources untouched.
- Managed-session monitoring and terminal termination retain existing semantics.
- Keyboard and mouse routing remain unchanged.

Do not implement detachment, reattachment, recovery menus or terminal recording.

## 4. Verification

Reuse L4.1c.2 baseline artifacts where applicable.

Add focused ownership and placement tests. Preserve existing lifecycle test expectations.

Verify:

- Workspace terminal resources contain no window-local identities.
- Each terminal tab resolves its correct ShellId.
- No implicit mirroring or duplicate placement.
- Existing terminal creation, closure, restoration and monitoring behavior.

Use targeted intermediate checks and one final full verification gate: all-target tests, strict Clippy, formatting, release build and eight benchmark dump comparisons.

Do not reopen unrelated maintenance investigations.

## 5. Deliverables

Report ownership changes, removed placement fields, migrated callers, remaining coupling, verification evidence and binary size changes.

Update MAP.md, PLAN.md and the task record.

Commit and push the branch.

Stop at awaiting evaluation. Do not merge or begin L4.1d.2.
