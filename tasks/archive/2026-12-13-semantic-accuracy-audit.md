# Semantic accuracy and execution relationships audit

- Outcome — Audit complete.
- What changed — The audit identifies two distinct ordering issues, distinguishes recorded response boundaries from model outcomes, and documents independent wrapper and command metrics.
- How — Compared the private rollout's native records, normalized activities and same-path prefix imports with the Execution and Detail source.
- Left over — The recommendations are unimplemented. The audit keeps the existing Detail layout and uses private line references without copying payloads. One temporary-directory probe hit a Windows permissions error and left an inaccessible empty directory under ignored `target/`. A same-path file probe completed. No code, playback, or paid model requests.

## Model-round attribution and ordering

The private reference normalized to 171 activities, including 45 model rounds. The following source references use one-based JSONL lines, UTC timestamps and abbreviated native response IDs. Tile numbers refer to the current wall.

| Native line | Observed UTC | Evidence and normalized relationship |
| --- | --- | --- |
| 14 | 15:15:38.998 | `AgentMessage` completed, with the same native message ID as line 15. Its recorded interval is 15:15:38.425–38.998 for the message item. The importer skips this item event. |
| 15 | 15:15:39.000 | Assistant commentary, history sequence 8, sampled through 7. Creates #7 and provisional model #8 in that order from the same source row. #7 is an inferred child of #8. The row supplies no native response ID. |
| 16 | 15:15:39.757 | `exec` call #9, history sequence 9, also sampled through 7. Its inferred model parent is #8. The row supplies a call ID and no native response ID. |
| 17 | 15:15:39.773 | The usage row supplies model #8's native response ID ending `5a4cad9` and 82 output tokens. The turn matches. |
| 18–19 | 15:15:41.367–41.373 | Shell #10 completes and is linked to #9 by the unique pending-tool heuristic. The native call ID ties line 19's result to line 16's call. |

**Confirmed projection issue.** `codex.rs:422` and `:459` create the message or tool before `round()` and its links at `:499–528`. `model.rs:165` exposes insertion order and `ui.rs:685–687` uses it directly. #7 and #8 have the same first observation, so the reversed parent/child order is a same-row insertion tie. #13/#14 repeat it at line 28. Same-path prefixes through lines 15, 16 and 17 show #8 exists at line 15 and retains its ID when the response ID arrives. Prefixes through lines 28–31 similarly preserve #13, #14 and #15. Delayed native identification is real. The evidence supports #7's existing inferred attribution to #8.

**Temporal and causal evidence.** Line 14's message interval and line 15's native message creation time (15:15:38.535714) are item evidence. Lines 15–17 order the commentary, call and accounting observations. The round generated the commentary and tool call, but the rollout has no request start or model elapsed time for #8. Line 17 is when response accounting was observed. The first tool result is sequence 10 at line 19, and the next model #11 has a cutoff of 10. Its reconstructed inputs include that result as inferred retained history.

**Confirmed attribution defect elsewhere.** At line 54, response `…b3a2842` has one output token and creates usage-only #25. A user item arrives at line 56, sequence 25, followed by reasoning, commentary and a tool call at lines 59, 61 and 62, all sampled through 25. The usage-first fallback absorbs all three into #25. Line 63, immediately after that later output group, supplies a different response `…002a2b8`, with 189 output tokens, and becomes usage-only #29. The intervening user input, new cutoff, item intervals and token counts strongly favor later-group ownership by #29. The individual output items lack explicit response IDs, so the source supports an inference. The defect is that the reducer treats an empty usage-first round as eligible for the later group across an intervening input and then excludes it from matching fresh usage because it already has an accounting row. See `codex.rs:117–157, 198–218, 541–552`. Preserve explicitly keyed matches and legitimate usage-first/same-cutoff siblings. For the ID-less fallback, stop carrying an empty usage-first candidate across a new sampled user input. Leave ambiguous membership unresolved. This lets the first later output anchor a distinct provisional round and subsequent usage fill it in place.

**Smallest projection change.** Keep the observation-order storage and existing IDs. Within a shared source record, display a round above its linked output message or call, then use source order for siblings and unrelated activities. For cross-record or late links, show the relationship and preserve observation anchors, especially when the evidence is inferred. A compact group can show causal order without claiming chronological start times or moving existing activities as accounting arrives.

## Lifecycle semantics

All 45 usage rows carry a response ID and usage. None carries model status, outcome, request start/end, or duration. 44 normalized rounds have output occurrences and only the outbound-envelope coverage gap. The usage-only #29 has the additional missing-output gap discussed above. In `semantic.rs:292–299, 342–399`, model status consults request and usage observations, deliberately excluding output-item status. The 44 rounds therefore become `Unknown` and #29 becomes `Incomplete` on finalized import. The same status reaches the UI via `execution.rs:39–49`. Native `completed` on commentary or a call describes that item. `task_complete` describes a turn.

**Presentation gap and source limit.** `Unknown` accurately describes the explicit outcome and hides the recorded boundary. Surface “Response recorded” for a correlated native response/usage boundary while keeping the outcome unknown. Where a known model outcome exists, show it explicitly. Keep coverage and lifecycle independent so a recorded boundary can coexist with missing outputs or a known failure. Reserve incomplete coverage for missing expected records or explicit partial evidence, and running for evidence of an in-progress request. A row on an open prefix may still acquire its partner. A finalized output-only round can have an unconfirmed boundary. A missing outbound envelope is a capture limitation common to these Codex rounds. Keep the existing explicit request start/end path for gev (`gev.rs:35–85`).

## Information flow and operation classification

**Confirmed terminology mismatch.** `execution.rs:21–35` assigns `Io` by category, then `data.rs:72–85` names it read/write/read+write. The wall also uses “read” to choose input styling (`ui.rs:532, 770`). Instructions and user messages are read, commentary and final answers are write, and every model, tool and shell is both. Retrieval borrows ReadFile, compaction is read, and file changes are write. These are fixed UI categories. They describe neither observed disk access nor the presence of both call and result records. #13 is both even at the call-only prefix, and shell #15's recorded parsed kind is `unknown`.

**Smallest correction.** Give imported Execution labels an operation or role meaning such as Commentary, Model inference, Tool call, Shell command, Retrieval or File change. Show arguments, results and output as distinct content. Display filesystem operations only when evidenced for a specific target, using existing typed file changes and supported native access evidence. Context can describe evidence relative to a selected model round as request input, model output, or inferred retained history. A tool result is output from the tool and may become input evidence for a later model. Display payload coverage and evidence alongside that direction. The existing `Round.inputs` and `Round.outputs` already hold cutoff-based occurrences, and `semantic.rs:160–187` deliberately restricts the current model Detail inputs to recorded request content.

## Nested execution normalization

**Confirmed for #13.** Line 28 records the `exec` call and call-item status `completed`. Model #14 holds that call and its line 29 usage with response `…d91b218`. Line 31 is the matching call-ID result and supplies no structured outcome field. Its first `input_text` part is a wrapper reporting “Script completed”, wrapper wall time **1.5 s**, and an empty output heading. Its second `input_text` part encodes chunk `a3bcf6`, **1.2794415 s**, **exit 0**, **1,304 original output tokens**, and command output. Shell #15 at line 30 has native status completed, exit 0, absolute command timestamps and its own recorded duration **1.279393400 s**. The command item and the nested chunk have identical output in this instance, and the command-to-tool link is inferred. At #113 (lines 252, 255), the wrapper reports script completion and 6.9 s while the nested chunk reports exit 1, 6.6532925 s and 346 original output tokens. Native shell #114 at line 254 records failure. These observations independently describe the call item, wrapper and command.

**Confirmed parser weakness.** `semantic/tools.rs:115–163, 166–200` accepts JSON with string `output` and any of exit code, session ID or chunk ID in any tool result. Either a JSON text part or an object can qualify. Matching call IDs identifies the enclosing call. It gives no typed provenance for an individual text part. The part recognizer does not consult even the call name, so unrelated JSON can be promoted to a command. Within #13, the names and paired command record corroborate the interpretation, but both parts are text on the wire. The existing renderer keeps chunk metrics and text independent (`execution.rs:233–294`) and leaves the outer wrapper as prose. The tool's current completed badge falls back to the call-item status when a result exists (`semantic.rs:361–391`). It is weaker than a structured tool execution outcome.

**Smallest correction.** Use the existing tool result and command part types. Carry recognized wrapper text/status and wall time as wrapper evidence, preserve the original text, and label wrapper and command metrics clearly in the current Detail body. In the recognized wrapper display, the empty output heading can yield to the existing nested Output section. Limit legacy JSON interpretation to a correlated, known execution tool/result format, preferably using explicit typed provenance when available. Treat the legacy text interpretation as inferred and leave unmatched or ambiguous content intact. Keep wrapper status, call-item status, result arrival, chunk exit code, wrapper duration, chunk duration, native shell duration, original output tokens and model usage in their respective scopes. A chunk without an exit code stays without a terminal command outcome unless there is separate evidence for that command.

## Activity relationships and incremental use

- **Current evidence.** All 16 assistant tiles and all 39 tools have inferred model parents in this reference. Of 41 native commands, 36 have inferred tool parents and five are unlinked. `codex.rs:321–382` supports recorded command parent IDs, otherwise a unique pending same-turn tool candidate. It cannot generally reconcile commands after the candidate closed or when several candidates are pending. Tool results are occurrences inside the existing call activity, matched by call ID. Nested chunks are result parts. Later model input membership is recoverable from history sequences and cutoffs when present. In #14 the cutoff of 13 includes line 26's result, and in the round that starts at line 33 the cutoff of 15 includes #13's line 31 result.
- **Navigation and compact/expanded views.** Resolve related targets by stable activity ID and use the existing links to expose parent and reverse navigation. Detail currently prints parent IDs in Metadata and cross-references assistant messages by observation number (`execution.rs:176–195, 660–670`). A result can remain a section of its tool. Anchor it by source line and part index within that activity when needed. Compact mode can collapse linked outputs under the round or tool and expanded mode can reveal the constituent activities and evidence. A command or result with an unresolved relationship remains independently visible. Keep inferred history inclusion qualified and avoid imposing causal edges from mere adjacency.
- **Incremental identities.** `model.rs:120–165` scopes IDs by source/session/thread/turn/kind and first anchor or native key. `codex.rs:161–218` appends usage to the existing round and late exact call-ID results update their existing tool. Retain the original ID even when a native response ID arrives or association evidence improves. `app.rs:482–486, 528–560` already resolves pinned Detail by full ID, while wall and Follow selection use positions in the current snapshot. Before changing wall order or visibility, resolve the selected activity and anchor by ID and make references use the same projection. Keep inferred relationships revisable without deleting, recreating or silently merging activity IDs.

The private comparison used the existing headless inspector and source inspection. Playback behavior and revised presentation remain untested because this was an audit. Line 51 also emits the existing “unknown completed item Extension” diagnostic.

## Original request

# Semantic accuracy and execution relationships audit

The semantic Detail integration is visually much improved and should be retained.

Before playback, investigate remaining semantic accuracy issues using the private reference rollout.

## 1. Model-round attribution and ordering

Investigate Commentary #7 and Model inference #8.

Compare their native source lines, timestamps, response identities and normalized relationships.

Determine whether the apparent reversed ordering results from native record order, delayed round identification, incorrect attribution or the Execution projection.

Distinguish observation order, actual temporal order and causal order.

Evaluate how the wall could present a logical execution sequence without inventing request start times or destabilizing identities during incremental updates.

## 2. Lifecycle semantics

Determine why completed historical model rounds display Unknown.

Distinguish recorded response boundaries, explicit outcomes, incomplete records and genuinely unknown states.

Do not infer successful model completion solely from child activity outcomes.

## 3. Information flow and operation classification

Inspect what the existing read, write and read+write labels actually represent.

Determine whether information direction is being confused with filesystem access or operation type.

Recommend a consistent distinction that will also support future Context mode.

## 4. Nested execution normalization

Inspect exec activity #13.

Determine whether the outer wrapper text, wall time and nested command chunk can be represented more consistently.

Preserve outer tool status, inner command status, timing and output token counts independently.

Identify whether nested output recognition relies on reliable provenance or only on JSON shape.

## 5. Activity relationships

Evaluate whether current model, commentary, tool, command and result relationships support:

- Logical execution ordering.
- Navigation between related activities.
- Compact and expanded projections.
- Incremental playback without identity replacement.

## Deliverable

Provide concrete source references and representative findings.

Separate confirmed defects from presentation choices and source limitations.

Recommend the smallest necessary corrections to the existing semantic model and Execution projection.

Do not modify code, introduce another abstraction layer, implement playback or run paid model requests.

Stop after the audit.
