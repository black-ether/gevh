# Q4-P6a-A1 — Reconciliation dependency audit

- Agent: pi (DeepSeek-V4.1-Flash-1214 / moyu)
- Started: 2026-12-21 20:06:47 +0800
- Completed: 2026-12-21 20:18:30 +0800

## Current report

Outcome: done. Recommendation **A — hybrid reconciliation is safe and sufficiently beneficial** when implemented as a process-derived Recorded pass at the existing dirty boundaries plus the existing full reconciliation at finalization.

- What changed: no production source change; temporary probes in `src/session/codex.rs` and `src/session/codex_tests.rs` were removed; only this archived audit report remains.
- How: inspected `codex::State::reconcile_commands` and all `State::read` mutation sites; reproduced both E1 divergences with incremental vs deferred streams; ran nine temporary adversarial probes; prototyped a process-only reconciliation pass and compared it with incremental ingestion on the frozen 535-round recording.
- Verification: temporary probes removed and `git status` clean before adding this report. E1 Cases A/B and seven other probes matched incremental under the prototype; the 535-round release fingerprint matched exactly (`full_fingerprint` equality).
- Left over: hybrid counters were not separately instrumented (counts below are derived from Q4-P5 + code); only the frozen 535 file was prototyped; no full regression suite or private benchmark matrix was run; evidence grades/precedence were not changed.

### 1. Exact evaluated revision

- Repository `black-ether/gevh`, branch `q3-terminal-recording`.
- Checked-out rejected candidate: `d467d78ac61e61cdbb726697ca38d9785925e701` (`feat: defer recorded-session command reconciliation until finalization`).
- Accepted baseline (parent): `48a8ef164596d9a12d4da1931fa2cf66d2cb390d`.
- Diff `48a8ef1..d467d78`: policy-only change in `State::read` (`policy == IngestionPolicy::Incremental` gates dirty reconciliation; `finish` still calls `reconcile_commands`); `Ingestor::snapshot` rejects complete streams; `import`/`Playback::load` select `CompleteRecording`.

### 2. Reproduction results

Temporary probe rows (all with turn `t1`):

**Case A — window adoption.** Rows: `tool_call("call-a", {"cmd":"alpha"})` → `tool_output("call-a", {"session_id":"9001"})` → command completion script `alpha`, window `w1`, process `9001` → `token_usage_record` window `w2`.

- Incremental transition:
  1. Command completion appends command, sets `reconcile_dirty` (`codex.rs:1915`), and `read` runs `reconcile_commands` (`codex.rs:2131`). `self.window` is still `None`, so `historical` is false (`codex.rs:1180-1183`); process index finds one compatible tool (`call-a`, line > compaction, turn compatible, call time ≤ command start; `codex.rs:1203-1218`). Link becomes `Parent{call-a, Recorded}`.
  2. Token usage sets `self.window = "w2"` (`codex.rs:1591-1593`) and dirties reconciliation. On the next pass the command reaches the Recorded-parent gate (`codex.rs:1155-1167`) and `continue`s before the historical check, so the Recorded parent is retained permanently.
- Deferred transition: reconciliation never runs before the window change. At `finish` (`codex.rs:2144`), `self.window == "w2"` while `prepared_command.window == "w1"`; `historical == true` (`codex.rs:1180-1186`) pushes `None` without matching. Result: parent lost.
- Probe result: `inc=Some((tool1, Recorded))`, `def=None`; fingerprints differ. Compaction window variant (compaction to `w2` after command in `w1`) reproduced identically (`inc=Recorded`, `def=None`).

**Case B — late ambiguous process evidence.** Rows: `tool_call("call-a", {"cmd":"alpha"})` → output `{"session_id":"9001"}` → command script `alpha`, process `9001` → later `tool_call("call-b", {"cmd":"beta"})` with call timestamp before command start → output `{"session_id":"9001"}`.

- Incremental transition: after command completion the process index has only `call-a` for `9001`, so `Recorded` parent is established. Later rows add `call-b` to the process candidates, but the command hits the Recorded-parent gate and skips rematching. Result retained `Recorded(call-a)`.
- Deferred transition: at `finish`, `process_index["9001"]` has `call-a` and `call-b`, both compatible (`call_ms <= start`), so `matches.len() == 2` and process matching yields nothing (`codex.rs:1203-1215`); no ambiguity flag is set, so matching falls through to script/literal matching, uniquely matches `call-a`, and writes `Inferred(call-a)` (`codex.rs:1272-1333`).
- Probe result: `inc=Some((tool1, Recorded))`, `def=Some((tool1, Inferred))`; fingerprints differ. Same divergence reproduced when an inferred parent was first established, then late process evidence made it unique Recorded, then a second compatible tool made process evidence ambiguous.

Exact state transitions responsible: (a) `self.window` mutates after command creation/adoption; (b) process-derived links are written with `Evidence::Recorded`; (c) the gate skips any command already carrying a `Recorded` parent on later passes. Thus the first pass that observes unique compatible process evidence makes an irreversible decision; deferral evaluates against final state instead.

### 3. Mutation and dependency table

`reconcile_commands` itself mutates only `cached_tools`, `cached_commands`, and command `Link::Parent` entries. Supporting `read` paths mutate the state it reads.

| Persistent/transient state | Producer / evidence | Persists across passes? | Can later passes revoke/replace? | Read by later ingestion? | Affects eligibility/precedence? | Timing-dependent? |
|---|---|---|---|---|---|---|
| Explicit command `Parent{Recorded}` | `item_completed` explicit `parent_call_id`/`call_id` lookup (`codex.rs:1855-1890`); explicit recorded ID | Yes | No; Recorded gate skips command | Only projection/consumers, not `read` | Yes: causes permanent skip of all reconciliation for command | No (created from row data at ingestion; lookup uses current tool state) |
| Process-derived command `Parent{Recorded}` | `reconcile_commands` process_index + compatible filter + unique match (`codex.rs:1203-1218`) | Yes | No; gate skips later passes | No | Yes: permanent skip; prevents inferred replacement | **Yes**: depends on `self.window`, `self.compaction`, tool evidence present and uniqueness at first pass |
| Inferred command `Parent` | Output match, script/template/long-literal match, scriptless fallback (`codex.rs:1220-1333`) | Only until next pass for that command | Yes: all `Parent` links removed and rebuilt each pass (`codex.rs:1341-1346`) | No | No gate; always recomputed unless Recorded | No in final state (depends only final tool/command/state), but intermediate snapshots differ |
| Non-Parent links (`ReplacesWindow`, `UnresolvedThread`, `RequestedBy`) | Other `read`/compaction/message paths; not written by `reconcile_commands` | Yes | Not by reconciliation | Round/history/compaction paths use native/structural state | No effect on command matching | No reconciliation timing effect |
| `cached_tools` / `cached_commands` | `prepare_tool_cache`/`prepare_command_cache`; derived from activity records/details/last detail value (`codex.rs:789`, `918`) | Yes, in adapter state | Rebuilt when `details.len()` or `records.len()` changes; otherwise reused | Yes, next reconciliation pass | Yes: candidate evidence/index contents | Only if append-only length contract fails; currently relies on append-only records/details and immutable content refs |
| Per-pass indexes (`process_index`, `output_index`, `input_exact_index`, `literal_exact_index`, `script_templates`, `script_long_literals`, `turn_index`, `owners`, `terminal`) | Built from caches/current `Session` every pass (`codex.rs:1059-1173`) | No (transient) | Rebuilt each pass | No | Yes: candidate selection, active-filter terminal time, scriptless turn candidates | Rebuilt from current state, so not stale across passes |
| `commands: Vec<usize>` | Appended when a Command activity is created (`codex.rs:1915-1919`) | Yes | Never removed | Yes: reconciliation iterates it | Yes: set of commands eligible for reconciliation | No (append-only membership) |
| `self.window` | Set from first response window, token usage/round window, or compaction (`codex.rs:1589-1593`, `1932-1936`, `2102`) | Yes | Yes, later rows can replace/adopt | Yes: historical check and round creation | Yes: `historical` skips matching entirely | **Yes**: causes Case A divergence |
| `self.compaction`, `self.history` | `compacted` rows (`codex.rs:2086-2117`) | Yes | Replaced on later compaction | Yes: round history reconstruction, candidate `line > compaction` | Yes: hides pre-compaction tools | Timing-sensitive via compaction order |
| `self.turn`, `self.current` | Turn context/task events, round state (`codex.rs:1760-1806`, `1595-1660`) | Yes | Yes | Yes: scriptless fallback scope, round association | Yes: scriptless fallback and activity turn assignment | Yes through current mutable state |
| `reconcile_dirty` | Set by command creation, tool call/result detail append, first window assignment, turn change, compaction (`codex.rs:1804`, `1915`, `1934`, `2024`, `2086`) | Until end of each `read` | Cleared each row; policy can skip execution | Yes: controls whether a pass runs | Yes: decides reconciliation timing | Yes by design |
| Command unresolved diagnostics | Explicit historical/parent lookup failures or ambiguous call (`codex.rs:1889-1905`) | Yes | No | No | Only unresolved activity records; not matching eligibility | Row-order dependent |
| `MessageMatch` / `message_completion` | Message/item reconciliation in `read` (`codex.rs:23-42`) | Yes | Ambiguity permanent | Other message link consumers | Not command matching | Independent of command reconciliation |

### 4. Matching-stage independence findings

- **Existing Recorded-parent gate** (`codex.rs:1155-1167`): reads only command links and skips all stages. This is the history-dependent gate that makes process-derived Recorded links permanent.
- **Historical/window compatibility** (`codex.rs:1180-1186`): reads cached command window and current `self.window`; runs before all matching and can suppress process matching. Must be reproduced in any process-only pass at the same dirty boundaries.
- **Process/session identity matching** (`codex.rs:1203-1218`): builds and reads only its own `process_index` over non-wait tools' output-derived session IDs, plus per-tool `compatible` conditions (turn, line > compaction, call_ms ≤ command start). It does **not** depend on previously inferred parents, candidate selection by another stage, links of other commands, command iteration order, or terminal/output/script indexes. It does depend on mutable state (`self.window`, `self.compaction`, command/tool turns) and on cache validity. It runs before inferred stages and only its own uniqueness selects `Recorded`.
- **Output matching** (`codex.rs:1220-1248`): independent of command links; uses output hash index, exact text, `compatible`, then `active` (terminal times computed from all tool outputs including wait ownership).
- **Script/template/long-literal matching** (`codex.rs:1252-1311`): independent of command links; uses input-exact, literal-exact, templates, long literals and `active`; deterministic candidate dedup/sort; no cross-command ownership/exclusivity.
- **Scriptless fallback** (`codex.rs:1313-1338`): uses current `self.turn` scope, command line, compaction and first output line; depends on mutable turn state, not links.
- **Active-candidate filtering** (`codex.rs:1191-1194`, `677-714`): recomputed each pass from all tool output details/terminal timestamps; late results can change inferred eligibility, independent of links.
- **Link removal/reconstruction** (`codex.rs:1341-1346`): removes all Parent links from non-Recorded-gated commands and pushes chosen result. Recorded-gated commands are never rewritten. It does not run during a process-only pass except to record a newly proven process parent; inferred links can be left for finalization because complete ingestion never publishes an intermediate snapshot.

Conditions that must be preserved by a hybrid implementation to match accepted incremental semantics: identical dirty-boundary trigger sites; command cache/prepared tool evidence rules; recorded gate before historical check; historical check before process match; exact process index population and compatibility predicates; unique match only; Recorded evidence tag and permanent skip; no inferred removal/rebuild requirement during unpublished complete ingestion; final full `reconcile_commands` after all rows; explicit recorded links created in `read` unchanged; incremental/live policy unchanged.

### 5. Hybrid reconciliation feasibility

**Yes — process-derived Recorded matching can run independently of expensive inferred stages.** The reversible inferred stages need only run once at finalization. The key is that the process-only pass must reproduce the recorded gate, start/window historical check, process_index construction, compatibility predicates, and unique-match-to-Recorded behavior at the **existing dirty thresholds**, not merely “run process matching” once later.

Smallest implementation boundary (prototype used, now removed):

- Add a process-only path in `State` (e.g. `CommandMatchingMode::{ProcessRecorded, Full}` or `reconcile_recorded_process`) reusing `prepare_tool_cache`, `prepare_command_cache`, cache invalidation, and the existing process/compatibility predicates.
- In `State::read`, for `CompleteRecording`, invoke that path whenever the existing dirty boundary would have called `reconcile_commands`; in `State::finish`, keep the existing full `reconcile_commands`.
- Build only the process/session hash index in the process-only path; skip output/input/literal/template/long-literal/turn/terminal index construction and all inferred matching. It should only add Recorded parents for newly unique process matches and leave inferred rebuilding to finalization.
- Reuse existing `PreparedTool`, `PreparedCommand`, `CachedTool`/`CachedCommand`, `unique`, and the `compatible` predicate. No new dependency, parser change, evidence change or precedence change is needed.

The prototype was constructed precisely this way (one temporary method + branch in `read`; `finish` unchanged). It matched incremental finalized output on both E1 reproducible cases and on frozen 535-round recording.

### 6. Performance evidence

Temporary prototype on frozen `C:/Users/ncode/.gev/tmp/perf-investigation/reference-large-5afd.jsonl`, release build, one sample:

- Incremental: push **4,960.55 ms**, finish **10.14 ms**, total **4,970.69 ms**.
- Hybrid prototype: push **299.74 ms**, finish **9.42 ms**, total **309.17 ms**.
- Final `full_fingerprint` equality: **true**.
- Reference deferred measurement from Q4-P6a task record for the same 535 file: push 385.45 ms, finish 19.13 ms, total 404.58 ms (single-run variance; hybrid is in the same batching class and ~16–17× faster than current incremental in this sample).

Counts/operations (derived from Q4-P5 counters/code; hybrid counters were not separately instrumented):

- Reconciliation passes: one process-only pass at each dirty boundary (baseline had ~1,442 during ingestion) plus one full pass at finalization (1,443 total calls in earlier counter run).
- Historical commands visited: same per-dirty-pass scan (~269,889 visits across 1,442 calls from Q4-P5); each visit now only checks recorded gate/start/window/process and usually returns quickly.
- Required index construction: per pass only a process/session hash map over non-wait tool caches; full output/script/template/literal/turn/terminal indexes are built only in the single final full pass.
- Process candidate evaluations: same process-index lookups (~1,950 process-index checks in Q4-P5 counter run) and compatibility checks; no output/script/template/long-literal searches during intermediate passes.
- Remaining expensive matching: only the final full pass (script/template/long-literal/output stages for commands still lacking a Recorded parent); measured finalization cost 9.4 ms vs 10.1 ms incremental in this run.
- Total ingestion duration: ~309 ms vs ~4.97 s incremental; retains the large majority (~94%) of deferred batching benefit while preserving E1 semantics.

### 7. Evidence classification observation

Three distinct relationships currently share two labels:

1. **Explicitly recorded parent** (`item_completed` explicit ID lookup): `Link::Parent{evidence: Evidence::Recorded}`, created directly during `read`; permanently protected by the Recorded gate.
2. **Process/session-derived parent** (tool output carries `session_id`, command carries `process_id`): also emitted as `Evidence::Recorded` via `reconcile_commands`; protected by the same gate, so it becomes permanent even though it is a derived association from recorded identifiers, and even if later evidence makes it ambiguous or its window becomes historical.
3. **Content-inferred parent** (output/script/template/long-literal/scriptless): `Evidence::Inferred`; recomputed and revocable each pass.

The gate treats evidence grade as permanent-association policy, not merely source provenance. This appears **insufficiently documented / an accidental coupling** of two concepts: the code and existing regression tests explicitly test revocation of inferred links on window adoption, but have no test or comment stating that process-derived links are intentionally irreversible; E1 shows the deferred implementation assumed final-state matching was equivalent, which it is not because of this permanence. Whether process-derived associations should be permanent is a deliberate semantic decision requiring separate approval; this audit does not change grades, precedence or historical association semantics.

### 8. Recommended correction

**A. Hybrid reconciliation is safe and sufficiently beneficial.**

Narrow Q4-P6a-C1 implementation proposal:

- Replace the rejected “defer all codex command reconciliation until finish” behavior for `CompleteRecording` with a process-derived-Recorded pass at each existing dirty boundary, followed by the unchanged full `reconcile_commands` at `finish`.
- Factor only the shared process matching/compatibility logic and process-only index construction out of `reconcile_commands`; keep incremental and live behavior byte-identical.
- Add permanent regressions for E1 Case A (window adoption after process-derived Recorded parent, including compaction-window variant) and Case B (late compatible tool with same session/process identity), plus prefix/final fingerprint checks and frozen 535 equivalence.
- Keep `Ingestor::snapshot` rejection for complete streams; no evidence-grade or precedence changes.

### 9. Verification limitations

- Temporary probes were removed after investigation; only this archived report remains. No production code changed.
- E1 reproductions and nine adversarial probes were run via a temporary test binary; two additional cases (`late unique process`, `inferred then recorded`, `explicit recorded precedence`, `reused call id`, `multiple commands same tool`) matched incremental. Other listed probes (turn transitions, out-of-order timestamps, finalization after partial delivery) were covered by existing accepted tests/code inspection rather than rerun here.
- 535 hybrid measurement was a single release run; counters for hybrid passes/index operations were not instrumented and are derived from Q4-P5. No private benchmark matrix, full regression suite, live snapshot suite or UI publication timing was rerun.
- Hybrid prototype used existing full `prepare_tool_cache` preparation on cache misses, not a lighter process-only cache; this is conservative for performance estimates.

### 10. Time spent

- Inspection and probe design: ~3 min.
- Cargo compilation (two release builds with `--jobs 1`, reused main target): ~8 min 10 s.
- Testing: ~1 min for probe runs (including 57.6 s full-fingerprint probe wall time; actual ingestion timings ~5.3 s).
- Measurement: included in probe run (~5.3 s ingestion; one 535 sample).
- Total elapsed: ~11–12 min.

## Original prompt

# Q4-P6a-A1 — Reconciliation dependency audit

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Accepted baseline: `48a8ef164596d9a12d4da1931fa2cf66d2cb390d`
Rejected candidate: `d467d78ac61e61cdbb726697ca38d9785925e701`

Follow AGENTS.md.

## Objective

Determine whether command reconciliation can be separated into history-dependent and reversible operations, preserving accepted incremental semantics while deferring expensive matching during complete-recording ingestion.

This is an audit, not an implementation task.

## 1. Reproduce the evaluation failures

Q4-P6a-E1 identified two divergences:

### Case A — Window adoption

Tool call `alpha` → output carrying `session_id: 9001` → command completion with script `alpha`, window `w1`, process `9001` → token usage record adopting window `w2`.

Incremental reconciliation establishes a permanent process-derived Recorded parent before window adoption.

Deferred reconciliation evaluates the command against the later window and loses that parent.

### Case B — Late ambiguous process evidence

Establish a unique process-derived Recorded parent, then ingest another tool whose output carries the same session ID and whose call timestamp precedes the command.

Incremental reconciliation retains the established Recorded parent.

Deferred reconciliation encounters ambiguity and falls back to Inferred matching.

Reproduce both cases and identify the exact state transitions responsible.

## 2. Audit reconciliation state mutations

Inspect `codex::State::reconcile_commands` and its supporting functions.

For every mutation, identify:

- What evidence produces it.
- Whether it persists across reconciliation passes.
- Whether subsequent passes can revoke or replace it.
- Whether later ingestion reads or depends on it.
- Whether the mutation affects candidate eligibility or matching precedence.
- Whether the result depends on reconciliation timing.

Include explicit Recorded parents, process-derived Recorded parents, Inferred parents, evidence grades, ambiguity, lifecycle associations and any other persistent state.

Do not limit the audit to `Link::Parent`.

Produce a mutation and dependency table.

## 3. Audit matching-stage independence

Examine the existing matching stages:

- Existing Recorded-parent gate.
- Process/session identity matching.
- Output matching.
- Script/template/long-literal matching.
- Scriptless fallback.
- Active-candidate filtering.
- Historical/window compatibility.
- Link removal and reconstruction.

Determine whether process-derived Recorded matching can execute independently of the expensive inferred matching stages.

Specifically establish whether it depends on:

- Previously inferred parents.
- Candidate selection performed by another matching stage.
- Links established for other commands.
- Processing order within a reconciliation pass.
- Cached evidence or mutable state affected by previous passes.

Identify every condition that must be preserved to reproduce the accepted baseline.

## 4. Evaluate hybrid reconciliation

Investigate the following candidate design:

During complete-recording ingestion:

- Preserve the existing dirty reconciliation boundaries.
- Execute only operations necessary to preserve history-dependent decisions.
- Defer reversible inferred matching.
- Execute complete reconciliation at finalization.

Determine whether this is semantically equivalent to the accepted incremental implementation.

Do not assume that running process matching alone is sufficient.

If a safe separation exists, describe the smallest implementation boundary and the reusable functions or indexes involved.

If it does not exist, explain the dependency preventing separation and identify alternatives.

## 5. Adversarial equivalence probes

Use temporary probes to investigate:

- Both E1 reproductions.
- Late process evidence becoming unique.
- Previously unique process evidence becoming ambiguous.
- Reused process/session identifiers.
- Reused tool call IDs.
- Multiple commands competing for the same tool.
- Inferred parent followed by process-derived Recorded parent.
- Explicit Recorded parent precedence.
- Window adoption and compaction.
- Turn transitions.
- Late results and out-of-order timestamps.
- Finalization after partial record delivery.

Where practical, compare complete-recording results against the accepted incremental implementation using the existing fingerprint harness.

Distinguish demonstrated equivalence from conclusions based only on code inspection.

## 6. Performance feasibility

If hybrid reconciliation appears safe, estimate its cost using existing Q4-P5 measurements.

If a small temporary prototype is sufficient, measure it on the frozen 535-round reference.

Report:

- Reconciliation passes.
- Historical commands visited.
- Required index construction.
- Process candidate evaluations.
- Remaining expensive matching operations.
- Total ingestion duration.
- Final fingerprint equivalence.

Do not undertake a large prototype or repeat the complete private benchmark matrix.

The objective is to establish whether the hybrid approach retains most of the batching benefit.

## 7. Evidence classification observation

Separately document the distinction between:

- Explicitly recorded parent relationships.
- Relationships derived from recorded process/session identifiers.
- Relationships inferred from content.

Assess whether the existing evidence classification and permanent-association behavior are intentional, accidental or insufficiently documented.

Do not change evidence grades, matching precedence or historical association semantics in this task.

Any deliberate semantic redesign requires separate approval.

## 8. Recommendation

Return one of the following conclusions:

A. Hybrid reconciliation is safe and sufficiently beneficial.

B. Hybrid reconciliation is possible but requires additional dependency separation.

C. Hybrid reconciliation is unsafe or insufficiently beneficial; restore incremental reconciliation and pursue another optimization.

Support the recommendation with concrete code references, counterexamples and measured evidence.

Provide a narrowly scoped Q4-P6a-C1 implementation proposal if appropriate.

## Constraints

- Audit only.
- No permanent production changes.
- Temporary probes and instrumentation permitted.
- Remove temporary code after investigation.
- No full regression suite or comprehensive benchmark reruns.
- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No new dependencies.
- No PLAN.md or MAP.md access or modification.
- No push or merge.
- Keep private recordings and fingerprints outside the repository.

Time budget: 10–15 minutes.

Prioritize semantic dependency analysis over benchmarking. If the time budget is exhausted, report unresolved questions rather than extending into implementation.

Archive the audit report according to AGENTS.md.

Return:

1. Exact evaluated revision.
2. Reproduction results.
3. Mutation and dependency table.
4. Matching-stage independence findings.
5. Hybrid reconciliation feasibility.
6. Performance evidence or estimates.
7. Recommended correction.
8. Verification limitations.
9. Time spent on inspection, compilation, testing and measurement.
