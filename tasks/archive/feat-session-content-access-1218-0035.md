# feat: Structured Session Resource Access and Markdown Serialization

Agent: pi (DeepSeek-V4.1-Flash-1214)

Started: 2026-12-18T00:35:41+08:00
Completed: 2026-12-18T00:49:11+08:00

## Report

- Outcome: done.
- What changed: Added borrowed structured access in `src/session/access.rs` (`SessionAccess`, `ActivityResource`, `RoundResource`, `ContextOccurrence`, `OccurrenceResource`, `SessionInfo`, `Diagnostic`, `ContextDirection`) plus `Session::access()`, `Session::execution_order()`, and `Evidence::as_str()`; added shared on-demand Markdown serialization in `src/session/markdown.rs` (`MarkdownSerializer`) for activity/content, Context occurrence/content, all Execution activities, Context rounds, and all Context rounds; exposed workspace-identity access in `src/app/workspace.rs` (`Workspace::session_summary`, `Workspace::session_access`, `SessionRecord::content_access`) and routed `execution::wall_order` through the shared chronological order. Added focused tests in `src/session/content_tests.rs` and `src/app/content_access_tests.rs`; only the task record was updated (no permanent docs, UI controls, dependencies, or Pi/agent integration).
- How: The interface borrows the installed snapshot, enumerates lightweight activity resources in Execution order, resolves stable activity/round IDs, returns typed semantic content and individual fields without cloning histories, and keeps original activities distinct from round-specific retained occurrences. `ContextOccurrence` also exposes the existing Context origin/prior-retention semantics. The serializer reads semantic activities, occurrences, records and evidence directly; message Markdown is emitted verbatim, structured tool data is formatted readably, and fenced blocks choose a fence longer than any run of backticks in the payload. Formatting is on demand only.
- Supported fields / inventory: session source, session/thread IDs, title/repository/working_dir availability states, counts, workspace summary metadata; activity ID, kind, turn, status, timing (first/last observed, started/completed, duration + source, first token), model name, typed token usage, links with evidence, gaps, details/occurrences (role, line, content ID, evidence, phase, status, reference), records/observations with native fields, round membership/response/window/sampled-through/usage/gaps/ordered inputs and outputs, raw content and raw records, and full typed semantic `Content` (messages/reasoning, model inputs/outputs/response timing, tool calls/results/command chunks/script wrapper, shell command/argv/script/cwd/paths/exit/output, file changes/diffs/stdout/stderr, retrieval/compaction/child). Diagnostics are exposed as line/message records. Missing, unavailable and inferred values remain `Option`, `Evidence`, and gap states; provider remains only in raw gev session-start records and is not fabricated.
- Access examples: `let a = session.access(); let info = a.info(); for activity in a.activities() { let _ = activity.status(); } let field = a.activity(&id)?.model_name(); let round = a.round(&model_id)?; let occ = round.occurrence(ContextDirection::Input, 2)?; let md = a.markdown_activity(&id)?; let all = a.markdown_execution(); let ctx = a.markdown_context(); let ws_a = workspace.session_access(workspace_id)?;`
- Remaining limitations: provider (and any harness field outside the shared semantic model) is accessible only as raw evidence, not normalized; Detail-only presentation state (humanized labels, relation numbering, hidden duplicate model input/owned-output replacement, playback progress, viewport paging, file-link behavior) is intentionally not serialized, while its authoritative fields remain available through the interface. Context origin/prior is computed on demand by scanning rounds rather than cached; this is bounded for field retrieval and not on the render path.
- Q2.2 integration points: `Workspace::session_access(SessionId)` gives Copy/Export code presentation-independent content by workspace identity even without an open view; `MarkdownSerializer::activity(id)` and `markdown_execution()` cover complete Detail copy and full session export; `context_round`/`context_occurrence` cover Context views; `Session::access()` works for headless/imported snapshots. UI controls and clipboard/export wiring remain for Q2.2.
- Verification: focused `cargo test --lib session::content_tests` (9 passed) and `cargo test --lib app::content_access_tests` (4 passed); existing `cargo test --lib session::tests` (32 passed); full `cargo test --lib` passed on rerun (466 passed, 12 ignored; one earlier unrelated transient failure in `app::retention_tests::duplicate_registration_does_not_create_duplicate_readers_or_records` passed immediately in isolation); integration gate `cargo test --test duration_terminal` (1 passed); `cargo clippy --all-targets -- -D warnings` exit 0; `cargo fmt --all -- --check` exit 0; `git diff --check` clean. Bounded performance test on `tests/fixtures/codex.jsonl` (169 activities): 500 full enumeration + individual field lookup passes asserted under 2 s without serializing the session.

## Original prompt

# Q2.1 — Structured Session Resource Access and Markdown Serialization

Repository: gevh

Create branch `q2-session-content-access` from current main after Q1 migration is merged.

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Context

Gevh currently supports gev and Codex session recordings through a shared semantic model, incremental ingestion, workspace session ownership, Execution and Context projections, and Follow/Pinned Detail panels.

Q1 terminal engine migration is complete and unrelated to this task.

The next user-facing features are:

- Copy the complete Detail content as clean Markdown.
- Export all session activity content as clean Markdown.
- Eventually allow native gev agents to inspect individual session resources and retrieve individual parameters or complete content.

Pi harness research exists but production Pi integration is deferred. Do not introduce Pi-specific requirements into this implementation.

## Objective

Establish a reusable, presentation-independent session content-access interface and Markdown serializer.

Both humans and future native agents should be able to access the same authoritative session information without scraping rendered UI text or duplicating the semantic model.

## Relevant locations

Inspect the relevant portions of:

- `src/session/model.rs` — shared semantic model.
- `src/session/mod.rs` — ingestion and session interfaces.
- `src/session/gev.rs` and `src/session/codex.rs` — recorded information and evidence.
- `src/app/workspace.rs` — session resource ownership.
- `src/execution.rs` — chronological activity projection.
- `src/context.rs` — per-round context projection.
- Existing Detail construction and rendering paths in `src/app/` and `src/ui.rs`.
- `docs/SESSION-IMPORT.md` — evidence and recording limitations.

Locate the actual Detail content construction path before implementing anything.

## 1. Establish the existing information inventory

Determine which structured fields and content sources are already available for each activity type.

Cover identity, activity kind, timestamps, duration, model/provider, usage, tool arguments, results, relationships, content, metadata, diagnostics and evidence.

Identify information currently constructed only for the Detail UI.

Reuse existing authoritative types wherever possible.

Do not invent unavailable fields or convert inferred information into recorded facts.

## 2. Structured resource access

Provide a narrow reusable Rust interface that supports:

- Lightweight session summaries.
- Activity enumeration without cloning complete session content.
- Lookup by existing stable session and activity identities.
- Access to individual structured activity fields.
- Access to full activity content.
- Access to round-specific Context occurrences.
- Access to relevant evidence, diagnostics and relationships.

Keep structured values typed. Do not require consumers to parse Markdown or formatted UI strings to retrieve numeric or structured information.

Distinguish missing, unavailable and inferred information using existing semantic conventions.

Preserve the distinction between an original activity and a retained occurrence of its content in a specific inference round.

Do not create a generic database, query language, RPC protocol or agent tool system.

## 3. Markdown serialization

Implement reusable Markdown serialization for:

- Individual activity content.
- Individual Context occurrence content.
- Complete chronological Execution session content.
- Context rounds with their ordered input occurrences.

The formatter must operate on authoritative session data, not rendered terminal cells.

Preserve original Markdown, code, whitespace and meaningful line breaks.

Format structured tool arguments and results readably. Handle embedded Markdown fences safely.

Include meaningful metadata and evidence where appropriate, but exclude decorative UI elements, borders, navigation hints and viewport-dependent formatting.

Preserve unavailable-content markers.

Execution serialization must not omit activities because they are outside the visible viewport or hidden by the current presentation filter.

Context serialization must preserve round boundaries and retained-content repetition rather than silently deduplicating the input history.

## 4. Ownership and performance

Keep resource access independent of pane placement, active tabs and Detail pin/follow state.

A session without an open view must remain accessible through its workspace identity.

For live sessions, serialize a coherent snapshot of the available information.

Avoid cloning entire session histories for individual field access.

Perform formatting on demand, not during every render or ingestion update.

Do not introduce new dependencies unless demonstrably necessary.

## 5. Verification

Add focused tests using existing gev and Codex fixtures.

Verify:

- Stable identity lookup.
- Access to individual typed fields.
- Missing and unavailable information.
- Correct activity versus Context occurrence access.
- Markdown preservation, including nested code fences.
- Structured tool content formatting.
- Complete chronological serialization.
- Context round ordering and repetition.
- No UI artifacts in serialized output.
- Consistency between existing Detail information and the new interface.
- Snapshot behavior during incremental ingestion.

Use representative existing large session fixtures for a bounded performance check. Confirm that lightweight enumeration and individual field retrieval do not require full-session serialization.

Run focused tests and one relevant integration gate.

## Deliverables

- Reusable structured content-access interface.
- Shared Markdown serializer.
- Focused regression tests.
- Concise report showing supported fields, access examples, remaining limitations and integration points for Q2.2.

## Constraints

No Copy or Export UI controls yet. Those belong in Q2.2.

No agent tools, native gev integration, Pi integration, terminal recording or command classification.

Do not redesign the shared semantic model unless a concrete blocker is demonstrated.

Preserve existing Execution, Context and Detail behavior.

No MAP.md, PLAN.md, README.md or other permanent documentation changes.

Update only the task record.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Establish existing information inventory; locate Detail construction path
- [x] Structured resource access interface (summaries, enumeration, identity lookup, typed fields, content, Context occurrences, evidence/diagnostics/relationships)
- [x] Markdown serializer for activity, Context occurrence, complete Execution, Context rounds
- [x] Ownership and performance guarantees
- [x] Focused tests + integration gate + bounded performance check
- [x] Concise report with supported fields, examples, limitations, Q2.2 integration points

