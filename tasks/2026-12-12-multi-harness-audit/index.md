---
id: multi-harness-audit
status: active
base: 93496e7
revision: 1
requests: [R1]
evaluation: not-needed
related: [session-data-audit]
---

# Interpretation (current)

Scope: Compare local gev, Codex and Claude Code session records against the intended Execution and round Context projections.
Out of scope: Adapters, profiles, production integration, UI implementation and external model requests.
Assumptions: Use existing user records read-only. Use the existing gev loopback stub with synthetic text to verify capture and retain its logs locally.
Done when: MULTI-HARNESS-AUDIT.md provides reproducible record references, separates observed from reconstructed facts, compares sources and proposes an adapter boundary, capabilities, shared model and first slice.

# Plan

- [x] G1 (R1): Investigate local records from three harnesses | tests: audit 3 pass (local), gev loopback 2 pass (local)
  - [x] S1: Read the gev session audit and locate local rollout and project records.
  - [x] S2: Verify gev loopback retention and inspect Codex and Claude schemas and evidence.
  - [x] S3: Write and verify the cross-harness report.

# Close-out

Outcome: The audit covers all three available sources and both projections.
Verified: Two gev loopback cases completed, with all three request sidecars matching captured bytes and hashes. Claude logical message vectors were verified against recorded hashes in four sampled files. Audit checks cover source links, requested coverage and whitespace.
Not verified: Exact outbound requests for the sampled Codex and Claude files, and Claude subagent or compaction records.
Deviations: No retained gev session log was available at the start. Two synthetic sessions were captured against the existing loopback stub.
Left over: Offline import and projection are proposed follow-up work. The gevh repository has no configured remote.
