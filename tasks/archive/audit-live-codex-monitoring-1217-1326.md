# L5.0 — Live Codex Monitoring Investigation

## Report

**Outcome:** done (investigation only; no implementation, configuration or documentation changes).

**What changed:** nothing in the product, Codex configuration or committed repository state. This task record reports findings and records the original prompt.

**How:** inspected the installed Codex CLI 0.177.4 and its local data (`~/.codex/sessions`, `state_5.sqlite`, `thread_history_1.sqlite`, `session_index.jsonl`, lock/daemon files and binary strings), ran the existing `inspect` snapshot CLI over all local rollouts, generated the app-server JSON schema into the scratch directory, and read gevh's session, live-reader, discovery, managed-launch and workspace code. No Codex process was launched and no model request was made.

### 1. Recording discovery

- **Location and overrides.** Default root is `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-<local-timestamp>-<uuid>.jsonl`; `CODEX_HOME` defaults to `~/.codex`. The only observed location override is the `CODEX_HOME` environment variable, which relocates the whole Codex home (config, auth, state DBs, logs), not just recordings. No sessions-directory config key exists in the installed binary. `--ephemeral` suppresses session files; `--remote` uses an app-server endpoint. Local tree: 93 `.jsonl` plus 12 older `rollout-*.jsonl.zst` compressed by Codex maintenance. The installed reader cannot read `.zst`.
- **Creation timing.** On recent files, file birth time coincides with the first `event_msg/task_started` row timestamp (within ~0.3 s). The first `session_meta` payload timestamp precedes file creation by 0.4–93.5 s (matching the state DB `created_at`). The first user message follows `task_started` by 0.05–1.9 s, and the first `token_usage_record` arrives 7.3–9.5 s after `task_started`. So the recording file is created at the first submitted turn, before inference completes; process-start time is not recorded and was not measured live.
- **Native identity.** `session_meta.session_id` is the session UUID; `session_meta.id` is the thread UUID (matching the filename UUID). One parent/subagent pair shares `session_id` with distinct `id`/files. `session_id` alone is therefore not unique per recording.
- **Execution, interruption, exit, resume.** Records are append-only JSONL. No session-level end record exists in any local rollout (last rows: `task_complete` 84, `turn_aborted` 5, `thread_settings_applied` 4). `turn_aborted` carries `reason: "interrupted"` (13 occurrences; 12 with start/duration fields). Resume appends to the same rollout file after gaps (observed 8.5 h and 295 h gaps starting with `thread_settings_applied` then `task_started`), with no second `session_meta`. Fork creates a new session file. Old rollouts are compressed to `.jsonl.zst`.
- **New versus historical.** A new session appears as a new rollout path whose creation/first row is the first `task_started`. A resumed session is an existing path that grows. File birth time can change when a rollout is rewritten/compressed (observed on the Nov 25 rollout touched Dec 14), so it is not a durable discriminator. Baseline existing files as history and react to new paths plus growth; newest mtime alone is not identity.
- **Concurrent appenders.** The Codex binary contains the per-thread writer lock error "thread already has an active writer rollout-….jsonl" and a `thread-writer-locks` directory. Parent/child threads and forks use separate files; no interleaved writes were observed locally. The lock is Codex-internal and was not exercised live.

### 2. Terminal association

- **Unavailable.** Codex rollouts record no PID, pane id, terminal id or environment variables (`session_meta`, `turn_context`, `world_state` carry cwd, originator `codex-tui`, source/launch flavor, model and git, not process or terminal identity). `GEVH_PANE_ID`/`GEV_AI_LOG_DIR` are inherited by the shell, not recorded. Working directory is not identity: 38 local recordings share one repo `cwd`, and timestamps/newest-file heuristics cannot separate concurrent panes.
- **Process/launch metadata.** gevh owns the PTY shell, so Codex can be a descendant process, but mapping a PID to the rollout requires OS-level open-file handle inspection (not implemented; platform-specific). Codex also has an app-server daemon/control socket and remote/queue modes (daemon pid and control files observed), where sessions need not be descendants of any gevh terminal. There is no per-launch session-directory override; isolating by `CODEX_HOME` would relocate config/auth/state too, not just recordings.
- **Resumed sessions** keep the same file/thread identity, so terminal ownership can change across processes with no recorded transition.
- **Independent monitoring without association is feasible** using the recordings root, but it must not fabricate shell ownership; existing `LiveBinding` requires a `ShellId` and currently ends only on shell exit or gev `session_end`/reader error.

### 3. Live ingestion and lifecycle

- **Ingestor compatibility.** `live::Reader` is adapter-agnostic: it follows one file by identity/offset, polls every 150 ms, reads in bounded batches and publishes snapshots when the line count advances. `Ingestor` buffers any trailing bytes until a newline, diagnoses malformed delimited rows, and ignores sidecar deferral for Codex (`sidecars` is `None`; only gev defers). Snapshot activity IDs are append-stable and tested. Codex append behaviour therefore works with the existing Ingestor unchanged. Caveats: no dedicated live-reader test exists for Codex (byte-replay equivalence test exists; live-reader tests use gev fixtures). File replacement/truncation (including compression to `.zst`) stops the reader as "recording replaced"/"recording truncated" and yields disconnected.
- **Correlation issues in real data.** The adapter tolerates delivery order but reports diagnostics on real rollouts: unknown completed items (`ImageView`, `Extension`, `McpToolCall`, `CollabAgentToolCall`, `ContextCompaction`), unknown top-level `inter_agent_communication_metadata`, and "ambiguous output for usage" (for example 94 in one 0.177.3 file, 130 across 0.172.0 files; none in 0.177.4/0.177.1/0.173). Unresolved rows are preserved with diagnostics rather than dropped or crashing; no activity gaps appeared in sampled imports. Adapter changes are optional unless full coverage of these kinds is required.
- **Completion and turn states.** No session-level completion marker exists. `task_started`/`task_complete` (some complete records carry `error`) and `turn_aborted` distinguish active turn, completed turn and interrupted turn within the snapshot; zero open tails were found locally. Idle after a turn and a terminated process are indistinguishable from the recording alone. Existing `gev::ended` never matches Codex, so `Lifecycle::Ended` is unreachable for Codex; `Disconnected` comes only from read errors/replacement or a shell exit. Turn states already exist in the recorded model, so no new lifecycle state is strictly needed for idle/completed/interrupted; only a session-terminal signal (managed process exit, app-server `thread/closed`/`status`, or explicit user action) and shell-optional observation are needed.

### 4. Metadata

- **Native ID:** recorded — `session_meta.session_id` (plus `id` thread UUID). Existing `SessionSummary.native_id` uses `session_id`, which collides between parent and child rollouts; thread id/file is the unique key.
- **Conversation title:** not recorded in the rollout. Codex keeps titles in external metadata (`~/.codex/session_index.jsonl` `thread_name`, 96 entries matching named threads; `state_5.sqlite` `threads.name`/`title`, 105 rows). That is authoritative Codex data but a separate source (the SQLite DB needs a new dependency; both need new watching/read logic). Inside the recording it is unavailable.
- **Working directory:** recorded — `session_meta.cwd`, also `turn_context.cwd` per turn. `runtime_workspace_roots` mirrored cwd in all local files but is not guaranteed to be the Git root.
- **Repository/branch/HEAD:** `session_meta.git` carries `branch`, `commit_hash` and sometimes `repository_url` (75/93 files have `git`; `repository_url` in 37/93; missing in all 0.177.1 files and some others). No repo root or name is recorded. Existing `Repository` requires `root` and `name` and has no URL field, so a full mapping needs a model change or inference (inference is not acceptable). `git` is captured at session creation; resumed rollouts do not rewrite `session_meta`, so it can be stale.
- **Lifecycle:** not recorded; gevh's lifecycle is transport-level. Turn-level status is recorded. `Unavailable` must be used where the rollout has no value.

### 5. Smallest viable L5 sequence

1. **Shell-independent Codex discovery and following** — reuse `live::Reader`, `Ingestor("codex")`, the shared model/projections, concurrent monitoring, picker/history and automatic Session tabs. New work: resolve `CODEX_HOME`/sessions root, scan `YYYY/MM/DD/rollout-*.jsonl` recursively, skip empty/`.zst`, baseline existing paths as history, register new paths and follow growth on known paths, allow a live record without a `ShellId`, and define Codex lifecycle (Following while readable; Disconnected on read error/replacement; no Ended without external evidence). Unreliable/unavailable: terminal association, cwd/timestamp/newest heuristics, session-end markers, durable birth time.
2. **Codex metadata decoding** — reuse `SessionMetadata`, `SessionTitle`, `SessionRepository` state semantics and the summary presentation. New work: decode `session_meta.cwd` and `git.branch`/`commit_hash` (and `repository_url` only if the shared model gains a field); keep missing values `Unavailable`; keep title unavailable unless a separate index source is added. Deferred: title from `session_index.jsonl`/state DB/app-server notifications, Git refresh, thread-id vs session-id identity cleanup.
3. **Deferred — terminal/process or app-server association** — process-tree plus open-file handle inspection is platform-specific new work and still fails for daemon/remote sessions; per-launch `CODEX_HOME` changes config/auth/state; an app-server client (`thread/started`, `thread/status/changed`, `turn/started`, `turn/completed`, `item/*`, `thread/closed`) would give reliable live lifecycle but is a larger new protocol integration.

**Verification:** inspected all 93 local `.jsonl` rollouts plus 12 `.zst`; ran `inspect codex` across all 93 (0 failures) and read structural diagnostics/gaps; `cargo test --lib session::tests` passed 29 tests, 0 failed. Task record archived before final report; no commits, pushes or production changes.

**Left over:** did not launch Codex, so process-start-to-recording timing, writer-lock rejection during concurrent resume, and live partial-write behaviour were not exercised; title/index liveness and compression-while-monitored behaviour are unverified; app-server protocol is marked experimental. The repository has a pre-existing untracked task record left untouched.

---

## Task record

- **Agent:** coder-s
- **Started:** 2026-12-17 13:05 +0800 (approximate from session activity; exact first-command timestamp not captured)
- **Completed:** 2026-12-17 13:27 +0800

### Original prompt (verbatim)

[Note: model was just switched from DeepSeek-V4.1-Flash-1214 to DeepSeek-V4.1-Flash-1214 via deepseek. Adjust your self-identification accordingly.]

# L5.0 — Live Codex Monitoring Investigation

Repository: gevh

Branch: `l4-2a-concurrent-monitoring`

Baseline: `1878f51`

Follow AGENTS.md.

Investigation only. No implementation changes.

## Objective

Determine the smallest reliable approach to discovering and monitoring live Codex sessions using gevh's existing session infrastructure.

Consult the relevant portions of the previous multi-harness audit:

`tasks/archive/2026-12-16-d3-archived-docs/MULTI-HARNESS-AUDIT.md`

Do not repeat the offline Codex parser or general workspace architecture investigations.

## 1. Recording discovery

Inspect the locally installed Codex version and representative actual recordings.

Determine:

- Default recording location and supported location overrides.
- When a recording is created relative to process startup and first inference.
- How native session identity is represented.
- Recording behavior during execution, interruption, exit and resume.
- How to distinguish newly active recordings from existing historical recordings.
- Whether multiple Codex instances can append to the same recording.

## 2. Terminal association

Determine whether a Codex recording can be reliably associated with the terminal instance that launched it.

Investigate available process, environment, recording and launch metadata.

Distinguish:

- Codex launched normally inside a gevh terminal.
- Multiple concurrent Codex instances.
- Codex launched outside gevh.
- Resumed Codex sessions.

Do not assume that matching working directories, timestamps or the newest recording establishes identity.

If reliable terminal association is unavailable, report that explicitly. Evaluate whether independent session monitoring remains feasible without it.

## 3. Live ingestion and lifecycle

Assess the existing Codex adapter against incremental records from actual recordings.

Identify:

- Whether the current Ingestor can handle live Codex append behavior unchanged.
- Partial writes, delayed records and correlation issues.
- Reliable evidence of process or session completion, if any.
- How to distinguish an idle conversation, completed turn, interrupted request and terminated session.
- Whether additional lifecycle states or adapter changes are genuinely necessary.

## 4. Metadata

Identify which existing SessionSummary fields Codex can populate from authoritative recorded information:

- Native ID.
- Conversation title.
- Working directory.
- Repository, branch and HEAD.
- Lifecycle.

Distinguish recorded metadata from inferred information. Do not invent missing values.

## 5. Report

Recommend the smallest viable L5 implementation sequence.

For each proposed change, distinguish:

- Existing infrastructure that can be reused.
- Necessary new implementation.
- Unreliable or unavailable evidence.
- Deferred capabilities.

Use existing local recordings and bounded inspections. Do not run expensive agent tasks, install dependencies or modify the Codex configuration.

Do not include private conversation contents or credentials in the report.

No production changes, permanent documentation changes, commits or pushes.

Stop after reporting.

### Requirements checklist

- [x] Inspect installed Codex version and representative recordings
- [x] Recording location, overrides, creation timing, identity, interruption/exit/resume, new-vs-historical, concurrent appenders
- [x] Terminal association feasibility and independent monitoring evaluation
- [x] Live ingestion assessment (Ingestor, partial writes, delayed/correlation, completion evidence, lifecycle states)
- [x] SessionSummary metadata mapping with recorded vs inferred distinction
- [x] Smallest viable L5 sequence with reuse/new/unreliable/deferred separation
- [x] Bounded local inspection only; no dependencies, config changes, commits or pushes
