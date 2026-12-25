# fix — Nonblocking Live Worker Retirement

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-25 09:42:26 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Starting revision: `1799305c90c807425b73f653ebeffd997f6ce2e8`
- Evaluated production revision: `bbb4f94fe2ce6ed072d111ca22a3dd24608657d8`
- Implementation revision: `224db80c9c4c10b5860aae47f703ec271bc59b62`
- Closing report: `1799305`
- Q5.3-E1 verdict: NOT-YET.
- Q5.3-E2 verdict: ACCEPT.
- Completed: 2026-12-25 10:10:28 +0800

## Report

**Outcome: done.** Live worker retirement is nonblocking on the UI thread, startup spawn failures are clean and observable, and live worker groups are bounded application-wide independently of terminal capacity. Scheduling B, prepared revision installation, latest-wins publication, artifact equivalence and measured performance are preserved.

**What changed**

- `src/session/live.rs`:
  - Added a separate global `LiveWorkerRegistry` (`MAX_LIVE_WORKER_GROUPS = 32`) with per-reader reservations covering two worker slots. A reservation is acquired before either worker spawns, stays occupied through startup, active following, cancellation/removal and detached retirement, and is released only when both worker guards have actually dropped (or startup rollback cancels never-started slots). Exhaustion returns an observable `LiveWorkerLimitError` through the existing registration/follow failure path; it does not consume terminal capacity.
  - Replaced `Reader::drop` synchronous joins with `retire`: set cancellation, cancel/close mailbox, mark output cancelled, drop finish sender, then join only already-finished handles and detach unfinished ones. Workers own their guards and closures/resources until actual termination; the reservation remains held while a blocked projection is detached.
  - Linearized cancellation against publication with a shared `Output` mutex state: after cancellation `publish` is rejected and `take` exposes nothing, while unread prepared values stay owned by workers until exit. Worker `Error`/panic publication and ordinary `finish` are not confused with external cancellation.
  - Corrected `Reader::start` rollback for first- and second-worker spawn failure: cancellation and publication shutdown are signaled, any started worker is detached without waiting, pending slots are cancelled, the reservation remains with a started worker until it exits, and an observable `io::Error` is returned. No detached waiting projection worker is leaked.
  - Added deterministic `PrepareProbe` plus test-only registry scope/spawn-failure hooks and adversarial live-unit tests.
- `src/app/background_live_tests.rs`: replaced the timing-dependent removal test with deterministic blocked-preparation tests covering Reader drop, app removal, stop-following, app shutdown, repeated removal/reopening, capacity exhaustion while retired workers are blocked, reservation release only after actual worker exit, first/second spawn failure at app registration, cancellation racing prepared and final publication, replacement Reader isolation, multiple live sessions with concurrent recorded loading, and ordinary finalization (existing test retained).

**UI-thread waiting behavior**

- `SessionRecord::remove_session`, `LiveBinding::stop_following`, `Reader` replacement paths, `Update::Error` handling and App shutdown all reach `Reader::retire`, which never joins an unfinished ingestion or projection worker. Completed handles are joined when already finished (`is_finished`); unfinished handles are dropped/detached. Cancellation makes further publication unobservable immediately without waiting for `Projection::build`.

**Worker ownership, admission and startup failure**

- Capacity is 32 occupied live worker groups process/application-wide, counting active, starting and retiring groups together. Retired groups keep consuming a reservation until both workers exit, so repeated remove/reopen cycles cannot bypass the bound. Exhaustion surfaces through the existing `RegisterOutcome::Failed`/follow error path with a clear message; discovery retry/waiting-launch behavior is unchanged.
- Startup reserves two slots before spawning the projection worker then ingestion worker. On either spawn failure, successfully started work is cancelled and detached, output is closed, unstarted slots are cancelled, the reservation remains occupied by any live worker until its guard drops, and startup returns an observable failure.

**Verification**

- Exact revisions: baseline `1799305c90c807425b73f653ebeffd997f6ce2e8` (`q5-architecture`), evaluated production `bbb4f94fe2ce6ed072d111ca22a3dd24608657d8`, implementation `224db80c9c4c10b5860aae47f703ec271bc59b62`. Working tree clean after the record commit.
- Baseline reproduction: a temporary deterministic blocked-preparation probe on the baseline reproduced `Reader::drop` blocking `2.5088 s` until the probe released; code trace confirms the same synchronous `join` behind `remove_session_record`. Probe removed before commit.
- Deterministic blocked-preparation tests (debug and release): all focused live/background lifecycle tests pass while preparation remains blocked; drop/removal/stop-following/shutdown return well under the test's 500 ms bound, retired groups remain counted while blocked, and release to zero only after actual worker exit. Spawn-failure and cancellation/publication race tests pass; ordinary `Finished` finalization still delivers its final prepared revision.
- Complete serial Windows suite (`cargo test --all-targets --jobs 1 -- --test-threads=1`): lib **1,058 passed / 0 failed / 24 ignored**; main **10 passed**; `duration_terminal` **1 passed**; bench/inspect 0 failed. Release focused: background live **13 passed**, live unit **10 passed / 1 ignored**. Final `cargo build --release --jobs 1` passed. `clippy --all-targets --jobs 1` status 0 with no diagnostics in changed files (pre-existing 29 duplicate diagnostics in untouched modules remain); `rustfmt --check` clean on changed files; `git diff --check` clean.
- Frozen recordings SHA-256 unchanged before/after: 45 `7659aca5…b278`, 171 `2a30a039…89df`, 535 `4292ccb6…1c60c`. Controlled release artifact probe hashes for content/raw_records/session/occurrences/exec_metadata/provenance are identical to the accepted Q5.3 baseline for all three recordings. Canonical projection still runs in the projection worker; prepared UI installation still performs zero canonical `Projection::build` calls.

**Performance (Windows release, same frozen recordings and existing Q5.3 release probes; TestBackend 120x32)**

| Probe | Q5.3 B reference (r1–r3) | This implementation (2 runs) |
|---|---|---|
| 535 live real path UI occupied ms | 9.94 (8.66–11.88) | 8.90 (8.39–9.57), 9.10 (8.23–11.90) |
| 535 live real path visible latency ms | 211.41 (140.79–304.22) | 162.54 (144.23–185.36), 170.34 (122.48–188.19) |
| 535 live real path total update ms | 220.57 (149.28–310.82) | 169.66 (151.86–192.77), 177.20 (129.99–198.42) |
| 535 sustained UI occupied ms | 9.36–10.11 run medians | 10.60, 10.42 |
| 535 sustained visible latency ms | 157.81–158.97 run medians | 162.71, 161.31 |
| 535 sustained total update ms | 167.64–168.17 run medians | 172.23, 171.66 |
| 535 compaction UI occupied / total ms | 37.77–39.37 / 208.08–214.01 | 43.03 / 186.29, 42.37 / 343.58 |
| 171 two-session UI occupied / total ms | 10.10–10.39 / 159.02–162.80 | 10.69 / 160.15, 10.24 / 161.82 |
| 535 live + 171 recorded load live poll/install ms | 1.67–1.70 | 1.68, 1.67 |
| 535 interaction prep draw / poll / update poll ms | 6.99–9.15 / 0 / 1.58–1.64 | 7.43–7.45 / 0 / 1.65–1.69 |

Memory remained bounded: 535 sustained base ~114–115 MiB private, before finish ~122–125 MiB, all dropped ~25–28 MiB (Q5.3: base ~105–107, before finish ~115–116, all dropped ~21–24), within host/allocator variance. Pending work remains at most one mailbox pending + one in-flight preparation + one prepared output slot per reader, and occupied live groups are bounded at 32 including retired workers.

**Left over / limitations**

- `Projection::build` remains non-cooperative: a detached worker blocked inside preparation retains its snapshot/projection resources and its live-group reservation until it actually returns and exits. This is intentional and bounded by the 32-group admission cap; no UI operation waits for it.
- Capacity exhaustion rejects new live registration/follow through the existing failure/retry path; it is not a new interactive capacity control.
- Performance figures are release TestBackend measurements on one Windows host with visible run-to-run host variance (notably tail latency/compaction totals); physical-terminal interactive verification was not repeated here.
- Repo-wide pre-existing clippy/fmt debt in untouched modules is unchanged; no out-of-scope projection/storage/document/retention changes were made.

## Requirements checklist

- [x] Capture baseline defect evidence for blocking Reader drop and app-level session removal during blocked preparation.
- [x] Make Reader worker retirement nonblocking: cancel invalidates publication and signals termination without waiting for in-flight projection; workers retain resources until exit; completed handles reclaimed without blocking.
- [x] Cover session removal, stop-following, Reader replacement, error handling and application shutdown with nonblocking retirement.
- [x] Add separate application-wide bounded live worker-group admission (active + starting + retiring), holding reservations until both workers exit; document capacity and exhaustion behavior; no coupling to terminal capacity.
- [x] Correct Reader::start spawn failure path for either worker: signal cancel, prevent publication, release startup resources, retain reservation until started worker exits, return observable error, no leaked detached projection worker.
- [x] Verify publication isolation: retired workers cannot publish into replacement Reader or removed record; preserve revisions, identity, latest-wins, atomic install, final delivery, stale/post-final rejection; cancellation distinct from finalization.
- [x] Replace/supplement timing-dependent removal test with deterministic synchronization; cover Reader drop, app removal, stop-following, shutdown, repeated removal/reopening, capacity exhaustion with retired blocked workers, reservation release after actual exit, first/second spawn failure, cancellation racing prepared/final publication, replacement isolation, multiple live sessions with concurrent recorded loading, and ordinary finalization.
- [x] Run focused lifecycle/background live tests, complete serial Windows regression suite, release build/performance checks, artifact equivalence, clippy/fmt checks as applicable.
- [x] Record verification through Flowork, archive task record, commit and push, await Q5.3-E2.
- [x] Q5.3-E2 acceptance recorded: accepted production revision `224db80c9c4c10b5860aae47f703ec271bc59b62`, closing record `6652c7f`.

## Original prompt (verbatim)

# Q5.3-C1 — Nonblocking Live Worker Retirement

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture

Evaluated production revision:
bbb4f94fe2ce6ed072d111ca22a3dd24608657d8

Closing report: 1799305

Q5.3-E1 verdict: NOT-YET.

## 1. Objective

Correct the blocking cancellation and termination behavior introduced by background live projection preparation.

Preserve scheduling B, prepared revision installation, latest-wins publication and the accepted performance improvements.

Do not redesign projection computation.

## 2. Blocking finding

Reader::drop synchronously joins the ingestion and projection workers.

The projection worker checks cancellation before and after preparation, but Projection::build itself has no size-independent completion bound.

Independent evaluation reproduced:

- Reader drop blocked for more than 1.5 seconds during deliberately blocked preparation.
- App-level remove_session_record blocked for at least 2 seconds behind a 2.5-second preparation.

The existing removal test does not establish nonblocking behavior because its preparation delay is shorter than its permitted removal duration.

## 3. Nonblocking retirement

Remove synchronous waiting for unfinished live workers from UI-thread lifecycle operations.

Cover:

- Session removal.
- Stop-following.
- Reader replacement.
- Error handling.
- Application shutdown.

Cancellation must invalidate further publication and signal worker termination without waiting for an in-flight projection to complete.

Workers must retain ownership of the resources they require until actual termination.

Completed worker handles may be reclaimed without blocking the UI.

Do not require cooperative cancellation throughout Projection::build unless necessary for correctness.

Do not introduce another worker solely to perform blocking joins if existing lifecycle mechanisms can support safe retirement.

## 4. Bounded worker ownership

Asynchronous retirement must not introduce unlimited accumulation of detached workers.

Inspect existing live-session admission and worker ownership.

Establish an application-wide bound covering active, starting and retiring live worker groups.

A retired worker group must continue consuming its reservation until both underlying workers have actually exited.

Repeated cancellation and reopening must not bypass this bound.

Reuse existing repository lifecycle patterns where appropriate, particularly the terminal reader/writer reservation approach.

Do not couple live-session workers to terminal worker capacity.

Document the proposed capacity and behavior when exhausted. Avoid arbitrary new user-facing restrictions where a simpler bounded admission mechanism is sufficient.

## 5. Startup failure

Correct the second-worker spawn failure path in Reader::start.

If either worker fails to start:

- Signal cancellation to any successfully started worker.
- Prevent further publication.
- Release startup resources safely.
- Retain any necessary reservation until the started worker exits.
- Return an observable startup failure.

Do not leak a detached waiting projection worker.

## 6. Publication isolation

Verify that retired workers cannot publish into a replacement Reader or affect a removed SessionRecord.

Preserve:

- Monotonic installed revisions.
- Session identity checks.
- Latest-wins semantics.
- Atomic snapshot and projection installation.
- Final Finished/Error delivery for active readers.
- Rejection of stale and post-final results.

Introduce reader-generation identity only if required by the corrected ownership and publication lifecycle.

Cancellation must not be confused with ordinary session finalization.

## 7. Adversarial verification

Replace or supplement the existing timing-dependent removal test with deterministic synchronization.

Use a deliberately blocked preparation probe controlled by a synchronization primitive.

Verify that removal and Reader retirement complete while preparation remains blocked.

Release the preparation block only after observing successful retirement.

Include:

- Reader drop during blocked preparation.
- App-level session removal during blocked preparation.
- Stop-following during blocked preparation.
- Application shutdown during blocked preparation.
- Repeated removal and reopening.
- Capacity exhaustion while retired workers remain blocked.
- Reservation release after actual worker termination.
- Failure of the first and second worker spawn.
- Cancellation racing with prepared publication.
- Cancellation racing with final publication.
- Replacement Reader isolation.
- Multiple live sessions and concurrent recorded loading.

Ensure test failure paths release blocked probes and cannot hang the test suite indefinitely.

Verify that ordinary finalization remains reliable when cancellation has not occurred.

## 8. Regression and performance

Run focused lifecycle and background live tests.

Run the complete serial Windows regression suite.

Confirm that canonical projection preparation remains off the UI thread and prepared installation performs no projection rebuild.

Reuse the frozen reference recordings and existing release probes.

Confirm that:

- Normal live UI occupancy remains comparable to Q5.3.
- Ingestion freshness remains comparable to scheduling B.
- Worker retirement does not block interaction.
- Pending snapshots remain bounded.
- Active and retired worker ownership remains bounded.
- Resources are reclaimed after actual termination.

Preserve existing artifact equivalence and recorded-session behavior.

## 9. Out of scope

- Projection algorithm changes.
- Incremental projection.
- Compaction disposal optimization.
- Descriptor interning.
- Generic worker frameworks.
- Context retention correction.
- Turn and Execution walls.
- Unrelated cleanup.

Preserve existing Error publication semantics unless the corrected lifecycle requires a change.

## 10. Environment

Use the existing Windows checkout and Cargo target.

Cargo compilation with --jobs 1.
One compilation at a time.
Serial regression tests.
Release builds for performance measurements.

No additional build worktrees or target directories.

Keep temporary probes and private recordings outside Git.

## 11. Completion

Record implementation and verification through Flowork.

Report:

- Exact baseline and implementation revisions.
- Worker ownership and retirement lifecycle.
- UI-thread waiting behavior.
- Application-wide capacity and admission behavior.
- Startup failure handling.
- Deterministic blocked-preparation test results.
- Regression and performance results.
- Remaining limitations.

Commit and push.

Await Q5.3-E2 independent evaluation.
