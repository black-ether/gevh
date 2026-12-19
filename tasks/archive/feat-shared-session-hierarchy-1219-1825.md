# feat-shared-session-hierarchy-1219-1825

- Agent: Pi coding assistant
- Started: 2026-12-19 18:25:12 +0800
- Completed: 2026-12-19 18:53:00 +0800

## Report

- Outcome: done.
- What changed: Added presentation-independent Turn -> Round -> Execution hierarchy in `src/session/hierarchy.rs` with borrowed `TurnResource`, `TurnMessage`, `TurnState`/`TurnOutcome`, `ExecutionResource` and `UsageSummary`; extended `SessionAccess` (`turns`, `turn`, `turn_ids`, `executions`, `execution`, `execution_at`, `unassociated_activities`, `ambiguous_activities`, `usage_summary`, `usage`), `SessionInfo` (`turn_count`, `execution_count`), `RoundResource` (`reasoning`, `commentary`, `timing`, `duration`, `executions`, `parent_turn`, owned input/output activities, `usage_summary`) and `ActivityResource` (`owner_round_id`, `owner_round`). Extracted existing input/output ownership in `src/session/group.rs` into shared `activity_ownership` so hierarchy and wall use the same rules. Added focused tests in `src/session/hierarchy/tests.rs`; only the task record was updated outside source/tests.
- How: Turns preserve native IDs and line order, attach rounds by native turn membership, derive initial request and steering from user activities (or gev request inputs), attach steering through existing sampling-based input ownership, distinguish completed/failed/interrupted/open states and report recorded or timestamp duration and explicit usage summaries. Rounds keep existing model activity IDs and ordered inputs/outputs/reasoning/commentary, expose producing-round output/input activities and executions once per round, and preserve usage-only rounds with missing response gaps. Executions are Tool/Retrieval activities with invocation identity, arguments/result, timing/status, association/invocation/result evidence and zero-to-many linked Command children in existing execution order. Ownership uses native IDs, recorded/inferred Parent/RequestedBy links, producing output links and existing `owns_input` sampling membership; multiple conflicting links and duplicate input claims are marked ambiguous and left unassociated rather than inferred from adjacency or text. No recording format, persistent identity, discovery, terminal, layout or visible-window behavior changed.
- Verification: Focused `cargo test --lib session::hierarchy` passed (10 passed, 1 ignored); existing `session::group`, `session::content_tests` and `session::tests` passed. Private reference run with `GEVH_REFERENCE` passed hierarchy counts: 4 turns, 45 rounds, 39 executions, 41 commands; 39/39 executions owned by producing rounds, 36/41 commands owned under invocations, 5 unassociated Command activities, 0 ambiguous activities. `cargo fmt --all -- --check` passed; full `cargo test --all-targets -- --test-threads=4` passed (620 library passed, 14 ignored; 9 main; 1 duration_terminal). Strict `cargo clippy --all-targets --all-features -- -D warnings` exits nonzero only on pre-existing untouched findings: `src/session/codex.rs:273,571`, `src/app/shell_identity_tests.rs:145,151`, `src/session/group.rs:1395` (existing test helper), `src/app/round_normalization_tests.rs:873`.
- Left over: Pre-existing strict Clippy findings listed above were not changed. The private reference keeps 5 recorded command activities without a parent link; correlation was not forced and they remain independently accessible as unassociated activities (Q4.1c Code Mode extraction/correlation work). Hierarchy is not yet wired to visible walls/modes, as out of scope.
- Q4.1c integration points: `codex::reconcile_commands` and `semantic::tools` script matching produce the command `Link::Parent` records consumed by `ExecutionResource::commands`; improving Code Mode extraction there updates hierarchy ownership automatically. `ExecutionResource::commands_with_evidence`, `gaps`, and `SessionAccess::unassociated_activities`/`ambiguous_activities` expose unresolved or ambiguous associations without changing formats. Future Turn/Round/Execution wall modes can consume the borrowed resources directly without payload duplication.

## Original prompt

# Q4.1b — Shared Session Hierarchy

Repository: gevh  
Branch: `q3-terminal-recording`  
Baseline: `31f40fe`

Follow AGENTS.md.

## Context

Q4.1a established typed WallMode and independent per-mode inspection state.

The intended session hierarchy is Turn → Round → Execution, with Context retained as an independent view.

Hana's investigation established feasibility. The reference recording `01a26acf-6c45-7023-9420-3663a8ba3992` contains four turns, 45 rounds, 39 tool invocations and 41 shell commands.

This task establishes the shared hierarchy before changing the visible wall.

## 1. Hierarchy

Add a presentation-independent hierarchy derived from the existing Session snapshot.

**Turn**

- One unit of delegated work.
- Preserve native turn identity and chronological ordering.
- Include associated rounds, the initial user request, subsequent steering, outcome and available duration.
- Distinguish completed, failed, interrupted and open turns.
- Aggregate recorded round usage once per round.
- Represent missing usage and partial totals explicitly.

**Round**

- One model inference, using its existing model activity identity.
- Preserve ordered inputs, outputs, reasoning, commentary, usage, timing and evidence.
- Identify executions belonging to the producing round.
- Preserve rounds with usage but unavailable response content.

**Execution**

- One model-issued tool invocation, including gev retrieval.
- Preserve invocation identity, arguments, result, timing, outcome and evidence.
- Support zero, one or multiple associated command activities.
- Preserve late command completions under their originating invocation.
- Multiple commands within an invocation remain subordinate operations.

## 2. Ownership

Use existing native identities, round membership and recorded or inferred links.

- Previous outputs sampled again remain owned by their producing round.
- Tool results do not create additional executions when consumed by later rounds.
- Steering attaches to the next inference when sampling evidence establishes membership.
- Preserve unassociated and ambiguous activities through an independently accessible collection.
- Do not infer ownership solely from adjacency or text equality.

Reuse the existing correlation logic. Code Mode extraction improvements belong to Q4.1c.

## 3. Structured access

Extend SessionAccess with borrowed access to turns and executions alongside existing rounds and activities.

Support enumeration, identity lookup, parent/child relationships, usage summaries and associated evidence.

Existing activity, round, occurrence and raw-record access must remain compatible.

Keep hierarchy calculation outside rendering. Avoid unnecessary payload duplication.

## 4. Compatibility

Preserve current Execution and Context presentation during this task.

The hierarchy must work consistently with offline imports, incremental live snapshots and backward playback seeking.

Do not change recording formats, persistent session identity, discovery, terminal ownership or layout behavior.

## 5. Verification

Cover:

- Codex greeting: one turn, one round, zero executions.
- Codex multi-round sessions.
- gev NEED retrieval.
- Multiple turns, steering and interruptions.
- Parallel tool calls.
- Multiple commands within one invocation.
- Late results, missing responses and ambiguous ownership.
- Duplicate accounting and partial usage.
- Stable identities across incremental ingestion and playback.

The private reference recording has four turns, 45 rounds, 39 executions and 41 recorded commands. Report current ownership coverage and any unresolved associations. Do not force correlation to achieve those counts or commit private recordings.

Run targeted tests, formatting, strict Clippy and the full suite with `--test-threads=4`.

## Out of scope

- New visible wall modes or toolbar changes.
- Detail presentation redesign.
- Code Mode JavaScript extraction.
- Brief Markdown export.
- Glyphs and animation.
- New harnesses or dependencies.

Do not read or modify PLAN.md. Do not modify MAP.md or permanent documentation.

Commit locally according to AGENTS.md. Do not push or merge.

Report the hierarchy API, ownership rules, verification, unresolved associations and Q4.1c integration points. Stop after reporting.

## Requirements checklist

- [x] Presentation-independent Turn -> Round -> Execution hierarchy derived from Session snapshot
- [x] Turn: native identity/order, rounds, initial request, steering, outcome, duration, states, usage aggregation, missing/partial usage
- [x] Round: model activity identity, ordered content/usage/timing/evidence, executions, usage-only rounds preserved
- [x] Execution: tool invocation identity/args/result/timing/outcome/evidence, 0..n commands, late completions, subordinate commands
- [x] Ownership: native ids/membership/links, resampling ownership, no extra executions from consumed results, steering membership, unassociated/ambiguous collection, no adjacency/text inference
- [x] Reuse existing correlation logic; no Code Mode extraction work
- [x] SessionAccess: borrowed turns/executions, enumeration, identity lookup, parent/child, usage summaries, evidence, compatibility
- [x] Hierarchy outside rendering, no unnecessary duplication
- [x] Compatibility: offline imports, incremental live snapshots, backward seeking; preserve Execution/Context presentation
- [x] Verification suite covering listed cases; report reference recording coverage and unresolved associations
- [x] Targeted tests, formatting, strict Clippy (fails only pre-existing findings), full suite with --test-threads=4
- [x] Report hierarchy API, ownership rules, verification, unresolved associations, Q4.1c integration points
