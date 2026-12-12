---
id: session-ingestion
status: active
base: f22445d
revision: 1
requests: [R1]
evaluation: pending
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
- [ ] G2 (R1): Preserve round identities and correlate late records and relationships

# Close-out
