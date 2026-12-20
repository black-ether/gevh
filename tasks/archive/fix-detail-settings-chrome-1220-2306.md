# fix — Detail settings and chrome corrections

Agent: pi (DeepSeek-V4.1-Flash-1214)
Started: 2026-12-20 23:06:08 +0800
Completed: 2026-12-20 23:37:00 +0800

Baseline: `40f7eee3912a938876ed1fcc04f8fd06059292cd` on `q3-terminal-recording`.

## Report

- Outcome: done. All requested corrections are implemented and verified; item 8 was investigated only and its behavior was not changed.
- Implementation SHA: `7f1efbb73a5d985a42eb53a972991343bf0a9c55` (closing archive commit follows; local only, not pushed or merged).
- What changed:
  - Detail header controls: Pin (`\u{f08d}`) and Settings (`\u{f1de}`) keep the same header-row alignment, glyphs and actions, with a blank column added between them; their 1x1 hit regions are disjoint.
  - Section visibility: semantic `SectionKind` identities now cover primary sections plus instruction roles (`Instructions · base/system/configuration/developer/injected`) and nested operations (`Command`, `Recovered command`, `Poll · Write stdin`, `Poll · Wait`, `Question`, `Approval`, `Sleep`, `Write`, `Tool`, `Unsupported arguments`, `Original invocation`, action/file/retrieval categories). Legacy `harness_input`/`execution`/`native_expression` preferences still govern their descendants when no specific override exists. Popup rows are grouped (Sections, Instructions, Execution operations, Command execution, Actions), scroll when needed, persist/reset with `detail.section.*`, and temporary per-view disclosure remains unchanged. Hiding Poll removes only the Poll subtree; the parent Execution header/content remains.
  - Recovered-command clutter: the ordinary Detail metric `Recovered commands · invocation-level evidence · … · expression ownership unresolved` was removed from the document builder (so terminal Detail and ordinary Markdown body no longer show it). The actual recovered native command remains visible; the same provenance/ownership-uncertainty statement is emitted in terminal Metadata and Metadata Markdown instead. Association/ownership semantics were not changed.
  - Bottom bar: removed the displayed `(copy path)` hint, the mode label (`Round`/`Context`) and the bottom-left ` text `/` emoji ` indicator. The session identifier remains clickable and copies the absolute recording path; the `e` text/emoji switch still works; identifier, title, timestamp, duration, feedback and provider/model/profile controls remain.
  - Git metadata: removed the separate recorded repository row and its Display setting; added one-shot checkout metadata to the top bar as `branch · short-hash` (e.g. `q3-terminal-recording · 40f7eee`). The old row showed recorded session-start `Repository.branch` (often `main` in recordings/fixtures), not the checked-out branch. `git_metadata::inspect_checkout` reads branch and commit from the same resolved repository root (`git -C root symbolic-ref --short -q HEAD` and `git -C root rev-parse --verify HEAD`), reuses `Repository::branch_label`/`short_head`, renders `detached · hash` for detached HEAD, `branch · no commit` for unborn HEAD, and omits Git text for non-Git/unavailable metadata. It runs once at app construction; no monitoring, polling or file watching was added.
  - Tool result status: added independent `detail.tool_result_status` (default On, popup `Tool result status`, persisted/reset). Result-status lines (`Result · recorded`, `Results · N recorded`, `Result not recorded`, `Result · Recorded/Inferred`, failed tool-result status, unavailable/ambiguous result notices) are tagged separately and hide without hiding tool invocation, arguments, patch/diff or result payload sections.
  - Progress numbering: Progress sections use session-wide chronological occurrence order (`Progress 1`, `Progress 2`, …) computed before settings filtering; hidden/folded/revealed sections keep their numbers, and non-Progress sections are not counted or numbered.
- How: extended `detail_settings.rs` and the Detail popup; tagged semantic sections/progress records/result status in `session/document.rs`; added provenance helpers in `session/hierarchy.rs` and Metadata emission in `execution.rs`/`session/markdown.rs`; added `git_metadata.rs` and the top-bar field/rendering; removed the repository row/bottom-bar chrome and updated focused tests across app/ui/session suites.
- Verification:
  - `cargo fmt --all -- --check`: exit 0.
  - Focused (`--test-threads=4`): detail settings 15 passed; round detail 3 passed / 3 ignored; playback 18 passed / 2 ignored; repository metadata 5 passed; git metadata 4 passed; UI 20 passed; recovered-command hierarchy regressions passed.
  - Full suite once: `cargo test -- --test-threads=4` exit 0 — lib 691 passed / 0 failed / 17 ignored, main 9 passed, `duration_terminal` 1 passed, bench/inspect/doc 0.
  - New regression coverage: independent Poll vs Execution hiding; independent Instructions developer Open/Hide; popup labels; Tool result status independence and persistence/reset; sequential session Progress numbering and hide/fold/open stability; Pin/Settings separation and disjoint hits; bottom-bar cleanup plus text/emoji switch; top-bar live checkout vs recorded main, detached/unborn/narrow widths, and one-shot Git helper; recovered provenance absent from ordinary Detail and present in Metadata.
  - Before/after samples (actual TestBackend frames, `codex.jsonl`, 130x30, baseline `40f7eee` vs final):
    - Top bar before: `CPU — · RAM — · Disk — · Net — ... 🗔` (no Git); after: `CPU — · RAM — · Disk — · Net — ... q3-terminal-recording · 40f7eee 🗔`.
    - Header before: `... Live  `; after: `... Live    ` (blank column, disjoint hit cells).
    - Round 1 before: `▾ Progress` and inside Execution `Recovered commands · invocation-level evidence · Inferred · expression ownership unresolved`; after: `▾ Progress 1`, no ordinary provenance line, recovered command still listed, Metadata includes `Recovered command · invocation-level evidence · Recorded · expression ownership unresolved`.
    - Bottom bar before: ` text Provider: -- ▾ Model: -- ▾ Profile: -- ▾  codex · id1 · (copy path) · Untitled · Round · 26/12/12/19/48 · 11.2 min`; after: `Provider: -- ▾ Model: -- ▾ Profile: -- ▾  codex · id1 · Untitled · 26/12/12/19/48 · 11.2 min`.
    - Tool sample before/after: `▾ Tool · apply_patch` + patch payload + `Result · recorded`; with Tool result status Off the same tool section and `*** Begin Patch` payload remain while `Result · recorded` disappears.
- Implementation locations: `src/detail_settings.rs`, `src/session/document.rs`, `src/session/hierarchy.rs`, `src/execution.rs`, `src/session/markdown.rs`, `src/git_metadata.rs`, `src/app.rs`, `src/app/detail.rs` (unchanged behavior), `src/ui.rs`, `src/app/input_key.rs`, `src/app/persist.rs`, focused tests in `src/app/*_tests.rs`, `src/session/hierarchy/tests.rs`, `src/ui.rs`.
- Left over: Item 8 was research-only and unchanged, as required; private `GEVH_REFERENCE` tests were not run (no private rollout env var); verification was headless TestBackend plus Git-invoked unit tests, not manual Windows Terminal review. Pin/Settings spacing was kept on the existing header row as a visible blank column to preserve current alignment rather than stacking controls and consuming content rows.

### Investigation — unexpected `#0 Supplementary evidence`

Exact code path (baseline `40f7eee`):
- Clearing selection in Round mode reaches `App::detail_id` (`src/app/detail.rs:358-388`): when `view.sel` is absent/invalid, the fallback checks `view.mode == WallMode::Round` and `!document::supplementary_activities(snapshot).is_empty()` and returns `DetailId::Supplementary` (`:377-386`).
- `document::supplementary_activities` (`src/session/document.rs:3957-3993`) collects (a) turn standalone activities whose `owner_round_id()` is `None` and which are not execution command IDs, then (b) unassociated and ambiguous activities, de-duplicated by ID.
- `ActivityResource::owner_round_id` (`src/session/hierarchy.rs:1181-1192`) reads the projection association; ambiguous/unowned entries return `None`.
- `group::activity_ownership` (`src/session/group.rs:200-245`) assigns Instructions/User activities only to a model in the same turn (`turn_conflict` blocks cross-turn ownership). Codex `round()` (`src/session/codex.rs:994-1006`) copies all sampled history items up to `sampled_through_sequence` into `round.inputs` as `Inferred`, regardless of turn. Thus turn-1 occurrences can appear in turn-2 round inputs while remaining unowned.
- The `#0` number is not an activity index: for `supplementary_target`, `draw_detail_tab` hardcodes `(id=0, title="Supplementary evidence", Status::Unknown, ...)` (`src/ui.rs:3080-3088`), and the header builds `format!("#{id} ")` (`src/ui.rs:3245-3246`). `target_event_index` also returns `Some(0)` for Supplementary merely to satisfy event resolution (`src/app/detail.rs:320-323`). The body line `Supplementary evidence · N activities outside rounds` comes from `document::supplementary` (`src/session/document.rs:4028-4034`), and each activity line `Activity … · Instruction · status Unknown · Duration · Unavailable · line 3 · Evidence Recorded` comes from `:4035-4075`.

Recorded evidence (28-line Codex rollout `…01a2837a-ac67-7961-8128-ce8622e82deb.jsonl`): 1 model round exists (turn `01a2837b-c409-…`), while `supplementary_activities` returns exactly four rows:
1. Base instructions, `c808f473…b8d535f57`, Kind `Instruction`, line 1 (`session_meta.base_instructions`), turn `None`, owner round/turn `None`, category `Unassociated`, routine harness/system instructions.
2. Developer instructions, `7dd5f396…f38ce1`, Kind `Instruction`, line 3 (role developer: `<skills_instructions>` + `<permissions instructions>`), turn `01a2837b-360c-…` (turn 1, zero rounds), owner round `None`, owner turn turn 1, category `Turn-owned standalone`, routine harness instructions.
3. Injected user instructions, `c5cb44dd…c696c02`, Kind `User`, line 7 (role user, `# AGENTS.md instructions … <environment_context>` classified as `HarnessInput` by `is_injected_text`), turn 1, owner round `None`, owner turn turn 1, category `Turn-owned standalone`, routine injected harness instructions.
4. User message `00aa7649…b64b`, Kind `User`, line 9, content `hello`, turn 1 (zero rounds), owner round `None`, owner turn turn 1, category `Turn-owned standalone`, genuine user input.

Rows 2–4 are also present in round 1's inferred `inputs` (lines 3, 7, 9, 17, 18, 21, 23), but cross-turn ownership deliberately prevents turn 2's round from owning turn-1 activities; line 1 is not in any round input. The first rendering line shown in the prompt is row 2 (line 3). Routine harness instructions account for 3 of 4 rows (base, developer, injected AGENTS); the fourth is the genuine turn-1 `hello` in a turn that has no round. Classification as “outside rounds” is therefore literally true for ownership, but misleading for rows 2–4 because they are consumed as inferred round inputs and rows 2–3 are routine harness metadata.

Why only some sessions: the fallback requires Round mode, no valid selection (or zero slots), and a non-empty `supplementary_activities` result. Sessions whose activities are all owned by rounds/executions (or excluded command IDs) have no supplementary rows; Context mode has no fallback; Live returns `live_id` before the fallback (`detail.rs:360-367`); pinned Detail returns the pin and never falls back (`:369-371`). Playback operates on the incrementally delivered snapshot, so early prefixes with base/standalone instructions can expose Supplementary during playback and it can disappear as rounds arrive or after seek; zero-round sessions always have `sel=None` and immediately reach it. Pinning Supplementary is possible while it resolves and then waits for a playback snapshot that still resolves it; Follow/Live avoids it unless unpinned non-live selection is cleared.

Assessment: the automatic fallback was intentional for zero-round/standalone evidence access, but `#0`/`unknown` is a presentation defect (hardcoded placeholder ID/status) and treating routine instructions plus cross-turn sampled inputs as “supplementary evidence outside rounds” is a classification/presentation defect rather than an ownership-semantics bug. Minimal recommended correction (not implemented): limit the automatic fallback to zero-round sessions (or require an explicit Supplementary route), render a neutral header without `#0` and `Status::Unknown` for Supplementary targets, and exclude routine base/developer/injected harness instructions (and preferably occurrences already represented in a round's inputs) from the supplementary row collection. Do not change ownership/turn-conflict semantics.

## Requirements checklist

- [x] Detail Pin/Settings spacing increased; alignment, glyphs, functionality and non-overlapping hit regions preserved (implemented as a blank header column on the existing row).
- [x] Complete semantic section visibility settings covering all document builders incl. nested operations; stable identities; grouping; existing settings/persistence/temporary overrides preserved.
- [x] Recovered-command provenance clutter removed from ordinary Detail; recovered command visible; provenance/ownership uncertainty preserved in Metadata; semantics unchanged.
- [x] Bottom bar removes `(copy path)`, `Round`, and text/emoji indicator while preserving path-copy behavior, text/emoji switching, session identifier, timestamp, duration and unrelated controls.
- [x] Git metadata relocated from bottom bar to top bar as `branch · short-hash`, using actual checked-out branch and matching commit from same repo/checkout; detached/non-Git/unavailable behavior preserved; reuse existing `Repository` presentation infrastructure with one-shot root query.
- [x] Tool result status setting independent across tool types/harnesses; does not hide payloads.
- [x] Progress sections numbered sequentially in chronological occurrence order, stable under hide/fold/reveal, excluding non-Progress sections.
- [x] Investigate unexpected `#0 Supplementary evidence` only; report exact code path/evidence and minimal recommendation without changing behavior.
- [x] Verification: formatting, focused tests, full suite once with `--test-threads=4`, before/after samples.
- [x] Constraints honored; local commit only; no private recordings committed; PLAN.md/MAP.md untouched.

## Original prompt

# Q4.1d — Detail settings and chrome corrections

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: current local HEAD. Record exact revision.

Follow AGENTS.md.

## 1. Detail button spacing

Increase the vertical spacing between the Pin and Settings buttons.

Keep their current alignment, glyphs and functionality. Ensure their mouse hit regions do not overlap.

## 2. Complete section visibility settings

The current settings popup does not cover all rendered section types.

Missing examples:

- Poll · Write stdin
- Instructions · developer

Inspect all semantic section types emitted by the Detail document builders, including nested execution operations.

Ensure every applicable section type has an independent Hide/Fold/Open setting.

In particular, hiding Poll must not hide its parent Execution section.

Use stable semantic section identities, not rendered heading text.

Organize the settings into primary sections and nested operation sections if necessary.

Preserve existing settings, persistence and temporary disclosure overrides.

## 3. Remove recovered-command provenance clutter

Remove this text from ordinary Detail:

Recovered command · invocation-level evidence · Recorded · expression ownership unresolved

Keep the actual recovered command visible.

Preserve provenance and ownership uncertainty in Metadata.

This is a presentation change only. Do not change association semantics or imply expression-level ownership.

## 4. Bottom bar cleanup

Remove the following displayed text:

- (copy path)
- Round
- text — the bottom-left text/emoji indicator

Preserve the session identifier's clickable path-copy behavior.

Preserve the text/emoji switching functionality; remove only its displayed indicator.

Keep session identifier, timestamp, duration and unrelated controls.

## 5. Git metadata relocation

Move existing Git metadata from the bottom bar into the top bar.

Display only:

branch-name · short-commit-hash

Example:

q3-terminal-recording · 83bdb71

Display the actual currently checked-out branch rather than always displaying main.

Investigate why the existing implementation reports main and correct the source of that value.

Branch and commit hash must refer to the same repository and checkout.

Preserve appropriate behavior for detached HEAD, non-Git directories and unavailable metadata.

Reuse existing Git metadata infrastructure. Do not introduce a new Git monitoring subsystem.

## 6. Tool result status visibility

Make tool result status lines independently configurable.

Example:

▾ Tool · apply_patch
*** Begin Patch
...
*** End Patch
Result · recorded

The user must be able to hide "Result · recorded" without hiding the tool invocation or patch content.

Inspect equivalent status lines across other tool types and harnesses.

Add a consistent Tool result status setting alongside the existing command execution information settings.

Do not confuse result status metadata with actual tool result payloads.

## 7. Progress numbering

Number Progress sections sequentially:

▾ Progress 1
▾ Progress 2
▾ Progress 3

Use chronological progress occurrence order within the session.

Numbering must remain stable when sections are hidden, folded or revealed during playback.

Do not count non-Progress sections.

## 8. Investigate unexpected #0 Supplementary evidence

Research only for this item. Do not change its behavior.

Recording:

C:\Users\ncode\.codex\sessions\2026\12\17\rollout-2026-12-17T18-09-44-01a2837a-ac67-7961-8128-ce8622e82deb.jsonl

When no brick is selected, Detail sometimes displays:

#0 Supplementary evidence  unknown

Supplementary evidence · 4 activities outside rounds

▾ Supplementary · Turn-owned standalone · ...
Activity ... · Instruction · status Unknown · Duration · Unavailable · line 3 · Evidence Recorded

Investigate:

- Why clearing selection activates Supplementary Detail.
- Where the #0 index originates.
- Why this behavior appears in some sessions but not others.
- The identities, types and ownership of all four supplementary activities.
- Whether these activities are correctly classified as outside rounds.
- Whether routine harness instructions are responsible.
- Whether this is intended fallback behavior, a presentation defect or an ownership defect.
- How this interacts with pinning, follow mode, playback and zero-round sessions.

Report the exact code path and recorded evidence.

Recommend a minimal correction, but do not implement it.

## 9. Verification

Verify:

- Pin/Settings spacing and hit testing.
- Independent visibility of nested sections.
- Settings persistence and reset.
- Recovered command content and Metadata preservation.
- Bottom bar cleanup and path-copy interaction.
- Actual Git branch and matching commit hash.
- Tool result status visibility.
- Stable Progress numbering.
- Existing playback reveal gating.
- Existing pin/follow behavior.

Run formatting, focused tests and the full suite once with --test-threads=4.

Provide actual before/after samples.

## Constraints

- No Flow mode.
- No new wall modes.
- No parser grammar expansion.
- No semantic ownership redesign.
- No Changes tab or file watching.
- No supplementary evidence behavior changes.
- No new dependencies or recording-format changes.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recordings.
- Commit locally; do not push or merge.

Report exact SHA, corrections, tests, limitations and the separate #0 investigation findings.

Stop after this task.
