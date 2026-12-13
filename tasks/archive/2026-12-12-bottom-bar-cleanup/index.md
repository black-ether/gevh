---
id: bottom-bar-cleanup
status: awaiting-evaluation
base: ccabfc8
revision: 1
requests: [R1]
evaluation: pending
related: [bottom-bar]
---

# Interpretation (current)

Scope: Remove obsolete bottom metric fields, frame timing, self CPU sampling, and clock-only redraws; preserve visible Detail elapsed updates and restore status/error visibility separately from selectors.
Out of scope: Top system metrics, benchmark measurements, existing unrelated source edits.
Assumptions: The user requests cleanup of the leftovers identified in the preceding reply.
Done when: No removed-metric bookkeeping or sampling remains, clock changes redraw only visible Detail content, and status feedback is visible without adding metrics to the bottom bar.

# Plan

- [x] G1 (R1): Remove obsolete bottom metric collection and preserve feedback | tests: gevh lib 75 pass (local), gevh main 1 pass (local), bench 0 pass (local)
  - [x] S1: Remove counters and sampling call chain, restrict clock redraws to visible running Details, and render status feedback separately.
  - [x] S2: Add regression coverage, run affected checks, and commit the isolated cleanup.

# Close-out

- Outcome: Done-when met. Removed frame/FPS/draw-time/process-CPU fields, initialization, sampling, and the draw-loop instrumentation. Clock refreshes now require visible running Details; status feedback has its own conditional row.
- Verified: gevh lib 75 pass (local), gevh main 1 pass (local), bench 0 pass (local); clippy with warnings denied, release build, and format check pass. Both new regression tests fail against the prior implementation. Source search finds no obsolete metric symbols.
- Not verified: Native terminal interaction; remote CI (no remote or CI configuration); fresh-session evaluation pending.
- Deviations: Preserved clock-driven elapsed updates in visible Details because those values still appear in the UI.
- Left over: Evaluation and acceptance; top metrics and benchmark-local timing remain in use.
