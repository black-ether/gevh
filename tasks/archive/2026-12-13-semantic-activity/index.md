---
id: semantic-activity
status: awaiting-evaluation
base: e676f51
revision: 1
requests: [R1]
evaluation: pending
related: [imported-session-fidelity, detail-presentation]
---

# Interpretation (current)

Scope: A typed, borrowed projection of existing session activities for headless consumers.
Out of scope: Renderer migration, changes to ingestion and identity, additional adapters, playback, live monitoring and Context mode.
Assumptions: Reprojecting by stable ID after an append is sufficient. Preserve native evidence through the existing session API.
Done when: All six categories expose consistent typed content and optional metrics, independent outcomes and late updates are verified against fixtures and local rollouts, and the contract has public synthetic examples.

# Plan

- [x] G1 (R1): Project typed semantic activities from session evidence | tests: gevh 114 pass (local)
  - [x] S1: Define the read-only projection and normalize common fields and category-specific content.
  - [x] S2: Test native shape differences, missing fields, incremental revisions, independent outcomes and evidence preservation.
  - [x] S3: Verify the private reference and supplemental file changes locally, document examples and run package checks.

# Close-out

Outcome: Done criteria met locally. Independent evaluation pending. The imported-session fidelity milestone remains unaccepted.

Verified: Windows gevh 114 pass (local isolated staged source, 111 library, 3 main, 0 bench, 0 inspect). The working tree passed 115 including an unrelated test. Both passed formatting and strict all-target Clippy. Seven semantic tests include comparison of the 169-activity fixture with its original evidence and replay of late arrivals.

Private verification: Compared 171 activities against local source records and correlated usage. The reference had 46 messages, 45 model rounds, 39 tools and 41 commands. Verified one visible reasoning summary and 32 unavailable occurrences. The tool results held 46 execution chunks, including five without exit codes, 40 zero exits and one nonzero exit. Checked two file operations against a supplemental capture. No private content or capture paths are tracked.

Not verified: Other platforms and remote CI. No remote is configured.

Deviations: None. The supplemental capture covers file changes absent from the reference.

Left over: Independent evaluation. UI migration remains outside this task.
