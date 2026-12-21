# perf-command-reconciliation (Q4-P2a)

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21 12:00:57 +0800
Completed: 2026-12-21 12:26:00 +0800

## Report

- Outcome: done.
- What changed: `src/session/codex.rs` adds explicit `reconcile_dirty` invalidation at the reconciliation-relevant mutation sites (command `item_completed` create/update, tool call/result detail append, first response-window assignment, actual turn-scope change, and `compacted`) and skips `reconcile_commands` at the end of `read` when clean; `finish` keeps its unconditional final reconciliation. The existing reconciliation algorithm, matching predicates and link rewriting are unchanged. Added a `#[cfg(test)]` eager toggle on `State`/`Ingestor` and `src/session/codex_tests.rs` with a full semantic fingerprint helper, prefix/equivalence tests, a retained ignored fingerprint probe, and an ignored representative reference-checkpoint comparison.
- How: dependency analysis recorded below before implementation; explicit invalidation rather than record-type gating; existing `Recorded` skip, inferred-link replacement, late evidence and finalization semantics preserved. Test-only instrumentation used for before/after counters/timings was removed before the closing commit; the eager comparison path and fingerprint probe remain for Q4-P2b.
- Verification: baseline fingerprints captured before production edits under `C:/Users/ncode/.gev/tmp/q4-p2a-fingerprints/baseline` (6 fixtures, 45/171 finalized, prefixes 25/50/75/100 finalized, unfinished 45/171 and 25/50/75); all 17 optimized fingerprints are byte-identical (`sha256sum -c` all OK). Five retained eager/optimized equivalence tests pass, comparing full fingerprints at every complete-record prefix for `codex.jsonl`, `greeting-codex.jsonl`, `window.jsonl`, `context-window.jsonl`, plus synthetic command/tool lifecycle (late results, resolved unresolved commands, replaced inferred links, ambiguity, wait/terminal timing, unrelated records), turn fallback, compaction/window changes, and partial JSONL delivery plus trailing-line finalization. Ignored reference-checkpoint comparison passed 11 snapshots (45/171 prefixes and finalized). Focused release runs: `session::` 169 passed/7 ignored; `app::live_tests` 5 passed; `app::playback_tests` 18 passed/2 ignored. Full release library suite: 745 passed, 0 failed, 20 ignored in 27.87s (no flakes).
- Performance (release, same frozen recordings; baseline -> optimized, temporary test hooks removed afterward): 171-round push 18,939.798 -> 6,746.126 ms; reconciliation 18,834.595 -> 6,671.521 ms; invocations 1,085 -> 511; command iterations 95,091 -> 44,273; tool scans 10,738,321 -> 4,975,446; script-match attempts 1,099,187 -> 512,351; finish 33.173 -> 23.953 ms (one final call both). 45-round push 836.354 -> 237.850 ms; reconciliation 812.456 -> 218.180 ms; invocations 312 -> 125; command iterations 6,436 -> 2,484; tool scans 179,759 -> 68,427; script attempts 20,612 -> 8,057; finish 5.887 -> 3.745 ms. Prefix push 25/50/75/100%: 903.057/4,773.131/17,184.311/22,170.897 -> 263.258/1,506.638/3,816.360/6,637.678 ms. Incremental 4-record appends at checkpoints 321/642/962/1276: 18.603/48.262/92.458/54.146 -> 11.191/15.414/40.728/0.309 ms. Full `import` opening time 45-round 966.869 -> 224.543 ms; 171-round 17,671.223 -> 6,761.521 ms. Single-machine samples with run variance; UI responsiveness was not separately instrumented, and session opening now reflects ingestion rather than the removed redundant scans.
- Left over: residual ingestion is still dominated by ~511 reconciliations on the 171-round reference (44,273 command iterations, 4.98M tool scans, 512k script attempts; ~98.9% of optimized push time), so candidate indexing (B2) remains necessary; final `finish` still pays one full reconciliation pass. No failures or intermittent flakes in this run. No candidate indexing, matching-rule/parser/semantic changes, dependencies, push or merge performed; `PLAN.md`/`MAP.md` untouched; private recordings/fingerprints/logs remain outside the repository.

## Reconciliation dependency analysis (before implementation)

`State::reconcile_commands` reads only the following mutable inputs. It rewrites the `Parent` links (and nothing else) of every command in `self.commands` that has no `Recorded` `Parent` link; all existing `Parent` links on those commands are removed and replaced from the current computation.

1. **Command membership and command state** (`self.commands` plus `s.activities[index]`):
   - A command enters `self.commands` only when `event_msg/item_completed` creates/updates a `CommandExecution` activity; a replacement item on the same activity changes its appended records, details, and explicit `Parent` link.
   - `command_start_ms` = first record (in record order) carrying `native.started_at_ms`.
   - Command window = first record carrying `native.window_id`; compared with current `self.window` to mark historical commands (which must have no inferred parent).
   - `process_id` = last record carrying `native.process_id`.
   - `command.records[0].line` = fallback line (first record line; append-only).
   - Last detail occurrence's content value supplies both the output text (`command.value["output"]`) and the script (`semantic::command_script`).
   - `command.turn` (fixed at activity creation, part of its ID) supplies turn compatibility and fallback scope.
   - Any existing `Link::Parent { evidence: Recorded, .. }` makes reconciliation skip that command and preserve its links; inferred links do not skip and are always replaced on a run.

2. **Tool set and tool candidates** (`s.activities` with `Kind::Tool`):
   - Activity presence/order, `id`, `turn`, and minimum record line (`tool.line > self.compaction` filter).
   - `call_ms` = minimum `observation_ms` over call-event records (`function_call`/`custom_tool_call`), falling back to minimum observed timestamp over all records. Used for `call <= start` and `active`.
   - `wait` = call detail content has `name == "wait"`; `wait_cell_id` parses that wait's `cell_id`.
   - `attempt`/output material: `result_texts` (all `_output` details), `result_contains_output` (parses output JSON text recursively), `tool_session_ids` (collects numeric/session IDs recursively from output values), `tool_call_matches_script` (call `arguments`/`input` JSON and JS literal matching). All depend on appended tool details/records and the immutable `Session::content` values they reference.
   - `terminal` map: `terminal_times` scans all non-wait tools for running cell IDs (first owner in activity order), then all tool output observations for non-running completion times; wait tools close the owning non-wait tool's cell. Any tool call/output detail, record timestamp, or new tool can change the terminal map for any tool.

3. **Window/compaction and fallback scope**:
   - `self.window` changes on first response window, on `compacted`, and is used for historical command/tool decisions (`command.window` vs current window).
   - `self.compaction` changes only on `compacted`, and filters tools by `tool.line > compaction`.
   - `self.turn` changes on `turn_context` / `task_started` / `task_complete` / `turn_aborted`; it is used only as fallback scope for commands with no script and no own turn (`command.turn.or(self.turn)`).

4. **Content and identities**: `Session::content` grows only by inserting new immutable content entries referenced by new occurrences; `session_id`/`thread_id` affect IDs only when new activities are created. Existing activity IDs/turns and content values never change.

Consequently, reconciliation output is invalidated by actual mutations to: command activity membership/records/details/links, tool activity membership/records/details, current window, compaction boundary, current turn, or relevant content/occurrence data (which arrive only through those activity mutations). Unrelated records that leave all of these unchanged (for example metadata, diagnostics, message/round updates, token-usage-only records, no-op turn repeats) do not require reconciliation. Explicit invalidation will be recorded at those mutation sites, not inferred from record type alone; `finish()` keeps its final unconditional reconciliation and finalization semantics.

## Original prompt

# Q4-P2a — Dependency-aware command reconciliation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Accepted implementation baseline: `e0fbfee3015e4a91047c7915f5f2a5066c104fa2`

Current branch tip: `cd83e6e` (documentation-only archive commit following the accepted baseline). Verify ancestry before starting.

Follow AGENTS.md.

Reference: `tasks/archive/perf-session-ingestion-projection-1221-1107.md`, §§2, 4, 5 and recommendation A1.

Q4-P1 has received independent Accept. Preserve its implementation.

## Objective

Reduce recorded-session loading and incremental ingestion latency by eliminating redundant full command/tool reconciliation invocations.

Preserve the existing reconciliation algorithm and semantic output.

## Measured baseline

171-round reference:
- Ingestion push: 15,474 ms.
- Command reconciliation: 15,386.681 ms (99.44%).
- Reconciliation invocations: 1,085.
- Command iterations: 95,091.
- Potential tool scans: 10,738,321.
- Script-match attempts: 1,099,187.

45-round reference:
- Ingestion push: 613.5 ms.
- Command reconciliation: 589.261 ms.
- Reconciliation invocations: 312.

Manual Windows observation after Q4-P1: opening the large session still freezes the application for approximately 12–15 seconds.

## 1. Establish reconciliation dependencies

Inspect `codex::State::read`, `State::reconcile_commands`, `State::finish` and their helper functions.

Identify every state mutation capable of changing reconciliation output, including:

- Command creation and updates.
- Tool invocation, output and result updates.
- Late-arriving or replacement observations.
- Terminal timestamps and completion state.
- Process/session identities.
- Turn boundaries and fallback scope.
- Compaction and historical-window changes.
- Existing parent links and evidence.

Do not assume that record type alone determines whether reconciliation is necessary.

Document the actual dependency set before implementing invalidation.

## 2. Capture baseline behavior

Retain a test-only eager reconciliation path or equivalent independent baseline mechanism.

Capture baseline fingerprints covering:

- Command and tool identities.
- Parent links and evidence.
- Candidate resolution and ambiguity.
- Unresolved commands.
- Turn/Round/Execution associations.
- Execution operations and lifecycle relationships.
- Relevant diagnostics.

Compare unfinished snapshots as well as finalized sessions.

## 3. Implement dependency-aware gating

Skip reconciliation when none of its relevant inputs have changed.

- Prefer explicit invalidation at relevant mutation sites.
- Preserve reconciliation before observable snapshots whenever required by existing behavior.
- Preserve final reconciliation and finalization semantics.
- Preserve late evidence resolving previously unresolved commands.
- Preserve existing Recorded links and inferred-link replacement rules.
- Preserve candidate precedence, exclusion, uniqueness and ambiguity behavior.

Do not defer all reconciliation until finish.

Do not assume previously reconciled commands are permanently immutable.

Do not implement candidate indexing or change matching predicates in this task.

## 4. Equivalence verification

Compare eager and optimized paths at every complete-record prefix for representative fixtures.

Include:

- Multiple commands and tools.
- Late tool results.
- Unresolved commands subsequently resolved.
- Previously inferred links affected by new evidence.
- Ambiguous candidates.
- Turn transitions.
- Terminal timing updates.
- Compaction/window changes.
- Unrelated records between relevant observations.
- Partial JSONL delivery.
- Finalization.

Verify the frozen 45-round and 171-round references using full semantic fingerprints.

For large private recordings, use representative checkpoints and final snapshots rather than prohibitively expensive exhaustive prefix reconstruction.

Do not rely on aggregate counts alone.

## 5. Performance verification

Use release-mode measurements and the same frozen recordings.

Report before/after:

- Total ingestion time.
- Reconciliation time.
- Reconciliation invocation count.
- Command iterations.
- Tool scans and script-match attempts.
- Incremental append processing at representative session sizes.
- Finalization time.

Measure session-opening latency separately if practical.

Distinguish ingestion improvement from UI responsiveness.

Report the residual bottleneck and whether candidate indexing remains necessary.

Do not impose an arbitrary latency threshold that encourages unsafe invalidation.

## 6. Regression verification

Run focused ingestion, command correlation, compaction, hierarchy, operations, projection, playback and live-session tests.

Run the full library suite if resource conditions permit.

Retain the eager comparison tests for subsequent Q4-P2b evaluation.

Record intermittent failures and isolated reruns accurately.

## Resource constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- Check available disk space and system commit headroom.
- Stop immediately on allocation failures or abnormal resource pressure.
- Avoid repeated expensive baseline compilation.

## Non-goals

- No candidate indexing yet.
- No matching-rule changes.
- No parser expansion.
- No semantic ownership corrections.
- No background session loading.
- No shared snapshot storage.
- No incremental projection redesign.
- No transcript or search changes.
- No new dependencies.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Remove temporary performance instrumentation. Keep private recordings and fingerprints outside the repository.

Commit locally and report:

1. Exact SHA.
2. Reconciliation dependency and invalidation design.
3. Semantic equivalence results.
4. Before/after measurements.
5. Remaining reconciliation costs.
6. Tests and limitations.

## Requirements checklist

- [x] Document reconciliation dependency set before invalidation
- [x] Capture baseline fingerprints and retain test-only eager comparison path
- [x] Implement explicit dependency-aware reconciliation gating
- [x] Verify eager/optimized equivalence on fixtures, prefixes, frozen references
- [x] Measure before/after release performance and residual bottlenecks
- [x] Run focused and full regression tests
- [x] Remove temporary instrumentation and report (closing local commit)
