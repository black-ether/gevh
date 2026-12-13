---
id: semantic-detail
status: awaiting-evaluation
base: 49d30e9
revision: 1
requests: [R1]
evaluation: pending
related: [semantic-activity, detail-presentation]
---

# Interpretation (current)

Scope: Connect the imported Execution wall, Detail and validated link targets to the typed activity view.
Out of scope: Ingestion, new adapters or modes, changes to the demo and unrelated UI.
Assumptions: Compare the local reference by its recorded activity counts and use synthetic examples for sharing.
Done when: All six categories use the projection, nested executions display independent metrics and multiline output, identity, evidence and interaction checks pass, and rendered examples are ready for manual review.

# Plan

- [x] G1 (R1): Render Execution and Detail from semantic activities | tests: gevh 119 pass (local)
  - [x] S1: Verify normalization against fixtures and the private rollout before replacing presentation parsing.
  - [x] S2: Connect the wall, Detail, metadata metrics and validated links to the typed contract and test each category.
  - [x] S3: Compare rendered frames locally, provide shareable examples and verify package and interaction checks.

# Close-out

Outcome: Implementation and local verification complete. Manual visual acceptance and independent evaluation pending.

Verified: Windows gevh 119 pass (local isolated source, 116 library, 3 main, 0 bench, 0 inspect). The working tree passed 120 including a pre-existing test. Formatting and strict all-target Clippy passed on both. ConPTY verified selection, tab changes, resize, mouse and keyboard Metadata toggles, multiline nested and shell output, and exit.

Verified: Seven projection tests passed before integration. Checked 46 messages, 45 models, 39 tools and 41 shells against the local reference. Compared 84 × 22 frames before and after, and checked the full rendered lines of 46 nested command outputs. Five chunks lacked exit codes. One had a nonzero exit inside a completed tool. Two supplemental file changes and fixture retrieval complete the comparisons. Synthetic excerpts in docs/SEMANTIC-ACTIVITY.md match the rendered terminal lines.

Not verified: Manual acceptance, external file launches, other platforms and remote CI. This checkout has no Git remote.

Deviations: The reference contains no Files or Generic activities. Used a supplemental local capture for Files and repository fixtures for Generic.

Left over: Review target/semantic-review/examples.html and the private target/semantic-review/comparison.html locally. Neither gallery is tracked.
