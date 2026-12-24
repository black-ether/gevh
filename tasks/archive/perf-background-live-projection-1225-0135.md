# perf — Background Live Projection Preparation

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-25 01:35:23 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Starting revision: `38ef11f625c03b413bfaee0eac3944e8e1f21029`
- Accepted production revision: `7171ece60a9e8a3ee7b29dc43b14266c05e56d92`
- Implementation revision: `bbb4f94fe2ce6ed072d111ca22a3dd24608657d8`
- Completed: 2026-12-25 02:58:11 +0800

## Report

**Outcome: done.** Background live projection preparation is implemented and verified; UI-thread occupancy at 535 rounds fell from ~103.6 ms (accepted baseline 108.05 ms) to ~8.6 ms median while total update latency/session freshness remained at baseline levels.

**What changed**

- `src/session/live.rs`: `Reader<P>` now owns the existing `"recording"` ingestion worker plus one bounded `"recording-projections"` worker per live session (scheduling **B**, chosen after measured A evidence). Ingestion clones each changed snapshot once and hands it to a one-slot latest-wins `Mailbox`; terminal `Finished`/`Error` jobs replace pending snapshots and are never replaced by later snapshots. The preparation worker applies the canonical `prepare` closure (`Projection::build` for live sessions) to the exact snapshot, then publishes `Update::Snapshot/Finished` with monotonic worker revision into the existing one-slot output. `Reader::drop` sets a shared cancel flag, wakes/joins both workers with bounded in-flight work, and drops pending/slot snapshots on the workers.
- `src/app/workspace.rs`: added `PreparedLive { session, reader_revision, kind: LiveRevisionKind, snapshot, projection }` and `SessionRecord::install_live_prepared`, which validates session identity, live source, monotonic revision (`installed_sequence`), lifecycle kind (`Snapshot` requires an active reader; `Finished` requires pending final and terminal state) and never accepts results after finalization. Snapshot, projection, sequence/kind and record revision are swapped atomically at the `SessionRecord` boundary; old snapshot/projection drop after the swap. `LiveBinding::poll(session, shell_exited)` now returns a prepared revision after lifecycle/status handling instead of installing a raw snapshot; `LiveBinding.reader` is `Reader<Projection>`. `Projection::build` gained a test-only `PROJECTION_BUILDS` counter.
- `src/app.rs` / `src/app/managed.rs`: `App::install_live_prepared_session` captures wall anchors/view state before installation, atomically installs snapshot+projection+revision, applies the existing reindex/search-revision invalidation without rebuilding projections, and resets hit rectangles. `poll_managed` routes prepared revisions there instead of `sync_session`. Recorded-session loading (`SessionLoader`/`PreparedRecording`/`install_prepared`) is unchanged.
- `src/app/background_live_tests.rs`: focused tests for prepared-vs-synchronous cold equivalence, no UI canonical build, atomic multi-view reindex, final revision delivery/terminal rejection, stale/out-of-order/wrong-session/non-live/removed rejection, observable worker panic, bounded removal/shutdown join during preparation, and concurrent recorded loading. `src/session/live.rs` tests cover prepared construction/latest-wins bounded pending, finish during preparation, panic observation and bounded drop cancellation.

**Scheduling decision**

- A (prepare on existing Reader worker) was implemented and measured first: 535 UI occupancy dropped to ~9.76 ms but sustained total update latency rose from baseline 170 ms to ~288–300 ms (p95 422–562 ms vs baseline 236–268 ms) and 20-record burst totals rose from ~200 ms to ~322 ms because projection blocked ingestion/read cadence.
- B (one separate bounded preparation worker + latest-wins pending revisions) preserved baseline ingestion cadence while moving projection off UI. It uses no generic worker framework: one mailbox slot, one output slot, one preparation thread per live session; recorded loading keeps its existing two-worker `SessionLoader` bound.

**Prepared revision ownership and publication lifecycle**

Worker snapshot revision is assigned monotonically by the ingestion worker for every snapshot/final job; skipped pending revisions are allowed, but a prepared revision cannot overwrite a newer installed one. `Mailbox` and output `Option<Update>` are both bounded at one; obsolete pending raw snapshots are overwritten on the ingestion worker; obsolete unread prepared outputs are overwritten on the preparation worker. UI captures view state from the old revision first, then `install_live_prepared` atomically replaces snapshot+projection+revision and rejects stale/wrong/removed/finalized results. Final `Finished` replaces any pending snapshot (contains all evidence), is prepared after any in-flight obsolete revision, is marked terminal on install, and no later revision is accepted. Fresh observation errors/panics publish observable `Update::Error`, set cancellation to stop the sibling worker, and leave the record `Disconnected` with an error status rather than stuck; drop/removal cancels and joins with bounded in-flight work.

**Changed files**

- `src/session/live.rs`
- `src/app/workspace.rs`
- `src/app.rs`
- `src/app/managed.rs`
- `src/app/background_live_tests.rs` (new)

Both architecture audit reports are unchanged. Frozen recording SHA-256 hashes verified unchanged before/after:
45 `7659aca5…b278`, 171 `2a30a039…89df`, 535 `4292ccb6…1c60c`.

**Correctness and lifecycle verification**

- Exact start: `38ef11f625c03b413bfaee0eac3944e8e1f21029` (`q5-architecture`); accepted production `7171ece60a9e8a3ee7b29dc43b14266c05e56d92`; implementation `bbb4f94fe2ce6ed072d111ca22a3dd24608657d8`. Ancestry verified; production code at start was identical to accepted revision.
- Controlled implementation probe vs baseline: artifact hashes identical for 45/171/535 session serialization, content, raw_records, occurrences, execution metadata, provenance, evidence and transcript exports; projection build/clone/disposal/ingestion/loading behavior unchanged (535 build 106.46 ms vs baseline 103.01 ms within host variance; clone 0.46 ms; disposal 0.26 ms). Focused live tests prove prepared installed snapshot has initialized semantic projection and identical serialization/transcript/execution/wall/Context/semantic indexes to a cold synchronous build; UI install adds zero canonical builds.
- Complete serial Windows suite (`cargo test --all-targets --jobs 1 -- --test-threads=1`): lib **1,049 passed / 0 failed / 24 ignored**; main **10 passed**; `duration_terminal` **1 passed**; bench/inspect **0 failed**. Final `cargo build --release --jobs 1` passed. `git diff --check` clean. `cargo clippy --all-targets --jobs 1` returns 0 with no diagnostics in changed files; `-D warnings` still fails on 29 pre-existing diagnostics in untouched modules (codex/document/flow/markdown/playback/ui/input_mouse). `rustfmt --edition 2021 --check` clean on changed non-app files; repo-wide `cargo fmt -- --check` retains pre-existing differences in untouched files.

**Performance verification (Windows release, TestBackend 120×32, not physical terminal; same frozen recordings and fixed real-path probe boundaries for baseline and implementation)**

Baseline `38ef11f` vs implementation `bbb4f94` (ms, median (range) unless noted):

| Measurement | Baseline | Implementation |
|---|---:|---:|
| 45 live UI occupied (n=10 baseline, n=30 impl) | 4.55 (4.33–5.55) | 1.38 (1.29–2.66) |
| 171 live UI occupied | 23.26 (22.57–24.19) | 6.64 (5.64–11.06) |
| 535 live UI occupied | 103.64 (102.24–109.07) | **8.59 (7.96–11.88)** |
| 535 poll/install cost (n=10 vs 30) | 96.48 (95.31–102.24) | 1.65 (1.56–2.71) |
| 535 first redraw | 6.92 (6.46–7.77) | 6.91 (6.40–9.47) |
| 535 visible latency from append | 166.87 (151.42–189.31) | 163.19 (135.12–304.22) |
| 535 total update incl redraw | 174.64 (158.29–196.14) | 170.65 (141.68–310.82) |
| 535 finalization visible / finish poll | 113.50 / 102.19 | 130.63 (121.86–142.53) / ~3.8 |
| 535 sustained 90 updates UI occupied (n=180 vs 270) | 101.85 / 105.11 run medians | **9.91 (9.36/10.11/9.91 run medians)** |
| 535 sustained total update | 171.01 / 169.61 | 167.95 (p95 206.03–216.59, max 238.95–282.11) |
| 535 20-record bursts UI / total (n=16 vs 24) | 98.56–105.70 / 163.09–172.95 | **12.58–12.73 / 173.75 (167.25–179.52)** |
| 535 compaction UI / total (n=2 vs 3) | 117.59–121.11 / 251.85–256.39 | **39.14 (37.77–39.37) / 208.08 (166.49–214.01)** |
| Two 171 live sessions UI / total (n=20 vs 30) | 27.47–31.85 / 159.53–167.16 | **10.36 / 161.40 (159.02–162.80)** |
| Concurrent 535 live + 171 background load live UI / visible | 98.11–103.62 / 160.41–180.80 | **1.67 / 176.40 (135.33–179.00)**; loading total 177.06 (135.93–179.64) |
| Interaction while preparation underway: draw / poll / update poll (n=10 baseline, n=15 impl) | 7.12–7.14 / 0 / 96.67–99.16 | 6.99 (6.99–9.15) / 0 / **1.61**; update visible 153.71 (147.61–154.47) |

- Sustained 535 memory (fresh process per run, n=2 baseline / n=3 impl, MiB private/peak): baseline base 100.6–101.7 / peak pagefile 125.5–129.0, before finish 109.0–109.2, after final 100.0–100.7, all dropped 18.8–24.1. Implementation base 105.4–107.5 / peak 133.7–134.4, before finish 115.5–116.4, after final 115.4–118.9, all dropped 20.6–23.5. Increase is bounded transient projection overlap/allocator retention from the second bounded worker, not unbounded growth; all dropped returns to ~21–24 MiB. Pending/in-flight bound: max 1 mailbox pending + 1 in-flight preparation + 1 prepared output slot per live session (plus installed revision); no unbounded channels.
- Normal previous-snapshot disposal is included in ~1.6–2.0 ms poll/install; compaction disposal is ~18–19 ms on the UI for the one update freeing 716 COW-replaced activities/projection (UI total ~39 ms including ~20 ms redraw, down from baseline ~118–121 ms which included projection rebuild). Disposal was left on the UI because it is a rare bounded transient, not a steady-state bottleneck, and normal updates remain ~9–10 ms UI total.

**Left over / limitations**

- Measurements are one Windows host release test binary with `TestBackend` 120×32; host variance is visible in ranges (notably one 535 visible/total tail), and physical terminal redraw/input timing is not measured here.
- Compaction previous-revision disposal remains ~18 ms on the UI (rare transient); optional future relocation would require a bounded old-revision drop handoff respecting finalization/removal lifetimes. No incremental projection, new projection algorithm, descriptor interning, COW, storage/checkpoint, document, Context retention or Turn/Execution wall work was added.
- B adds one bounded projection worker thread per live session (two threads total per live session) and retains ~7 MiB more base/peak private commit plus allocator-retained capacity after final install; resource counts remain strictly bounded and cleanup returns to baseline levels.
- Preparation cancellation joins the in-flight projection build (bounded by one projection, ~100 ms at 535); no indefinite waits or joins were introduced.
- Baseline repo-wide clippy `-D warnings` / `cargo fmt --check` debt in untouched modules remains unchanged.

**Physical-terminal verification checklist for the owner**

1. Run `target/release/gevh` on the Windows physical terminal/interactive session; open a large live recording and verify drawing, key/mouse input, resize and tab switching remain responsive during projected updates (no ~100 ms frame freeze).
2. While appending ordinary batches, 20-record bursts and sustained updates: verify Live Detail advances to newest evidence, selection/follow/pin/Flow disclosure/Context selection and Search stale/re-query behavior survive revisions, and multiple panes/views of one session stay consistent.
3. Exercise two simultaneous live sessions, hidden/visible Context views, session removal/stop-following during active preparation, and application shutdown with work pending; confirm clean exit without hang.
4. Trigger compaction and finalization; check ~one-frame compaction disposal remains acceptable and final status/snapshot is complete and terminal.
5. Start background recorded-session loading concurrently with live updates; verify both complete and no UI stalls; inspect Task Manager private/peak commit over sustained live use.

## Requirements checklist

- [x] Verify ancestry, production identity and record exact starting revision.
- [x] Trace live publication lifecycle; choose scheduling A vs B with evidence and record rationale before production edits.
- [x] Prepare immutable snapshot + semantic/wall/Context projections on worker; reuse prepared installation; preserve canonical builder and atomic install.
- [x] Preserve bounded latest-wins freshness, monotonic revision ordering, stale rejection, finalization delivery, shared revisions and failure/cancellation recovery.
- [x] Preserve UI installation semantics, identities, selection/follow/pin/Flow/search/Context/multi-pane/removal/retention/end transitions; dispose only if measured material.
- [x] Cover lifecycle paths: removal during preparation, shutdown, finalization during preparation, rapid revisions, multiple live sessions, worker failure/panic, pending prep at shutdown, concurrent recorded loading.
- [x] Correctness: equivalence against Q5.2 baseline for serialization/fingerprints/projections/exports/provenance/loading/prefix/presentation; focused tests including no canonical rebuild on prepared install.
- [x] Run complete serial Windows regression suite, clippy, fmt, release build (`--jobs 1`).
- [x] Performance: frozen 45/171/535 recordings, Q5.2c boundaries, baseline vs implementation UI occupancy, prep/update/ingestion latency, publication/install/disposal/draw/memory/pending counts across batch/burst/sustained/compaction/finalization/multi-live/concurrent-load scenarios; report medians/ranges/n and TestBackend vs physical distinction.
- [x] Out of scope respected (no incremental projection, new algorithms, interning, finer COW, storage/checkpoints, doc rep changes, Context retention fix, Turn/Execution walls, generic worker framework, unrelated cleanup).
- [x] Preserve both audit reports; keep private recordings/artifacts outside Git; remove temporary probes/instrumentation; cleanup scratch; commit locally; do not push/merge.

## Original prompt (verbatim)

# Q5.3 — Background Live Projection Preparation

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture

Accepted production revision:
7171ece60a9e8a3ee7b29dc43b14266c05e56d92

Q5.2 verification closeout: 38ef11f

Verify ancestry and production identity. Record the exact starting revision.

## 1. Objective

Remove semantic, wall and Context projection construction from the UI thread during live session publication.

Reuse the existing recorded-session preparation and atomic installation architecture where practical.

Preserve session freshness, revision consistency, bounded resource usage and existing presentation behavior.

## 2. References

Read:

- tasks/archive/verify-q5.2-combined-ownership-1225-0034.md
- Q5-D2-MINIMAL-INTERVENTION-AUDIT.md, particularly Investigation G and H.
- Existing Reader and live snapshot publication paths.
- Existing PreparedRecording and background recorded-session loading paths.
- Existing projection construction, installation and invalidation paths.

The controlled 535-round baseline is:

- UI-thread occupancy: 108.05 ms median.
- Projection construction: 100.16 ms.
- Snapshot clone: 0.37 ms.
- Snapshot disposal: 0.38 ms.

The estimated UI occupancy after moving preparation off-thread is approximately 8 ms.

## 3. Scheduling design

Before editing production code, trace the existing live publication lifecycle and identify the smallest viable integration.

Compare:

A. Prepare projections directly in the existing Reader worker before publication.

B. Use a separate bounded preparation worker with latest-wins pending revisions.

Prefer A if it preserves acceptable ingestion freshness, cancellation behavior and finalization latency under realistic record bursts.

Use B only if measured evidence or lifecycle requirements demonstrate that A is insufficient.

Do not introduce a generic worker framework.

Record the scheduling decision and supporting evidence.

## 4. Prepared live revisions

Extend or reuse the existing prepared-session installation mechanism.

A prepared live revision must contain:

- The immutable Session snapshot.
- Its corresponding initialized semantic projection.
- Its corresponding wall and Context projections.
- Existing session identity and sufficient revision/lifecycle information to validate installation.

Requirements:

- All projections correspond to the same Session revision.
- No projection construction is repeated on the UI thread.
- No unnecessary Session or projection clone occurs during transfer or installation.
- No partially prepared revision becomes visible.
- Existing recorded-session loading behavior remains unchanged.
- Projection construction continues to use the existing canonical implementation.

Avoid separate live-only projection algorithms.

## 5. Publication and freshness

Preserve bounded latest-wins publication semantics.

Verify that:

- Pending obsolete revisions cannot accumulate without bound.
- An older prepared revision cannot overwrite a newer installed revision.
- Revision ordering is monotonic within the appropriate session lifecycle.
- Replaced or removed sessions reject stale preparation results.
- Multiple views of one session continue sharing the same installed revision.
- Finalized sessions receive their final prepared revision.
- Finalization cannot be lost through ordinary latest-wins replacement.
- Failure or cancellation cannot leave a permanently stuck preparation state.

Do not introduce unbounded channels containing Session snapshots.

Distinguish skipping intermediate revisions from losing recorded evidence. A newer installed revision must still contain all evidence belonging to that revision.

## 6. UI installation

Keep installation atomic at the existing SessionRecord boundary.

Preserve:

- Stable session and resource identities.
- Selection and follow behavior.
- Pinned Detail behavior.
- Flow position and disclosure state.
- Search revision handling.
- Context selection.
- Multiple panes and Session views.
- Existing session removal and retention policies.
- Live-to-finalized transitions.

Reindex views only as required by the installed revision.

Ensure that stale projection or document caches cannot survive installation incorrectly.

Measure previous snapshot and projection disposal on the UI thread. Move disposal off-thread only if it remains a demonstrated material bottleneck and can be done within the same bounded lifecycle.

## 7. Lifecycle and failure handling

Inspect worker startup, shutdown, cancellation and failure paths.

Cover:

- Session removal while preparation is in progress.
- Reader shutdown.
- Finalization during preparation.
- Rapid successive revisions.
- Multiple concurrent live sessions.
- Worker failure or panic.
- Application shutdown with pending preparation.
- Recorded-session loading concurrent with live preparation.

Preserve existing worker and resource bounds.

Do not introduce indefinite UI-thread joins or waits.

Ensure that preparation errors are observable and do not silently freeze the displayed session at an obsolete revision.

## 8. Correctness verification

Compare against the accepted Q5.2 production baseline.

Verify unchanged:

- Session serialization and semantic fingerprints.
- Wall and Context projection contents.
- Evidence and transcript exports.
- Forensic Round documents.
- Execution metadata and provenance.
- Recorded-session loading.
- Playback-prefix behavior.
- Existing live-session presentation.

Add focused tests covering:

- Prepared versus synchronous projection equivalence.
- Cold projection preparation.
- Atomic installation.
- Out-of-order and stale revision rejection.
- Latest-wins replacement.
- Bounded pending work.
- Final revision delivery.
- Cancellation and worker failure.
- Multiple sessions and multiple views.
- Snapshot and projection revision consistency.

Verify that UI installation does not invoke the canonical projection builder for an already prepared revision.

Run the complete serial Windows regression suite.

## 9. Performance verification

Reuse the frozen 45-, 171- and 535-round recordings and Q5.2c measurement boundaries.

Measure baseline and implementation:

- UI-thread occupancy.
- Projection preparation latency.
- Total update latency.
- Ingestion latency.
- Time from record availability to visible revision.
- Publication and installation cost.
- Previous revision disposal.
- First redraw.
- Retained and peak private commit.
- Pending and in-flight revision counts.

Exercise:

- Ordinary small record batches.
- Bursts of appended records.
- Sustained live updates.
- Compaction.
- Finalization.
- Multiple simultaneous live sessions.
- Concurrent recorded-session loading.

Measure interaction responsiveness while preparation is in progress.

The primary objective is to reduce 535-round UI-thread occupancy from approximately 108 ms toward the existing approximately 8 ms non-projection cost.

Treat this as a comparison target, not a rigid threshold.

Total update latency and session freshness must not regress disproportionately in exchange for UI responsiveness.

Report medians, ranges and sample counts.

Distinguish TestBackend measurements from physical-terminal observations.

## 10. Out of scope

- Incremental semantic projection.
- New projection algorithms.
- Descriptor interning.
- Finer-grained activity COW.
- Persistent storage or playback checkpoints.
- Document representation changes.
- Context retention correction.
- Turn and Execution wall implementation.
- New harness adapters.
- Generic background job infrastructure.
- Unrelated cleanup.

## 11. Environment

Use the existing Windows checkout and Cargo target.

- Cargo compilation with --jobs 1.
- One compilation at a time.
- Serial regression tests.
- Release builds for performance measurements.
- No additional build worktrees or target directories.
- Stop on allocation or system commit pressure.

Keep private recordings and temporary verification artifacts outside Git.

## 12. Completion

Record implementation and verification through Flowork.

Report:

- Exact baseline and implementation revisions.
- Scheduling decision and rationale.
- Prepared revision ownership and publication lifecycle.
- Changed files.
- Correctness and lifecycle verification.
- UI occupancy before and after.
- Ingestion freshness and total update latency.
- Memory and pending-work bounds.
- Remaining limitations.
- Physical-terminal verification checklist for the owner.

Preserve both architecture audit reports.

Commit locally. Do not push or merge.

Await independent evaluation.

## Scheduling decision (recorded before production edits)

Traced live lifecycle (`38ef11f`, production identical to `7171ece`):

- `Reader::start` (`src/session/live.rs`) owns the single `"recording"` worker per live session; it reads appended bytes, runs `Ingestor::feed/push`, clones `Session` and stores `Update` in one `Arc<Mutex<Option<Update>>>` slot. `Update::Finished` is published on finish; worker exits; `Reader::drop` finishes and joins.
- `LiveBinding::poll` (`src/app/workspace.rs`) takes the one-slot update, assigns `live.installed`, and returns `installed`; `App::poll_managed` then calls `App::sync_session` which invokes `SessionRecord::reproject` -> `Projection::build` on the UI thread and reindexes bound views. `Reader` polls the append-only file at `POLL = 150 ms`, or immediately when a batch drains.
- Projection construction is canonical in `workspace::Projection::build`: `wall_projection` initializes the snapshot's cached `ProjectionCell` semantic projection, `Context::new` builds Context rows/references and `wall_ids/id` is derived from the same snapshot. `Session::clone` deliberately resets the semantic cache, so every published raw snapshot arrives cold and builds ~100 ms at 535 rounds on the UI.
- Existing recorded loading already uses `PreparedRecording { playback, snapshot, projection }` and atomic `Workspace::install_prepared`/`App::install_prepared_session` (worker builds `Projection::build`; UI installs snapshot+projection+revision with view reindex and no rebuild).

Decision: **A — prepare projections directly in the existing `Reader` worker before publication.** Use its existing one-slot latest-wins publication and `Reader` lifecycle; extend publication values to carry the snapshot, its prepared projection and worker revision, and reuse the `PreparedRecording`/atomic-install shape for live revisions.

Rationale and evidence:

- A preserves the existing one-worker-per-live-session bound and adds no queue or generic worker infrastructure. The one-slot `Option<Update>` remains a strict bounded latest-wins buffer; obsolete unread revisions are overwritten/dropped on the worker before publication, so pending work cannot accumulate.
- Q5.2c/baseline measurements put 535-round projection work at ~100 ms versus ~15 ms worker work and ~0.4–1.5 ms UI install/disposal/reindex; moving preparation to the existing worker removes the dominant UI block while keeping total work and final evidence per installed revision unchanged. At 45/171 preparation is ~3/19 ms, negligible for ingestion cadence.
- The append-only file is the source of truth. While the worker prepares a revision, further appends wait in the file and are ingested on the next loop iteration; total work per revision stays ~115 ms at 535 and latest-wins converges on the newest complete snapshot. The worker already coalesces while draining (`POLL` cadence and `more` loop), and preparation happens only when a changed revision is about to be published.
- Finalization is naturally ordered inside the same worker: `Update::Finished` carries the final prepared snapshot and cannot be overwritten by later snapshots because the worker exits after publishing it. Dropping/replacing a reader joins the existing worker (finite work; no extra wait loop); `finish` remains observable.
- Worker failure/panic can be caught at the worker boundary and published as an observable `Update::Error`, ending the reader/disconnecting instead of leaving a silently stuck preparation state. Separate worker B would add a second in-flight projection and a pending-latest slot that must preserve finish ordering/removal races without reducing full-projection throughput; it is deferred unless implementation measurements show A is insufficient under realistic bursts.

Baseline evidence captured on `38ef11f` (frozen 45/171/535 recordings, release, `--jobs 1`): real Reader path + TestBackend 120x32 and controlled projection/ingestion/artifact probe logs are in `C:/Users/ncode/scripts/scratch/gevh/q5.3/baseline-*.log`; controlled 535 projection build 103.01 (101.83–105.56) ms, live synchronous sync 118.39 (99.90–216.67) ms median/range, UI occupied 91.07 (14.49–136.65) ms median/range in real poll/install+draw path; accepted Q5.2c controlled baseline remains 108.05 ms UI occupancy / 100.16 ms projection. Implementation will be measured with the same probe boundaries and recordings; B will only be introduced if A shows a demonstrated freshness/lifecycle failure.

## Scheduling update after A implementation measurement

Measured A (projection on existing Reader worker, release, same fixed real-path probe and frozen recordings; baseline production `38ef11f` vs A implementation):

- 535-round live update UI occupancy: baseline 103.64 (102.24–109.07) ms, A 9.76 (8.83–10.01) ms median/range (n=20 across two runs). UI target met.
- 535-round sustained 90 mixed updates: baseline UI occupied 101.85/105.11 ms, A 17.32/13.07/13.72 ms; baseline total update 171.01/169.61 ms, A 300.16/293.32/287.88 ms (p95 562/422/444 ms vs baseline 236/268 ms).
- 535-round bursts of 20 records: baseline total 200 (101–250) ms, A 322 (159–425) ms; 171 two-session updates: baseline total 167/160 ms, A 198/226/183 ms; visible latency rose from 167–175 ms baseline to 256–285 ms under A because preparation blocks the ingestion/read worker and removes the overlap between ingestion and the existing 150 ms reader poll cadence. Compaction baseline UI 121/118 ms; A UI 47/73/50 ms (including ~21–30 ms previous-snapshot disposal of 716 COW activities).

Decision update: **switch to B — separate bounded preparation worker with latest-wins pending revisions.** A meets UI occupancy but regresses total update latency/session freshness by ~60–70% in sustained/burst scenarios, so the precondition for B (measured insufficiency) is met. B keeps the existing Reader ingestion/read cadence and worker loop, hands immutable snapshot clones through one bounded latest-wins pending slot to one per-session `"recording-projections"` worker, and publishes prepared snapshot/projection/revision through the existing one-slot output. Terminal Finished/Error jobs replace pending snapshots and are processed only after the in-flight preparation, so finalization/error is not lost; cancellation/drop sets a shared cancel flag, wakes the mailbox and joins both bounded workers. No generic worker framework is introduced; recorded loading continues on its existing bounded `SessionLoader`.
