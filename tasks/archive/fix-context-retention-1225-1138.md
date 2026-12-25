Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
Start time: 2026-12-25T11:38:04+08:00
End time: 2026-12-25T12:08:22+08:00

- Q5.4a-E1 verdict: ACCEPT.
- Outcome: done. Context retention now uses one authoritative revision-scoped calculation that requires a strictly earlier round, shared by interactive Context Detail, SessionAccess/Markdown and internal Context projections. The current-round false retention classification is removed without changing occurrence identity, evidence, ordering, serialization, playback or live-preparation behavior.

## Requirements checklist

- [x] Record Q5.3-E2 acceptance in the existing task record and complete its checklist; verify ancestry, production identity and record exact starting revision.
- [x] Confirm the ContextOccurrence::prior vs Context::input retention discrepancy in current production code and reproduce it with a minimal regression fixture.
- [x] Inventory all consumers of both retention implementations and inspect access/context/projections/interactive/Markdown paths.
- [x] Establish one authoritative retention calculation preserving occurrence identity, matching rules, evidence, compaction semantics and Codex/gev distinctions.
- [x] Reuse revision-scoped Context or semantic projection data; make interactive, access APIs and Markdown use one retention definition; remove superseded calculations; avoid new session-sized indexes.
- [x] Preserve stable occurrence/round identities, ordering/multiplicity, raw evidence, provider token usage, serialization, playback reveal boundaries, revision isolation and background live preparation.
- [x] Add focused regressions for current-round first appearance, strictly earlier retention, same-round repetition, identical content distinct occurrences, missing/unavailable evidence, compaction/reintroduction, turn transitions, Codex and gev fixtures, playback prefixes, successive live revisions, interactive/Markdown agreement and snapshot revision isolation.
- [x] Run complete serial Windows regression suite, clippy/fmt checks.
- [x] Compare frozen 45-, 171- and 535-round recordings with accepted baseline and classify artifact differences.
- [x] Measure Context projection construction and access costs in release to ensure no repeated session-wide scans.
- [x] Record implementation, verification and limitations in task record, commit locally, await independent evaluation.
- [x] Q5.4a-E1 acceptance recorded: accepted production revision `b72445f493b2d7035549f1ea7e22ee4416e7dc56`, closing record `0dda0e3c55bfa5a55d6f4a81cdd22bcb81a25cad`.

## What changed

- Prerequisite: updated `tasks/archive/fix-nonblocking-live-retirement-1225-0942.md` with `Q5.3-E2 verdict: ACCEPT` and completed its checklist in prerequisite commit `3a1dbc4`. Verified accepted production `224db80c9c4c10b5860aae47f703ec271bc59b62` and closing record `6652c7f2f53c7ba04b36b01ae3178abb1341f769` are ancestors of the starting HEAD `98cab207b46ebad52e22634913c1b9c9ebc7ce14`.
- `src/session/projection.rs`: moved the existing first-round source-line membership map into revision-scoped `SemanticProjection` as private `context_first_round`, populated in the existing authoritative round pass. Added `SemanticProjection::prior_round(line, round_number)`, returning the earliest referenced-input round strictly earlier than `round_number` (O(1) lookup).
- `src/context.rs`: removed redundant `Context.first_round` and its construction loop. `Context::input.prior` now reads the shared projection value through `prior_round`; row construction, origins, references, token sampling and ordering are unchanged.
- `src/session/access.rs`: removed the per-call `ContextOccurrence::prior` scan over all activities/rounds (which included the current round). It now requires reference evidence and reads the same `prior_round` projection value as interactive Context Detail.
- Tests/fixtures: added `tests/fixtures/context-retention.jsonl` (minimal Codex fixture) and focused regressions in `src/context/tests.rs`, extended interactive/Markdown agreement coverage in `src/app/content_access_tests.rs`, added playback-prefix coverage in `src/session/playback/tests.rs`, and added successive live-revision coverage in `src/app/background_live_tests.rs`.

## How

**Baseline reproduction.** Before the correction, `retention_requires_a_strictly_earlier_round` failed on the new fixture at round 1 input 1 (line 1): interactive `Context::input.prior` was `None`, while `ContextOccurrence::prior()` returned `Some(1)` and Markdown claimed `also in round 01`. Code inspection confirmed `ContextOccurrence::prior` looped through `number <= self.round_number` (inclusive), whereas `Context::input` filtered `first <= n` for the 0-based row index (strictly earlier round).

**Canonical retention definition.** An occurrence qualifies as previously retained only when it carries existing `reference` evidence and a reference-bearing input occurrence with the same source line appeared in a round strictly earlier than the occurrence's current round. The result is the earliest such one-based round number. Current-round first appearances and same-round repetitions of a first appearance return `None`; matching is by source line plus reference presence, never identical content/content_id. Missing references return `None`. `Evidence::Unavailable` still uses the same retention criterion and retains its existing unavailable-evidence wording. Compaction does not reset the earliest-round map: a referenced occurrence reintroduced after compaction retains an earlier-round classification when the same source line/evidence existed earlier; replacement occurrences without references never qualify even with identical content. Codex history references are matched as before; gev occurrences without references remain unretained.

**Consolidated paths.** One calculation now lives in `SemanticProjection::context_first_round`/`prior_round`. Removed: `Context.first_round` construction and lookup, and `ContextOccurrence::prior`'s session-wide activity/round/input scan. Consumers now sharing the projection value: `Context::input` → `execution::input_detail` interactive Context Detail and Context UI copy target resolution; `ContextOccurrence::prior` → SessionAccess API, Markdown context/round/occurrence serialization and interactive Detail copy. `ContextOccurrence::origin` was left unchanged.

**Expected presentation differences.** On frozen recordings, the only classification changes were inputs whose previous inclusive scan matched the current round: 45-round 157 inputs, 171-round 551 inputs, 535-round 1,700 inputs; zero output occurrences changed. Those inputs' interactive Detail changes from `Retained · ... · also in round NN` (or the unavailable variant) to `Prior retention unknown`; corresponding Markdown changes from `Retention: retained · ... · also in round NN` to `Retention: prior retention unknown`. All other semantic/evidence/transcript/presentation output is unchanged.

## Verification

- Exact revisions: starting HEAD `98cab207b46ebad52e22634913c1b9c9ebc7ce14`; accepted Q5.3 production baseline `224db80c9c4c10b5860aae47f703ec271bc59b62` (closing record `6652c7f2f53c7ba04b36b01ae3178abb1341f769`); implementation revision `b72445f493b2d7035549f1ea7e22ee4416e7dc56`. Working tree clean after the closing record commit.
- Focused regressions cover: first appearance in current round; retention from strictly earlier rounds; same-round repeated occurrences (retained and fresh); identical content with distinct occurrence identities; missing references and unavailable evidence; compaction replacement/reintroduction; Codex and gev fixtures; turn transitions; playback prefixes (including old prefix isolation and full-import agreement); successive live revisions (two appends, installed projection agreement and prior-snapshot isolation); interactive/Markdown agreement over all fixture inputs; published snapshot isolation from later ingestion.
- Complete serial Windows suite: `cargo test --all-targets --jobs 1 -- --test-threads=1` — lib **1,065 passed / 0 failed / 24 ignored**; main **10 passed**; `duration_terminal` **1 passed**; bench/inspect 0 failed. Release focused: retention-related 32 passed, interactive/Markdown access 1 passed, successive live revisions 1 passed, same-round strict-prior regression 1 passed, compaction reintroduction 1 passed. `cargo build --release --jobs 1` passed.
- `cargo clippy --all-targets --jobs 1` status 0; no diagnostics in changed code (existing repo warnings remain in untouched modules/other tests). Changed files formatted with rustfmt; `git diff --check` clean. Repo-wide `cargo fmt -- --check` still reports pre-existing formatting differences in untouched files (`src/app/input_mouse.rs`, `src/app/note_conflict_tests.rs`).
- Frozen recording comparison against preserved accepted Q5.3 baseline artifacts for 45/171/535 rounds: `content`, `raw_records`, `session`, `occurrences`, `exec_metadata`, `provenance`, evidence Markdown and transcript SHA-256 all identical to the accepted baseline; only Context retention presentation changed as classified above (157/551/1,700 input classifications; zero output classifications). No unrelated semantic/evidence/transcript/presentation changes.
- Release performance (Windows, same host/frozen recordings, baseline from accepted Q5.3 output, implementation from probe log in `../scratch/gevh/fix-context-retention-1225-1138/`):

| Recording | Semantic baseline → impl ms | Context build baseline → impl ms | Projection::build baseline → impl ms | Context input access (all inputs) |
|---|---|---|---|---|
| 45 | 2.42 → 2.73 | 0.08 → 0.03 | 3.58 → 3.81 | 3,497 inputs: 0.17 ms, 50.0 ns/input |
| 171 | 13.43 → 13.28 | 1.01 → 0.37 | 16.99 → 22.99 | 47,206 inputs: 2.84 ms, 60.2 ns/input |
| 535 | 72.13 → 79.71 | 6.85 → 2.70 | 152.36 → 99.74 | 303,682 inputs: 22.76 ms, 75.0 ns/input |

  Context construction no longer builds its own retention map, and access performs one O(1) projection lookup per referenced input rather than a repeated activity/round/input scan; combined semantic+Context construction remains comparable within host run-to-run variance.

## Left over

- `ContextOccurrence::origin` still computes its origin with per-call activity scans; it is a separate existing cost outside this retention correction and was preserved unchanged.
- Repo-wide pre-existing clippy/fmt debt in untouched modules is unchanged; no out-of-scope Context wall, Execution/Turn wall, harness adapter, token-accounting, projection-scheduling or documentation changes were made.
- Performance numbers are release measurements on one Windows host using the existing target; baseline numbers are the preserved accepted Q5.3 probe outputs rather than a rebuilt baseline worktree, per the environment constraint against additional build worktrees/targets.

## Original prompt
