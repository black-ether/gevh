---
id: bottom-bar
status: awaiting-evaluation
base: 3881ed5
revision: 1
requests: [R1, R2]
evaluation: pending
related: []
---

# Interpretation (current)

Scope: Replace bottom runtime metrics with provider, model, and profile dropdowns; preserve text/emoji indicator; archive other open tasks at user direction.
Out of scope: Live provider integration, model discovery, persisted selections, top system metrics.
Assumptions: Providers are Ollama and OpenAI; model is a selectable -- placeholder; profiles are p1, p2, p3.
Done when: All three selectors open, accept mouse and keyboard choices, dismiss cleanly, fit a 40-column terminal, and old bottom metrics are absent.

# Plan

- [x] G1 (R1,R2): Replace bottom metrics with dropdown controls and archive accepted tasks | tests: gevh lib 73 pass (local), gevh main 1 pass (local), bench 0 pass (local)
  - [x] S1: Archive existing tasks as requested and implement selectors using rendered hit rectangles.
  - [x] S2: Add rendering and interaction regression coverage, run affected package checks, and commit only task changes.

# Close-out

- Outcome: Done-when met; selectors accept mouse and keyboard input, and prior tasks are archived at user direction.
- Verified: gevh library 73 pass (local), gevh main 1 pass (local), bench 0 pass (local); clippy with warnings denied, format check, release build pass. Regression fails against the original bottom renderer. Resize and hit-testing covered on TestBackend at 40, 60, 80, and 120 columns.
- Not verified: Interactive native terminal behavior; remote CI (no remote or CI configuration). Fresh-session evaluation pending.
- Deviations: None.
- Left over: User acceptance and independent evaluation. Provider/profile selections are in-memory UI state; model remains --.
