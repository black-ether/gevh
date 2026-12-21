# fix — session status and Detail selection

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-21 23:46:55 +0800
- Completed: TBD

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

## Requirements checklist

- [ ] Reproduce stale status defect
- [ ] Reproduce Detail selection scroll loss
- [ ] Fix bottom-bar status derivation/invalidation
- [ ] Fix Detail selection coordinates and preservation
- [ ] Define and test selection invalidation rules
- [ ] Add focused permanent regression tests (all listed cases)
- [ ] Run focused lifecycle, Detail, Flow and selection tests
- [ ] Commit locally and report
