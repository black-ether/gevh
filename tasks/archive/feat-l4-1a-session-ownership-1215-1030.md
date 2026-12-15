# feat/l4-1a — Session ownership: SessionRecord and Workspace

- Agent: Coder S
- Started: 2026-12-15T10:29:49+08:00
- Completed: 2026-12-15T11:29:52+08:00

Baseline: `main @ 5bb511a` (L4.0 and R1 accepted). Development branch:
`l4-1a-session-ownership`.

## Report

- Outcome: done, awaiting evaluation. L4.1a implemented and verified; no later L4.1
  milestone started.
- What changed: session ownership moved off `App` into `SessionRecord` under a
  registry-ready `Workspace` (`src/app/workspace.rs`); one `SessionSource` enum covers
  live, static, recorded and demo sessions; `SessionId` is a new never-reused identity;
  `App` keeps delegating accessors only.
- How: four code checkpoints plus docs, each gated on fmt, compile, targeted tests,
  caller audits and eight byte-identical `bench --dump` configurations; final full suite,
  clippy and release build.
- Left over: no retention of finished recordings, no session-qualified Detail targets,
  no view binding, no terminal parking (all deliberately out of L4.1a); `SessionId` is
  not persisted; details in the report at the end of this file.

## Original prompt (verbatim)

Repository: gevh

Accepted baseline: main @ 5bb511a

L4.0 and R1 are complete and accepted.
Read:
- PLAN.md and MAP.md.
- docs/R1-RESPONSIBILITY-MAP.md.
- Ether's L4.1 design report. "C:\Users\ncode\scripts\reference\Ether.md"
- Hana's L4.1 design report. "C:\Users\ncode\scripts\reference\Hana.md"
- Relevant L4.0 acceptance records.
The two design reports are reference material, not independent implementation assignments. Where they conflict, follow this task.

Capture the current verification baseline, test inventory, binary sizes and eight established benchmark dumps.

Create a dedicated L4.1 development branch.
Establish a first-class session resource that exists independently of its presentation.

Move session-specific state currently scattered across App into a dedicated SessionRecord, owned by a registry-ready Workspace.

Retain single-session operation and existing observable behavior.
Use concrete Rust structures approximately following this ownership model:
```
App
 ├── Workspace
 │    └── Sessions
 │         └── SessionRecord
 │              ├── SessionId
 │              ├── Source
 │              ├── Session data / snapshot
 │              ├── Projection
 │              └── Lifecycle
 │
 └── Existing presentation state
```
The exact field arrangement should follow actual source dependencies.
Introduce a distinct SessionId type.
- Monotonically allocated.
- Never reused during the workspace lifetime.
- Independent of ShellId, SessionViewId, PaneId, recording path and native harness identity.
- Not persisted across application restarts.
Prefer Ether's enum-based representation over several independently optional source fields.

Distinguish the existing source types:
- Live recording.
- Static imported session.
- Recorded playback.
- Synthetic demo.
The representation must prevent incompatible source combinations where practical.

Correct the omission in Ether's sketch: a live session's installed snapshot must remain owned and accessible after its reader finishes, disconnects or is dropped.

Do not add a Native variant or runtime abstraction yet.
Move the applicable state into SessionRecord:
- Recording reader and binding lifecycle.
- Installed snapshot.
- Playback engine and recording clock.
- Execution and Context projections.
- Live activity target.
- Session-specific status and metadata.
- Demo session data and simulation clock.
Distinguish actual playback state from window-local playback gestures and rendering deadlines.

The demo must participate in the same ownership model rather than remain an unrelated global session.
Introduce a concrete Workspace owner containing a registry-ready session collection.

Prefer the existing BTreeMap pattern used for shell identities.

L4.1a continues operating with one current session. Do not enable retention of multiple recordings or concurrent ingestion.

A temporary current-session accessor is acceptable for preserving existing callers. It must delegate to the new owner rather than maintain duplicate state.

Do not mirror old and new ownership structures.
Preserve:
- Existing Reader, Ingestor and Playback implementations.
- Existing semantic, Execution and Context projection algorithms.
- Existing session discovery behavior.
- Existing recording replacement and reset rules.
- Existing SessionView independence.
- Existing Detail Follow, Live and Pin behavior.
- Existing public APIs and CLI behavior.
- Existing terminal and layout lifecycle.
Update constructors, snapshot accessors, playback operations, projection construction and managed-session operations to use the new session owner.

Where possible, move existing implementation rather than rewrite it.

Do not add explicit session binding to SessionView in this round. That belongs to L4.1b.
Do not implement:
- Session-qualified Detail targets.
- Concurrent session ingestion.
- Retained sequential session history.
- Session picker or automatic session tabs.
- Explicit TabStrip or TabId.
- WindowState extraction.
- Terminal detachment, parking or recovery.
- Discovery policy redesign.
- Background workspace server or IPC.
- Multi-window support.
- Native gev runtime integration.
- New visualization modes.
Do not undertake unrelated cleanup or emulator changes.
Commit coherent steps independently:
1. Capture baseline and establish SessionId and registry structures.
2. Relocate source, snapshot, demo and playback ownership.
3. Relocate projection and lifecycle ownership.
4. Migrate remaining callers and remove superseded App fields.
5. Integrated verification and documentation.
These are checkpoints within L4.1a, not separate feature assignments.

Adapt the extraction order if the actual Rust dependencies require it. Document any material deviation.
For intermediate checkpoints:
- Formatting and compilation.
- Relevant targeted regression tests.
- Ownership and caller audits.
Run the complete verification suite at the final checkpoint:
```
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
cargo build --release
```
Compare all eight established benchmark dump configurations against the baseline.

Add focused ownership tests proving:
- Each existing construction path creates a valid session record.
- SessionId is independent of terminal and view identities.
- The installed live snapshot survives reader teardown.
- Multiple existing Session views still share one session projection.
- Closing all Session views does not destroy the session record or stop monitoring.
- No duplicate authoritative snapshot, reader, playback engine or projection is introduced.
- Existing single-session operation remains enforced.
Preserve existing behavioral test expectations. If an expectation must change, report the reason rather than silently rewriting it.

Record known intermittent PTY failures separately. At most one targeted rerun for a known flake; do not begin another unrelated investigation or repeated full-suite verification loop.
L4.1a is complete when:
- SessionRecord is the authoritative owner of session resources.
- Workspace owns the session record through a registry-ready collection.
- All existing source types operate through the new ownership model.
- Session data remains independent of presentation lifetime.
- Existing behavior and rendering are preserved.
- No duplicate legacy state remains on App.
- No subsequent L4.1 milestone has been started.
Produce a task record containing:
- Before/after ownership map.
- Actual Rust structures and their responsibilities.
- Fields removed from App and their new locations.
- API and caller migrations.
- Verification evidence.
- Binary size and source footprint changes.
- Remaining global single-session assumptions.
- Any deviations, limitations or unresolved ownership questions.
Update MAP.md and PLAN.md.

Commit and push the development branch.

Stop at awaiting evaluation.

Do not merge into main or begin L4.1b.

## Checklist

- [x] Baseline captured: full suite, test inventory, binary sizes, eight `bench --dump` outputs.
  - Where: `tasks/l4-1a-baseline/`.
  - Evidence: 272 lib + 4 main + 1 integration passed; 282-name inventory; sizes in the report; eight hashed dumps.
- [x] `SessionId` type: monotonic, never reused, independent of other identities, not persisted.
  - Where: `SessionRecord`/`Sessions` in `src/app/workspace.rs`; `session_ids_are_monotonic_and_never_reused`, `session_identity_is_independent_of_view_and_shell_identity`.
- [x] `SessionRecord` owns source (Live/Static/Recorded/Demo as one enum), installed snapshot, projection, lifecycle/status.
  - Where: `SessionSource`, `Projection`, `LiveBinding`/`Lifecycle` in `src/app/workspace.rs`.
  - Evidence: `every_construction_path_creates_one_valid_record`; managed tests still cover status and lifecycle transitions.
- [x] Live installed snapshot survives reader finish/disconnect/drop.
  - Where: `LiveBinding.installed` (record-owned).
  - Evidence: `the_installed_live_snapshot_survives_reader_teardown`.
- [x] `Workspace` owns the session record through a `BTreeMap` registry; one current session.
  - Where: `Workspace`/`Sessions`; `registering_a_second_recording_keeps_one_current_session`.
- [x] Playback engine and recording clock owned by the record; window-local gestures/deadlines stay on `App`.
  - Where: `RecordedSession.playback`; `App.timeline_drag`/`playback_frame` untouched.
  - Evidence: playback suite (16 + 2 ignored) unchanged and green.
- [x] Demo session data and simulation clock owned by the record.
  - Where: `DemoSession`; `demo_clock`/`seek_demo`/`advance_demo_clock`.
  - Evidence: demo, question and bench paths pass; single-pane dumps identical.
- [x] Projection and live target owned by the record; views share it.
  - Where: `SessionRecord::reproject`, `Projection`; `every_view_of_the_session_reads_one_projection`.
- [x] No duplicate legacy session state on `App`.
  - Where: field table above; `the_record_is_the_only_owner_of_session_resources`; grep audit in checkpoint 4.
- [x] Existing behaviour preserved (suite, dumps, clippy, fmt, release build).
  - Evidence: final gate below; eight dumps byte-identical at every checkpoint.
- [x] Seven focused ownership tests added (nine in total).
  - Where: `src/app/workspace_tests.rs`.
- [x] MAP.md, PLAN.md and this record updated.
  - Where: `MAP.md` (app map, session-ownership contract, footprint), `PLAN.md` (L4.1a), `docs/R1-RESPONSIBILITY-MAP.md` (outcome note).
- [x] Branch committed and pushed; awaiting evaluation.
  - Evidence: commits below; `origin/l4-1a-session-ownership`; `main` untouched.

## Log

### Checkpoint 1 — baseline, `SessionId`, registry and passive source ownership

Baseline at `5bb511a` (before any edit): `cargo test --all-targets` 272 lib passed /
0 failed / 10 ignored, `main` 4, `duration_terminal` 1; 282-name lib inventory in
`tasks/l4-1a-baseline/test-inventory.txt`; clippy and fmt clean; `cargo build --release`
`gevh.exe` 2,609,664, `bench.exe` 1,565,184, `inspect.exe` 501,248; eight `bench --dump`
outputs stored with their hashes in `tasks/l4-1a-baseline/`.

Deviation in extraction order (documented as required): the registry types cannot exist
unused without `dead_code` failures under `cargo clippy --all-targets -D warnings`, so
this checkpoint introduces `src/app/workspace.rs` *and* the records the three passive
construction paths already need. `App` loses `session`, `imported`, `playback`,
`clock_ms`, `arrived`, `session_started` and `latest_question`; `SessionRecord` owns
`SessionSource::{Demo, Static, Recorded}`, the installed snapshot and the playback engine.
Projection ownership stays on `App` for checkpoint 2, and `managed`/reader ownership stays
on `App` for checkpoint 3, as the assignment splits them.

One semantic wrinkle found by an existing test: `App::install_snapshot` on a demo workspace
must replace the demo with a static import (`ui::tests::imported_intervals_include_the_dot_and_keep_open_tails`),
which is what the old `imported` field did implicitly. It now installs a static record.

Gate: `cargo test --all-targets` 275 passed / 0 failed / 10 ignored (272 preserved + 3 new
ownership tests), clippy `-D warnings` and `cargo fmt -- --check` clean, eight `bench --dump`
configurations byte-identical to the baseline. Sizes after: `gevh.exe` 2,638,336
(+28,672), `bench.exe` 1,584,640 (+19,456), `inspect.exe` 501,760 (+512).

### Checkpoint 2 — projection ownership

`SessionRecord.projection` now owns `wall_ids`, `wall_groups`, the Context index and the
Live target; `SessionRecord::reproject` is the moved `sync_wall` construction, and it
returns whether Context dot lengths changed. `slot_id` and `slot_in_wall` moved onto the
record; `App` keeps delegating wrappers for call sites and tests. `sync_wall` now only
anchors views, asks the record to rebuild once, and reindexes every view from that one
projection. `App` deleted `wall_ids`, `wall_groups`, `context`, `live_id` and gained
`wall_ids()`, `wall_groups()`, `context()`, `live_id()` accessors.

Gate: 277 tests passed / 0 failed / 10 ignored (two new ownership tests: one projection
shared by every view, and the record surviving every view closing), clippy and fmt clean,
eight dumps byte-identical. Sizes: `gevh.exe` 2,650,624, `bench.exe` 1,592,832,
`inspect.exe` 501,760.

### Checkpoint 3 — live binding, reader and lifecycle ownership

`SessionSource::Live(LiveBinding)` now owns the reader, the binding state machine, the
status text, the elapsed counter, the native session id, the recording path, the shell
association and the installed snapshot. `managed::Binding`/`State` are gone; the old
`State` values survive as `workspace::Lifecycle`. `LiveBinding::poll` is the moved
`poll_managed` body and reports `{changed, installed}` so `App` knows when to rebuild the
projection. `launch_gev` turns the record's source into a waiting live binding (keeping
its snapshot); `register` installs a fresh live record with an empty installed snapshot;
`App` deleted `managed` and reads `live()` through the record. The old `managed` status
text, discovery gates and replacement resets are unchanged.

Gate: 281 tests passed / 0 failed / 10 ignored (four further ownership tests: snapshot
survives reader teardown, monitoring continues with no views, one record owns
snapshot/playback/projection, a second recording keeps one current session), clippy and
fmt clean, eight dumps byte-identical. Sizes: `gevh.exe` 2,658,304, `bench.exe` 1,588,736,
`inspect.exe` 495,104.

### Checkpoint 4 — callers, audit and ownership tests

Caller audit after the three ownership moves: `App` has no field of type `Session`,
`Playback`, `Reader` or `Binding`; the only session-data accessors delegate to the
current record. `wall_ids`, `wall_groups`, `context`, `live_id`, `imported`, `playback`,
`managed`, `session`, `clock_ms`, `arrived`, `session_started` and `latest_question` do
not exist on `App` any more. The retained shims are `snapshot()`, `installed_snapshot()`,
`demo()`, `playback()`, `live()`, the four projection accessors and the two slot lookups;
each forwards, none stores a copy. `SessionView` gained no session field (that is L4.1b).

Operator visibility change (reported, not silent): the public `App` fields `session`,
`clock_ms` and `arrived` are gone. The in-repo bench was their only consumer and now uses
`seek_demo`, `advance_demo_clock`, `demo_clock` and `demo_arrived`; the CLI and every
other public method are unchanged. `insert_missing_shell` widened to `pub(super)` so the
identity test can allocate a shell id without spawning a child.

Nine ownership tests now live in `src/app/workspace_tests.rs`: construction paths, id
allocation and independence (views and shells), shared projection, record surviving view
closure (static and live), snapshot surviving reader teardown, monitoring with no views,
single owner of snapshot/playback/projection, and single-current-session replacement.

Gate: 281 tests passed / 0 failed / 10 ignored, clippy and fmt clean, eight dumps
byte-identical (checked again after the visibility change; no rendering path touched).

## Report

- Outcome: L4.1a implemented on `l4-1a-session-ownership`, awaiting evaluation.
- What changed: session ownership moved off `App` into `SessionRecord` under a
  registry-ready `Workspace`; one `SessionSource` enum covers live, static, recorded and
  demo sessions; `SessionId` is a new never-reused identity. `App` keeps delegating
  accessors only.
- How: four code checkpoints (registry + passive sources, projection, live reader and
  lifecycle, caller audit and ownership tests), each gated on formatting, compilation,
  targeted tests, caller audits and the eight dumps; then the full suite and docs.
- Left over: no retention of finished recordings (deliberate, next milestone); no
  session-qualified Detail targets, no view binding, no terminal parking; `SessionId` is
  not persisted, so nothing survives a relaunch; see "Remaining limitations".

## Before / after ownership map

| Concern | Before (`5bb511a`) | After |
|---|---|---|
| Session identity | none; implicit in `Binding.path`/`native_id` and the single `imported` slot | `SessionId` in a `BTreeMap` registry; monotonic, never reused, no conversion to other ids |
| Session collection | none | `Workspace.sessions: Sessions` (`BTreeMap`) plus `active`; one current record in L4.1a |
| Source selection | four independently optional/global fields: `managed`, `imported`, `playback`, `session` (demo) | one `SessionSource` enum: `Live`, `Static`, `Recorded`, `Demo` |
| Installed snapshot | `App.imported: Option<Session>`, overwritten by each registration | record-owned field per source; survives reader teardown |
| Live reader and binding | `App.managed: Option<managed::Binding>`, `managed::State` | `SessionSource::Live(LiveBinding)` with `Lifecycle` |
| Playback engine | `App.playback: Option<Playback>` | `SessionSource::Recorded(RecordedSession { playback, installed })` |
| Projection | `App.wall_ids`, `wall_groups`, `context`, `live_id` | `SessionRecord.projection: Projection`, rebuilt by `reproject` |
| Demo data and clock | `App.session`, `clock_ms`, `arrived`, `session_started`, `latest_question` | `SessionSource::Demo(DemoSession)` |
| Playback gestures and frame deadlines | `App.timeline_drag`, `playback_frame`, `reveal_rate`, `ascii_playback` | unchanged on `App` (window-local state, deliberately not session data) |
| Discovery throttle and error | `App.next_scan`, `discovery_error` | unchanged on `App` (not per-session in L4.1a) |
| Views, tabs, panes, Detail/Answer | presentation state on `App` | unchanged |

## Actual structures

`src/app/workspace.rs` (new, crate-private child module of `app`):

- `SessionId(u64)` — `Clone, Copy, Debug, Eq, Hash, Ord`; allocated only by
  `Sessions::allocate`, never reused. No accessor converts it to another identity; the
  test-only `value()` exists purely for assertions.
- `Workspace { sessions: Sessions, active: Option<SessionId> }` — the owner. `install`
  allocates an id, clears the registry and inserts the new record (single current
  session). `current`/`current_mut` resolve the active record and panic only if the
  workspace was constructed wrong.
- `Sessions { next: u64, records: BTreeMap<SessionId, SessionRecord> }` — the
  registry-ready collection, same shape and iteration order as `App.shells`.
- `SessionRecord { id, source, projection }` — one session. Owns `snapshot()`,
  `installed_snapshot()`, `install_snapshot()`, `projection()`, `reproject()`,
  `slot_id()`, `slot_in_wall()`, and the source-specific accessors.
- `SessionSource` — `Demo(DemoSession)`, `Static(StaticSession)`,
  `Recorded(RecordedSession)`, `Live(LiveBinding)`. One variant per record, so a demo
  with a reader or a static import with a playback engine cannot be constructed.
- `StaticSession { snapshot }`; `RecordedSession { playback, installed }` with
  `control`/`seek`/`advance` delegating to `Playback` (the engine's own code is
  untouched); `LiveBinding` with `shell`, `reader`, `harness`, `native_id`, `path`,
  `state: Lifecycle`, `status`, `start`, `seconds`, `installed`; `DemoSession` with
  `session: data::Session`, `clock_ms`, `arrived`, `started`, `latest_question`.
- `Projection { wall_ids, wall_groups, context, live_id }` — exactly the former
  `App` fields, now one value per session.
- `Lifecycle { Waiting, Following, Draining, Ended, Disconnected }` — the former
  `managed::State` values, moved with the binding. `LivePoll { changed, installed }`
  is the poll result the caller needs to decide whether to rebuild the projection.

`src/app.rs`: `App.ws: Workspace` plus the presentation fields. Session accessors
(`snapshot`, `installed_snapshot`, `wall_ids`, `wall_groups`, `context`, `live_id`,
`playback`, `live`, `demo`, `demo_clock`, `demo_arrived`, `seek_demo`,
`advance_demo_clock`) forward to the current record; `sync_wall` asks the record to
`reproject()` once and then reindexes every view.

`src/app/managed.rs`: launch, discovery, registration and polling operations; no state
type of its own beyond operations over the record.

## Fields removed from `App` and where they went

| Removed from `App` | New home |
|---|---|
| `session: data::Session` | `DemoSession.session` |
| `clock_ms: u64` | `DemoSession.clock_ms` (public API now `demo_clock`/`seek_demo`/`advance_demo_clock`) |
| `arrived: usize` | `DemoSession.arrived` (`demo_arrived`) |
| `session_started: bool` | `DemoSession.started` |
| `latest_question: Option<usize>` | `DemoSession.latest_question` |
| `imported: Option<session::Session>` | `StaticSession.snapshot` / `RecordedSession.installed` / `LiveBinding.installed` |
| `playback: Option<Playback>` | `RecordedSession.playback` |
| `managed: Option<managed::Binding>` | `SessionSource::Live(LiveBinding)` |
| `wall_ids: Vec<String>` | `Projection.wall_ids` |
| `wall_groups: Vec<usize>` | `Projection.wall_groups` |
| `context: context::Context` | `Projection.context` |
| `live_id: Option<DetailId>` | `Projection.live_id` |

`managed::Binding` and `managed::State` are removed as types. No `App` field holds a
`Session`, `Playback`, `Reader` or `Binding` any more.

## API and caller migrations

- `App::snapshot` keeps its signature and now forwards to the record; the ~120 callers
  are unchanged except where they also read a moved field.
- `App::wall_ids`, `wall_groups`, `context`, `live_id` became accessor methods
  (`&[String]`, `&[usize]`, `&Context`, `Option<DetailId>`); `ui.rs`, `detail.rs`,
  `context/tests.rs` and the app tests call the methods.
- `App::playback()` returns `Option<&Playback>`; transport methods on `App`
  (`control_at`, `seek`, `advance_playback`) resolve the record's `RecordedSession` and
  never mutate a caller-supplied slot.
- `App::live()` returns the record's `LiveBinding`; `ui.rs` and the managed tests read
  status, elapsed, state, path, native id and reader through it.
- `App::installed_snapshot()`/`install_snapshot()` replace direct `imported` access in
  tests and in the (former) install path. `install_snapshot` is test-only now.
- `App::demo()`/`demo_mut()` replace direct `session`/`clock_ms`/`arrived` access in
  tests and the demo paths; `seek_demo`/`advance_demo_clock` are the public bench API.
- `SessionRecord::reproject` replaces the projection-building body of `App::sync_wall`;
  `SessionRecord::poll` replaces the body of `App::poll_managed`; `LiveBinding::attach`
  replaces `Binding::attach`.
- `insert_missing_shell` widened to `pub(super)` so the identity test can allocate a
  shell id without a child process.
- Public API change: the public fields `App.session`, `App.clock_ms` and `App.arrived`
  no longer exist. The only in-repo consumer was `src/bin/bench.rs`, migrated to the
  methods above; CLI behaviour is unchanged. Between `5bb511a` and `main` this is the
  one deliberate public-surface change and it is reported rather than hidden.

## Verification evidence

Final gate at the documentation tip (same code as checkpoint 4):

```
cargo test --all-targets        # 281 passed / 0 failed / 10 ignored (lib), main 4, duration_terminal 1
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
cargo build --release
```

- Nine ownership tests in `src/app/workspace_tests.rs`:
  `every_construction_path_creates_one_valid_record`,
  `session_ids_are_monotonic_and_never_reused`,
  `session_identity_is_independent_of_view_and_shell_identity`,
  `every_view_of_the_session_reads_one_projection`,
  `closing_every_session_view_keeps_the_session_record`,
  `the_installed_live_snapshot_survives_reader_teardown`,
  `closing_every_view_keeps_a_live_session_monitored`,
  `the_record_is_the_only_owner_of_session_resources`,
  `registering_a_second_recording_keeps_one_current_session`.
- All eight established `bench --dump` configurations byte-identical to the baseline
  (`tasks/l4-1a-baseline/` keeps the baseline text and hashes).
- Existing behavioural expectations preserved: no test was deleted, renamed or had its
  assertions relaxed; the 272 pre-existing lib tests still pass, plus the four main and
  one integration tests.
- Known intermittent PTY tests: none failed in the final runs; earlier checkpoints were
  green on every full-suite run too. No targeted rerun was needed, and the recorded
  launch-collision maintenance item was not investigated.

## Binary size and source footprint

`cargo build --release`, same command and host both sides:

| Binary | Baseline `5bb511a` | L4.1a | Change |
|---|---:|---:|---:|
| `gevh.exe` | 2,609,664 | 2,658,304 | +48,640 (+1.86%) |
| `bench.exe` | 1,565,184 | 1,588,736 | +23,552 (+1.50%) |
| `inspect.exe` | 501,248 | 495,104 | −6,144 (−1.23%) |

Source: 56 → 58 `.rs` files, 29,595 → 30,437 lines. `src/app.rs` 1,488 → 1,500,
`src/app/workspace.rs` 623 (new), `src/app/workspace_tests.rs` 300 (new),
`src/app/managed.rs` 845 → 741.

## Remaining global single-session assumptions

Deliberate for L4.1a and visible in one place each:

1. `Workspace::install` clears the registry: one current session, no retained history.
   `App::session_count() == 1` is asserted in the tests.
2. `App` session accessors are parameterless — they mean "the current session". The
   record-level accessors already take/return the record, so L4.1b can thread a
   `SessionId` without changing the data layout.
3. Discovery is still one throttle (`next_scan`), one error (`discovery_error`) and one
   single-winner decision in `discover()`. Roots and `seen` sets stay on `PtyTab`.
4. `SessionView` does not reference a session yet; every view inspects the current
   record. Detail pins and anchors remain unqualified `DetailId`s.
5. `SessionId` is not persisted and nothing session-scoped is written to `layout.conf`.

## Deviations, limitations and open questions

- **Checkpoint order.** The assignment's step 1 (identity/registry) and step 2 (source,
  snapshot, demo, playback) were merged: the registry types cannot exist unused under
  `cargo clippy --all-targets -D warnings`, so the records the three passive
  construction paths need arrived with the types. Steps 3a (projection) and 3b (live
  reader/lifecycle) were then separate commits, giving four code checkpoints.
- **`install_snapshot` on the demo.** Installing an imported snapshot into a demo
  workspace replaces the demo record with a static import. This preserves the old
  `imported = Some(..)` semantics that an existing UI test depends on; it is the only
  place where a record's source changes kind after construction, and it is test-facing.
- **`begin_live` clones the installed snapshot** when a managed launch turns the current
  record into a live one, so the waiting state keeps showing the workspace's import.
  That snapshot is empty in the `--gev` path today; the clone keeps the old behaviour
  exact if it were not.
- **No retention, no `by_path` dedupe.** Registering a second recording replaces the
  record and allocates a new `SessionId`; the discovery guard still prevents
  re-registering the same path while a reader is active.
- **`R1` map** gained a pointer paragraph; its table is otherwise unchanged because the
  file layout did not move again.
- Unresolved ownership questions for the next milestone: whether a finished live record
  should retain its reader's path/native id after replacement (no record survives today,
  so this is unobservable); how a future workspace server should expose the `active`
  pointer; and whether `SessionId` should eventually be mirrored into `layout.conf` tab
  entries (deferred with tab/session binding).
### Checkpoint 5 — integrated verification and documentation

Final gate at the documentation tip (code identical to checkpoint 4):
`cargo test --all-targets` 281 lib passed / 0 failed / 10 ignored, `main` 4,
`duration_terminal` 1; `cargo clippy --all-targets -- -D warnings` and
`cargo fmt -- --check` clean; `cargo build --release` clean; all eight established
`bench --dump` configurations byte-identical to `5bb511a`. Sizes: `gevh.exe` 2,658,304,
`bench.exe` 1,588,736, `inspect.exe` 495,104.

Commit sequence on `l4-1a-session-ownership`:

1. `7875cf3` baseline, `SessionId`, registry and passive source ownership
2. `8046b32` projection ownership
3. `1d6985c` live reader and binding lifecycle ownership
4. `3721540` caller audit and ownership tests
5. this commit: final verification, MAP/PLAN/R1 docs and this record

No merge into `main`; no L4.1b work started.
