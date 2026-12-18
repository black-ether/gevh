# Q4.0b — Cross-Harness Round Normalization

## Task Record

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-18 13:18 +08:00
Completed: 2026-12-18 14:00 +08:00

## Report

- Outcome: done.
- Reference brick counts, before → after:
  - Codex greeting `01a28733-5431-73d1-907a-24de21216405`: 8 Execution slots → **1 inference brick / 1 group** (underlying activities unchanged at 8; brick owns 7 message activities: 4 instruction, 2 user, 1 final answer).
  - gev greeting `18f23beb4b641d3c`: 1 Execution slot → **1 inference brick / 1 group** (underlying activities unchanged at 1; no separate message activities exist).
  - `tests/fixtures/codex.jsonl`: 169 activities → 147 Execution bricks / 42 model groups (all 169 activities still resolvable and independently accessible).
- Grouping rules:
  - One brick per existing `Kind::Model` round using its stable model activity ID; no fabricated boundaries or content.
  - Assistant message activities with exactly one `Link::Parent` to a model round belong as `Output` to that producing round; prerequisite ownership wins over later input reuse.
  - `Instruction` and `User` activities belong as `Input` to the earliest execution-order round whose `Round.inputs` contains a reliably unique matching occurrence, reusing `owns_input` (same line/role/reference plus folded base-instruction record-line matching). If two activities claim the same occurrence, both remain standalone; unmatched messages remain standalone.
  - `Tool`, `Command`, `FileChange`, `Retrieval`, `Compaction`, `Child` and unassociated/ambiguous activities remain standalone bricks. Direct links to a model are exposed as related tool/activity relationships without absorbing those bricks; parallel tools remain separate inspectable bricks.
- Presentation / Detail / Copy:
  - A model round producing a `Role::FinalAnswer` renders `A` in Letter (Text) glyph mode; other model rounds retain the model indicator; status/evidence overrides remain; Execution mode name and Context projection/dots are unchanged.
  - Grouped Detail composes existing semantic document blocks. Base/system/developer/config/injected instruction sections are collapsed by default; conversational user messages, model progress/commentary, final answer and visible reasoning are expanded. Injected user text is labelled only for recorded injection markers (AGENTS.md/`<INSTRUCTIONS>`/skills/environment markers), preserving raw role otherwise. Unavailable content, evidence lines, gaps, model metadata, tokens and related calls stay visible.
  - Grouped ordinary Copy and Detail share the same `Document` blocks (`grouped_content`), expanded sections only, including off-viewport content, with no raw JSON or Activity-ID metadata; metadata-toggle Copy (`grouped_activity`) includes collapsed sections, member memberships, metadata, Evidence and relationship IDs. Per-activity Markdown APIs, full chronological Export and Context Markdown are unchanged.
- What changed / implementation locations:
  - `src/session/group.rs` (new): derived `WallProjection` (`bricks`, `groups`, `slots` alias map), input/output ownership, related activities, shared `owns_input`, grouped document composition support and deterministic projection/document tests.
  - `src/session/document.rs`: collapsed section support in shared blocks; `document::inference` composing grouped semantic input/output/reasoning/related sections using group ownership and retained-input occurrences.
  - `src/session/markdown.rs`: shared document writer and `grouped_content` / `grouped_activity` serialization; existing per-activity and Export serializers unchanged.
  - `src/app/workspace.rs`: `Projection` stores the derived `WallProjection`; `reproject` derives it once; `slot_in_wall`, `brick_slot`, `live_id` and brick/group indexing resolve through derived ownership.
  - `src/execution.rs`, `src/ui.rs`: final-answer model brick presentation and `A` glyph; grouped Detail (normal and metadata-expanded) and pinned-target resolution; tile/relationship rendering.
  - `src/app.rs`, `src/app/detail.rs`: selection/anchor/mode-toggle alias resolution with preferred Context occurrence restoration; Copy and detail progress resolve through ownership while individually pinned absorbed resources keep their original target.
  - `tests/fixtures/greeting-codex.jsonl` (new deterministic 8-activity greeting fixture) and targeted tests in `src/session/group.rs` and `src/app/round_normalization_tests.rs`; existing projection/playback/UI/copy tests adapted to projected slots.
- Preservation and compatibility decisions:
  - `Session.activities`, rounds, occurrences, links, adapters, recording formats and `SessionAccess` APIs are untouched; grouping is read-only and derived only on snapshot/reprojection changes.
  - Context rows, dots, inputs, origins and references are derived from the unchanged round model and verified invariant.
  - Live ingestion and playback reveal rounds transiently: before a round exists its input activities are standalone; when the round appears selection maps coherently to its owning brick, viewport anchors resolve through the alias map, and a pinned absorbed message remains pinned to its original activity/resource rather than being replaced by the brick or an unrelated target.
  - `live_id` prefers the newest running/content activity and resolves to its owning brick; playback forward/backward seeks and offline import/incremental ingestion produce identical wall projections.
- Verification:
  - Reference recordings manually checked with the derived projection (`activities=8, bricks=1, groups=1, members=[7]` for Codex; `activities=1, bricks=1, groups=1, members=[0]` for gev); no personal recordings were added to the repository.
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --all-targets -- -D warnings` passed.
  - `cargo test --locked --all-targets` passed: 567 unit tests passed (13 ignored), main bin 9 passed, integration duration terminal 1 passed, all other targets 0 failed.
  - Automated coverage added/updated for: both harness greeting brick counts and unchanged activity counts; multi-turn retained previous assistant ownership; tool-call-only rounds; parallel tools; commentary/Progress; failed/cancelled/incomplete rounds; ambiguous and unassociated messages; compaction/unavailable positions; live/offline equivalence; forward/backward seeking; selection, anchors, pins and mode switching; Context invariance; grouped Detail/Copy metadata conventions; unchanged per-activity access/full Export.
- Limitations:
  - The two external reference recordings are private and not committed; automated coverage uses the deterministic `greeting-codex.jsonl` and `gev/direct` fixtures, while the external references were verified locally only.
  - Codex base/developer harness text is classified as config/injected using recorded content markers and recorded role; unknown roles are preserved rather than guessed. gev response occurrences lacking `phase: final_answer` retain the model indicator pending semantic classification rather than fabricating a final-answer classification.
  - `gev` reasoning-content extraction remains out of scope and unchanged.

### Physical verification instructions

1. Run `cargo test --locked --all-targets` and `cargo clippy --locked --all-targets -- -D warnings`.
2. Deterministic visual check: `cargo run --release -- --session codex tests/fixtures/greeting-codex.jsonl`; verify one inference brick in Execution and `A` in Letter mode, then inspect Detail: base/harness/injected sections are collapsed, `hi` and the final answer are expanded, and Copy includes the expanded sections but no raw JSON. Repeat with `--session gev tests/fixtures/gev/direct/events.jsonl` and verify one inference brick.
3. Optional private reference check (not committed): run `cargo run --release -- --session codex <path-to-Codex-rollout>` and `cargo run --release -- --session gev <events.jsonl>` for the two reference paths in the prompt; confirm one visible inference brick each. Switch Execution/Context, pin an absorbed message before/after playback reveal, seek forward/backward, toggle metadata before Copy, and confirm per-activity access/full session Export remain available.

### Original prompt (verbatim)

# Q4.0b — Cross-Harness Round Normalization

Repository: `gevh`

Expected checkout: `C:\Users\ncode\scripts\gevh`

Branch: `q3-terminal-recording`

Starting revision: `956276b`

## Repository guard

Verify repository root, branch, HEAD and working-tree status before editing.

If this is not the gevh repository, stop immediately. Do not modify the sibling gev repository.

Follow AGENTS.md.

## Background

Q4.0a was completed and accepted.

Investigation reference:

`tasks/archive/audit-cross-harness-round-normalization-1218-1157.md`

The audit established that the existing shared session model already contains sufficient information for round normalization through inference identities, round occurrences and activity relationships.

Reference recordings:

- gev: `18f23beb4b641d3c`
- Codex: `01a28733-5431-73d1-907a-24de21216405`

Both are simple greeting interactions. Currently gev produces one visible model brick and Codex produces eight visible slots, despite both containing one inference round.

The desired result is one visible inference brick in both cases, preserving all underlying evidence.

## 1. Round projection

Normalize the current Execution wall through a derived presentation projection.

- One inference brick per existing model round, using its stable model activity ID.
- Associate assistant output activities with their producing inference using existing relationships.
- Associate instruction and user-message activities with the earliest reliably matching inference input occurrence.
- Reuse existing occurrence matching, including folded base-instruction matching.
- Previous assistant responses retain ownership by their producing inference when sampled again in subsequent rounds.
- Ambiguous or unassociated activities remain standalone.
- Do not fabricate inference boundaries or missing content.

Preserve standalone Tool, Command, FileChange, Retrieval, Compaction and Child activities.

Parallel tool calls remain individually inspectable.

Preserve recorded chronology and existing supported inference-before-tool relationships.

Do not change the underlying Session activities, adapters, recording formats or structured access APIs.

## 2. Presentation

For an inference producing a final answer, display `A` in Letter mode.

For other inference rounds, retain the existing model indicator pending semantic classification.

Preserve the existing Context inference dots and Context projection.

Do not rename Execution mode yet. A separate action-oriented Execution mode will be introduced later.

## 3. Grouped Detail

Compose inference Detail from existing semantic document resources.

The grouped view should retain access to:

- Model metadata, timing and token usage.
- System/base instructions.
- Developer instructions.
- Harness configuration and injected instructions where identifiable.
- User messages.
- Recorded reasoning and commentary.
- Tool-call relationships.
- Final answers.
- Evidence and unavailable-content markers.

Keep instruction and configuration sections collapsed by default. Show conversational input and model output expanded by default.

Distinguish injected instructions from actual human input only when supported by recording evidence. Preserve the recorded role otherwise.

Reuse existing presentation components where possible. Avoid a general Detail redesign.

## 4. Identity, selection and navigation

Introduce derived activity-to-brick ownership resolution.

Preserve:

- Stable model and activity identities.
- Session wall selection and viewport anchors.
- Detail Follow and pinned targets.
- Context/Execution mode switching.
- Relationships and navigation to underlying activities.
- Independent structured access to every original activity.

When live ingestion or playback reveals a round that absorbs previously standalone messages, maintain coherent selection and inspection.

Do not silently replace an individually pinned resource with an unrelated target.

## 5. Copy and Export

Use the shared semantic document formatting mechanism for grouped Detail and Markdown Copy.

Copy the expanded semantic sections, including content outside the viewport. Preserve existing metadata-toggle conventions.

Do not introduce raw JSON dumps into ordinary Copy.

Keep full chronological session Export and Q2.1 per-activity resource access unchanged.

## 6. Performance and compatibility

Derive grouped projections when the session projection changes, avoiding repeated grouping or history traversal during rendering.

Preserve consistent results across offline import, incremental live ingestion and playback seeking.

Do not modify storage paths, discovery, terminal recording or lifecycle mechanisms introduced during M1 and Q3.

## 7. Verification

Cover:

- Both greeting references produce one visible inference brick each.
- Underlying semantic activity counts remain unchanged.
- Multiple conversation turns and retained previous responses.
- Tool-call-only inference.
- Parallel tool calls.
- Intermediate commentary.
- Failed, cancelled and incomplete rounds.
- Unassociated or ambiguous message activities.
- Compaction and unavailable history positions.
- Live and offline projection equivalence.
- Forward and backward playback seeking.
- Selection, anchors, pins and mode switching.
- Context projection invariance.
- Grouped Detail and Copy.
- Unchanged per-activity access and full session Export.

Use deterministic fixtures for automated verification. Do not commit personal recordings.

## Out of scope

- New action-oriented Execution mode.
- Semantic tool and command classification.
- Glyph mode.
- Running animations.
- gev adapter reasoning-content extraction.
- Pi integration.
- Storage migration and temporary artifact cleanup.
- Changes to the gev repository.

## Report

Report the reference brick counts before and after, grouping rules, preservation of underlying activities, compatibility decisions, verification results and limitations.

Provide physical verification instructions.

Update only the task record. Do not modify MAP.md, PLAN.md or other permanent documentation without authorization.

Commit locally. Do not push or merge.

Stop after reporting.

### Requirements checklist

- [x] Derived Execution projection: one inference brick per model round, output/input ownership, earliest input match, retained previous responses, ambiguous/unassociated standalone.
- [x] Standalone Tool/Command/FileChange/Retrieval/Compaction/Child preserved; parallel calls inspectable; chronology/relationships preserved.
- [x] Inference final-answer `A` glyph in Letter mode; other inference model indicator retained; Context unchanged.
- [x] Grouped Detail from semantic document with collapsed instruction/config, expanded conversation/model output, injected distinction and evidence markers.
- [x] Activity-to-brick ownership resolution, selection/anchors/pins/follow/mode switch/live regroups and independent access.
- [x] Shared semantic document Markdown Copy expanded sections metadata conventions; Export and Q2.1 access unchanged.
- [x] Grouping derived on projection changes; offline/live/playback equivalence; deterministic tests; reference counts verified.
