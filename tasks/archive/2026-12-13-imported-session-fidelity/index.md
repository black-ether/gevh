---
id: imported-session-fidelity
status: awaiting-evaluation
base: ad9d57d
revision: 2
requests: [R1, R2, R3]
evaluation: pending
related: [execution-wall]
---

# Interpretation (current)

Scope: Local Codex fidelity through normalized activities, the Execution wall and human-readable Detail for both adapters.
Out of scope: Playback, live observation, interactive Context and Claude.
Assumptions: The supplied rollout is the private reference. Role labels follow source evidence.
Done when: Source and rendered coverage are verified, with stable existing IDs, structured Detail and workspace compatibility.

# Plan

- [x] G1 (R1,R2,R3): Restore conversational and execution fidelity | tests: gevh 105 pass (local)
  - [x] S1: Compare the reference rollout and existing normalized output without persisting private content.
  - [x] S2: Preserve and project recorded conversation and execution fields with stable IDs.
  - [x] S3: Format Detail and verify fixtures, private data, lint, formatting and release.

# Close-out

Outcome: Done criteria met locally. Independent evaluation pending.

Verified: Windows gevh 105 pass (staged source, 102 library and 3 main). The working tree also passed 106 tests, including one pre-existing user test. Strict all-target Clippy, formatting and release build passed. Compared source JSONL, both before and after normalized Execution projections, and selected activities in the actual TUI renderer using TestBackend. The private reference produced 171 activities. The 125 pre-existing activities kept their IDs, relative order and links. A second private completed rollout confirmed two recorded file changes with structured path and change data.

| Content | Reference source and presentation |
| --- | --- |
| User | Seven user-role messages across four turns, including one context message and six prompts. Before this change, text was available only through bounded round history and could be omitted entirely from Execution. Each source message now has a brick. |
| Instructions | One base instruction payload, also recorded verbatim as the first developer message. These two source records share one brick. The other 22 developer messages have their own bricks. No separate system-role message or full outbound request envelope was recorded. |
| Assistant | Twelve commentary messages and four final answers were retained as model outputs. They now have their own bricks, with Markdown rendering for final answers. |
| Reasoning | One visible summary and 32 records without visible reasoning text. The summary is displayed and the other records report its absence. Encrypted payloads are source evidence only. |
| Tools | 39 named calls and 39 results were retained. Detail now displays arguments, scripts and result text without the surrounding JSON envelope. Tool input stays distinct from the recorded commands it may have requested. |
| Shell and files | 41 recorded shell activities. Normalization previously lacked command arguments, working directory, parsed path and output; the source fields now reach Detail alongside exit codes and duration. The reference contains no explicit FileChange events. Modification details were verified with the supplemental rollout and a synthetic regression. |

Not verified: Other platforms, remote CI and terminal clipboard receipt. The repository has no Git remote or CI configuration.

Deviations: The rollout records role, content and relationships at different evidence levels. Execution shows observed messages by role, and inferred model membership remains marked separately. Imported file paths are inert because the source does not establish a safe association with the running workspace.

Left over: Playback, live observation, interactive Context and Claude remain deferred.
