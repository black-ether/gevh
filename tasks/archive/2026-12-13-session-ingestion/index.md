---
id: session-ingestion
status: done
base: f22445d
revision: 1
requests: [R1]
evaluation: accepted
related: [session-foundation]
---

# Interpretation (current)

Scope: Shared append-aware gev and Codex ingestion and inspection.
Out of scope: Monitoring, UI, demo, runtime and Claude.
Assumptions: One append-only source with unchanged sidecars.
Done when: Open prefixes retain identities and evidence, late data resolves conservatively, finalized replay matches offline imports and Windows checks pass.

# Plan

- [x] G1 (R1): Share byte ingestion and explicit finalization | tests: gevh 85 pass (local)
  - [x] S1: Move readers and projections into the library and delegate inspect.
  - [x] S2: Test byte replay, temporary EOF and malformed tails and update the map.
- [x] G2 (R1): Preserve round identities and correlate late records and relationships | tests: gevh 94 pass (local)
  - [x] S1: Replay fixture prefixes and add late, ambiguous and compaction regressions.
  - [x] S2: Materialize durable rounds and link tools and commands with evidence.
  - [x] S3: Update the contract and plan and run Windows verification.

# Close-out

Outcome: Done-when met locally. Accepted after focused verification of prefix identities, late correlation and finalized replay (18 session tests passed locally).
Verified: Windows working tree gevh 94 pass (local, 93 library including 18 session tests, 1 main, 0 bench, 0 inspect). Includes a pre-existing user test. Formatting, strict all-target Clippy, release build and release inspector fixture checks passed.
Not verified: Other platforms, clean checkout and remote CI. No remote configured.
Deviations: None. In-place response enrichment avoids merges and aliases.
Left over: Missing identifiers can limit inference. No sidecar retry, rotation handling, monitoring or interactive bindings.
