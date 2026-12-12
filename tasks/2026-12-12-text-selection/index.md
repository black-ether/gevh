---
id: text-selection
status: awaiting-evaluation
base: b079bb1
revision: 1
requests: [R1]
evaluation: pending
related: [h4]
---

# Interpretation (current)

Scope: Visible text selection in Shell, Detail, Feedback, and Request.
Out of scope: Session, off-screen ranges, gesture extensions, and persistent clipboard state.
Assumptions: Copy targets the outer terminal clipboard through OSC 52.
Done when: Dragging and copying respect pane ownership, visible cell geometry, and existing controls, with focused regressions and the requested Rust checks.

# Plan

- [x] G1 (R1): Select and copy visible pane text | tests: gevh 71 pass (local)
  - [x] S1: Register text geometry and implement selection over rendered cells.
  - [x] S2: Route mouse and keyboard gestures and send copied text through the terminal.
  - [x] S3: Add regressions, document limitations, and run checks.

# Close-out

- Outcome: Done-when met.
- Verified: gevh 71 tests passed locally on Windows (70 library, one main, zero bench). All five focused regressions, fmt check, strict all-target Clippy, and the release build passed. The all-target suite and build checks also passed on HEAD plus the staged feature patch in isolation.
- Not verified: Interactive clipboard receipt in Windows Terminal, or execution on Linux and macOS. No CI is configured.
- Deviations: The previous default global quit binding intercepted Ctrl+C in live shells. The live PTY now receives the interrupt, and the quit binding retains its behavior elsewhere.
- Left over: Fresh-session evaluation. No Git remote is configured for push.
