---
id: h1-3
status: active
base: 9bd3651
revision: 1
requests: [R1]
evaluation: not-needed
related: [h1-1, h1-2]
---

# Interpretation (current)

Scope: Consolidate tab closure, pane closure and layout replacement cleanup within App. Update the roadmap and map.
Out of scope: Subsequent milestones, benchmark and fixture changes, selection and clipboard implementation, and changes to layout format, PTY internals or viewport ownership.
Assumptions: H1.2 is provisionally accepted and its group matches Git history. Existing worktree edits belong to the user.
Done when: Ownership transitions release the intended shells, preserve survivor IDs, order and focus, clear invalid input targets, and leave the workspace intact on invalid restore. Focused regressions and the requested Windows checks pass and H1.3 has its own commit.

# Plan

- [x] G1 (R1): Consolidate workspace ownership cleanup | tests: gevh 119 pass (local)
  - [x] S1: Centralize layout reset and ownership cleanup at the existing mutation entry points.
  - [x] S2: Cover shared and pane-owned shell transitions, stale input targets and restore atomicity.
  - [x] S3: Verify on Windows, update PLAN.md and MAP.md, and commit only H1.3.

# Close-out

- Outcome: Done-when met. Tab and pane closure preserve the remaining shell selections. Layout replacement clears old pane state only after validation and retains shared shells in creation order.
- Verified: Windows focused app tests passed (34 in the gevh binary). Three stale-input regressions failed against the previous implementation. Full Windows checks passed in the worktree and with H1.3 isolated (60 gevh binary tests and 59 bench binary tests). Formatting and release build passed. Isolated Clippy reported the existing pane-close test lint in both binaries.
- Not verified: Unix PTYs and manual terminal interaction.
- Deviations: None.
- Left over: The existing App methods are sufficient for these transitions. Benchmark correctness and native pane-aware text selection and clipboard support are deferred. No Git remote is configured.
