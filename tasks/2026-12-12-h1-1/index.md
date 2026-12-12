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
- [ ] G2 (R1): Release pane-owned shells on layout replacement
  - [ ] S1: Reproduce retention across built-in and saved layout replacements with live PTYs.
  - [ ] S2: Drop pane-owned PTYs after a successful replacement and preserve shared tabs.
  - [ ] S3: Verify rejected restores and run the local Windows checks.

# Close-out
