---
id: h4
status: done
base: f8d60d8
revision: 2
requests: [R1, R2]
evaluation: not-needed
related: [h3]
---

# Interpretation (current)

Scope: Add Follow and Pinned Detail bindings with per-pane viewport state, audit Session and Answer geometry, and fix localized interference.
Out of scope: Independent Session selection, multiple sessions, pinned Answer, pin persistence, shell or PTY redesign, native selection, and benchmark fixture changes.
Assumptions: A Detail tab is unique per pane. Pinning is scoped to the current session. Ordinary tab switching preserves the view, while tab close, pane close and layout replacement discard it.
Done when: Detail panes independently follow or pin live shared events and route input to their own viewport. Lifecycle, geometry and compatibility regressions pass, the Windows checks pass, and the roadmap and map are updated in an isolated commit.

# Plan

- [x] G1 (R1): Add pinned Detail views and isolate viewport geometry | tests: gevh 66 pass (local)
  - [x] S1: Bind Detail by event ID and route controls and scroll through pane-owned state.
  - [x] S2: Correct localized Answer and Session geometry interference and cover lifecycle and input with regressions.
  - [x] S3: Verify locally, update PLAN.md and MAP.md, and commit only H4.

- [x] G2 (R2): Move the glyph-only pin control to the right edge | tests: gevh 7 pass (local)
  - [x] S1: Update the toolbar and verify glyph placement, click routing, and pinned styling.

# Close-out

- Outcome: Done-when met. Detail pins track live event IDs and keep their own offset and wrap limits. Answer shares content selection and has local scroll geometry. Session navigation uses receiving-pane geometry.
- Verified: Windows focused viewport tests passed (7 gevh library). All-target tests passed (65 library, 1 gevh binary, 0 bench), formatting and strict Clippy passed, and the release build passed in both the worktree and the isolated milestone. The isolated headless Detail dump honored its initial scroll offset.
- Not verified: Interactive terminal session and non-Windows platforms. No remote is configured for CI or push.
- Deviations: None.
- Left over: Session retains a shared manual scroll position and a reusable Flow cache. Separate Session scroll positions and cache ownership are deferred.
- Acceptance: User approved and requested archival on 2026-12-12.
