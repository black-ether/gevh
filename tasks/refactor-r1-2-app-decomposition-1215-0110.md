# refactor — R1.2 production module decomposition of `app.rs`

- Agent: Coder S
- Started: 2026-12-15T00:54:01+08:00 (R1.1, same session) / R1.2 work began 2026-12-15T01:13:00+08:00
- Completed: _pending_
- Repository: https://github.com/black-ether/gevh
- Branch: `r1-app-test-module-relocation` (continues R1.1 from `04b391c`)
- Baseline: `04b391c` — R1.1 accepted (`src/app.rs` 4,286 lines, 282 tests green)

## Original prompt (verbatim)

> # R1.2 — Production Module Decomposition
>
> R1.1 accepted following reported verification and physical launch testing.
>
> Continue from `r1-app-test-module-relocation` at `04b391c` or its documentation-only descendant.
>
> Read Ether's REPORT.md and consult app-structure.txt as needed. Reuse the behavior-preserving extraction and verification procedure established during R1.1.
>
> ## Objective
>
> Physically separate stable operational responsibilities from src/app.rs without changing application architecture, state ownership or behavior.
>
> ## Extraction sequence
>
> 1. Keyboard dispatch → app/input_key.rs.
> 2. Mouse dispatch and gesture handling → app/input_mouse.rs.
> 3. Terminal ownership and lifecycle → app/terminals.rs.
> 4. Layout and appearance persistence → app/persist.rs.
> 5. Tab operations → app/tabs.rs.
> 6. Pane operations, splitting and zoom → app/panes.rs.
>
> Use separate impl App blocks in child modules, following the existing managed.rs pattern.
>
> Reconcile supporting types and method boundaries against the actual source. Ether's proposed destinations are guidance, not rigid requirements.
>
> ## Constraints
>
> - Preserve all existing App fields and state ownership.
> - Preserve existing public APIs and re-exports.
> - Preserve input dispatch order, early returns and event-routing semantics.
> - Preserve terminal ownership, negotiated input, shell restoration and process lifecycle.
> - Preserve tab persistence, layout presets and panel zoom.
> - Widen visibility only where required, using the narrowest appropriate Rust visibility.
> - Document every necessary visibility change.
> - Do not introduce traits, services, message buses or new abstraction layers.
> - Do not reorganize test modules during this round.
> - Do not change behavior to simplify extraction.
>
> Keep shared session projections, session registration, recording ownership, view-to-session binding, application initialization and frame scheduling in their existing ownership structures.
>
> Defer Detail and playback extraction to R1.3.
>
> ## Commit discipline
>
> Commit each coherent extraction separately.
>
> After each extraction:
>
> - Compare relocated function bodies against the original.
> - Check formatting and compilation.
> - Run relevant subsystem tests.
> - Record necessary non-mechanical changes, if any.
>
> Run the complete regression suite, Clippy and release build at the final checkpoint rather than repeating every expensive check after every move.
>
> ## Final verification
>
> - Compare complete test inventories.
> - Confirm existing test assertions remain unchanged.
> - Account for all relocated production functions.
> - Verify that no implementation logic changed.
> - Compare the eight established bench --dump configurations against the baseline.
> - Record binary size and before/after source line counts.
> - Record pre-existing test failures without reopening unrelated investigations.
>
> Update MAP.md and the task record.
>
> Push the completed branch and stop at awaiting evaluation.
>
> If the work exceeds the available session budget, preserve verified intermediate commits and report the remaining extractions.
>
> Do not begin R1.3, L4.1 or new feature development.

## Method

Every extraction is mechanical: each `fn` block is cut from `src/app.rs` with its doc
comments and inserted verbatim into a new child module as a fresh `impl App { … }` block,
so the method text keeps its 4-space indentation and is byte-identical to the original.
Supporting private items (types, consts, free functions) move the same way at column 0.
`app.rs` gains `mod <name>;`. The only allowed edits to moved text are `pub(super) `
prefixes, recorded below.

Verification per step (`python r12_verify.py`, kept in the session scratch dir):
1. every moved method/item body is byte-identical to `HEAD:src/app.rs` modulo the
   `pub(super) ` prefix;
2. no moved signature remains in `src/app.rs`;
3. `cargo check --all-targets`, `cargo fmt -- --check`, `cargo clippy -D warnings`;
4. `cargo test --lib` (the full unit suite — cheap here, and it covers every subsystem).

## Plan

1. `app/input_key.rs` ← `handle_key`, `handle_settings_key`.
2. `app/input_mouse.rs` ← `handle_mouse`, `child_gesture`, `send_mouse`,
   `scroll_session_wheel`, `pan_horizontal`, `drag_context`, `session_input_geometry`,
   `Drag`, `ContextDrag`, `grabs`, `drag_axis`. (`TimelineDrag` stays: `timeline_preview`
   and `next_wakeup` read it, and it belongs to the deferred playback cluster.)
3. `app/terminals.rs` ← shell lifecycle and query methods + `MissingShell`.
4. `app/persist.rs` ← layout/appearance persistence, `TabSlot`, `PendingTabs`, `PaneTabs`,
   `TERMINAL_TOKEN`, `SHELL_SEPARATOR`, `escape_shell`, `unescape_shell`,
   `parse_pane_tabs`, `parse_tab_strip`.
5. `app/tabs.rs` ← tab operations, pane-kind accessors, tab close.
6. `app/panes.rs` ← split, close, zoom, nudge, `open_prompt_workspace`,
   `invalidate_pane_geometry`.

Left in `app.rs` by design: the `App` struct and its fields, `new`/`from_session`/
`load_recording`/`workspace`, `snapshot`, `tick`/`next_wakeup`, the wall/view cluster
(`sync_wall`, `toggle_wall*`, `refresh_view_geometry`), playback transport, Detail/Answer/
prompt/selection clusters, `pane::Kind`, `HitRects`, `Mode`, `Glyphs`, `SettingsPage`,
`ShellId`, `ShellMenu`, `CustomShell`, `TimelineDrag`, `BottomField`, `open_snapshot`.

## Log

### Step 1 — `app/input_key.rs`

- Moved: `handle_key` (468 lines), `handle_settings_key` (68 lines). `app.rs` 4,286 →
  3,750 lines; `input_key.rs` 541 lines.
- Visibility: none. `handle_key` was already `pub`; `handle_settings_key` is called only
  from `handle_key`, which lands in the same file.
- Verification: bodies byte-identical; `cargo check --all-targets`, `cargo fmt -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --lib` (272 passed, 0 failed,
  10 ignored).

### Step 2 — `app/input_mouse.rs`

- Moved: `handle_mouse` (601), `drag_context` (44), `child_gesture` (32),
  `session_input_geometry` (22), `scroll_session_wheel` (14), `send_mouse` (7),
  `pan_horizontal` (3); items `Drag`, `ContextDrag`, `grabs`, `drag_axis`.
  `app.rs` 3,750 → 2,981 lines; `input_mouse.rs` 774 lines. `app.rs` gains
  `use input_mouse::{ContextDrag, Drag};` for the two field types.
- `TimelineDrag` stayed in `app.rs` (see Plan).
- Visibility changes (all `pub(super)`, the narrowest that reaches `app` and its children):
  - `ContextDrag`, `Drag` — the `App` struct declares `context_drag`/`drag` fields of these
    types, and a type private to a child module cannot be named by its parent.
  - `session_input_geometry`, `pan_horizontal` — still called from `handle_key`
    (`input_key.rs`) and the tests.
  - `grabs`, `drag_axis` stay private: only `handle_mouse`/`drag_context` call them.
- Verification: byte-identical (7 methods, 4 items); check, fmt, clippy, `cargo test --lib`
  272 passed / 0 failed / 10 ignored.

### Pre-existing intermittent failure (observed during step 3)

`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` failed once
in 12 consecutive `cargo test --lib` runs: `terminal never printed "AFTER_A"` — a real
shell did not produce its expected output in time. This is the PTY-timing family Ether
recorded (shell_identity_tests / layout_tests terminal restore / `managed::growing_pty`),
not something the move can cause: the moved bodies are byte-identical and only
`pub(super)` prefixes differ. Recorded, not investigated further; the other 11 runs and all
earlier runs were green (272 passed / 0 failed / 10 ignored).

### Step 3 — `app/terminals.rs`

- Moved: 19 shell methods (`spawn_shell`, `insert_shell`, `insert_detached_shell`,
  `allocate_shell`, `focused_shell_id`, `open_shell`, `open_shell_with`, `try_open_shell`,
  `pane_terminals`, `terminal_ids`, `terminal_owner`, `terminal_shell`, `terminal_title`,
  `missing_shell`, `terminal_tab_labels`, `open_restored_terminals`, `send_terminal_key`,
  `insert_missing_shell`, `remove_unused_shell`) and `MissingShell`.
  `app.rs` 2,981 → 2,748 lines; `terminals.rs` 245 lines. `app.rs` gains
  `use terminals::MissingShell;` for the `missing_shells` field type.
- Visibility changes (all `pub(super)`):
  `spawn_shell`, `insert_shell`, `insert_detached_shell`, `focused_shell_id`, `open_shell`,
  `open_shell_with`, `try_open_shell`, `pane_terminals`, `terminal_ids`, `terminal_owner`,
  `terminal_shell`, `send_terminal_key`, `insert_missing_shell`, `remove_unused_shell` —
  called from `app.rs`, from sibling child modules and from the test modules.
  - Unchanged: `allocate_shell` stays private (only the three insert paths call it, all in
    this file); `terminal_title`, `missing_shell`, `terminal_tab_labels` keep `pub(crate)`
    (`ui.rs`); `open_restored_terminals` keeps `pub` (`main.rs`); `MissingShell` keeps
    `pub(crate)`.
- Non-mechanical: `spawn_shell` and `insert_shell` signatures now exceed the line limit
  once `pub(super) ` is added, so rustfmt wraps them; token streams are unchanged
  (verified) and no logic moved.
- Verification: 19 methods + 1 item match the original byte-for-byte apart from those two
  re-wrapped signatures; check, fmt, clippy clean; `cargo test --lib` green on the
  step-commit run (the intermittent PTY failure above was seen in a later repeat, unchanged
  by this step).

### Step 4 — `app/persist.rs`

- Moved: `layout_preferences`, `current_layout_preferences`, `pane_tab_slots`,
  `active_tab_index`, `restore_layout`, `replace_layout`, `layout_labels`, `choose_layout`,
  `appearance_preferences`, `restore_appearance`; items `TabSlot` (+ `impl TabSlot`),
  `TERMINAL_TOKEN`, `SHELL_SEPARATOR`, `escape_shell`, `unescape_shell`, `PendingTabs`,
  `PaneTabs`, `parse_pane_tabs`, `parse_tab_strip`.
  `app.rs` 2,748 → 2,161 lines; `persist.rs` 593 lines. `app.rs` gains
  `use persist::PendingTabs;` for the `pending_shells` field type.
- Visibility changes:
  - `pub(super) fn current_layout_preferences` — called from `handle_key` (`input_key.rs`)
    as well as from `layout_preferences`.
  - `pub(super) fn choose_layout` — called from `input_key.rs`, `input_mouse.rs` and the
    tests.
  - `pub(super) fn escape_shell` — `layout_tests.rs` builds saved-layout tokens with it.
  - `pub(super) struct PendingTabs` and its `shells`/`active` fields — `App`'s field names
    the type and `terminals.rs::open_restored_terminals` reads both fields.
  - Stays private: `pane_tab_slots`, `active_tab_index`, `replace_layout` (only the moved
    persistence methods call them), `TabSlot`, `PaneTabs`, the two consts,
    `unescape_shell`, `parse_pane_tabs`, `parse_tab_strip`. Public methods keep `pub`.
- Non-mechanical: `layout_tests.rs` gains `use super::persist::escape_shell;`. The helper
  now lives one module deeper, so the test module's `use super::*;` no longer reaches it.
  That is an import line only — no assertion, fixture or body changed.
- Verification: 10 methods + 9 items match the original; check, fmt, clippy clean;
  `cargo test --lib` 272 passed / 0 failed / 10 ignored.

### Step 5 — `app/tabs.rs`

- Moved: `tab_types`, `choose_tab_type`, `next_tab`, `prev_tab`, `cycle_tab`, `open_tabs`,
  `can_close_focused_tab`, `supports_tab`, `tab_is_open`, `kind`, `kind_in`,
  `configured_kind`, `extra_session_tabs`, `session_tab_of`, `add_session_tab`,
  `set_kind_in`, `set_kind`, `kind_is_shell`, `close_focused_tab`.
  `app.rs` 2,161 → 1,963 lines; `tabs.rs` 205 lines. No supporting item moved: `pane::Kind`
  and `TAB_TYPES` stay in `app.rs` (re-exported by `lib.rs`, persisted in layout files and
  matched across `ui.rs`).
- Visibility changes (all `pub(super)`): `choose_tab_type` (`input_key`/`input_mouse`),
  `next_tab`/`prev_tab` (`input_key`, tests), `open_tabs` (tests), `configured_kind`
  (`persist.rs`), `session_tab_of` (`app.rs::session_view`), `add_session_tab`
  (`input_mouse`, tests), `close_focused_tab` (`input_key`, tests).
  Stays private: `cycle_tab` (only `next_tab`/`prev_tab`), `supports_tab` (only
  `tab_is_open`/`kind_in`/`set_kind_in`). Everything already `pub`/`pub(crate)` keeps its
  visibility, including the most-called seams `kind`/`kind_in`/`set_kind_in`.
- Non-mechanical: none. `open_tabs`' signature is re-wrapped by rustfmt after `pub(super)`
  pushes it past the line limit; tokens unchanged.
- Verification: 19 methods match the original; check, fmt, clippy clean; `cargo test --lib`
  272 passed / 0 failed / 10 ignored.
