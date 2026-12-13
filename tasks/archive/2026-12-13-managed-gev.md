- Outcome: Done locally, awaiting manual acceptance.
- What changed: Archived tasks and added `gevh --gev FILE` for one interactive `gev open FILE` session in the existing PTY and Session panes.
- How: Press `a` to start logging under `<temp>/gevh-<pid>-<ns>/<stamp>-<id>/events.jsonl` with adjacent `payloads/`. The reader follows appends, drains on exit and distinguishes explicit completion from interruption or recording errors.
- Left over: Windows verified without paid requests. Real inference, Unix and five private-rollout checks remain unverified. The editor must inherit its environment.
- Binary size: 2,331,136 → 2,409,472 bytes with `cargo build --release` on Windows.

Observed latency was 149–168 ms. A 5,000-record burst took 204–205 ms with PTY responses in 21–38 ms. The idle reader used about 0.2% of one core and 128 KiB additional private memory. Its thread and handles were released. Formatting, strict Clippy, 205 clean-suite tests and the installed editor smoke test passed.

For [manual acceptance](../docs/SESSION-IMPORT.md#manual-acceptance), run `gevh --gev Cargo.toml`, press `a`, and check Monitoring. Use an offline provider to check a turn. Press Escape then `q` to verify Session ended.

# Managed gev

Agent: Codex
Started: 2026-12-13T22:47:26+08:00
Completed: 2026-12-13T23:13:47+08:00

## Plan and requirements

- [x] Shared live recording reader
  - Where: src/session/live.rs, Ingestor::feed and gev::pending
  - Evidence: cargo test --target-dir target/live-check --lib session::live passed both tests including split UTF-8, delayed payloads, static equivalence and changed files. Archived loose task files, leaving prior untracked work uncommitted.
- [x] Managed gev launch and automatic attachment
  - Where: src/main.rs, app/managed.rs, pty.rs, session/gev.rs. Verified cli/src/extensions.rs dispatch and inheritance, tui/src/app/ai_panel.rs bootstrap, ai/src/ailog.rs payload order, flush, cancellation and Drop in neighboring gev.
  - Evidence: installed_gev passed on Windows with installed gev.exe, resize, a, automatic session_start, Esc then q, session_end and reader release. No inference.
- [x] Live presentation and verification
  - Where: src/ui.rs, app/managed.rs, App::handle_key, README.md, PLAN.md, MAP.md and docs/SESSION-IMPORT.md
  - Evidence: cargo fmt --check and cargo clippy --target-dir target/live-check --all-targets -- -D warnings passed. Fresh cargo test --target-dir target/managed-final --locked passed 205 with 7 ignored. Installed gev and idle_probe ran separately. Five private rollout checks skipped. The Escape focus regression failed before the key routing fix and passed afterwards, including the real editor via App::handle_key.
  - Measurements: Windows debug growing_pty, 16 ms tick sampling. Two runs observed app snapshots 149–168 ms after request_end append. 5,000 turn events (170,000 bytes) took 204–205 ms while terminal echo returned in 21–38 ms. This exercises batching, not 5,000 distinct rendered model activities. The test also checks the final read, open Context, stable pin and selection, duration, static parity and nonzero exit with a partial tail.
  - Idle: isolated debug idle_probe with direct fixture. Over 8 seconds CPU advanced 15.625 ms and private bytes stayed at 1,130,496 (+128 KiB from baseline). Working set grew by 1.64 MiB from cold start and stayed flat while attached. Dropping the reader took 0.354 ms. Threads went 5 → 6 → 5, handles 69 → 71 → 69. Private bytes after shutdown were 1,064,960. This excludes editor, rendering and inference.
  - Remaining limits: one editor, three-second sidecar retry, snapshots and indexes grow with session history, same-file truncation and regrowth between polls may escape detection. Local recordings remain in OS temp. No gev changes or paid inference. Existing workspace changes excluded from commits, including two previously untracked files moved to tasks/archive.


## Original prompt

archive the tasks in task folder, start this new task 
# Live monitoring — managed gev integration

The recorded playback, timeline, seeking, Duration profile and session progress milestones are accepted.

Implement the first real live-monitoring integration using gev as the reference harness.

The goal is to launch gev inside a gevh PTY pane and automatically observe its actual session through the existing Execution, Context and Detail interfaces.

Do not build a standalone manual attachment or session discovery interface.

## G1 — Compatibility check

Inspect the current local gev and gevh repositories.

Verify:

- The current interactive gev launch command.
- Support for GEV_AI_LOG_DIR or an equivalent logging option.
- How gev creates session directories and recording files.
- When JSONL records are written and flushed.
- Whether referenced sidecars are complete before their records become visible.
- How session completion, cancellation and abnormal termination are recorded.
- Whether gev runs correctly inside the existing gevh PTY implementation.
- Whether the existing incremental Ingestor can consume these records without architectural changes.

Use the current source, not assumptions from earlier documentation.

Proceed directly to implementation if the existing logging mechanism is sufficient.

If a genuine gev-side change is required, document the blocker rather than modifying gev without approval.

## G2 — Shared live recording reader

Implement a harness-independent append-aware recording reader that feeds the existing incremental Ingestor.

The reader must:

- Accept an explicitly resolved recording path internally.
- Ingest existing records once.
- Maintain its byte offset.
- Poll for appended data approximately every 150 ms.
- Read only newly appended bytes.
- Reuse existing partial-line and UTF-8 buffering.
- Publish updated session snapshots when evidence changes.
- Keep temporary EOF open.
- Handle delayed sidecar availability safely.
- Detect recording truncation, replacement and read failures.
- Avoid duplicate ingestion.
- Support clean cancellation and resource cleanup.

Do not block terminal input, PTY processing or rendering while waiting for records.

Use bounded processing so large append bursts cannot monopolize the UI loop.

Do not create another parser, reducer, session model or playback engine.

Keep harness-specific interpretation inside the existing adapter boundary.

## G3 — Managed gev launch

Integrate managed gev launch into the existing workspace and PTY architecture.

When launching gev:

1. Allocate a unique launch identity and recording directory.
2. Pass the verified logging configuration to the child process.
3. Launch gev using the existing PTY mechanism.
4. Resolve the recording belonging to that launch.
5. Attach the live reader automatically.
6. Display its session through the existing Session and Detail panes.

Do not depend on global directory searches or selecting the most recently modified recording.

Account for any session subdirectories created by gev itself.

Apply logging configuration only to the managed child process. Do not change global environment variables or user configuration.

Preserve normal interactive gev behavior, keyboard input, terminal resizing and process lifecycle.

Use the smallest appropriate launch control within the existing interface. Do not redesign the workspace, toolbar or appearance settings.

Support one managed live session initially. Keep the launch-to-recording association explicit so additional sessions can be supported later.

## G4 — Live session presentation

Reuse the existing imported-session presentation.

Execution should update as new activities arrive.

Context should update as new model requests and associated evidence become available.

Detail should continue supporting:

- Follow.
- Live.
- Pinned activities.
- Semantic content.
- Duration and response intervals.
- Observation timestamps.
- Session progress.

Preserve both Rounds and Duration profiles, all brick densities and existing selection behavior.

### Live lifecycle

Distinguish these states where supported:

- Waiting for recording.
- Monitoring.
- Session ended.
- Disconnected or recording error.

Temporary inactivity must not be interpreted as session completion.

Process exit must trigger a final read and appropriate ingestion finalization. Distinguish an explicitly completed session from an interrupted or truncated recording.

### Playback distinction

Actual live monitoring and recorded playback are separate source modes.

For actual live monitoring:

- Hide the recorded playback timeline and playback controls.
- Do not invent a total session duration or final activity count.
- Show observed activity counts and elapsed time where appropriate.
- Preserve selection and pins while new evidence arrives.

Do not simulate model activity or token streaming before supporting records arrive.

Existing text-reveal animation may operate on newly observed content, but it remains a presentation effect.

## G5 — Verification

### Automated

Use growing fixtures and controlled local processes to verify:

- Recording creation after launch.
- Partial JSONL and UTF-8 writes.
- Multiple records arriving together.
- Repeated temporary EOF.
- Delayed results and sidecars.
- Stable activity and round identities.
- Correct incremental Context reconstruction.
- Duration updates.
- Live Detail and pinned Detail.
- File replacement and truncation.
- Process completion and abnormal termination.
- Reader cancellation and resource cleanup.
- Continued PTY responsiveness.

Verify that the completed live session matches ordinary static ingestion of the same recording.

Check that existing recorded playback and seeking remain unaffected.

### Managed launch

Verify the actual gev executable can launch inside gevh and that its recording is associated automatically.

Prefer existing offline fixtures, mock providers or controlled local test processes.

Do not spend paid model requests.

If real inference is necessary for final acceptance, prepare concise manual instructions for me to perform that test.

Measure:

- Record append-to-observation latency.
- Idle CPU and memory overhead.
- Behavior during append bursts.
- Resource cleanup after closing the session.

Do not prematurely optimize or introduce another concurrency architecture.

## Constraints

- gev only for this first integration.
- No Codex or Claude Code integration yet.
- No standalone manual attachment interface.
- No global session discovery.
- No multi-session management interface.
- No context editing or runtime steering.
- No gev production changes without approval.
- No new ingestion architecture.
- No unrelated UI redesign.
- Preserve existing workspace edits.
- Keep session recordings and sidecars local.
- No paid model requests.

Commit separately for:

1. Shared live recording reader.
2. Managed gev launch and automatic attachment.
3. Live presentation and verification.

Run focused regression tests, formatting, strict Clippy and one final clean local test suite.

Update PLAN.md, MAP.md and the relevant architecture and usage documentation.

Report the actual launch command, recording layout, lifecycle behavior, measured latency and remaining limitations.

Stop for manual acceptance.
