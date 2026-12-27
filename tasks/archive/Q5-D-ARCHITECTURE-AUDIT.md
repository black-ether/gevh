# Q5-D — Session Ownership, Snapshot Publication and Document Construction Architecture Audit

- Agent: Pi
- Started: 2026-12-24T08:05:00+0000
- Completed: 2026-12-24T08:12:00+0000
- Repository: black-ether/gevh
- Branch: q5-architecture
- Baseline revision: 11b4e0d51fa3ebe92d2b4504c3916792ca8d383a
- Status: complete (audit and design only; no production, dependency, commit, push or merge changes)

## Original prompt (verbatim)

Follow Flowork.md.

Repository: black-ether/gevh
Branch: q5-architecture
Baseline: 11b4e0d51fa3ebe92d2b4504c3916792ca8d383a
Investigate the current session ownership, snapshot publication and document construction architecture.

Produce a coherent consolidation design for Q5.1 and Q5.2 that reduces unnecessary ownership, copying, materialization and architectural duplication while preserving established behavior.

This is an architecture investigation, not an implementation task or another isolated performance optimization exercise.
Q4 established the Turn → Round → Execution hierarchy, semantic ownership and consumption relationships, stable resource identities, evidence preservation, bounded Flow rendering, search, transcript export and asynchronous recording loading.

Subsequent optimization substantially reduced ingestion, semantic ownership and wall construction costs.

The Q4-P7c baseline nevertheless identified remaining structural costs:
- 535-round live update: approximately 304 ms.
- Session snapshot cloning: approximately 106 ms.
- Snapshot installation and disposal: approximately 48 ms.
- Semantic projection: approximately 84 ms.
- Session clone adds approximately 116 MiB of private memory.
- Construction of all Round documents: approximately 8.39 seconds and 402 MB cumulative materialized Markdown.
- Transcript export: approximately 190 ms.
- Complete evidence export: approximately 6.13 seconds.
These are historical measurements, not results to reproduce uncritically. Consult the archived Q4 performance records for their precise methodology and limitations.

Review the earlier session architecture investigation if available, but revalidate its findings against the current revision. Several previously identified bottlenecks have already been addressed.
Trace the complete data lifecycle:
1. Native harness records and sidecars.
2. Ingestion and normalization.
3. Mutable session state.
4. Snapshot publication.
5. Semantic projection and ownership.
6. Application session registry and view bindings.
7. Logical document construction.
8. Rendering, search, copy and export.
For each stage, identify:
- Authoritative data.
- Owned versus borrowed data.
- Shared versus duplicated data.
- Identity and revision boundaries.
- Mutation and publication rules.
- Cache ownership and invalidation.
- Thread boundaries.
- Resource lifetime and disposal.
- Whether work scales with total session size, changed records or visible content.
Identify every significant session-sized clone, repeated payload representation and full-session reconstruction.

Distinguish necessary evidence retention from accidental duplication.
Inventory the current document types, builders, wrappers, presentation policies and consumer-specific transformations.

Trace the actual construction paths for:
- Ordinary Detail.
- Flow Detail.
- Pinned Detail and Answer.
- Round, Turn and Execution presentation.
- Context presentation.
- Search and search-result navigation.
- Text selection and clipboard copying.
- Transcript export.
- Complete evidence export.
- Playback with partial reveal.
Determine where these consumers share semantics and where they independently reconstruct or transform equivalent information.

Investigate:
- Owned text versus content references.
- Repeated context and tool-result payloads.
- Eager construction of hidden or collapsed sections.
- Metadata construction and provenance.
- Section identity and disclosure state.
- Markdown construction, parsing and wrapping.
- Search indexing and source-position mapping.
- Differences between interactive presentation and exported documents.
- Large individual documents, not only large session counts.
Identify which existing abstractions can be consolidated and which represent legitimate consumer-specific requirements.

Investigate the remaining caller-less grouped_playback_detail_interactive helper as part of this inventory.
Evaluate alternative designs rather than assuming a particular solution.

At minimum compare:

A. Targeted consolidation within the existing architecture.

B. Shared immutable session content with revision-scoped semantic projections and reference-based logical documents.

C. A more substantial restructuring, only if the current architecture demonstrably prevents a coherent solution.

Consider Arc-based sharing, copy-on-write, immutable chunks, stable content identifiers, append-only storage and borrowed document structures where applicable.

Do not assume that introducing Arc, a new intermediate representation, a database or an incremental projection automatically reduces complexity.

For each alternative explain:
- Which existing types and paths disappear.
- Which new types or boundaries are required.
- Ownership and lifetime implications.
- Expected allocation and copying behavior.
- Cache and invalidation complexity.
- Live update and playback implications.
- Compatibility with future harness adapters.
- Migration risk.
- Verification requirements.
Recommend the smallest coherent architecture that addresses both ownership and document construction.
Preserve:
- Stable session, activity, turn, round and execution identities.
- Evidence-backed ownership and consumption.
- Explicit unresolved and ambiguous associations.
- Raw evidence and provenance.
- Correct distinction between newly consumed input and retained context.
- Playback reveal boundaries.
- Independent pinned and following views.
- Search, selection, copying and disclosure behavior.
- Bounded visible Flow construction.
- Existing recording and transcript semantics.
- Nonblocking loading and responsive live interaction.
No silent semantic changes to make the architecture easier to implement.

Inspect the previously reported ContextOccurrence::prior() issue and determine whether it belongs in the consolidation or requires a separate correctness task.
Assess whether the proposed architecture creates unnecessary dependencies on Codex-specific record shapes, Code Mode expressions, response identities or usage accounting.

The design must accommodate future harness adapters and configurable presentation profiles.

Do not implement or fully design additional harness adapters in this phase.

Keep these concerns separate:
- Native harness decoding.
- Canonical semantic data.
- Semantic relationships.
- Logical document construction.
- Presentation policy.
- Consumer-specific rendering and serialization.
Identify where these boundaries currently exist and where they are unnecessarily coupled.
Propose an implementation sequence covering:
- Q5.1: Session ownership and snapshot publication.
- Q5.2: Document construction and presentation consolidation.
Revise this division if inspection demonstrates a better dependency order.

Each implementation slice must have a clear architectural outcome, bounded scope, preserved invariants and independent verification criteria.

Identify obsolete code that can be deleted as a consequence of consolidation.

Avoid speculative abstractions and temporary compatibility layers without a defined removal point.
Produce Q5-D-ARCHITECTURE-AUDIT.md containing:
1. Executive conclusion.
2. Exact inspected revision and methodology.
3. Current architecture and data-flow diagrams.
4. Ownership and lifetime inventory.
5. Document construction and consumer inventory.
6. Necessary versus accidental complexity.
7. Alternative architecture comparison.
8. Recommended target architecture.
9. Proposed type and module boundaries.
10. Migration sequence.
11. Correctness and performance verification strategy.
12. Open owner decisions and unresolved risks.
Ground findings in actual source locations. Distinguish measured evidence, static findings, historical results and design hypotheses.

The report must explain what can be removed, not merely what should be added.
Audit and design only.

No production changes, dependency changes, commits, pushes or merges.

Do not create additional build worktrees or perform redundant full-suite builds. Use existing performance evidence unless a specific architectural question requires further measurement.

Preserve scratch/diff-tab-prototype and research/pi-harness.

No Flowork task record is required. The architecture audit is the deliverable.

---

## 1. Executive conclusion

**Recommendation: Alternative B, scoped narrowly as shared immutable session content, revision-scoped projections, and reference-based logical documents.** Alternative A leaves the session-sized copy and duplicated projection/publication path in place. Alternative C is not justified: the canonical model, hierarchy, ownership evidence, bounded Flow and settings-as-filter are sound, and replacing them would put accepted Q4 semantics at risk.

The two structural costs are independent but meet at one boundary:

1. **Ownership/publication cost.** `Session` owns all records, extracted content, activities, observations and every round's repeated occurrence list. Live publication still deep-clones the entire session in the reader thread (`src/session/live.rs:163-168`, `Session::clone` in `src/session/model.rs:355-376`); the record then drops the previous snapshot and rebuilds the whole projection on the UI thread (`src/app/workspace.rs:976-998,1650-1661`, `src/app.rs:1720-1742`, `Projection::build` at `src/app/workspace.rs:1401-1449`). At 535 rounds the historical baseline measured 106 ms and +116 MiB private commit for the clone alone, 48 ms for installation/disposal, and 84 ms for semantic projection ([historical measured] `tasks/archive/audit-q4-p7c-final-1224-1019.md` §6–§7). The recorded-loading path already demonstrates the intended shape: a worker prepares snapshot plus projection and the UI installs them atomically (`PreparedRecording`, `src/app/loading.rs:34-37,576-590`; `Workspace::install_prepared`, `src/app/workspace.rs:976-998`). The live path does not use that shape.

2. **Document construction cost.** There is already one neutral `Document { blocks }` (`src/session/document.rs:223-224`) shared by terminal Detail and Markdown, but every block owns copied payload text (`BlockKind`, `src/session/document.rs:181-221`), every renderer clones it again into owned terminal lines (`Body`, `src/execution.rs:1277-1548`), and copy/export/search rebuild documents independently. Consumers also reconstruct equivalent metadata/context/provenance in parallel implementations. Several costs are algorithmic rather than just allocation: complete evidence export calls `session.execution_order()` once per activity inside `write_relationships` (`src/session/markdown.rs:797`) and scans/materializes every execution's operations per non-execution activity in provenance lookup (`src/session/markdown.rs:474-493`); search clones every block text and lowers every character into an allocating vector (`src/app/search.rs:156-198,340-380`); ordinary Detail rebuilds the document every frame and clones lines several times per draw (`src/ui.rs:5629-5900`); `detail_sections` rebuilds the document again to list sections (`src/app/detail.rs:1345-1433`). At 535 rounds, the historical baseline measured 8.39 s / 402 MB cumulative for materializing all Round documents, 6.13 s for complete evidence export, 190 ms for transcript export and 178 ms for search ([historical measured] Q4-P7c §7).

3. **What is necessary.** Retaining raw evidence, content IDs, activity identities, round/turn/execution relationships, ambiguity/evidence markers, retained vs newly consumed inputs, playback reveal boundaries, bounded visible Flow composition, search hit navigation and transcript/evidence semantics is necessary. The current model already expresses these correctly enough that they should be preserved, not redesigned.

4. **What is accidental and removable.** The deep session clone for publication; resetting and rebuilding all revision-scoped projections on the UI thread; duplicating each occurrence descriptor and each payload into multiple owned stores; independent rebuilds of the same metadata/provenance/context text in Detail, Flow, Markdown copy and evidence export; the wrapper family around document builders; positional/duplicated projection indexes; source-prefix harness policy embedded in document construction; and the caller-less helper `grouped_playback_detail_interactive`.

5. **`ContextOccurrence::prior()`.** This is a **separate correctness task** first. It currently disagrees with `Context::input` (`src/context.rs:122-146`) because it includes the current round and scans all activities/rounds per call (`src/session/access.rs:468-489`). The interactive Context Detail uses `Context::input.prior`; Markdown context/copy uses `ContextOccurrence::prior`. Consolidation should subsequently move first-retention into revision-scoped shared state so both consumers read one indexed value; it must not silently redefine retention while doing so.

6. **Harness coupling.** The canonical model is usable but the shared layer still contains Codex/gev-specific assumptions: Code Mode JS decoding and operation analysis in shared `operations.rs` (including `use crate::session::codex::decode_js_string` at `src/session/operations.rs:11`), Codex-only response-timing and raw-row shape checks in `src/session/semantic/response.rs:348-425`, gev-only retained-history rules (`src/session/projection.rs:349-360,489`), injected-text markers and source-prefix display thresholds (`src/session/document.rs:35-68`), and "Codex expression" labels in shared document/metadata rendering (`src/session/document.rs:2453,3490`; `src/execution.rs:2527`). The ownership/document design must not deepen these dependencies; presentation profile and adapter-specific interpretation should become explicit seams, without designing new adapters in this phase.

**Target in one sentence:** one immutable, structurally shared session revision (content, evidence, occurrences and activities shared by Arc/chunk and append-only references); related projection data attached to that revision and built off the UI thread; and logical documents made of stable section/block references over that revision, materialized only by the consumer that displays, copies, searches or exports them. No database, persistent cache or incremental projection is assumed. Expected allocation/timing improvements are design hypotheses until measured under the Q4-P7c methodology.

---

## 2. Exact inspected revision and methodology

- Repository: `black-ether/gevh`, branch `q5-architecture`.
- Inspected HEAD: `11b4e0d51fa3ebe92d2b4504c3916792ca8d383a` (`docs: record dead helper removal`), matching the assigned baseline.
- Working tree before the audit: clean. At close, the only change is this untracked deliverable `Q5-D-ARCHITECTURE-AUDIT.md`. No production source, dependency, lockfile, task record, scratch or research file was changed.
- No compilation, test run, benchmark, worktree or additional build target was created. All current findings below are **static findings** on HEAD; quantitative figures are **historical measured results** from the archived records, not re-measured here.
- Inspected source in detail:
  - Session model/ingestion: `src/session/model.rs`, `mod.rs`, `codex.rs`, `gev.rs`, `live.rs`, `playback.rs`, `access.rs`, `semantic.rs`, `semantic/tools.rs`, `semantic/response.rs`, `projection.rs`, `hierarchy.rs`, `group.rs`, `operations.rs`, `document.rs`, `markdown.rs`, `flow.rs`.
  - Application ownership/publication/consumers: `src/app/workspace.rs`, `src/app.rs`, `src/app/loading.rs`, `src/app/playback.rs`, `src/app/detail.rs`, `src/app/search.rs`, `src/app/export.rs`, `src/context.rs`, `src/execution.rs`, `src/execution/reveal.rs`, `src/ui.rs`, `src/selection.rs`, `src/detail_settings.rs`, `src/export.rs`.
- Inspected historical evidence:
  - `tasks/archive/audit-q4-p7c-final-1224-1019.md` — current Q4 baseline methodology, measurements and §7 bottleneck attribution.
  - `tasks/archive/audit-large-session-perf-1221-1757.md` — shape counts, prefix scaling, ingestion/projection attribution (includes earlier baseline before Q4 optimizations).
  - `tasks/archive/perf-session-document-housekeeping-1221-0855.md`, `perf-session-ingestion-projection-1221-1107.md`, `perf-unified-ownership-projection-1221-1530.md`, `perf-indexed-activity-ownership-1221-2125.md`, `perf-wall-group-reverse-index-1221-2232.md` and related records.
  - `tasks/archive/2026-12-12-session-data-audit/` — earlier model/contract audit (old base `47f9803`); used only as background and revalidated against current source.
  - `C:/Users/ncode/scripts/gev-docs/Q4-ARCH-SESSION-ARCHITECTURE-REVIEW.md` — earlier architecture review at `533f5c7`; every finding checked against HEAD (see §6.3).
- Historical Q4-P7c measurement limits, preserved here: Windows release host, MSYS, release profile, existing target, frozen private Codex recordings 45/171/535 rounds (535 = 12,203,298 bytes, 3,964 JSONL records, 535 rounds, 1,735 activities, 304,690 round occurrences; 1,704 content entries); `TestBackend` 120×32 etc., not a physical terminal; Windows process memory, not heap profiler; live update path includes read → incremental push → `Session::clone` → one-slot handoff → semantic projection → install/replace → `sync_session` → draw; document timings were release probes; complete evidence export was automated only; CLI transcript process time 723 ms vs in-process 190 ms/3,175,217 bytes. Historical figures are not interchangeable with future measurements unless methodology is matched.
- Earlier Q4-ARCH report recommendations that are already landed at HEAD (revalidated):
  - Progress numbering moved to `SemanticProjection::progress_numbers` (`src/session/projection.rs:130-137`, `Document::number_progress` at `src/session/document.rs:377-394`).
  - `FlowDocKey` includes `Palette` (`src/execution.rs:463-471`, commit `dcb5ceb`).
  - Collapsed Metadata lines are constructed lazily via closure (`append_metadata_section`, `src/ui.rs:5550-5595`).
  - Round Detail builds one document via `execution::round_detail_with_header` (`src/execution.rs:2041-2090`; `src/ui.rs:5030-5130`).
  - Transcript export, session-wide search, continuous Flow, Detail settings and turn/round/execution hierarchy are now present; they were future items in Q4-ARCH.

- Note on requested preservation: no `scratch/diff-tab-prototype` or `research/pi-harness` path exists inside this checkout or its immediate scratch area, so neither was modified or removed. The existing private reference scratch `../scratch/gevh/q4-p7c` (3.8 MB) was read as historical evidence context and left untouched.

---

## 3. Current architecture and data-flow diagrams

### 3.1 System diagram (current HEAD)

```
HARNESS-NATIVE RECORDS
  Codex rollout JSONL                  gev events.jsonl + payloads/ sidecars
        │                                       │
        ▼                                       ▼
  Ingestor { tail, line, policy, codex::State? | gev free functions }
        │  per record: parse serde_json::Value
        │  adapter: normalize + reconcile into Session
        ▼
  Session (owned mutable accumulator)
    source, session_id, thread_id, metadata
    records: Vec<Observation>             turns: BTreeMap<String, Vec<Observation>>
    activities: Vec<Activity>             diagnostics
      records/message_completion, links, details,
      round { response_id, inputs, outputs, gaps, usage, window, sampled_through }
    content: BTreeMap<sha256_string, Value>   (deduplicated extracted payloads)
    raw_records: BTreeMap<line, Value>        (full native rows except world_state)
    semantic_projection: ProjectionCell(OnceLock<SemanticProjection>)  [skipped on Clone]

PUBLICATION PATHS
  live:     Reader thread owns Ingestor; every poll/change does Session::clone
            → Arc<Mutex<Option<Update>>> latest-wins slot
            → LiveBinding::poll installs Session; drops old
            → App sync_session → SessionRecord::reproject (full projection rebuild)
  recorded: Playback::load_controlled worker -> (Playback{bytes, records, sidecars}, Session)
            -> Projection::build on worker -> PreparedRecording -> channel
            -> Workspace::install_prepared atomic swap (stable SessionId)
            Playback rewind: drop finalized Session; rebuild incremental prefix Ingestor
  static:   import() -> Session -> Static snapshot
  playback export while prefix open: re-import full recording from disk

REGISTRY / VIEWS
  Workspace ─ Sessions/BTreeMap<SessionId, SessionRecord>
  SessionRecord { id, source, recording_key, projection: Projection, revision: u64 }
    Projection { wall_ids, wall_groups, wall: WallProjection, context: Context, live_id }
  WindowState ─ SessionView (mode, selection, scroll, Follow, Flow geometry cache)
               DetailView/TextViewport/FlowPane keyed by TabId
  Detail target resolves session + DetailId (round/activity/input/supplementary/demo)

PROJECTIONS / ACCESS
  Session.semantic_projection(): OnceLock, built lazily on first semantic/wall/access use
    SemanticProjection: execution_order, id maps, turns, rounds, associations,
      round_links, consumption, ProjectedExecution operations, ownership, progress numbers
  app Projection.wall: WallProjection { bricks, groups, actions, slots } (built from semantic)
  app Projection.context: Context { rows, input_lines, first_round, references }
  SessionAccess / Activity/Round/Turn/Execution/ContextOccurrence resources: borrowed Copy handles

DOCUMENTS / CONSUMERS
  Document { blocks: Vec<Block> } built by:
    content / action / inference / round / session_overview in document.rs
  MarkdownSerializer: execution, context*, activity*, round_document_activity,
    supplementary_document, transcript_with_settings (partial use of Document)
  execution.rs: Body renders Document -> Vec<Line<'static>> + LineMap + DetailSection;
    metadata/round_metadata/grouped_metadata/action_metadata/supplementary_metadata
    separately build Vec<Line>; playback reveal clips lines
  FlowCache: per visible FlowPlace builds Document -> namespaces keys -> metadata section
    -> applies settings -> Body -> wrapped layout cache -> visible FlowWindow
  ui.rs: draw_detail_content / draw_flow_detail -> ratatui lines, highlights, hit rects,
    selection surfaces; detail_sections/copy/search independently resolve targets
  search.rs: scan_document over rebuilt overview + every Round document
  export.rs: transcript = overview + turns/rounds -> Markdown; evidence = per-activity
    MarkdownSerializer::execution over one Session
```

### 3.2 Stage-by-stage lifecycle

| Stage | Authoritative data | Owned / borrowed / shared | Identity & revision | Mutation / publication | Cache & invalidation | Thread / lifetime | Scaling work |
|---|---|---|---|---|---|---|---|
| 1. Native records & sidecars | Original JSONL rows and gev `payloads/` bytes (`src/session/gev.rs:5-37`; `src/session/playback.rs:16-32`) | `Ingestor.tail`/row Values owned; payload bytes read on demand or cached in `Playback.sidecars: Arc<BTreeMap<usize,Vec<u8>>>` | Native IDs (`session_id`, `thread_id`, `turn_id`, `call_id`, `request_id`, `response_id`); source path is canonicalized | Append-only file; JSONL parsing tolerant of partial last line; gev defers unavailable sidecar record in tail | No persistent cache; playback sidecars shared for rewinds | Reader thread or background worker reads; source file remains external authority | O(session bytes) read; sidecar load per payload; live read incremental |
| 2. Ingestion & normalization | Native rows; adapter reducer (`codex::State`, `gev::read`) | `Session` accumulator fully owned; payload `Value` cloned into `content`; full row stored again in `raw_records`; adapter state owns history/command caches | Activity ID = SHA-256 of `(source, session_id, thread_id, turn, kind, key)` (`src/session/model.rs:424-431`); content ID = SHA-256 of serialized extracted Value (`model.rs:403-421`) | Every record mutates `Session` in place; semantic projection invalidated (`model.rs:382-386`; `Ingestor::record` `mod.rs:296-329`); Codex reconciliation may rewrite links | `codex::State` per-tool/command caches keyed by activity/detail lengths; deferred complete-recording reconciliation at `finish` | Worker/reader thread; `Ingestor` owns state for session lifetime | O(records) plus adapter reconciliation; complete-file O(records) JSON decode; `item()` re-serializes each content Value for SHA-256 |
| 3. Mutable session state | Canonical `Session`: activities/details/rounds/observations/raw evidence | Owned; `content` values keyed by digest; raw rows stored separately; occurrences copied into activity details and round inputs; `message_completion` boxed observation | Stable activity/turn/round identities across appends where adapter keys are stable; line numbers are source positions | Mutable only through `Ingestor`; `finish()` finalizes; projections never mutate `Session` | `ProjectionCell` once per revision; reset on mutation and on clone | Reader/worker owns mutable state; UI sees only published snapshots | All session-sized vectors/maps grow with total session; memory dominated by occurrences + rows + extracted values |
| 4. Snapshot publication | Installed `Session` in `SessionRecord` (`src/app/workspace.rs:1485-1497,1788-1801`) | `Update::Snapshot(Session)`/`Finished(Session,bool)` owned by latest-wins slot; live clone full deep copy; loading `PreparedRecording` owns snapshot+projection until moved into record | Workspace `SessionId` monotonic never reused; `revision: u64` increments whenever `reproject()` runs (`workspace.rs:1642-1661`) | Reader publishes clone; `LiveBinding::poll` replaces installed session (`workspace.rs:2142-2204`); old dropped on install; loading installs atomically with prepared projection | Slot coalesces unread updates (latest wins); no delta; old revision invalidates search/doc/Flow keys | Reader worker produces; UI thread installs and reprojects; old/session/projection freed on replace | **Session-sized deep clone per live update**; snapshot install/disposal O(session); full projection rebuild per update |
| 5. Semantic projection & ownership | Derived relationships over `Session` activities/rounds/content (`src/session/projection.rs`) | `SemanticProjection` owns index vectors/maps + `TurnProjection.id: String`, `activity_by_id` keys, `ProjectedExecution` operation strings/decoded values; app `Projection` owns WallProjection/Context with cloned IDs/rows | Revision-scoped only by OnceLock lifetime; no explicit revision id inside projection; indexes by activity index/line; ownership evidence preserved | Built lazily once per snapshot (`Session::semantic_projection`, `model.rs:378-380`); invalidated on mutation/clone; `SessionRecord::reproject` rebuilds app projection every call | `OnceLock` on snapshot; clone always resets it; wall/context rebuilt unconditionally; no incremental update | Built on whichever thread first calls access/wall/app reproject (here normally UI thread on live install); owned by snapshot/projection | **O(session) full reconstruction** per publish/build/playback advance; operations analyzed eagerly for all tools; response timing scans records/rows on demand |
| 6. Registry & view bindings | `SessionRecord` owns session source + installed snapshot + projection; `WindowState` owns views/detail state | `SessionRecord` owns `SessionSource` variants; `SessionView` copies only ids/mode/scroll; `DetailTarget` session-qualified; no snapshot clones in views | `SessionId`, `SessionViewId`, `TabId`, `PaneId`; `revision` used by Detail/search/doc caches; Flow anchors `flow:{session}:session|round:{id}` (`flow.rs:8-20`) | `Workspace::install*`, `adopt_live`, `remove_session`; `sync_session` reindexes bound views (`app.rs:1720-1742`); views preserve selection by identity | Flow/Doc/selection keys include revision/settings/expansion/reveals; search invalidated on revision mismatch (`app.rs:1775-1790`; `search.rs:643-690`) | UI thread owns Workspace/WindowState; Reader owned inside `LiveBinding` and dropped on stop/finish/remove | Reindex scales with views + projection slots; install/remove scales with session drop; no data copy in views |
| 7. Logical document construction | Authoritative `Session` + projection resources (`src/session/document.rs`; `src/session/markdown.rs`; `src/execution.rs`) | Builders borrow semantic views but produce owned `Document { Vec<Block> }` with owned strings for all text; Markdown wrappers build more owned Strings; metadata builders own `Vec<Line>` | Section keys positional (`title␟ordinal`) assigned per build (`document.rs:439-452`), Flow namespaces by anchor; document identity not explicit; consumers identify by resource/round/activity IDs | Document built on demand; settings applied destructively to owned blocks (`apply_detail_settings_mode`, `document.rs:492-593`); builders read `Session` but output does not borrow it | Flow caches rendered `FlowDoc` per place+revision+settings+expansion+focused+reveals+reveal-key+palette (`execution.rs:463-471,616-640`); ordinary Detail has no doc cache; search/copy no cache | Built on UI thread during draw/input/copy/search/export; Flow docs owned by DetailView per pane; temporary documents dropped after request | Per-document construction scales with document size; whole-session consumers rebuild every place/activity; **eager full construction** even for collapsed/hidden content and for a giant single Round place |
| 8. Rendering, search, copy, export | Logical document + session access; final bytes/files | Terminal `Line<'static>`/`DetailSurface` own cloned text; `DocHighlights` and hit rects owned by UI; search results own snippet/section strings; Markdown output owns full String; clipboard `markdown_copy` String | Search results carry session + revision + resource + section key/path + block index + char offset; selection key includes revision/target/settings/expansion/reveals/width; export filename from metadata | Rendering mutates viewport/hits only; search invalidates on revision; copy sets pending clipboard; export writes create-new files | Flow window cache bounded to included docs; search result cache per session/revision; no document/parse cache; selection revalidated against key | UI thread for draw/copy/search; exports called on UI thread today (CLI separate process); strings freed after request unless cached | Render scales with visible lines (but non-Flow rebuilds before clipping); search/export/transcript scale with all rounds/activities; evidence export is superlinear due to repeated scans/materialization |

### 3.3 Significant session-sized clones, repeated representations and reconstructions

**Session-sized clones / copies (static sites):**

- `Session::clone` deep-clones every `Observation`, `Activity` (including each round's `inputs`/`outputs` occurrences), `content: BTreeMap<String, Value>`, `raw_records: BTreeMap<usize, Value>`, `turns`, `records`, `diagnostics`, then resets projection (`src/session/model.rs:355-376`). Called per live update in `Reader` (`src/session/live.rs:163-168`); also `follow_existing_live` clones snapshot when attaching (`src/app/workspace.rs:1016`). [historical measured: 106 ms median, ~116 MiB private at 535; 21 ms/24 MiB at 171; 3.4 ms/4.7 MiB at 45.]
- `Projection::build` rebuilds `WallProjection`, `Context`, `wall_ids`, `wall_groups`, `live_id` from scratch on every `reproject()` (`src/app/workspace.rs:1401-1449,1650-1661`); `sync_session` calls it on every live install/playback sync ([historical measured wall 19 ms + Context 8 ms at 535], and semantic projection ~84 ms is additionally built lazily inside `wall_projection` when not cached). `SemanticProjection::build` is full-session (`src/session/projection.rs:729+`).
- `Playback::rewind` drops `finalized` and creates a new `Ingestor`, then `deliver` re-pushes bytes from byte zero (`src/session/playback.rs:323-420`), reconstructing the prefix from scratch; `Playback` also retains full `bytes: Vec<u8>` and sidecar map while the finalized session is a second full representation. `app/export.rs:145-164` re-imports the whole file for transcript export when playback has cleared `installed_snapshot`.
- `RecordedSession::snapshot` uses installed snapshot or playback prefix; `Projection`/`Session` were built separately for loaded recorded snapshots (worker `Projection::build`, `loading.rs:521`) but live path rebuilds on UI.
- `Session::execution_order()` allocates and sorts a new `Vec<&Activity>` and parses timestamps every call (`src/session/model.rs:477-570`); called by projection build, `Document::model` per model document (`src/session/document.rs:878`), `markdown::write_relationships` per activity (`src/session/markdown.rs:797`), `execution::metadata` per activity (`src/execution.rs:2538`), and `markdown::write_transcript_fallback`/no-round fallbacks. This produces repeated full-session reconstructions and O(A²) behavior in exports/metadata.
- `Session::resolve(id)` linear scans `activities` (`model.rs:464-466`), called throughout document builders and `semantic_activity`; several call sites nest it inside per-activity/per-member loops (`document.rs:838,1559,1945,1992...`).

**Repeated payload / occurrence representations (static; counts historical from Q4-P5):**

- 535-round shape [historical measured, Q4-P5 §1]: 304,690 round occurrences (303,682 inputs + 1,008 outputs) referencing only 1,704 distinct content entries, 1,253 distinct round content IDs, with 236,928 duplicate ID references and max repetition 3,419. `Codex::round` copies every sampled history occurrence into each new round's `inputs` (`src/session/codex.rs:1710-1745`); `Occurrence` owns `role: String`, `content_id: Option<String>`, `reference: Option<String>`, `phase`, `status` (`model.rs:54-63`). This is the largest memory amplification.
- Triple evidence representation: full native row kept in `raw_records`; extracted payload subtree cloned into `content` and hashed; selected native fields cloned into `Observation.native: BTreeMap<String, Value>` (`mod.rs:67-89`; adapters clone `p["content"]`/`p["output"]`/`p["usage"]` etc., e.g. `codex.rs:63-79,1700`; `gev.rs:159-213`). Necessary provenance is the raw evidence; the duplicative extracted/native copies and repeated occurrence descriptors are the consolidation target. Content IDs themselves are retained deliberately as content identity.
- Projection/WallProjection/Context duplicate identity strings: `activity_by_id: BTreeMap<String, usize>`, `TurnProjection.id: String`, `WallProjection.bricks/slots/groups/actions`, `Context.Row.id` and `input_lines` (all lines for all inputs) are separate owned copies of IDs/round membership. `Projection.wall_groups` is always `(0..wall_ids.len()).collect()` and adds no information (`workspace.rs:1414`).
- `ProjectedExecution` / operations stores owned decoded `Arguments`/`Value`/strings (`src/session/operations.rs:3712-3890`); `materialize_detail` clones `recorded_script`, `parsed_script`, `cwd`, `arguments`, `approval`, etc. every time a Detail/copy/document is built (`operations.rs:5340-5458`), and `recovered_provenance` materializes all operations per execution for metadata/evidence (`src/session/hierarchy.rs` around `recovered_provenance`, called from `markdown.rs:474-493`; `execution.rs:2510-2524`).
- Documents copy payload text into `BlockKind` Strings (`document.rs:181-221,596-620`); `block_text()` returns a fresh `String` for search (`document.rs:596-623`); `Body` clones into `Line<'static>` (`execution.rs:1277-1548`); `draw_detail_text` clones lines for height calculation, Paragraph and logical_lines (`ui.rs:5629-5840`); Markdown serializers copy text into output Strings; Flow caches full rendered Lines per place.
- `recorded_span` walks `records`, all `turns` observations, all activity records/completions and all `raw_records` timestamps on every call (`src/session/mod.rs:90-155`), including duplicate timestamps from raw rows; used for transcript headers.

**Full-session reconstructions:**

- Every live/playback `sync_session` rebuilds wall/Context and (unless cached) semantic projection; every playback prefix rebuild invalidates and rebuilds.
- `search_session` builds `session_overview` + every Round document and scans them on each submitted query (`src/app/search.rs:388-469`), with separate wall fallback for no-round sessions.
- `MarkdownSerializer::execution` rebuilds wall projection (`markdown.rs:84`) and for each activity writes semantic content (which builds a document) plus metadata/evidence/relationships; inside that, provenance scans all executions/operations and relationships recompute `execution_order` per activity.
- `round_document_activity` builds `document::round` plus duplicate metadata/evidence/input content (used for Detail Metadata copy); `round` content build + Markdown serialization was measured at 8.39 s/402 MB across all rounds [historical measured].
- `detail_sections` rebuilds a Document to list section headers on every section toggle/cycle (`app/detail.rs:1345-1433`); ordinary Detail rebuilds Document + metadata every draw unless Metadata collapsed (metadata lazy now; document still rebuilt); Flow rebuilds a place document whenever any key component changes.
- `transcript_with_settings` builds overview + every Round once sequentially (`markdown.rs:1205-1233`); while playback prefix is open it may re-import the whole file (`app/export.rs:145-164`).

### 3.4 Thread boundaries, lifetime and disposal summary

- `Reader` worker owns an `Ingestor` and mutable `Session` for the lifetime of the live binding. It publishes owned cloned `Session`s into `Arc<Mutex<Option<Update>>>`; UI takes latest via non-blocking `try_lock`. `Drop for Reader` signals finish and joins worker (`live.rs:191-204`). `LiveBinding` owns reader/installed snapshot; `Workspace::remove_session`/`stop_following` drop them.
- `SessionLoader` bound (2 workers) owns background recorded loads (`loading.rs:19-20,527-597`); worker builds `PreparedRecording` with projection; UI receives via channel and atomically installs into stable `SessionId`; cancellation/replacement/panic paths exist (`app/loading.rs`, `src/app/workspace.rs:976-998`).
- `Playback` is owned by `RecordedSession`; its `reader: Option<Ingestor>` and `finalized: Option<Session>` are mutually used for prefix vs complete; `sidecars: Arc<BTreeMap<...>>` shared between playback/rewinds. `Playback` holds original bytes for its whole lifetime.
- `SessionRecord` owns one installed snapshot and one projection; `WindowState`/`DetailView` own per-tab presentation/caches; no view owns snapshots.
- UI caches (`FlowCache` inside `FlowPane` per Detail tab, search state per open/closed session, selection surface per frame) hold owned rendered strings/doc lines, so they keep memory independent of snapshot lifetime until invalidated/cleared/closed. With revision-scoped shared snapshots this must become explicit (cache should not accidentally keep old revisions alive beyond policy).

---

## 4. Ownership and lifetime inventory

| Owner / type | Authoritative content | Sharing / duplication | Lifetime & disposal | Issues / risks |
|---|---|---|---|---|
| `Ingestor` (`session/mod.rs:216-365`) | Mutable `Session` accumulated from a stream; tail bytes; line counter; adapter state; optional sidecars | Owns its `Session`; no sharing with published snapshots except through clone | Dropped on `finish` or Reader stop; worker may outlive UI record briefly until join | Holds full active session while publishing cloned copies → peak ≥2 full sessions; `sidecars` shared only for playback |
| `Session` (`model.rs:338-376`) | Raw `raw_records`, deduplicated `content`, `activities`/`round`s/occurrences, `records`, `turns`, metadata, diagnostics | All owned; `semantic_projection: ProjectionCell` cache owned per snapshot but skipped on Clone | Owned by `SessionSource` variant or update slot; disposed on replacement/removal/reader finish | Deep clone per publish; projection reset on clone; mutable accumulator and immutable snapshot are the same type |
| `semantic_projection::SemanticProjection` (`projection.rs:119-158`) | Indexes/relationships/ownership/projected executions for one snapshot revision | Owned by `Session` OnceLock; no sharing across revisions; strings duplicated from session IDs; `ProjectedExecution` owns decoded operation strings/values | Built lazily, dies with session snapshot; invalidated on mutation/clone | Rebuilt fully per revision; eager operations analysis; operations materialize clones; includes a `gev:` source-prefix rule |
| `app::Projection` (`workspace.rs:1385-1455`) | `wall_ids`, `wall_groups`, `WallProjection` (bricks/groups/actions/slots), `Context` (rows/input lines/first_round/references), `live_id` | Owned by `SessionRecord`; duplicate IDs/rows vs semantic projection; rebuilt from snapshot every `reproject` | Kept for record lifetime; replaced on reproject; dropped on record removal | Full rebuild on every sync; `wall_groups` redundant; Context owns input line vector per round; first_round duplicates retention knowledge |
| `ContextOccurrence` / `Context` (`access.rs:394-474`; `context.rs`) | Round-specific input/output occurrence view; Context row index and origin/prior semantics | `ContextOccurrence` is a borrowed Copy view over `Session`; `Context` owns its rows/lines/`first_round`; `origin()`/`prior()` rescan activities on demand | Views are call-scoped; Context owned by Projection | `prior()` mismatch; per-call O(session) scans; origin scan per call |
| `SessionRecord` / `SessionSource` (`workspace.rs:1485-1922`) | `SessionId`, source variant (`Demo/Static/Recorded/Loading/Live`), recording key, installed snapshot/playback/reader, projection, revision | Owns exactly one session's resources; loading `PreparedRecording` moved into record; live reader owns mutable accumulator while record owns installed | Stable SessionId for record lifetime; removal drops source, snapshot, projection, reader join | `recorded session` prefix and `finalized` handling can discard/rebuild full state; `installed_snapshot` clone on follow |
| `LiveBinding` / `Reader` / slot (`workspace.rs:2042-2208`; `live.rs`) | Path, harness string, shell association, lifecycle status, reader, installed snapshot/native id | Reader owns mutable Ingestor; slot owns latest Update; binding owns installed snapshot | Reader thread joined on drop; snapshot stays after reader ends/disconnects | Clone-per-publish; no revision delta/shared content; projection rebuild occurs in UI after install |
| `LoadingSession` / `PreparedRecording` (`loading.rs`, `workspace.rs:1932-1990`) | Loading request/path/phase; prepared playback+snapshot+projection | Worker owns prepared resources then transfers; record owns stable identity/phase | Replaced/cancelled/dropped; worker cancellation tokens | Good atomic-install precedent; projection is built on worker but only recorded-load path uses it |
| `Playback` (`playback.rs:55-67`) | Original bytes, normalized time records, sidecars, optional prefix `Ingestor`, finalized Session | Owns bytes/records; shares sidecars Arc; prefix and finalized both contain session data at different times | Owned by RecordedSession until record removed/closed; rewind drops finalization and rebuilds | Memory holds full bytes + finalized/prefix; backward seek replays from zero; export reimports file when prefix active |
| `DetailSettings` / per-view state (`detail_settings.rs`; `app/detail.rs:47-340`) | Global persisted section/summary/flow policy; per-view scroll, expansion, reveals, focus, Flow cache | Settings cloned into FlowDocKey/DocumentKey; expansion BTreeMap cloned for cache keys; FlowCache owns rendered docs/lines | DetailView owned by WindowState tab; caches cleared/reset on target/mode replacement or tab close | Key construction clones maps repeatedly; ordinary Detail no doc cache; Flow holds rendered whole-place docs |
| `Document` / `Block` / `Body` / Markdown String (`document.rs`, `execution.rs`, `markdown.rs`) | Owned presentation blocks and rendered output for one request | Each layer clones payload text; Markdown output owns final text; no borrowing from Session | Temporary per draw/request unless cached in Flow/selection/copy; dropped after use | Copy amplification; eager hidden/collapsed text; section keys positional; duplicate builders/metadata paths |
| `DetailSurface` / `Selection` / search state / clipboard (`selection.rs`, `app/search.rs`, `app/detail.rs`) | Rendered row/cell mapping and logical lines; selection anchors/text; search results/snippets/lookup; pending Markdown copy | Ordinary Detail stores cloned `logical_lines` and rows per frame; Flow stores only visible rows and resolves offscreen via cache; search clones result section paths/snippets; clipboard owns full Markdown String | Selection lives in App until cleared; surfaces rebuilt every draw; search state lives until closed/evicted; clipboard pending consumed next draw | Frame-sized allocations; selection resolution rebuilds docs/places on demand; cache should be revision-aware |
| `DemoSession` / `Answer` (`workspace.rs` Demo, `ui.rs:3741-3785`) | Synthetic demo events and question answer | Demo owns generated data; Answer tab re-renders `data::Answer` each frame; not a session document path | Owned by demo SessionRecord; viewport keyed by tab | Separate prototype path; should not be conflated with imported session Answer semantics in Q5.2 |

---

## 5. Document construction and consumer inventory

### 5.1 Current document types, blocks and policies

- **Logical document:** `Document { blocks: Vec<Block> }` (`src/session/document.rs:223-224`).
- **Blocks:** `BlockKind::{Section, Summary, ExecutionOutcome, Metrics, Field, Text, Message, Command, Code, Diff}` (`document.rs:181-212`); `Block` carries `reveal`, `gate`, `collapsed`, `section_key`, `section_kind`, `section_depth`, `exec_tag`, `progress_record`, `origin` (`document.rs:208-221`). `origin` preserves pre-settings block position for highlight mapping.
- **Section kinds:** 31 `SectionKind` variants (`src/detail_settings.rs:10-110`) including harness-flavoured `NativeExpression`, `UnsupportedArguments`, `PollWriteStdin`, `PollWait`, `Question`, `Approval`, `Sleep`, `Write`, `RecoveredCommand`, `OriginalInvocation`; configured globally via `DetailSettings` plus per-view expansion/reveals. `SectionState::{Hide,Fold,Open}`; persisted config names must stay compatible.
- **Builders in `src/session/document.rs`:**
  - `content(session, SemanticActivity)` — message/model/tool/shell/files/generic content; dispatches into full renderers.
  - `action(session, ActionGroup)` — correlated tool + observed shell invocation, one brick.
  - `inference(session, InferenceGroup)` — grouped model round with inputs/Previous Context/reasoning/outputs/related.
  - `round(session, RoundResource)` — inference-oriented Round Detail around consumed inputs, outputs, children/executions/final answers; uses compact renderers.
  - `session_overview` / alias `supplementary` — session summary + folded supplementary activities.
  - `round_header` / `round_summary_lines` — header-only documents for fixed header rendering.
  - `supplementary_activities` — no-round evidence collection.
  - Helpers: `DisplayPolicy` (source-prefix harness thresholds, `document.rs:35-68`), `section_kind_for`/`message_section_kind`, `presentation_label`/`presentation_category` (provenance lookups via `raw_records`), reveal specs/gates, compact/full renderers, formatters.
- **Markdown builders/wrappers in `src/session/markdown.rs`:**
  - `MarkdownSerializer::{activity, activity_content, execution, context, context_round, context_round_content, context_occurrence, context_occurrence_content, transcript}` (`markdown.rs:24-195`).
  - Content wrappers: `activity_content_with_expansion` (dead), `activity_content_with_settings`, `grouped_content` (test-only/dead-marked), `grouped_content_with_expansion`, `grouped_content_with_settings`, `grouped_activity`, `supplementary_content_with_expansion` (dead), `supplementary_content_with_settings` (forwarder), `session_content_with_settings`, `supplementary_document`, `round_content_with_expansion`, `round_content_with_settings`, `round_document_activity`, `action_content_with_expansion`, `action_content_with_settings`, `action_activity`, `transcript_with_settings` (`markdown.rs:1234-1694,1205`).
  - Separate Markdown context serializers `write_round`, `write_round_occurrence`, `write_occurrence_document`, `write_retention_fields`, `write_occurrence_content` (`markdown.rs:1696-1880`), independent of terminal Context Detail input rendering.
  - Metadata/evidence/relationships serializers `write_activity_metadata`, `write_activity_body`, `write_relationships` (uses `session.execution_order()` per activity), `write_occurrence_fields`, `write_semantic_content` (calls `document::content`), response timing serializer, transcript header/turn/round/fallback.
- **Terminal wrappers in `src/execution.rs`:**
  - `detail`/`playback_detail` (mostly test/probe helpers), `content_playback_detail_interactive`, `content_playback_detail_with_settings`, `grouped_playback_detail_interactive` (caller-less), `grouped_playback_detail_with_settings`, `action_playback_detail_with_settings`, `round_detail_with_header`, `supplementary_playback_detail_with_settings`, `input_detail`, `metadata`, `round_metadata`, `action_metadata`, `grouped_metadata`, `supplementary_metadata`, `session_metadata`, `execution_timing`, `file`/`target`, `session_progress`, section/timing helpers.
  - `Body` renders `Document` to `Vec<Line<'static>>`, `LineMap` source mapping, `DetailSection` list; applies reveal clipping/gating; uses `answer::render` Markdown parser for final/assistant message blocks (only Markdown parsing path).
  - `FlowCache`/`FlowDocKey`/`FlowWindow` (`execution.rs:438-1173`) composes places (Session overview + Round documents), namespaces section keys per anchor, adds Metadata section, applies settings, renders full place to lines, caches layout heights per width, retains included docs.
- **Search structures:** `SearchResource::{Overview,Round(id),Activity(id)}`, `SearchResult` with revision/resource/turn/round/section path/block index/char offsets/snippet/highlight (`app/search.rs:19-68`); `SessionSearchState`; `scan_document` visibility gate over reveal specs, stack section traversal, `block_text` clone, case-insensitive matching, snippets.
- **Copy/selection structures:** `DetailDocKey` (session/revision/flow/width/target/settings/metadata/expansion/reveals), `DocPosition` (place, order, line, char), `DetailSurfaceRow/Cell`; `Selection::render_detail` uses visible rows; `resolve_detail_selection_text`/`extract_flow_detail_selection_text` rebuild only needed lines; `detail_copy_markdown_selected` builds Markdown on demand including metadata variants.
- **Presentation policies:** `DetailSettings` (summary fields, execution fields, section states, flow), `DisplayPolicy` (harness collapse thresholds), per-view expansion/reveals, Flow metadata section, reveal `RevealUnit::{Text,Output,Lines}` and optional record-line gating, search highlight/current match, transcript `<details>` fold preservation (`write_transcript_document`), copy summary lines (`detail_copy_summary`).
- **Legitimate consumer-specific transformations:** playback reveal clipping/pacing and gates; terminal style/palette/line wrapping/selection hit mapping; interactive disclosure/focus; transcript `<details>` folded-section serialization, turn headings and transcript header fields; evidence export complete forensic metadata/evidence/relationships/raw; search snippet/highlight and section landing; answer.rs Markdown styling; Flow place composition/anchors and bounded window.

### 5.2 Actual construction paths

| Consumer | Path (source) | Sharing / independent reconstruction |
|---|---|---|
| **Ordinary Detail** | `ui::draw_detail_content` (`ui.rs:4460-5350`) resolves `detail_id`/`detail_input`; for Round uses `execution::round_summary_lines` + `round_detail_with_header` (`execution.rs:2041-2090`); for other imported targets dispatches `action_/grouped_/content_playback_detail_with_settings` based on `record.projection().wall.action/group`; `Body::document` renders; metadata appended lazily via `append_metadata_section` calling `execution::round_metadata`/`action_metadata`/`grouped_metadata`/`metadata`/`input_detail` (`ui.rs:4980-5310`); search highlights via `detail_search_highlights`; `draw_detail_text` wraps/highlights/builds hit surfaces (`ui.rs:5629-5900`). | Uses `Document` builders + Body. Rebuilds logical doc and rendered lines every frame unless Metadata collapsed; clones lines for height/paragraph/logical_lines; metadata builders and Markdown metadata serializers are parallel implementations. Round builds once per frame (fixed header + body). Context inputs use `execution::input_detail`, not `Document`. Demo events use separate output lines. |
| **Flow Detail** | `prepare_flow_draw` (`app/detail.rs:905-1230`) builds `FlowContext`, resolves place/scroll/search jump/section target, calls `FlowCache::prepare_window`; `FlowCache::build_doc` (`execution.rs:707-770`) builds `session_overview` or `round`, namespaces keys by anchor, pushes metadata section with lazily expanded metadata, applies settings/reveals, renders via `Body`; `prepare_window` (`978-1158`) collects only visible lines/maps/sections from included docs and retains included docs. `draw_flow_detail` (`ui.rs:5320-5490`) highlights and paints, builds selection surface. | Reuses overview/round builders and Body; duplicates doc/metadata composition with ordinary Detail (metadata section + anchor namespacing); caches rendered lines/docs per place but rebuilds whenever `FlowDocKey` changes; not used for pinned/Context/Metadata. Whole place doc built/rendered even if viewport shows one row or content is folded. |
| **Pinned Detail & Answer** | Pinned Detail is ordinary Detail with `detail.pinned` target; Flow is disabled when pinned (`prepare_detail` sets `flow_setting && pinned.is_none()`, `app/detail.rs:1239-1282`; `prepare_flow_draw` returns false if pinned). `detail_id` resolves pin independently of wall/following; missing target stays unavailable. Answer tab (`ui.rs:3741-3785`, `app/detail.rs:2095-2155`) reads `DemoSession`/`data::Event` question and renders `data::Answer` through `answer::render` with its own viewport; it does not use `Document` or `Session` access. | Pinned uses same builders/Body; independent pin/follow state preserved. Answer is a separate prototype/demo renderer, not a session document consumer; no current session final-answer Answer tab uses Document. |
| **Round / Turn / Execution presentation** | Round wall uses `Projection.wall_ids` (round activity IDs) for slots and `wall_groups`; Round Detail uses `document::round`; Execution wall uses `WallProjection.bricks/groups/actions/slots`; Execution Detail uses `document::content`/`action`/`inference` depending grouping. Turn presentation exists in `TurnResource` (state/counts/usage/final answers/requests) and transcript headings/totals (`write_transcript_turn`), but there is **no `document::turn` logical document or Flow Turn place**. | Shared hierarchy/projection and Document builders; round vs inference are parallel compositions over model rounds; execution operation renderers have full and compact families (`render_operation` vs `*_compact`); Turn metadata/provenance has no shared logical document path. |
| **Context presentation** | Context wall index `Context` (`src/context.rs`: rows/start/dot/input_lines/references/first_round; `Context::input` computes origin/prior) built in `Projection::build`. Context Detail (`ui.rs` + `execution::input_detail` at `execution.rs:2371-2450`) uses `Context::input`, `semantic_input`, renders metrics/retention/reference/content directly into `Body`/lines. Markdown Context paths (`markdown.rs:123-190,1696-1880`) independently render round/occurrence docs/retention fields using `ContextOccurrence::origin/prior`. Search ignores Context occurrences unless round document content includes them; search fallback uses wall/overview. | Two independent presentations of Context occurrence metadata/retention (`execution::input_detail` vs Markdown context/occurrence) and two retention computations (`Context::input.prior` vs `ContextOccurrence::prior`); no shared `Document` builder for Context occurrence/round; Markdown context export is a parallel serializer. |
| **Search & result navigation** | `run_session_search` (`app/search.rs:660-690`) calls `search_session` on installed snapshot at revision; builds overview + all Round docs (or no-round wall fallback), scans with `scan_document`, collects `SearchResult`; `navigate_to_search_result` sets target/Flow place/section path/reveal focused (`search.rs` navigation + `detail.rs` flow search match); `search_highlights_for` maps results to `block_index` + char offsets; `FlowCache::match_row` maps block/map to visual row; ordinary Detail uses `MatchTarget` and `LineMap`. | Shares `Document` builders and `block_text`, but rebuilds every doc per query, clones text and allocates lower-char vectors, duplicates visibility/gating logic vs Body, relies on pre-settings `block_index` ↔ filtered `origin` alignment and positional section keys. No persistent index (appropriate default); no source-position map beyond block ordinal/char offset. |
| **Text selection & clipboard copy** | Selection gesture uses `DetailSurface` rendered rows/cells (`selection.rs`); Flow selection resolves offscreen text via `FlowCache::selection_lines` rebuilding place doc; ordinary Detail stores `logical_lines` from rendered lines; `resolve_detail_selection_text` extracts range. Clipboard Copy (`detail_copy_markdown`) resolves target and rebuilds Markdown via `detail_copy_markdown_selected` (round/action/grouped/content/context/supplementary/activity metadata variants + summary header); text copy uses selection text then next draw clipboard. | Copy shares document builders/serializers with export, but dispatch is repeated independently in `ui.rs` draw, `detail.rs::detail_sections`, `detail.rs::detail_copy_markdown_selected`, `detail.rs::open_imported_file`, and search resource classification. Selection logic shares rendered line/map structures; ordinary Detail duplicates full logical lines each frame. |
| **Transcript export** | `app/export.rs:137-164` resolves `installed_snapshot` else re-imports path when playback; `transcript_with_settings` (`markdown.rs:1205-1233`) writes header, overview doc (applied preserving fold), navigates `access().turns()` emitting turn headings and each Round doc once in unique order, fallback for no rounds; `write_transcript_document` preserves folded sections as HTML `<details>`, `write_block` writes Markdown. | Reuses overview/round `Document` builders + one Markdown serializer; has independent transcript header (`write_transcript_header`) and turn heading/totals formatting; does not use metadata/evidence sections; live uses one snapshot borrow, but playback-prefix export reconstructs full file. |
| **Complete evidence export** | `app/export.rs:188-201` → `SessionAccess::markdown_execution()` → `MarkdownSerializer::execution` (`markdown.rs:55-122`): header, diagnostics, rebuilds `wall_projection`, iterates execution order activities skipping absorbed commands, `action_export_body` or `write_activity_body` (metadata + `write_semantic_content` → `document::content` → `write_document`, Evidence occurrence fields, relationships). | Reuses `document::content` for semantic bodies but has parallel metadata/evidence/relationships writer vs terminal `metadata`/`round_metadata` etc.; calls `execution_order()` per activity in `write_relationships` and materializes operations per activity in metadata provenance; includes wall projection/rebuilt docs per activity. `context` serializer is separate and not used by evidence export. |
| **Playback with partial reveal** | `Playback::age(line)` (`playback.rs:352-360`); `Reveal` (`execution/reveal.rs`) gates blocks via `RevealGate` and clips `RevealSpec` lines per frame; `Body::document` checks gates and animates reveal groups; search visibility uses `execution::reveal_complete`; `FlowDocKey` includes `FlowRevealKey{open,playing,elapsed_ns,rate}` (`execution.rs:429-471`), so visible place docs rebuild while playing; ordinary Detail rebuilds every frame and clips. Playback prefix is a separate `Session` built incrementally in a fresh/retained `Ingestor`; `mode`/renderer gates preserve un-revealed content. | Reveal semantics are shared between Body and search (`Reveal::complete`), but playback drives full document rebuild and full place render every frame when `FlowRevealKey` changes. Logical document does not need to change when only reveal progress changes; splitting reveal from document identity preserves boundaries while allowing plan reuse. |

### 5.3 Specific document construction findings

- **Owned text vs content references.** Every `BlockKind` text-bearing variant owns `String`/`Vec<String>` copied from semantic content (`document.rs:181-221,693-1700`). Semantic views mostly borrow (`Data`/`Part` use `Cow`, `semantic/tools.rs:9-35`), but operations materialization clones decoded/raw strings (`operations.rs:5340-5458`). Markdown and terminal output clone again. There is no `ContentRef`/slice/borrow-based block for text payloads, despite content IDs already providing stable references.
- **Repeated context/tool-result payloads.** The same `content` entry is rendered in multiple rounds' inputs (`round.inputs`) and in activity details; `document::round` renders only consumed inputs, but `document::inference`/content and `document::inference` Previous Context may render same retained content; Markdown context export emits every occurrence content (`write_round` calls every input/output). Since blocks own text, repeated rendering re-copies huge tool outputs; a reference-based design can materialize only the requested output while retaining identical evidence.
- **Eager hidden/collapsed construction.** `document::round`/`inference`/`content`/`session_overview` build all section blocks and text before `apply_detail_settings_mode` (`document.rs:492-593`) hides/folds them. Flow applies settings after full `build_doc`; Body skips collapsed blocks only after building them. `session_overview` eagerly walks/renders every supplementary activity into nested documents (`document.rs:4235-4274`) before fold filtering. Metadata is now lazy in UI for ordinary Detail (`append_metadata_section` closure) and only built expanded in Flow, but Markdown evidence/copy metadata paths still materialize complete metadata/evidence eagerly.
- **Metadata construction and provenance.** Three separate metadata/provenance families exist: terminal `execution::metadata/round_metadata/grouped_metadata/action_metadata/supplementary_metadata` (`execution.rs:2109-2335,2451+`); Markdown `write_activity_metadata`/`write_occurrence_fields`/`write_relationships` and `round_document_activity`/`grouped_activity`/`action_activity`/`supplementary_document` (`markdown.rs:447-820,1290-1694`); and Flow/body metadata section lines (`execution.rs:542-607,707-750`). Provenance query `recovered_command_provenance_for` scans/materializes operations for each activity without an indexed reverse map, and `write_relationships` calls `session.execution_order()` per activity (O(A²) with timestamp parsing).
- **Section identity and disclosure.** Keys are assigned by `Document::assign_section_keys` as `"{title}\u{1f}{count}"` over the built document; Flow prepends anchor via `namespace_section_keys`. Repeated same-titled sections can be renumbered by live growth/reorder; disclosure state is keyed by these keys in `TextViewport` and included in Flow/Doc/selection keys. Metadata uses fixed `Metadata\u{1f}1` / anchor-qualified key. Progress sections are numbered from revision projection, stable under growth, but their title contains number; semantic identity would be better separated from display label. Search result navigation prefixes keys by Flow anchor (`search.rs:471-493`), duplicating namespace knowledge.
- **Markdown construction/parsing/wrapping.** Markdown serialization builds a full `String` via `write_*` helpers, no parse of exported Markdown (except `<details>` creation). Terminal Detail parses Markdown only in `answer::render` for FinalAnswer/Assistant message blocks (`execution.rs:1386-1402`, `src/answer.rs`), and wraps rendered lines both in `Paragraph` and manual `wrapped_rows`/`line_count` for hit/selection mapping (`ui.rs:5629-5900`, `execution.rs:286-416`). `wrapped_rows` re-slices each visible line repeatedly for layout heuristics and selection surfaces.
- **Search indexing/source mapping.** No persistent index; `SearchResult` stores block ordinal + char offset in `block_text`. `scan_document` recomputes visibility from reveal state, creates lower-case char vectors per block, clones section path per match, and relies on `Block.origin` during later filtering/rendering. Reference-based blocks can expose borrowed block text and a stable source mapping without changing hit semantics; a persistent search index is not required.
- **Interactive vs exported documents.** Interactive Detail has playback reveal, per-view disclosure, search highlight, fixed header/file link, selection surfaces, Flow bounded composition, and metadata section; transcript omits metadata/evidence and preserves folds as `<details>`, adds turn headings/header; evidence export is chronological with metadata/evidence/relationships/raw and ignores settings/reveal; copy is either compact semantic doc (with summary prefix) or full metadata doc. These are legitimate consumer-specific differences, but the underlying *semantic* blocks/metadata/evidence should be built once by shared builders and formatted by separate sinks rather than each consumer re-deriving semantics.
- **Large individual documents.** Flow bounds places, not work inside a place: `build_doc` builds and Body renders an entire Round/session document even if a 3000-input round or giant tool output is mostly offscreen/collapsed. Ordinary Detail rebuilds whole doc/lines each frame. Reference blocks + lazy materialization would make a giant single place proportional to visible materialized content (except plan metadata/descriptors), preserving Flow's bounded-place guarantee while extending it to payload materialization.
- **`grouped_playback_detail_interactive`.** `src/execution.rs:1943-1963` is still marked `#[allow(dead_code)]`, has no callers anywhere in `src`/`tests`, and only forwards to `grouped_playback_detail_with_settings` with default settings. The production UI calls `grouped_playback_detail_with_settings` (`ui.rs:5131`). It is obsolete and should be deleted; unlike `playback_detail`/`content_playback_detail_interactive`, which are used by playback tests/probes, it has no test caller either.

---

## 6. Necessary versus accidental complexity

### 6.1 Necessary evidence retention vs accidental duplication

| Necessary (retain / preserve semantics) | Accidental (consolidation candidates) |
|---|---|
| Raw native rows and sidecar provenance for evidence inspection; content identity (SHA-256 `content_id`) for dedup and stable references | Storing full extracted payload subtree and native-field whitelist copies alongside the raw row where they duplicate the same Value; occurrence descriptor duplication (`role/content_id/reference/...` Strings) repeated across every round input |
| Per-round ordered occurrence membership and evidence (`recorded/inferred/ambiguous`), including repeated occurrences of same content; newly consumed vs retained context | Rebuilding the same occurrence graph per snapshot via deep clone; separate `Context.first_round` and `ContextOccurrence::prior` scan instead of one shared index |
| Stable activity/turn/round/execution IDs and associations/consumption/ownership evidence; explicit ambiguity/unresolved states | Recomputing activity ownership/ordering or resolving IDs by linear scan repeatedly; eagerly analyzing all Codex operation expressions per snapshot even when no consumer needs them (measure before delaying; do not sacrifice semantics) |
| Revision-scoped semantic projection as an index into canonical data (not copying payloads) | Rebuilding all revision projections on the UI thread on each publish; storing duplicate owned ID strings in `SemanticProjection`, `WallProjection`, `Context`, `Projection`; resetting projection by cloning Session |
| Immutable playback boundaries/reveal pacing; prefix/complete distinction; sidecar availability checks | Deep-cloning Session per publish; re-importing/reconstructing full recording for playback export; clearing finalized snapshot on rewind without sharing content; replaying from byte zero only because no checkpoints (optional later, not required) |
| Bounded Flow visible composition and selection-revalidated document identity | Whole-place eager text materialization/rendering for collapsed/offscreen content; ordinary Detail per-frame rebuild/clones; `logical_lines` duplicate per frame; Flow cache key cloning full settings/expansion maps every draw |
| Logical document semantics shared by Detail/copy/search/transcript | Owned copied block Strings and duplicate wrapper families (`*_with_settings`, `*_playback_detail*`, `*_with_expansion`, `supplementary_document` vs overview); parallel metadata/provenance/context serializers; repeated target dispatch; duplicate formatters |
| Settings as disclosure/filter post-policy; transcript `<details>`; evidence/transcript distinct semantics; search snippets/reveal gating | Source-prefix harness detection in `DisplayPolicy`/`projection`/`response` and hardcoded "Codex expression" labels in canonical layers; operation JS parser inside shared model coupled to `codex::decode_js_string` |
| Durable search result revision/resource/section/position key and selection invalidation by revision/settings/target | Positional title+ordinal section keys that change on same-title insertion; recomputing block text clone/lower-char vector per search block; per-activity O(N) relationships/provenance scans |

### 6.2 Existing abstractions that can be consolidated vs legitimate ones

**Consolidate:**

- One semantic content/evidence store + revision handle, one projection bundle per revision, one publication path for loading/live/playback.
- One logical document plan per resource/target with reference blocks; one presentation pipeline (settings/fold/reveal/policy) and two sinks (terminal body + Markdown serializer) plus search reader. Shared Context occurrence/round document builder; shared metadata/evidence/provenance document builder reused by Detail Metadata, Markdown metadata copy and evidence export.
- One target/resource resolver used by draw, Flow, sections, copy, metadata and search navigation; one stable section identity (`SectionKind` + semantic resource identity) used by document, cache keys, search paths and disclosure.
- One ID index (`activity_by_id` built/maintained once per revision) and one execution-order/children reverse index; one retained-occurrence first-round index; shared formatters.
- One Flow/render cache key with separated logical-document identity (revision/resource/settings/expansion/palette) from temporal reveal state and layout width.

**Keep consumer-specific:**

- Terminal styles/palette/wrapping/hit rectangles/selection surfaces and Markdown rendering of assistant messages (`answer.rs`).
- Playback reveal clipping/gates and `FlowRevealKey` temporal behavior (must still clip at the same units/records).
- Scope of transcript vs complete evidence: transcript headers/turn headings/`<details>` folded sections and no forensic Metadata; evidence chronological metadata/raw provenance; copy summary prefix/metadata expansion behavior.
- Flow place sequence/anchors and bounded window retention; pinned vs following view independence; Context wall rows/token sampling; search snippet/highlight and navigation; Answer demo renderer.
- Distinct `Document` builders for Content/Action/Inference/Round/Overview/Context because they represent different semantic resources; not every compact/full branch should be deleted if output differs, but shared formatting primitives/policies should replace duplicated logic.

### 6.3 Earlier Q4-ARCH review revalidation

Already addressed at HEAD: per-document `number_progress` O(session) scan (now projection `progress_numbers`, `projection.rs:130-137`); palette missing from `FlowDocKey` (now included); eager non-Flow metadata lines and double Round header build (now lazy/one build via `round_detail_with_header`); duplicate ownership recomputation in wall projection (now reads `SemanticProjection.ownership` in `group.rs:500-510`); transcript/search/Flow/settings/operations features now exist. Still valid at HEAD: deep `Session::clone` per publish; full projection rebuild per sync; occurrence/history duplication; eager operations analysis for all executions; source-prefix harness policy and Codex-specific operation/response/timing coupling; parallel wrapper/metadata/context families; positional section keys; linear resolve scans; repeated `execution_order`; owned document text copied again into terminal lines. Newly identified in this audit: evidence export O(A²) relationships and O(A×executions×operations) provenance materialization; playback export full re-import; `ContextOccurrence::prior()` mismatch/scan; `detail_sections` doc rebuild; per-frame line clones; search block text/lower-char allocation; `grouped_playback_detail_interactive` dead helper.

---

## 7. Alternative architecture comparison

### A. Targeted consolidation within the existing architecture

- **What disappears:** dead/caller-less wrappers (`grouped_playback_detail_interactive`, unused `*_with_expansion`/forwarding wrappers); duplicate context metadata serializers (unify `execution::input_detail` and Markdown context occurrence through a shared builder); duplicate metadata/provenance formatters; repeated O(N) scans in evidence export (`write_relationships` uses projection reverse index; provenance indexed once); `ContextOccurrence::prior` scan after correctness fix; `wall_groups` redundant vector; some duplicate formatters. Documents could be partially reference-based only if Session remains borrowed per request.
- **Required new types/boundaries:** only small helpers (`SectionKey`/formatting module, projection reverse maps for children/recovered provenance); still one mutable-owned `Session` and deep clone publication. If text refs are introduced here, cached Flow docs cannot borrow without a lifetime/Arc handle, so A tends to keep owned rendered caches.
- **Ownership/lifetime:** unchanged; Reader holds accumulator + publishes cloned Session; UI installs and reprojects on UI thread; playback keeps bytes + session copies; caches own rendered strings.
- **Allocation/copy behavior:** document/export/search allocation drops substantially; key O(N²) scans removed; **session-sized clone (106 ms/+116 MiB) and full projection rebuild remain**, and UI install/disposal remains ~48 ms plus projection work.
- **Cache/invalidation:** existing keys; ordinary Detail still rebuilds; Flow cache semantics unchanged.
- **Live/playback:** no improvement to live publication/memory/projection; playback still full replay/export reimport; responsiveness remains dependent on moving projection work separately (not part of A).
- **Harness compatibility:** string/source-prefix coupling remains; future adapters still duplicate plumbing; configurable presentation profiles not cleanly separated.
- **Migration risk:** low-to-medium, incremental and test-friendly.
- **Verification:** existing fixtures/golden docs plus focused export/search/selection tests. **Verdict: insufficient for Q5** because it leaves the largest ownership/publication cost and blocks reference-based document caches; A is useful only as a subset of Q5.2 slices.

### B. Shared immutable session content with revision-scoped semantic projections and reference-based logical documents

- **What disappears:** deep `Session::clone` per live update; `ProjectionCell` reset-on-clone lifecycle; duplicate full snapshot copies between Ingestor/Reader/slot/installed/playback; UI-side full `reproject` + lazy semantic rebuild path for live installs; duplicate `wall_ids`/`wall_groups` and other redundant ID copies; owned payload copies in `BlockKind`/Document-to-Line copies; parallel wrappers/dispatches/context/metadata builders; `Playback` export re-import workaround; `grouped_playback_detail_interactive` and dead wrappers; positional section key generation where stable semantic identity exists; O(N²) export relationships/provenance and per-call `prior` scans.
- **Required new types/boundaries:** immutable `SessionData`/content+evidence store with stable content/occurrence references and chunked/COW activity storage; `SessionBuilder`/freeze boundary (internal to Ingestor); `SessionRevision` with revision id + `Arc` data + revision-scoped `SemanticProjection`/presentation projection; prepared-revision publication type shared with loading/live/playback; `DocumentPlan`/reference-based blocks + stable `SectionId`; `PresentationProfile`/`PresentationContext`; revision-aware document cache key.
- **Ownership/lifetime:** Workspace owns latest `Arc<SessionRevision>`; Ingestor owns mutable builder sharing immutable chunks from previous revision; old revision usable by UI/caches until no references remain; projections/doc descriptors reference revision content by IDs/borrowed views; terminal/Markdown sink owns only materialized output; caches hold `Arc<SessionRevision>` or key revision + owned compact rendered page, released on replacement/tab close. No self-referential borrows: caches hold `Arc` or resolve refs against borrow passed in at render time.
- **Expected allocation/copy behavior (hypothesis, to measure):** publication copies only changed record/page/occurrence descriptors and bumps Arcs rather than 116 MiB; payload evidence stored once with references instead of triple extraction; document plans allocate small descriptors/strings only; Detail/Flow/transcript/search materialize only content actually emitted/visible; O(N²) scans eliminated by indexed projection; projection rebuild still O(session) in first Q5.1 unless later optimized/off-thread, but no longer on UI thread and no duplicate snapshot.
- **Cache/invalidation:** cleaner: revision id is the only content invalidation boundary; semantic/wall/Context projections attached to revision; document plan invalidation by revision/resource/settings; Flow/Detail cache separates plan identity from temporal reveal/width; old revision invalidation automatic by Arc drop/eviction. More type plumbing but less ad hoc clearing/cloning.
- **Live/playback implications:** Reader/builder publishes prepared revision from worker; UI swaps pointer atomically (same pattern as loading). Coalescing latest-wins remains; latest installed revision always semantically complete (incremental policy preserved). Playback streaming uses same builder/revision path for prefix; finalized revision retained for transcript/evidence export while playing prefix; backward seek still replays bytes unless future checkpoints added (not required now); reveal remains presentation-only.
- **Harness compatibility:** strong if content/evidence/revision/doc types are adapter-neutral; adapters write canonical records/content refs into builder; Codex operations/response timing and source-prefix policy move behind explicit adapter/profile seams; future adapters and configurable presentation profiles don't affect ownership/document layer. Does not itself require designing adapters.
- **Migration risk:** high-ish because public `Session` model/clone semantics and many internal call sites/tests change; lifetimes/Arc sharing must preserve exact IDs/evidence/order/serialization and incremental-vs-import equivalence. Mitigated by staged slices and golden fingerprints.
- **Verification:** full-session equality/fingerprint matrix across fixtures and 45/171/535 recordings (content/raw/activities/turns/rounds/projections/doc outputs, incremental vs import, live growth vs static), memory/time probes under Q4-P7c methodology, ownership/lifetime/drop tests, playback/reveal/selection/search/export regressions.
- **Verdict: recommended.**

### C. More substantial restructuring

- **What disappears:** could replace `Session`/`SessionAccess`/`Document`/`Projection`/adapter dispatch with a generic event-sourced engine, canonical typed evidence model and adapter trait/capability registry; custom document compiler and per-harness profiles; drop or reinterpret legacy section kinds/config.
- **Required new types/boundaries:** universal event/content/evidence schema, persistent/chunked store abstraction, adapter/capability traits, watcher/catalog trait, generic rendering/serialization engine; migration of all existing semantics and persisted preference vocabulary.
- **Ownership/lifetime:** potentially ideal (one shared store, borrowed views), but much larger API/lifetime redesign.
- **Allocation/copying:** similar or better than B in theory; no guarantee—larger IR/indirection may add overhead and risk.
- **Cache/invalidation:** can be clean, but rewriting all revision/selection/search/Flow caches against new types increases surface.
- **Live/playback:** can support it, but must re-prove all incremental ingestion, evidence/ambiguity, compaction/history, reveal and nonblocking loading semantics already accepted in Q4.
- **Harness compatibility:** best long-term, but can be achieved incrementally in B without replacing canonical model; Q4-ARCH already judged the current spine sound.
- **Migration risk:** very high; broad semantic regression risk; no evidence current architecture blocks a coherent Q5 solution.
- **Verification:** far larger equivalence and migration matrix; likely requires new adapter test harness.
- **Verdict: not justified.** Only revisit if B uncovers a required future harness adapter whose recording model cannot be represented by canonical evidence/content refs (e.g. non-append-only/database source); even then scope around ingestion, not the whole document/view stack.

---

## 8. Recommended target architecture

Adopt **B** in two coherent halves matching Q5.1/Q5.2, with a separate correctness prerequisite. The design preserves the existing six concerns with explicit boundaries:

```
Native harness decoding        session/codex.rs, session/gev.rs (+ future adapters)
      │ canonical records/content/evidence
Canonical semantic data        SessionData (immutable shared content/evidence/occurrence store)
      │ frozen revision
Semantic relationships         RevisionProjection {
                                 semantic: SemanticProjection,
                                 wall: WallProjection, context: Context,
                                 retention/index/provenance indexes
                               }  built per revision, off UI thread
      │ borrowed resources + stable IDs
Logical document construction  DocumentPlan/Block descriptors referencing revision content
                               (content/ordinary/action/inference/round/overview/context)
      │ section identity + settings/fold policy
Presentation policy            PresentationProfile (harness defaults) + DetailSettings + per-view state
      │ consumer request (target/resource, reveal, width, palette)
Consumer output                terminal Body/Flow window | Markdown copy/export | search scan | selection
```

### Q5.1 target (ownership/publication)

- Split mutable accumulation from immutable publication: `Ingestor` owns a `SessionBuilder`; a published `SessionRevision` owns an immutable `Arc<SessionData>` (shared content/evidence/occurrence/activity chunks) and a `revision` id. Freezing a revision shares unchanged chunks/content/evidence with the previous revision; only changed records/pages are allocated. No `Session::clone` on publication.
- Move `SemanticProjection`, `WallProjection`/`Context` (and any retained/indexed metadata) into the `SessionRevision` prepared alongside the snapshot. Build them on the worker that already reads/interprets a recording (recorded loading already does this; live reader/pipeline does it off the UI thread), then publish one `PreparedRevision`/`Arc<SessionRevision>` via a latest-wins slot. `Workspace::install_prepared` and live install use one atomic path; `sync_session` only reindexes views/keys, never rebuilds projections.
- Keep coercing projection work to be revision-scoped and bounded to off-UI operations; do **not** assume incremental projection in Q5.1. Full projection build remains O(session) until measured, but it runs off UI and over shared data; future incremental projection can be evaluated separately. Avoid building operations unnecessarily only if equivalence/error semantics are preserved (not required for first slice).
- Replace redundant projection data with shared/derived indexes: one activity-ID index and execution-order/children/provenance index; `wall_ids` derived from rounds; remove `wall_groups`; `Context` rows reference round activity indices/IDs; retention first-round computed once and shared with `Context::input`/`ContextOccurrence::prior` after correctness fix. Keep evidence semantics and ambiguity exact.
- Playback uses the same revision freeze path for prefix snapshots; retain complete finalized revision for export; eliminate playback-prefix re-import for transcript/evidence. Keep bytes/records/sidecars required for scheduling/rewinds (checkpoints are optional follow-up).
- Explicit revision identity on every published snapshot; caches/doc/results/selection keyed by revision; old revision disposed when no owner/cache references it. Keep `SessionId` monotonic and all activity/turn/round/execution IDs byte-identical.

### Q5.2 target (document construction/presentation)

- Define a **logical document plan** independent of ownership copies and settings/reveal:
  - Blocks reference revision content via stable content IDs/occurrence references/record slices and small owned labels/field descriptors; no payload `String` copies in builders.
  - Section identity is stable semantic identity (`SectionKind`/resource ID/occurrence or operation identity within the resource), with display labels separate; Flow namespaces/anchors derived once. Keep existing rendered layout/key behavior where tests require it, adjust state keys with an explicit migration/verification decision.
  - Builders: `content`, `action`, `inference`, `round`, `session_overview`, plus `context_occurrence`/`context_round` and a shared metadata/evidence/provenance builder. One builder layer reused by interactive Detail, Flow, copy, context, search, transcript and evidence export.
- **Presentation stage** applies `PresentationProfile` + user `DetailSettings` + per-view expansion/reveals/focus + playback reveal state to produce only what the consumer materializes:
  - Terminal Body: materialize borrowed text into owned `Line<'static>` for visible/output lines, preserving style, source `LineMap`, section hit rows, wrapping and selection cells. Do not add hidden/folded payload lines to Body; folded sections stay headers unless expanded. Keep reveal clipping exactly at record/unit boundaries.
  - Flow: keep bounded place window and cached rendered layout, but separate logical plan/revision/settings/expansion/palette identity from temporal reveal and width; build materialized lines only for needed visible content where feasible (at minimum avoid rebuilding the logical plan on reveal ticks; materialize content lazily for collapsed/offscreen blocks). Preserve Flow anchors/order/jump/search/section behavior.
  - Markdown sink: stream borrowed blocks into output String/file writer; preserve transcript `<details>`, headers/turns, copy summary, metadata/evidence exact text. Metadata/provenance built by shared plan, not recomputed per activity/consumer.
  - Search reader: scan borrowed plan block text without cloning whole block strings; preserve visibility gates, section paths, block/char offsets, snippets, highlight mapping and revision invalidation. Remove repeated target/section namespace reconstruction.
  - Copy/selection: resolve target once (`DetailTarget` → resource + plan); extract logical lines/materialize only selected range; preserve metadata-vs-content copy and clipboard timing. Ordinary Detail should cache its plan/lines coherently with revision/settings/expansion/target or reuse the presentation pipeline state, avoiding per-frame rebuild/clones; Flow cache remains bounded.
- Move harness presentation policy out of builders: `PresentationProfile` (collapse thresholds/default section displays/labels) selected by explicit `HarnessId`/capability from adapter/session metadata, with `DetailSettings` layered as user preference. Neutralize "Codex expression" labels to generic native-expression text (or profile-provided label) without changing persisted config names unless owner approves. Isolate Codex operation parsing and response-timing derivation behind adapter-provided canonical data or a Codex-specific interpretation module; shared `operations`/`semantic` retain canonical types and generic fallback. This is a boundary requirement, not a new-harness implementation.
- Keep legitimate consumer-specific output formats and performance caches; no new database/index/persistent cache. Search remains on-demand per revision unless measurement later justifies otherwise.

---

## 9. Proposed type and module boundaries

### 9.1 Concrete target types (names indicative; not an implementation mandate)

```rust
// Canonical immutable revision data (session/snapshot.rs, session/content.rs)
struct SessionRevisionId(u64);                 // preserve monotonic revision semantics
struct ContentId(Arc<str>);                    // existing SHA-256 hex preserved as identity
struct OccurrenceId(u32/…)                     // position in immutable occurrence table
struct RecordLine(u32);
struct ContentRef { content_id: ContentId }    // or (record line + JSON path) for zero-copy evidence refs
struct OccurrenceRef(OccurrenceId)             // resolves to canonical occurrence descriptor
struct SessionData {                           // Arc-shared, immutable after freeze
    source: Arc<str>, session_id/thread_id/metadata,
    records: Chunked<Observation>,             // immutable pages/chunks, cheap clone
    raw_records: EvidenceStore,                // append-only pages; row payloads owned once
    content: ContentStore,                     // dedup values/refs; evidence payload not duplicated
    activities: Chunked<Activity>,             // copy-on-write only changed page/activity
    occurrences: OccurrenceStore,              // activity details + round inputs reference OccurrenceId
    turns, diagnostics, indexes...
}
struct SessionBuilder { /* Ingestor owns; COW over SessionData chunks */ }
struct SessionRevision {
    id: SessionRevisionId,
    data: Arc<SessionData>,
    semantic: OnceLock<Arc<SemanticProjection>>,   // built off UI thread or lazily per revision
    presentation: Arc<RevisionProjection>,          // WallProjection/Context/indexes
}
struct PreparedSession { revision: Arc<SessionRevision>, playback: Option<Playback>, ... }
```

- Builder/ingestion remains the only mutable owner; adapters continue reducing native rows into canonical activities/occurrences/content but return/insert content refs rather than cloning payload subtrees where possible.
- `SemanticProjection` keeps index-only records (activity indices, occurrence indices, round indices, turn ids/indices) and references `SessionData` for text/content; `ProjectedExecution` may keep decoded operation data as needed for evidence, but materialized operation views borrow and do not clone per document/export (`materialize_detail` should return borrowed handles or shared `Arc` pieces).
- `RevisionProjection` holds wall/context/retention/indexes and is built once per revision (prepared on worker for live/loading; playback prefix uses same freeze).
- `SessionRecord` owns `Arc<SessionRevision>` (plus playback/reader/lifecycle); `SessionSource` variants no longer each hold separate owned `Session` clones; `SessionId` remains application identity.

```rust
// Logical documents and presentation (session/document.rs, presentation.rs / session/markdown.rs)
struct SectionId { kind: SectionKind, resource: ResourceKey, ordinal_or_identity: ... }
struct DocumentKey { session: SessionId, revision: SessionRevisionId, resource: ResourceKey, ... }
struct DocumentPlan { blocks: Vec<BlockPlan> }
enum TextRef<'a> {
    Content { content: &'a Value/ContentRef, part_range: Range<usize> },
    RecordSlice { record: RecordLine, path/field },
    Computed(Cow<'a, str>),                    // small labels/decoded operation values
}
enum BlockPlan<'a> {
    Section { id: SectionId, title: Cow<'a,str>, depth, collapsed_default, kind: SectionKind },
    Summary(Vec<SummaryPart>), ExecutionOutcome(Vec<ExecutionPart>),
    Metrics(Cow<'a,str>), Field { key: Cow<'a,str>, value: TextRef<'a>, code },
    Text(TextRef<'a>), Message { role, parts: Vec<TextRef<'a>> },
    Command { language, script: TextRef<'a> }, Code { language, text: TextRef<'a> },
    Diff(TextRef<'a>),
    // reveal/gate/source-line metadata attached to plans
}
struct PresentationContext<'a> {
    profile: &'a PresentationProfile,
    settings: &'a DetailSettings,
    expansion: &'a BTreeMap<String,bool>,
    reveals: &'a BTreeSet<String>,
    focused: Option<&'a str>,
    reveal: Option<RevealState>,                // separate from plan identity
    palette: &'a Palette,
}
struct PresentationProfile { harness: HarnessId, collapse_thresholds, section_defaults, labels... }
trait DocumentSink { /* Body lines / Markdown String/Write / search scan / selection extraction */ }
```

- For cached Flow/Detail documents, avoid self-referential plan borrows by storing `Arc<SessionRevision>` alongside a plan keyed by revision (or materializing a compact owned rendered window only); plan builders borrow the revision during a draw and cache rendered lines by explicit key. Stored plans use stable `ContentId`/`OccurrenceId`/`RecordLine` refs, not Rust borrows, if they must outlive the borrow.
- `SectionId` must produce stable keys across live growth and Flow namespace; keep an explicit compatibility mapping if any persisted/test key contract changes. Disclosure state currently in memory belongs to view; persisted `DetailSettings` uses `SectionKind`, so semantic IDs preserve persisted semantics.
- `Playback` retains scheduling bytes/records/sidecars, owns a builder/prefix `SessionRevision` and finalized `Arc<SessionRevision>`; UI reads a selected revision handle. `Session::access()`/`SemanticActivity`/`SessionAccess` API can remain as borrowed views over `&SessionData`/`SessionRevision`; update external `Session` model packaging deliberately (owner decision in §12) rather than keep a permanent twin mutable/immutable model.
- `app::DetailTarget` resolution gets one resolver returning `ResolvedResource` (`Round`, `Activity`, `ContextOccurrence`, `Supplementary`, `Demo`) used by draw, Flow, sections, copy and search; `FlowCache` uses `DocumentKey` and `PresentationContext`; `detail_sections` reads cached plan sections rather than rebuilding a Document.

### 9.2 Module boundaries and where current coupling is cut

| Concern | Current boundary | Target boundary |
|---|---|---|
| Native decoding | `codex.rs`, `gev.rs` isolated for record parsing, but `mod.rs` chooses `Option<codex::State>` vs gev functions; `operations.rs` imports `codex::decode_js_string`; `response.rs` checks `codex:` prefix and raw row event/payload shapes; `document.rs`/`projection.rs`/`playback.rs` sniff `codex:`/`gev:` prefixes | Keep adapters behind one session adapter interface producing canonical records/content/evidence/operations/timing hints; remove source-prefix checks from shared projection/document/execution/playback; move Code Mode parsing and Codex response timing to adapter-specific module/capability producing canonical operation/timing types; future adapters plug here |
| Canonical semantic data | `Session` model mixes mutable accumulator + snapshot + cache; fields Codex-shaped (`response_id`, `sampled_through`, `window`, `message_completion`, `RepositoryFileStatus`) | `SessionData` canonical immutable model; generic named fields plus canonical evidence descriptors for adapter-specific values; keep existing serialized semantics/IDs; adapter metadata/capabilities explicit |
| Semantic relationships | `SemanticProjection` + `operations.rs` + `group.rs` + `Context` spread; duplicate command-parent/retention logic; all eager in projection build | One revision-scoped relationship projection with index-only refs, ownership/consumption/operation/lifecycle indexes; shared retention/first-round and children/provenance indexes; no owned payload copies; adapter-specific operation interpretation injected before/alongside canonical types |
| Logical document construction | `document.rs` owns `Document` with owned strings; `markdown.rs` and `execution.rs` each instantiate parallel metadata/context paths; `ui.rs`/`detail.rs` dispatch target types separately | Builders produce reference-based `DocumentPlan` from one resolver; shared Context/metadata/evidence/provenance builders; no formatting policy in builders except semantic labels |
| Presentation policy | `DisplayPolicy` source-prefix thresholds + `DetailSettings` global + per-view expansion; hardcoded labels; settings applied by rebuilding document | `PresentationProfile` per harness/capability as data, layered under `DetailSettings` and per-view state; pure filter/fold projection producing consumer view; stable `SectionId` keys |
| Consumer-specific rendering/serialization | `execution::Body` + FlowCache + `ui.rs`; `markdown.rs`; `search.rs`; `selection.rs`; `answer.rs` | Separate sinks over `DocumentPlan`: terminal body/Flow window, Markdown serializer (copy/transcript/evidence), search reader, selection resolver; preserve each consumer's semantics; no duplicate semantic reconstruction |

---

## 10. Migration sequence

Each slice is independently landable with bounded scope and verification. No temporary compatibility layer without an exit point: type migrations replace old paths in the same slice or remove adapters in the following named slice.

### Q5.0 — Separate correctness prerequisite: Context retention semantics

- **Architectural outcome:** one correct retention definition for interactive and exported Context; `ContextOccurrence::prior()` matches `Context::input` (strictly earlier round where a referenced occurrence line appears) rather than including the current round.
- **Bounded scope:** fix `ContextOccurrence::prior` or centralize the calculation in `Context`/a small shared helper; add equivalence tests across all fixtures (`codex.jsonl`, `window`, `context-window`, `gev/direct`, `gev/need`, malformed/broken) including referenced-first-in-current-round, referenced-earlier, unrepeated, and unavailable evidence. Do not alter `origin`/retention display wording except the corrected value. No performance architecture work yet.
- **Preserved invariants:** retention/evidence semantics, interactive Context Detail output, all Context/occurrence tests; no silent change to intended prior semantics.
- **Independent verification:** existing `context_occurrence_access_matches_detail_input_metadata` extended; golden output on context Markdown/copy; compare `occurrence.prior()` vs `Context::input.prior` for every input.
- **Removal:** removes the inconsistent per-call scan once replaced; if this slice only fixes semantics, Q5.1b removes the duplicate computation by sharing the revision index.

### Q5.1 — Session ownership and snapshot publication

**Q5.1a — Shared immutable content/evidence and cheap snapshot freeze**

- **Outcome:** publish immutable session revisions sharing unchanged content/evidence/occurrences/activity chunks; eliminate deep `Session::clone` from live publication and eliminate duplicate payload/occurrence representation where semantics permit.
- **Scope:** introduce internal immutable snapshot/evidence/occurrence store + builder/COW freeze; convert `Ingestor`/adapters to write references; update `LiveBinding`/`Reader`/`Playback`/`Static`/`Loading` ownership to `Arc` revisions; retain IDs, raw records, content IDs, diagnostics, serialization/inspect behavior; keep projection rebuild location initially (or keep existing API wrapper) until Q5.1b.
- **Preserved invariants:** exact `Session`/inspect semantic output, stable IDs, incremental vs complete import equivalence, live/playback prefix equivalence, evidence/provenance, malformed/foreign/ambiguous handling, sidecar deferral, nonblocking reader, disposal/join.
- **Verification:** golden fingerprint/JSON equality for all fixtures + 45/171/535; incremental vs import and live update vs static equality; memory probe (clone/publish peak/retained) under Q4-P7c-like conditions; lifecycle tests (reader finish/drop, remove/replace, loading cancellation).
- **Removal:** `Session::clone` deep copy path, duplicate extracted/native payload copies where replaced by refs, duplicate occurrence descriptor storage via shared occurrence table/chunks, `follow_existing_live` snapshot clone.

**Q5.1b — Revision-scoped projections and atomic publication**

- **Outcome:** semantic + wall/Context projection bundle is owned by a revision and prepared off the UI thread; `Workspace` swaps revisions atomically for recorded loading, live updates and playback prefixes; `sync_session` only reindexes/updates view keys.
- **Scope:** define `SessionRevision` + `PreparedSession`; build projections in loader/reader/worker pipeline; consolidate `Projection`/`SemanticProjection` construction and indexes (one ID index, execution order/children/provenance, shared retention/origin index from Q5.0, remove `wall_ids`/`wall_groups` duplication where derivable); retain full-session rebuild first (no incremental projection assumption) but off UI; ensure latest-wins coalescing and cancellation/stale-request handling; keep recorded loading atomic install; update playback prefix path and retain finalized revision for export.
- **Preserved invariants:** projection output equality (ownership, consumption, ambiguous/unavailable, hierarchy, operations, wall/context rows/references), search/Flow/selection revision invalidation, live UI responsiveness and loading/cancellation behavior, playback reveal/time boundaries, pinned/following independence.
- **Verification:** equality of semantic/projection/wall/context serialized fingerprints on all fixtures and reference recordings, and across incremental/live/loaded/playback paths; live UI tick/install/draw timing and memory (now projection off UI, old revision disposal); ownership/drop tests showing old revision released after swap when caches cleared; search invalidation/live tests; loading tests.
- **Removal:** UI-thread `reproject`/lazy semantic rebuild path for live install, `ProjectionCell` clone-reset model, duplicate projection fields, playback export full re-import when finalized revision available, old slot clone/install path.

**Q5.1c — Active lookup/index cleanup (may be merged with Q5.1b if bounded)**

- **Outcome:** no linear `Session::resolve` / repeated `execution_order` in hot/document/export paths; one canonical ID/order/children/provenance index per revision.
- **Scope:** replace `Session::resolve` callers with revision `activity_by_id` index; move `execution_order` into revision/index and make all callers use it; add recovered-provenance reverse index and occurrence first-round index; retain fallback behavior only where explicitly needed.
- **Verification:** all projection/document/export/search tests + targeted no-scan/behavior tests; evidence export equality; performance probe on 535 complete evidence/transcript/search.
- **Removal:** on-demand `Session::execution_order` sort/parse call sites, linear resolve scans, `recovered_command_provenance_for` per-execution loop, per-call retention/prior scans.

### Q5.2 — Document construction and presentation consolidation

**Q5.2a — Reference-based logical document plan and single builder/dispatch layer**

- **Outcome:** DocumentPlan blocks reference immutable content/occurrence/record data and small labels; one target/resource resolver and shared builders serve Detail, Flow, Context, copy, search, transcript and evidence export; no consumer rebuilds equivalent semantics.
- **Scope:** introduce plan/ref types and one `PresentationContext`; convert `content/action/inference/round/session_overview` and add shared `context_occurrence`/`context_round` logical builders; implement shared metadata/evidence/provenance plan; make Markdown and Body sinks consume plan; unify target dispatch in `detail.rs`/`ui.rs`; fix `write_relationships` O(A²) and metadata provenance O(A×executions) using revision indexes; make search read borrowed plan text without cloning/lower-char allocations; preserve exact rendered/Markdown output for all existing modes.
- **Preserved invariants:** all text/labels/order/evidence/terms, copy vs metadata copy, transcript/evidence differences, search results/highlights/navigation, Context presentation, selection, folded section rendering, playback gating, Flow composition.
- **Verification:** golden output comparison (Detail body rendered test snapshots, copy Markdown, transcript, complete evidence, Context Markdown/Detail, search results/highlights) on fixtures and complex synthetic/535 sessions; O(N) regression tests for evidence relationships/provenance; no-unused/no-callers checks; focused performance measurement of all-round docs/transcript/evidence/search.
- **Removal:** owned payload block strings/duplicate renderer paths that are replaced, duplicate context Detail/Markdown metadata builders, duplicate metadata/evidence formatters, `block_text` allocation path, dead wrappers (`grouped_playback_detail_interactive`, unused `*_with_expansion`/forwarding wrappers), `document::supplementary` alias after callers move.

**Q5.2b — Presentation pipeline, disclosure identity and caching**

- **Outcome:** logical plan identity is separate from settings/fold/reveal/width; stable semantic `SectionId` keys; Detail/Flow caches reuse plans appropriately, avoid per-frame document rebuilds/line clones while preserving reveal pacing and bounded visible construction; lazy materialization of folded/hidden payloads.
- **Scope:** split plan vs `PresentationContext`; stable section keys + anchor namespacing; cache plan/rendered window per revision/resource/settings/expansion (and separate reveal/palette/width state), reuse in ordinary Detail and Flow; avoid cloning full `lines`/`logical_lines`/settings maps per frame; materialize only expanded/visible block text; preserve selection `DetailDocKey`, hit rows, wrapping, search match rows, playback frame deadlines.
- **Preserved invariants:** exact visual text/wrapping/selection/copy/search behavior, disclosure persistence semantics, Flow bounded place window (and improved payload bounding), reveal boundaries/rates/gates, independent pins/follow, live updates, large single document responsiveness.
- **Verification:** existing detail/flow/playback/selection/search/settings tests plus new tests for giant single round/collapsed hidden content, reveal-only frames not rebuilding plan, section key stability under live growth, cache disposal; measurement of Flow redraw/prepare, ordinary Detail draw, all-round construction and memory; Theme/palette invalidation test.
- **Removal:** per-frame Document rebuild in ordinary Detail, cloned line collections/logical_lines, eager hidden payload construction, redundant Flow doc key clones, positional section numbering dependence.

**Q5.2c — Presentation profile and harness boundary cleanup (may land as its own follow-up if too broad)**

- **Outcome:** harness/configurable presentation profile is explicit data, separate from document builders; Codex-specific operation/response/timing interpretation is behind adapter/capability boundary; shared layers are harness-neutral. This is boundary extraction only; no new adapter implementation.
- **Scope:** introduce `HarnessId`/capabilities + `PresentationProfile` selected explicitly (source string retained for display/ID stability, not sniffed); move `DisplayPolicy` thresholds/wording out of document; neutralize "Codex expression" labels (or profile-provided); move Code Mode JS decoding/operation analysis and Codex sampled response timing out of shared projection/semantic into Codex interpretation module producing canonical operation/timing data; remove `codex::decode_js_string` import from shared operations; make injected markers/profile data adapter-supplied; remove gev-only source checks in projection/playback via declared canonical flags/capabilities. Preserve persisted `SectionKind` config names and existing values unless owner approves migration.
- **Preserved invariants:** all outputs for Codex/gev fixtures/recordings, semantic API/serialized shapes (or documented additive canonical fields), settings persistence compatibility, future adapter seam documented.
- **Verification:** full semantic/projection/document golden equivalence across both harnesses; config/persistence tests; fixture/new synthetic adapter capability test (without implementing a new adapter); no source-prefix checks in shared layer grep/test.
- **Removal:** `DisplayPolicy::for_session` source sniff, `session.source.starts_with` branching in shared projection/document/execution/response, hardcoded Codex labels, `operations.rs → codex` dependency, Codex raw-shape logic in shared timing/operation code.

**Dependency order:** Q5.0 is independent and should land first as a correctness fix. Q5.1a provides the shared revision backing needed for borrowed/reference plans and cache lifetime; Q5.1b/c then remove UI-side reconstruction and O(N) scans. Q5.2a can start after Q5.1a while Q5.1b/c proceed, but productively follows Q5.1b because the shared revision/projection supplies indexes and cache keys; Q5.2b depends on Q5.2a. Q5.2c can run after Q5.2a boundaries exist; it must not precede the revision/document seams if it would spread adapter branching. No slice should change accepted semantic outputs; if a slice reveals an output difference, stop and record an owner decision rather than paper over it.

---

## 11. Correctness and performance verification strategy

### Correctness verification (independent of performance)

1. **Semantic equivalence matrix (must pass before deleting old paths):** for every fixture (`tests/fixtures/**`) and the frozen 45/171/535 recordings, compare before/after:
   - `Session`/inspect serialized data where public contract requires it: source/metadata, records, turns, activities (IDs, kind, turn, records/native, links, details, gaps, rounds response/window/usage/inputs/outputs), content IDs/values, raw_records, diagnostics. Preserve exact IDs and ordering.
   - Incremental ingestion vs one-shot import; live growth prefixes vs static prefix; playback prefixes at seek boundaries vs incremental snapshots; finalized vs static.
   - Projection fingerprints: `SemanticProjection` execution order, turns/rounds, ownership/ambiguity, consumption attribution/origins, associations/round links, operations/lifecycle/status, usage; WallProjection bricks/groups/actions/slots; Context rows/references/input origin/prior.
   - Logical/document outputs: ordinary Detail lines+maps+sections for each target (round/execution/action/grouped/activity/content/supplementary/input), Flow windows/prepare results/anchors/section paths, Metadata lines, copy Markdown (compact/full), Context Detail and Markdown, search results/snippets/highlights/navigation targets, selection extraction, transcript, complete evidence export, CLI inspect/export.
2. **Behavior-specific regressions to preserve:** evidence-backed ownership vs ambiguity; newly consumed vs retained context; compaction/window/history/unresolved cases; hidden/folded/disclosure behavior and persisted settings; independent pinned/following views; search result invalidation on revision; selection invalidation key; clipboard next-draw timing; playback reveal pacing/gating/frame deadline; bounded Flow retention; loading cancellation/worker panic/stale request; session removal/placeholder adoption; terminal/notepad unrelated suites must remain unaffected.
3. **Lifetime/concurrency tests:** reader finish/drop joins; stale updates ignored; old revision released after install and cache release; loading cancel/install race; playback rewind/seek/replace retains correctness; no data race (immutable revision shared across threads; builder single-threaded); no unbounded retention in repeated live updates (40-update-style plateau probe).
4. **Targeted test additions:** retention prior equivalence (Q5.0); no-O(N²) structural tests or instrumentation assertions for evidence relationships/provenance; reference plan borrowing/no payload copy where observable via allocation/line count tests; stable section key under same-title addition/live growth; giant single-round/collapsed payload laziness; Flow plan not rebuilt on reveal-only tick; playback export without file re-import; dead-code deletion compile/tests.
5. **Repository checks per future implementation slice:** focused tests while developing, then `cargo fmt -- --check`/Clippy delta, full default/vt100 suites per repository guidance only when slice implementation is authorized; no extra worktrees; serial/controlled environment if Windows resource pressure recurs. This audit itself runs no builds/tests per brief.

### Performance verification strategy

- Reuse existing frozen private recordings (45/171/535; verify hashes if owner provides them) and the Q4-P7c methodology (release build, Windows host, 5 samples or comparable, median+range; `TestBackend` 120×32 plus 180×40 Flow; Windows private/RSS; record exact revision/host/build). Do not compare historical numbers uncritically against a different host/build/profile.
- **Q5.1 measurements:** snapshot publication/freeze time and private memory delta per 4-record live append; peak/retained memory over repeated updates; install/disposal time; worker vs UI-thread split; semantic/wall/Context projection build time (still expected O(session) until separately optimized) and UI tick/draw during live update; old revision release/plateau; playback rewind/seek/prefix cost and playback-prefix export path; loading registry/install/usable time must not regress.
- **Q5.2 measurements:** all-round Round document materialization time/cumulative bytes; transcript export in-process and CLI; complete evidence export; search query time/match counts; ordinary Detail draw (round/action/grouped/input/content) and Flow prepare/redraw/scroll (especially giant single round and collapsed hidden content); copy/selection extraction; memory during Flow/Detail/export. Track allocation counts/bytes if practical in addition to wall time.
- **Interpretation:** distinguish UI-thread blocking from worker/background work; report algorithmic change vs allocation/copy change; do not promise target milliseconds from design alone. Success criteria per slice are structural plus no regression of established objectives (45/171/535 usable times, UI responsiveness, loading cancellation), not an arbitrary new latency target.

---

## 12. Open owner decisions and unresolved risks

1. **`ContextOccurrence::prior()` semantics.** Confirm that `Context::input`'s strictly-prior definition is authoritative (evidence/labels suggest yes, and tests assert equality). If so, Q5.0 is a correctness fix (may change Markdown/copy output where current code wrongly reports the current round) before consolidation shares the index. If owner wants a different retention definition, record it explicitly before changing either consumer.
2. **Public/internal API boundary for `Session`.** `Session` fields/types are public and used by `inspect`, library docs and tests. Replacing owned `Session` with `Arc<SessionData>`/builder changes public Rust API and serialized inspect shapes if not carefully wrapped. Decide whether to (a) preserve public serialized/API surface with internal snapshot storage and explicit borrowed views, or (b) make a deliberate breaking 0.x API migration. Avoid a permanent dual model; define removal point for any compatibility facade.
3. **Section identity migration.** Stable semantic keys reduce live-growth renumbering and search/namespace duplication, but existing in-memory expansion/reveal keys and tests may assume current `title␟ordinal`/anchor strings. Persisted `DetailSettings` uses `SectionKind` names, so that vocabulary can stay; decide whether disclosure state key format may change (state is runtime-only) and whether any tests/goldens need intentional updates. No persisted section-key migration is required unless expansion is persisted.
4. **Reference granularity for evidence/content.** Full sharing of occurrence descriptors (`OccurrenceId`) and content payloads (`ContentRef` via record path vs `Arc<Value>`) is the largest memory reduction, but changing adapter extraction boundaries risks subtle evidence/JSON-equality differences and touches both Codex/gev adapters. Decide whether Q5.1a includes both content-payload sharing and occurrence interning or only structural sharing first; adapters must remain behavior-equivalent. Raw evidence must stay retained.
5. **Projection off-thread semantics and cost.** Moving semantic/wall/Context rebuild to worker makes UI responsive but keeps total work ~full-session per append; decide whether acceptable for Q5.1 (recommended initial) or whether an incremental/lazy operations projection is required. Do not introduce incremental projection without measured need and equivalence verification because append can retroactively change ownership/links/usage.
6. **Presentation profile scope.** Introducing `HarnessId`/profile and relocating Codex Code Mode/response timing is boundary work that overlaps future harness adaptation; owner should choose whether Q5.2c lands in this Q5 phase or as the first follow-up once document/revision seams exist. It must preserve persisted section settings and current outputs; do not design new adapters yet.
7. **Transcript/evidence output compatibility.** Recommended design preserves current textual output and consumer differences (transcript `<details>`/turn headings vs evidence metadata/raw). If reference-based streaming exposes a chance to alter Markdown formatting (heading depth, metadata fields, etc.), that is a product decision, not part of architecture consolidation; keep golden before/after evidence.
8. **Cache policy/memory tradeoff.** Detail/Flow caches holding `Arc<SessionRevision>` or rendered windows may retain old revisions longer than current code. Decide eviction/clear policy (per-pane only, clear on target close, latest-only retained revisions) so memory does not silently grow; tests should prove old revisions release after replacement/tab close.
9. **Large individual documents / reveal.** Lazy block materialization and separate plan/reveal cache should preserve playback reveal boundaries; verify edge cases around gates, collapsed sections containing gated content, Flow search jumps into folded content, and selection across offscreen/collapsed places. A giant single round may still require large plan descriptors; measure before claiming internal Flow bounding beyond payload materialization.
10. **Harness coupling risk if deferred.** Q5.1/Q5.2 share types must not bake in more Codex/gev fields (`sampled_through`, `response_id`, operation section labels, source-prefix rules). If Q5.2c is deferred, explicitly constrain new revision/document APIs to adapter-neutral content/evidence descriptors and profile inputs; otherwise future harness adapters inherit a larger migration. `usage` accounting should be adapter-normalized into canonical `Tokens` at the seam eventually; until then, keep raw usage Value as evidence rather than spreading field-name parsing into new document code.
11. **Scratch/research preservation note.** Requested `scratch/diff-tab-prototype` and `research/pi-harness` were not present in this checkout/workspace; no action was needed or taken. The private Q4-P7c evidence directory remains untouched and outside Git.

---

### Closing verification note (this audit)

- Deliverable written: `Q5-D-ARCHITECTURE-AUDIT.md` (untracked).
- No production edits, dependency changes, task records, commits, pushes, merges, worktrees, compilations or redundant suite runs.
- Static findings cite inspected HEAD `11b4e0d51fa3ebe92d2b4504c3916792ca8d383a`; historical measurements are identified as such and retain the limitations of `tasks/archive/audit-q4-p7c-final-1224-1019.md`.
