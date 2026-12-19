# Audit — Cross-Harness Round Normalization

## Report

Outcome: done (investigation only; no production, dependency, documentation, commit or push changes).

What changed: none. Added and archived only this task record.

How:
- Inspected both reference recordings and their sidecars, then ran the current `target/debug/inspect` for Execution and Context round 1 on both.
- Traced `src/session/{model,gev,codex,semantic,access,document,markdown}.rs`, `src/{execution,context,ui,app,app/workspace,app/detail,app/export}.rs`, and the Q2.1 task record.
- Inspected existing fixtures (`codex`, `window`, `context-window`, `gev/need`, `gev/direct`, `broken`), prior Codex rollouts (2-turn `ddb2-78e0-a2ed-0c30fa27c9de`, failed-turn `22e82deb`), and the ownership/response tests in `src/session/tests.rs` and `src/session/semantic/response/tests.rs`, without repeating the prior Context round-boundary audit.

Verification: read-only inspection and `inspect` projections only; no source files were edited. Surveyed `Session` activity/round/link output for both references and six fixtures.

Left over: none blocking. Decisions needed in Q4.0b are noted below (group Detail copy semantics, retaining full per-activity Export, whether the unified inference tile keeps the model dot or becomes a content glyph). No repository changes other than this record; no commits or pushes.

### 1. Side-by-side comparison of the reference recordings

| Recording | Current Execution wall | Proposed Execution wall |
|---|---|---|
| gev `18f23beb4b641d3c` | 1 slot: one `Model` round dot. Its Detail owns line 4 request inputs (`system`, `user`) and line 5 `assistant` output, plus model, duration 9165 ms, TTFT 1700 ms, and usage (376 input / 919 output / 908 reasoning). | 1 inference-round brick/slot, same model activity ID; same recorded inputs, output, model, timing, usage and evidence. |
| Codex `01a28733-5431-73d1-907a-24de21216405` | 8 slots: 4 `Instruction` bricks + 2 `User` bricks + 1 `Assistant` brick + 1 `Model` round dot. | 1 inference-round brick/slot, same model activity ID, owning all 7 recorded message activities and retaining access to instructions, injected AGENTS/skill text, user question, final answer, model, inferred timing, usage and evidence. Opaque `additional_tools` remains a Context unavailable position and raw record. |

Reference line ownership (Codex `11:30:17` rollout):

| Source line(s) | Recorded content | Current Execution slot(s) | Proposed owner |
|---|---|---|---|
| L1 session_meta + L4 matching developer message | Base instructions (folded into one `Instruction` activity; record on L1 and L4, detail on L1) | #1 Instruction | Inference round 1 brick |
| L3 `additional_tools` (`role: developer`, no body projected) | Harness tool configuration; opaque Context input 1 (`Unavailable`) | No Execution slot | Not a brick; round 1 input evidence/raw record only |
| L5, L6, L7 developer messages | Skills/agent instructions, multi-agent role and mode | #2–#4 Instruction | Inference round 1 brick |
| L11 user message | Injected AGENTS.md instructions (role `user`) | #5 User | Inference round 1 brick |
| L13 user message | `"hi"` user question | #6 User | Inference round 1 brick |
| L16 assistant message + L15 item_completion | `phase: final_answer`, `"Hi! What would you like to work on?"` | #7 Assistant (linked to model) | Inference round 1 brick |
| L17 `token_usage_record` | Model `gpt-6-luna`, 17,379 input / 14 output / 11,520 cached / 0 reasoning | #8 Model round 1 (also records L16 output) | Inference round 1 brick |

Codex model round 1 has 7 reconstructed inputs (`history:1`–`history:7`, L3–L13), output L16 (`final_answer`), and gaps `partial history only, outbound envelope unavailable`. `world_state`, `turn_context`, `thread_settings_applied` are recorded harness state but are neither model input occurrences nor activities; their raw records remain available. This recording has no reasoning item; reasoning output tokens are 0. Counting all underlying semantic activities stays 1 for gev and 8 for Codex; only the Execution wall projection collapses to one round tile.

### 2. Precise explanation of the current inconsistency

- **gev ingestion already collapses messages into the round.** `src/session/gev.rs` creates one `Kind::Model` activity per `request_id`. `request_start.messages` become occurrences only in `Round.inputs`; `request_end.content` becomes one occurrence only in `Round.outputs`. No input or output message activities exist. Retrieval creates a separate linked activity. Consequently the only Execution activity is the model round.
- **Codex ingestion lifts every message to an activity and keeps round occurrences too.** `src/session/codex.rs` creates `Kind::Instruction`/`User`/`Assistant` activities for each `response_item` message (with base instructions optionally folded from `session_meta`), and `Kind::Tool` activities for calls. The `Kind::Model` round is anchored on the triggering response item / usage record. Its `Round.inputs` is a sampled-history copy of earlier occurrences (`evidence: Inferred`), and `Round.outputs` holds reasoning, assistant message and call occurrences. Assistant messages and tool calls receive `Link::Parent` to the model; input message activities do not.
- **The wall projects activities 1:1 with no round grouping.** `Session::execution_order` (`src/session/model.rs`), `execution::wall_order` (`src/execution.rs`) and `SessionRecord::reproject` (`src/app/workspace.rs`) turn every activity into a slot; `ui.rs` draws a brick for each message/tool/etc. and a dot for each `Content::Model`. Context (`src/context.rs`) already groups by `Round.inputs`/dot, but Execution does not consult round membership or `Parent` links for grouping.
- **Source of the difference:** the 7 extra Codex bricks originate in ingestion granularity (messages/tool calls materialized as activities), and the wall's 1:1 projection exposes that difference unchanged. Gev hides its request/response occurrences inside one model Detail; Codex shows them as separate bricks plus the model dot.
- **Existing information is sufficient for the main normalization:** model round identity, ordered `Round.inputs`/`outputs`, occurrence line/role/content-ID/reference, and `Link::Parent`. `context::owns_input` already encodes the matching rule (including folded base instructions). Limitations are listed in section 4.

### 3. Proposed brick ownership and grouping rules

Presentation projection only; no activity, occurrence or content is deleted, merged or moved in the shared `Session` model.

1. **Stable inference brick identity.** One Execution brick per `Kind::Model` activity/round, identified by the existing model activity ID (the same ID used by the Context dot). It owns the model activity itself: recorded requests/timing/model/usage/status/gaps, reasoning, and assistant outputs (`final_answer`, `commentary`, unphased assistant text).
2. **Absorb output message activities.** A standalone message activity whose `Parent` link names this model belongs to this inference brick. This removes Codex's separate final-answer/commentary bricks. Output ownership wins over later input reuse: a previous round's answer that is sampled as input by a later round stays owned by its producing round, and is only a retained occurrence in the later round's Detail/Context.
3. **Absorb input message activities.** A standalone Codex `Instruction` or `User` activity belongs to the earliest model round whose `Round.inputs` contains a matching occurrence (same source line, role, reference/content ID; reuse the shared folded-base-instruction record-line rule from `context::owns_input`). The brick must label reconstructed membership with its existing evidence (`Inferred`) and round gaps. Do not absorb into a later round if already owned by an earlier round.
4. **Never fabricate membership.** If an input activity is not present in any recorded/sampled round input (no boundary, missing `sampled_through`, sequence absent, failed/aborted before an inference, or ambiguous duplicate), keep it as a standalone brick. Do not assign it to a future/nearest round.
5. **Only message inputs are absorbed.** Tool, command, file-change, retrieval, compaction and child activities keep their own identities and bricks (section 4), even when their result later appears in a model round's inputs.
6. **Group Detail composes existing semantic views.** The inference brick displays member content through the shared semantic/document layer, with member activity IDs, evidence, lines, links, raw records and gaps preserved. It must not rewrite `Round.inputs`, `Model.inputs`, or adapter records. Underlying activities remain independently available through `Session`/`SessionAccess` (`activity()`, `activities()`, `round()`, `markdown_activity()`).
7. **Live/offline/playback use one derivation.** Rebuild bricks deterministically from the installed snapshot. Before a Codex round exists in a live/playback prefix its input activities remain standalone; when the round appears they are absorbed into the model brick. No future membership is assumed.

### 4. Treatment of tool calls, independent activities and non-trivial cases

Activities that remain standalone bricks:

- `Tool` (call/result pair, own arguments, result and call-to-result duration; linked to the producing model for reference).
- `Command` and `FileChange` (execution actions; existing inferred/recorded links to Tool preserved).
- `Retrieval` (gev fetch action; `RequestedBy` model reference preserved; not absorbed).
- `Compaction` (window boundary; `ReplacesWindow` preserved).
- `Child` (unresolved child-thread reference).
- Unassociated message activities (never sampled or no owning round), orphan tool results, and any activity whose relationship is unresolved/ambiguous.

| Case | What is recorded / inferred | Proposed normalization |
|---|---|---|
| Multiple turns | Codex `ddb2` 2-turn recording: round 2 inputs re-sample round 1 final answer plus new developer (L23) and user (L26) items; new occurrences have `history_sequence` 10–11. Gev request-local copies have no cross-request reference. | One brick per model round. Round 1 owns its answer; new developer/user activities are absorbed into round 2. Round 2's re-sampled answer stays a retained input occurrence, not a second brick. Gev already has one model activity per request. |
| Inference producing only tool calls | `codex` fixture has many rounds with output `function_call`/`custom_tool_call` and no final answer (e.g. rounds 2, 3, 4, 5, 7–11...); reasoning may accompany calls (round 4 has reasoning L43 + call L44). | Those rounds are still one inference brick each (with reasoning and call output evidence/gaps). The `Tool` activity stays a separate standalone brick linked to its model. No fabricated final-answer content. |
| Tool execution followed by inference | `codex` fixture round 1 call L17/result L24 creates standalone Tool; round 2 inputs include the result occurrence `history:11` (L24). Gev `need` fixture: retrieval between request 1 and request 2 with `RequestedBy`. | Tool/retrieval bricks remain standalone; their result appears in the next round's input Detail/Context occurrence. Tool activity is not absorbed into the next round even though its result was sampled. Gev retrieval remains between model bricks. |
| Parallel tool calls | Adapter shares one model round for sibling outputs with the same sampling cutoff/response (covered by `usage_first...`, `earlier_usage...` and response timing `parallel_results...` tests; no parallel pair in the reference recordings). | One inference brick for the shared model round; each tool call/result activity stays its own standalone brick, paired by `call_id`; order by source line, no new parallel grouping. |
| Commentary / intermediate responses | `codex` fixture rounds 1, 6, 12, 32 emit assistant `phase: commentary` plus a tool call in the same round; final answer round 42. | Multiple assistant outputs of one round are all owned by that round brick (shown as Progress/Commentary and Final answer sections). No separate commentary bricks. |
| Harness notifications to the user | `event_msg item_completed` AgentMessage pairs timing to a response_item message; without a response_item no activity is created. `agent_message` response_item becomes only a Context history occurrence, not an Execution activity. `token_count`, `thread_settings_applied`, `world_state`, `configuration_update`, `additional_tools` are ignored as activities (raw records/Context positions retained); unknown completed item types become diagnostics. | No standalone brick is invented for non-activity notifications. Message activities with ordinary role/phase are not heuristically hidden beyond ownership; unassociated ones stay standalone. |
| Failed / cancelled / incomplete rounds | Gev records `outcome`/missing `request_start`/`request_end` (`broken` fixture gaps). Codex `task_aborted`/`task_complete` clears the current round; usage-only round -> `response items unavailable`; output without response/usage -> `unconfirmed response boundary`; missing cutoff -> `sample boundary unavailable` and no inputs. A failed command does not fail the model round. | Keep the round brick with its existing `Failed`/`Cancelled`/`Incomplete` status, gaps and available members. Never fill missing inputs/outputs. If no `Model` round was ever created, input activities remain standalone bricks. |
| Compaction and configuration changes | `codex` `window`/`context-window` fixtures: `compacted` creates standalone Compaction with replacement history items sharing the compaction line and no per-item references; prior history may be unavailable. `configuration_update`/`additional_tools` have no body/activity, only opaque input positions/raw records; `turn_context`/settings are not model inputs. | Compaction stays standalone; replacement occurrences belong only to subsequent round input evidence (no standalone activity to attach, earlier retention unknown). Opaque config positions stay unavailable within the owning round's inputs and raw records, not bricks. A `session_meta` base instruction with no matching sampled response item cannot be attributed to a round and stays standalone. |

Activities not reliably associable with an inference round: Codex input activities with no sampled matching occurrence (missing/unknown boundary or cutoff), messages after the last completed round, `session_meta`-only base instructions without a matching developer item, orphan tool calls/results, compaction replacement items, child references, and unresolved/ambiguous links. Commands/file changes have only indirect Tool parents and remain standalone by policy.

### 5. Implementation locations and compatibility risks

Smallest viable boundary:

- **Shared read-only ownership/grouping logic** (`src/session` plus `src/execution.rs`): extract/reuse the existing round-input ownership rule (`context::owns_input` and folded-base-instruction case) and derive ordered wall bricks from `Model` rounds, `Link::Parent`, and `Round.inputs`. No adapter changes are required for normalization; no `Activity`/`Round` mutation or new dependencies.
- **`src/execution.rs`**: replace/extend `wall_order` with brick derivation (owner ID, member activity IDs, source order, round group/interval, standalone vs inference). Reuse `title`/`brick` semantics and compose existing `SemanticActivity`/`document` views for group Detail. Metadata must list member activity IDs, links, evidence and raw records.
- **`src/app/workspace.rs`**: `Projection` currently stores `wall_ids`/`wall_groups`. Store brick slots plus an alias map from every absorbed activity ID to its brick slot; update `slot_id`, `slot_in_wall`, `live_id`, reproject and geometry invalidation. `Context` rows/dots remain derived from the unchanged `Session` rounds.
- **`src/app.rs`, `src/app/detail.rs`**: selection/anchor/pin/mode-toggle resolution must go through brick aliases. Context input -> Execution should select the owning inference brick; a model brick -> Context maps to its round dot (or remembered preferred input). Pinned Detail naming an absorbed activity must remain resolvable, with its activity still accessible independently. Detail Copy must choose and document whether a brick copies composed member content or the model activity alone; full session Export (`src/app/export.rs`, `markdown_execution`) should continue serializing all activities in chronological order per Q2.1.
- **`src/session/semantic.rs`, `document.rs`, `markdown.rs`, `access.rs`**: existing per-activity APIs and serializations stay unchanged. If Detail/Copy for a grouped brick must show all absorbed inputs/outputs, a shared composed brick view/document (and Markdown over the same blocks) is required; otherwise UI and Markdown would diverge and harness-specific rendering would creep into UI. That shared composition is the one unavoidable shared-model addition; the stored `Session` model itself need not change. Context mode/dot IDs and round membership stay untouched.
- **`src/ui.rs`**: draw one slot for the composed inference brick using the projection identity; keep Context bricks/dots unchanged. Decide whether the unified inference tile retains the current model dot convention or uses a content glyph; either way count is one round slot per harness. Detail title/line/copy must resolve the brick owner ID.

Compatibility risks:
- Existing tests assert Codex Execution wall lengths equal activity counts (e.g. fixture 169 slots in `execution.rs`, `playback_tests.rs`, `view_tests.rs`, `content_access_tests.rs`). Underlying `Session` activity counts stay 169; wall expectations must change and explicitly distinguish wall bricks from semantic activities.
- Pins, selections, saved other-mode anchors and Live Detail targeting absorbed activity IDs break unless the alias map is added.
- Detail Copy and Export can diverge: Export's Q2.1 contract says not to omit presentation-hidden activities; keep full chronological activity export, and define grouped brick copy separately.
- Live ingestion/playback prefixes transiently show standalone input bricks until the owning model round appears; seeking rebuilds the same projection deterministically, but wall anchor/selection must survive the regroup. Playback reveal still uses source record lines.
- Base-instruction folding uses record line L4 while detail content line is L1; ownership matching must reuse the existing record-line rule or the instruction brick will be orphaned.
- Codex `additional_tools`/`configuration_update` have no semantic body; do not claim the brick contains their parsed content. Gev request-side reasoning is recorded in the response sidecar (`t1-r1-response.json`) but `gev.rs` currently projects only `content`, not `reasoning`; that ingestion gap is separate from grouping and should be reported rather than hidden by projection.

### 6. Recommended scope for Q4.0b

Implement only the shared Execution brick projection and its integration:

1. Pure read-only brick derivation from existing activities/rounds/links with stable model-ID bricks, member lists, standalone leaves and unassociated fallback; no ingestion or Context changes.
2. Workspace `Projection` brick slots + activity→brick alias resolution; update selection, anchors, pins, Live Detail, and Context/Execution switching; keep Context rows/dots and inference-dot accuracy unchanged.
3. Composed inference-brick Detail/convenience Markdown over the same existing `SemanticActivity`/document blocks, showing recorded vs inferred evidence, gaps, links, member IDs and raw evidence; leave per-activity `SessionAccess`/Markdown and full chronological Export intact.
4. Standalone bricks for Tool, Command, FileChange, Retrieval, Compaction, Child and unassociated messages; tool calls remain linked members of the producing round's outputs without being absorbed into the next round.
5. Regression coverage: both reference recordings (1 brick each), 2-turn rollout, `codex` fixture commentary/calls/tool rounds, `window`/`context-window` compaction/child, `broken` missing boundaries, parallel/sibling tests, live incremental and playback-seek projection equality, Context dot/row invariance, alias-based pins/mode toggle, and independent resource/Markdown access.

Defer: a separate action-oriented Execution mode, adapter ingestion changes (including gev reasoning extraction), and any UI/tool redesign. No dependency changes needed.

---

## Task Record

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-18 11:53 +08:00
Completed: 2026-12-18 11:58 +08:00

### Original prompt (verbatim)

Q4.0a — Cross-Harness Round Normalization Audit
Repository: gevh

Follow AGENTS.md.
Background
gevh currently supports two session wall modes:
- Execution: chronological semantic activities.
- Context: reconstructed inference inputs and their associated model inference.
The current Execution projection has inconsistent visual granularity across harnesses.

A simple gev question and response produces one model brick containing the request and response, while an equivalent Codex interaction produces multiple bricks representing system instructions, developer instructions, user messages, harness configuration and model output.

We want to normalize this existing view around model inference rounds before introducing a separate, genuinely action-oriented Execution mode.

This is a projection change, not a request to simplify or discard the underlying session data.
1. Reference recordings
Locate these two recent recordings:
- gev native session ID ending in 4b641d3c
- Codex thread ID ending in 21216405
Both are simple greeting interactions.

C:\Users\ncode\AppData\Local\Temp\gevh-31212-1797564610930446100\20261218-033659-18f23beb4b641d3c\events.jsonl

C:\Users\ncode\.codex\sessions\2026\12\18\rollout-2026-12-18T11-30-17-01a28733-5431-73d1-907a-24de21216405.jsonl

Use these as the primary comparison cases.

Also read the previous investigation:

tasks/archive/audit-context-round-boundaries-1217-2002.md

Do not repeat that investigation unnecessarily.
2. Trace the current mechanism
Inspect the relevant implementation, particularly:
- src/session/model.rs
- src/session/gev.rs
- src/session/codex.rs
- src/session/semantic.rs
- src/execution.rs
- src/context.rs
- src/session/access.rs
- src/session/document.rs
- src/session/markdown.rs
- src/app/workspace.rs
Determine:
- How each harness produces semantic activities and inference rounds.
- Why equivalent gev and Codex interactions produce different brick counts.
- Which differences originate in recording ingestion and which originate in wall projection.
- Whether existing round membership and activity relationships provide sufficient information for normalization.
- Which activities cannot be reliably associated with an inference round.
3. Desired presentation
For the simple greeting example, both harnesses should eventually produce one model-response brick.

The Codex brick should retain access to:
- Base/system instructions.
- Developer instructions.
- Injected skills, agent instructions and harness configuration.
- User question.
- Model reasoning, where recorded.
- Final answer.
- Model, timing, token usage and evidence.
The underlying semantic activities, records, identities and relationships must remain accessible independently.

Do not combine information destructively or fabricate missing inference boundaries.
4. Examine non-trivial cases
Use a small selection of existing fixtures or recordings to determine how normalization would handle:
- Multiple conversation turns.
- Model inference producing tool calls rather than a final answer.
- Tool execution followed by another inference.
- Parallel tool calls.
- Commentary and intermediate model responses.
- Harness notifications directed at the user.
- Failed, cancelled and incomplete inference rounds.
- Context compaction and configuration changes.
Distinguish what is recorded, inferred and unavailable.

Determine which activities should remain standalone bricks rather than becoming part of an inference brick.
5. Assess implementation boundaries
Identify the smallest viable implementation that:
- Normalizes the existing wall at the projection layer where possible.
- Preserves stable semantic activity identities.
- Preserves Context mode and inference-dot accuracy.
- Preserves Detail inspection, pins and relationships.
- Preserves structured resource access from Q2.1.
- Preserves Markdown Copy and Export.
- Works consistently for live ingestion, offline import and playback seeking.
- Does not require harness-specific rendering logic.
Identify any required shared-model changes and explain why they cannot be avoided.
6. Report
Provide:
1. Side-by-side comparison of the two reference recordings, including current and proposed brick counts.
2. Precise explanation of the current inconsistency.
3. Proposed brick ownership and grouping rules.
4. Treatment of tool calls and independent activities.
5. Implementation locations and compatibility risks.
6. Recommended scope for Q4.0b.
Use concise tables where useful. Do not reproduce full recording contents or raw JSON.

Investigation only. No production changes, dependency changes, permanent documentation changes, commits or pushes.

Archive the task record according to AGENTS.md.

Stop after reporting.
