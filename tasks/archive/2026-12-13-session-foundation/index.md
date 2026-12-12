---
id: session-foundation
status: done
base: 5458e0c
revision: 1
requests: [R1]
evaluation: complete
related: []
---

# Interpretation (current)

Scope: One headless import and inspection milestone.
Out of scope: UI, live integration and Claude reader.
Assumptions: One local snapshot per import.
Done when: Both projections work on the audit pair and sanitized rollout, Claude evidence fits, Windows tests and manual commands documented.

# Plan

- [x] G1 (R1): Import and inspect local sessions | tests: gevh 82 pass (local)
  - [x] S1: Sanitize samples and check Claude evidence semantics.
  - [x] S2: Implement shared projections, built-in readers and CLI.
  - [x] S3: Test Windows imports and edge cases, document coverage and update map and plan.

# Close-out

Outcome: Done-when met. Three snapshots yielded 151 activities and 45 model rounds.
Verified: gevh 82 pass (local Windows isolated index, 74 library, 1 main, 7 inspect, 0 bench). Working tree 83 pass (local) including one pre-existing test. Clippy all targets and formatting passed. Original and sanitized Codex projections agree on counts.
Not verified: Other platforms and remote CI. No remote configured.
Deviations: None.
Left over: Live ingestion remains a follow-up. Codex context remains partial, and nested command parent links plus imported Details pin binding need a later implementation task.
