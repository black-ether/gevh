# feat-round-wall-semantic-detail

## Report

- Outcome: done.
- Implementation SHA: `c4ecccd7ea403f6763e4227ae74e11de3faedb72` (recorded in the closing task-record update; implementation is its parent).
- What changed: replaced the mixed Execution wall with one Round brick per `RoundResource` using typed `WallMode::Round` (saved `execution_size` compatibility retained; Context unchanged); composed Round Detail from shared hierarchy/execution/operation resources including identity, timing/usage, inputs/steering, reasoning/commentary, executions, structured operations/results, round-owned standalone activities, final answers and collapsed supplementary evidence for turn-owned/unassociated/ambiguous activities; added playback reveal gating for outputs, completion/exit statuses, wrapper/execution statuses and final answers; preserved follow/pin/copy/disclosure/file links and chronological export.
- How: `src/session_view.rs`/`src/app/workspace.rs` map wall IDs to authoritative round IDs and preserve per-mode state/pan; `src/session/document.rs` and `src/session/markdown.rs` build Round/supplementary documents from resource APIs; `src/session/operations.rs` exposes result/wrapper source lines; `src/execution.rs`/`src/execution/reveal.rs` gate derived status/content against the existing playback reveal pacing; `src/app/detail.rs`/`src/ui.rs` route Round and supplementary Detail, metadata, file links and copy.
- Verification: formatting clean; focused Round normalization/playback/live/UI/context/viewport tests passed; private reference test passed (45 Round bricks, turn distribution 21/3/11/10, 39 executions, 41 commands/command blocks with no duplicates, 4 multi-command invocations, 5 polls/4 invocations, 5 yielded commands, 7 justified escalation requests, 1 accepted unanswered async question, 1 sleep, 1 failed command, 4 final answers, Round 7 legitimate); full suite `cargo test --offline -- --test-threads=4` passed: lib 649 passed/15 ignored, main 9 passed, duration_terminal 1 passed, no failures. Before/after wall brick counts: Codex fixture 147 wall slots → 42 Round bricks; private reference 171 activities/slots → 45 Round bricks.
- Left over: `MAP.md` was accidentally read during navigation exploration despite the task prohibition; it was not modified. `PLAN.md` was neither read nor modified. Manual Windows visual verification was not run; headless UI tests cover the behavior.

---

Agent: Pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-20 10:43:36 +0800
Completed: 2026-12-20 11:48:18 +0800

## Original prompt (verbatim)

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else


# Q4.1d — Round wall and semantic Detail

Branch: `q3-terminal-recording`
Baseline: `1efe305`

Read Q4.1-EVL2 and the accepted Q4.1a–c implementation records.
"C:\Users\ncode\scripts\gev-docs\2026-12-20_ether-q4-1-evl2\report\REPORT.md"
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-shared-semantic-projection-1220-0050.md" (L1-L50, don't read the rest)

The shared semantic projection and resource APIs have passed independent evaluation. Use them as the authoritative interpretation layer.

## Objective

Replace the existing mixed-activity Execution wall with a Round wall containing exactly one brick per model inference round.

Update Detail to present the selected round as a coherent, readable document using the accepted hierarchy and structured execution resources.

## 1. Round wall

Replace the existing Execution wall mode with Round.

- Use the typed WallMode infrastructure from Q4.1a.
- Each brick represents exactly one RoundResource.
- Preserve chronological round ordering.
- Use stable RoundId identity for selection, pinning, follow and reflow.
- Do not create separate bricks for reasoning, commentary, tool invocations, command executions, polls or results belonging to a round.
- Preserve existing brick dimensions, density controls, navigation, scrolling and appearance where applicable.
- Preserve independent per-mode state.
- Keep Context mode functionally unchanged.
- Maintain compatibility with saved layouts/configuration containing the old Execution mode identifier.

Do not implement Turn mode or the future true Execution mode yet.

## 2. Round Detail

Build the selected round's document from the shared resource APIs.

Present:

- Turn and round identification.
- Recorded timing, duration and usage.
- Relevant user input and steering.
- Reasoning and commentary.
- Model-issued executions in chronological order.
- Structured operations and results within each execution.
- Round-owned standalone activities.
- Final answer, where present.

Use the shared chronological child and final-answer accessors.

Preserve the distinction between unavailable content, empty content, incomplete content and content not yet revealed.

Do not repeat a final answer already represented by the same evidence.

## 3. Structured execution presentation

Consume ExecutionResource and its projected operations directly.

- Show actual shell commands prominently.
- Preserve multiple commands within one execution.
- Display working directory, native exit status and duration where available.
- Present approval requests and justifications beside the relevant command.
- Never imply approval was granted without evidence.
- Present questions and options, distinguishing asked, accepted and answered.
- Present sleep, polling, generic tools and unsupported operations appropriately.
- Distinguish wrapper completion from subprocess completion.
- Preserve originating process/execution relationships.
- Display unresolved results and unsupported arguments without assigning them to unrelated operations.

Collapse original invocation wrappers and redundant metadata by default, retaining access to raw evidence.

Do not reimplement Code Mode extraction, lifecycle correlation or ownership inference in the UI.

## 4. Standalone and unassociated evidence

The Round wall must contain only rounds.

However, evidence without round ownership must remain accessible.

- Round-owned standalone activities appear in their round Detail.
- Turn-owned standalone activities without round ownership remain accessible through an explicit supplementary collection or disclosure.
- Unassociated and ambiguous activities remain independently accessible and correctly labelled.
- Do not create artificial rounds to accommodate these activities.
- Do not silently discard evidence.

Use the existing resource ownership APIs.

Keep supplementary navigation minimal. The dedicated Turn view belongs to Q4.2.

## 5. Playback reveal gating — mandatory

Address Hana's O10 integration constraint.

All operation content and status displayed in Detail must respect the existing playback reveal mechanism.

A delivered record does not authorize displaying its complete content before the corresponding reveal has finished.

Verify:

- No premature command output.
- No premature completion or exit status.
- No premature final answer.
- No future evidence after backward seek.
- Correct behavior during partial reveal, pause, resume and seek.

Do not create a separate semantic projection for playback.

## 6. Existing interactions

Preserve:

- Follow and pinned Detail behavior.
- Stable selection across live snapshot replacement.
- Multiple Detail panes.
- Keyboard and mouse navigation.
- Detail disclosure controls.
- Copy behavior for the currently displayed semantic document.
- Context mode and its independent viewport.
- Existing terminal pane functionality.

Reuse the shared document composition infrastructure where practical.

Keep the complete chronological session export unchanged. Brief Markdown export belongs to Q4.4.

## 7. Verification

Use the private reference and existing Codex/gev fixtures.
"C:\Users\ncode\Downloads\session_data\rollout-2026-12-12T23-11-48-01a26acf-6c45-7023-9420-3663a8ba3992.jsonl"

Required private-reference results:

- Exactly 45 Round bricks.
- Turn round distribution 21/3/11/10.
- All 39 executions accessible through their owning rounds.
- All 41 native commands accessible without duplicated command presentation.
- Four multi-command invocations.
- Five polls across four invocations.
- Five yielded commands.
- Seven escalation requests with justifications.
- One asynchronous question, accepted but not answered.
- One sleep operation.
- One failed command.
- Four final answers.

Verify that round 7, the empty wake-up round, remains a legitimate round brick.

Test:

- Direct gev and gev NEED sessions.
- Empty and incomplete sessions.
- Interrupted turns and unsampled steering.
- Standalone, unassociated and ambiguous activities.
- Multi-command and unsupported Code Mode expressions.
- Live ingestion and playback.
- Forward and backward seeking.
- Stable pinned round selection.
- Round/Context mode switching and layout restoration.
- Copy and disclosure behavior.
- Playback reveal gating.

Use deterministic UI/projection tests where possible.

Run formatting, focused session/UI tests and the full suite with --test-threads=4.

Report pre-existing PTY/environment failures separately.

## 8. Constraints

- No Turn wall or true Execution wall yet.
- No brief Markdown export.
- No new glyph/icon system or visual redesign.
- No semantic extraction duplication.
- No speculative semantic projection optimization.
- No recording-format changes.
- No new dependencies.
- No unrelated terminal changes.
- No permanent documentation changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recording data.
- Commit locally; do not push or merge.

## Deliverable

Report:

1. Exact implementation SHA.
2. Round projection and stable identity model.
3. Detail composition and disclosure behavior.
4. Standalone/unassociated evidence access.
5. Playback reveal integration.
6. Before/after brick counts.
7. Verification results.
8. Remaining limitations.
9. Commands for manual visual verification on Windows.

Stop after Q4.1d.

## Deliverable details

1. Implementation SHA: `c4ecccd7ea403f6763e4227ae74e11de3faedb72` (implementation commit; closing record commit follows).
2. Round projection and identity: `WallMode` has two modes, `Round` and `Context`; `WallMode::Execution` remains a compatibility alias. Every wall ID is a stable model-round `RoundId` from `SessionAccess::rounds()` in authoritative chronological order. Selection, pinning, follow, metadata, file lookup and copy resolve through session-qualified targets and round identity. Per-mode selection, size, scroll, pan and follow state are preserved; switching to a manually panned Context wall does not reset its pan.
3. Detail composition/disclosure: `document::round` uses shared `RoundResource` inputs/outputs/children/executions/final-answers; renders turn/round identity, gaps, timing, usage, model name, user inputs/steering, reasoning/commentary, chronological executions with projected operations, round-owned standalone activities and deduplicated final answers. Unavailable/empty/incomplete states remain distinct; raw invocation/wrapper metadata and supplementary evidence are collapsed by default; disclosure sections and metadata remain navigable and copyable.
4. Standalone/unassociated access: round-owned standalones are rendered in Round Detail; turn-owned, unassociated and ambiguous activities are exposed in a collapsed `Supplementary evidence` collection in Round Detail and through `DetailId::Supplementary` fallback when no Round bricks exist; no artificial rounds are created and no evidence is silently discarded. Command children already presented inside executions are not duplicated.
5. Playback reveal: `Reveal::complete` shares the pacing formula with `Reveal::apply`; gates suppress command/question/poll/approval/sleep/write/generic result content and derived status/exit/completion metrics until the corresponding output/content reveal completes; wrapper and execution completion statuses merge all operation/unresolved-result gates; final answers use existing message text reveal gating; pause/resume preserves partial state and seek/backward seek rebuild prefixes without future evidence. No separate playback semantic projection was added.
6. Before/after brick counts: Codex fixture 147 mixed wall slots → 42 Round bricks; private reference 171 activities/slots → 45 Round bricks (Round 7 remains a legitimate empty wake-up round); gev fixtures reduced to their RoundResources with evidence retained in supplementary Detail.
7. Verification commands:
   - `cargo fmt --all`
   - `GEVH_REFERENCE="C:/Users/ncode/Downloads/session_data/rollout-2026-12-12T23-11-48-01a26acf-6c45-7023-9420-3663a8ba3992.jsonl" cargo test --offline --lib app::round_detail_tests::private_reference_round_wall_and_detail -- --exact --ignored`
   - `cargo test --offline -- --test-threads=4`
8. Remaining limitations: `MAP.md` was read during exploration despite the instruction not to read it (not modified); `PLAN.md` was not read or modified. No manual interactive Windows TUI session was run; automated headless UI tests and full suite passed. The Turn view remains deferred to Q4.2; supplementary evidence uses the minimal disclosure approach described above.
9. Manual visual verification on Windows:
   - `cargo run --offline -- --help` (discover CLI flags if needed), or launch the app and open the Codex fixture/private rollout via the normal Session workspace.
   - Verify Round mode shows one brick per Round, navigate with arrows/hjkl, toggle Round/Context (`w`/mode control), confirm independent sizes/positions and Context pan preservation, pin/follow Detail, expand/collapse sections, toggle Metadata with Enter and copy Markdown.
   - Load a recording in playback, play/pause/resume, seek forward/backward, and verify command output appears progressively with status/exit only after completion and final answers only as revealed.

## Requirements checklist

- [x] Read EVL2 report and Q4.1a-c accepted records (archive L1-L50 only)
- [x] Round wall mode using WallMode infrastructure, one brick per RoundResource
- [x] Stable RoundId identity; compatibility with old Execution mode id
- [x] Round Detail built from shared resources, hierarchy and resources
- [x] Structured execution presentation via ExecutionResource operations
- [x] Standalone/unassociated/turn-owned evidence access
- [x] Playback reveal gating across all round Detail content
- [x] Preserve interactions, Context mode, exports
- [x] Private reference verification results
- [x] Focused tests, full suite --test-threads=4, formatting
- [x] Report with implementation SHA etc.
