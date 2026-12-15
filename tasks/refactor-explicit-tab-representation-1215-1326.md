# refactor/l4-1c2 — Explicit tab representation

- Agent: Coder S
- Started: 2026-12-15T13:36:07+08:00
- Completed: 2026-12-15T14:38:53+08:00

Baseline: `eaca4aeaf5b22a26c25f4e8367269c60350df569` (L4.1c.1 documentation tip, branch `l4-1a-session-ownership`). The source tree is identical to the L4.1c.1 implementation verified in `tasks/l4-1c1-final/` (the tip only adds that record, MAP/PLAN lines and final artifacts), so that final verification is reused as the starting baseline: test inventory 302 names, release sizes `gevh.exe` 2,664,960, `bench.exe` 1,590,272, `inspect.exe` 495,104, and eight `bench --dump` SHA-256 hashes.

## Report

- Outcome: done, awaiting evaluation. L4.1c.2 explicit tab representation is
  implemented and verified; L4.1d is not started and `main` is not merged.
- What changed: every pane's tabs are now an explicit ordered `TabStrip` owned
  by `WindowState` with a window-local monotonic `TabId` allocator; Session tabs
  name their `SessionViewId`, terminal tabs name their `ShellId`, and Detail,
  Answer, System are explicit tab kinds. `kinds`, `session_tabs`, `closed_tabs`
  and `view_ids` are removed from `WindowState`; compatibility `PaneKind`
  answers are derived from the strips. Detail/Answer state is keyed by `TabId`;
  `HitRects.tabs` records `(TabId, PaneId, Rect)`. All tab operations, input,
  menus, rendering, hit tests, splitting/closing, layout persistence/presets and
  tests/bench callers migrated together.
- How: introduced `src/app/tab_strip.rs` with identity/mutation invariants,
  migrated Session views and inspection state to direct tab identity, removed
  the derived collections, then migrated persistence and ran the full gate:
  test --all-targets, strict all-target clippy, fmt --check, release build,
  eight byte-identical `bench --dump` manifests and test-inventory/size audit.
- Left over: terminal processes and `shells`/`next_shell_id`/`missing_shells`
  remain on `App` until L4.1d; `PtyTab.owner` and `MissingShell.owner` remain
  compatibility mirrors of explicit strip placement (documented and tested,
  with a debug assertion preventing disagreement), and `pending_shells` is now
  a `ShellId`-keyed executable restore plan whose placement tab is already in
  the strip. No L4.1d work (terminal parking/recovery/workspace ownership) was
  started. No intermittent PTY failure occurred in the final run. Unverified:
  `git push origin l4-1a-session-ownership` failed because this host could not
  connect to github.com:443; both commits are local and pushed later when the
  network allows.
- Binary size: `gevh.exe` 2,664,960 → 2,659,840 (−5,120, −0.19%);
  `bench.exe` 1,590,272 → 1,596,416 (+6,144, +0.39%); `inspect.exe` 495,104 →
  501,760 (+6,656, +1.34%). Before/after commands: `cargo build --release` at
  `eaca4ae` (source identical to `tasks/l4-1c1-final/`) and the final worktree.

## Requirements

- [x] Baseline recorded and reused from `tasks/l4-1c1-final/`.
  - Where: this record header; `tasks/l4-1c1-final/{test.log,test-inventory.txt,sizes.txt,dump-final.sha256}`.
  - Evidence: baseline commit `eaca4aeaf5b22a26c25f4e8367269c60350df569`; source unchanged from the verified L4.1c.1 implementation; 302 names, sizes 2,664,960 / 1,590,272 / 495,104 and eight hashes reused without rebuilding the baseline.
- [x] CP1: `TabId`, `Tab`, `TabKind`, `TabStrip` in `WindowState` with allocator; identity/mutation invariants tested.
  - Where: `src/app/tab_strip.rs`; `src/app/window.rs` (`tabs`, `next_tab_id`, `allocate_tab_id`); `src/app/window_state_tests.rs`.
  - Evidence: `cargo test --lib tab_strip` 12 passed (3 strip-unit + 9 app lifecycle); `window_allocates_unique_monotonic_tab_ids_and_never_reuses_them`; duplicate-id, stale-id, neighbor-removal and retain tests; identity never reused.
- [x] CP2: Session tabs reference `SessionViewId` directly; view allocation/closure/focus migrated; ordinal derivation removed.
  - Where: `src/app/tabs.rs` (`add_session_tab`, `allocate_session_view`, `open_tab_for_kind`, `remove_tab`, `forget_tab_state`, `close_focused_tab`); `src/app.rs` (`view_id`, `session_view`, `sync_session_views`).
  - Evidence: `tab_ids_stay_stable_when_neighboring_tabs_close`, `closed_tab_id_cannot_resolve_to_a_new_tab`, `closing_a_session_tab_destroys_its_view_not_its_session`, `tab_activation_preserves_independent_session_views`; full lib suite 305 passed / 10 ignored.
- [x] CP3: Detail, Answer, System, Shell tabs, active state, menus, input and rendering migrated; `kinds`, `session_tabs`, `closed_tabs`, `view_ids` removed; terminal lifetime unchanged.
  - Where: `src/app/detail.rs` (`ensure_content_tab`, tab-keyed `detail_view`/`answer_viewport`), `src/app/terminals.rs` (`add_shell_tab`, `reserve_shell_id`, `open_restored_terminals`), `src/app/tabs.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/ui.rs`, `src/app.rs` (`HitRects.tabs: Vec<(TabId, PaneId, Rect)>`).
  - Evidence: `tasks/l4-1c2-final/tab-audit.txt` (no removed collections under `src/`); all prior shell/terminal tests pass; `tab_cycling_and_ctrl_g_use_explicit_strip_identity`, `detail_state_is_keyed_by_tab_identity_and_reopening_starts_fresh`; eight dumps byte-identical.
- [x] Tab activation preserves independent SessionView state; closing a Session tab destroys its view, not its session.
  - Where: `src/app/tab_strip_tests.rs`; `src/app/tabs.rs` (`remove_tab`, `forget_tab_state`).
  - Evidence: `tab_activation_preserves_independent_session_views` checks sel/scroll/mode/size per view, tab-id activation and mouse activation; `closing_a_session_tab_destroys_its_view_not_its_session` checks session count/id, snapshot/playback pointers and fresh rebind; existing L4.0/L4.1b view tests pass.
- [x] Stale tab hit targets cannot activate or close replacement tabs; recorded tab hits use stable TabId.
  - Where: `src/ui.rs` (`hits.tabs.push((tab.id(), id, rect))`); `src/app/input_mouse.rs` (lookup checks `strip.contains(tab)`); `src/app.rs` (`HitRects.tabs` type); `src/app/tabs.rs` (`activate_tab` checks strip identity).
  - Evidence: `stale_mouse_tab_hit_cannot_activate_replacement_tab` (closed Detail TabId, replacement at same rect, stale click leaves active Session and replacement intact); `closed_tab_id_cannot_resolve_to_a_new_tab`.
- [x] Detail/Answer state evaluated/moved to TabId keys where tab-specific, behavior preserved.
  - Where: `src/app/window.rs` (`details: HashMap<TabId, DetailView>`, `answers: HashMap<TabId, TextViewport>`); `src/app/detail.rs` (`detail_view`, `detail_view_mut`, `answer_view`, `answer_viewport`, `ensure_content_tab`).
  - Evidence: `detail_state_is_keyed_by_tab_identity_and_reopening_starts_fresh`; existing detail/answer/nav/viewport tests pass; close/reopen allocates fresh TabId and fresh state.
- [x] Terminal placement authority defined: explicit strip placement vs retained `PtyTab.owner`/`MissingShell.owner` lifecycle ownership, tested.
  - Where: `src/pty.rs` (`PtyTab.owner` doc); `src/app/terminals.rs` (`MissingShell.owner` doc, `add_shell_tab` debug assertion); `src/app/persist.rs` (`serialized_strip` ownership checks); `src/app/tab_strip_tests.rs`.
  - Evidence: `terminal_tabs_reference_shells_and_match_owner_placement` checks each owned shell appears only in its owner strip with matching `owner`, closing one tab kills only its shell and leaves the other running; existing `shell_identity_tests` pass; `add_shell_tab` debug assertion fails if a placement disagrees.
- [x] CP4: Persistence, presets, split/close migrated; six-field and four-field layouts, order, active selection, terminal executables, MissingShell, invalid-restore isolation preserved; no new format.
  - Where: `src/app/persist.rs` (`parse_pane_tabs`, `parse_tab_strip`, `serialized_strip`, `restore_layout`, `replace_layout`); `src/app/panes.rs`; `src/app/terminals.rs`.
  - Evidence: existing fixture tests for four-field/six-field layouts, presets, terminal executables, MissingShell and rejected replacement pass; new `explicit_tab_order_and_active_tab_survive_a_layout_round_trip` proves non-canonical order and active index round-trip; all eight dumps identical; no persistence field/format changed.
- [x] Focused regressions: stable TabIds across neighbor close; closed TabId cannot resolve; independent view state; session survives Session-tab close; stale mouse target; independent terminal placement/lifetime; cycling/shortcuts; saved order/active; 4/6-field restore; failed terminal placeholder; invalid restore intact.
  - Where: `src/app/tab_strip_tests.rs` (9 tests), `src/app/tab_strip.rs` inline tests (3), `src/app/window_state_tests.rs` (1 added), existing `layout_tests.rs`/`shell_identity_tests.rs`/`close_tests.rs`/`shortcut_tests.rs`.
  - Evidence: all new tests pass in final `cargo test --all-targets`; `layout_tests` covers legacy four-field and six-field restore, MissingShell placeholder and invalid layout preservation; `shell_identity_tests` covers independent terminal lifetime/placement; `close_tests`/`shortcut_tests` cover cycling and shortcuts.
- [x] CP5: `cargo test --all-targets`, strict all-target clippy, `cargo fmt -- --check`, release build, eight dumps byte-identical, test inventory and binary sizes recorded.
  - Where: `tasks/l4-1c2-final/{test.log,clippy.log,fmt.log,build.log,dump-final.sha256,sizes.txt,test-inventory.txt}`.
  - Evidence: test exit 0 — lib `305 passed / 0 failed / 10 ignored`, main `4 passed`, `duration_terminal` `1 passed`; clippy `-D warnings` exit 0; fmt exit 0; release build exit 0; eight dump hashes identical to `eaca4ae`/`tasks/l4-1c1-final/dump-final.sha256`; inventory 302 → 315 names with only 13 additions, none removed/renamed; sizes recorded above.
- [x] Public `PaneKind` interface preserved where practical; API changes/consumers documented.
  - Where: `src/lib.rs` (`pub use ... TabId`); `src/app.rs` (`HitRects.tabs`); MAP.md Window ownership paragraph.
  - Evidence: `PaneKind` and tab-facing `App` methods keep signatures; the only changed public hit-record element type is `TabId` (opaque, crate-root re-export); internal consumers `src/ui.rs`, `src/app/input_mouse.rs`, tests and `src/app/test_support.rs` migrated; bench uses unchanged methods.
- [ ] MAP.md, PLAN.md and task record updated; branch committed and push attempted.
  - Where: `MAP.md`, `PLAN.md`, this record; git commits `94a0498` and `5a51281` on `l4-1a-session-ownership`.
  - Evidence: branch `l4-1a-session-ownership` has the two implementation/record commits plus this status-correction commit locally; `git push origin l4-1a-session-ownership` failed with `Failed to connect to github.com:443 after 21081 ms` (host network cannot reach GitHub), so the push is pending and must be rerun when connectivity returns. No merge to `main`; L4.1d not begun.

## Deliverable details

### Final tab representation and ownership

- `src/app/tab_strip.rs` defines:
  - `pub struct TabId(pub(super) u64)` — opaque at the crate root, window-local,
    allocated monotonically by `WindowState::allocate_tab_id()` with a checked
    increment; never reused during a window's lifetime, independent of
    `PaneId`, `SessionId`, `SessionViewId` and `ShellId`. Never constructed from
    any of them; only `WindowState.next_tab_id` creates ids.
  - `Tab { id: TabId, kind: TabKind, session_slot: usize }`.
  - `TabKind::{Session(SessionViewId), Shell(ShellId), Detail, Answer, System}`.
  - `TabStrip { tabs: Vec<Tab>, active: Option<TabId> }`; invariants: unique
    ids, active is `Some` iff non-empty and always names a live tab; `remove`
    and `retain` move active to the neighbor/last surviving tab; duplicate id
    insertion is rejected; `activate` of a stale id changes nothing.
- `WindowState` (`src/app/window.rs`) owns `tabs: HashMap<PaneId, TabStrip>`,
  `next_tab_id: u64`, `views`, `session_focus`, tab-keyed `details` and
  `answers`, `zoom`, `pending_shells` (`HashMap<ShellId, Option<PathBuf>>`),
  `window_rows`, `ascii_playback`, `reveal_rate`.
- `Tab::legacy_kind()` maps Session slot 0 to `pane::Kind::Wall`, slot n to
  `SessionTab(n)`, and other kinds directly; the slot is a label/persistence
  compatibility attribute, not identity. `App::view_id(pane, tab)` and
  `App::session_view(pane)` derive answers by scanning the explicit strip;
  `open_tabs`/`tab_is_open`/`kind_in`/`active_pane_kind` are derived accessors.
- `Detail` and `Answer` state are keyed by `TabId`; `ensure_content_tab` creates
  a missing Detail/Answer tab lazily. Session tabs allocate their view when the
  tab is created (`add_session_tab`, `open_tab_for_kind`, default strip, layout
  restore) and closing a Session tab removes its view; `sync_session_views`
  fills strips missing for split panes and garbage-collects views/states no
  strip references.

### Removed derived state

`WindowState` no longer has `kinds`, `session_tabs`, `closed_tabs` or
`view_ids`; nothing in `src/` references them (see
`tasks/l4-1c2-final/tab-audit.txt`). `App.kind_in`, `active_pane_kind`,
`view_id`, `session_view`, `open_tabs`, `tab_is_open` and
`extra_session_tabs` are compatibility derivations over the strips. The old
`PendingTabs`/`PaneTabs` restore structures and `session_tab_of` accessor are
also gone.

### Tab, view and terminal identity relationships

- `TabId` identifies one visible tab object for its window lifetime; position
  and active selection live in the strip, not in the id.
- Every Session tab has one `SessionViewId` in `TabKind::Session`; one view per
  open Session tab, bound to the current `SessionId`; closing the tab drops
  the view, while the `SessionRecord` in `Workspace` is untouched. Reopening
  creates a new `SessionViewId` and fresh view state.
- Every terminal tab has one `ShellId` in `TabKind::Shell(ShellId)`; the shell's
  process lives in `App.shells` / `missing_shells` until L4.1d and the tab names
  that id directly, so terminal tabs cannot mirror or implicitly share another
  pane's shell. Owned shells get a tab only in their owner's strip.
- `Detail`/`Answer`/`System` tabs are ordinary explicit tabs with stable
  `TabId`s; their inspection state is keyed by that id.
- `pane::Kind::{Wall, SessionTab(n), Detail, Answer, System, Shell(ShellId)}`
  remains the compatibility vocabulary for labels, layout.conf, tests and
  bench, derived from explicit tabs.

### Remaining terminal placement coupling

- Explicit strips are the authoritative placement of terminal tabs. A live or
  missing shell with `owner: Some(pane)` has its `TabKind::Shell(ShellId)` tab
  in that pane's strip only; `add_shell_tab` debug-asserts this invariant and
  `terminal_tabs_reference_shells_and_match_owner_placement` tests owner parity
  and that closing one terminal tab releases only its shell. Ownerless
  (test-only) shells are placed in every pane's strip explicitly, preserving the
  old visible attachment model without implicit mirroring.
- `PtyTab.owner` / `MissingShell.owner` remain until L4.1d as mirrors used by
  persistence and cleanup (`serialized_strip`, `close_focused_pane`,
  `replace_layout`); they never create a second placement authority: every
  placement path writes the owner to match the strip, and the debug assertion
  rejects a mismatch. `pending_shells` is keyed by `ShellId`, stores only the
  executable/`None` for a reserved shell, and the reserved shell's tab already
  sits in its pane strip; `open_restored_terminals` spawns into that reserved id
  and sets the owner mirror on the resulting process.

### Persistence compatibility

- No new format. The six-field pane line and legacy four-field line remain
  accepted by `parse_pane_tabs`/`parse_tab_strip`; four-field lines reconstruct
  the canonical open tab order into explicit `TabSlot`s, and six-field lines
  keep their saved token order and active index (including non-canonical order,
  proven by `explicit_tab_order_and_active_tab_survive_a_layout_round_trip`).
- `serialized_strip` walks explicit strips in order, emits the unchanged
  `Wall`/`session`/`session-n`/`detail`/`answer`/`system`/`terminal[@shell]`
  vocabulary, persists the active tab's position, includes owned terminals and
  reserved pending shells, excludes ownerless shells, and never persists
  `TabId`, `SessionViewId`, `SessionId` or `ShellId` values.
- Parsing/validation happens before replacement (including presets validated in
  a throwaway `App`); invalid restores leave the current layout, strips, tabs,
  views and shells untouched. Terminal processes are spawned only by
  `open_restored_terminals` after acceptance, and failed starts become
  `MissingShell` placeholders rather than substituting another executable.

### Public API changes

- `TabId` is a new opaque public type re-exported from the crate root
  (`src/lib.rs`) because `App.hits.tabs` (public `HitRects`) now records
  `(TabId, PaneId, Rect)` instead of `(PaneKind, PaneId, Rect)`. Consumers are
  internal (`src/ui.rs`, `src/app/input_mouse.rs`, `src/app/test_support.rs`,
  tests); no external consumer in the package uses the old tuple.
- `PaneKind` and all tab-facing `App` methods keep their signatures; the
  compatibility accessors derive from strips. `App::focused_pane` and
  `App::split_focused_layout` (L4.1c.1 bench surface) are unchanged.
- Visible behavior, labels, keyboard shortcuts, mouse selection, tab order,
  terminal lifecycle and all eight `bench --dump` outputs are unchanged.

### Prerequisites for L4.1d

- Move terminal process ownership (`shells`, `next_shell_id`, `missing_shells`)
  from `App` into `Workspace` terminal ownership while preserving shell id
  allocation and lifecycle.
- Remove the `PtyTab.owner`/`MissingShell.owner` placement mirrors once
  persistence/cleanup read explicit strip placement directly; ensure every
  terminal creation/release path (key press, split, managed launch, restored
  layout, pane close, layout replacement) updates strips and terminal ownership
  in one transaction.
- Decide whether `pending_shells` remains a layout-restore plan on
  `WindowState` or becomes workspace terminal reservation state during L4.1d;
  keep the parse/validate-before-spawn invariant.
- Preserve the existing `TabId`/`SessionViewId`/`ShellId` separation and the
  stale-hit-target rejection check in `input_mouse.rs`.

### Verification evidence

Final gate in `tasks/l4-1c2-final/`:
- `cargo test --all-targets` exit 0 — lib `305 passed; 0 failed; 10 ignored`,
  `main` `4 passed`, `duration_terminal` `1 passed`, bench/inspect `0 tests`.
- `cargo clippy --all-targets -- -D warnings` exit 0.
- `cargo fmt -- --check` exit 0.
- `cargo build --release` exit 0; sizes `gevh.exe` 2,659,840, `bench.exe`
  1,596,416, `inspect.exe` 501,760 (`sizes.txt`).
- All eight `bench --dump` configurations byte-identical to `tasks/l4-1c1-final/dump-final.sha256`
  (manifest diff empty; `dump-final.sha256`).
- Test inventory 302 → 315 names, 13 added (3 `tab_strip` unit tests, 9
  `tab_strip_tests`, 1 `window_state_tests` allocator test), none removed or
  renamed; no filtered/ignored changes.
- Audit `tab-audit.txt` confirms removed derived state and keying.
- Focused checkpoint evidence: `cargo test --lib tab_strip` 12 passed;
  `cargo test --all-targets` intermediate full runs green before the final gate
  (one targeted clippy single-element-loop fix in `persist.rs` then final gate).

## Log

### Baseline

`eaca4aeaf5b22a26c25f4e8367269c60350df569`, branch `l4-1a-session-ownership`,
worktree clean. Reused `tasks/l4-1c1-final/` verification (source unchanged by
the L4.1c.1 documentation tip): 302-name lib inventory, sizes 2,664,960 /
1,590,272 / 495,104, eight dump hashes.

### CP1 — Explicit tab structures

Added `src/app/tab_strip.rs` with `TabId`, `Tab`, `TabKind`, `TabStrip` and
unit tests for identity stability across removal/insertion/retain, active-tab
neighbor fallback, duplicate rejection and non-reuse. Added `tabs` and
`next_tab_id` plus `allocate_tab_id()` to `WindowState`; added allocator
regression in `window_state_tests`. Gate: `cargo check --lib` clean,
`cargo test --lib tab_strip` 12 passed.

### CP2 — Session tabs and inspection ownership

Migrated Session view allocation/closure/focus to direct `SessionViewId`
references in explicit Session tabs; `view_id`/`session_view` derive from
strips; `remove_tab`/`forget_tab_state` drop the view and `session_focus`;
`sync_session_views` keeps strips complete and collects unreferenced views.
Moved `details`/`answers` to `HashMap<TabId, ...>` and added tab-keyed
Detail/Answer accessors plus focused lifecycle tests. Gate: full lib suite
green after test migration.

### CP3 — Complete tab migration

Migrated Detail/Answer/System/Shell tabs, active selection, tab menus, input
dispatch, split/close, rendering and hit rectangles to explicit strips;
`HitRects.tabs` now stores `(TabId, PaneId, Rect)` and stale ids are rejected
before activation/close. Removed `kinds`, `session_tabs`, `closed_tabs` and
`view_ids`; terminal process lifetime kept on `App` with explicit owner
mirroring (`add_shell_tab` debug assertion + placement regression). Gate:
`cargo fmt`, `cargo check --all-targets`, full lib suite 295 passed / 0 failed
/ 10 ignored at this checkpoint (before final focused tests).

### CP4 — Persistence and layout operations

Migrated save/restore, presets, splitting and layout replacement to walk
explicit strips; retained four- and six-field `layout.conf` parser/writer
vocabulary, order and active index, terminal executables and MissingShell
placeholders; reserved `ShellId` restore plan contains only executable data and
is spawned after acceptance. Added explicit non-canonical order/active
round-trip test. Gate: existing layout/preset/shell/live tests plus new
round-trip test pass; eight dumps byte-identical.

### CP5 — Integrated verification

`cargo test --all-targets` exit 0 (lib 305/0/10, main 4, integration 1);
`cargo clippy --all-targets -- -D warnings` exit 0; `cargo fmt -- --check`
exit 0; `cargo build --release` exit 0; eight dump hashes identical; inventory
302 → 315 only additions; sizes recorded. Material deviation: CP1–CP4 were
implemented as one bounded worktree migration because the type change was
interdependent, with checkpoint gates after each logical stage; no temporary
installed/swapped tab state or duplicate authoritative collection was added.
Stopped before L4.1d and without merging `main`.

Functional commit: `94a0498` (`refactor: represent pane tabs as explicit ordered TabStrip objects`); documentation/verification commit `5a51281` follows on the same branch. Push to `origin/l4-1a-session-ownership` is pending because github.com:443 was unreachable from this host at completion (`git push` failed after 21s).

## Original prompt (verbatim)

# L4.1c.2 — Explicit Tab Representation

Continue from the completed L4.1c.1 revision on `l4-1a-session-ownership`.

Record the exact starting commit.

L4.1a, L4.1b and L4.1c.1 are provisionally accepted.

Read:

- L4.1c.1 task record, especially the prerequisites for explicit tab representation.
- Current MAP.md and PLAN.md.
- Hana's L4.1 design, particularly sections 2.4 and 3.
- Relevant L4.0 independent-view and tab-persistence records.

Hana's explicit tab architecture is the selected direction. This assignment supersedes conflicting recommendations in the research reports.

## 1. Objective

Replace the derived, ordinal-based tab representation with explicit, ordered tab objects owned by WindowState.

Preserve existing visible behavior, terminal lifecycle, session ownership and layout persistence.

This is a structural migration, not a new tab-management feature.

## 2. Target representation

Prefer concrete structures approximately equivalent to:

```rust
struct TabId(u64);

struct TabStrip {
    tabs: Vec<Tab>,
    active: Option<TabId>,
}

struct Tab {
    id: TabId,
    kind: TabKind,
}

enum TabKind {
    Session(SessionViewId),
    Shell(ShellId),
    Detail,
    Answer,
    System,
}
```

Adapt the exact representation to existing requirements.

An active index is also acceptable if mutations preserve its correctness. Tab identity must remain independent of position.

WindowState owns the tab strips and TabId allocator.

## 3. Identity and ownership

TabId must be:

- Window-local.
- Monotonically allocated and never reused during that window's lifetime.
- Independent of PaneId, SessionId, SessionViewId and ShellId.
- Stable across tab activation, ordering changes and removal of neighboring tabs.

Each Session tab explicitly references its SessionViewId.

Each Terminal tab explicitly references its ShellId.

Remove the distinction between Wall and SessionTab(n) from the internal authoritative representation.

Eliminate superseded derived state where possible:

- `kinds`
- `session_tabs`
- `closed_tabs`
- `view_ids`

Do not retain these as parallel authoritative representations.

Temporary compatibility accessors may derive their results from the explicit strips.

Preserve the public PaneKind interface where practical. Document any necessary API changes and affected consumers.

## 4. Session and inspection state

Preserve all L4.0 and L4.1b behavior:

- One independent SessionView per Session tab.
- Explicit SessionId binding.
- Independent mode, selection, sizes, scrolling, Follow and Context pan.
- Session-qualified Detail targets.
- Existing Detail Follow, Live and Pin semantics.

Closing a Session tab destroys its view, not its session resource.

Evaluate moving Detail and Answer inspection state from PaneId keys to TabId keys where their lifetime is genuinely tab-specific.

Preserve existing behavior across tab activation and reopening. Do not introduce multiple Detail tabs or explicit linking features in this round.

## 5. Terminal placement boundary

Explicit terminal tabs must reference existing ShellIds.

Do not move terminal processes into Workspace yet.

Preserve the current terminal creation, ownership, closing and layout replacement behavior until L4.1d.

`PtyTab.owner` and `MissingShell.owner` may remain temporarily if required by the existing lifecycle implementation. If retained, their relationship to explicit tab placement must be clearly defined and tested.

Do not allow two independent placement authorities to disagree.

Do not reintroduce implicit terminal mirroring or sharing.

## 6. Input and rendering

Migrate all affected operations together:

- Open and close tabs.
- Active-tab selection.
- Tab cycling.
- Ctrl+G and existing shortcuts.
- Mouse tab selection and close actions.
- Tab menus.
- Panel splitting and closure.
- Rendering and hit rectangles.
- Session interaction focus.
- Panel zoom.

Recorded tab hit targets should use stable identities wherever practical.

A stale hit target must not activate or close an unrelated replacement tab.

Preserve existing tab order, labels, keyboard behavior and rendering.

## 7. Layout persistence

Preserve compatibility with existing layout.conf files and saved presets.

The current six-field pane format and accepted four-field legacy format must remain readable.

Do not persist runtime TabId, SessionViewId, SessionId or ShellId values.

Persist reconstructible tab descriptions, ordering and active position.

Preserve:

- Terminal executable configuration.
- MissingShell placeholders.
- Active terminal restoration.
- Existing default and additional Session tabs.
- Validation before replacing the current layout.
- Separation between layout parsing/validation and actual terminal process creation.

Invalid layout restoration must not mutate the existing workspace or spawn processes.

Do not introduce a new persistence format unless existing compatibility cannot reasonably be maintained. Report such a requirement before proceeding.

## 8. Implementation checkpoints

Keep the migration bounded:

### CP1 — Explicit tab structures

Introduce TabId, Tab, TabKind and TabStrip with focused identity and mutation tests.

Establish their invariants before migrating application callers.

### CP2 — Session tabs and inspection ownership

Replace ordinal-based Session tab identities with direct SessionViewId references.

Migrate view allocation, closure and focus handling.

### CP3 — Complete tab migration

Migrate Detail, Answer, System and Terminal tabs, active-tab state, menus, input dispatch, rendering and hit targets.

Remove superseded derived tab state.

Preserve terminal process lifetime.

### CP4 — Persistence and layout operations

Migrate save/restore, presets, splitting and closure to the authoritative explicit strips.

Verify legacy compatibility, terminal restoration and invalid-layout rejection.

### CP5 — Integrated verification

Run the full regression and acceptance checks.

Adapt checkpoint order where actual dependencies require it. Record material deviations.

Do not use an installed/swapped temporary tab state or introduce duplicate authoritative collections to bypass borrowing problems.

## 9. Verification

For intermediate checkpoints, use compilation, formatting and targeted tests.

Add focused regressions proving:

- Tab IDs remain stable when neighboring tabs close.
- A closed TabId cannot resolve to a newly created tab.
- Tab activation preserves independent SessionView state.
- Closing a Session tab does not remove its session.
- Stale mouse targets cannot activate replacement tabs.
- Terminal tabs remain independent and correctly placed.
- Terminal process lifetime is unchanged from the baseline.
- Existing tab cycling and shortcut behavior is preserved.
- Saved layouts retain tab order and active selection.
- Four-field and six-field layout files restore correctly.
- Failed terminal restoration preserves the appropriate placeholder.
- Invalid layout restoration leaves existing resources intact.

At the final checkpoint:

- Run cargo test --all-targets.
- Run strict all-target Clippy.
- Run cargo fmt -- --check.
- Build release binaries.
- Compare all eight established benchmark dumps.
- Verify test inventory and record binary size changes.

Reuse L4.1c.1 final verification artifacts as the starting baseline if the revision is identical. Do not unnecessarily rebuild and rerun an already verified baseline.

At most one targeted rerun for a known intermittent PTY failure. Do not reopen unrelated maintenance investigations.

## 10. Out of scope

Do not implement:

- Terminal parking or detachment.
- Terminal recovery menus.
- Workspace-owned terminal processes.
- Session retention and picker.
- Concurrent ingestion.
- Tab movement or drag-and-drop.
- Multiple windows.
- Background workspace server or IPC.
- Native gev integration.
- Terminal recording or workspace-aware model context.

## 11. Deliverables

Report:

- Final tab representation and ownership.
- Removed derived state.
- Tab, view and terminal identity relationships.
- Remaining terminal placement coupling.
- Persistence compatibility.
- Public API changes.
- Verification evidence.
- Binary size and source footprint.
- Prerequisites for L4.1d.

Update MAP.md, PLAN.md and the task record.

Commit coherent checkpoints and push the branch.

Stop at awaiting evaluation.

Do not merge into main or begin L4.1d.
