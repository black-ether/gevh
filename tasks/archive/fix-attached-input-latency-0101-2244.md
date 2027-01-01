Agent: pi
Start time: 2027-01-01 22:44 +0800
End time: 2027-01-01 23:12 +0800

- Outcome: Profiled attached mode against standalone main, fixed the regression sources, and restored input/frame parity. Preferences are now dirty-debounced and persisted by a background writer, headless mode uses the background Changes watcher instead of synchronous git polling, and the headless loop wakes on viewer input and PTY output rather than waiting for poll ticks. Attached typing and split-drag latency now match standalone main while persisted state still loads and saves correctly.

## Requirements checklist

- [x] Profile attached mode vs standalone main: input-to-frame latency idle and during split drag
- [x] Confirm root cause in the server preference persist loop and/or metrics sampling
- [x] Move preference snapshot diff/persist off the frame path with dirty-flag + debounce
- [x] Move metrics sampling to its own thread (verified existing `metrics::start` sampler thread; kept non-blocking sample apply)
- [x] Preserve persisted state loading/saving and save-before-quit behavior
- [x] Acceptance: typing and split drag parity with standalone main
- [x] Focused tests and full suite pass; clippy/fmt clean on touched files
- [x] Task record archived
- [x] Commit and push

## What changed

- `src/main.rs`: `PreferenceSnapshot` now captures/diffs changes only when a `PersistDebounce` (400 ms after the last change) expires or on shutdown, and sends disk writes to a dedicated `gevh-preferences` writer thread. `PreferenceSnapshot::flush` drains the writer and synchronously saves any final changes, including the pre-shutdown layout captured for IPC stop. Removed the per-iteration `app.layout_preferences()` snapshot from the headless loop. The headless loop marks preferences dirty from handled IPC/viewer/tick changes and waits on runtime activity instead of sleeping blindly. `run_headless_process` enables the background Changes watcher. Added focused tests for debounce reset/firing and async background persistence plus pre-quit layout preservation.
- `src/ipc/app.rs`: `render_workspace` now returns `WorkspaceRenderReport { more_pending, handled_input }` so the headless loop knows when viewer input changed state. Captures `shutdown_layout` immediately before IPC `Stop` teardown and exposes `take_shutdown_layout()`. Added `wait_for_runtime_activity()` backed by the process wake channel.
- `src/ipc/workspace.rs`: renderer reports handled viewer input (`RenderActivity`); viewer input enqueue, detach, resync, failure and close paths notify the runtime activity wake.
- `src/activity.rs` (new, exported from `src/lib.rs`): process-wide pending flag + condvar used by headless waits so viewer input and PTY output wake the app thread immediately; includes local unit tests for pending and worker-thread wake paths.
- `src/pty.rs`: PTY reader notifies runtime activity when it queues fresh output (and on reader completion), eliminating the remaining server poll-tick wait for shell echo.
- `src/ipc/mod.rs`: exports `WorkspaceRenderReport`.
- `src/ipc/workspace/tests.rs`: updates direct renderer assertions for the report return value.

## How

Profile first (release binaries, isolated HOME, restored layout containing terminal + Changes + Notepad, 100x30 ConPTY harness, first rendered output after key/echo and after split drag):

- Baseline attached (current branch): typing median 54.83 ms / p95 103.01 ms; split drag median 15.49 ms / p95 32.67 ms.
- Baseline standalone `main` (`95068f0`): typing median 23.27 ms / p95 32.23 ms; split drag median 15.64 ms / p95 16.50 ms.
- Temporary server-loop instrumentation over 4.36 s: 232 loops, persist total 43.16 ms (max 2.03 ms, ~0.19 ms/loop), dispatch total 28.94 ms, render total 80.04 ms, tick total 559.56 ms with max 99.79 ms. With a two-shell layout without Changes, tick total fell to 19.71 ms max 1.14 ms while typing remained ~56 ms.
- Root causes:
  1. The persisted-state fix restored layouts with a Changes pane, but headless startup never called `enable_changes_watch` (standalone `main` does). `poll_changes` therefore synchronously spawned `git` via `snapshot_repo` every 700 ms on the app thread, causing ~100 ms stalls.
  2. `PreferenceSnapshot::persist` serialized all three preference stores every loop (~0.12 ms serialization) and wrote layout.conf synchronously (~1 ms median per write) on every drag event; the loop also serialized layout before every dispatch.
  3. The viewer/PTY pipeline slept on fixed 16 ms poll ticks for input and output delivery, adding avoidable wake latency.
  4. Metrics sampling already ran on its own thread via `metrics::start`; skipping metrics in profiling did not change latency.
- Fix decisions: debounce preference captures until 400 ms of quiet, hand file writes to a background thread, and flush synchronously only on exit; enable the existing background Changes watcher in headless mode; add event-driven runtime activity wake for viewer input and PTY output without widening any frame deadlines.
- Comparable post-fix attached run: typing median 25.23 ms / p95 32.45 ms (repeat 25.21 / 32.28 ms); split drag median 15.78 ms / p95 16.36 ms (repeat 15.75 / 19.53 ms), with `layout_changed=true`. Standalone `main` rerun: typing median 25.18 ms / p95 33.01 ms; split drag median 15.91 ms / p95 20.76 ms.

## Verification

- Focused tests passed: `cargo test --bin gevh headless -- --test-threads=1` (4 tests including async flush and load/save); `preference_debounce_resets_until_quiet_and_fires_once`; `cargo test --lib activity::tests -- --test-threads=1` (2 tests); workspace dispatch/full-queue renderer test.
- Full suite passed: `cargo test --all-targets --no-fail-fast -- --test-threads=4` — 1356 lib, 17 bin, 1 duration, 8 session discovery, 22 transcript bundle, 1 Windows console; 27 ignored; exit 0.
- `cargo clippy --all-targets`: exit 0 with no warnings in touched files (remaining warnings are pre-existing in untouched files).
- `cargo fmt -- --check`: no formatting diffs in touched files (pre-existing diffs remain in untouched files).
- Production latency probe reused the persisted layout in isolated HOME/APPDATA/GEV_TMP_DIR: layout restored, split drag persisted layout.conf, and `terminal server stop` shut down cleanly.
- Scope check: scratch probe/instrumentation files were removed; only task-owned source/test files and the task record remain changed.

## Left over

N/A. Metrics sampler ownership was verified as already off the app thread rather than rewritten. Product documentation was left untouched per repository documentation scope rule. Pre-existing clippy/format issues in untouched files were not changed.

## Original prompt
