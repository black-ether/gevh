---
id: status-line-removal
status: awaiting-evaluation
base: cb7d2e6
revision: 1
requests: [R1, R2]
evaluation: pending
related: [bottom-bar, bottom-bar-cleanup]
---

# Interpretation (current)

Scope: Remove the extra status row and all status-message state, formatting, assignments, and redraw bookkeeping. Keep dropdowns, shortcut hints, top metrics, and dedicated dialog validation errors.
Out of scope: Other existing source edits and changes to provider integration.
Assumptions: Operations previously reported only through the status line become best effort without a status message; dedicated dialog errors remain.
Done when: No status row consumes terminal space after startup or actions, no status_msg references remain, and affected tests and checks pass.

# Plan

- [x] G1 (R1,R2): Remove the status line and its backing code | tests: gevh lib 75 pass (local), gevh main 1 pass (local), bench 0 pass (local)
  - [x] S1: Remove rendering, status state and producers, obsolete redraws, and status-only locals; update documentation.
  - [x] S2: Replace obsolete status tests with row-allocation regression coverage, verify source references and affected targets, and commit isolated changes.

# Close-out

- Outcome: Done-when met. Removed status row allocation/rendering, App status_msg state, all producers and message formatting, the status-only workspace/resize locals, and the clipboard error redraw. Dedicated dialog validation remains.
- Verified: gevh lib 75 pass (local), gevh main 1 pass (local), bench 0 pass (local); clippy with warnings denied, format check, and release build pass. Row allocation regression fails against the previous implementation. Source search confirms no status_msg references or message producers remain.
- Not verified: Native terminal interaction; remote CI (no remote or CI configuration); fresh-session evaluation pending.
- Deviations: None.
- Left over: Evaluation and acceptance. Operations formerly reported only through status messages now remain best effort without on-screen feedback; dedicated shell/layout dialog validation is preserved.
