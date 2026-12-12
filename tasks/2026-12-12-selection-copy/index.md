---
id: selection-copy
status: awaiting-evaluation
base: 0402a73
revision: 1
requests: [R1]
evaluation: pending
related: [text-selection]
---

# Interpretation (current)

Scope: Correct copy-on-release, selection keyboard priority, and the embedded-shell interrupt instructions.
Out of scope: Changes to shortcut configuration or PTY input encoding.
Assumptions: Retain Ctrl+Shift+C as a selection copy alias when the chord is unassigned.
Done when: Valid release copies and preserves the highlight, Ctrl+C copies an active selection and otherwise follows configured global routing, and a documented quit rebind allows Ctrl+C to reach an embedded shell.

# Plan

- [x] G1 (R1): Correct selection copy and quit routing | tests: gevh 71 pass (local)
  - [x] S1: Queue clipboard copies on release and reserve plain Ctrl+C only while selecting.
  - [x] S2: Cover mouse release, repeated copy, global quit, and configurable shortcuts.
  - [x] S3: Document the shell interrupt procedure and verify the staged revision.

# Close-out

- Outcome: Done-when met.
- Verified: Four focused selection tests and 71 all-target tests passed locally on Windows (70 library, one main, zero bench). Format check, strict all-target Clippy, and the release build passed on the isolated patch.
- Not verified: Interactive receipt of the OS clipboard payload. Linux and macOS were not exercised.
- Deviations: None.
- Left over: Fresh-session evaluation. No Git remote is configured.
