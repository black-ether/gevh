---
id: execution-wall
status: awaiting-evaluation
base: e8a439d
revision: 2
requests: [R1, R2]
evaluation: pending
related: [session-ingestion]
---

# Interpretation (current)

Scope: Explicit local imports in the interactive Execution wall and Detail.
Out of scope: Context UI, discovery, live updates and runtime control.
Assumptions: One immutable finalized session per invocation.
Done when: Both fixtures navigate with accurate identities, outcomes, evidence and inert content, both sources preserve the workspace layout and controls and Windows checks pass.

# Plan

- [x] G1 (R1): Project normalized activities and evidence for inspection | tests: gevh 96 pass (local)
  - [x] S1: Map activity kinds and recorded outcomes and format available Detail data.
  - [x] S2: Check fixture counts, outcomes, relationships and unknown values.
- [x] G2 (R1): Connect CLI, wall and workspace and verify interaction | tests: gevh 100 pass (local)
  - [x] S1: Load local sessions before terminal initialization and isolate demo controls.
  - [x] S2: Exercise both adapters, selection, pinning, navigation, layout and shell compatibility.
  - [x] S3: Verify Windows targets, release build and documentation.

- [x] G3 (R2): Restore workspace compatibility and improve imported Detail | tests: gevh 103 pass (local)
  - [x] S1: Reproduce layout divergence and test shared preferences and safe legacy fallback.
  - [x] S2: Restore toolbar and dropdowns and prioritize readable content over raw metadata.
  - [x] S3: Verify interactive relaunch, regression tests, formatting, lint and release build.

# Close-out

Outcome: R1 and R2 met locally. Visualization provisionally accepted. Independent evaluation pending.
Verified: Windows gevh 103 pass (local staged source, 100 library, 3 main, 0 bench, 0 inspect). Working tree 104 pass (local including one pre-existing test). Formatting, strict all-target Clippy and release build passed. Windows ConPTY release launches verified demo resize, Codex restore and resize, gev reopen and demo reopen with normal exits. Regression tests cover controls, layout fallback, legacy preferences, pins, content and timing.
Not verified: Other platforms, private rollouts, end-to-end system clipboard receipt or remote CI. No Git remote or CI configuration.
Deviations: G3 supersedes the G2 separate layout file. Existing shared preferences win. Legacy files remain untouched.
Left over: Static snapshots only. Imported configuration and editing remain placeholders. Saved demo-only panes show Detail or Session during import.
