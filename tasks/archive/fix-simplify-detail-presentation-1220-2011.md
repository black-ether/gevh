# fix-simplify-detail-presentation-1220-2011

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-20T20:11:30+08:00
- Completed: 2026-12-20T20:22:19+08:00
- Baseline: `0197e78e6d15da5a65c59989a7be5915c5816790`

## Report

- Outcome: done.
- What changed:
  - `src/session/document.rs`: ordinary Round Detail now labels unsupported code as `Codex expression`, folds long expressions via `DisplayPolicy`, omits parser rejection reasons and repeated `Unresolved Result` sections from ordinary Detail, and keeps recovered commands as separate non-folded `Recovered native command` sections under the same Execution with one execution-level ownership note. Detailed operations no longer repeat `Operation N ·` headings or per-operation provenance labels.
  - `src/execution.rs`: all Detail section headers now use `▸ folded` / `▾ unfolded` triangles instead of horizontal dash rules; non-foldable headings have no triangle; colors, spacing and hit geometry are preserved. Metadata includes rejected Codex expression reasons.
  - `src/session/operations.rs`: added read-only `ProjectedExecution::unsupported_reasons()` for Metadata presentation; no parser or semantic ownership changes.
  - `src/session/markdown.rs`: Metadata Copy includes Codex expression rejection reasons; supplementary Metadata Copy retains raw unresolved results after ordinary Detail stops rendering them.
  - Tests updated/added in `src/session/hierarchy/tests.rs`, `src/app/round_normalization_tests.rs`, `src/execution.rs`, `src/ui.rs`, `src/app/round_detail_tests.rs`, `src/app/playback_tests.rs`.
- How: Presentation-only changes in document/Markdown/Detail rendering. Recognized commands with an established native match remain one combined section showing the command once; recovered native commands remain visible and separate when expression ownership is unresolved; actions without a recovered command keep their `Codex expression`. Complete original expressions and unresolved payloads remain available through expansion and Metadata.
- Verification:
  - Reported Codex rollout `...01a26d30-320e-7f73-a44a-89d933296fc8.jsonl` inspected at Rounds 32 and 34; both render `Codex expression` headings, folded long expressions, recovered commands with process/failure/yielded status intact, no ordinary `Unresolved Result` headings, and Metadata reasons/payloads.
  - `cargo fmt --all -- --check`: passed.
  - Focused tests: `session::hierarchy::tests` 54 passed/1 ignored; `app::round_normalization_tests` 20 passed; `execution::tests` 16 passed/1 ignored; `ui::tests` 20 passed; `app::content_access_tests` 19 passed; `app::round_detail_tests` 3 passed/3 ignored; `app::playback_tests` 18 passed/2 ignored; `session::group::tests` 17 passed; `session::content_tests` 13 passed; `app::viewport_tests` 19 passed; `app::nav_tests` 12 passed.
  - Private reference: `private_reference_hierarchy_coverage` passed with turns=4, rounds=45, executions=39, commands=41, owned=41, unassociated=0, ambiguous=0; `private_reference_compact_round_presentation`, `private_reference_round_wall_and_detail`, `private_reference_round_scope_input_attribution_and_context_fallback`, `tool_interval_reference_coverage`, `private_reference_response_intervals`, and `session::playback::tests::private_reference` passed. `app::playback_tests::private_reference_walls_and_live_detail` failed at its pre-existing assertion (`Session · 89/171 (52%)` / `/ 00:15:26`) and was confirmed to fail identically on clean baseline `0197e78`.
  - Full suite `cargo test --offline --all-targets -- --test-threads=4`: lib 677 passed / 17 ignored, main 9 passed, integration `duration_terminal` 1 passed, 0 failed.
- Before/after Detail samples (ordinary Round Detail Markdown; long patch raw body trimmed in before excerpts):
  - Round 32 before: `## Execution · exec`, `## Unsupported expression` with `- Unsupported · redefined helper is not a recognized literal pattern` and long raw patch, second `## Unsupported expression` raw rustfmt/test command, `## Recovered native command` with `- Invocation association · Inferred · expression ownership unresolved`, script, `Process · 73469`, `Outcome · Exit 1 · Failed · 9.622 s`, then two empty `## Unresolved Result` sections.
  - Round 32 after:
    ```markdown
    ## Execution · exec

    - Recovered command · invocation-level evidence · Inferred · expression ownership unresolved

    ## Codex expression

    ```text
    eval(load(""))(`rustfmt --edition 2021 src/session/semantic.rs src/execution.rs src/ui.rs src/app.rs; cargo test --lib -- imported_ execution::tests session::semantic`,{max_output_tokens:1600})
    ```

    ## Recovered native command

    ```bash
    rustfmt --edition 2021 src/session/semantic.rs src/execution.rs src/ui.rs src/app.rs; cargo test --lib -- imported_ execution::tests session::semantic
    ```

    - Process · 73469
    - Outcome · Exit 1 · Failed · 9.622 s
    ```
    (The long first expression is folded in Detail with `▸ Codex expression`; its complete raw is available on expansion and in Metadata.)
  - Round 34 before: two `## Unsupported expression` sections with rejection reasons and raw patch/eval bodies, `## Recovered native command` with `- Invocation association · Recorded · expression ownership unresolved`, script, `Process · 43545`, `Yielded · session 43545`, `Outcome · Exit 0 · Completed · 15.144 s`, then three empty `## Unresolved Result` sections.
  - Round 34 after:
    ```markdown
    ## Execution · exec

    - Recovered command · invocation-level evidence · Recorded · expression ownership unresolved

    ## Codex expression

    ```text
    eval(load(""))(`cargo test --lib -- imported_ execution::tests session::semantic; ${eval(load("probe"))("after")}`,{yield_time_ms:50,max_output_tokens:650})
    ```

    ## Recovered native command

    ```bash
    cargo test --lib -- imported_ execution::tests session::semantic; $ref=(Get-ChildItem "$HOME/.codex/sessions/2026/12/12/rollout-*3663a8ba3992.jsonl").FullName; $env:GEVH_CHECK=$ref; $env:STAGE="after"; cargo test --test accuracy_local -- --nocapture
    ```

    - Process · 43545
    - Yielded · session 43545
    - Outcome · Exit 0 · Completed · 15.144 s
    ```
    (The long first expression is folded in Detail with `▸ Codex expression`; parser reasons are in Metadata, and all three unresolved payloads remain in Metadata Copy under `Unresolved result · raw`.)
- Left over:
  - `app::playback_tests::private_reference_walls_and_live_detail` remains a pre-existing ignored private-reference failure reproduced on baseline `0197e78`; unrelated to this task.
  - Ordinary Copy continues to omit collapsed section headings/content until expanded, consistent with the existing compact-copy contract; expanded content and Metadata Copy remain complete.
  - No parser grammar expansion, semantic projection/ownership changes, new controls, dependencies, recording-format changes, push, or merge.

## Requirements checklist

- [x] Rename ordinary Detail "Unsupported expression" to "Codex expression"
- [x] Move parser-specific rejection reasons into Metadata
- [x] Fold long native expressions by default; preserve complete original expressions
- [x] Present recovered actual commands prominently
- [x] Combine recognized expressions and their commands when association is established
- [x] Keep unresolved ownership separate within the same execution section without implying relationship
- [x] Avoid redundant raw and interpreted representations by default
- [x] Do not hide actions with no recovered native command
- [x] Remove repeated empty Unresolved Result headings from ordinary Detail; keep payloads/diagnostics in Metadata
- [x] No replacement notices for empty or metadata-only results
- [x] Preserve meaningful failure and ambiguity indicators and inference-oriented Round contract
- [x] Remove unnecessary repeated operation headings and provenance labels
- [x] Remove dash lines from Detail section headers
- [x] Use ▸/▾ triangles for foldable sections; no triangle on non-foldable headings
- [x] Preserve mouse/keyboard disclosure controls, glyph width, hit testing, color, indentation and layout
- [x] Apply consistent header styling across Detail documents
- [x] Inspect reported session ending 33296fc8 Rounds 32 and 34; provide before/after samples
- [x] Verify original expressions accessible, recovered commands visible, no false ownership, no empty Unresolved Result headings, fold/unfold keyboard+mouse, Copy+Metadata Copy, playback reveal gating
- [x] Formatting, focused document/UI regression tests, full suite once
- [x] Commit locally; no push/merge

## Original prompt

# Q4.1d-C4.2 — Simplify Detail presentation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: current local C4.1 closing commit. Record exact HEAD.

Follow AGENTS.md.

This task supersedes the previous C4.2 evidence-first presentation brief. Keep the scope small.
"C:\Users\ncode\scripts\gevh\tasks\archive\fix-code-mode-evidence-correctness-1220-1847.md"L1-L134

## 1. Codex expression presentation

- Rename the ordinary Detail heading "Unsupported expression" to "Codex expression".
- Move parser-specific rejection reasons into Metadata.
- Fold long native expressions by default.
- Preserve access to complete original expressions.
- Present recovered actual commands prominently.
- Combine recognized expressions and their commands into one section when their association is established.
- When expression-level ownership is unresolved, retain separate content within the same execution section without implying a relationship.
- Avoid displaying redundant raw and interpreted representations simultaneously by default.
- Do not hide actions for which no native command was recovered.

## 2. Remove redundant content

- Remove repeated empty Unresolved Result headings from ordinary Detail.
- Keep unresolved payloads and diagnostics accessible through Metadata.
- Do not add replacement notices for empty or metadata-only results.
- Preserve meaningful failure and ambiguity indicators.
- Remove unnecessary repeated operation headings and provenance labels.
- Preserve the inference-oriented Round contract.

## 3. Section header styling

- Remove long horizontal dash lines from Detail section headers.
- Use small triangles for foldable sections:
  - ▸ folded
  - ▾ unfolded
- Non-foldable headings have no triangle.
- Preserve existing mouse and keyboard disclosure controls.
- Ensure correct glyph width and hit testing.
- Keep the existing color scheme, indentation and layout.
- Apply consistent header styling across Detail documents.

## 4. Verification

Inspect the reported Codex session ending in 33296fc8, especially Rounds 32 and 34.

Provide actual before/after Detail samples.

Verify:
- Original expressions remain accessible.
- Recovered commands remain visible.
- No false expression ownership.
- No empty Unresolved Result headings.
- Fold/unfold works through existing keyboard and mouse controls.
- Ordinary Copy and Metadata Copy remain functional.
- Playback reveal gating remains intact.

Run formatting and focused document/UI regression tests. Run the full suite once before closing.

## Constraints

- Presentation-only task.
- No parser grammar expansion.
- No semantic projection or ownership changes.
- No file watching, Changes tab or diff viewer.
- Do not touch scratch/diff-tab-prototype.
- No new buttons or toolbar controls.
- No new dependencies.
- No recording-format changes.
- No unrelated features.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recordings.
- Commit locally; do not push or merge.

Target 5–10 minutes of implementation work, excluding test execution.

Report exact SHA, before/after samples, tests and remaining limitations.

Stop after C4.2.
