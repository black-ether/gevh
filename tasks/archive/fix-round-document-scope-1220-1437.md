# fix-round-document-scope-1220-1437

- Agent: DeepSeek-V4.1-Flash-1214 (pi)
- Started: 2026-12-20T14:37:16+08:00
- Completed: 2026-12-20T14:58:43+08:00

## Report

- Outcome: done.
- Implementation SHA: `f2384afbce99f5d655c087e670217c11d5cd4e05`.
- Root causes:
  1. `document::round` unconditionally appended every supplementary activity (turn-owned standalone, unassociated, ambiguous) to every Round Detail/copy; the dedicated `DetailId::Supplementary` target was only reachable when a session had zero rounds.
  2. Retained-input classification only checked membership in earlier rounds' recorded inputs/outputs. Usage-only Round 7 has no sampled input list, so the sleep result from Round 6's execution (linked to Round 6, recorded before Round 7's accounting) was not recognized as retained and appeared as a fresh Round 8 `Result` input. Retained steering also lost its `Steering` label because the retained renderer ignored steering keys.
  3. `context_round_content` returned `(none)` for any round with no context occurrences, dropping valid round identity, usage and unavailable-content state.
- Corrections:
  1. Removed automatic supplementary rendering from `document::round`; Round Detail/ordinary and metadata Copy now contain only selected-round content. Round-owned standalone activities remain in their round; turn-owned/unassociated/ambiguous activities stay in the existing `document::supplementary` / `DetailId::Supplementary` infrastructure, reachable in Round mode by clearing selection as well as in zero-round sessions. No round or supplementary bricks were added.
  2. Added a narrow retained-tool-result fallback in document composition using recorded relationships: a uniquely matched tool result linked to a single earlier round, with a strictly intervening usage-only round whose recorded `token_usage_record` follows the result. Ambiguous producers, turn conflicts, missing accounting boundaries and normal fresh next-round results stay unchanged. Round inputs, round identity/count and steering ownership were not changed. Retained steering now renders with the `Steering` label.
  3. `context_round_content` now emits the same compact header (round identity, duration, usage, availability) as Round mode when a valid round has no occurrences.
- Before/after document samples (private reference):
  - Round 7 Context content before: `(none)`. After: `- Turn 01 · Round 07 · Response unavailable`, `- Duration · Unavailable`, `- Tokens · 30687 input · 30464 cached input · 1 output`, `- Response content unavailable`.
  - Round 8 compact body before had a fresh `## Result` containing `Wall time: 20.0159 seconds` / `Sleep completed.` before `## Steering`. After, it has `## Steering`, then `## Progress`/execution, with the sleep result inside collapsed `Previous Context · N retained inputs` (visible when expanded). Round 6 still contains the `## Sleep` execution.
- Verification:
  - `cargo fmt --all -- --check` passed.
  - Focused: hierarchy 39 passed/1 ignored; app round 20 passed/3 ignored; content access 19 passed; UI 20 passed.
  - Full suite `cargo test -- --test-threads=4`: lib 658 passed/17 ignored; main 9 passed; integration 1 passed; doc-tests 0. All non-ignored tests passed.
  - Private reference `GEVH_REFERENCE=...`: `private_reference_round_scope_input_attribution_and_context_fallback` passed, verifying Round 7 tokens/usage/unavailable response, Round 6 sleep ownership, Round 8/39 steering ownership, Round 38/39 boundary, Round 45 usage `106916/106368/65`, 45 rounds, 39 executions, empty supplementary on the full reference, no steering brick, and Context fallback. Existing private hierarchy/playback/response/compact tests passed; `execution::tests::tool_interval_reference_coverage` passed.
  - Pre-existing ignored failure (unchanged test from baseline `0a1a463`): `app::playback_tests::private_reference_walls_and_live_detail` still asserts the old pre-Round-wall `Session · 89/171 (52%)` status string; not caused by this change and left unmodified.
- Left over: no Turn/Execution wall implemented; no new supplementary navigation control added (uses existing empty-selection/zero-round target and document API); the stale ignored private playback test above remains. No private recording data committed; `PLAN.md` and `MAP.md` were not read or modified.

## Original prompt

# Q4.1d-C2 — Round document scope and input attribution

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `0a1a463`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Read `Round steering attribution audit.md`.
"C:\Users\ncode\Downloads\AUDIT-ROUND-STEERING-ATTRIBUTION.md"

The audit confirms that round identity, counting and steering attribution are correct. Preserve the accepted semantic model and compact Detail presentation.

## 1. Supplementary evidence scope

Remove the automatic inclusion of all supplementary evidence in every Round document.

- Round Detail and ordinary Copy contain only the selected round's content.
- Round-owned standalone activities remain within their owning round.
- Turn-owned standalone activities remain accessible separately.
- Session-level unassociated and ambiguous activities remain accessible through a dedicated supplementary document.
- Reuse the existing supplementary Detail infrastructure where practical.
- Preserve evidence access in sessions with zero rounds.
- Do not introduce artificial rounds or supplementary bricks into Round mode.

Ensure supplementary evidence does not leak into unrelated round copies during live ingestion or partial playback.

Do not implement the Turn wall in this task.

## 2. New input versus retained context

Address the sleep-result presentation defect identified in the audit.

Distinguish newly consumed inputs from retained previous context using recorded evidence and existing resource relationships.

- Do not present previously consumed tool results as fresh inputs.
- Preserve the semantic classification of retained steering.
- Keep retained previous context collapsed by default.
- Preserve unavailable or uncertain input attribution.
- Do not infer consumption solely from chronological adjacency.

Inspect whether the defect originates in resource classification or document composition. Prefer the narrowest evidence-supported correction.

Do not change round identity, count or steering ownership.

## 3. Context copy fallback

Correct Context-mode copy for rounds with unavailable or empty context content.

Preserve:

- Selected round identity.
- Recorded usage.
- Content availability state.

Do not return only `(none)` when a valid round resource exists.

## 4. Round 7 and steering

Preserve the audited reference behavior:

- Round 7 remains a genuine model inference with 30,687 input, 30,464 cached input and 1 output token.
- Its response content remains unavailable.
- The sleep execution belongs to Round 6.
- Steering belongs to Round 8.
- The equivalent steering boundary at Rounds 38/39 remains correct.
- Total round count remains 45.
- No separate steering brick.

Do not reproduce the Python script's chronological steering-placement artifact.

## 5. Regression verification

Add deterministic regressions for:

- Round Copy with unrelated turn-owned standalone activities.
- Round Copy with unassociated and ambiguous activities.
- Unsampled steering during partial playback.
- Steering becoming owned by its consuming round after later evidence arrives.
- Supplementary evidence access without round duplication.
- Retained tool results not displayed as fresh inputs.
- Retained steering preserving its classification.
- Context copy of an unavailable-response round.
- Exact selected-round copy scope.
- Forward/backward playback and reveal gating.

Use the private reference to verify Rounds 6–9, 38–39 and 45.

Preserve all 45 rounds, 39 executions, 41 native commands and established ownership relationships.

Run formatting, focused session/document/UI tests and the full suite with --test-threads=4.

## Constraints

- No round-counting redesign.
- No new steering bricks.
- No semantic projection redesign.
- No Turn or Execution wall.
- No new dependencies.
- No recording-format changes.
- Preserve compact Detail presentation.
- Preserve chronological export.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recording data.
- Commit locally; do not push or merge.

Report exact SHA, root causes, corrections, before/after document samples, regression results and remaining limitations.

Stop after Q4.1d-C2.

## Requirements checklist

- [x] Supplementary evidence removed from automatic Round documents; dedicated supplementary document; zero-round evidence access preserved
- [x] New inputs vs retained context classified from recorded evidence/relationships
- [x] Context copy fallback preserves round identity, usage, availability
- [x] Round 7/steering reference behavior preserved
- [x] Deterministic regressions added and full suite green
- [x] Private reference verified Rounds 6–9, 38–39, 45
- [x] Report with SHA, root causes, corrections, before/after samples, limitations

## Implementation notes

- `src/session/document.rs`: removed automatic supplementary rendering from `document::round`; retained classification adds a narrow tool-result fallback using the recorded tool-to-earlier-round relationship plus an intervening usage-only round whose recorded accounting follows the result (unique producer/result required, turn conflicts rejected); retained steering now keeps the `Steering` label; extracted `round_header` for compact empty-round headers.
- `src/session/markdown.rs`: Context round content falls back to the compact round header when a valid round has no occurrences instead of `(none)`.
- `src/app/detail.rs`: the existing `DetailId::Supplementary` target remains reachable in Round mode when selection is cleared as well as in zero-round sessions.
- Updated tests in `src/ui.rs` and `src/app/content_access_tests.rs` for dedicated supplementary scope; added regressions in `src/session/hierarchy/tests.rs`, `src/app/round_normalization_tests.rs`, `src/app/playback_tests.rs`, and `src/app/round_detail_tests.rs`.
