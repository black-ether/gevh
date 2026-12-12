---
id: h1-2
status: awaiting-evaluation
base: 72fbee6
revision: 1
requests: [R1]
evaluation: pending
related: [h1-1]
---

# Interpretation (current)

Scope: Replace positional PTY shell references throughout the workspace with stable identities.
Out of scope: PTY internals, layout format, UI behavior changes, and H1.3 implementation.
Assumptions: The provisionally accepted H1.1 lifecycle is the baseline.
Done when: Shell removal preserves survivor identities and order, stale references cannot reach a new shell, and Windows regressions and verification pass.

# Plan

- [x] G1 (R1): Replace positional shell references with stable identities | tests: gevh 115 pass (local)
  - [x] S1: Migrate the shell store, tab state, PTY routing, rendering and layout cleanup.
  - [x] S2: Extend lifecycle regressions and cover removal order, stale references and surviving input.
  - [x] S3: Verify on Windows, update PLAN.md and MAP.md, and commit only H1.2.

# Close-out

- Outcome: Done-when met. Monotonic `ShellId` keys in a `BTreeMap` preserve creation order. Shell removal prunes that shell's close markers without rewriting surviving selections or markers.
- Verified: Windows focused shell and layout suites passed (2 and 8 tests). Full Windows checks passed in the worktree and with the H1.2 source isolated (58 gevh binary tests and 57 bench binary tests). Formatting and release build passed. Clippy passed with one pre-existing lint in the isolated pane-close test, reported for both binaries.
- Not verified: Unix PTYs and a manual terminal scrollbar drag.
- Deviations: None.
- Left over: H1.3 remains a narrower ownership-cleanup follow-up. Independent evaluation is pending. No Git remote is configured.
