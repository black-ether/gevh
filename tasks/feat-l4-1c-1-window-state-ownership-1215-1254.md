# feat/l4-1c1 — Explicit WindowState ownership

- Agent: Coder S
- Started: 2026-12-15T12:54:31+08:00
- Completed:

Baseline: `4f4beca374c6b9aea9bc10c7d24eb5d77580f004` (L4.1b documentation tip, branch `l4-1a-session-ownership`).

## Report

<!-- filled at the final checkpoint -->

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

- [ ] Baseline captured: commit, release sizes, test inventory, eight benchmark dumps and hashes.
- [ ] `WindowState` owns the window-local layout/presentation/inspection fields; field audit classifies every `App` field.
- [ ] Callers migrated (App modules, `ui.rs`, tests, bench); no duplicate authoritative state; no unnecessary visibility widening.
- [ ] WindowState owns no session snapshot, reader, playback engine or projection (audit + focused test).
- [ ] Shared preferences versus window-specific display state distinguished; preference persistence unchanged.
- [ ] Remaining Workspace-to-window coupling documented, including terminal placement coupling deferred to L4.1c.2/L4.1d.
- [ ] Final gate: test --all-targets, strict clippy, fmt --check, release build, eight dumps identical, inventory preserved, size changes recorded.
- [ ] MAP.md, PLAN.md and this record updated with all deliverables including L4.1c.2 prerequisites.
- [ ] Branch committed and pushed; awaiting evaluation; no L4.1c.2 work.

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
