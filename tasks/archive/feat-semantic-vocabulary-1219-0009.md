# Unified Semantic Vocabulary and Round Detail

## Report

Outcome: done.

What changed:
- Added the six shared presentation categories (Thinking, Action, Tool Result, Harness Input, User Input, Agent Feedback) in the semantic layer and applied them consistently to inference Detail, standalone activity Detail, Context Detail, Copy and Markdown Export. Native roles, labels, Kind, identities, relationships, evidence and raw records remain available through structured resources and Metadata.
- Reworked the shared semantic document formatter to remove duplicate Input/Command and Result/Output sections, omit empty `exec · ()` headers, fold low-value metadata into its related Action/Tool Result section, and preserve distinct calls, subprocess executions, arguments, outputs and errors.
- Added a shared harness `DisplayPolicy` separate from classification: Codex shows Agent Feedback and Actions expanded, collapses Harness Input, collapses lengthy Tool Results/Thinking, renders unavailable reasoning as a compact metric and keeps recorded summaries accessible; gev keeps conversational content expanded and applies length-based collapse to Thinking, Harness Input and Tool Results. Existing mouse/keyboard disclosure and per-view expansion overrides are preserved.
- Inference Detail now emphasizes newly introduced inputs and the inference's own outputs; previously retained inputs/outputs move to a compact collapsed `Previous Context` section using earlier-round membership evidence (source line/reference/role/content identity), never text equality. Retained progress/final messages are labelled as Agent Feedback, not Retained input. The Context projection and its complete input membership are untouched; Context copy/Export stay complete.
- No ingestion, authoritative round-membership, storage, wall-mode, settings or adapter redesign was needed. gev request-local copies without cross-round references remain explicit as recorded inputs rather than guessing retention from equal text.

How:
- `src/session/semantic.rs`: `Category`, presentation labels, message classification, injected/config text evidence helpers.
- `src/session/document.rs`: `DisplayPolicy`, shared block formatter and round-local inference document with Previous Context, duplicate suppression and compact unavailable handling.
- `src/session/markdown.rs`: category vocabulary in activity/round/occurrence headings and metadata, complete chronological Export and expansion-aware Copy.
- `src/execution.rs`, `src/ui.rs`, `src/app/detail.rs`: category presentation titles, policy-aware Detail rendering, Copy summaries and preserved disclosure state.
- Regression coverage in `src/session/group.rs`, `src/session/content_tests.rs`, `src/app/round_normalization_tests.rs`, `src/app/content_access_tests.rs` and updated existing expectations.

Verification:
- `cargo test --lib --quiet -- --test-threads=4`: 598 passed, 13 ignored, 0 failed.
- `cargo test --test duration_terminal --quiet`: passed.
- `cargo fmt -- --check` and `git diff --check`: clean.
- Verified greeting and multi-turn tool fixtures for naming, duplicate suppression, visible progress, harness defaults, Previous Context collapse/expand, disclosure mouse/keyboard, off-viewport Copy and complete Export.
- Some pre-existing terminal/PTY timing tests are flaky under high parallel load; each failing test passed when rerun individually.

### Before/after Detail examples

Simple greeting (Codex `greeting-codex.jsonl`; gev uses the same labels):

Before:
```text
──── Base instructions · collapsed ────
──── Harness configuration · developer · collapsed ────
──── Injected instructions · user · collapsed ────
──── Harness configuration · collapsed ────   (unavailable additional_tools)
──── User message ────
hi
──── Final answer ────
Hello! What would you like to work on?
```

After:
```text
──── Harness Input · base instructions · collapsed ────
──── Harness Input · configuration · collapsed ────
──── Harness Input · configuration · collapsed ────
──── Harness Input · configuration · collapsed ────
──── Harness Input · unavailable · collapsed ────
──── Harness Input · injected instructions · collapsed ────
──── User Input ────
Native role · user · Evidence · Inferred · line 9
hi
──── Agent Feedback · final answer ────
Native role · assistant · Evidence · Inferred · line 10
Hello! What would you like to work on?
```

gev greeting uses `Harness Input · system instructions`, `User Input`, and `Agent Feedback · assistant response` with the recorded system/user/assistant content.

Multi-round tool-using session (round after tool result):

Before:
- All reconstructed inputs were expanded, including the previous answer shown as `Retained input · assistant`; tool call/result occurrences produced nested `Input` plus `Result`/`Output` headers; reasoning and instructions used native labels; no distinction between new input and previous context.

After (default):
```text
──── Tool Result · collapsed ────
──── Previous Context · collapsed ────
──── Agent Feedback · final answer ────
answer two
```

After expanding Previous Context (also retained in Copy even when scrolled off-viewport):
```text
──── Previous Context ────
User Input ... question one
Agent Feedback · final answer ... answer one
User Input ... question two
Action ... cmd echo long
```

Left over:
- No blockers. Unrelated flaky terminal/PTY timing tests under parallel load were not modified; they pass individually. Existing untracked files in the checkout were left untouched.

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-19 00:09 +08:00
Completed: 2026-12-19 00:31 +08:00

## Original prompt (verbatim)

# Q4.0c/d — Unified Semantic Vocabulary and Round Detail

Repository: `gevh`

Expected checkout: `C:\Users\ncode\scripts\gevh`

Follow AGENTS.md. Verify the repository, branch, HEAD and working-tree status. Do not modify the sibling gev repository.

## Background

Q4.0b normalized cross-harness inference grouping. Physical inspection shows that Detail still exposes inconsistent native terminology, duplicated content and excessive retained context, particularly in Codex.

Reference investigation:
`tasks/archive/audit-cross-harness-round-normalization-1218-1157.md`

Inspect the existing semantic model, document formatting, round grouping and structured resource access mechanisms before implementation. Keep this assessment focused and continue directly into implementation.

## 1. Shared vocabulary

Establish six primary semantic categories:

- Thinking — recorded reasoning and reasoning summaries.
- Action — agent-requested or observed operations.
- Tool Result — command output, search results, MCP responses and other tool returns.
- Harness Input — system/developer instructions, tools, skills, configuration and harness-injected context.
- User Input — human messages and attachments.
- Agent Feedback — progress messages and final answers.

Use consistent presentation labels across gev and Codex.

Preserve native roles, record types, identities, relationships and evidence through structured access and Metadata. Distinguish injected instructions from human input only where justified by evidence.

Preserve unknown or unavailable information explicitly.

## 2. Remove duplicated and low-value presentation

Address the observed issues:

- Input and Command sections displaying the same command.
- Result and Output sections displaying the same returned content.
- Empty or redundant Tool call headers such as `exec · ()`.
- Agent progress messages labelled as Retained input.
- Isolated low-information sections that can be combined with related sections.

Use authoritative relationships and source evidence when deduplicating. Preserve genuinely distinct tool invocations, subprocess executions, arguments, outputs and errors.

Keep ordinary Detail readable through the existing shared semantic document formatter.

## 3. Harness-specific display preferences

Introduce a small shared display-policy mechanism with harness-specific defaults.

For Codex, prioritize visible Agent Feedback and Actions. Collapse lengthy Tool Results and Harness Input by default. Present unavailable reasoning compactly and preserve access to recorded reasoning summaries.

For gev, retain readable conversational content and apply appropriate length-based collapse rules to thinking, instructions and results.

Preserve independent mouse and keyboard section expansion. User expansion choices override defaults within the existing Detail view.

Keep policy separate from semantic classification. Do not introduce a new settings page or Pi adapter in this task.

## 4. Round-local Detail

The current normalized Execution view will become Round mode in Q4.1.

Its inference Detail should emphasize newly introduced inputs and the selected inference's own outputs.

Previously retained context should appear in a compact, collapsed Previous Context section.

Reuse existing occurrence membership, origin and evidence mechanisms. Do not infer retention from text equality alone or fabricate missing request boundaries.

Preserve the Context projection and its complete recorded/reconstructed input membership.

Do not rename or add wall modes yet.

## 5. Content access

Apply the vocabulary consistently to inference Detail, standalone activity Detail and Context Detail.

Preserve:

- Stable activity and round identities.
- Selection, pins, relationships and live/playback behavior.
- Structured resource access.
- Shared clean Markdown formatting.
- Independent Metadata and raw-evidence access.
- Complete chronological session Export.

Copy should reflect expanded semantic sections, including off-viewport content.

## 6. Verification

Use existing Codex and gev fixtures, supplemented by small deterministic cases where necessary.

Verify consistent naming, duplicate suppression, visible progress messages, harness-specific defaults, retained-context handling, disclosure interaction and Copy/Export completeness.

Include a before/after Detail example for a simple greeting and a multi-round tool-using session.

If implementation requires significant changes to ingestion or authoritative round membership, report that boundary rather than undertaking an unrelated redesign.

## Out of scope

New Execution mode, detailed command classification, glyphs, streaming transport, new harness adapters, storage changes and permanent documentation updates.

Commit locally with the task record. No push or merge. Stop after reporting.

## Requirements

- [x] Six shared semantic categories and consistent presentation labels across gev and Codex.
- [x] Preserve native roles, record types, identities, relationships and evidence; explicit unknowns.
- [x] Suppress duplicate Input/Command, Result/Output, empty tool headers and low-value sections.
- [x] Harness-specific display policy defaults, separate from semantic classification.
- [x] Round-local Detail with newly introduced inputs, own outputs and collapsed Previous Context.
- [x] Context projection membership and structured resource access preserved.
- [x] Vocabulary across inference, standalone activity and Context Detail; Copy/Export complete.
- [x] Verification with fixtures and deterministic cases; before/after Detail examples.
- [x] Local commit with task record; archive task before closing.
