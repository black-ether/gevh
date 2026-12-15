# feat/l4-1a — Session ownership: SessionRecord and Workspace

- Agent: Coder S
- Started: 2026-12-15T10:29:49+08:00
- Completed: (pending)

Baseline: `main @ 5bb511a` (L4.0 and R1 accepted). Development branch:
`l4-1a-session-ownership`.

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

- [ ] Baseline captured: full suite, test inventory, binary sizes, eight `bench --dump` outputs.
- [ ] `SessionId` type: monotonic, never reused, independent of other identities, not persisted.
- [ ] `SessionRecord` owns source (Live/Static/Recorded/Demo as one enum), installed snapshot, projection, lifecycle/status.
- [ ] Live installed snapshot survives reader finish/disconnect/drop.
- [ ] `Workspace` owns the session record through a `BTreeMap` registry; one current session.
- [ ] Playback engine and recording clock owned by the record; window-local gestures/deadlines stay on `App`.
- [ ] Demo session data and simulation clock owned by the record.
- [ ] Projection and live target owned by the record; views share it.
- [ ] No duplicate legacy session state on `App`.
- [ ] Existing behaviour preserved (suite, dumps, clippy, fmt, release build).
- [ ] Seven focused ownership tests added.
- [ ] MAP.md, PLAN.md and this record updated.
- [ ] Branch committed and pushed; awaiting evaluation.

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

