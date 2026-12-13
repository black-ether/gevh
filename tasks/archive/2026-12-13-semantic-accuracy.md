- Outcome — Done in two local commits, ready for evaluation.
- What changed — Lines 59, 61 and 62 now belong to the response accounted at line 63. Execution shows the model before same-row outputs and separates response, call, script and command evidence.
- How — Replayed 382 private prefixes locally, checked [rendered examples](../docs/SEMANTIC-ACTIVITY.md#rendered-detail-examples) and passed formatting, strict Clippy and all 127 Windows tests on the staged source.
- Left over — Only the former model #29 changed ID. Legacy exec parsing is conservative and inferred. The existing line 51 Extension diagnostic remains. Other platforms and external file launches were unverified. Clickable navigation stays deferred.

## Milestone plan

- [x] G1 — Keep usage-first rounds separate across newly sampled user input
  - [x] Reproduce lines 54–63 before the fix and verify corrected ownership.
    - Where: `src/session/codex.rs` round fallback and `src/session/tests.rs`.
    - Evidence: `usage_first_cannot_claim_a_newly_sampled_user_group` failed before the change. The local probe confirmed line 54 stays empty and lines 59, 61 and 62 belong by inference to the response accounted at line 63.
  - [x] Preserve exact matches, usage-first, siblings, late records and ambiguity across inputs and compaction.
    - Where: `State::sampled_user_since` and `State::round`.
    - Evidence: `cargo test --lib session::tests` passed 21 tests including multiple inputs, missing sequences, old windows, delayed usage and same-cutoff siblings.
  - [x] Verify incremental equivalence, identity stability and document corrected anchors.
    - Where: `docs/SESSION-IMPORT.md` and the prefix tests in `src/session/tests.rs`.
    - Evidence: Local same-path replay checked all 382 prefixes for stable IDs, compared 12 checkpoints with single pushes and compared finalized ingestion with import. Of 171 prior IDs, only the former model #29 changed anchor from line 63 to 59. Lines 15–17 retained the original #7 to #8 inferred relationship.
- [x] G2 — Correct Execution ordering, lifecycle labels and nested result evidence
  - [x] Keep native order, break only linked same-row ties and align references, selection, viewport, Follow and pins.
    - Where: `src/execution.rs` wall IDs and references, `src/app.rs` wall synchronization and Detail, `src/ui.rs` drawing.
    - Evidence: `imported_reprojection_tracks_selection_scroll_follow_and_pin` changed a link and reflowed the grid. The private frames show Model #7 referencing Commentary #8, with #9 still a sibling. Evidence retains the original Commentary #7 and Model #8.
  - [x] Separate response boundaries, explicit outcomes and coverage, preserve gev and use semantic labels.
    - Where: `src/session/semantic.rs`, `src/session/codex.rs`, imported headers in `src/ui.rs` and model Detail in `src/execution.rs`.
    - Evidence: The model header regression failed before the change. Fixture and header checks passed for gev, unconfirmed output, completed and failed requests, and missing outputs. All 45 private rounds have a recorded boundary, unknown outcome and no invented start. Only the line 54 round lacks outputs. The line 59 round is now wall #27, with #28 and #29 as linked outputs.
  - [x] Restrict chunk recognition and separate call, result, wrapper, command and model evidence.
    - Where: `src/session/semantic/tools.rs`, `src/session/semantic.rs` and `src/execution.rs`. Legacy parsing requires one correlated custom exec call and complete input_text envelopes. Uncertain shapes remain generic.
    - Evidence: The unrelated JSON regression failed before the fix. Focused tests cover late calls, result outcomes, literal stdout, wrapper text and narrow layouts. The private probe verified 37 wrappers and 46 inferred chunks including five open sessions. At line 31 it distinguished wrapper, nested and native durations and 1,304 original tokens. At line 255 the script completed while the command exited 1. Original records remain in Metadata.
  - [x] Verify fixtures, private prefixes, interactions and rendered examples, run final local checks and stop for evaluation.
    - Where: `docs/SEMANTIC-ACTIVITY.md`, `PLAN.md`, `MAP.md`, session, Execution and UI tests.
    - Evidence: 29 focused G2 checks passed, including layout persistence, scrolling, keyboard and mouse selection, Metadata and validated file links. The local probe repeated the G1 checks and verified private headers and references. All 42 nonblank comparison lines matched synthetic 84 × 22 frames. Private frames stayed in ignored local storage. An isolated copy of the staged files passed `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked --all-targets` (124 library and 3 main). The narrow shell header regression found during verification was fixed by moving timing below the header when needed.

G1 is `bd252ad`. G2 is the commit containing this close-out. Evaluation is pending. No remote CI, playback, monitoring, Context UI or related-activity navigation was added.

## Original request

# Semantic accuracy corrections

The semantic accuracy audit is accepted. Implement its confirmed corrections while preserving the current typed semantic architecture and Detail layout.

## G1 — Correct model-round correlation

Address the usage-first attribution defect demonstrated at native lines 54–63 of the private reference rollout.

- Preserve explicit native identity matches.
- Preserve legitimate usage-first and same-cutoff sibling behavior.
- Prevent an earlier empty usage-only round from absorbing later outputs across a new sampled user input.
- Use history sequences, sampling cutoffs and native relationships conservatively.
- Leave genuinely ambiguous membership unresolved.
- Preserve stable identities during incremental ingestion and for unaffected activities.
- Document any necessary historical identity changes caused by correcting previously incorrect round boundaries.

Add a focused regression reproducing the defect before fixing it.

Verify one-shot and incremental equivalence, delayed usage, late outputs, multiple user inputs and compaction.

Commit G1 separately.

## G2 — Semantic accuracy and presentation

### Ordering and identity

- Preserve native observation order in the evidence model.
- Within a shared source row, display the generating model before its linked output activities.
- Preserve source order for unrelated activities and siblings.
- Do not globally reorder inferred relationships or invent request start times.
- Resolve selection, viewport anchors, Follow and Pinned Detail by stable activity ID.
- Ensure displayed activity references use the same ordering as the wall.

### Lifecycle

Distinguish response-boundary evidence, explicit outcome and capture coverage.

Display Response recorded when a response boundary exists without an explicit outcome.

Do not infer successful model completion from child activity outcomes.

Preserve gev's explicit request lifecycle.

### Activity labels

Remove misleading generic read/write/read+write labels from imported Execution headers.

Use semantic activity labels. Display filesystem operations only where supported by evidence.

Preserve the existing visual styling and layout.

### Nested execution

Restrict legacy command-chunk recognition to correlated, known execution-tool result formats.

Keep ambiguous JSON as generic content.

Normalize recognized wrapper status and duration with appropriate evidence qualification.

Preserve independently:

- Call-item status.
- Wrapper outcome and duration.
- Result arrival.
- Nested command exit status and duration.
- Native command duration.
- Original output token counts.
- Model-round usage.

Remove redundant wrapper headings from the primary presentation while preserving original evidence.

Commit G2 separately.

## Verification

Use existing fixtures and the private reference rollout.

Specifically verify:

- The original Commentary #7 / Model #8 relationship.
- Corrected ownership of the outputs at lines 59–62.
- Legitimate usage-first responses.
- Stable selection and pinning across reordered projections.
- Unknown model outcomes with recorded response boundaries.
- Successful outer scripts containing failed nested commands.
- Unrelated JSON that resembles a command result.
- Literal stdout containing JSON.
- Incremental prefix replay.

Provide rendered before-and-after examples.

Keep private content local.

## Constraints

No new architecture or broad refactoring.

No playback, live monitoring, Context UI, compact/expanded modes or additional harness adapters.

Preserve existing UI controls, layout persistence, file links and interaction behavior.

Defer clickable related-activity navigation to a separate small task after correctness is established.

Run focused regression tests and one final local verification suite.

Update the milestone records and stop for evaluation.
