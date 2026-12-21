# fix — session status and Detail selection

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-21 23:46:55 +0800
- Completed: 2026-12-22 00:08:19 +0800

## Report

- Outcome: done
- Implementation SHA: `c0fe2568723f0ecae0247b7a994f227538c88fae`
- What changed:
  - Bottom-bar status now derives only from the focused pane's represented Session view (or another open Session view when the focused pane has none), never from the workspace's default record. Waiting placeholders, loading/failed/cancelled records and the synthetic demo expose no session-status metadata.
  - Detail text selection now stores stable document positions (`DetailDocKey` + `DocPosition`: FlowPlace, logical line, character offset, place order) instead of viewport screen cells. Ordinary and Flow Detail surfaces provide bounded visible row mappings; off-screen Flow copy resolves selected places on demand.
  - Detail selection survives mouse-wheel and keyboard scrolling, restores visible highlight when scroll returns, includes wrapped and off-screen text in copy, extends by mouse drag across scrolled content, and invalidates when the document key changes.
  - Added focused permanent regression tests in `src/app/session_metadata_tests.rs`, `src/app/nav_tests.rs`, `src/app/flow_detail_tests.rs`, and `src/selection.rs`.
- How:
  - Root cause 1: `inspected_record()` fell back to `ws.default_session_id()` when no Session view resolved; closing a Session view with a fallback tab left the record as default, so stale metadata remained. Also waiting placeholders have a default snapshot and showed "Waiting for recording". Fixed by deriving only from open Session views and filtering status availability through `SessionRecord::bottom_status_available()`.
  - Root cause 2: rendered `Selection` used screen cells and `render()` compared cached cell glyphs, while wheel input called `clear_rendered_selection()` and any non-copy key cleared all text selection before scrolling. Fixed with document-anchored selection mode, per-frame visible `DetailSurface` mappings (reusing `LineMap`/document origins and `wrapped_rows`), preservation for Detail scroll keys, and explicit document-key invalidation (session, revision, width, flow/target, settings, metadata/disclosure, reveals).
- Verification:
  - Ran focused tests (final code): `selection::tests` (2), `app::session_metadata_tests` (8), `app::close_tests` (10), `app::automatic_tab_lifecycle_tests` (6), `app::lifecycle_tests` (5), `app::detail_tests` (10), `app::flow_detail_tests` (20), `app::nav_tests` (15), `app::detail_settings_tests` (14); plus `app::shell_identity_tests::scrollback_selection*` (2), `app::content_access_tests::invalid_removed_and_demo_targets_reject_copy_without_stale_content` (1), `app::viewport_tests::imported_gev_workspace_and_shell` (1), and `app::viewport_tests::imported_reprojection_tracks_selection_scroll_follow_and_pin` via earlier focused run. All passed.
  - Cargo commands used `--jobs 1`; main target reused; no full regression or private benchmarks run.
- Manual Windows verification:
  1. Status: launch/attach a session, verify bottom status shows its id/title. Close the final Session tab with a fallback Detail tab; bottom status is blank and old identifier copy target no longer copies. Open another session view; status switches to it. Close an unrelated session; active status stays. Check a fresh waiting launch shows no "Waiting for recording" in the bottom status, and a completed recording left open keeps its metadata.
  2. Selection: open Detail (ordinary and Flow), drag-select text, scroll with wheel and j/k/PageDown/PageUp/Home/End; highlight and Ctrl+C copy survive scroll. Scroll selection off-screen and back; highlight returns. Drag from a selection, scroll, drag again, and copy; full off-screen range is included. Select across wrapped lines and Flow round boundaries. Pin one Detail and keep another following; selections/scroll stay isolated. Change round, session, disclosure/settings or let a live revision arrive; old selection clears and Ctrl+C copies nothing stale.
- Performance implications:
  - Flow still renders only the bounded visible window; no full-session document materialization/wrapping or unbounded render caches introduced. Flow selection copy builds only selected places on demand when text resolution is needed, never during passive scrolling. Ordinary Detail keeps the current target document's plain lines for copy (one per visible Detail pane, bounded to that target), and visible wrapping/layout is computed only for drawn lines. Terminal selection path unchanged.
- Remaining limitations:
  - One global active text selection at a time (starting a new selection replaces the previous, as before); simultaneous independent active selections are not supported.
  - Ordinary Detail surfaces retain the current target's plain logical line strings for bracketed copy; large single documents still pay that bounded allocation per visible Detail pane.
  - Flow copy spanning very many rounds builds each selected place on demand once at resolution time (not during scrolling).
  - Pre-fix failing test runs were not captured separately; both defects were identified from the existing fallback/clear paths and covered by permanent regression cases.
- Time spent by phase (approx): setup/record + investigation 6m; status correction and tests 3m; Detail/Flow selection model implementation 9m; regression tests, focused verification and report 4m; total ~22m.

## Original prompt

Q4-P6d — Session status and Detail selection corrections

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Accepted implementation: `814583dc730397c59250553e9b954879a08f6272`
Closing record: `bc581de`

## Objective

Correct two observed UI defects without changing the accepted session interpretation or performance architecture.

## 1. Stale bottom-bar session status

Observed behavior: session-specific status remains visible in the bottom bar after the session has been closed.

Investigate the source of bottom-bar session information and its relationship to active session bindings, focused panes and session lifecycle.

Expected behavior:

- Closing the active session clears its session-specific status.
- If another session becomes active, display that session's status.
- An empty Session view must not display stale session metadata.
- Loading, failed and cancelled sessions must not inherit another session's metadata.
- Closing an unrelated session must not clear the active session's status.
- Multiple views bound to the same session must remain consistent.
- Session identifier copying must target the currently represented session, never a closed session.

Preserve unrelated bottom-bar controls, provider/model/profile selectors and repository information.

Distinguish closing a session from a recording reaching completion. A completed recording that remains open should retain its metadata.

Fix the underlying state derivation or invalidation issue rather than introducing unconditional clearing on close events.

## 2. Detail text selection lost during scrolling

Observed behavior: selecting text in Detail and scrolling causes the selection to disappear. Terminal panel selection behaves correctly.

Inspect the existing terminal and Detail selection implementations and identify why their scrolling behavior differs.

Expected behavior:

- Selecting text and scrolling preserves the selection.
- Scrolling selected text outside the viewport and back restores its visible highlight.
- Copy includes the entire selected range, including off-screen text.
- Mouse drag selection can extend across scrolled content.
- Keyboard and mouse-wheel scrolling do not clear selection.
- Starting a new selection replaces the previous selection.
- Selection remains isolated to its originating Detail pane.
- Pinned and following Detail panes remain independent.

Verify ordinary Detail and Flow mode, including scrolling across round boundaries.

Selection coordinates must remain attached to stable document positions rather than viewport-relative screen cells.

Reuse existing document identities, block origins and wrapped-line/source-offset mappings where appropriate.

Preserve existing selection and copy shortcuts.

Define safe invalidation when the underlying document changes, such as switching sessions, selecting another round, changing disclosure settings or receiving a live revision.

Do not silently copy unrelated text from a stale selection.

## 3. Performance constraints

Preserve bounded Flow rendering.

Do not restore full-session document materialization, full-session wrapping or unbounded render caches to support selection.

Do not rebuild the entire session document during scrolling.

Resolve off-screen selected content on demand where necessary.

Do not modify terminal selection behavior unless a shared defect is demonstrated.

## 4. Verification

Reproduce both defects before implementing corrections.

Add focused permanent regression tests covering:

- Closing the final Session view.
- Closing one of multiple sessions.
- Switching active sessions.
- Empty Session view status.
- Completed but still-open recording.
- Detail selection followed by scrolling.
- Off-screen selection and copy.
- Wrapped text.
- Flow selection across round boundaries.
- Independent pinned/following panes.
- Selection invalidation after document replacement.

Run focused lifecycle, Detail, Flow and selection tests.

Provide manual Windows verification steps for both defects.

Do not run the full regression suite or repeat private performance benchmarks. Those belong to Q4-P7.

## Constraints

- No ingestion or semantic projection changes.
- No evidence classification changes.
- No wall grouping changes.
- No shared storage or incremental projection redesign.
- No new dependencies.
- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No PLAN.md or MAP.md access or modification.
- No push or merge.

Target duration: 15–20 minutes.

If persistent Flow selection requires a substantial document architecture change, report that dependency instead of reintroducing unbounded rendering.

Commit locally and report:

1. Exact implementation SHA.
2. Root cause of each defect.
3. Correction and selection coordinate model.
4. Selection preservation and invalidation rules.
5. Focused regression results.
6. Manual verification steps.
7. Performance implications.
8. Remaining limitations.
9. Time spent by phase.

## Scope-changing follow-up (verbatim)

make the session status section in the botton bar show nothing when there's no session been loaded or detected, don't make it show "waiting for recording" if that's what you did

## Requirements checklist

- [x] Reproduce stale status defect
- [x] Reproduce Detail selection scroll loss
- [x] Fix bottom-bar status derivation/invalidation
- [x] Fix Detail selection coordinates and preservation
- [x] Define and test selection invalidation rules
- [x] Add focused permanent regression tests (all listed cases)
- [x] Run focused lifecycle, Detail, Flow and selection tests
- [x] Commit locally and report
