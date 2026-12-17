# Audit — Context Round Boundary Accuracy

## Report

Outcome: done (investigation only; no code or documentation changes).

What changed: none. Added and archived only this task record.

How:
- Parsed both supplied raw recordings and the sibling Codex rollout, then ran the built `inspect` binary for Execution and Context projections (rounds 1–2) on the gev recording (`18f2078baf261564`) and Codex recordings (`22e82deb`, `ddb2-78e0-a2ed-0c30fa27c9de`), plus `tests/fixtures/codex.jsonl` and `tests/fixtures/gev/direct/events.jsonl`.
- Traced projection code in `src/session/gev.rs`, `src/session/codex.rs`, `src/session/semantic.rs`, `src/context.rs`, `src/execution.rs`, `src/app/workspace.rs`, `src/ui.rs`; checked `docs/context-wall/README.md` and `docs/SESSION-IMPORT.md`.

Determinations:
1. Inputs vs outputs: **both adapters project inputs to the inference, not outputs from it.** gev stores request_start payload messages in `round.inputs` and request_end content in `round.outputs` (`gev.rs:156-217`). Codex fills `round.inputs` from sampled history items with `history_sequence <= sampled_through_sequence`, and stores the triggering item in `round.outputs` (`codex.rs:284-313`, `618-671`).
2. Current outputs in own inputs: **no demonstrated defect.** The triggering output is appended to `self.history` after the round snapshots inputs (`codex.rs:662-671`), input snapshot only happens when `r.outputs.is_empty()` (`codex.rs:285-305`), and the recordings have output `history_sequence > cutoff` (18-13-14: output h9/sts8, h12/sts11; 22e82deb: h8/sts7). Previous-round outputs (18-13-14 line17 final answer in round 2 input 9; fixture lines16/17/24 in round 2 inputs 9–11) are legitimately re-sampled inputs.
3. `configuration_update` / `additional_tools`: **recorded response_item history entries, not inference outputs.** `configuration_update` line 15 in 18-13-14 carries `metadata.harness_authored_configuration: true` with payload `{"reasoning":{"effort":"low"}}` — an internal harness control/state record occupying history sequence 8. `additional_tools` line 3 has `role: "developer"`, `client_authored: false`, and tool-definition payload, history sequence 1. Both are counted by the Codex cutoff and projected as unavailable positions (no body, `content_id: null`) rather than dropped or invented. This matches docs (`docs/context-wall/README.md:68`) and the `bounded_history` test (inputs 0 and 7 unavailable). Whether/how the model received them is not recorded (outbound envelope unavailable).
4. `history_sequence` / `sampled_through_sequence`: **sufficient recorded evidence for reconstructed input positions, with stated limitation.** In 18-13-14, cutoff 8 yields contiguous sequences 1–8 (8 inputs) and cutoff 11 yields 1–11 (11 inputs); own outputs have sequence cutoff+1. Items without sequence are excluded with a gap, and the round carries `partial history only, outbound envelope unavailable`. This is the Codex sampling contract, not proof of the wire envelope. Compaction replacement entries use `replacement_history_metadata` sequence and share their replacement line, so earlier retention can remain unknown (documented limitation).
5. Inference dots across Execution and Context: **same model round by identity and round number, different slot geometry.** Context dot slot is `row.start + inputs.len()` and carries the model activity ID; Execution dot carries the same model activity ID (`workspace.rs:1404-1423`, `1456-1478`; `context.rs:43-74`). Codex 18-13-14: round 1 model id `6f939dfe` at Execution #7, round 2 `db46992c` at #11; Context row dots share those IDs. gev: round 1 `84098522`, round 2 `34ea7e96`; Execution slots #1/#2, Context dots share those IDs. For gev, the apparent "dot after response" is the previous round's assistant message appearing as a genuine input in the next request payload (line 8 messages[2]); the dot's own activity first observation is request_start (line 4/8), before its request_end (line 5/9). No demonstrated inconsistency.
6. Latest final answer absent from Context: **intentional and correct.** Context rows contain only `r.inputs` followed by the dot (`context.rs:50-69`; `docs/SESSION-IMPORT.md:68,78`; `docs/context-wall/README.md:3,68`). Outputs remain on the round, visible in Execution and model Detail. The latest answer has not been sampled as input by a later inference; it would appear only in a later round's inputs (as line17 does in round 2).

Recording/context discrepancy: the path named `...22e82deb.jsonl` has two turns but only one successful inference (turn 1 ended `task_complete` with `model_not_found`; one `token_usage_record`), projecting one round with 7 inputs (seq 1–7) and Execution dot #8, final answer #9. The stated physical observations (two rounds, 8 and 11 inputs, Execution dots #7/#11) match the sibling rollout `...ddb2-78e0-a2ed-0c30fa27c9de.jsonl` (18-13-14), which was audited as well.

Demonstrated defects: none.
Recording limitations: Codex sampled history lacks the outbound request envelope; non-message entries have no body; gev request-local copies lack stable cross-request links (round 2 assistant copy is a separate occurrence on line 8 with the same content ID as output line 5).
Intentional design: outputs excluded from Context; unavailable positions preserved for opaque configuration/tool entries; Context dot closes inputs; Codex Execution places a model dot before its same-line linked answer (`execution.rs:89-109`).

Verification:
- `cargo test --lib bounded_history` → 1 passed, 0 failed.
- `cargo test --lib context::tests::` → 24 passed, 0 failed.
- `inspect` projections captured in `C:\Users\ncode\AppData\Local\hermes\profiles\coder-s\cache\scratch\` (`gev_exec.json`, `gev_r1.json`, `gev_r2.json`, `codex_exec.json`, `codex22_r1.json`, `codex13_exec.json`, `codex13_r1.json`, `codex13_r2.json`, `fix_r1.json`, `fix_r2.json`).

Left over: none blocking; the 22e82deb path mismatch noted above is a recording/prompt discrepancy, not a code defect. No commits or pushes; no repository files other than this task record were written.

### Side-by-side table — gev recording 18f2078baf261564

| Source order | Membership | Context order | Inference dot |
|---|---|---|---|
| L4 request_start t1 (payload: system, user "hi") | R1 inputs 1–2 | R1 in1–2 | — |
| L5 request_end t1 (assistant response) | R1 output; copied as R2 input 3 in L8 payload | R2 in3 (line 8) | — |
| — | — | R1 dot after in2 | Execution #1 / round 01 |
| L8 request_start t2 (payload: system, user "hi", previous assistant, user "who are you") | R2 inputs 1–4 | R2 in1–4 | — |
| L9 request_end t2 (latest assistant response) | R2 output | absent from Context | Execution #2 / round 02 |

### Side-by-side table — Codex recording 18-13-14 (ddb2-78e0-a2ed-0c30fa27c9de)

| Source order | Membership | Context order | Inference dot |
|---|---|---|---|
| L3 h1 additional_tools (developer, no body) | R1 in1, R2 in1 | R1 in1, R2 in1 | — |
| L4 h2 developer | R1 in2, R2 in2 | R1 in2, R2 in2 | — |
| L5 h3 developer | R1 in3, R2 in3 | R1 in3, R2 in3 | — |
| L6 h4 developer | R1 in4, R2 in4 | R1 in4, R2 in4 | — |
| L7 h5 developer | R1 in5, R2 in5 | R1 in5, R2 in5 | — |
| L11 h6 user | R1 in6, R2 in6 | R1 in6, R2 in6 | — |
| L13 h7 user | R1 in7, R2 in7 | R1 in7, R2 in7 | — |
| L15 h8 configuration_update (harness, no body) | R1 in8, R2 in8 | R1 in8, R2 in8 | — |
| — | — | R1 dot after in8 | Execution #7 / round 01 |
| L17 h9 assistant final_answer | R1 output 1; R2 input 9 | R2 in9 (not R1 input) | — |
| L23 h10 developer | R2 in10 | R2 in10 | — |
| L26 h11 user | R2 in11 | R2 in11 | — |
| — | — | R2 dot after in11 | Execution #11 / round 02 |
| L29 h12 assistant final_answer (latest) | R2 output 1 | absent from Context | Execution #12 (output) |

---

## Task Record

Agent: coder-s (Hermes)
Started: 2026-12-17 20:02 +08:00
Completed: 2026-12-17 20:08 +08:00

### Original prompt (verbatim)

# Audit — Context Round Boundary Accuracy

Repository: gevh

Branch: `l4-2a-concurrent-monitoring`

Follow AGENTS.md. Investigation only.

## Context
C:\Users\ncode\.codex\sessions\2026\12\17\rollout-2026-12-17T18-09-44-01a2837a-ac67-7961-8128-ce8622e82deb.jsonl
Physical testing of a two-turn Codex conversation (codex 22e82deb) showed:

- Execution: user message → inference #7 → final answer #8 → developer instructions → user message → inference #11 → final answer #12.
- Context round 01: eight inputs, ending with an unavailable configuration_update occurrence followed by inference dot #7.
- Context round 02: eleven inputs, including the previous final answer, new developer instructions and new user message, followed by inference dot #11.
- The latest final answer #12 does not appear in Context.

The user observes that gev's inference dots (gvv af261564) appear to follow model responses instead, and wants to establish whether both harnesses use consistent round boundaries.
C:\Users\ncode\AppData\Local\Temp\gevh-6916-1797506460287038400\20261217-114148-18f2078baf261564\events.jsonl

## Investigation

Compare the Context projection of a simple two-turn gev recording and a simple two-turn Codex recording against their raw source records.

Relevant locations:

- `src/session/codex.rs`
- `src/session/gev.rs`
- Shared session projection and round construction
- `docs/context-wall/README.md`

Determine:

1. Whether both adapters represent inputs to the corresponding inference rather than outputs from that inference.
2. Whether current inference outputs incorrectly appear among their own inputs.
3. Whether Codex configuration_update and additional_tools records represent actual model inputs or internal harness control events.
4. Whether history_sequence and sampled_through_sequence justify their inclusion in the reconstructed input positions.
5. Whether inference dots consistently identify the same model round across Execution and Context.
6. Whether the latest final answer's absence from Context is intentional and correct.

Use existing recordings and fixtures. Do not generate new inference requests.

Provide a compact side-by-side table showing source order, actual or inferred input membership, projected Context order and corresponding inference dots.

Distinguish demonstrated defects from recording limitations and intentional design.

No implementation changes, permanent documentation changes, commits or pushes. Stop after reporting.
