# feat/l4-1b — Session-qualified inspection

- Agent: Coder S
- Started: 2026-12-15T12:21:44+08:00
- Completed:

Baseline: `24a9cb1` (L4.1a documentation tip, branch `l4-1a-session-ownership`).

## Report

- Outcome:
- What changed:
- How:
- Left over:
- Binary size:

## Original prompt (verbatim)

# L4.1b — Session-Qualified Inspection

L4.1a provisionally accepted following reported verification and physical launch testing.

Continue from:

Branch: `l4-1a-session-ownership`

Revision: `24a9cb1` or its documentation-only descendant.

Read the L4.1a task record, current MAP.md and PLAN.md, and the relevant identity, view-binding and Detail sections of Hana's and Ether's design reports.

Where recommendations conflict, follow this assignment.

## 1. Objective

Make Session views and inspection references explicitly identify the session they inspect.

Remove implicit dependence on the globally current session from view-specific rendering, navigation and Detail resolution.

Preserve single-session operation and existing observable behavior.

## 2. SessionView binding

Add a SessionId binding to SessionView.

Every allocated Session view must identify its underlying session resource.

Migrate relevant operations to resolve the session through the receiving view:

- Execution rendering.
- Context rendering.
- Selection and activity lookup.
- Navigation and scrolling.
- Geometry preparation.
- Follow and live updates.
- Saved positions across display-mode changes.
- View-specific projection access.

Preserve independent view inspection state.

Do not duplicate session data or projections inside views.

Current-session accessors may remain where the operation genuinely concerns workspace-level current-session policy. They must not be used as an implicit substitute for a view's session binding.

## 3. Session-qualified inspection targets

Introduce a session-qualified target approximately equivalent to:

```rust
struct DetailTarget {
    session: SessionId,
    id: DetailId,
}
```

Use qualified references wherever an inspection target can outlive a particular projection or session replacement.

Audit:

- Detail pins.
- TextViewport targets.
- Saved selections.
- Wall anchors.
- SavedWall positions.
- Pending mapped reveals.
- Other stored activity or input references.

Bare DetailId values remain appropriate inside a session-owned projection or during strictly session-local resolution.

Do not unnecessarily duplicate SessionId where the containing structure already guarantees the identity boundary.

## 4. Resolution rules

Resolve the session identity first, then the activity or input identity within that session.

A target naming a missing session must never fall back to the current session.

A target naming an unavailable activity must retain the appropriate existing waiting or unavailable behavior.

Matching activity IDs in two sessions must never cause cross-session resolution.

Preserve playback seek and restart behavior.

## 5. Detail behavior

Preserve the accepted L4.0 interaction model:

- Unpinned Detail follows the last interacted Session view.
- Pinned Detail remains fixed to its qualified target.
- Live Detail uses the appropriate session's live target.
- Rendering and background updates do not steal interaction focus.

Do not replace Follow with permanent explicit linking.

Explicit linking UI and additional Detail modes remain future work.

## 6. Projection updates

SessionRecord remains the sole owner of its projection.

Projection changes must update only the views bound to the affected session.

Preserve selection, anchors and Follow behavior using the established L4.0 reset and reindexing rules.

Use a simple session-local revision counter if needed to identify projection changes. Do not introduce an observer framework or unnecessary cache infrastructure.

## 7. Recording replacement

L4.1b retains the current single-session replacement policy.

When the current recording is replaced:

- Bind affected views to the new session identity.
- Apply the existing replacement reset rules.
- Preserve mode, brick sizes and the established Follow policy.
- Prevent stale references from resolving against the new recording.

Do not implement retained sequential history yet.

Preserving pins to an old session after new registration belongs to L4.1e, when that old session actually remains in the registry.

## 8. Implementation checkpoints

Commit coherent changes independently:

1. Introduce qualified target types and migrate stored references.
2. Bind SessionView to SessionId.
3. Migrate rendering, navigation, Detail and projection resolution.
4. Verify recording replacement, playback and live-update semantics.
5. Integrated verification and documentation.

Adapt the order where Rust dependencies require it. Document material deviations.

## 9. Verification

Preserve the existing test suite and behavioral expectations.

Add focused tests proving:

- Every Session view binds to a valid session.
- Two views of one session share its authoritative projection.
- Identical activity IDs in two session records cannot cause cross-session resolution.
- A stale SessionId cannot resolve against a newly allocated session.
- Projection updates affect only views associated with the updated session.
- Detail follows the correct view and session.
- Pins remain correct across playback seek and restart.
- Recording replacement clears or resets stale inspection state according to existing rules.
- Closing every Session view leaves monitoring intact.

Use synthetic session records where necessary to test identity isolation. Do not enable concurrent production ingestion or retained-history behavior merely to construct tests.

For intermediate checkpoints, use compilation, formatting and focused subsystem tests.

At the final checkpoint:

- Run cargo test --all-targets.
- Run strict all-target Clippy.
- Run cargo fmt -- --check.
- Build release binaries.
- Compare all eight established benchmark dumps against 24a9cb1.
- Record test inventory and binary size changes.

At most one targeted rerun for a known intermittent PTY failure. Do not reopen unrelated investigations.

## 10. Out of scope

Do not implement:

- Multiple concurrent readers.
- Retained sequential history.
- Session picker.
- Explicit TabStrip or TabId.
- WindowState extraction.
- Terminal parking or detachment.
- Discovery policy redesign.
- Workspace server or IPC.
- Native gev integration.
- Terminal recording.
- Workspace-aware model context tools.

Do not introduce new public API changes without documenting the necessity and affected consumers.

## 11. Deliverables

Update the task record, MAP.md and PLAN.md.

Report:

- New identity and reference structures.
- Migrated callers.
- Remaining current-session accessor uses and their justification.
- Ownership and resolution invariants.
- Verification evidence.
- Any deviations or unresolved concerns.

Commit and push the development branch.

Stop at awaiting evaluation.

Do not merge into main or begin L4.1c.

## Checklist

- [ ] Baseline captured: release binary sizes, lib test inventory, eight `bench --dump` outputs/hashes at `24a9cb1`.
- [ ] `DetailTarget { session, id }` introduced and all stored inspection references migrated.
- [ ] `SessionView` binds `SessionId`; every allocation path binds valid session; replacement rebinds.
- [ ] View-specific rendering, navigation, selection, geometry, live updates and projection access resolve through the view's session.
- [ ] Detail resolution resolves session first, never falls back; missing session/activity behavior preserved.
- [ ] Projection updates affect only views bound to the updated session.
- [ ] Recording replacement rebinds affected views, applies reset rules and prevents stale resolution.
- [ ] Focused tests added for all verification bullets.
- [ ] MAP.md, PLAN.md and task record updated.
- [ ] Final gate: test --all-targets, clippy -D warnings, fmt --check, release build, eight dumps identical.
- [ ] Committed and pushed; awaiting evaluation.

## Log

### Checkpoint 1 — detailed target types and stored references

Introduced `DetailTarget { session: SessionId, id: DetailId }` in `src/app/detail.rs`
and migrated every stored inspection reference: `DetailView.pinned`, `TextViewport.event`,
`SessionView.wall_anchor`, and `SavedWall.selected`/`anchor`. `App::slot_id` and
`detail_id` return qualified targets; `target_event_index` and `slot_in_wall` resolve the
session first through `Workspace::get`, returning `None` for a missing session. Existing
tests updated to construct qualified expectations; no expectations relaxed.

Gate: `cargo check --all-targets` clean (one unused `get_mut` warning to be used in
checkpoint 3), `cargo fmt` applied, `cargo test --lib detail` 21 passed / 0 failed /
1 ignored.

### Checkpoint 2 — SessionView session binding

`SessionView` now carries `session: SessionId`; `Views::allocate(session)` requires it, so
every allocated view names its record. `App::sync_session_views` binds new views to the
workspace's current session, `App::slot_id` resolves its projection through the view's
session, and `App::view_record`/`view_session` expose the binding. Replacing the current
record (`managed::register` and the test-only demo-to-static `install_snapshot` path)
rebinds views bound to the old identity to the replacement, so no view keeps a stale
reference after replacement. `SessionId` gains a test-only constructor for the view
registry unit test; production allocation remains monotonic in `Sessions`.

Gate: `cargo check --all-targets` clean (two helper warnings resolved by checkpoint 3),
`cargo fmt` applied, `workspace_tests` 9 passed / 0 failed and `view_tests` 10 passed /
0 failed.

### Checkpoint 3 — view-resolved rendering, navigation, Detail and projection

Execution and Context rendering (`draw_wall_area`, `draw_input_references`, toolbar
controls), selection/navigation/geometry (`refresh_layout`, `refresh_view_geometry`,
`slots`, `move_sel*`, `toggle_wall_in`), Detail resolution (`detail_id`,
`target_event_index`, `detail_session`, `detail_input`, `open_imported_file`,
`prepare_detail`), Answer lookup/clock and live/playback projection updates now resolve
through `SessionView.session` and that session's record. `sync_session` rebuilds one
record and reindexes only its bound views; focus/input routing, follow updates, seek,
restart and managed polling use it. `restart_session` resets only the demo session's
bound views and clears only its Detail/Answer state; `register` resets only the replaced
session's views and qualified pins. Remaining current-session accessors are workspace
policy: main/bench snapshot, tab capability, demo prompt/clock, playback transport,
discovery/spawn flavour and bottom-bar fallback when no Session view exists. Test-facing
current projection accessors are `#[cfg(test)]` and production rendering no longer uses
them.

Gate: `cargo check --all-targets` clean, `cargo fmt` applied, full lib suite 281 passed /
0 failed / 10 ignored.

### Checkpoint 4 — replacement, playback and live-update semantics tests

Added `src/app/session_target_tests.rs` (9 tests, 300 lib tests total) using synthetic
second records inserted through a test-only `Workspace::insert_synthetic`:
view binding validity across allocation/replacement/reopen; shared authoritative
projection between two views; identical activity IDs resolving at distinct slots in two
sessions without cross-resolution; stale `SessionId` against a newly allocated session;
projection update reindexing only bound views; Detail follow and pin fixing to the
source view's session; pins surviving playback restart and seeks; recording replacement
rebinding affected views, clearing stale pins/viewports/positions while preserving mode,
brick size and Follow, and leaving an unrelated session's view untouched; closing every
Session view keeping a live session monitored. No production retention or concurrent
ingestion was enabled.

Gate: `cargo fmt` applied, `cargo test --lib session_target_tests` 9 passed / 0 failed.

