# Q4-P5 — Large-session performance investigation

- Agent: pi (DeepSeek-V4.1-Flash-1214 / moyu)
- Started: 2026-12-21 17:57:52 +0800
- Completed: 2026-12-21 18:22:50 +0800

## Current report

Outcome: done — investigation completed; production source restored to baseline `48a8ef164596d9a12d4da1931fa2cf66d2cb390d`; temporary instrumentation and probe binary removed; no commit, push or merge.

- What changed: only this archived task report. No production optimization or parser change was left in the tree.
- How: temporary release instrumentation/probe (`perf_probe`) measured frozen recordings, complete-record prefixes, production `Playback::load`, projection segments, hot-path operation counts, headless live updates through `App::sync_session`, process memory, and deferred-reconciliation equivalence. All Cargo builds used `--jobs 1`, one at a time, reusing the main `target/`.
- Verification: `git diff` is clean; frozen hashes verified; deferred reconciliation was byte-for-byte equivalent on final session/content/projection/wall/Context fingerprints for 535, 171, 45, Codex fixture, window fixture and context-window fixture. Measurement variance and unmeasured areas are listed in §9.
- Left over: large gev sessions, deep/compaction-heavy sessions, actual UI draw/Reader-thread scheduling, exact heap allocation accounting, and persistent caching remain unmeasured; no production code was changed.

## 1. Evaluated revision and recording shape

Repository `black-ether/gevh`, branch `q3-terminal-recording`, evaluated revision `48a8ef164596d9a12d4da1931fa2cf66d2cb390d` (baseline).

Frozen Copies used from `C:/Users/ncode/.gev/tmp/perf-investigation/`; the 535 frozen copy has the same SHA-256 as the mutable original at verification time:

| Recording | Bytes | JSONL records | Retained `raw_records` | SHA-256 |
|---|---:|---:|---:|---|
| 45-round `reference-45-round.jsonl` | 1,779,312 | 384 | 365 (19 `world_state` excluded) | `7659aca5f6959eb1377e265cda0af9012d0773f00c982b9932eb9d542adeb278` |
| 171-round `session-946aaba0d8bc.jsonl` | 3,682,059 | 1,283 | 1,256 (27 `world_state`) | `2a30a039f8fdd1f787f6be844d2907936f21eb25b47685eabf50ece6f9d189df` |
| 535-round `reference-large-5afd.jsonl` | 12,203,298 | 3,964 | 3,807 (157 `world_state`; 1 `compacted`) | `4292ccb6ea69d599261b268ce32f1cd4cf28aadfb762ffee8409663ba5a1c60c` |

Shape counts (scripts count `Tool` + `Retrieval` as executions; “context slots” is `sum(round.inputs)+rounds`, the Context index extent; round occurrences are inputs+outputs):

| Recording | Activities | Rounds | Executions | Commands | Tools | Turns | Details | Round inputs | Round outputs | Occurrences | Context slots | Content entries | Distinct round content IDs | Duplicate ID refs | Max repeat |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 45 | 171 | 45 | 39 | 41 | 39 | 4 | 165 | 3,497 | 88 | 3,585 | 3,542 | 163 | 121 | 2,709 | 75 |
| 171 | 568 | 171 | 170 | 169 | 170 | 2 | 567 | 47,206 | 350 | 47,556 | 47,377 | 552 | 382 | 34,619 | 783 |
| 535 | 1,735 | 535 | 529 | 377 | 529 | 4 | 1,728 | 303,682 | 1,008 | 304,690 | 304,217 | 1,704 | 1,253 | 236,928 | 3,419 |

Prefixes of the 535 recording were generated outside the repository at complete line boundaries (396, 991, 1,982, 2,973, 3,964 lines = 10/25/50/75/100%; 1,697,589 / 2,657,830 / 5,121,153 / 8,332,275 / 12,203,298 bytes). Files/probe logs are under `C:/Users/ncode/.gev/tmp/q4p5/`; repository artifacts are absent.

## 2. Current baseline

Windows release, same machine, sequential runs. Representative timings; run-to-run ranges are in §9. “Disabled” means probe hooks disabled; “enabled” runs supplied attribution counters.

| Recording | `session::import` disabled | `import` enabled | Projection build disabled | Projection build enabled | Production `Playback::load` |
|---|---:|---:|---:|---:|---:|
| 45 | 31.06 ms | 34.54 ms | 9.83 ms | 9.67–9.92 ms | 38.87 ms |
| 171 | 431.96 ms | 442.7–488.6 ms | 91.1–157.7 ms | 88.1–186.2 ms | 441.98 ms |
| 535 | 3.61–4.13 s | 3.62–3.81 s | 3.50–3.77 s | 3.32–3.92 s | 3.61–3.69 s |

Production `Playback::load` adds a playback preprocessing pass: at 535, 51.0 ms total, 37.7 ms JSON timestamp parsing, then ingestion push 3.52–3.74 s and finish 7.8 ms; projection build after load was 3.50–3.62 s. Full initial 535 preparation is therefore about 7.1–7.3 s (load + projection).

Instrumentation overhead was within normal run variance at 535 (enabled 3.62 s vs disabled 3.61 s import in the clean pair; projection 3.32 s enabled vs 3.50 s disabled; earlier enabled run 3.92 s). At 171 output scheduling variance was larger (projection 88–186 ms), so enabled/disabled differences there are not a reliable overhead estimate.

## 3. Prefix scaling (successive complete-record prefixes of the same 535 recording)

| Line % | Lines/bytes | Rounds | Commands | Tools | Activities | Round inputs | Round occurrences | Push ms (unfinished) | Finish ms | Projection ms | Ownership ms | Consumption ms | Operations ms | Wall body ms | Context ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10% | 396 / 1,697,589 | 55 | 54 | 54 | 190 | 4,772 | 4,868 | 43.2 | 0.9 | 7.3 | 2.2 | 0.67 | 1.68 | 2.15 | 0.11 |
| 25% | 991 / 2,657,830 | 144 | 104 | 144 | 439 | 31,412 | 31,669 | 193.6 | 1.1 | 46.9 | 25.7 | 4.45 | 2.83 | 11.10 | 0.71 |
| 50% | 1,982 / 5,121,153 | 283 | 201 | 282 | 867 | 119,437 | 119,951 | 1,060.4 | 4.8 | 398.9 | 321.1 | 17.75 | 5.43 | 46.85 | 2.98 |
| 75% | 2,973 / 8,332,275 | 403 | 266 | 400 | 1,272 | 247,700 | 248,471 | 1,736.0 | 4.1 | 1,925.0 | 1,750.9 | 38.24 | 8.74 | 113.61 | 5.39 |
| 100% | 3,964 / 12,203,298 | 535 | 377 | 529 | 1,735 | 303,682 | 304,690 | 3,923.6 | 18.3 | 3,476.4 | 3,195.2 | 46.74 | 11.16 | 205.91 | 6.90 |

Unfinished and finalized counts are identical at every prefix (activities/rounds/occurrences); `finish` adds final command reconciliation and gap/response-boundary fields (e.g. serialized session 57,459,450 → 57,461,655 bytes at 100%). Finalization cost was 0.9–18.3 ms; the 100% `finish` was 8.4–18.3 ms across runs, mostly the final reconciliation pass. Projection was measured on finalized snapshots; an unfinished-projection comparison was not separately run.

Reconciliation scaling on the same prefixes:

| Line % | Reconcile ms | Calls | Historical commands visited | Tools scanned | Index build ms | Candidate-loop ms | Script-search ms | Template checks | Long-literal checks | Ownership candidate evals | `owns_input` calls |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10% | 21.7 | 161 | 4,695 | 4,301 | 4.6 | 13.6 | 10.8 | 6,255 | 6,017 | 76,352 | 18,409 |
| 25% | 143.1 | 391 | 23,341 | 26,941 | 20.6 | 112.8 | 102.4 | 79,167 | 180,739 | 753,888 | 112,208 |
| 50% | 863.9 | 765 | 79,091 | 107,248 | 106.1 | 712.3 | 661.0 | 458,033 | 1,220,297 | 6,807,909 | 1,184,279 |
| 75% | 1,469.4 | 1,071 | 151,324 | 211,269 | 157.6 | 1,252.9 | 1,175.7 | 1,368,113 | 2,909,785 | 30,219,400 | 3,633,651 |
| 100% | 3,495.9 | 1,442 | 269,889 | 384,199 | 327.4 | 3,059.6 | 2,900.6 | 3,723,755 | 6,549,356 | 50,714,894 | 7,439,428 |

Successive prefixes show superlinear growth: round inputs grow 63.6×, reconciliation time ~161×, script-search time ~268×, and ownership candidate evaluations ~664×; ownership time grows ~1,468× from 10% to 100%. Context-slot counts and commands/tools grow with the same history.

## 4. Ingestion and projection cost attribution

### Ingestion, 535 enabled import (`session::import`)

| Category | Measured cost | Workload / notes |
|---|---:|---|
| File reading | 13.5 ms | 746 reads of 12,203,298 bytes |
| Playback preprocessing (production path only) | 51.0 ms | 37.7 ms JSON parse of every line for timestamps; 3,964 records |
| JSON decode (per record) | 47.9 ms | 3,964 records; playback adds a second decode on load |
| Adapter read | 3,536.6 ms | includes reconciliation below |
| Content/item extraction + hash/dedup | 27.7 ms | 2,190 item calls; 1,704 new content entries, 128 deduped |
| Activity ID hashing | 7.1 ms | 2,207 calls |
| Activity linear lookup | 17.6 ms | 1,735 calls; 1,504,245 activity entries scanned |
| Codex identity lookup | 106.8 ms | 1,592 calls; 1,337,970 activity entries scanned |
| Round/history reconstruction | 151.5 ms | 1,475 calls; 303,682 history occurrences cloned; clone 123.7 ms |
| Raw record insertion | 1.2 ms | 3,807 records |
| Finalization | 7.9 ms | final reconcile + gap pass (4–18 ms across runs) |
| **Command reconciliation** | **3,226.1 ms** | **~89% of record processing; detailed below** |

535 reconciliation detail (enabled import; prefix runs differ only by variance):

- Invocations: 1,443; historical commands visited: 270,266; tools scanned: 384,728.
- Tool cache checks 384,728 = 383,670 hits + 1,058 misses; prepare 12.9 ms; 3,884 strings / 3.45 MB prepared. Command cache checks 270,266 = 269,889 hits + 377 misses; prepare 1.9 ms; 1,501 strings / 1.36 MB; retained ingestor cache estimate 3.75 MB (529 tool + 377 command entries).
- Candidate-index construction: 290.1 ms. Candidate loop: 2,845.6 ms. Script search: 2,705.1 ms; output search 68.4 ms; process/session-index search 23.4 ms; turn fallback 0 ms; link removal/reconstruction 22.2 ms.
- Exact candidate work: 833,801 `compatible` checks; 179,009 `active` checks; 105,031 output exact checks; 3,733,644 `template_matches` checks; 6,562,450 long-literal checks; 491,410 script-variant checks; 0 exact-script checks; 1,950 process-index checks. Candidate vector pushes 1,235,471; updates 269,985; parent links removed 185,840 / added 185,934.
- Conclusion: prepared-evidence caches are working (99.8% hit rates); the remaining cost is **repeated historical command iteration + repeated script candidate evaluation against rebuilt static template/long-literal indexes**, with index construction ~9% and link rebuild ~0.7%. It is not primarily cache misses or command parsing.

### Deferred/batched reconciliation for recorded sessions

Current dirty gating still reconciles on each new command/tool/window/turn change. Temporary batch-at-finish mode was compared on the same inputs:

| Input | Current push+finish | Defer to `finish` | Equivalence |
|---|---:|---:|---|
| 535 | 3.836 s | 0.335 s | identical final session, content, wall, Context and semantic projection fingerprint |
| 171 | 0.727 s (disabled run; import variance) | 0.096 s | identical |
| 45 | 35.1 ms | 22.4 ms | identical |
| Codex / window / context-window fixtures | — | — | identical |

The 535 file includes one `compacted` record, so the equivalence check covers the compaction path. Intermediate dependency check: during codex `read`, inferred command parent links are not read by ingestion logic (`lookup` uses native IDs/records, `round` uses history/current, explicit recorded parent links are handled separately, and `finish` gap generation does not inspect links). Command links are consumed only by semantic projection, wall grouping, Detail/execution documents and Context-derived views. Therefore recorded-session ingestion (`session::import` and production `Playback::load`) can safely defer reconciliation to `finish`; live published snapshots must still reconcile before publication to preserve intermediate semantics. This was verified, not assumed.

### Projection, 535 enabled (`SessionProjection::build` = 3,560.6 ms)

| Segment | ms | Share / operation counts |
|---|---:|---|
| Execution ordering | 2.0 | 0.06% |
| Pointer/activity ID indexes | 0.55 | 0.02% |
| Turn rows/identity ordering | 0.16 | 0.005% |
| **Canonical ownership** | **3,253.1** | **91.4% of full build; 98% of semantic build** |
| Round links | 0.30 | <0.01% |
| Command parents | 0.15 | <0.01% |
| Associations | 0.24 | <0.01% |
| Commands by execution | 0.03 | <0.01% |
| Rounds init/execution/owned | 0.34 | final-answer scan 3,244; standalone 3.05 ms |
| **Consumption analysis** | **46.3** | 1.3%; 303,682 seen checks, 304,690 inserts, 529 results, 528 result matches |
| **Execution operations** | **11.2** | 0.3%; prepare 2.86 ms/529, analyze 5.34 ms/529, JS parse 2.99 ms/344 (465,902 bytes), lifecycle 2.24 ms; Store clones not separately instrumented |
| Turns/hierarchy | 0.35 | 0.01%; 6,940 turn activity scans and 6,940 message scans |
| Unassociated/ambiguous partition | 0.14 | <0.01% |
| Usage/progress aggregation | 2.90 | 0.08% |
| **Wall projection** | **3,552.1 total, 3,320.9 semantic wait + 231.1 body** | body: commands 3.1, action map 0.04, bricks 0.35, slots 2.8 (379,846 scan), actions 0.30, **groups 224.5** (928,225 member scans + 928,225 related scans, 906 semantic views); 1,478 bricks/535 groups/60 actions/1,735 slots |
| **Context projection** | **7.9** | rows 535, inputs 303,682, first-round entries 1,700, replacements 1, sample usage 0.26 ms |
| Round wall IDs/groups + live ID | 0.57 | <0.02% |
| **Full `Projection::build`** | **3,560.6** | semantic projection 3,320.9 ms includes ownership/consumption/operations/turns |

Why 535 projection remains ~3.3 s despite Q4-P1 and Q4-P3: Q4-P1 reduced consumption to 46 ms (hash membership instead of the former quadratic scan), and Q4-P3 made `wall_projection` reuse semantic ownership instead of recomputing it. Ownership itself still loops over every round input occurrence against every candidate `Instruction`/`User` activity: 535 model rounds × 303,682 input occurrences × 167 candidate activities = **50,714,894 candidate filter evaluations**; each evaluation performs `owners.contains_key(&activity.id)` and `ambiguous.contains(&activity.id)` on `BTreeMap`/`BTreeSet` keyed by `String`, plus turn checks before 7,439,428 `owns_input` calls. The ownership loop alone accounts for 3.25 s. Wall groups add 224 ms from two full `order` scans per brick (1.86 M iterations), while repeated semantic lookups in projection are only 7 calls and semantic views in wall are 906; the dominant issue is repeated candidate scans/lookups, not semantic classification.

## 5. Essential versus deferred computation

Borrowed semantic projection is shared by all consumers on one snapshot revision (`Session::semantic_projection`), and `SessionProjection` caches wall/Context/wall IDs/live ID. Current initial preparation builds every component even though the first Round wall needs only an ordered round list, tile grouping and visible per-activity semantic views.

| Component | Required before initial session display? | Required by consumer(s) | Reusable across consumers / incremental? | Measured 535 cost |
|---|---|---|---|---:|
| Round list/order, wall IDs/groups | Yes for Round wall | Initial Round wall, Context wall, Flow navigation, tab counts | Reusable; append-friendly (new rounds; watch ordering/usage-only rounds) | Round IDs 0.08 ms inside current build; direct derivation possible without semantic projection |
| Semantic execution order | No for Round wall | Detail, Flow docs, Search, Transcript, Execution docs | Reusable; append usually, but tie/link/timestamp ordering can shift near existing rows | 2.0 ms |
| Canonical activity ownership | No for Round wall or Context wall | Round Detail, Flow docs, Search, Transcript, Execution docs/grouping | Reusable; complex invalidation on new activities/links/inputs | 3,253 ms |
| Turn/Round/Execution hierarchy | No for Round wall or Context wall | Round Detail, Flow docs, Search, Transcript, usage/turn views | Reusable; mostly append, usage/metadata updates; cross-links can change associations | 0.35 ms + related loops |
| Consumption analysis | No for Round wall or Context wall | Round Detail (consumed inputs), Flow/Search/Transcript round documents | Reusable; new results/rounds can retroactively affect result matching/ambiguity | 46.3 ms |
| Command associations / command parents | No for Round wall or Context wall | Detail, Flow/Search/Transcript, Execution docs, wall actions | Reusable; changes with command/tool links/window/compaction | 0.15 ms projection; ingestion links + operations/wall consume it |
| Execution operation construction | No for Round wall or Context wall | Round Detail, Flow/Search/Transcript, Execution docs | Reusable; lifecycle/poll correlation can be affected by later executions | 11.2 ms |
| Usage/metadata aggregation | No for Round wall (per-activity view uses direct round usage) | Transcript/headers, metadata/evidence inspection, Turn summaries | Reusable; append/last-round usage updates | included in progress/round/turn aggregation (~3 ms) |
| Wall projection (groups/actions/slots/bricks) | No for Round wall (wall_ids/groups only); no for Context wall | Execution wall/Detail action/group, Flow? (round docs use execution hierarchy), Search fallback, Transcript fallback, Execution documents | Reusable; depends on ownership/links; can be built lazily | 231 ms body (224.5 ms groups) |
| Context projection | Yes for Context wall | Context wall/Context Detail only | Cheap and reusable; rows mostly append, current round can update | 7.9 ms |
| Per-activity semantic views | Only visible Round wall tiles / selected Detail | All document/Detail consumers | Reusable if revision-cached; currently uncached but cheap per view | 906 wall views within 224 ms groups; all-round docs measured separately |
| Round wall IDs/groups + live ID | Round wall needs IDs/groups; live ID only Detail/Live | Initial display/tab counts/Detail | Reusable; append-friendly | 0.57 ms |

Consumer measurements at 535 (after semantic projection was already built, except where noted):

| Consumer | Measured cost | Notes |
|---|---:|---|
| Initial Round wall / full projection build | 3,560.6 ms | currently builds full semantic+wall+Context; removing unnecessary eager components could remove up to ~3.56 s from initial display in the current baseline |
| Initial selected Round Detail | 0.317 ms | one `document::round` after projection built; depends on hierarchy/consumption/ownership/executions |
| Context wall | 7.7–7.9 ms | direct `Context::new`; no semantic projection dependency |
| Flow navigation | 0.011 ms | identity/placement only; navigation is cheap |
| Flow all round documents | 100.1 ms | materializing every round document; lazy visible-round documents preferable |
| Search (query “the”) | 176.2 ms | 10,025 hits; builds overview + all round documents |
| Transcript export | 175.7 ms | 3,175,217 bytes; overview + turns/rounds documents |
| Execution documents | 5,969.6 ms | 4,780,994 bytes; current `markdown_execution` re-enters wall/every activity semantic/document work; consumer-only, not initial prep |
| Metadata/evidence inspection | 0.028 ms metadata + 2.5 ms first-activity evidence markdown | raw metadata/evidence access is cheap; current accessors can still trigger full semantic projection if called through `SemanticProjection` lookup |

Safe lazy decomposition: Round wall can use a direct ordered round list + `semantic_activity` for visible tiles, avoiding full semantic projection, wall grouping and Context (~3.56 s current; residual ~0.25–0.35 s after ownership/wall fixes). Context wall can build the 8 ms `Context` independently. Detail/Flow/Search/Transcript/Execution docs require the semantic projection components and can share a revision-keyed lazy cache. Lazy computation must not be added synchronously on the UI thread while ownership still costs 3.3 s; either build it off-thread, prewarm after the wall is visible, or first apply A1 so residual projection is small. Deriving a separate round ordering would risk inconsistent interpretation; use one authoritative round index shared by wall, Context and semantic projection.

## 6. Live-update scaling and memory

Headless live path: one sequential `Ingestor` advanced to each checkpoint, followed by a timed append of the next 4 complete records, `Session::clone` publication, `App::install_snapshot`, and `App::sync_session` (real `Projection::build`/reproject/reindex). Include a near-end checkpoint at 99% (line 3,924) and 95% (line 3,766).

| Checkpoint (lines / rounds) | Batch bytes | New-record push ms | Historical reconcile ms | Clone ms | Install ms | UI sync ms | Semantic build ms | Ownership ms | Wall body ms | Context ms | Live private MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 396 / 55 | 2,392 | 0.69 | 0.57 | 4.55 | 6.71 | 9.18 | 6.53 | 3.39 | 2.44 | 0.13 | 28.7 |
| 991 / 144 | 11,454 | 1.05 | 0.70 | 16.44 | 2.01 | 44.02 | 32.97 | 24.82 | 10.12 | 0.75 | 57.6 |
| 1,982 / 283 | 2,797 | 2.47 | 2.11 | 47.43 | 6.07 | 367.25 | 319.41 | 294.02 | 44.74 | 2.69 | 133.3 |
| 2,973 / 403 | 7,327 | 3.95 | 2.94 | 88.91 | 19.88 | 1,815.79 | 1,703.72 | 1,653.99 | 106.05 | 5.39 | 232.1 |
| 3,766 / 506 | 3,646 | 13.45 | 13.03 | 110.52 | 36.35 | 3,103.06 | 2,915.29 | 2,852.80 | 180.69 | 6.27 | 287.8 |
| 3,924 / 529 | 13,527 | 7.08 | 6.58 | 106.76 | 47.49 | 3,309.22 | 3,107.29 | 3,046.21 | 194.30 | 6.59 | 289.3 |

At 535, clone breakdown is activities 82.8 ms, raw records 19.1 ms, content 4.5 ms, records/turns 0.27 ms, other 0.02 ms. `sync_session` is essentially full `reproject` (3,309.19 ms of 3,309.22 ms); view reindex is ~0.03 ms. Near the end, a 4-record append costs ~7 ms ingestion (almost all historical reconciliation), ~107 ms clone/publication, ~47 ms install/drop, and ~3.31 s semantic/wall/Context reprojection. Work proportional to new records is tiny compared with accumulated-history work; peak process private commit reached ~390 MiB across the repeated live installs/clones.

Invalidation dependencies that future incremental projection must respect:

- **Execution order**: new records can append to existing activities or add links/timestamps that change ordering among activities sharing a line or command parent anchors.
- **Ownership**: new model rounds add sampled inputs that can claim existing `User`/`Instruction` activities; new assistant links can claim output ownership. Existing owner/ambiguity results can change.
- **Consumption**: new results/executions can change `_output` membership matches or multi-match ambiguity for earlier round inputs; new rounds extend first-seen suppression and result consumption, and late outputs can alter the current round’s inputs/outputs.
- **Command associations/lifecycle**: new commands/tools/links can change command parents and poll/process correlation for earlier executions; operations/lifecycle status may change on earlier executions.
- **Wall/Context/turns**: wall depends on ownership/links; Context rows mostly append but the current round can gain inputs/outputs or compaction replacement; turn membership/usage/final answers can change.
- **Cross-consumer reuse**: projection caches are per snapshot revision and clones intentionally reset `ProjectionCell`; any incremental reuse must preserve revision isolation and consistent authoritative round IDs/ordering.

### Memory (clean production-load run; no structural serialization before peak samples)

| Point | 45 WS / private MiB | 171 WS / private MiB | 535 WS / private MiB |
|---|---:|---:|---:|
| Process start | 3.95 / 0.66 | 4.00 / 0.66 | 4.07 / 0.66 |
| After `Playback::load` (includes playback capture bytes) | 13.73 / 9.86 | 37.38 / 35.47 | 145.36 / 156.55 |
| After `SessionProjection::build` | 15.00 / 10.58 | 39.02 / 36.50 | 148.18 / 158.16 |
| After `Session::clone` (clone alive) | 19.80 / 15.39 | 63.09 / 60.85 | 261.21 / 273.92 |
| After clone drop | 15.47 / 12.16 | 39.26 / 38.08 | 154.64 / 172.18 |
| Clone time | 5.7 ms | 25.8 ms | 115.1 ms |

At 535, retained structural storage estimates: `raw_records` 3,807 entries / 9,341,418 serialized bytes; `content` 1,704 entries / 3,761,849 serialized bytes; session activity/round JSON 57,461,680 bytes; round occurrence inline+string heap estimate 127,316,389 bytes (303,682 inputs + 1,008 outputs; 238,181 with content IDs, 66,509 without; 1,253 distinct IDs; 236,928 duplicate-ID references; maximum repeat 3,419); detail occurrence heap estimate 1,042,413 bytes; Context 535 rows / 304,217 slots / 1,700 first-round entries / 1 replacement; derived projection retained storage estimate ~1,110,760 bytes. Process private commit after clone grew ~115.8 MiB, matching the duplicated occurrence/activity/content/raw data; allocator retained ~16 MiB after clone drop. Ingestor reconciliation cache at finish was ~3.75 MiB retained in adapter state; cumulative candidate/index vectors were transient (1.24 M pushes, 290 ms index construction per run) and exact allocator peak per category was not measured. The clean process peak during projection was only +1.6 MiB over loaded private commit (allocator reuse likely hides temporary `SeenOccurrences` hash storage; no heap profiler was available).

## 7. Prioritized recommendations

Ranked by measured recoverable cost, scaling, correctness risk and scope. All estimates are from 535-round release runs.

### A. Local algorithmic improvements

| Rank | Measured bottleneck | Responsible functions/data structures | Proposed optimization | Recoverable cost | Correctness risks | Required equivalence tests | Dependencies | Scope |
|---:|---|---|---|---:|---|---|---|---|
| A1 | Ownership 3,253 ms; 50.7 M BTree lookups, 7.44 M `owns_input` calls | `group::activity_ownership`, `owns_input`, `Session::projection::build`; `BTreeMap<String, ActivityOwner>` / `BTreeSet<String>` | Use dense per-activity-index owner/ambiguous arrays/bitsets in the inner candidate filter; pre-index candidate activities by occurrence keys (line+role+reference/content ID and folded instruction line) while preserving earliest reliable match and ambiguity | **~3.1–3.2 s** (projection 3.56 s → ~0.35 s; 171 ownership 88–165 ms → ~10–20 ms) | High: ownership precedence, cross-turn/base-instruction folding, earliest match, ambiguity, gev retained rules | Existing hierarchy/ownership/wall reference tests + final ownership/links/wall/Context fingerprints on 45/171/535 and compaction fixtures | None beyond group/projection | Medium (~150–300 LOC + tests) |
| A2 | Script search 2,705 ms of 3,226 ms reconciliation; 3.73 M template checks + 6.56 M long-literal checks; index rebuild 290 ms | `codex::State::reconcile_commands`, `script_templates`, `script_long_literals`, `template_matches`, `prepare_*` | Reuse/invert candidate indexes across reconciles keyed by tool-cache revision; index command scripts against tool literal/template keys instead of scanning all templates/literals per command; avoid per-call allocations in template matching; keep candidate precedence/evidence | **~2.7–3.0 s** for repeated eager reconciliation; after B1 this is mainly live/other ingestion | High: script variant decoding, template/long-literal matching, tie/ambiguity, process/output precedence, recorded links | Compare final command links/evidence and exhaustive candidate results on fixtures/large + live intermediate snapshots | B1 if optimizing recorded load; useful for live/dirty updates | Medium-high (~250–500 LOC) |
| A3 | Wall body 231 ms; groups 224.5 ms from 1.86 M scan iterations | `group::wall_projection` groups/members/related loops | Build reverse owner/group indexes once; iterate only members/related per model instead of scanning full execution order twice per brick | **~0.18–0.22 s** per build/live update | Medium: wall group/action/slot/related ordering and labels | Existing wall-vs-reference tests; snapshot wall fingerprint comparison | A1 for ownership source | Small-medium (~80–150 LOC) |
| A4 | Consumption 46 ms (linear hash path) | `projection::build_consumption`, `SeenOccurrences` | Reuse key sets or reduce per-occurrence key construction; keep result index | ~20–30 ms | Low–medium: first-seen, ambiguity, retained gev rules | Existing consumption/gev/hierarchy tests + counts | A1 | Small |
| A5 | Remaining projection fixed costs ~15 ms | operations/turns/progress/round loops | Revisit only after A1/A3; operations Store clone not separately measured | Small | Low | Existing projection tests | A1/A3 | Small |

### B. Recorded-session-specific batching or preparation improvements

| Rank | Measured bottleneck | Responsible functions/data structures | Proposed optimization | Recoverable cost | Correctness risks | Required equivalence tests | Dependencies | Scope |
|---:|---|---|---|---:|---|---|---|---|
| B1 | Reconcile 3,226 ms on 535 recorded import; 1,443 invocations | `Ingestor`, `codex::State::read/finish`, `session::import`, `Playback::prepare_inner` | Mark `session::import` / production recorded `Playback::load` ingestion as recorded-session mode and skip intermediate codex reconciliation; run the existing final reconciliation once in `finish`. Keep live `Reader` publishing eager/gated | **~3.5 s** (535 push+finish 3.836 s → 0.335 s; 171 0.727 s → 0.096 s; 45 35.1 → 22.4 ms) | Only recorded path; live intermediate snapshots would break if allowed to skip; compaction/window final pass must remain; no ingestion-time dependency on inferred links found and verified | Final session/content/links/evidence + semantic/wall/Context fingerprint equality on codex/window/context-window and 45/171/535; live snapshot test | None; smallest safe next task, greatest measured benefit | Small (~50–150 LOC + tests) |
| B2 | Live near-end 4-record push spends 6.6 ms of 7.1 ms in historical reconcile | `Reader::Stream::batch/run`, `Ingestor::feed`, `codex::State` dirty flag | Coalesce dirty reconciliation per reader drain/publication rather than per record; reconcile immediately before cloning each published snapshot and before finish; leave current behavior for finished/partial records | ~5–6 ms per 4-record append near end (small vs current projection, larger after A1) | Medium: every published intermediate snapshot must equal eager semantics; retry/partial-record handling | Live `growing`/snapshot tests + compare every published snapshot fingerprint to eager | B1/Reader seam | Small-medium |
| B3 | Playback preprocess 51 ms (37.7 ms JSON) at 535, then ingestion decodes lines again | `Playback::prepare_inner` | Avoid second full `Value` parse for timestamp/record boundary metadata (narrow timestamp scan or combine with ingestion) | ~35–50 ms | Low-medium: timestamp fallback, gev sidecars, malformed lines | Playback timestamp/gev/loading tests; identical playback records/positions | Production loading path | Medium |

### C. Lazy semantic computation

| Rank | Measured bottleneck | Responsible functions/data structures | Proposed optimization | Recoverable cost | Correctness risks | Required equivalence tests | Dependencies | Scope |
|---:|---|---|---|---:|---|---|---|---|
| C1 | Full `Projection::build` 3.56 s runs before first Round wall; Round wall needs only round list/IDs/groups + visible activity view | `app/workspace::Projection::build`, `Session::projection::build`, `wall_projection`, `Context::new`, `SessionAccess::rounds` | Build a lightweight authoritative round index independently; defer semantic projection/wall/Context until Detail/Context/Execution wall/export/Flow/Search needs them; build off-thread or after prewarming, keyed by snapshot revision | **Up to ~3.56 s** removed from initial display current baseline (semantic 3.32 + wall 0.23 + Context 0.008); residual after A1/A3 ~0.25–0.35 s | Medium-high: UI-thread stall on first Detail/Context if lazy build synchronous; round ordering must match current `rounds` order; revision consistency across components | Round wall IDs/groups/selection + Detail/Context/Flow/Search/Transcript/Execution docs output equality; live snapshot revisons; no separate round ordering drift | After A1/A3 or combined with background projection worker; Q5 harness seam | Medium (~200–400 LOC + wiring) |
| C2 | Wall body 231 ms; Context 8 ms only needed for Context wall/Detail/export | `wall_projection`, `Context::new` in `Projection::build` | Defer WallProjection until action/group/Execution docs or Search fallback; keep Context lazy independently | ~0.2 s current; small after A3 | Low-medium: exact wall/action/slots and Context rows/references | Wall/Context reference tests | A1/A3 | Small-medium |

### D. Incremental computation and shared storage

| Rank | Measured bottleneck | Responsible functions/data structures | Proposed optimization | Recoverable cost | Correctness risks | Required equivalence tests | Dependencies | Scope |
|---:|---|---|---|---:|---|---|---|---|
| D1 | Clone 107–115 ms and +113–116 MiB private at 535; live memory reaches ~289 MiB private; 303k duplicated round occurrences | `Session::clone`, `Session`, `codex::State::round` history cloning, `Reader` publication | Move content/raw/occurrences/history snapshots to Arc/CoW/shared immutable occurrence storage; avoid cloning entire snapshot per publish; keep per-revision projection cell reset | **~100–115 ms per publish + ~115 MiB peak clone duplication at 535** (25.8 ms / 24 MiB at 171) | High: snapshot immutability, late outputs/compaction mutations, IDs/content references, `ProjectionCell` isolation, allocator/free semantics | All session/watch/loading/live tests + revision isolation (`ProjectionCell`), clone/drop memory and session/projection fingerprints | Reader/Q5 shared harness seam; after A/B/C | High |
| D2 | Live `sync_session` rebuilds 3.3 s at 535; clone resets projection | `ProjectionCell`, `SessionRecord::reproject`, `projection::build`, `App::sync_session` | Incrementally update/reuse unaffected components across revisions with explicit invalidation fingerprints; likely reuse append-only Context/execution-order/ownership/wall pieces and recompute affected consumption/operations | Up to ~3.1 s semantic rebuild at 535 current; ~0.2–0.35 s after A1/A3 (still measurable) | Very high: ownership/consumption/operations retroactive dependencies listed in §6; revision consistency | Differential tests across append batches, late outputs, compaction, poll/lifecycle, ambiguity and revisions | D1 + A1/A3; Q5/Q6 | Very high |

### E. Persistent derived caching

| Rank | Measured bottleneck | Responsible functions/data structures | Proposed optimization | Recoverable cost | Correctness risks | Required equivalence tests | Dependencies | Scope |
|---:|---|---|---|---:|---|---|---|---|
| E1 | Recorded reopen pays ingestion + projection; current 535 initial ~7.1 s | loading/Playback, codex prepared caches, projection cache | Optionally persist derived prepared caches/projection keyed by recording hash + semantics/schema version | Potential ~0.4–1 s after B1/A1; current ~7 s but stale-cache/disk tradeoff | High: cache key/version invalidation, private data, stale semantics, disk size | Hash/version invalidation and cold/warm output equivalence | B1/A1/C1 and a stable cache format; low priority | High |

**Smallest safe next implementation task with greatest measured benefit:** **B1 — recorded-session reconciliation batching to `finish`**. It is localized to recorded import/Playback, was verified equivalent on all available fixtures and the 535 file including compaction, removes ~3.5 s of ingestion, and leaves live semantics unchanged. Do not start with a major rewrite: A1 (ownership dense/index consolidation) removes another ~3.2 s locally, and A3 removes ~0.2 s; together B1 + A1 + A3 + lightweight/lazy Round wall make the 535 reference well under two seconds without changing architecture first. Shared storage/incremental projection (D1/D2) is warranted for live publication and repeated updates after those local/batch fixes are landed and re-measured.

## 8. Proposed Q4-P6 implementation scope

Implement **B1 only** as Q4-P6:

1. Add an explicit recorded-session ingestion mode (e.g. on `Ingestor`/`codex::State`) used by `session::import` and production recorded `Playback::load_controlled`; keep live `Reader` in the existing dirty-gated per-publication semantics.
2. In recorded mode, skip `reconcile_commands` during `read` (both on command/tool additions and window/turn changes), retain final reconciliation in `codex::State::finish`, and keep final gap/finalization behavior unchanged.
3. Add regression tests: final session JSON/content/links/evidence + semantic projection/wall/Context fingerprint equality between deferred and eager/current ingestion over Codex fixture, window/context-window compaction fixtures, and a multi-command/late-result fixture; assert live published intermediate snapshots still have expected command links; verify no ingestion-time reader depends on deferred links.
4. Acceptance measurements: 535 `push+finish` target ≤0.45 s (measured 0.335 s; current 3.6–4.1 s), 171 target ≤0.15 s (measured 0.096 s), 45 ≤30 ms (measured 22.4 ms), no change to projection/live semantics; rerun 45/171/535 and prefix equivalence. Out of scope for Q4-P6: projection ownership optimization (propose Q4-P7/A1), lazy projection (C1), shared storage (D1), persistent cache (E1), Playback preprocessing (B3), new dependencies, docs/MAP/PLAN changes.

## 9. Verification limitations

- Single Windows machine, release builds, small number of runs; no statistical confidence intervals. 535 projection varied 3.32–3.92 s enabled and 3.50–3.77 s disabled; 535 import 3.61–4.13 s; 171 projection showed larger scheduler noise (88–186 ms). Attribution uses enabled counters plus disabled baseline runs; run-to-run variance means recovered-cost estimates should be treated as ranges.
- Temporary instrumentation overhead was compared on clean 535 pairs: enabled/disabled differences were within normal variance (~0–9%); earlier runs were not all paired. Counters that were incremented conditionally when enabled, timer calls, and TLS probe bookkeeping are included in enabled attribution, not in disabled baselines.
- No allocator/heap profiler or per-allocation tracing; memory is process working set/private/pagefile via `GetProcessMemoryInfo` plus structural size estimates. Process memory includes allocator retention and Windows runtime behavior; temporary index/hash-set peak storage was estimated structurally, not exactly measured.
- Live tests used a faithful headless `Ingestor` + real `Session::clone` + `App::install_snapshot` + `App::sync_session` (4-record batches), not the real `Reader` thread/poll timing, filesystem tailing, or actual terminal draw. UI synchronization cost measured only the app reprojection/reindex, not terminal rendering.
- Prefixes are complete-record line prefixes of the frozen 535 file, not unrelated recordings; round/commands per line are uneven, and unfinished projection was not separately measured.
- 535 contains one compaction record, verified in deferred equivalence; large/multi-window/chained compaction and large gev recordings were not available. The 45/171 references are Codex; no large gev performance characterization.
- Execution `Store::clone` internals and some per-call allocations were not separately instrumented; execution-document consumer time (5.97 s) includes document/semantic rebuilding and is not an initial-preparation cost.
- No production optimization was left in source; `PLAN.md`/`MAP.md` were not read or modified; no push/merge/commit; temporary probe source, binary artifacts and instrumentation were removed; private recordings/frozen copies and logs/prefixes remain outside the repository.

## Original prompt

# Q4-P5 — Large-session performance investigation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `48a8ef164596d9a12d4da1931fa2cf66d2cb390d`

Prerequisite: Q4-P4-E2 independent Accept — satisfied.

Reference: `tasks/archive/perf-session-ingestion-projection-1221-1107.md`.

## Objective

Identify the remaining causes of superlinear session preparation and live-update costs after Q4-P1 through Q4-P4.

This is an instrumentation and architectural investigation, not an optimization implementation task.

Produce a measured, prioritized optimization plan capable of bringing the 535-round reference toward two seconds or less.

## 1. Benchmark references

Reuse the existing frozen recordings from Q4-P4:

- 45 rounds, 1,779,312 bytes.
- 171 rounds, 3,682,059 bytes.
- 535 rounds, 12,203,298 bytes, 1,735 activities.

Large recording source:

`C:/Users/ncode/.codex/sessions/2026/12/09/rollout-2026-12-09T22-03-24-01a25b1d-b8db-7dc2-a8a2-85b0ac8c5afd.jsonl`

Use the existing frozen copy rather than the mutable original.

Verify file hashes and report actual record, activity, round, execution and context-occurrence counts.

Previous measurements are reference points, not substitutes for a current baseline.

## 2. Scaling investigation

Measure the large recording at approximately:

- 10% of records.
- 25%.
- 50%.
- 75%.
- 100%.

Use complete record boundaries.

Report actual rounds, commands, tool invocations, activities and context occurrences at each checkpoint.

Measure unfinished and finalized preparation separately where relevant.

Use successive prefixes of the same recording to distinguish scaling behavior from differences between unrelated recordings.

## 3. Ingestion cost attribution

Measure:

- File reading and preprocessing.
- JSON decoding.
- Activity/content construction.
- Command reconciliation.
- Finalization.

For command reconciliation, specifically measure:

- Reconciliation invocation count.
- Historical commands visited.
- Candidate-index construction time.
- Prepared-evidence cache hits and misses.
- Exact candidate predicate evaluations.
- Link removal/reconstruction.
- Temporary allocation costs where measurable.

Determine whether the remaining cost is primarily repeated index construction, historical command iteration, candidate evaluation or another operation.

Investigate whether reconciliation can safely be deferred or batched for recorded-session ingestion.

Distinguish finalized recorded-session loading from live ingestion, where intermediate semantic correctness is required.

Do not assume that reconciling only at finish is equivalent. Identify any dependencies on intermediate reconciliation state and verify them before recommending batching.

## 4. Projection cost attribution

Break down the complete projection cost into:

- Execution ordering.
- Canonical activity ownership.
- Turn/Round/Execution hierarchy.
- Consumption analysis.
- Command associations.
- Execution operation construction.
- Usage and metadata aggregation.
- Wall projection.
- Context projection.
- Other substantial work.

Investigate the internal hot paths of whichever components dominate.

In particular, identify why the 535-round recording requires approximately 3.3 seconds of projection preparation despite Q4-P1 and Q4-P3.

Measure operation counts and scaling, not only elapsed time.

Determine whether any remaining repeated scans, pairwise comparisons or repeated semantic lookups are responsible.

## 5. Essential versus deferred computation

Construct a dependency table for the following consumers:

- Initial Round wall.
- Initial selected Round Detail.
- Context wall.
- Flow.
- Search.
- Transcript export.
- Execution documents.
- Metadata and evidence inspection.

For each semantic/projection component, classify it as:

- Required before initial session display.
- Required only by a particular consumer.
- Reusable across consumers.
- Potentially incremental across revisions.

Identify which components could safely become lazy without introducing UI-thread stalls or inconsistent interpretation.

Estimate the measured cost that could be removed from initial preparation.

Do not implement lazy projection in this task.

## 6. Live-update scaling

At representative prefixes of the large recording, append a small batch of subsequent records using the existing live-ingestion path or a faithful headless equivalent.

Measure separately:

- Ingestion of new records.
- Historical reconciliation.
- Snapshot cloning/publication.
- Semantic projection reconstruction.
- Wall/Context reconstruction.
- UI synchronization.

Include at least one append near the end of the 535-round recording.

Determine how much work is proportional to the new records versus accumulated history.

Identify invalidation dependencies that would matter for future incremental projection.

## 7. Memory investigation

Measure:

- Peak working set and private bytes.
- Retained snapshot size where measurable.
- Raw record storage.
- Extracted content storage.
- Context occurrence counts and approximate storage.
- Repeated context references.
- Derived projection storage.
- Snapshot cloning costs.
- Temporary reconciliation/index storage.

Distinguish retained memory from transient preparation allocations.

Do not implement shared storage, Arc/CoW or occurrence interning.

## 8. Prioritized recommendations

Produce a recommendation table containing:

- Measured bottleneck.
- Responsible functions/data structures.
- Proposed optimization.
- Estimated recoverable cost.
- Semantic correctness risks.
- Required equivalence tests.
- Architectural dependencies.
- Expected implementation scope.

Separate recommendations into:

A. Local algorithmic improvements.

B. Recorded-session-specific batching or preparation improvements.

C. Lazy semantic computation.

D. Incremental computation and shared storage.

E. Persistent derived caching.

Prefer eliminating unnecessary work over merely moving it to another thread.

Identify the smallest safe next implementation task with the greatest measured benefit.

Do not recommend a major rewrite unless the evidence demonstrates that local consolidation cannot address the dominant costs.

## 9. Measurement discipline

- Release-mode measurements.
- Same machine, frozen inputs and measurement boundaries.
- Compare instrumentation-enabled and disabled runs to quantify instrumentation overhead.
- Use a small number of representative runs rather than an exhaustive benchmark matrix.
- Avoid per-record diagnostic output during timed runs.
- Preserve current interpretation and behavior.
- Report measurement variance and limitations.

## Constraints

- Investigation only; no production optimization changes.
- Temporary instrumentation and probes permitted.
- Remove all temporary code after collecting results.
- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No new dependencies.
- No PLAN.md or MAP.md access or modification.
- No push or merge.
- Keep private recordings, raw fingerprints and benchmark artifacts outside the repository.

Prioritize ingestion and projection cost attribution if the full investigation cannot fit the time budget. Report unmeasured areas rather than expanding into an open-ended research session.

Archive the investigation report according to AGENTS.md.

Return:

1. Exact evaluated revision.
2. Current baseline measurements.
3. Prefix scaling results.
4. Ingestion and projection cost breakdowns.
5. Essential/deferred dependency table.
6. Live-update and memory measurements.
7. Ranked optimization recommendations.
8. Proposed Q4-P6 implementation scope.
9. Verification limitations.
