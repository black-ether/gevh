# fix — Pane and tab lifecycle correction

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-22 12:02:44 +0800
Completed: 2026-12-22 12:20:11 +0800

## Report

- Outcome: done
- Implementation SHA: `aaaea543c43b48c2c4ac7c25a4cedef787d69902`
- Root causes:
  - Detail following fell back to `ws.default_session_id()` when no Session view remained, and `remove_session_record`/final-tab closure left pinned targets, viewport events, Flow caches, search state and text selection intact, so a closed session stayed visible/copyable through Detail.
  - `close_focused_tab` only closed a final Session tab (by converting it to an unbound Session view) and refused final Terminal/Detail/Answer/System tabs. Pane lifetime was entangled with tab existence/final-tab special cases, and automatic last-tab pruning reused the unbound Session tab instead of an explicit empty pane.
  - Layout persistence had no empty-pane representation and synthesized a fallback tab for degenerate strips.
- What changed:
  - Added explicit `pane::Kind::Empty` for an empty strip; closing any tab removes just that tab and leaves the pane/focus intact. Empty panes remain focusable, render an empty hint, support reopening Session/Detail/Shell content, and persist as an explicit `empty` pane state while legacy layouts still load.
  - Unified tab closure cleanup: last Session view closure purges dependent Detail/Answer state (pin, live/following event, Flow/cache, scroll/search target), active and closed search state for that session, and Detail selections; session record release remains tied to final-tab closure without remaining views, preserving workspace ownership for fallback closes and live monitoring. Multiple views of a session prevent premature release.
  - Removed default-session fallbacks from Detail/Answer/Search resolution; fixed pinned event resolution with no Session view; automatic terminal-session pruning closes the tab to an empty pane while retaining completed history records.
  - Final Terminal closure uses existing shared/private ownership and PTY termination; pane closure/quit semantics remain distinct.
  - Added focused permanent tests in `src/app/pane_lifecycle_tests.rs` and updated conflicting lifecycle expectations.
- How:
  - New empty state: `pane::Kind::Empty` derived from an empty `TabStrip`; persisted token `empty`; no dummy Session record, stale Detail target or hidden shell.
  - Release rule: last Session view closed → clear dependent view/cached state; record released only when closing the pane's final tab and no other Session view exists. Auto-prune retains records; explicit removal purges dependents.
- Verification (all Cargo with `--jobs 1`, main target):
  - Passed: `pane_lifecycle_tests` (8), `close_tests` (10), `layout_tests` (27), `session_metadata_tests` (8), `detail_tests` (10), `flow_detail_tests` (20), `lifecycle_tests` (5), `session_target_tests` (10), `workspace_tests` (10), `view_tests` (10), `retention_tests` (11), `content_access_tests` (22), `search_tests` (11), `automatic_tabs_tests` (12), `automatic_tab_lifecycle_tests` (6), `session_history_tests` (8), `terminal_recording_tests` (15), selected `shell_identity_tests` terminal/shared-close tests (3), and `codex_monitoring_tests::closing_final_external_session_tab_does_not_kill_harness_or_rebind_on_discovery` (1).
  - `git diff --check` clean. Modified files were formatted; repository-wide `cargo fmt --check` still reports pre-existing formatting drift in untouched `src/session/codex.rs` (reverted rather than mixed into scope).
- Manual Windows verification:
  1. Split a pane, open a shell, then Alt+W the pane's only tab: pane remains focused/visible as empty; shell process ends and no detached entry appears; `+` or Ctrl+G/Ctrl+D reopens content.
  2. Open a session with following Detail in another pane; Alt+W the final Session tab: Detail stops showing old content, copy rejected, search/results and text selection clear, bottom status blank. Repeat with pinned Detail: pin clears and old content disappears.
  3. Open two Session tabs of one session and a pinned Detail; close one tab: session and Detail remain. Close the last tab: Detail clears; other sessions/panes stay intact.
  4. Complete a recording while its manual view remains open: content/status persist. Save/restart layout with an empty pane: pane returns empty/focused and can open new content; older layout files still load.
- Time spent by phase (approx): entry/record + investigation/root cause 5m; empty state/tab closure/Detail purge implementation 7m; focused regression tests and existing-test alignment 7m; verification/record/commit 2m; total ~21m.
- Left over: no Notepad content, no shell tab configuration restoration (out of scope); no full regression suite or push/merge per instructions.

## Original prompt

Agent: pi (DeepSeek-V4.1-Flash-1214)

Started: 2026-12-22 12:02:44 +0800

## Original prompt

Follow Flowork.md.

# Q4-P6e — Pane and tab lifecycle correction

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Starting implementation: `c0fe2568723f0ecae0247b7a994f227538c88fae`
Closing record: `17952af`

## Observed defects

1. Detail continues displaying session data after the corresponding Session has been closed.
2. The final tab in a pane cannot consistently be closed, leaving stale or unwanted content visible.

## Objective

Separate pane lifetime from tab and resource lifetime.

A pane must remain a valid layout container when it has no active content.

This prepares the architecture for a future Notepad content type and fallback.

## Investigation

Inspect:

- Last-tab closure guards.
- Session removal and binding cleanup.
- Detail target resolution.
- Pinned and following Detail bindings.
- Default-session fallback paths.
- Terminal ownership and cleanup.
- Cached Detail documents, Flow state and text selection.
- Layout persistence assumptions concerning empty panes.

Identify the root cause of each observed defect.

## Expected behavior

Closing the last tab must be supported for Terminal, Session and Detail content.

Closing a tab must not implicitly remove its containing pane.

When the final Session view for a session is closed and the session is released:

- Dependent Detail views must stop displaying that session's content.
- Stale pinned and following targets must be cleared.
- Cached documents, Flow state, search results and selection associated with the released resource must no longer be accessible through those views.
- Bottom-bar session metadata must remain consistent with Q4-P6d.
- Other sessions and unrelated panes must remain unaffected.

A completed recording that remains open must retain its content.

Closing one of several views of the same session must not prematurely release the session.

Closing the final Terminal tab must follow the accepted shell ownership and PTY cleanup rules.

An empty pane must remain focusable and support opening new content.

Preserve the distinction between tab closure, pane closure and application quit.

## Empty-state architecture

Introduce or reuse a minimal, explicit empty-content state.

Do not implement Notepad in this task.

Do not represent an empty pane using a stale Detail target, dummy Session record or hidden live shell.

Ensure the empty-state representation can later host a Notepad fallback without another lifecycle redesign.

## Verification

Add focused permanent tests for:

- Closing the last Terminal, Session and Detail tab.
- Empty pane focus and reopening content.
- Closing the final Session view with following Detail open.
- Closing the final Session view with pinned Detail open.
- Multiple views sharing a session.
- Unrelated sessions remaining intact.
- Stale Detail copy, search and selection rejection.
- Terminal PTY cleanup.
- Empty-pane layout persistence compatibility.
- Existing bottom-bar status behavior.

Run focused lifecycle, close, Detail and layout tests.

Provide manual Windows verification steps.

## Scope boundaries

Do not implement shell tab configuration restoration yet.
Do not implement Notepad yet.
Do not change ingestion, semantic projection, ownership, wall grouping or bounded Flow architecture.
No new dependencies.
All Cargo compilation uses `--jobs 1`.
Reuse the main target directory.
No additional worktrees or targets.
No PLAN.md or MAP.md access or modification.
No full regression suite.
No push or merge.

Target duration: 15-20 minutes.

Commit locally and report exact implementation SHA, root causes, lifecycle rules, empty-state representation, regression results, manual verification steps, limitations and time spent by phase.

## Requirements checklist

- [x] Reproduce and establish root causes for stale Detail after session close and last-tab closure guard.
- [x] Support closing last Terminal, Session and Detail tab without removing pane.
- [x] Explicit minimal empty-content pane state (no Notepad, no stale Detail/dummy Session/hidden shell).
- [x] On final Session view closure/release clear dependent Detail content, pinned/following targets, cached document/Flow/search/selection.
- [x] Preserve open completed recording content; keep session alive while multiple views share it.
- [x] Terminal final-tab close follows shell ownership/PTY cleanup.
- [x] Empty pane focusable and can open new content.
- [x] Preserve tab closure vs pane closure vs quit distinction.
- [x] Bottom-bar status consistent with Q4-P6d.
- [x] Permanent focused tests for all listed scenarios.
- [x] Run focused lifecycle, close, Detail, layout tests with `--jobs 1` in main target dir.
- [x] Manual Windows verification steps.
- [x] Commit locally; report implementation SHA, roots, rules, empty state, results, verification, limitations, phase timings.
