---
id: h1-1
status: active
base: c11c03e
revision: 1
requests: [R1]
evaluation: not-needed
related: []
---

# Interpretation (current)

Scope: Record the roadmap and reconcile shell ownership on layout replacement.
Out of scope: H1.2 onward and unrelated working-tree edits.
Assumptions: Shells opened as shared tabs remain available across panes and layouts.
Done when: Built-in and saved layouts release the old pane-owned shells, shared tabs remain usable, invalid restores leave state intact, and Windows checks complete.

# Plan

- [x] G1 (R1): Record the consolidation roadmap | tests: gevh 0 run (local, documentation only)
  - [x] S1: Record the roadmap and H1.1 acceptance criteria.
- [x] G2 (R1): Release pane-owned shells on layout replacement | tests: gevh 111 pass (local)
  - [x] S1: Reproduce retention across built-in and saved layout replacements with live PTYs.
  - [x] S2: Drop pane-owned PTYs after a successful replacement and preserve shared tabs.
  - [x] S3: Verify rejected restores and run the local Windows checks.

# Close-out

- Outcome: Done-when met. Replacement releases pane-owned PTYs and preserves shared tabs and the layout file format.
- Verified: Windows cargo test passed 56 tests in gevh and 55 in bench. Formatting, Clippy and the release build passed locally, including in an isolated copy of the staged code. Clippy in that copy reported the existing get-then-check warning in the pane-close test for both binaries. The two retention regressions failed before the fix.
- Not verified: Direct OS observation of child process exit and interactive input to a surviving shell after layout replacement.
- Deviations: None.
- Left over: H1.2 remains a separate decision because closing one shell shifts positional references. No remote is configured.
