# L4.3c.2 — Repository Metadata Consumption and Presentation

- Agent: Coder S
- Started: 2026-12-17T02:13:08+08:00
- Completed: 2026-12-17T02:31:17+08:00
- Repository: gevh
- Branch: `l4-2a-concurrent-monitoring`
- Baseline: `c344628`
- Producer: gev `cli-daemon-g1` @ `d7810a9`

## Report

- Outcome: done — implemented, locally verified and committed on
  `l4-2a-concurrent-monitoring`. Not pushed.
- What changed:
  - Shared metadata (`src/session/model.rs`): `SessionMetadata.repository:
    SessionRepository` with three states — `Unavailable` (legacy omission),
    `Cleared` (explicit null: unavailable metadata or left repository) and
    `Present(Repository)`. `Repository` carries `working_dir: Option<String>`,
    `root`, `name`, `branch: Option<String>`, `detached`, `head:
    Option<String>` (full id) and `RepositoryFileStatus { state, staged,
    unstaged, index: Option<char>, worktree: Option<char> }`.
    `RepositoryFileState` covers clean/modified/staged/staged_modified/
    untracked/ignored/unavailable with producer recording names and labels.
    `short_head()` takes the first 7 characters; `branch_label()` is the
    branch, else `detached` or `unknown`. `short_session_id()` now takes the
    last eight Unicode scalar values prefixed with `…` when longer than
    eight; shorter IDs are unchanged.
  - Recording ingestion (`src/session/gev.rs`): `session_start.repository`
    (object or explicit null) and the additive `repository_update` event
    (`repository` object or explicit null) are reduced into shared metadata.
    Missing fields on old recordings leave `Unavailable`; explicit null maps
    to `Cleared`. Objects require string `root`/`name` (otherwise ignored);
    optional fields and `file_status` decode tolerantly with `Unavailable`
    defaults. Updates pass existing `session_id` identity validation, create
    no records/observations/activities/contexts/rounds, and reach incremental
    ingestion, offline import and playback/seek through the shared `Ingestor`.
  - Enumeration (`src/app/workspace.rs`): `SessionSummary` gains
    `repository: SessionRepository` with full paths (`working_dir`, `root`),
    branch, full `head` and recorded `file_status` plus availability
    (`is_available()` / `repository()`). Built from in-memory snapshot
    metadata via `SessionRecord::repository()`; existing fields, active/history
    filtering and records without open views are preserved; no snapshot
    loading/cloning/serialization, storage, Git query or IPC is added.
  - Presentation (`src/app.rs`, `src/ui.rs`, `src/app/persist.rs`,
    `src/app/input_key.rs`): a dedicated muted row sits directly above the
    bottom status area showing the recorded snapshot as
    `name · branch-or-detached · short-head-or-no-commit · status` (e.g.
    `gev · cli-daemon-g1 · d7810a9 · Clean`; labels Clean, Modified, Staged,
    Staged+Modified, Untracked, Ignored, Status unavailable; detached marker
    `detached`; missing head shows `no commit`). It resolves the inspected
    Session view (`App::inspected_view`/`inspected_record`: focused pane's
    active Session tab, else its default Session tab, else focused Session
    view, else workspace default), and for recorded sessions follows the
    playback snapshot so seeking updates it. Hidden when the inspected view
    has no available repository metadata. New appearance setting
    `repository` (`App::show_repository_bar`, default true; appearance.conf
    key `repository`), exposed as Display settings row `5 Repository bar`
    (key `5`); hiding or unavailable metadata reclaims the row. The row is
    part of `App::chrome()` so cached pane geometry invalidates when it
    appears, disappears or changes with view/seek. Narrow widths truncate
    only the rendered row via the existing helper; full metadata stays in
    the snapshot. The row only ever displays recorded values and never
    queries/refreshes Git, so it does not claim current on-disk state.
- How: shared three-state repository metadata populated by the gev adapter,
  surfaced through `SessionRecord::repository()`, the enumeration summary and
  a dedicated render row whose visibility participates in chrome geometry;
  persistence rides the existing appearance.conf save/restore path.
- Verification:
  - `cargo test --all-targets`: 401 lib tests passed (11 ignored), 4 main
    tests passed, integration `duration_terminal` passed; 0 failed.
  - `cargo clippy --all-targets -- -D warnings`: clean.
  - `cargo fmt -- --check`: clean.
  - Focused tests cover initial metadata, updates, explicit clearing, legacy
    omission vs null, foreign-session rejection, title/repository independence,
    no activity/record/round change, incremental-vs-offline equivalence,
    playback and bidirectional seeking across repository changes, concurrent
    sessions with different repositories, pane focus and same-pane Session-tab
    switching, settings visibility/persistence/row reclamation, recorded
    playback bar updates on seek, detached HEAD, missing commit, all file
    status labels, narrow-width rendering with full metadata retained, updated
    native ID abbreviation, and enumeration metadata/availability without views.
- Left over: nothing failed or unverified. Design decisions: explicit null is
  `Cleared` and distinct from legacy `Unavailable`; repository objects without
  non-empty `root`/`name` are ignored; short HEAD is the first 7 characters
  with no ellipsis; status/branch/head labels mirror the gev producer bar
  (`Staged+Modified`, `detached`, `no commit`, `Status unavailable`). The row
  has its own visibility setting and stays shown when the bottom bar is hidden.
  Recorded status is intentionally never refreshed from disk.
- Files touched: `src/session/model.rs`, `src/session/gev.rs`,
  `src/session/tests.rs`, `src/session/playback/tests.rs`,
  `src/app/workspace.rs`, `src/app/repository_metadata_tests.rs`,
  `src/app/session_metadata_tests.rs`, `src/app.rs`, `src/app/input_key.rs`,
  `src/app/persist.rs`, `src/ui.rs`, this task record.

## Objective

Complete L4.3 by consuming authoritative repository metadata from gev recordings, presenting it in gevh and extending the lightweight session enumeration interface.

## 1. Recording contract

The gev producer supplies:

- Existing event envelope: `ts`, `session_id`, `kind`.
- `session_start.repository`: object or explicit null. Older recordings may omit it.
- `repository_update`: an additive event carrying `repository` as an object or explicit null.
- Null represents unavailable metadata or leaving a repository.

Repository object fields:

- `working_dir`: string or null.
- `root`: repository root.
- `name`: repository directory name.
- `branch`: string or null.
- `detached`: boolean.
- `head`: full commit ID or null.
- `file_status`: object containing `state`, `staged`, `unstaged`, `index`, `worktree`.

File status states include clean, modified, staged, staged_modified, untracked, ignored and unavailable.

Process repository metadata through the existing shared ingestion mechanism for incremental ingestion, offline import and recorded playback.

Preserve legacy omission versus explicit unavailability.

Repository updates must not create Execution bricks, Context entries or model rounds.

Preserve title metadata, native identity validation and existing session lifecycle semantics.

Do not query Git from gevh to reconstruct recorded repository information.

## 2. Repository bar

Add a dedicated compact repository information row adjacent to the existing bottom status area.

Display:

- Repository directory name.
- Branch or detached HEAD.
- Abbreviated commit ID.
- Recorded opened-file Git status.

Example:

`gev · cli-daemon-g1 · d7810a9 · Clean`

Follow the inspected Session view, not the most recently registered session.

For recorded playback and seeking, display metadata corresponding to the installed playback snapshot.

Do not display a repository bar for sessions without available repository metadata.

Add a persistent Show/Hide setting using the existing appearance settings mechanism. Default to shown when metadata is available. Reclaim the row when hidden.

Preserve existing status controls, compact tab labels, pane layouts and session title presentation.

Handle narrow widths gracefully. Retain complete metadata internally.

Do not imply that recorded file status represents the repository's current state on disk.

## 3. Session ID abbreviation

Match the updated gev convention:

- Last eight Unicode scalar values.
- Prefix with `…` when longer than eight characters.
- Shorter IDs remain unchanged.

Presentation only. Preserve full native IDs and workspace SessionIds.

## 4. Lightweight enumeration

Extend the existing `Workspace::session_summaries()` interface with repository metadata and its availability.

Include full paths, branch, full HEAD and recorded file status.

Preserve existing session summary fields, active/history filtering and inclusion of sessions without open views.

Do not load, clone or serialize full conversation snapshots. Do not introduce additional storage, Git queries or IPC.

## 5. Verification

Add focused tests covering:

- Initial repository metadata, updates and explicit clearing.
- Legacy recordings without repository metadata.
- Foreign-session metadata rejection.
- Independence of title and repository updates.
- Metadata events not altering activity or round counts.
- Playback and seeking across repository changes.
- Concurrent sessions belonging to different repositories.
- Session switching and correct repository bar targeting.
- Visibility setting, persistence and layout reclamation.
- Detached HEAD, missing commit and narrow-width rendering.
- Updated native ID abbreviation.
- Lightweight enumeration with repository metadata.

Run relevant regression tests.

Report the representation, enumeration changes, setting name, presentation behavior and any remaining limitations.

## Constraints

Only update the task record by default.

Do not modify AGENTS.md, MAP.md, PLAN.md, README.md or other documentation.

No changes to gev, native agent tools, workspace persistence, IPC or live Codex integration.

Commit locally according to AGENTS.md. Do not push.

Stop after reporting.

## Requirements checklist

- [x] Recording representation and gev ingestion (legacy omission vs explicit null; updates; isolation; playback/seek).
- [x] Repository bar presentation (inspected view targeting, playback snapshot, visibility setting, narrow widths).
- [x] Session ID abbreviation updated to last eight Unicode scalar values.
- [x] Lightweight enumeration extended with repository metadata.
- [x] Focused tests and regressions.
- [x] Report.
