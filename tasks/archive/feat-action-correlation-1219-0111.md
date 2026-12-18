# Q4.0e — Action Correlation and Chronological Ordering

## Report

Outcome: done.

What changed:
- Added evidence-based Codex command correlation in `src/session/codex.rs`: explicit recorded parents are kept; command `process_id`/session IDs from tool results resolve as `Recorded`; exact output equality, recorded shell scripts, Codex template interpolations (`${load(...)}`) and PowerShell heredoc wrappers resolve as `Inferred`; ambiguous matches are left unlinked. Legacy commands with no recorded script keep the existing unique-unmatched fallback. `src/session/semantic/tools.rs` exposes the recorded `pwsh -Command` script.
- Added `ActionGroup` projection in `src/session/group.rs`: exactly one command and one tool with the actual shell command merge into one Execution brick; both original IDs map to that slot. One-to-many invocations, ambiguous/repeated commands, polling `wait` tools and missing relationships remain separate activity bricks.
- Added Action semantic-document composition in `src/session/document.rs` (actual command/shell/cwd/exit code, Tool Result, collapsed `Action · original invocation`, member command metadata), plus Detail/Copy/Export integration in `src/app/detail.rs`, `src/execution.rs`, `src/session/markdown.rs` and `src/ui.rs`.
- Changed `Session::execution_order` in `src/session/model.rs` so command activities use recorded execution start (clamped behind an attached tool) rather than late completion row position, while non-command source order and missing-timing activities remain unchanged.

Root cause:
- Codex `CommandExecution` items do not carry the tool-call `call_id`; the old importer linked commands only through explicit parent fields or a narrow unmatched-tool guess, so most invocations and their observed shell executions became separate Tool and Command activities. The wall then rendered both as Action bricks. Late `item_completed` rows were also ordered by their completion line rather than command start, placing an earlier background command after a later invocation.

Authoritative correlation evidence:
- Supplied rollout: 62 Command activities correlated (58 tools merged into 58 one-to-one Action bricks; 4 commands from 2 one-to-many tool invocations remain distinct). Correlated by process/session ID (for example tool output `64142` with command `process_id: "64142"` → `Recorded`), output equality, and recorded PowerShell scripts/template expansions (for example `${load('task')}` expanding to `tasks/2026-12-13-managed-gev.md`). No timing-only fallback is used.
- Ordering discrepancy: old #115 is Command `2fbbe304898891c196eb1f0fe9f57051850fe1ce607b08d7a5cff441c10d06af`, source record line 289 (`CommandExecution exec-2ac275c1...`, recorded start `2026-12-13T15:06:54.940Z`, completion `15:07:26.542Z`). Its invocation is Tool `da2166df655d4a96b5b1aaaf208e5baf8f8e7a7689f751d33d37b1c02a6dff58`, lines 276/278 (`call_8ff218...`, invocation `15:06:54.921Z`, running cell `g14:37`). Old #113/#114 are Tool `350cd5b056daf922a4786fc46282d275478777fded190b8efbf1c159c583f7da`, lines 282/285 (`call_12c580...`, `15:07:00.168Z`), and Command `28c56003d0926d5c295685878cb628f58f7f8b281b46cce860a05e36dd59dcda`, line 284 (start `15:07:00.391Z`, completion `15:07:01.821Z`). Invocation/start evidence puts the first Action before the second even though its completion row is much later.
- Before/after projection and Detail: before, the background invocation and command appeared as separate bricks around #113/#115 (wrapper `await eval(...)` brick plus actual PowerShell brick). After, the same full session projects 256 activities into 159 bricks with 58 Action bricks; target Action `da2166df...` is slot #82 and Action `350cd5b0...` is slot #84. Detail/Copy for #82 shows `## Action` with `git apply --cached -- target/managed.patch ... && git diff --cached --stat` once, `Shell: pwsh.exe`, working directory, `Exit code · 0`, the Tool Result, and a collapsed `Action · original invocation`; metadata exposes the member Command `2fbbe304...`.

Verification:
- `cargo test --lib session::` — 96 passed, 3 ignored.
- `cargo test --lib session::group::tests` — 17 passed (includes duplicate Action, live/offline projection, ambiguous/concurrent, one-to-many, polling/wait, failed invocation and late-start ordering regressions).
- `cargo test --lib session::content_tests`, `app::content_access_tests`, `app::round_normalization_tests` (15 passed, including new live Action Detail/selection regression), `app::session_target_tests` (10), `app::workspace_tests` (10), `app::live_tests` (5), `ui::tests` (20) — all passed.
- `cargo test --test duration_terminal` — passed; `cargo test --tests --no-run` compiled all targets.

Remaining limitations:
- Full unfiltered `cargo test --lib` was not completed: several environment-dependent PTY/detached-terminal tests ran past 60 seconds and the run timed out. No failure in affected session/projection/Copy/Export/UI suites was observed.
- Script correlation handles exact strings, simple `${...}` template interpolation, quoted literals and `@'...'@` heredoc wrappers; exotic shell escaping or dynamically generated scripts without output/process IDs remain unlinked rather than guessed.
- The actual command is shown once in the logical Action and default Detail/Copy; expanding original invocation or a complete Export intentionally exposes the original wrapper, which contains the command text again.
- Per instructions no permanent docs were changed; `docs/SESSION-IMPORT.md` still states Execution follows first-observation file order, which is now materially qualified by recorded command start ordering for late completion rows.

## Requirements

- [x] Correlate Codex exec invocation with its observed shell execution using recorded evidence; present reliable one-to-one pairs as one logical Action brick while preserving both activities, records, relationships and structured resources.
- [x] Preserve distinct operations for one-to-many, parallel, repeated, polling, failed, and ambiguous or missing relationships.
- [x] Correct late-arriving command ordering using recorded chronology without inventing precision.
- [x] Preserve six-category vocabulary, display preferences, Context membership, inference boundaries, disclosure, pins, structured access, Copy and complete Export.
- [x] Keep live and offline final projections consistent; late execution evidence must not create permanent duplicate bricks or disrupt selection.
- [x] Add focused regression tests covering duplicate correlation, ambiguous/concurrent cases and ordering.

## Original prompt (verbatim)

# Q4.0e — Action Correlation and Chronological Ordering

Repository: `gevh`

Expected checkout: `C:\Users\ncode\scripts\gevh`

Reference revision: `1026276`

Follow AGENTS.md. Verify the repository and current baseline. Do not modify gev.

## Reference material

Codex rollout:

`C:\Users\ncode\.codex\sessions\2026\12\13\rollout-2026-12-13T22-46-02-01a26fde-2ff0-7c10-ae3f-a4811687d147.jsonl`

Resolve under CODEX_HOME or the default Codex home.

Comparison files:

- `C:\Users\ncode\Downloads\codex-rollout-to-markdown.py`
- `C:\Users\ncode\scripts\gevh\codex-session-01a26fde-2ff0-7c10-ae3f-a4811687d147.md`

Use these read-only. Do not commit private recording contents.

## 1. Duplicate visible actions

Physical inspection shows that one Codex exec invocation appears as two nearby Action bricks.

The first contains the original tool invocation, including the JavaScript wrapper and Call item · completed.

The second contains the actual PowerShell command, shell, working directory and exit code.

Example command:

`Get-Date -Format o; git status --short; ls -Name; ls tasks -Name; rg --files src; ls .. -Name; cargo build --release`

Trace the authoritative relationship between the tool invocation and the observed shell execution.

Where a reliable one-to-one relationship exists, present them as one logical Action brick with:

- Actual command displayed once.
- Associated execution metadata, status and timing.
- Tool Result.
- Original invocation details accessible independently.

Preserve both underlying activity identities, records, relationships and structured resources.

Do not correlate activities solely by adjacency or matching command text.

Examine one-to-many invocations, parallel executions, repeated commands, polling operations, failed invocations and missing relationships. Preserve distinct operations where correlation remains ambiguous.

Reuse the existing projection and semantic document mechanisms where possible. If the necessary relationship is missing, add only the narrowly required evidence-based correlation.

## 2. Chronological ordering

In the supplied recording, the maintainer observes that brick #115 should appear before #113 according to the parsed transcript.

Identify the actual activities by stable identity and source records, since brick numbers may change after grouping.

Compare source-record order, invocation time, execution start, completion and late-arriving results.

Correct the ordering mechanism if the discrepancy is demonstrated by the raw recording.

Preserve legitimate concurrency and avoid inventing precise ordering where evidence is unavailable.

## 3. Preservation

Preserve the six-category vocabulary, harness-specific display preferences, Context membership, inference boundaries, Detail disclosure, pins, structured access, Copy and complete chronological Export.

Live and offline ingestion should produce consistent final projections. Late-arriving execution evidence must not create permanent duplicate bricks or unnecessarily disrupt selection.

## Verification and report

Provide focused regression tests covering both reported defects, including ambiguous and concurrent cases.

Report:

- Root cause of the duplicate Action bricks.
- Authoritative correlation evidence.
- The exact activities involved in the ordering discrepancy.
- Before/after projection and Detail examples.
- Remaining recording limitations.

Do not introduce command decomposition, new wall modes, glyphs or unrelated adapter changes.

Commit locally with the task record. No push, merge or permanent documentation changes.

## Task record

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-19 01:11 +08:00
Completed: 2026-12-19 01:53 +08:00
