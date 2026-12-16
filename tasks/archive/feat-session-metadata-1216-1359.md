# L4.3b.2 — Session Metadata Consumption

- Agent: Coder S
- Started: 2026-12-16T13:59:34+08:00
- Completed: 2026-12-16T14:31:30+08:00
- Repository: gevh
- Branch: `l4-2a-concurrent-monitoring`
- Baseline: `3bed66b`
- Producer implementation: gev `cli-daemon-g1` @ `1a76c77`

## Report

- Outcome: done — implemented, locally verified and committed on
  `l4-2a-concurrent-monitoring`. Not pushed.
- What changed:
  - Shared metadata: `src/session/model.rs` adds `SessionTitle`
    (`Unavailable` / `Cleared` / `Established(String)`) with
    `text()` and `is_available()`, `SessionMetadata { title }` on
    every `Session`, and `short_session_id()` matching gev's
    first-8-Unicode-scalar-values + `…` convention.
  - Recording ingestion: `src/session/gev.rs` reads
    `session_start.title` (present string/null only) and the additive
    `metadata_update` event (`title` string or explicit null). Missing
    title fields leave legacy recordings `Unavailable`; explicit null
    (or empty string) becomes `Cleared`; strings become `Established`.
    Metadata events pass the existing `session_id` identity validation,
    never push observations/turns, and create no activities, contexts,
    rounds or diagnostics. The shared `Ingestor` path covers incremental
    ingestion, offline import and playback/seek replay.
  - Enumeration: `src/app/workspace.rs` adds
    `Workspace::session_summaries() -> Vec<SessionSummary>` with
    read-only fields `id`, `native_id` (full, when available),
    `harness`, `title` (`SessionTitle` states availability),
    `lifecycle`, `recording: Option<PathBuf>` and `demo`. It filters
    with the existing active/history semantics (plus the demo record
    flagged `demo`), includes records without open views, and reads
    only in-memory records. `Playback::path()` exposes the loaded
    recording path; static snapshot source paths are derived without
    filesystem access.
  - Presentation: `src/ui.rs` appends the picker title (falling back
    to neutral `Untitled`) to `Sessions`/`History` rows, and adds the
    abbreviated native ID + current title to the existing bottom
    status area for the focused/inspected Session view (live and
    imported). Metadata is truncated only at render time via the
    existing width helper; the full native ID and title stay in the
    snapshot. Tab labels such as `gev1` are unchanged.
- How: shared model metadata populated by the gev adapter, surfaced
  through `SessionRecord::title()`/`native_id()`/`recording_path()` and
  the existing picker entries; no new row, dependency, IPC, database or
  persistence layer. Presentation uses a `fit_status` helper that
  shrinks only the metadata segment when the bottom bar is narrow.
- Verification:
  - `cargo test --all-targets`: 389 lib tests passed (11 ignored),
    4 main tests passed, integration `duration_terminal` passed; 0 failed.
  - `cargo clippy --all-targets -- -D warnings`: clean.
  - `cargo fmt -- --check`: clean.
  - New tests cover initial title/establishment/clearing/regeneration,
    legacy unavailable titles, foreign metadata rejection, metadata
    activity/record/round isolation, incremental-vs-offline equivalence,
    playback and bidirectional seek across title boundaries, concurrent
    sessions, pane and same-pane Session-tab switching in the bottom
    status, picker titles and fallback, workspace enumeration of active,
    detached/retained, recorded, demo and empty-completed records, and
    native ID abbreviation plus narrow-width rendering.
- Left over: nothing failed or unverified. Design decisions: title
  states are a three-state enum so legacy omission and explicit clearing
  remain distinct; empty title strings normalize to `Cleared` like the
  producer; the enumeration includes demo records only with `demo=true`
  and preserves the existing exclusion of empty completed runtime
  sessions from history.
- Files touched: `src/session/model.rs`, `src/session/gev.rs`,
  `src/session/playback.rs`, `src/session/tests.rs`,
  `src/session/playback/tests.rs`, `src/app/workspace.rs`,
  `src/app/session_metadata_tests.rs`, `src/app.rs`, `src/ui.rs`, this
  task record.

## Objective

Consume authoritative session metadata from gev recordings, display it in the workspace and establish a lightweight session enumeration interface for future native agent integration.

## 1. Recording metadata

Extend the gev recording adapter and shared session metadata representation.

Producer contract:

- Every event envelope carries `ts`, `session_id` and `kind`.
- `session_id` is the authoritative native runtime identity.
- `session_start` includes `title`, a string or null.
- Older recordings may omit `title`.
- `metadata_update` carries `title` as a string or explicit null.
- Title establishment and regeneration precede the corresponding `turn_start`.
- Reset clears the title without changing native session identity.

Process metadata updates during both incremental ingestion and offline import.

Distinguish an unavailable title in a legacy recording from an explicitly cleared title. Do not independently generate titles for gev sessions.

Preserve existing identity validation, correlation, stable activity IDs and lifecycle behavior.

Metadata events must not create Execution bricks, Context entries or model rounds.

Preserve correct metadata during recorded playback and seeking, including seeking across title establishment and reset boundaries.

## 2. Session presentation

Keep existing compact tab labels such as `gev1`, `gev2` and `codex3`.

Display the selected Session view's native ID and current conversation title in the existing bottom status area.

Match gev's native ID abbreviation: first eight Unicode scalar values followed by `…` when longer than eight.

Retain the complete native ID and title internally. Truncate only for rendering.

Show the current title in the existing Sessions and History pickers where space permits.

Metadata must follow the inspected session, not the latest registered session or default inspection target.

Preserve existing status controls, layout, independent Session views and Detail behavior. Do not add another status row.

For missing titles, use a neutral presentation fallback without treating it as authoritative metadata.

## 3. Lightweight session enumeration

Provide a small read-only Workspace interface returning session metadata without loading, cloning or serializing complete conversation snapshots.

Include:

- Workspace SessionId.
- Full native session ID, when available.
- Harness.
- Current title and its availability.
- Lifecycle.
- Recording source/path, when available.

Include active and retained sessions, including those without open views. Preserve existing history-filtering semantics and distinguish demo records from real sessions.

Read from existing in-memory session resources. Do not rescan recording files for each enumeration.

Keep this interface suitable for future agent tools, but do not implement those tools now.

Do not introduce IPC, a database or a separate metadata persistence layer.

## 4. Compatibility and verification

Add focused tests covering:

- Initial title, establishment, clearing and regeneration.
- Incremental ingestion and offline import consistency.
- Legacy recordings without title metadata.
- Foreign-session metadata rejection under existing identity rules.
- Metadata events not altering activity or round counts.
- Playback and seeking across metadata changes.
- Concurrent sessions with independent titles.
- Correct metadata when switching Session views.
- Lightweight enumeration of active, detached and retained sessions.
- Native ID abbreviation and narrow-width presentation.

Run relevant regression tests. Preserve existing Codex import behavior.

Report the metadata representation, enumeration interface, rendering behavior and verification results.

## Constraints

Only update the task record. Do not modify MAP.md, PLAN.md, README.md or other documentation.

No changes to gev, Git metadata, live Codex integration, title editing, workspace persistence, IPC or native agent tools.

Commit locally according to AGENTS.md. Do not push.

## Requirements checklist

- [x] Recording metadata representation and gev ingestion.
- [x] Metadata presentation in bottom status and pickers.
- [x] Lightweight Workspace enumeration.
- [x] Focused tests and regressions.
- [x] Report.
