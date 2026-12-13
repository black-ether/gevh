---
id: detail-presentation
status: awaiting-evaluation
base: bddfc4c
revision: 1
requests: [R1]
evaluation: pending
related: [imported-session-fidelity]
---

# Interpretation (current)

Scope: Imported Detail presentation and interactions only.
Out of scope: Session normalization, other UI and new modes.
Assumptions: Workspace means the local launch directory.
Done when: Six equal-size comparisons against synthetic Detail and the previous import are available locally, evidence is expandable, links are validated and manual acceptance remains pending.

# Plan

- [x] G1 (R1): Restore activity-specific Detail presentation | tests: gevh 107 pass (local)
  - [x] S1: Compare synthetic and imported frames before changing the renderer.
  - [x] S2: Share presentation, validate file targets and collapse source evidence.
  - [x] S3: Test interaction and compare six rendered examples locally.

# Close-out

Outcome: Presentation correction implemented. Manual visual acceptance pending.

Verified: Windows gevh 107 pass (local isolated source, 104 library and 3 main), 108 pass (local working tree including an unrelated test). Formatting and strict all-target Clippy passed on the isolated source. Compared six 84 × 20 Detail frames with the original synthetic renderer and previous import. Synthetic cell text and styles were unchanged.

Not verified: Manual acceptance, external application launches, other platforms and remote CI. No Git remote is configured.

Deviations: The 171-activity reference has no file changes. The file example uses a supplemental local rollout.

Left over: Review the private comparison in target/detail-review/comparison.html on this machine. No private frames are tracked.
