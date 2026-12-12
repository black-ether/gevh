---
id: cleanup
status: awaiting-evaluation
base: baa1ba1
revision: 1
requests: [R1]
evaluation: pending
related: [h3, h4, multi-harness-audit]
---

# Interpretation (current)

Scope: Confirm and mechanically clean the seven audit findings, revisit five structural findings, and inspect synthetic session coupling read-only.
Out of scope: Session ownership, harness integration, modal or layout redesign, unrelated worktree edits.
Assumptions: Existing dirty files and deleted captures belong to the user; previous tasks awaiting evaluation remain untouched.
Done when: Bounded cleanup preserves current demo and benchmark behavior, requested checks run once, coupling findings are recorded, and only cleanup changes are committed.

# Plan

- [x] G1 (R1): Remove dead scheduling and clean visibility, rendering and documentation | tests: gevh 72 pass (local)
  - [x] S1: Confirm findings and apply mechanical changes with regression coverage.
  - [x] S2: Record deferred findings and bounded synthetic coupling inspection.
  - [x] S3: Run formatting, all-target tests and strict Clippy once; commit only cleanup.

# Close-out

- Outcome: Done-when met; see inspection.md for structural dispositions and coupling references.
- Verified: Windows cargo fmt completed; cargo test --all-targets passed (71 library, one main, zero bench); strict all-target Clippy passed. Checks cover the current working tree including preserved user edits.
- Not verified: Isolated committed revision, Unix, interactive terminal behavior, remote CI (no remote configured).
- Deviations: Initial checks caught a stray cfg(test) after constant removal; corrected it and repeated the requested checks once on the corrected code.
- Left over: Fresh-session evaluation of narrowed library visibility; deferred structural findings and future live observation requirement in inspection.md. No additional implementation.
