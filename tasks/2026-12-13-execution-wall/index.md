---
id: execution-wall
status: active
base: e8a439d
revision: 1
requests: [R1]
evaluation: not-needed
related: [session-ingestion]
---

# Interpretation (current)

Scope: Explicit local imports in the interactive Execution wall and Detail.
Out of scope: Context UI, discovery, live updates and runtime control.
Assumptions: One immutable finalized session per invocation.
Done when: Both fixtures navigate with accurate identities, outcomes, evidence and inert content, demo and workspace behavior remain available and Windows checks pass.

# Plan

- [x] G1 (R1): Project normalized activities and evidence for inspection | tests: gevh 96 pass (local)
  - [x] S1: Map activity kinds and recorded outcomes and format available Detail data.
  - [x] S2: Check fixture counts, outcomes, relationships and unknown values.
- [ ] G2 (R1): Connect CLI, wall and workspace and verify interaction
  - [ ] S1: Load local sessions before terminal initialization and isolate demo controls.
  - [ ] S2: Exercise both adapters, selection, pinning, navigation, layout and shell compatibility.
  - [ ] S3: Verify Windows targets, release build and documentation.

# Close-out
