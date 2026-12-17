# L5.1 — Shell-Independent Live Codex Monitoring

## Report

**Outcome:** done

**What changed:**

- Codex native identity now exposes `session_meta.id` (the thread identity) through `Session::native_id`, `SessionRecord::native_id`, live binding metadata, the bottom status label and `SessionSummary.native_id`, falling back to the recorded `session_id` only when no thread id exists. `session_id` remains preserved separately in the snapshot/projection and in Codex usage correlation; no identifier is invented for older recordings.
- Added `--watch-codex`, resolving `$CODEX_HOME/sessions` with a platform-home `.codex/sessions` fallback. A new bounded, throttled watcher (`src/app/codex_watch.rs`) walks only `YYYY/MM/DD/rollout-*.jsonl` regular files, baselines existing sizes without opening/importing them, and reports new or grown (resumed) files. It ignores empty files, `.zst`, unrelated names and filesystem links/reparse points, keeps paths inside the canonical root, enforces an 8192-entry scan budget and a 1s interval.
- Generalized live ownership: `LiveBinding.shell` is now `Option<ShellId>` with a `LiveBinding::monitoring` constructor and `Workspace::register_live(Option<ShellId>, ...)`; Codex registers through the existing registration path with no shell, terminal or waiting placeholder. Existing gev shell association, managed launch, waiting retirement, polling and shell-exit handling are unchanged.
- Added explicit stop-following (`u` in the active Sessions picker, plus `stop_following_session`/`Workspace::stop_following`): stops the reader while retaining the installed snapshot, moves the record to History as `Disconnected` with status `Stopped following`, prune the automatic Session tab through existing lifecycle pruning, and honors removal/monitoring suppression on later growth.
- Live status labels use the record's harness instead of hard-coded `gev`; no status-bar layout change. Codex keeps automatic Session tabs (`codex<id>`), Execution, Context, Detail, Sessions and History; titles and repository metadata stay `Unavailable`.

**How:**

Reused the existing `live::Reader` (unchanged offset tracking and replacement/truncation checks), the existing `Ingestor`/Codex adapter (no adapter semantics changed except preserving both identity fields with a comment), `Workspace`/`SessionRecord`/projection, `register_live` canonical-path deduplication, automatic-tab registration/pruning, active/history pickers and the existing `Disconnected` lifecycle state. Discovery only enumerates the date hierarchy with metadata (`file_type`/`metadata`, no content reads); growth candidates are imported from offset 0 by the existing Reader, so resumed prefixes arrive before new data. New files: `src/app/codex_watch.rs`, `src/app/codex_monitoring_tests.rs`; focused changes in the listed existing files. No dependencies added.

**Verification:**

- `cargo test` (final, after `cargo fmt`): lib 414 passed, 0 failed, 12 ignored; `src/main.rs` 4 passed; `tests/duration_terminal.rs` 1 passed; doc-tests 0.
- New focused tests (`cargo test codex_monitoring_tests`): 11 passed, 0 failed, 1 ignored manual probe; plus `session::tests::codex_native_identity_separates_thread_and_session`, `app::codex_watch::tests::sessions_dir_prefers_codex_home_and_falls_back_to_home`, and the main `--watch-codex` parse assertions all passed.
- Covered: CODEX_HOME resolution/fallback and discovery scope (nested date dirs, wrong depth/name, empty, `.zst`, unrelated, symlink escape — symlink fixture created and exercised on this host); startup baseline without historical import; new recording discovery; growth/resume importing existing prefix then following; concurrent distinct threads sharing `session_id`; canonical-path deduplication and `..` alias; shell-independent following with zero terminals; partial JSONL writes and delayed completion; `task_complete`/`turn_aborted` without session termination; inactivity; replacement and truncation disconnection; explicit stop-following/retained History/removal suppression (including removal while following); concurrent gev + Codex independence; offline Codex import/identity compatibility.
- Discovery cost (`cargo test --release codex_discovery_cost -- --ignored --nocapture`): synthetic 120-file tree across 120 date directories, Windows release build: baseline 15.9 ms, steady 13.9 ms per metadata-only scan. With the 1s scan interval and 8192-entry budget, that is ~1.4% of one core at that archive size. `git diff --check` clean.

**Left over:**

- No authoritative Codex session-end signal exists, so Codex `Lifecycle::Ended` remains unreachable; `Following`/`Monitoring` means the recording is monitored, not that the Codex process is alive. Idle after a turn and process exit are indistinguishable from the recording alone; stop-following and read errors use `Disconnected`.
- Terminal/process association, app-server lifecycle, title-index parsing, Git metadata expansion and Codex config changes were intentionally not implemented.
- Live Codex inference/physical verification is deferred per prompt.

---

## Task record

- **Agent:** coder-s
- **Started:** 2026-12-17 13:38 +0800
- **Completed:** 2026-12-17 14:08 +0800

### Original prompt (verbatim)

[Note: model was just switched from DeepSeek-V4.1-Flash-1214 to DeepSeek-V4.1-Flash-1214 via deepseek. Adjust your self-identification accordingly.]

# L5.1 — Shell-Independent Live Codex Monitoring

Repository: gevh

Branch: `l4-2a-concurrent-monitoring`

Baseline: `1878f51`

Investigation: `tasks/archive/audit-live-codex-monitoring-1217-1326.md`

Follow AGENTS.md and implement against current HEAD.

## Objective

Enable concurrent live monitoring of Codex recordings using existing gevh ingestion, session ownership, projection and inspection infrastructure.

Do not require terminal association.

## 1. Recording identity

Correct Codex native identity handling using the investigation findings.

- Use session_meta.id as the native thread identity where available.
- Preserve session_meta.session_id separately when provided.
- Do not collapse distinct thread recordings sharing a session_id.
- Preserve canonical recording-path deduplication.
- Support older recordings without inventing missing identifiers.
- Preserve existing gev identity semantics and stable activity correlation.

Check existing Codex correlation assumptions before changing identity handling.

## 2. Discovery

Add an explicit `--watch-codex` startup option.

Resolve the sessions directory from CODEX_HOME, falling back to the platform home directory's `.codex/sessions`.

Discover regular rollout-*.jsonl recordings under the date-based directory hierarchy.

- Baseline existing recordings without opening or importing the entire archive.
- Register newly created recordings.
- Detect growth of existing recordings, including resumed sessions.
- Import the existing prefix of a resumed recording before following new data.
- Support multiple recordings concurrently.
- Ignore empty files, compressed recordings and unrelated files.
- Preserve canonical-path deduplication and trusted-root boundaries.
- Do not follow filesystem links outside the monitoring root.

Use bounded, throttled discovery. Avoid reading every recording or performing an unbounded recursive scan on every application tick.

Recordings already present at startup need not be registered until subsequent activity is observed.

Do not select recordings based solely on the newest modification timestamp.

## 3. Shell-independent observation

Generalize existing live session ownership so a recording can be monitored without a ShellId.

Reuse existing Reader, Ingestor, Workspace, SessionRecord, projection, inspection and automatic-tab mechanisms.

Preserve existing gev terminal association and managed-launch behavior.

Do not create a dummy terminal, fabricate shell ownership or infer terminal association from cwd or timestamps.

Codex and gev recordings must remain independently monitored.

## 4. Lifecycle

Codex recordings do not provide an authoritative session-end event.

- Following means the recording is being monitored, not that the Codex process is confirmed running.
- task_complete and turn_aborted update turn state without ending the session.
- Inactivity must not imply session termination.
- Recording replacement, truncation or terminal reader errors must follow appropriate existing disconnection behavior.
- Provide a way to stop following a recording while retaining its snapshot for History.
- Respect explicit user removal or monitoring suppression.

Reuse existing lifecycle states where appropriate. Do not introduce a second session architecture.

Ensure presentation does not claim process liveness without evidence.

## 5. Presentation

Reuse existing automatic Session tabs, Execution, Context, Detail, Sessions and History.

Preserve compact harness-prefixed labels such as codex3.

Expose the recorded native thread ID through existing session metadata presentation and enumeration.

Leave unavailable titles and repository metadata unavailable.

Do not expand or redesign status bars.

## 6. Verification

Add focused tests covering:

- CODEX_HOME resolution and discovery scope.
- Startup baseline without historical bulk import.
- New recording discovery.
- Growth and resume of an existing recording.
- Concurrent distinct threads sharing a session_id.
- Canonical-path deduplication.
- Shell-independent live following.
- Partial JSONL writes and delayed complete records.
- Turn completion and interruption without session termination.
- Recording replacement and disconnection.
- Explicit stop-following and retained history.
- Concurrent gev and Codex monitoring.
- Existing offline Codex import compatibility.

Use deterministic fixtures and temporary recording directories.

Run relevant regression tests and report the discovery cost, lifecycle limitations and actual reuse of existing infrastructure.

Do not conduct expensive live Codex inference experiments. Physical verification will be performed separately.

## Constraints

No Codex configuration changes, new dependencies, process-handle inspection, app-server integration, terminal association heuristics, title-index parsing, Git metadata expansion or unrelated refactoring.

Only update the task record by default. Do not modify PLAN.md, MAP.md, README.md or other documentation.

Commit locally according to AGENTS.md. Do not push.

Stop after reporting.

### Requirements checklist

- [x] Recording identity: thread id native, session_id preserved, no collapse, older recordings safe, gev/correlation stable
- [x] Discovery: `--watch-codex`, CODEX_HOME/platform fallback, bounded throttled date-hierarchy scan, baseline, new/growth, filters, dedup/boundaries, no symlink escape
- [x] Shell-independent observation: optional ShellId, reuse Reader/Ingestor/Workspace/Record/projection/tabs, gev preserved, independent monitoring
- [x] Lifecycle: turn end/interruption without session end, inactivity safe, replacement/truncation errors disconnect, stop-following retains history, removal/suppression respected, truthful presentation
- [x] Presentation: automatic tabs, codex label, native thread id in metadata/enumeration, title/repository unavailable, status bars unchanged
- [x] Verification: focused tests for all listed cases; regressions; discovery cost/lifecycle/reuse reported
