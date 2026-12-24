# Q5-D2 — Minimal Intervention and Cost Attribution Audit

- Agent: Pi
- Repository: black-ether/gevh
- Inspected branch: `q5-architecture`
- Inspected revision: `11b4e0d51fa3ebe92d2b4504c3916792ca8d383a`
- Status: complete (audit and temporary experiments only; production tree restored to baseline)
- Deliverable: `tasks/archive/Q5-D2-MINIMAL-INTERVENTION-AUDIT.md`

## 1. Executive conclusion

The remaining costs are not primarily architectural. They are concentrated in three concrete, measured places:

1. **Deep snapshot cloning and disposal are dominated by repeated occurrence storage and payload duplication.**
   At 535 rounds, `Session::clone` allocated **97,623,525 bytes** (about 93.1 MiB) and took **95.63 ms** median. Of that, **65,373,295 bytes (67.0%)** and **63.06 ms** of isolated clone time were the round occurrence-input vectors, and **22,016,615 bytes (22.6%) / 12.66 ms** were `raw_records`. Disposal took **43.47 ms**, of which **26.46 ms** was dropping round input occurrence vectors and **8.37 ms** was dropping raw records. The 48 ms installation/disposal baseline is almost entirely dropping the previous `Session`, not dropping the projection (`Projection` drop was 0.45–0.77 ms; `SemanticProjection` drop 0.77–0.80 ms).

2. **Two small document-construction fixes remove almost all algorithmic waste in complete evidence export.**
   Reusing the existing projection execution order/activity index and indexing recovered-command provenance reduced complete evidence export from **5,121.0 ms to 215.7 ms (−95.8%)**, with byte-identical output, in roughly 150 lines of local changes. The same pair reduced the all-round document probe from **6,965.6 ms to 5,168.9 ms**; the remaining ~5.2 s is dominated by serializing **339.9 MB of repeated retained-input Markdown** in the synthetic all-round metadata loop, not by lookup or provenance algorithms.

3. **Activity-level structural sharing is suitable, but only with no-op mutation short-circuiting.**
   Changing `activities` to `Vec<Arc<Activity>>` reduced 535-round clone to **17.18 ms / 27.85 MB** and disposal to **9.96 ms**. Adding shared immutable payloads (`Arc<Value>` for content/raw records) and shared occurrence strings (`SharedStr(Arc<str>)`) reduced clone to **0.43 ms / 680,963 bytes** and disposal to **0.40 ms**, with live installation/disposal at **1.33 ms** and end-to-end live update at **120.4 ms** (remaining time is projection rebuild ~99 ms plus ingestion/draw). All semantic/fingerprint checks were byte-identical.

4. **Future Turn and Execution wall modes require no new session-sized projections, but Turn/Execution Detail must be composed lazily.** Turn projection data (`TurnProjection`: rounds/executions/activities/messages/final answers/counts/usage/state/timing) and the Execution wall grouping (`WallProjection`: bricks/groups/actions/slots) are already built on every revision; Turn resource access across all turns is 0.001–0.003 ms and yielding a Turn wall would add essentially no computation. Execution Detail metadata is the amplification risk in the current code: building metadata for all 529 executions at 535 rounds took **914.15 ms** (~1.63 ms median each, driven by repeated `execution_order()` sorting/provenance), while operation materialization for all executions was only 1.21 ms and content docs 17.18 ms. Turn Detail must not eagerly materialize all child Round documents: the largest 535-round turn has 184 rounds; naive metadata composition produced **137.6 MB** of child Round Markdown for that one turn and the all-turns composition probe took 7.82 s (worst turn ~3.23 s). Lazy composition over existing leaf resources plus F1/F2 eliminates the risk.

**Recommendation:**

- **Implement now:** (a) F1+F2 document index/provenance reuse; (b) C1+C2+C3 combined activity/payload/string sharing (in that slice, C3 must include conditional mutation guards); (c) move live projection preparation off the UI thread using the existing prepared-install pattern, after the structural-sharing slice makes old-snapshot disposal ~1–2 ms.
- **Implement only if earlier changes leave a measured bottleneck:** C4 occurrence-descriptor interning/compact IDs (primarily retained/ingestion memory after C2+C3); search round-document reuse if search latency matters; incremental projection if ~100 ms live sync work or freshness becomes the bottleneck; F3 borrowed block text is a small cleanup with no measured dominant win; F4/F5 only for giant single-document/reveal cases.
- **When Turn/Execution wall modes are later authorized (not now):** reuse the existing `TurnProjection` and `WallProjection` as derived mode indices (no new session-sized projection), compose Turn/Execution Detail lazily from existing leaf Round/Activity documents, keep search anchored to leaf resources, and rely on C1–C3/C5 + F1/F2 for shared ownership/provenance; do not build Turn Detail by eagerly concatenating child Round documents (measured 137.6 MB / worst-turn 3.23 s).
- **Defer as unnecessary:** comprehensive `SessionBuilder`/`SessionData`/chunked storage engine (C6), reference-based `Document`/`Block` redesign (F6), permanent worker/drop architectures, persistent databases/indexes.

The 402.1 MB all-round Markdown figure is **not** a live-update or ordinary Detail cost. It is the cumulative sum of synthetic calls to `round_document_activity` for every round: 84.5% of it is repeated `Round input content`, which serializes the full content of all 303,682 retained input occurrences even though transcript export renders only newly consumed inputs and no forensic metadata/evidence. The transcript is 3.18 MB for that reason.

## 2. Exact baseline, methodology and verification

- Inspected HEAD: `11b4e0d51fa3ebe92d2b4504c3916792ca8d383a` (clean production tree; only pre-existing untracked `Q5-D-ARCHITECTURE-AUDIT.md`).
- Reference recordings verified before experiments and unchanged at close:

| Recording | Bytes | SHA-256 |
|---|---:|---|
| 45-round (`/q4-p4/45-round.jsonl`) | 1,779,312 | `7659aca5f6959eb1377e265cda0af9012d0773f00c982b9932eb9d542adeb278` |
| 171-round (`/q4-p4/171-round.jsonl`) | 3,682,059 | `2a30a039f8fdd1f787f6be844d2907936f21eb25b47685eabf50ece6f9d189df` |
| 535-round (`/q4-p4/large-11mb.jsonl`) | 12,203,298 | `4292ccb6ea69d599261b268ce32f1cd4cf28aadfb762ffee8409663ba5a1c60c` |

- Environment: existing Windows checkout and release target, `--jobs 1`, one compilation at a time, release profile, serial tests. Host/rust toolchain match the Q4-P7c Windows environment (`rustc`/`cargo` 1.100.0). No worktrees or extra targets were created; no commit/push/merge.
- Method: a temporary `#[cfg(test)]` release probe (removed before close) plus a scoped global counting allocator used only to attribute allocations. Timings are wall-clock medians with observed ranges and sample counts stated per result. Allocations are exact counted bytes/counts for the measured operation. Memory totals are allocation bytes, not Windows private commit; they are therefore smaller than process private commit (for example baseline clone 97.6 MB allocation vs historical ~116 MiB private commit including allocator/process overhead).
- Re-established baseline vs Q4-P7c historical: current baseline clone 95.63 ms median (94.60–114.25, 5 samples) and disposal 43.47 ms (42.36–65.20) are close to historical 106.13 ms / 48.14 ms; live probe methodology/UI selection differed from Q4-P7c's historical 304.44 ms total, so experiment comparisons below use the **same probe harness** before/after, not historical totals. Historical figures are labelled as historical only.
- Semantic verification: `q4p6_fingerprint_probe` fingerprints (session/activities/content/raw/wall/context/transcript/execution/round samples) were captured at baseline for all fixtures, 45/171/535 references and 25/50/75/100 prefixes; every experiment was compared against that baseline and reported `FP_IDENTICAL`. Focused tests were not re-run as full suites; this follows the brief not to repeat full suite builds for temporary probes. No semantic difference was observed in the measured fingerprints.
- Mutation analysis used temporary touch tracking at adapter/model mutation sites plus per-activity component hashes (base, records, completion, links, details, gaps, round inputs/outputs/fields), comparing only touched activities; this has low overhead and preserves mutation order. Occurrence descriptor equivalence counted every descriptor field (`line`, `role`, `content_id`, `evidence`, `phase`, `status`, `reference`), not content ID alone.
- Temporary source trees/diffs and probe logs are outside Git under `C:/Users/ncode/scripts/scratch/gevh/q5-d2/`. At close the production tree is restored to baseline; only this audit deliverable (and pre-existing untracked Q5-D audit) remains.

## 3. Session clone and disposal cost breakdown (Investigation A)

### 3.1 Baseline shape and inline storage

`size_of` at baseline: `Session` 944 B, `Activity` 328 B, `Observation` 112 B, `Occurrence` 136 B, `Round` 168 B, `Link` 32 B, `serde_json::Value` 32 B.

| Recording | Activities | Rounds | Occurrences | Round inputs | Round outputs | Details | Content entries | Raw records |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 45 | 171 | 45 | 3,750 | 3,497 | 88 | 165 | 163 | 365 |
| 171 | 568 | 171 | 48,123 | 47,206 | 350 | 567 | 552 | 1,256 |
| 535 | 1,735 | 535 | 306,418 | 303,682 | 1,008 | 1,728 | 1,704 | 3,807 |

At 535 rounds the baseline 306,418 inline `Occurrence` descriptors alone occupy about 41.7 MB of the vectors; repeated descriptor strings add ~24.15 MB of duplicate heap text. The 535-round clone allocated **97,623,525 bytes / 1,174,990 allocations** and took **95.63 ms (94.60–114.25, 5 samples; 7 taken, first 2 warm-up)**. Disposal took **43.47 ms (42.36–65.20, 5 samples)**.

### 3.2 Exclusive clone attribution (535 rounds, median of 5; exact net alloc bytes)

| Component | Net bytes | Share | Clone ms (range) | Drop ms |
|---|---:|---:|---:|---:|
| Round input occurrence vectors | 65,373,295 | 67.0% | 63.06 (59.81–83.15) | 26.46 |
| Raw records (`BTreeMap<usize, Value>`) | 22,016,615 | 22.6% | 12.66 (12.21–13.34) | 8.37 |
| Extracted content (`BTreeMap<String, Value>`) | 5,482,300 | 5.6% | 2.56 (2.32–2.89) | 0.97 |
| Activity records vectors | 2,617,449 | 2.7% | 2.13 (1.67–2.98) | 0.85 |
| Activity round fields (`usage`, `gaps`, ids, window) | 554,849 | 0.6% | 0.35 (0.30–0.58) | 0.18 |
| Activity details vectors | 431,797 | 0.4% | 0.37 (0.37–0.68) | 0.12 |
| Activity links/gaps/turn/id strings | 416,756 | 0.4% | 0.28 (0.27–0.51) | 0.10 |
| Session records vectors | 319,852 | 0.3% | 0.19 (0.19–0.32) | 0.12 |
| Round output occurrences | 232,470 | 0.2% | 0.23 (0.22–0.49) | 0.09 |
| Activity message completion observations | 216,367 | 0.2% | 0.024 (0.024–0.069) | — |
| Turns + diagnostics + metadata/ids | 19,295 | <0.1% | <0.01 | ~0.01 |
| **Sum of exclusive field clones** | **97,681,045** | ~100% | — | — |
| **Full `Session::clone`** | **97,623,525** | — | **95.63** | **43.47** |

Difference between field sum and full clone was −57,520 bytes (0.06%), within measurement/allocator ordering noise. Sum of exclusive drop medians is ~37.2 ms; the remaining ~6 ms is interleaved deallocation/cache cost. The dominant costs are therefore **heap strings and inline vectors of repeated occurrences**, then **raw-record `Value` trees**, then extracted content. `Observation` native maps, turns, diagnostics and activity headers are small by comparison.

For 171 rounds the same ordering holds: round inputs 10.04 MB/13.40 ms, raw records 7.61 MB/6.41 ms, content 2.59 MB/0.58 ms; for 45 rounds raw records 2.66 MB/2.31 ms, content 0.92 MB/0.38 ms, round inputs 0.75 MB/1.68 ms.

### 3.3 Projection build and disposal

| Recording | `SemanticProjection` build ms | Projection alloc bytes (net) | Drop ms |
|---|---:|---:|---:|
| 45 | 2.87 (2.31–2.97) | 632,612 | 0.07 |
| 171 | 15.31 (14.32–18.46) | 749,394 | 0.14 |
| 535 | 94.04 (82.35–144.50) | 3,448,897 | 0.77 |

`Projection::build` (wall + Context, with semantic cached) took ~24.95 ms at 535 and its drop ~0.45 ms. Dropping a cloned `Session` went from 45.84 ms (no projection) to 44.71 ms with semantic and 44.40 ms with full app projection — within noise. **Installation/disposal (~40–48 ms) is old-session data disposal, not projection disposal.** During a real live install, `install_snapshot` replaces the snapshot and drops the previous one (~40–48 ms at 535); `sync_session` separately rebuilds the projection (~107 ms, including semantic).

## 4. Historical activity mutation measurements (Investigation B)

Full line-by-line incremental ingestion with temporary touch instrumentation and per-activity component signatures. “Changed” means an existing activity's semantic component hash changed; “touched unchanged” means a mutable access path touched an existing activity whose resulting content was identical.

| Recording | Records | New activities | Existing changed | Existing touched unchanged | Updates with existing changed | Updates with unchanged touch | Max changed/update | Finish changed / unchanged |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 45 | 384 | 171 | 128 | 2,225 | 128 | 124 | 1 | 1 / 170 |
| 171 | 1,283 | 568 | 537 | 44,088 | 521 | 510 | 3 | 0 / 568 |
| 535 | 3,964 | 1,735 | 2,193 | 269,597 | 1,471 | 1,441 | 716 (compaction) | 69 / 1,666 |

Change distribution across the 535 updates: zero changed existing = 2,493; one = 1,463; two = 7; 716 = 1 (one compaction event). Component changes at 535: `records` 1,470; `round_fields` (usage/window/response/sampled_through) 899; `details` 529; `outputs` 474; `links` 290 (all link-only reconciliation, 290); `inputs` 0; `completion` 0; `base` 0; `gaps` finish-only +69 activities.

Interpretation by mutation class:

- **Ordinary appends:** new activities (1,735) and appended observation records (1,470 existing activities). New round activities receive their input vectors at creation; no existing round's `inputs` vector was modified in any reference recording (`inputs = 0`). Existing model rounds append outputs (474), details (529), usage/window fields (899).
- **Late evidence / reconciliation:** command-link reconciliation changed 290 existing activities at 535, 16 at 171, 0 at 45, but touched **269,597 / 44,088 / 2,225 unchanged activity instances** along the way. `reconcile_commands_mode`'s update loop mutably borrowed every command in `updates`, retained parent links and pushed the same/chosen parent even when the resulting link set was unchanged.
- **Compaction:** the single 535 compaction touched 1,370 historical activities: 716 legitimately got `window` fields set and 654 were touched unchanged; `window`/`context-window` fixtures show the same pattern (window: 3 finish changes, 5 finish unchanged; context-window: compaction changed 3 activities + 1 record/detail).
- **Turn transitions:** `turn_context`, `task_started`, `task_complete`, token-count and world-state records generally create/close no activity; they register as 0 changed and many unchanged touches when reconciliation runs.
- **Finalization:** `finish` adds gaps to 69 activities at 535, 0 at 171/45, but looped mutably over all 1,735 / 568 / 171 activities (1,666 / 568 / 170 unchanged).
- **Existing content/raw records:** never mutated or replaced in the references. Extraction uses `entry(id).or_insert(value)` and raw rows are inserted by unique line number; they are append-only. This was verified both statically and by map/session fingerprints.
- **Adversarial fixtures:** `codex.jsonl` 101 changed / 2,225 unchanged-touch; `window.jsonl` 2 changed/1 unchanged (+3 finish changes); `context-window.jsonl` 4 changed/7 unchanged; `gev/direct` 1 changed; `gev/need` 2 changed. No existing round-input vector was modified.

### Suitability of activity-level copy-on-write

Activity-level COW is suitable **only if mutation sites avoid `Arc::make_mut` on no-op paths**. The measured unchanged-touch count (269,597 at 535) is two orders of magnitude larger than actual changes (2,193). The specific paths that would trigger unnecessary `Arc::make_mut` cloning are:

1. `codex::reconcile_commands_mode` both update loops — mutable borrow occurs before link equality is checked (dominant: ~267k no-op touches at 535; ~44k at 171).
2. `codex::MessageMatch::reconcile` — borrows activity mutably even when ambiguous or no completion is applied.
3. `codex::finish` and `gev::finish` — iterate all activities mutably; 1,666/568/170 unchanged activities at 535/171/45.
4. `codex` compaction loop — iterates all post-compaction activities mutably; 654 unchanged at 535.
5. `Session::activity` / `round()` — multiple mutable accesses to the same activity within one record; harmless after the first clone if unique, but the record append itself must clone the shared activity once, and conditionally updated turn/response/usage/output fields should be checked before borrowing where possible.

With equality/condition guards (as implemented in C3), only 2,193 existing activity changes plus 69 finish changes cause COW cloning at 535, preserving semantics.

## 5. Structural sharing experiments (Investigation C)

All mutation measurements for the 535-round reference; ranges are observed min–max, sample n=5 for clone/drop, n=10 live updates. All experiments were compiled release and verified with the fingerprint probe (`FP_IDENTICAL`).

| Variant | Clone ms (535) | Clone net bytes | Clone alloc count | Drop ms (535) | Live clone ms | Live install ms | Live total ms | Fingerprints |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| Baseline | 95.63 (94.60–114.25) | 97,623,525 | 1,174,990 | 43.47 (42.36–65.20) | 75.36 (72.78–111.48) | 39.94 (38.94–49.47) | 243.41 (230.76–270.66) | baseline |
| C1 `Arc<Value>` content + raw_records | 97.94 (94.04–118.06) | 70,452,546 | 1,007,690 | 40.58 (38.33–44.93) | 108.73 (81.50–129.93)* | 43.69 (34.97–68.53)* | 337.0* | identical |
| C2 `SharedStr(Arc<str>)` occurrence strings | 46.70 (41.54–49.22) | 61,092,883 | 213,660 | 26.10 (24.65–29.79) | 44.88 (29.97–64.45) | 27.60 (23.35–32.49) | 198.08 (166.22–218.01) | identical |
| C3 `Vec<Arc<Activity>>` + guarded mutation | 17.18 (16.13–23.16) | 27,851,942 | 173,724 | 9.96 (9.61–12.91) | 19.55 (18.34–24.77) | 13.12 (10.39–17.63) | 183.02 (165.19–260.14) | identical |
| C5 C1+C2+C3 combined | 0.43 (0.43–0.50) | 680,963 | 6,424 | 0.40 (0.39–0.40) | 0.66 (0.64–0.89) | 1.33 (1.27–2.19) | 120.39 (106.20–134.03) | identical |

\* C1 live run had high system/allocator variance; full-clone time is not reliably lower because round-input vectors still dominate. Its deterministic win is the 27.2 MB allocation reduction and removal of content/raw clone/drop work.

### C1. Shared immutable payloads (content + raw records) — measured

- `content: BTreeMap<String, Arc<Value>>`, `raw_records: BTreeMap<usize, Arc<Value>>`; serialized JSON unchanged (fields are skipped in `Session` serialization; fingerprint compares content/raw maps explicitly).
- Field clone at 535: content 2.558 → 0.139 ms, 5,482,300 → 197,856 bytes; raw_records 12.662 → 0.069 ms, 22,016,615 → 130,080 bytes. Field drop: content 0.971 → 0.172 ms, raw 8.373 → 0.246 ms.
- Full clone time within noise because round inputs (63–86 ms) dominate; full clone allocation reduced by 27,170,979 bytes (−27.8%). Disposal full median 43.5 → 40.6 ms.
- Source scope: `model.rs`, `mod.rs`, `access.rs`, `codex.rs`, `gev.rs`, `hierarchy.rs`, `semantic.rs`, `operations.rs`, `document.rs`, `semantic/response.rs`, `execution.rs`, and test call sites (~180 changed lines). Public `Session.content`/`raw_records` types change (API impact); semantics preserved.

### C2. Shared occurrence fields — measured

- `Occurrence.{role, content_id, phase, status, reference}` stored as `SharedStr(Arc<str>)`, preserving exact serialized strings and `Debug`.
- Exact descriptor/text statistics at 535: 306,418 occurrences; strings total 24,273,922 bytes vs 128,588 unique bytes → 24,145,334 duplicate bytes; `Occurrence` inline size 136 → 96 bytes (−40 B × ~306k ≈ 12 MB inline); occurrence vectors clone allocations 953,311 → 543; round input field clone 63.06 → 10.43 ms and 65,373,295 → 29,178,048 bytes; details clone 0.373 → 0.118 ms.
- Full clone 95.63 → 46.70 ms (−51.2%), bytes −37.4%, alloc count −81.8%; disposal 43.47 → 26.10 ms (−40.0%). Live total 243.4 → 198.1 ms; install 39.9 → 27.6 ms.
- Source scope: `model.rs` (`SharedStr` + fields), adapter assignments, accessors/document formatting and tests (~220 changed lines). Public occurrence fields change type (API impact); semantics preserved. This is the single largest independent clone/disposal win among C1–C3.

### C3. Activity-level structural sharing — measured

- `Session.activities: Vec<Arc<Activity>>`; `Session::clone` shares all activity payloads. Mutation helpers clone only the changed activity; no-op reconciliation/finish/compaction paths check whether a change is needed before mutable access.
- Full clone 95.63 → 17.18 ms (−82.0%), bytes 97.6 → 27.85 MB (−71.5%), alloc count → 173,724; disposal 43.47 → 9.96 ms (−77.1%); live clone 75.4 → 19.6 ms; install 39.9 → 13.1 ms; live sync still ~128 ms because projection rebuild remains full-session.
- Actual copied activities per live update: new activities created plus only semantically changed existing activities (ordinary updates: 1 new + 0–1 changed; compaction can modify up to hundreds of historical activities legitimately). Historical reconciliation does not defeat sharing when the no-op guard is present; without it, the measured 269,597 unchanged touches would force repeated activity clones. Large round occurrence vectors remain shared with snapshots because the whole `Arc<Activity>` (including `Round.inputs`) is shared until that activity actually changes; changing an activity clones its full round input vector once (e.g., compaction/window changes) — an important remaining limitation.
- Source scope: `model.rs`, `access.rs`, `codex.rs`, `gev.rs`, `group.rs`, `hierarchy.rs`, `document.rs`, `operations.rs`, `projection.rs`, `execution.rs`, and test constructors (~350–450 changed lines). Public `Session.activities` type changes; semantics preserved.

### C4. Shared occurrence descriptors or compact IDs — exact counts + analytical estimate

Exact descriptor equivalence across all fields (`line`, `role`, `content_id`, `evidence`, `phase`, `status`, `reference`):

| Recording | Occurrences | Exact unique descriptors | Exact duplicates | Max repetition | Unique by content ID | Unique by semantic fields | Duplicate string bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| 45 | 3,750 | 323 | 3,427 (91.4%) | 44 | 164 | 200 | 284,130 |
| 171 | 48,123 | 1,120 | 47,003 (97.7%) | 171 | 553 | 723 | 3,648,474 |
| 535 | 306,418 | 3,444 | 302,974 (98.9%) | 432 | 1,705 | 2,167 | 24,145,334 |

Genuinely identical full descriptors are abundant; equivalence is much lower than “same content ID” alone would suggest (3,444 exact descriptor states vs 1,705 content IDs at 535). A compact `OccurrenceId(u32)` table plus interned descriptors would preserve ordering, multiplicity, source line/role/phase/status/evidence/reference exactly. Analytical estimate at 535: descriptor storage falls from ~41.7 MB inline + ~24.1 MB duplicate strings (~65.8 MB) to ~0.47 MB unique descriptors + ~1.23 MB u32 references + ~0.13 MB unique strings (~1.8 MB), saving ~64 MB retained memory; round-input clone would fall from ~65.4 MB/~63 ms to ~1.5 MB/~2–4 ms and disposal similarly if C3/C2 were not present. **Not prototyped** (clearly unmeasured); API/refactor risk is higher than C2/C3, and after C3+C2 the clone benefit largely overlaps (activity vectors/strings already shared), leaving retained/ingestion memory as the main reason to consider C4 later.

### C5. Combined minimal intervention — measured

Combining C1 + C2 + C3 (one release build) gives:

- 535 clone **0.43 ms** (0.43–0.50), **680,963 bytes**, 6,424 allocations; disposal **0.40 ms** (0.39–0.40).
- 171 clone **0.07 ms** (0.07–0.10), 116,150 bytes; 45 clone **0.02 ms**, 44,667 bytes.
- Live 535 update phases (median, range): push 17.54 (0.13–26.33) ms, clone 0.66 (0.64–0.89), install 1.33 (1.27–2.19), sync 99.37 (95.02–102.10), draw 6.29 (5.80–6.62), total **120.39 (106.20–134.03) ms**.
- Remaining clone/disposal bytes at 535: `records` ~0.32 MB + map/vec overhead; session content/raw/activities share. Retained memory also benefits from C2's 40-byte inline occurrence reduction and shared strings; combined ingestion allocates each logical descriptor/string once per history source rather than once per snapshot clone.
- Fingerprints identical. The combination is complementary: C3 removes activity payload clone/disposal; C1 removes extracted/raw payload duplication; C2 reduces occurrence inline/string copy cost and retained duplication.

### C6. Comparison against SessionBuilder/SessionData/chunked storage

Measured remaining costs after C5: clone 0.43 ms/0.68 MB, disposal 0.40 ms/install 1.33 ms; the remaining live cost is **projection rebuild (~99 ms sync, ~75–90 ms semantic + ~25 ms wall/Context)**, and remaining document costs are F1/F2 (evidence 216 ms after both) and output-byte-dominated serialization (402 MB synthetic metadata loop; 3.18 MB transcript). A full `SessionBuilder`/`SessionData`/chunked storage engine would replace much more code and public API than C1–C3 while offering no measured improvement over the 0.4–1.3 ms clone/install result. It could help retained memory/ingestion and future adapters, but is **not justified by measured clone/disposal or document results**. The remaining projection rebuild is better addressed by scheduling it off-thread (G) and optionally an incremental projection only if measured necessary; not by a full storage-engine rewrite.

## 6. Reconciled explanation of the 402 MB Markdown (Investigation D)

### Exact Q4-P7c measurement traced

The 402,134,199-byte figure is the sum of `crate::session::round_document_activity(&session, round)` called once per round in the 535-round reference (535 separate temporary strings, each dropped after measuring its length). It is equivalent to the production Detail Metadata copy/view path (`detail_copy_markdown_selected` with `include_metadata = true`, `src/app/detail.rs`), but looping all rounds in one probe is a **synthetic benchmark**, not a single user request or a single 402 MB allocation.

Builder/serializer: `round_document_activity` in `src/session/markdown.rs` (no `DetailSettings` parameter; it always includes collapsed/raw content using `write_document(..., include_collapsed=true)`). It invokes:
1. Round heading/IDs/turn and model `write_activity_metadata` (including response timing, provenance, raw record metadata).
2. `document::round(session, round)` rendered by `write_document` (`Content`).
3. “Round input content”: **every** `round.inputs()` occurrence, including retained historical context, serialized with `write_occurrence_content` (full semantic content, no dedup).
4. “Evidence”: occurrence fields for every input and output.
5. For each child Execution/Activity: metadata, relationships, command/execution semantic content, and pretty-printed raw invocation/result JSON (`Original invocation · raw`, `Execution result · raw`, unresolved results).

Thus it includes retained context, repeated tool results, raw evidence and occurrence metadata. Transcript export by contrast uses `transcript_with_settings(session, DetailSettings::default())`: header + overview + turn headings + one `write_transcript_round` per round, which uses `document::round` + `write_transcript_document` (folded sections as `<details>`), i.e. only consumed inputs/outputs/children, **no Evidence section, no forensic Metadata/raw, no “Round input content” for all retained inputs**. That accounts for 3,175,217 bytes vs 402,134,199.

### 535-round mutually exclusive byte breakdown (exact, sums to measured output)

| Category | Bytes | Share |
|---|---:|---:|
| Round header + model metadata (`write_activity_metadata`) | 657,595 | 0.16% |
| “Content” heading + round document (`document::round`) | 1,839,945 | 0.46% |
| — of which document body | 1,820,252 | 0.45% |
| “Round input content” input headings | 10,314,574 | 2.57% |
| “Round input content” occurrence content (303,682 occurrences) | 339,927,912 | 84.53% |
| Evidence occurrence fields (inputs + outputs) | 44,613,531 | 11.09% |
| Child execution/command metadata + relationships | 371,641 | 0.09% |
| Child semantic content (observed command + original execution) | 1,986,721 | 0.49% |
| Child raw invocation/result/unresolved JSON | 2,422,280 | 0.60% |
| **Total** | **402,134,199** | **100.00%** |

Inside the Content body, largest section kinds at 535: Result 1,104,061 B; Tool · apply_patch 342,361; Instructions · developer 99,497; Codex expression 82,487; Execution · exec 61,459; header 58,669; Instructions · injected 14,093; Poll · Wait 7,782; Thinking 6,908; Recovered native command 4,654; etc. “Round input content” aggregates to 339,927,912 B across only 1,252 distinct content IDs (top repeated payloads: 17,319,735 B, 15,282,630, 14,829,180, 12,882,163, 9,925,201, 9,885,018, 9,561,123, 9,504,864, 7,208,000, 5,267,196 B). The same content is rendered once as activity content, once in each round input that retains it, and again in transcripts/evidence; repetition is intentional evidence/retention membership in the data model, but `round_document_activity` serializing all retained input bodies for every round is the dominant amplification.

Largest individual round documents: #432 1,598,305 B, #431 1,598,204, #430 1,597,835, #426 1,577,144, #429 1,576,118, #427 1,574,279, #428 1,573,274, #424 1,570,210. Peak single document is ~1.6 MB, not 402 MB.

Transcript breakdown at 535 (3,175,217 B): header 482; session overview 1,312,384 (41.3%); turn headings 721; round documents 1,861,630 (58.6%); fallback 0. Largest transcript rounds: #434 67,172 B, #316 41,568, #186 41,564, #187 41,392, #317 41,183.

Complete evidence export at 535 (4,780,971 B): header/diagnostics 5,660; activity headings 52,017; action bodies 360,130; metadata 888,047; semantic content 2,964,744; evidence fields 404,440; relationships 105,933.

### Metric distinctions (do not conflate)

1. **Final serialized output size:** 402.1 MB cumulative all-round metadata strings; 3.18 MB transcript; 4.78 MB complete evidence; max single round metadata 1.60 MB; persistent session baseline ~97.6 MB clone allocation / ~93 MiB.
2. **Cumulative intermediate materialization:** 402.1 MB of round strings (plus intermediate block strings and formatting buffers) created and freed sequentially by the synthetic all-round probe; similarly 4.78 MB evidence and 3.18 MB transcript each build a single `String` plus block copies.
3. **Peak simultaneous memory consumption:** during all-round loop, one round string (~1.6 MB) plus its Document blocks (~sub-MB) at a time, not 402 MB. Peak live update is dominated by snapshot clone/payload duplication (baseline ~+97.6 MB allocations; C5 <1 MB).
4. **Repeated construction across consumer requests:** ordinary Detail rebuilds per frame (small docs), Flow rebuilds changed places, search rebuilds all 535 round documents per query (102 ms build), metadata copy builds one selected round document, transcript/evidence each build once per export. The 402 MB totals repeated per-round construction across 535 rounds, not one consumer request.

## 7. Document construction cost attribution (Investigation E)

Baseline (unless stated): 535-round reference, release, probe medians/ranges.

| Operation | Time | Output / scope |
|---|---:|---|
| All Round documents (`round_document_activity` × 535) | 7,388.5 ms (7,048.1–7,388.5, n=2; breakdown probe 6,965.6) | 402,134,199 B cumulative |
| Round content only (`round_content_with_settings` × 535) | 184.0 ms (174.0–184.0) | 539,621 B cumulative |
| Transcript export | 166.3 ms (165.5–166.6, n=3; other runs 174–190) | 3,175,217 B |
| Complete evidence export | 5,191.7 ms (5,056.5–5,191.7, n=2; breakdown probe 5,121.0) | 4,780,971 B |
| Search (`"the"`) | 190.7 ms (166.6–190.7, n=2; breakdown probe 174.3) | 10,025 matches |
| Round Detail build (`round_detail_with_header`) selected rounds | 0.09–0.39 ms; largest doc round #434 0.24 ms (0.24–0.28) | 10–547 lines typical |
| Ordinary Detail draw (120×32) selected mid round | 5.58 ms (5.46–5.96) | includes UI surface/wrapping |
| Wall draw (120×32) | 10.66 ms (10.50–11.03) | UI |
| Flow prepare (selected places, cold) | place0 7.42–8.26 ms; places ~0.25–1.49 ms; cached 0.01–0.03 ms | 1–3 docs |
| Query/components at 535 | search: overview build 5.30, overview scan 24.68, round build 101.70, round scan 41.50 ms | 9,202 blocks, 3,057,019 B text |

- **Evidence export attribution (before F1/F2):** total 5,121 ms. Counter measurement: 2,270 calls to `Session::execution_order()` (one per activity in `write_relationships`, each re-sorting activities and re-parsing timestamps), plus per-activity metadata fallback that scans all executions and materializes all operations/provenance. F1 alone (remove repeated order sort/parse) saved **3,741 ms** (5,121 → 1,380 ms); F2 alone (index provenance, remove repeated operation materialization) saved **1,392 ms** (5,121 → 3,729 ms); both together took **215.7 ms**. Remaining 216 ms is block construction, content document builds, metadata formatting, evidence/relationships text and final Markdown writes. Metadata/evidence bytes are 888 KB + 404 KB + 106 KB but their algorithmic lookup cost dominated; owned strings alone were not the dominant evidence cost.
- **All-round construction attribution:** 84.5% of output bytes are repeated input content (339.9 MB); 11.1% evidence fields (44.6 MB); content body 1.83 MB. F1+F2 reduced time 6,965.6 → 5,168.9 ms (24% / 1.8 s) by removing relationships/provenance overhead inside round child documents; the remaining ~5.2 s scales with serializing 340 MB + 44.6 MB of text, not semantic sorting/materialization. `round_document_activity` invokes `write_occurrence_content` 303,682 times, repeating serialization of 1,252 distinct contents.
- **Transcript:** dominated by round/overview Markdown serialization (1.86 MB rounds + 1.31 MB overview); no metadata/evidence/provenance scans. F1/F2 did not materially change transcript time (166–183 ms).
- **Search:** 101.7 ms round document construction vs 41.5 ms scanning; round document build is the largest component (58%); `block_text` copies and lowercase char vectors add scan cost; F3 removed block-text copies but made no measurable difference (198 ms in noisy run) because construction and char lowering remain. Search is not dominated by owned strings exclusively; it is dominated by building 535 documents per query.
- **Ordinary Detail/Flow:** ordinary Detail document build is 0.1–0.4 ms vs 5.6 ms draw; Flow cold overview is ~7–8 ms mainly eager supplementary/overview construction, cached Flow prepare is ~0.01–0.03 ms. Flow's visible-window preparation is already cheap; the historical multi-second costs are full-document/export/synthetic-loop costs, not per-frame Flow.

## 8. Minimal document intervention results (Investigation F)

All experiments isolated on baseline except F1+F2 combined; fingerprints identical for F1, F2, F3 and combined.

### F1. Reuse existing execution-order and activity indexes — measured

Changes: `markdown::write_relationships` iterates `access.activities()` (projection `execution_order`) instead of calling `Session::execution_order()`; `document::model` and `execution::metadata` read projection order; hot `Session::resolve` calls in document/execution/markdown use `semantic_projection().activity_index`. Approx scope: ~4 files, ~60–80 add/delete.

| Metric (535) | Before | After F1 |
|---|---:|---:|
| Evidence export | 5,121.0 ms | 1,379.9 ms (−73.1%) |
| Evidence `execution_order` calls | 2,270 | 0 |
| All-round breakdown probe | 6,965.6 ms | 6,056.6 ms (−13.1%) |
| Evidence bytes / fingerprints | 4,780,971 B | identical / `FP_IDENTICAL` |

Remaining `resolve` counter stayed 2,326 because remaining calls are in hierarchy/semantic helper paths outside the replaced document hot paths; the 3.74 s win is from eliminating per-activity re-sorting/timestamp parsing.

### F2. Indexed provenance lookup — measured

Changes: add `SemanticProjection.recovered_provenance: BTreeMap<String, Vec<String>>`, built once from projected operations in `operations::recovered_provenance_index` (using projected command native/invocation ids and evidence without `materialize_detail` clones); metadata in `execution.rs` and Markdown metadata in `markdown.rs` read the index instead of scanning all executions/materializing operations. Scope: ~4 files, ~90–120 lines.

| Metric (535) | Before | After F2 |
|---|---:|---:|
| Evidence export | 5,121.0 ms | 3,729.3 ms (−27.2%) |
| All-round breakdown probe | 6,965.6 ms | 5,991.1 ms (−14.0%) |
| Evidence bytes / fingerprints | 4,780,971 B | identical / `FP_IDENTICAL` |

### F1 + F2 combined — measured

Evidence export **5,121.0 → 215.7 ms (−95.8%)**; all-round breakdown 6,965.6 → 5,168.9 ms (−25.8%); 171 evidence 396.5 → 43.3 ms; 45 evidence 37.4 → 8.4 ms; fingerprints identical. The two fixes are independent and additive (F1 removes sorting, F2 removes provenance scans/materialization).

### F3. Borrowed block text — measured

Changes: `document::block_text` returns `Cow<'_, str>` (borrowing Text/Code/Command/Diff/Section/Metrics; owning composed Field/Summary/Message); `Body::block` no longer calls `block_text` for every non-Message block; search wrapper uses `Cow`. Scope: 3 files, ~50–70 lines.

Result at 535: search 198.3 ms in the run vs baseline 190.7 (174.3 breakdown; noise; no improvement), selected Detail build 0.18 vs 0.19 ms, Flow selected places unchanged within noise (cold overview 6.23 vs 7.42/8.26 ms, likely noise), all-round/evidence unchanged. Fingerprints identical. It removes unnecessary copies but is **not a significant measured contributor**; defer unless combined with a larger document/renderer change.

### F4. Ordinary Detail reuse — measured upper bound

Ordinary Detail rebuilds its Document/lines each draw. Measured build (`round_detail_with_header`) is 0.09–0.39 ms for ordinary selected rounds and 0.24 ms for the largest-round document, versus 5.58 ms total draw. A cache keyed by revision/resource/settings/expansion could save at most ~0.1–0.4 ms per unchanged frame (<7% of Detail draw on these recordings) and risks cache invalidation/staleness; `detail_sections` rebuild is on section toggle, not every frame. Not a dominant bottleneck; defer unless a giant single-round or playback-reveal profile shows build cost rising above draw cost.

### F5. Deferred hidden and folded content — measured/analytical

- Interactive ordinary Round Detail builds all consumed-input/output blocks before settings filter/collapse, but the whole Round Detail build is only 0.1–0.4 ms; hiding/collapsing cannot save a large fraction of that.
- Flow cold session overview takes ~7–8 ms once because `session_overview` eagerly builds nested supplementary activity documents even though the Supplementary section is folded. Lazy overview/supplementary construction could remove a one-off few ms on first Flow open; cached Flow prepare is 0.01–0.03 ms.
- The 402 MB all-round figure is not an interactive hidden-section path; it explicitly requests include_collapsed/raw output. Deferring hidden payload construction would require lazy block/text representation (F6-level complexity) for at most modest interactive gain. Preserve headers, disclosure, search, copy/export and reveal boundaries if ever implemented.

### F6. Reference-based documents — comparison

After F1/F2, evidence export is 216 ms; transcript 166–190 ms; search 174–198 ms; interactive Detail/Flow are sub-millisecond to ~10 ms draw. The remaining all-round 5.2 s / 402 MB is output-byte-dominated (the consumer requests 402 MB of Markdown from 303,682 input occurrences); a reference-based `Document`/`Block` plan could avoid intermediate block text copies (content body 1.82 MB per aggregate) but cannot avoid writing the requested output bytes. Changing `Document`/`Block` to borrowed/reference blocks would touch builders, Body, Markdown, Flow caches and selection lifetimes with high semantic risk for little measured gain over F1/F2. **Not justified now.** The far smaller F1/F2 changes capture the measured algorithmic wins.

## 9. Publication scheduling findings (Investigation G)

Measured baseline at 535 (4-record update, 10 samples, natural UI path: install then sync):

| Phase | Median (range) ms | Where it runs today |
|---|---:|---|
| Incremental ingestion push | 13.98 (0.25–21.35) | Reader worker |
| Snapshot clone | 75.36 (72.78–111.48) | Reader worker |
| Publication handoff | ~0.002–0.02 | Reader → UI slot |
| Install/replace (drop old snapshot) | 39.94 (38.94–49.47) | UI thread |
| `sync_session` projection + view reindex | 106.87 (102.40–115.43) | UI thread |
| — semantic projection inside sync | 83.04 (80.43–96.51) | UI thread (lazy inside projection) |
| — wall + Context with semantic cached | ~24.95 | UI thread |
| UI draw (120×32) | 5.74 (5.42–6.08) | UI thread |
| **End-to-end total** | **243.41 (230.76–270.66)** | — |

Total processing work ~243 ms; reader occupancy ~89 ms (push+clone); UI blocking ~153 ms (install 40 + sync 107 + draw 5.7); projection preparation ~108 ms; disposal old snapshot ~40–48 ms (drop of `Session`, not `Projection` 0.45–0.77 ms).

With C5 structural sharing: push 17.54, clone 0.66, install 1.33, sync 99.37 (semantic ~75–90 + wall/Context ~24), draw 6.29; total 120.39 ms. UI blocking is now dominated by projection rebuild (~99 ms), not clone/install/draw.

Scheduling evaluation:

- **Moving projection preparation off the UI thread is sufficient for responsiveness only if old-snapshot disposal is also cheap or relocated.** At baseline, moving semantic+wall/Context (~108 ms) to the worker leaves install/drop (~40–48 ms) + draw (~6 ms) on UI (~46 ms per update) — still noticeable. With C2 disposal 26 ms, still high; with C3 10 ms, borderline; with C5 0.4–1.6 ms, UI work becomes install+reindex+draw ~8 ms, which is responsive. Alternatively, without structural sharing, swap the old snapshot out and drop it on the worker/drop queue; this requires keeping latest-wins/bounded pending and a clear ownership/drop policy but can remove the 40–48 ms UI stall.
- **Minimum scheduling changes:** extend the existing one-slot live publication value to carry the prepared snapshot **and its `Projection`** (reusing `PreparedRecording`/`Workspace::install_prepared` atomic-install shape), built on the reader/worker before publication; UI installs prepared snapshot+projection, increments revision, reindexes views, and never calls `SessionRecord::reproject()`/lazy semantic build on the live path. Preserve the existing `Reader` latest-wins slot, stale-revision rejection, cancellation/drop join, final `Finished` delivery, and one active reader per live record. If projection is prepared on the same reader thread, ingestion responsiveness is delayed by projection time (~100 ms) under rapid appends; the file remains external authority and latest-wins still converges, but if ingestion freshness matters a single bounded projection stage per live binding (or lowering frequency/coalescing before projection) is the next minimum change. Do not build a permanent generic worker architecture in this phase; no such production change was made.
- **Update freshness:** with worker preparation, UI always installs the latest complete prepared revision; obsolete unread slot updates are already replaced/dropped in the worker, and stale revisions are rejected by revision identity. Total work is unchanged (~120 ms with C5; ~240 ms without), only its thread placement changes. If total worker latency is too high for rapid updates, the remaining ~100 ms projection rebuild or session ingestion should be optimized separately (e.g., incremental projection only if measured necessary).

## 10. Comparative cost-benefit matrix

| Alternative | Clone ms / bytes (535) | Disposal / install | Static/publication | Live update | Source scope (approx) | API changes | Semantic risk | Remaining limitations |
|---|---|---|---:|---|---:|---|---|---|---|
| Baseline | 95.6 ms / 97.6 MB | 43.5 ms / ~40–48 ms | no | 243.4 ms | — | — | — | deep clone + full UI projection |
| C1 Arc content/raw | 97.9 ms* / 70.5 MB | 40.6 ms / ~40 ms | partial | ~same* (noisy) | ~180 lines, 10 files | public map value types | low (JSON same) | round inputs dominate; full-clone time unchanged |
| C2 SharedStr occurrence fields | 46.7 ms / 61.1 MB | 26.1 ms / ~27.6 ms | partial | 198.1 ms | ~220 lines, ~8 files | public occurrence field types | low (serialization same) | occurrence descriptors still inline; no whole-descriptor interning |
| C3 Arc<Activity> guarded | 17.2 ms / 27.9 MB | 10.0 ms / ~13.1 ms | partial | 183.0 ms | ~350–450 lines, ~12 files | public activities vector type | medium (mutation guard correctness; verified fingerprints) | changed activity clones its full round input vec; projection still full-session |
| C4 compact IDs / Arc descriptors | analytical: ~2–4 ms / ~1.8 MB | analytical ~1–3 ms | potential | analytical | large (>600 lines, accessors/adapters) | high (occurrence references) | medium-high (ordering/multiplicity mapping) | not prototyped; largely overlaps C2+C3 clone benefit; retained memory only |
| C5 C1+C2+C3 | 0.43 ms / 0.68 MB | 0.40 ms / 1.33 ms | still UI projection | 120.4 ms | ~500–700 lines, ~15 files | combined public type changes | low-medium (fingerprints identical across refs/fixtures) | projection rebuild ~99 ms remains; mutation code needs guards |
| C6 SessionData/chunked storage | not needed for measured costs | — | proposed | projection still full unless changed | very large | very high | high | unjustified measured cost/benefit |
| F1 execution order/index reuse | n/a | n/a | document | evidence 5,121→1,380 ms (−73%) | ~60–80 lines, 4 files | none | very low (identical output) | does not index provenance |
| F2 indexed provenance | n/a | n/a | document | evidence 5,121→3,729 ms (−27%) | ~90–120 lines, 4 files | internal projection field | very low (identical output) | still per-activity sorting without F1 |
| F1+F2 combined | n/a | n/a | document | evidence 216 ms (−95.8%); all-round 6,966→5,169 ms | ~150–200 lines, ~5 files | none/internal | very low (identical) | 402 MB synthetic output serialization remains |
| F3 borrowed block text | n/a | n/a | render/search | search no measurable win (198 vs 174–191 ms noise) | ~50–70 lines, 3 files | none | low (identical) | search still dominated by document build; Body clones not dominant |
| F4 Detail cache | n/a | n/a | frame | saves ≤~0.1–0.4 ms/frame vs 5.6 ms draw | ~100–200 lines | none | low-medium cache invalidation | small benefit; reveal/layout invalidation complexity |
| F5 deferred hidden/folded | n/a | n/a | frame | cold Flow overview ~7–8 ms one-off; round Detail build 0.1–0.4 ms | large (lazy blocks) | none/internal | medium (disclosure/search/copy/reveal) | low interactive gain; high preservation burden |
| F6 reference-based Document/Block | n/a | n/a | all docs | after F1/F2 evidence 216 ms; all-round output still 402 MB | large redesign | internal/public Document | high | doesn't remove requested serialization bytes; unjustified now |
| H Turn wall / Turn Detail | 0 new session-sized projections | none | Turn wall slots T (4 at 535), resource access 0.003 ms | Turn Detail lazy summary only; naive child metadata composition up to 137.6 MB / 3.2 s worst turn | small view/Detail/Flow composition; no new session copy | DetailId/FlowPlace/SearchResource variants | low if lazy; high if eager child-round docs | must not eagerly materialize all child Round documents; preserve leaf identities/search |
| H Execution wall / Execution Detail | reuse existing eager WallProjection (18.54 ms at 535) | none | derived from existing bricks/groups/actions/slots | baseline all-exec metadata 914 ms (~1.63 ms each), content docs 17.18 ms, ops 1.21 ms; F1/F2 remove metadata sorting/provenance amplification | small view/Detail composition; optionally lazy WallProjection | DetailId/FlowPlace/SearchResource variants | medium if metadata eager/repeated | operation materialization clones per call; keep metadata lazy/shared, reuse F1/F2 indexes |

## 11. Recommended minimum implementation sequence

1. **Implement now — F1 + F2 document indexing (Q5.2 minimal slice).**
   - Problem solved: repeated per-activity execution-order sorting/timestamp parsing and repeated execution/operation scans for recovered provenance dominate evidence export and inflate round metadata/document construction.
   - Why smaller is insufficient: each alone leaves the other dominant loop (F1 alone leaves 1.38 s provenance; F2 alone leaves 3.74 s sorting); together they remove 95.8% of evidence export cost with byte-identical output.
   - Measured improvement: 535 evidence 5,121.0 → 215.7 ms; 171 396.5 → 43.3 ms; 45 37.4 → 8.4 ms; all-round probe 6,965.6 → 5,168.9 ms; fingerprints identical.
   - Code scope: `model.rs` (cached resolved helper), `projection.rs` (+recovered_provenance field), `operations.rs` (+index builder), `execution.rs`, `markdown.rs`, `document.rs` (~150–200 lines; no serialized format/API change).
   - Existing code disappears: per-activity `execution_order()` calls in relationships/metadata/model indexing; per-activity execution scans and `materialize_operations` provenance calls in metadata paths (direct `ExecutionResource` methods can remain for external API/tests or delegate to index).
   - Remains unchanged: Document/Block ownership, required output formats, every consumer’s section/text ordering, search/copy/transcript/evidence semantics; full 402 MB output still emitted when requested—next document costs are output bytes, not algorithms.
   - Subsequent architectural work: not justified for document construction by these measurements; only search-specific plan reuse or streaming would still be candidates if measured.

2. **Implement now — C1+C2+C3 structural sharing ownership slice (Q5.1 minimal slice).**
   - Problem solved: deep snapshot clone/disposal and payload duplication; occurrence string/vector copying dominates live publication and memory.
   - Why smaller is insufficient: C1 saves 27.2 MB but leaves round-input clone ~65 MB/63 ms; C2 cuts clone to 46.7 ms/61 MB but leaves inline descriptor copies and payload/activity deep copies; C3 cuts clone to 17.2 ms/27.9 MB but leaves raw/content deep maps; all three together cut clone to 0.43 ms/0.68 MB and disposal to 0.40 ms.
   - Measured improvement: clone 95.63 → 0.43 ms, 97.6 → 0.68 MB, allocations 1.17M → 6.4k; disposal 43.47 → 0.40 ms; live install 39.94 → 1.33 ms; live total 243.4 → 120.4 ms; fingerprints identical across fixtures/references/prefixes.
   - Code scope: `session/model.rs`, `session/mod.rs`, adapters (`codex.rs`, `gev.rs`), access/document/operations/projection/hierarchy/group/execution and tests (~500–700 lines, ~15 files). Public `Session.content`, `raw_records`, `activities` and `Occurrence` field types change if implemented literally; if public API compatibility is required, wrap them behind internal `Arc` storage/accessors (additional glue, same semantics; define removal point for any compatibility facade).
   - Existing code disappears: deep-cloning of activities/occurrence strings/payload `Value` trees in `Session::clone`; repeated make-mut cloning on no-op reconciliation/finish/compaction; `ProjectionCell` reset semantics become cheap/irrelevant; duplicate occurrence heap strings across snapshots (and history copies); raw/content value copies per snapshot. No-op mutable paths must be converted to compare/guard before `Arc::make_mut` as measured (269,597 unchanged touches at 535).
   - Remains unchanged: stable IDs, raw evidence, content IDs, occurrence ordering/multiplicity/evidence fields, serialized session/inspect shapes, playback/reveal/selection semantics. C3 still clones a whole Activity (including large Round input vector) when that activity is genuinely modified (e.g., compaction window changes, several hundred activities); C2 leaves descriptor interning optional; projection rebuild remains full-session (~100 ms) on the UI until step 3.
   - Subsequent architectural work: comprehensive SessionBuilder/chunked storage (C6) is not justified; C4 descriptor interning is only a possible later retained-memory optimization if ingestion/retained memory remains important.

3. **Implement now (after step 2) — live prepared-projection publication (Q5.1b scheduling).**
   - Problem solved: with C5, live UI still blocks ~99 ms in `sync_session` (semantic ~75–90 + wall/Context ~24) plus draw; the reader thread only prepares snapshot clone (~0.7 ms).
   - Why smaller is insufficient: merely moving semantic preparation without installing a prepared `Projection` still leaves `reproject` on UI; and without step 2 old-snapshot disposal ~40–48 ms would remain on UI and require relocation. With step 2 disposal is 0.4–1.6 ms, so projection preparation is the only remaining large UI block.
   - Measured improvement expectation (measured components): worker worker-side preparation adds ~100 ms to total worker work (~120 ms total with C5); UI blocking falls from ~107 ms (install+sync+draw) to ~8 ms (install 1.3 + reindex + draw ~6.3); latest-wins one-slot coalescing preserved; fingerprints of installed snapshot/projection unchanged. (Scheduling prototype not implemented; numbers are measured component sums, not a new end-to-end scheduling measurement.)
   - Code scope: reuse/extend `PreparedRecording` shape and `Workspace::install_prepared` atomic path; live `Reader`/binding publishes snapshot+prepared `Projection`; UI `sync_session` reindexes views without rebuilding projection; keep one-slot latest-wins, stale revision rejection, finish delivery, cancellation/join. No permanent generic worker architecture needed. If ingestion freshness under continuous appends is measured to suffer from ~100 ms reader occupancy, add one bounded prepared-projection stage/coalescing point; otherwise same reader thread is the minimum change.
   - Remains unchanged: session identities, revision semantics, playback/reveal, independent views, disposal/cancellation contracts.
   - Subsequent work: incremental projection only if remaining ~100 ms total work causes freshness/CPU bottleneck; not justified yet.

4. **Future authorized feature (not an implementation in this audit) — H minimal shared architecture for Turn/Execution walls.**
   - **What is already available:** `SemanticProjection` already owns `TurnProjection` (id/number/state/rounds/executions/activities/counts/final_answers/messages/usage/started/completed/duration) and all execution/ownership/command/consumption indexes; `WallProjection` already owns execution bricks, inference groups, action groups and activity-to-slot aliases. No new session-sized projection or index is required for Turn or Execution walls. `SessionView` already has per-mode `WallState`/geometry slots and `SessionRecord` shares one snapshot+projection across all panes/views.
   - **Smallest shared architecture:** derive Turn wall slots directly from `projection.turns` (T = 4 at 535; negligible) and expose Execution wall slots/identity from the existing revision-scoped `WallProjection` (do not build a second execution projection, do not clone per-mode id strings; derive slot/id views by index or shared references). Add a public Turn resource target identity (session-qualified stable Turn id) and resolve Execution targets to existing activity/execution identity; reuse `DetailId`/`FlowPlace`/resource identity rather than creating parallel session data.
   - **Turn Detail:** compose a lightweight turn document from existing TurnResource summaries/counts/usage/final answers/messages plus **references** to child rounds/executions; materialize a child Round/Execution document only when expanded/visible (Flow bounded window / disclosure). Do not concatenate child Round documents eagerly. Measured risk: largest 535 turn has 184 rounds; naive `round_document_activity` child composition totals 137.6 MB Markdown for one turn; worst-turn combined build/serialize probe 3.23 s. Content-only child Round composition is much smaller (max turn 201 KB content / 695 KB block text) but still should be lazy/bounded.
   - **Execution Detail:** use existing `ExecutionResource`/`ActivityResource` content plus metadata/evidence sections; reuse F1/F2 revision indexes so metadata/provenance does not re-sort executions or scan all executions/materialize operations. Keep full metadata lazy (current ordinary Detail behavior); avoid eagerly building metadata for all executions in a turn. Measured baseline all-529-execution metadata 914 ms (~1.63 ms each); operations 1.21 ms, content docs 17.18 ms, action docs 3.66 ms. If repeated operation materialization remains measurable, make `ExecutionResource::operations()`/`materialize_detail` borrow/cache projected operation views per revision rather than cloning argument/script strings per call; C3 activity sharing already makes projected data immutable/shareable.
   - **Shared Flow/search/copy/selection:** keep canonical searchable resources at leaf content owners (Overview/Round/Activity/Context; do not add Turn/Execution search resources that re-scan the same child content and duplicate matches). Turn/Execution Flow places can be navigation anchors that resolve to child leaf places/documents; Turn/Execution copy/export can reuse leaf document/serializer builders rather than a new serializer. Selection/copy keys already carry session/revision/target/settings; extend target variants only, no session data copies. Multiple panes in different modes share the single snapshot+projection per `SessionRecord`; per-view state/geometry and per-pane rendered Flow windows remain independent. F4/F6 plan caches, if ever added, must key by revision/resource/settings and hold shared plans/rendered windows without duplicating session payloads.
   - **Eager vs on-demand wall preparation:** all four walls can be prepared from existing projection at negligible extra cost (Turn wall slots T, Round slots R, Execution slots from existing WallProjection bricks B, Context rows existing). Existing `wall_projection` is already eager at 18.54 ms (535), alongside semantic 86.29 ms and Context 7.50 ms; if profile shows it, build Execution grouping lazily once per revision on first Execution wall/Detail/action need instead of every projection build. Never materialize per-target Detail documents for all wall slots eagerly.
   - **What survives from earlier proposals:** C1–C3/C5 snapshot/payload/activity sharing remains fully effective and more valuable with multiple panes/modes (one shared revision for all views); F1/F2 indexes and provenance are directly required by Execution/Turn metadata reuse; F3/F5 lazy/borrowed content supports Turn/Execution composition; F4 detail caching should be shared by revision/resource rather than per-pane session copies; F6 full reference Document redesign is still unnecessary if Turn/Execution Detail composes existing leaf resource documents lazily. C6 storage rewrite still not justified.

5. **Implement only if earlier changes leave a measured bottleneck.**
   - **C4 compact occurrence IDs/descriptor interning:** consider only if retained/ingestion memory remains a target after C2+C3 (measured exact duplicates 98.9%; analytical ~64 MB retained savings at 535), or if C3 cannot be adopted; high API/accessor scope, not prototyped.
   - **Search document reuse/plan reuse:** baseline/after F3 search ~174–198 ms dominated by rebuilding 535 round documents (102 ms) and scanning (42 ms). If search latency matters, cache/reuse revision-scoped round plans without changing results; not a persistent index by default.
   - **F4 ordinary Detail cache / F5 lazy hidden content:** only if profiling of giant single-round, collapsed/huge overview, or playback-reveal frames shows build cost comparable to draw; current measured round build 0.1–0.4 ms vs 5.6 ms draw and Flow overview cold ~7–8 ms one-off. Preserve disclosure/search/copy/reveal boundaries.
   - **F3 borrowed block text:** optional small cleanup/no-copy improvement, measured no significant runtime win; not a priority.

6. **Defer as unnecessary.**
   - **C6 full SessionBuilder/SessionData/chunked-storage prototype/storage engine:** no measured need after 0.43 ms clone / 0.40 ms disposal; high migration/API/semantic risk.
   - **F6 reference-based Document/Block/DocumentPlan redesign or universal DocumentSink:** evidence 216 ms after F1/F2; all-round cost is output-byte volume, not block ownership; transcript/search interactive costs do not justify high-risk type redesign.
   - **Permanent worker/drop architecture, persistent document/search indexes/databases:** keep scheduling minimal and on-demand; revisit only with measured need.

## 12. Remaining unknowns and risks

- C4 descriptor-sharing/compact-ID experiment was **not prototyped**; its savings are analytical from exact measured descriptor/string counts. Ordering/multiplicity/evidence preservation in such a refactor needs a dedicated equivalence suite.
- F4 caching, F5 deferred hidden/folded construction, and F6 reference-based documents were evaluated using measured build/draw upper bounds and byte attribution, not full prototypes; their semantic risk (cache invalidation, disclosure/search/copy/reveal boundaries, borrowed lifetimes) is correspondingly less exercised.
- C1–C3/C5 fingerprints matched across fixtures, 45/171/535 references and prefixes, covering session data, raw/content, wall/Context, transcript, evidence and round samples; full Windows default/vt100 suites were not run for temporary probes (per brief), so a production implementation still needs focused plus complete regression verification. Playback seek/playback-prefix UI behavior and physical interactive checks were not re-exercised for the temporary patches; fingerprint prefixes and existing semantics were preserved.
- C3 mutation guards are semantic-critical. Re-running mutation analysis on a real implementation should verify that reconciliation, compaction, finish and duplicate-ID edge cases still guard no-op writes correctly; any missed guard degrades performance (extra Activity clones) or changes order if written incorrectly. The measured unchanged-touch paths (269,597 at 535; 44,088 at 171; 2,225 at 45) identify where guards matter.
- C3 shares an entire Activity, so a genuinely changed activity with a large round input vector still clones that vector once (e.g., compaction changing window fields on hundreds of historical model activities; measured 716 changed activities in the compaction update at 535). Combined with C2 this clone is now ~29 MB/10 ms if all changed at once, still far below full-session clone; C4 would reduce even that retained vector, but is not needed for the dominant steady-state update.
- Measurements were on one Windows host with a counting global allocator/probe instrumentation; absolute times vary run-to-run (notably C1 live run and F3 search). Exact allocation bytes/counts are deterministic; times are medians/ranges shown. Process private-commit memory was not re-profiled with the patched allocator; historical 116 MiB included process/allocator overhead vs measured 97.6 MB allocation.
- Projection rebuild remains O(session) (~100 ms at 535) even with C5; moving it off UI fixes blocking but not total work or worst-case freshness under very fast continuous appends. Incremental projection is a separate optimization with retroactive-link/ownership equivalence risk; measure before implementing.
- Public API compatibility: C1/C2/C3 change public field types (`Session.content`, `raw_records`, `activities`, `Occurrence` strings). If external API stability is required, implement private storage/accessors or an explicit migration; any compatibility layer must have a defined removal point. Internal fingerprint/serialization behavior can remain identical.
- `round_document_activity` deliberately emits all input/evidence/raw metadata; the 402 MB cumulative output is a synthetic all-round loop, but the same path is used for single-round Detail Metadata copy (max measured 1.60 MB per round), which can still be expensive on live UI if invoked on a large round; F5/F6 could reduce intermediate block copies but not requested output bytes, and should not silently drop repeated content or change evidence semantics.
- Future Turn/Execution wall modes were measured through existing resource access and document builders only; no new mode/Detail/Flow types were prototyped. H measurements show no additional session-sized projection is needed, but Turn/Execution Detail composition, lazy child-round materialization, Flow anchors and search leaf-resource mapping need explicit tests when modes are authorized. Baseline execution metadata amplification (914 ms for 529 executions) is removed by F1/F2 in the measured document paths; any new Execution Detail builder must read the shared provenance index/activity index rather than reintroducing per-call `execution_order()`/operation scans.
- No production changes, dependency changes, commits, pushes or merges were made; frozen recordings and hashes are unchanged; temporary probe/instrumentation and experimental source copies remain only in the scratch directory outside Git.


## 13. Additional Investigation H — Future Turn and Execution wall modes

### 13.1 Inspected hierarchy, wall modes, projection and view state

Inspected at baseline `11b4e0d` (`src/session_view.rs`, `src/app.rs`, `src/app/workspace.rs`, `src/app/detail.rs`, `src/app/search.rs`, `src/session/flow.rs`, `src/session/hierarchy.rs`, `src/session/projection.rs`, `src/session/group.rs`, `src/session/document.rs`, `src/execution.rs`, `src/ui.rs`).

- `WallMode` currently exposes only `Round` and `Context` (`WallMode::ALL = [Round, Context]`). `WallMode::Execution` is a compatibility alias to `Round` for retired saved layouts; Turn mode does not exist. Even so, the semantic projection and app projection already compute both Turn hierarchies and the full Execution/action grouping.
- `SessionView` already stores independent `WallState` per `WallMode` in `BTreeMap<WallMode, WallState>` plus per-view geometry/flow cache; `SessionRecord` owns one snapshot and one revision-scoped `Projection` shared by every pane/view of that session. Adding modes to `WallMode::ALL` gives independent selection/scroll/geometry per view without copying session data.
- `DetailId` currently has `Demo`, `Imported(id)`, `Input{round,source}`, `Supplementary`; `DetailTarget` is session-qualified. `FlowPlace` currently has `Session` and `Round(id)`; `SearchResource` has `Overview`, `Round(id)`, `Activity(id)`; search scans session overview + every Round document (plus no-round fallback). Copy/selection key on revision/target/settings/target resource.

### 13.2 Existing Turn/Execution data already constructed

| Data | Where already built | Current consumer even without modes |
|---|---|---|
| Turn identities/order/state | `SemanticProjection.turns`, `turn_by_id` | Search metadata, transcript turn headings, hierarchy APIs, ownership/association |
| Turn membership: rounds, executions, activities, counts (rounds/executions/commands) | `TurnProjection` in `projection::build` | `TurnResource` APIs, ownership, transcript, tests |
| Turn final answers, request/steering messages, usage summary, started/completed/duration | `TurnProjection.final_answers/messages/usage/...` | `TurnResource` API, transcript/Detail helpers |
| Execution operations, status, wrapper, unresolved results, lifecycle | `ProjectedExecution` for all executions via `operations::analyze_all_executions` in every projection build | Round/Execution Detail, metadata/evidence, exports |
| Execution↔round links, command↔execution, result consumption, activity ownership, associations, round_links | `SemanticProjection` | Hierarchy, ownership, Context, documents, search |
| Execution wall grouping: bricks, inference groups, action groups, all-activity slot aliases | `WallProjection` built eagerly by `app::Projection::build` on every snapshot/reproject | Action/group Detail and evidence classification even though Execution mode is retired |
| Round wall slots/round ids/groups | `Projection.wall_ids`/`wall_groups` (round IDs; `wall_groups` identity) | Round wall/Detail/Flow |
| Context rows/references/first-retention | `Context::new` in `Projection::build` | Context wall/Detail |

Measured shapes and projection costs (release probe, recorded references; n=5 projection runs):

| Recording | Turns | Turn rounds | Turn executions | Rounds | Executions | Total ops (max/exec) | Wall bricks / groups / actions / slots | Semantic ms | Wall ms | Context ms |
|---|---:|---|---|---:|---:|---|---|---:|---:|---:|
| 45 | 4 | [21,3,11,10] | [19,2,10,8] | 45 | 39 | 55 (3) | 92 / 45 / 33 / 171 | 2.64 (2.51–2.92) | 1.06 (1.00–1.13) | 0.09 (0.07–0.12) |
| 171 | 2 | [103,68] | [103,67] | 171 | 170 | 366 (6) | 400 / 171 / 110 / 568 | 15.73 (15.11–20.54) | 3.10 (3.07–3.96) | 1.24 (1.17–1.33) |
| 535 | 4 | [184,130,53,168] | [183,129,52,165] | 535 | 529 | 793 (5) | 1,478 / 535 / 60 / 1,735 | 86.29 (84.55–97.32) | 18.54 (17.63–18.96) | 7.50 (7.13–7.77) |

Fixtures: codex/window/context-window have 0–2 turns (window/context-window have 0 turn IDs but 2/4 rounds and 2/1 executions); gev direct 1 turn/1 round/0 executions; gev need 1 turn/2 rounds/1 execution/0 operations. So future Turn walls must handle zero-turn sessions (fall back to rounds/unassociated or omit turn slots) while Execution walls still show execution bricks. `wall_slots` aliases every original activity (1,735 at 535) to a brick slot; `wall_groups` = 535 brick groups; actions 60 at 535. Execution wall grouping is already paid at 18.54 ms per 535 revision even though the mode is hidden.

### 13.3 Additional projections/indexes actually required

- **Turn wall:** none beyond existing `SemanticProjection.turns` order/ids/counts/usage/state/rounds/executions/activities. Slot list is indices `0..turns.len()`; tile summaries/heat/metrics derive from existing turn fields and child counts. Turn Detail target lookup uses existing `turn_by_id`. No new session-sized vectors/maps needed.
- **Execution wall:** reuse existing `WallProjection` (bricks/groups/actions/slots) already revision-scoped; if the intended Execution wall shows only model-issued execution resources rather than every brick, derive a filtered index over existing `Projection.executions`/`activity_by_id` (O(E) indices) without a new projection pass. Do not duplicate `bricks`/`slots` as new owned string maps; share/expose existing revision data.
- **Round/Context:** already present. Do not introduce a per-mode `Vec<String>` copy of IDs; derive slot→resource identity via existing indices/`ActivityResource`/`RoundResource` (the existing `wall_ids`/`wall_groups` are already redundant copies noted in Q5-D).
- **Optional index only if needed:** a revision-scoped execution-slot index (`activity_index -> execution_slot`) and turn-slot index are tiny (`Vec<usize>`/map) derivations from existing arrays; they are not required if UI resolves via existing projection indices. A shared borrowed-operation view/plan for `materialize_detail` would avoid per-call clones but is a document layer improvement, not a new projection.

### 13.4 Expected scaling and measured access/document costs

- **Wall construction/rendering:** Turn wall construction O(T) with T = 2–4 in references (effectively free; TurnResource full access 0.001–0.003 ms). Round wall currently O(R) geometry over visible round slots (R = 45/171/535) and renders visible tiles only; Round wall draw was 10.66 ms at 120×32 in the baseline probe. Execution wall construction over existing WallProjection is O(B bricks + A activity aliases/actions) = 18.54 ms at 535 (already paid) and rendering is bounded to visible bricks; Context construction is O(rows + occurrences) = 7.50 ms / 304,217 slots at 535, rendering visible. Rendering scales with visible tiles, not total slots; geometry/reflow scales with slots in the mode. Occurrence counts affect Context (304k) and Context Detail/input lookups, not Turn wall slots.
- **Turn Detail (risk of materializing every child Round document):** measured existing TurnResource access is tiny, but naive Turn Detail composition over child Round documents is dangerous:
  - At 535, turns contain 184/130/53/168 rounds (max turn = 184, ~34% of session). Summing child `document::round` block text gave max **694,916 bytes** for one turn; content-only Markdown max **201,144 bytes**; naive metadata `round_document_activity` over all child rounds gave max **137,638,759 bytes** for one turn. Across all 4 turns the combined build+serialize probe took **7,821.9 ms** total, per-turn time median 2,091 ms (range 1,211–3,234 ms), 19.5M allocations. Turn Detail must not call `round_document_activity` (or eager full round document builders) for all child rounds; it should show turn summary/metadata plus child round references and materialize an individual child Round/Execution document only when expanded/visible (Flow bounded window), reusing the existing Round/Activity document layer. If the turn has many child rounds, lazy section expansion/search/copy must explicitly define whether copy includes only expanded children or all children by streaming/iterating one at a time, never holding 137 MB simultaneously.
  - At 171 max turn 103 rounds had max 61.7 MB child metadata bytes and 481 ms per-turn composition; at 45 max 21 rounds 3.75 MB / 31 ms. Scaling is linear in child rounds × per-round metadata size, which grows with retained input occurrences; Turn Detail naively scales with session-size squared-like retained context.
- **Execution Detail amplification:** measured across all executions:
  - 535: 529 executions, 793 operations, max 5 operations/execution. One pass `ExecutionResource::operations()` materialization across all executions: **1.21 ms**, 5,679 allocations, 0 net live bytes after drop (per-call materialize clones strings/arguments); average ~0.002 ms/execution. `document::content` for every execution activity: **17.18 ms** total (median 0.009 ms, max 0.068 ms), 3,557 blocks, 1,605,624 bytes of block text, 53,898 allocations. Action documents for 60 groups: **3.66 ms** total (median 0.051 ms). `execution::metadata` for every execution: **914.15 ms** total (median 1.63 ms, max 4.94 ms), ~903k allocations; the dominant per-execution cost is repeated `execution_order()` sorting/timestamp parsing and provenance scanning in metadata, not operation materialization. At 171 metadata all executions = 82.03 ms (170 executions); at 45 = 7.28 ms (39).
  - Therefore Execution Detail should reuse F1 (cached execution order/activity index) and F2 (provenance index) before eagerly showing metadata; keep metadata lazy/collapsed as ordinary Detail already does, and never build metadata/provenance for all executions in a Turn Detail/wall view. `document::content`/actions are cheap per execution; `render_execution` inside `document::round` already calls `operations()` once per child execution (sum round executions = executions count 529 on references), so building one execution/round document is linear in that execution's operations (0–5) and content; repeated per-frame/per-pane expansion is the amplification to avoid via caching/shared plans. A shared revision-scoped borrowed operation view would remove per-call clone allocations if needed (modest at 793 ops, more important for larger operation counts), but not required for mode support.
- **Fixtures:** window/context-window have 0 turns with 2/1 executions and 2/4 rounds; Execution wall must remain available even when Turn wall is empty. `document::content`/metadata for fixture executions is small; main risk remains eager repeated metadata.

### 13.5 Eager preparation of all wall modes vs on-demand

- Existing eager session-sized projection work at 535 is **semantic 86.29 ms + wall grouping 18.54 ms + Context 7.50 ms ≈ 112.3 ms** (matches Q4-P7c ~84 + 19 + 8). Turn data is already inside the 86.29 ms semantic build; Turn wall adds ≈0. Execution wall grouping is already inside the 18.54 ms `wall_projection`; Context inside 7.50 ms. So preparing all four walls adds **no new session-sized computation** beyond exposing existing indices; mode slot views should be derived, not copied.
- If reducing eager work is desired: `wall_projection` (18.54 ms at 535) is built every `Projection::build` even when Execution mode is hidden, primarily for action/group Detail classification and evidence. Building it lazily once per revision on first Execution wall/Detail action/evidence use would remove ~18.5 ms from live/loading projection sync (while semantic ~86 ms and Context ~7.5 ms remain for Round/Context). Measuring all modes' target documents eagerly would be much worse (Turn Detail child metadata 137 MB for one turn; all 535 round_document_activity 402 MB/5.2 s after F1/F2; all execution metadata 914 ms). Therefore: derive wall slot identity eagerly (cheap/index-only), materialize Detail/Flow documents only on demand and only for visible/expanded resources. Optional lazy `WallProjection` is a small win, not required for correctness.

### 13.6 Multiple panes, Flow, search, selection/copy reuse

- **Multiple panes/modes:** `SessionRecord` already owns one snapshot+projection per session; `WindowState`/`SessionView` own per-view `WallMode`, per-mode state, geometry, and per-pane Detail/Flow caches. Adding Turn/Execution modes preserves single snapshot/projection sharing across panes; C1–C3/C5 structural sharing is directly beneficial (one Arc-shared snapshot for all panes/modes), F1/F2 revision indexes are shared by every pane's documents, and per-pane caches hold only rendered windows/plans keyed by revision/resource/settings—not session data copies. When a pane displays Turn and another Execution, their Detail documents should reference the same canonical Revision/Activity/Round resources; rendering lines/geometry stay per pane.
- **Flow:** `FlowPlace` is resource identity + anchor; extend with Turn/Execution/Activity places only as ordering/anchor identities that resolve to existing resource summaries or child leaf documents. Turn Flow should not concatenate all child Round documents eagerly; it should expose turn summary + bounded window of child round/execution summaries and lazily render a selected child via existing Round/Activity flow docs. Flow cache already separates document identity (revision/resource/settings/expansion/palette) from temporal reveal and width; keep that separation and key by shared resource/revision.
- **Search:** Do not make Turn and Execution documents into independent search corpora that rescan the same content and return duplicate hits. Keep canonical searchable resources at content owners (Overview, Round, Activity/occurrence); Turn/Execution navigation maps hits to their leaf Round/Activity section paths/anchors. Existing `SearchResult` already carries session/revision/turn/round/resource/section/block offsets; extending navigation metadata for turn/execution is enough. Search still builds 535 round documents per query (102 ms build + 42 ms scan baseline); could reuse revision-scoped plans/documents if search becomes a bottleneck, but still no per-mode session copies.
- **Selection/copy:** `DetailDocKey` already includes session/revision/target/settings/expansion/reveals/width; copy dispatches by target and rebuilds Markdown on demand from shared builders. Turn/Execution target variants can reuse the same leaf builders/serializers; copy of a Turn/Execution composite must stream/iterate expanded/selected child resources or build only requested sections, preserving existing semantics and avoiding a second permanent document representation. No duplicate session ownership is needed.

### 13.7 Smallest shared architecture recommendation for all four modes

1. **Keep one revision-scoped projection per session** (existing `SessionRecord`/`SemanticProjection`/`WallProjection`/Context). Add Turn and Execution modes as view modes over derived indices: Turn slots = `projection.turns` order/ids; Execution slots = existing `WallProjection` bricks/slots (or a filtered execution index derived from existing `ProjectedExecution`s); Round/Context unchanged. Avoid per-mode owned ID arrays; share existing revision data. Handle zero-turn recordings (window/context-window fixtures) with an explicit empty Turn wall fallback, not synthetic turns.
2. **Add resource-resolution variants, not parallel storage:** session-qualified Turn target id and Execution/activity target identity resolve through existing `turn_by_id`/`activity_by_id`/`ExecutionResource`; Detail/Flow/Search/Copy share the same resolver and leaf builders. Search remains leaf-resource-based to avoid duplicate matches.
3. **Compose Turn/Execution Detail lazily from existing leaf documents:** Turn Detail = turn summary/metadata + references/counts/final answers/requests + navigable child round/execution summary rows; expand/build one child Round/Execution document only when opened/visible; never eager-concatenate child Round docs. Execution Detail = existing Execution/Activity content + lazy metadata/evidence sections using F1/F2 shared indexes; reuse content/action document builders and keep metadata collapsed unless requested. Mutable/operation views may later share projected operation data if scaling requires, but no new DocumentPlan/universal sink is needed.
4. **Keep Flow bounded and resource-anchored; selection/copy per target; multiple panes share snapshot/projection and leaf documents/plans by revision.** Reuse F1/F2 indexes in every pane; do not duplicate session projection or per-pane session copies.
5. **Priority relation to Q5-D2 experiments:** C1+C2+C3 remain the key ownership slice (0.43 ms clone/0.40 ms drop; one shared revision for all modes/panes); F1+F2 are now doubly justified (evidence export plus Execution Detail metadata amplification: 914 ms all-execution metadata at 535 drops out of the repeated sort/provenance loops); F3/F5 support lazy composed Detail if needed; F4/F6 are not required upfront—lazy composition over existing leaf builders gives the shared-document benefit without redesigning Document/Block; C6 storage engine remains unjustified. Implement Turn/Execution modes only as a later authorized UI/Detail feature using this minimal shared index/composition shape, with focused tests for zero-turn fixtures, Turn Detail lazy child expansion, Execution metadata laziness/F1-F2 index use, multi-pane mode independence, Flow bounds and leaf-resource search dedup.
