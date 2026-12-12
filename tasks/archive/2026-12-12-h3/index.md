---
id: h3
status: done
base: 80e3e05
revision: 1
requests: [R1]
evaluation: not-needed
related: [h1-3]
---

# Interpretation (current)

Scope: Consolidate the application modules under one library target, fix the reported Clippy warning, and verify both binaries.
Out of scope: Benchmark correctness, viewport ownership, and behavioral changes.
Assumptions: H1.3 is provisionally accepted for this milestone. Existing worktree edits stay outside the milestone commit.
Done when: Both entry points use the library, the requested Windows checks and smoke tests pass, test inventory and size comparisons are recorded, and the milestone has its own commit.

# Plan

- [x] G1 (R1): Consolidate the application module graph | tests: gevh library 59 pass (local), gevh binary 1 pass (local), bench binary 0 tests (local)
  - [x] S1: Capture the pre-change test inventory and release sizes.
  - [x] S2: Move module declarations to the library, adjust visibility and fix the Clippy warning.
  - [x] S3: Run checks, compare inventories and sizes, smoke-test both binaries, and update PLAN.md and MAP.md.

# Close-out

- Outcome: Done-when met. The library owns the shared module graph and each binary retains its entry-point responsibilities.
- Verified: Windows formatting, all-target tests, strict Clippy, and release builds passed with and without the pre-existing edits. Before H3, bench ran 59 shared tests and gevh ran those 59 plus its first-launch test. After H3, the library ran 59, gevh ran 1, and bench ran 0. The unique test-name sets matched exactly.
- Verified: The release TUI rendered and quit through ConPTY. Bench completed live and stress timing and glyph-width reporting. The sampled split/detail dump matched the baseline.
- Verified: Windows release sizes with the same worktree edits grew from 1,620,992 to 1,645,056 bytes for gevh and from 987,136 to 999,424 bytes for bench. These small changes are consistent with changed cross-crate code generation.
- Not verified: Other platforms and remote CI. No Git remote is configured.
- Deviations: None.
- Left over: Benchmark correctness remains deferred. Viewport ownership was completed in H4.
- Acceptance: User approved and requested archival on 2026-12-12.
