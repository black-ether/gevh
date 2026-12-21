# feat — Non-blocking session loading

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21 16:35:49 +0800
Completed: 2026-12-21 16:59:00 +0800

## Report

- Outcome: done. Local commit (exact SHA in final reply; no push/merge).
- Loading architecture before: recorded-session opening on the UI thread (`App::load_recording`, Discover Inspect -> `Workspace::register_recorded_snapshot`, session selection -> `sync_session`) synchronously read the whole file, ran `Playback::prepare`/`Ingestor` reconciliation/finalization, built `SessionRecord::reproject` (semantic + wall + Context) and reindexed views. Only live sessions had background workers (`session::live::Reader`); storage/retention used one-shot mpsc workers.
- Loading architecture after: one bounded scheduler (`src/app/loading.rs`, max 2 workers) reuses the existing `Playback` ingestion path (`Playback::load_controlled`) and canonical `Projection::build`. Opening via CLI (`App::open_recording`) or Discover (`inspect_recording_snapshot`) immediately creates a stable `SessionSource::Loading` record bound to the affected Session pane and submits a request. Workers own file capture, JSONL ingestion, codex reconciliation, finalization, semantic projection, wall/Context projection and prepared `Playback`/`Session`/`Projection` resources. UI poll drains progress/results, installs atomically into the same `SessionId`, and reindexes views without calling `reproject`.
- Worker ownership/cancellation: workers are never joined on the UI thread. Each request has a monotonic request id; `SessionRecord::LoadingSession` stores the id/phase and redirects progress only when id/phase match. Cancellation uses `Arc<AtomicBool>` checked during file reads, line timing scan, 64 KiB ingestion chunks between records, before/after finalization and projection; queued jobs cancel immediately without spawning. Loader `Drop`/quit cancels all flags and detaches handles. Duplicate active requests for the same canonical path/adapter reuse the existing record/request; failed/cancelled records retry in place with a new request id. Consumer reconciliation cancels active loads when no open Session view references the record (switching selection, closing the tab/pane, removing the record). Stale completions are rejected by request id/phase, including a worker that already passed its last cancel check.
- Progress/state: explicit phases `Queued`, `Reading {bytes,total}`, `Interpreting {bytes,total}`, `PreparingProjection`, `Ready`, `Failed(message)`, `Cancelled`. File read and ingestion use actual bytes processed against the captured file size; projection preparation is indeterminate. Notifications are throttled to 50 ms per worker plus forced stage transitions; the UI coalesces events per tick. The in-pane indicator (no modal) appears only after 200 ms for active loads, disappears immediately on atomic installation, shows a heavy/partial/light Unicode bar plus percent and `x.xx / y.yy MB`, uses `Preparing session…` without a percent for projection, and shows actionable failure/cancelled text. Small recordings finish before 200 ms and leave no loading flash. Wakeups are 50 ms while loading so navigation/terminal input stays responsive.
- Prepared transfer/reuse: worker returns owned `PreparedRecording { playback, snapshot, projection }` through one mpsc channel (move, no deep clone). `Projection::build` initializes the snapshot's existing `OnceLock` semantic projection before transfer; moving `Session` preserves it. `Workspace::install_prepared` replaces the loading source and prepared projection atomically, bumps revision once; `App::install_prepared_session` reindexes bound views from that projection without rebuilding semantic/wall/Context. Growth boundary: capture length is the file length at open; later appends are excluded from this load, and existing follow/resume-on-growth handles them after installation. Truncation before the captured boundary fails with `recording truncated during loading: captured N bytes, read M` and an actionable pane error.
- Correctness verification: new permanent test compares background loading against synchronous `Playback::load` + `Projection::build` for `codex`, `greeting-codex`, `window`, `context-window`, and `gev/direct`: full serialized snapshot/content/diagnostics, Turn/Round/Execution identities and associations (via snapshot/projection), wall ids/groups/bricks/actions/reverse slots, Context rows/references, live target, transcript, execution document, and activity detail document. Existing window/greeting/fixture tests and all focused suites passed.
- Performance (release, frozen copies under `C:/Users/ncode/.gev/tmp/q4-p4`; same build/command; large file 12,203,298 bytes, measured 535 rounds, 1735 activities, 304,217 context slots/rows, 536 usage events):
  - 45-round (1,779,312 B, 45 rounds): sync ingest 37.69 ms + semantic 7.09 + wall 1.97 + Context 0.13 = 46.88 ms; background registration 6.73 ms, first progress 0.05 ms, ingest 34.93 ms, projection 9.30 ms, install 0.05 ms, total 44.22 ms; first visible = none (completed under 200 ms); tick p95 0.04/max 0.05 ms, draw p95 0.74/max 1.33 ms; cancel 24.87 ms; peak RSS 21.1 MiB vs sync 15.3 MiB (App/demo/worker overhead).
  - 171-round (3,682,059 B, 171 rounds): sync ingest 457.42 + semantic 80.47 + wall 17.88 + Context 1.36 = 557.13 ms; background registration 6.86 ms, first progress 0.03 ms, first visible 194.16 ms after loop start (~200 ms from registration), ingest 460.90 ms, projection 107.32 ms, install 0.05 ms, total 568.22 ms; tick p95 0.01/max 0.05 ms, draw p95 0.34/max 8.54 ms; cancel 29.16 ms; peak RSS 42.4 MiB vs sync 39.9 MiB.
  - large (12,203,298 B, 535 rounds): sync ingest 3471.23 + semantic 3119.09 + wall 193.08 + Context 7.86 = 6791.26 ms; background registration 7.65 ms, first progress 0.03 ms, first visible 193.82 ms after loop start (~200 ms from registration), ingest 3513.58 ms, projection 3317.17 ms, install 0.03 ms, total 6830.75 ms; tick p95 0.01/max 0.06 ms, draw p95 0.32/max 26.54 ms; max workers 1 (scheduler bound 2, separate test); cancel 22.34 ms; peak RSS 152.3 MiB vs sync 146.7 MiB (+5.6 MiB, no duplicate snapshot clone). Ingestion/projection phase splits use progress-event timestamps (~1 ms poll granularity); semantic/wall split is same-function direct measurement on the same frozen copies. Objectives met: registration 6.7–7.7 ms (<16), installation 0.03–0.05 ms (<16), no sustained UI stalls, total prep within noise (+0.6% large) and memory no significant regression.
- Tests: `app::loading_tests` 12 passed/2 ignored perf probes (success/equivalence/reuse, phase/progress/delay UI, preparing gate, failure UI, close-tab cancel, shutdown cancel, duplicate requests, bounded worker queue, rapid selection, stale completion, growth+follow, truncation); `app::recording_browser_tests` 15 passed; `app::lifecycle_tests` 5; `app::automatic_tab_lifecycle_tests` 6; `app::session_history_tests` 8; `app::session_metadata_tests` 6; `app::playback_tests` 18 passed/2 ignored; `app::search_tests` 11; `app::close_tests` 10; `app::detail_tests` 10; `app::session_target_tests` 10; `app::wall_mode_tests` 5; `session::playback` 11 passed/1 ignored; `cargo test --bin gevh session_arguments_and_sources` passed; `cargo fmt --all` and `git diff --check` clean. All Cargo runs used `--jobs 1`, offline, one process at a time, main target dir.
- Manual verification instructions (not interactively performed; automated headless tests/probes only):
  1. PowerShell in `C:\Users\ncode\scripts\gevh`: `cargo run --release --jobs 1 -- --session codex C:\Users\ncode\.codex\sessions\2026\12\09\rollout-2026-12-09T22-03-24-01a25b1d-b8db-7dc2-a8a2-85b0ac8c5afd.jsonl`.
  2. Observe the Session pane after ~200 ms: `Loading session…`, determinate bar/percent and `x.xx / y.yy MB`, then `Preparing session…`; indicator disappears when installed.
  3. During loading press `Ctrl+Right`/`Ctrl+Left` to switch tabs, `Ctrl+d` to view Detail, or click another pane/tab; input and redraw stay responsive.
  4. Open Discover (`h` from a Session tab menu) and Inspect another recording before completion; the abandoned load cancels and the newer selection loads.
  5. Open another loading recording, focus its Session tab, press `Alt+w` to close it; the load cancels without blocking.
  6. On a completed large session verify Round/Context walls, selection/pinning/following, Detail/Flow, search (`Ctrl+f`), playback timeline, and transcript/evidence export behave as before.
- Left over/limitations: no interactive TUI verification claimed; no new dependencies, parser/reconciliation changes, lazy/incremental projection redesign, cache, wall mode, or push/merge; private recordings/artifacts remain under `C:/Users/ncode/.gev/tmp/q4-p4`; no PLAN.md/MAP.md access; the loading placeholder is not a retained history entry until successfully installed (failed/cancelled records remain retryable in place). Background progress phase split is measured at event-poll granularity, not in-worker instrumentation.

## Requirements checklist

- [x] Inspect loading architecture and existing worker/snapshot paths
- [x] Background recorded-session preparation (read, ingest, reconcile, finalize, semantic/wall/Context projection)
- [x] Explicit loading lifecycle, determinate/indeterminate in-pane progress and actionable errors
- [x] Bounded workers, deduplication, cancellation, stale completion rejection, non-blocking shutdown
- [x] Prepared resource transfer and prepared projection reuse without immediate rebuild
- [x] Correctness equivalence against synchronous baseline
- [x] Permanent regression tests for loading lifecycle and races
- [x] Performance measurements (45/171/large frozen recordings)
- [x] Manual verification commands and report

## Original prompt

# Q4-P4 — Non-blocking session loading

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `f607a413418c39e60420ce54e4a89550c989f1eb`

Prerequisite: Q4-P3-E1 independent Accept — satisfied.

Follow AGENTS.md.

## Objective

Make opening recorded sessions non-blocking, regardless of recording size.

The application must remain responsive throughout ingestion and projection preparation.

Do not change session interpretation, ownership, reconciliation or projection semantics.

## 1. Inspect the current loading architecture

Identify:

- Recorded-session loading entry points.
- Session catalog selection and attachment paths.
- Existing background ingestion workers and communication channels.
- Synchronous ingestion and projection work on the UI thread.
- Session registration and initial wall preparation.
- Cancellation and worker lifecycle mechanisms.

Reuse existing infrastructure where practical. Avoid introducing a second independent ingestion architecture.

## 2. Background session preparation

Move expensive recorded-session preparation outside the UI thread:

- File reading.
- JSONL ingestion.
- Command reconciliation.
- Finalization.
- Semantic projection.
- Wall projection.
- Other expensive preparation required before session installation.

Transfer prepared resources to the UI without unnecessary deep cloning or invalidating already-built projections.

Ensure the UI does not rebuild the same semantic or wall projection immediately after installation.

Keep final installation atomic and inexpensive.

Preserve existing stable identities, session selection, pinning, following, Context, Flow, search and playback behavior.

Do not introduce partially interpreted wall bricks.

## 3. Loading state and progress

Introduce an explicit loading lifecycle:

- Queued.
- Reading and interpreting.
- Preparing projection.
- Ready.
- Failed.
- Cancelled.

Display progress inside the affected Session pane, not in a modal dialog.

Example:

```text
Loading session…

━━━━━━━━━━━━╸──────────  58%

6.75 / 11.64 MB
```

During projection preparation:

```text
Preparing session…
```

Requirements:

- Determinate progress based on actual bytes processed against the captured recording size.
- Indeterminate progress during stages without a meaningful denominator.
- No fabricated percentages or time estimates.
- Show the loading indicator only after approximately 200 ms.
- Throttle progress notifications to avoid excessive redraws.
- Remove the indicator immediately after successful installation.
- Display actionable errors if loading fails.
- Follow the existing monochrome TUI presentation style.

Small recordings should continue to open without unnecessary visual interruption.

## 4. Responsiveness and lifecycle

While a recording is loading, the user must remain able to:

- Navigate other panes and tabs.
- Use existing terminal sessions.
- Select another recording.
- Close the loading Session tab.
- Quit the application.

Use request identities or generation tokens to prevent stale completion results from replacing newer selections.

Deduplicate concurrent requests for the same recording and interpretation configuration.

Cancel abandoned work cooperatively when no consumer remains.

Bound background concurrency. Do not spawn unlimited workers when users select multiple recordings rapidly.

Do not block the UI thread while joining or cancelling a worker.

Preserve existing behavior for live session monitoring and recordings that grow during loading. Document the captured-file boundary and how subsequent appended records are handled.

## 5. Correctness verification

Compare synchronous baseline preparation against background preparation.

Verify equivalent:

- Session content and diagnostics.
- Turn/Round/Execution identities.
- Semantic ownership and associations.
- Wall bricks and reverse mappings.
- Context projection.
- Detail documents.
- Transcript output.

Add permanent regression tests for:

- Successful loading.
- Failed loading.
- Cancellation.
- Rapid selection changes.
- Stale completion rejection.
- Duplicate requests.
- Closing the loading tab.
- Application shutdown during loading.
- Prepared projection reuse.
- Recording growth or truncation during loading.

Use deterministic synchronization in tests rather than arbitrary sleeps where practical.

## 6. Performance verification

Use the existing frozen 45-round and 171-round recordings, plus the new large recording:

`C:/Users/ncode/.codex/sessions/2026/12/09/rollout-2026-12-09T22-03-24-01a25b1d-b8db-7dc2-a8a2-85b0ac8c5afd.jsonl`

Approximately 11.64 MB, 536 usage events. Actual Round count must be measured rather than assumed.

Freeze a copy under the existing private scratch directory before benchmarking.

Measure:

- Time from selection to loading-state registration.
- Time until first progress display.
- Ingestion duration.
- Semantic projection duration.
- Wall projection duration.
- UI-thread installation duration.
- Total time until session becomes usable.
- UI event-processing latency during loading.
- Peak memory and worker count.
- Cancellation latency.

Capture a baseline where practical.

Primary performance objectives:

- Loading-state registration under 16 ms.
- UI-thread installation under 16 ms.
- No sustained UI stalls during background preparation.
- No significant regression in total preparation time or memory usage.

These are targets, not grounds for concealing measurements.

The user observed approximately eight seconds to open the large recording. This is an informal observation, not an instrumented baseline.

## 7. Manual verification instructions

Provide exact Windows commands and steps for the user to verify:

1. Open the large recording.
2. Observe loading progress.
3. Navigate another pane during loading.
4. Switch to another recording before completion.
5. Close a loading Session tab.
6. Confirm the completed session behaves normally.

Do not claim interactive verification unless actually performed.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No new dependencies.
- No parser or reconciliation algorithm changes.
- No semantic interpretation changes.
- No lazy semantic projection redesign.
- No incremental projection redesign.
- No persistent session cache.
- No new wall modes.
- No PLAN.md or MAP.md access or modification.
- No push or merge.
- Keep private recordings and benchmark artifacts outside the repository.

Target implementation duration: 10–15 minutes.

If the existing worker or snapshot architecture prevents safe transfer of prepared projections without substantial redesign, stop and report the architectural obstacle. Do not expand scope silently.

Commit locally and report:

1. Exact SHA.
2. Loading architecture before and after.
3. Worker ownership and cancellation semantics.
4. Progress implementation.
5. Prepared resource transfer and reuse.
6. Correctness verification.
7. Performance measurements.
8. Tests and limitations.
9. Manual verification instructions.
