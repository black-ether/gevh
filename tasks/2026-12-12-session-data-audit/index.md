---
id: session-data-audit
status: active
base: 47f9803
revision: 2
requests: [R1, R2]
evaluation: not-needed
related: []
---

# Interpretation (current)

Scope: Audit the current gevh working-tree session model against the adjacent gev checkout and existing local evidence.
Out of scope: Production changes, dependencies, daemon integration, and generating sessions or fixtures.
Assumptions: The request names a separate audit. Existing tasks and worktree edits are outside its scope. Use saved runtime evidence where raw session logs are unavailable.
Done when: SESSION-DATA-AUDIT.md covers the two models, representative evidence and gaps, execution and context projections, a shared event contract, selection and pins, offline replay and the first implementation task, with source references.

# Plan

- [x] G1 (R1): Audit session compatibility and report findings | tests: audit 3 pass (local)
  - [x] S1: Inspect the gevh model and the gev record emitters.
  - [x] S2: Locate existing records and select representative evidence.
  - [x] S3: Write the report and check source references, coverage and whitespace.
- [x] G2 (R2): Evaluate execution and context projections | tests: audit 3 pass (local)
  - [x] S1: Trace message assembly, history reuse and wall selection and pin behavior.
  - [x] S2: Document projection rules, shared identities and mode switching.
  - [x] S3: Recheck source links, requested coverage and whitespace.

# Close-out

Outcome: Audit delivered with six representative scenarios and evidence provenance. It covers execution and context projections and a shared model for offline replay. No retained raw gev session was found in the searched roots.
Verified: Audit source links, requested section coverage and report whitespace (3 local checks). No package tests were run for this documentation-only group.
Not verified: Replay against a retained provider session log, or any parallel tool workflow.
Deviations: Used saved runtime comparisons, test output and source assertions where original logs were unavailable.
Left over: Offline replay is a proposed follow-up. The repository has no configured remote.
