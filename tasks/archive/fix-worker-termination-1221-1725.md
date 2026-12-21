# fix — Worker termination safety

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21 17:25:22 +0800
Completed: 2026-12-21 17:33:19 +0800

## Report

- Outcome: done. Local commit created (exact SHA in final reply; no push/merge).
- What changed: `src/app/loading.rs` now wraps the entire worker preparation boundary in `catch_unwind`; the worker returns its terminal `LoadResult` instead of sending directly, and the spawned wrapper sends exactly one terminal `Finished` event (Ready/Cancelled/Failed) before setting `done`. A recovered panic becomes `LoadResult::Failed` for the original request with a bounded, control-character-normalized panic diagnostic; partially prepared playback/snapshot/projection values are unwound/dropped and never sent or installed. Spawn failure now rolls back `active` and clears `job.started`, so `poll()` cannot decrement the same failed spawn again. Test-only `cfg(test)` hooks inject panics at existing load stages or the next spawn failure; no production fault configuration was added.
- How: worker slots remain charged from before spawn until the terminal `Finished` event is processed in `poll`; cancelled and panicking workers therefore retain their slot until actual worker termination. Spawn failure is the only path that releases its slot before a terminal event, and it marks the job unstarted so event processing does not release it again. Stale terminal requests are already rejected by request-id checks in `Workspace::set_load_phase`/`install_prepared`; a cancelled worker's later panic cannot overwrite a newer request or release the newer slot.
- Verification: `cargo check --jobs 1 --offline --all-targets` passed. `cargo test --jobs 1 --offline --lib app::loading_tests`: 18 passed, 0 failed, 2 ignored perf probes, including all 6 new deterministic regressions. Focused recording lifecycle suites (all `--jobs 1 --offline`): `app::lifecycle_tests` 5, `app::recording_browser_tests` 15, `app::terminal_recording_tests` 15, `app::automatic_tab_lifecycle_tests` 6, `app::session_history_tests` 8, `app::session_metadata_tests` 6, `session::playback` 11 passed/1 ignored. Changed-file `rustfmt --check` and `git diff --check` clean.
- Left over/limitations: process-aborting panics and fatal allocation failures remain unrecoverable by design. The default Rust panic hook still writes panic diagnostics to stderr during tests; the UI failure message contains only the bounded, sanitized panic detail, not prepared recording/session data. No benchmark reruns or parser/projection changes; no push/merge.

## Requirements checklist

- [x] B1: recoverable worker panic sends terminal Failed for original request, transitions loading record to actionable failure, releases slot once, queued work continues, failed requests retry, stale events rejected, cancelled workers retain slots until termination, partial resources discarded, diagnostics safe
- [x] B2: spawn failure accounting releases slot at most once and preserves active worker invariant
- [x] Regression tests for panic lifecycle, two panics, queued work, retry, spawn failure accounting, cancellation+panic stale event
- [x] Complete loading suite and focused recording lifecycle tests
- [x] Commit locally

## Original prompt

# Q4-P4-C1 — Worker termination safety

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `ae8de1cac203123f2cee71088f67c7cf5d8e7b3a`

Follow AGENTS.md.

Address the two worker lifecycle defects identified by Q4-P4-E1.

## B1 — Worker panic recovery

A panic during background preparation currently prevents the Finished event from being sent, leaving the loading record permanently active and leaking a worker slot.

Wrap the worker preparation boundary with `catch_unwind` or an equivalent reliable termination mechanism.

Requirements:

- A recoverable worker panic produces a terminal Failed event associated with the original request ID.
- The affected loading record transitions to an actionable failure state.
- The worker slot is released exactly once.
- Queued requests continue processing.
- Failed requests remain retryable.
- Stale terminal events cannot mutate newer requests.
- Cancelled workers retain their slots until actual termination.
- Partially prepared resources are discarded rather than installed.
- Preserve useful panic diagnostics without exposing recording content or credentials.

Do not attempt to recover from process-aborting panics or fatal allocation failures.

## B2 — Spawn failure accounting

Spawn failure currently decrements `active` immediately while leaving `job.started = true`, allowing poll() to decrement the count again.

Correct the accounting so a failed spawn cannot release a worker slot twice.

Maintain the invariant that active worker accounting never exceeds the configured concurrency bound or undercounts outstanding workers.

## Regression tests

Add deterministic tests covering:

1. Preparation panic transitions the request to Failed and releases its slot.
2. Two panicking workers do not permanently exhaust the loader.
3. Queued work proceeds after a worker panic.
4. A failed request can be retried successfully.
5. Spawn failure while another worker is active does not undercount active workers or exceed MAX_WORKERS.
6. Cancellation followed by worker panic does not mutate a newer request or release a slot twice.

Use test-only fault injection where necessary. Do not introduce production configuration for artificial failures.

Run the complete loading test suite and focused recording lifecycle tests.

## Constraints

- Keep the correction limited to worker termination and accounting.
- Preserve accepted loading, progress, cancellation and interpretation behavior.
- No new dependencies.
- No parser, projection or performance algorithm changes.
- No broad performance benchmark reruns.
- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or target directories.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Target duration: 5–10 minutes.

Commit locally and report exact SHA, fixes, lifecycle invariants, regression results and limitations.
