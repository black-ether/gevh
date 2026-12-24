# verify — Q5.2 Combined Ownership Verification

- Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)
- Started: 2026-12-25 00:34:10 +0800
- Repository: black-ether/gevh
- Branch: `q5-architecture`
- Verification starting revision: `bf78e74ed73086cd607c93bad55512bfafc6c2cd`
- Prerequisite closeout commit: `c3fde82` (documents-only Q5.2b-E1 acceptance; production tree unchanged)
- Accepted production revision: `7171ece60a9e8a3ee7b29dc43b14266c05e56d92`
- Accepted Q5.2a production revision: `73220b09e3a6cd54fe4b4a0847511fc29fce2d6a`
- Original ownership comparison revision: `dd48f282073ba7648bbd458ec71468d432bac11a`
- Completed: 2026-12-25 01:33:05 +0800

## Report

**Recommendation: close Q5.2.** The combined C1+C2+C3 ownership implementation meets the structural-sharing objectives and has no demonstrated blocker. Controlled comparison, sustained-live behavior, compaction attribution, equivalence checks and the complete serial Windows regression suite all pass. Q5.3 should use the existing prepared-install pattern to move live projection construction (~100 ms at 535 rounds) off the UI thread, reducing UI-thread occupancy from ~108 ms to ~8 ms per update at 535 rounds.

### 0. Prerequisite closeout and exact revisions

- Q5.2a acceptance was already recorded in `tasks/archive/perf-shared-payloads-occurrences-1224-2028.md` by `f3aefdc`; accepted implementation `73220b0`.
- Q5.2b acceptance was recorded in `tasks/archive/perf-activity-cow-and-guards-1224-2140.md` by docs-only commit `c3fde82` on top of `bf78e74`; its verified checklist is complete. No production behavior, storage representation or test behavior changed.
- Ancestry verified with `git merge-base --is-ancestor`: `dd48f28` → `73220b0` → `7171ece` → `bf78e74` → `c3fde82` (`q5-architecture`). At the start of verification the working tree production code was identical to `7171ece`: `git diff 7171ece..bf78e74 -- src Cargo.toml Cargo.lock tests` was empty (only the archived Q5.2b record changed). The closeout commit likewise changed only that archived record.
- Exact verification starting revision: `bf78e74ed73086cd607c93bad55512bfafc6c2cd`. Final accepted production code remains `7171ece60a9e8a3ee7b29dc43b14266c05e56d92`; the only later commits are documentation.
- Both architecture audit reports (`Q5-D-ARCHITECTURE-AUDIT.md`, `tasks/archive/Q5-D2-MINIMAL-INTERVENTION-AUDIT.md`) remain unchanged.

### 1. Measurement methodology

- Host: Windows 11, MSYS/Git Bash, `cargo`/`rustc 1.100.0`; existing repository and existing Cargo `target/` only; no additional worktrees or target directories; one Cargo compilation at a time with `--jobs 1`; release builds for measurements.
- Frozen recordings reused unchanged, SHA-256 verified before and after all measurement:
  - 45: `7659aca5f6959eb1377e265cda0af9012d0773f00c982b9932eb9d542adeb278` (`C:/Users/ncode/.gev/tmp/q4-p4/45-round.jsonl`)
  - 171: `2a30a039f8fdd1f787f6be844d2907936f21eb25b47685eabf50ece6f9d189df` (`171-round.jsonl`)
  - 535: `4292ccb6ea69d599261b268ce32f1cd4cf28aadfb762ffee8409663ba5a1c60c` (`large-11mb.jsonl`)
- Controlled comparison used one timing probe (no custom allocator) and one separate allocation probe (counting global allocator) rebuilt against each of the three production revisions with identical source, fixtures and boundaries. Ordinary timings are never taken from the counting-allocator binary. Allocation bytes/counts are deterministic net allocation volume, distinct from OS private commit.
- Timing probe: 1 warm-up + 5 samples for ingestion, projection, export (n=5); 2 warm-ups + 7 samples for clone/disposal (n=7); 2 warm-ups + 6 samples for installation/sync (n=6); 10 four-record live batches per recording (n=10). Allocation probe: 2 warm-ups + 5 samples (n=5). Memory probe: 3 fresh processes per recording/revision (n=3), sampling Windows `Get-Process` working/private/pagefile/peak values.
- Live attribution probe on accepted `7171ece` used a worker thread executing the same read → `Ingestor::push` → snapshot clone → latest-wins slot publication path and a UI thread executing take → previous-snapshot disposal → install → `sync_session` → `TestBackend` 120×32 redraw. Test-only timing hooks measured nested reconciliation and semantic/wall/Context projection regions without double counting; all instrumentation was removed before final build/regression and probes remain outside Git.
- Sustained probe used 535 records 3,500–3,963 in 90 mixed batches (ordinary 3-record batches plus 12/20-record bursts), retained up to three older snapshots with periodic release, and finalized with the previous installed snapshot retained. Structural sweep covered all 3,964 records in 767 published batches with a retained previous revision per update.
- Compaction probe used 535 line 3,213 (`compacted`, zero-based index 3,212), ingesting lines 1–3,212 first, in exclusive, one-retained and multiple-retained modes, 3 fresh processes per mode (n=3); allocation probe measured the same update with 0, 1 and 3 retained snapshots.

### 2. Controlled cumulative performance (release)

All values are median (observed range) ms; sample counts in methodology. `wall`/`context` were measured with semantic projection already cached; `projection_build` is the complete `Projection::build`. `install` is snapshot replacement including previous snapshot drop; `sync` is `Projection::build` plus view reindex. `live` is the complete 10-batch live update path including new-file read, ingestion, clone, install, sync/reindex and first redraw.

#### 45-round recording

| Metric | `dd48f28` original ownership | `73220b0` C1+C2 | `7171ece` C1+C2+C3 |
|---|---:|---:|---:|
| Ingest push | 26.35 (25.40–27.21) | 25.81 (25.41–26.26) | 33.06 (25.97–33.75) |
| Finish/finalization | 0.38 (0.20–0.42) | 0.40 (0.36–0.41) | 0.50 (0.34–0.82) |
| Semantic projection | 2.93 (2.62–3.30) | 2.57 (2.53–3.21) | 2.50 (2.44–3.14) |
| Wall projection body | 0.93 (0.89–0.98) | 0.88 (0.85–0.98) | 1.00 (0.92–1.99) |
| Context projection | 0.08 (0.08–0.09) | 0.08 (0.08–0.10) | 0.10 (0.09–0.15) |
| Projection build | 3.74 (3.70–4.56) | 3.63 (3.59–4.12) | 3.46 (3.40–3.68) |
| Snapshot clone | 3.84 (3.65–4.61) | 0.35 (0.33–0.45) | 0.02 (0.02–0.03) |
| Snapshot disposal | 2.08 (1.89–2.40) | 0.24 (0.23–0.43) | 0.02 (0.02–0.04) |
| Snapshot install replacement | 2.23 (1.93–2.62) | 0.34 (0.30–0.38) | 0.30 (0.14–0.37) |
| Sync + reindex | 4.25 (3.34–5.85) | 3.72 (3.17–4.01) | 4.58 (3.47–5.41) |
| Complete live update | 10.02 (8.63–11.13) | 6.60 (5.46–10.66) | 5.30 (4.66–7.65) |
| Evidence export | 7.73 (7.31–8.34) | 8.43 (8.13–8.83) | 7.89 (7.74–8.68) |
| Transcript export | 5.62 (5.02–6.70) | 5.57 (5.27–6.52) | 7.57 (4.94–9.26) |

#### 171-round recording

| Metric | `dd48f28` original ownership | `73220b0` C1+C2 | `7171ece` C1+C2+C3 |
|---|---:|---:|---:|
| Ingest push | 447.87 (421.76–492.11) | 497.07 (455.75–530.05) | 437.36 (411.26–464.33) |
| Finish/finalization | 2.10 (2.00–2.86) | 2.57 (2.04–3.22) | 1.92 (1.73–2.79) |
| Semantic projection | 14.79 (14.48–15.47) | 14.94 (14.41–15.17) | 13.22 (13.01–13.73) |
| Wall projection body | 3.03 (3.01–3.28) | 3.94 (3.13–6.95) | 3.41 (3.01–7.98) |
| Context projection | 1.16 (1.14–1.27) | 1.12 (1.07–1.18) | 1.16 (1.01–1.58) |
| Projection build | 19.89 (19.17–20.47) | 18.55 (18.02–19.16) | 18.92 (16.84–20.29) |
| Snapshot clone | 15.27 (14.90–18.01) | 3.18 (2.74–4.77) | 0.06 (0.06–0.06) |
| Snapshot disposal | 8.08 (7.56–9.32) | 2.19 (2.07–2.65) | 0.08 (0.08–0.09) |
| Snapshot install replacement | 8.86 (8.15–10.31) | 2.37 (2.30–3.01) | 0.28 (0.26–0.29) |
| Sync + reindex | 19.76 (18.76–28.47) | 19.52 (18.61–19.92) | 18.07 (17.06–19.20) |
| Complete live update | 49.68 (44.59–58.65) | 35.71 (30.91–40.81) | 24.24 (22.35–29.95) |
| Evidence export | 33.94 (33.23–36.96) | 39.30 (38.57–40.30) | 33.75 (33.18–37.13) |
| Transcript export | 29.59 (28.32–30.33) | 34.68 (33.55–35.99) | 29.47 (29.07–30.52) |

#### 535-round recording

| Metric | `dd48f28` original ownership | `73220b0` C1+C2 | `7171ece` C1+C2+C3 |
|---|---:|---:|---:|
| Ingest push | 4,447.09 (4,362.43–5,035.57) | 4,458.13 (4,440.13–4,702.60) | 3,722.60 (3,314.39–4,252.32) |
| Finish/finalization | 9.27 (9.02–17.93) | 9.82 (9.61–10.12) | 7.07 (6.95–7.57) |
| Semantic projection | 84.25 (82.13–88.51) | 77.70 (75.60–79.49) | 73.23 (72.62–75.20) |
| Wall projection body | 17.75 (17.21–21.29) | 17.75 (17.28–19.42) | 16.75 (16.37–21.54) |
| Context projection | 7.46 (7.30–9.58) | 6.43 (6.26–6.93) | 6.25 (6.12–6.42) |
| Projection build | 109.45 (108.52–111.03) | 100.13 (99.28–106.55) | 98.21 (94.91–105.28) |
| Snapshot clone | 77.35 (75.49–102.11) | 15.22 (14.67–15.92) | 0.37 (0.36–0.38) |
| Snapshot disposal | 40.81 (38.96–41.34) | 13.65 (13.24–14.19) | 0.38 (0.38–0.39) |
| Snapshot install replacement | 41.24 (39.70–43.17) | 13.77 (13.58–14.36) | 1.53 (1.35–2.96) |
| Sync + reindex | 111.31 (108.69–135.60) | 105.04 (100.60–106.47) | 102.20 (98.17–105.61) |
| Complete live update | 256.06 (233.97–278.95) | 172.25 (139.27–191.39) | 121.92 (109.70–140.93) |
| Evidence export | 202.18 (179.03–211.75) | 189.33 (177.45–205.50) | 182.19 (179.48–210.64) |
| Transcript export | 200.97 (192.72–233.38) | 189.98 (184.20–206.04) | 180.54 (172.35–190.67) |

**Instrumented allocation results (n=5; net bytes/count):** semantic projection allocation is identical across revisions (535: 3,538,561 B / 38,402 allocations; 171: 840,754 / 15,519; 45: 638,468 / 4,839). Clone allocation falls monotonically and matches the C5 reference:

| Recording | `dd48f28` clone B / count | `73220b0` clone B / count | `7171ece` clone B / count |
|---|---:|---:|---:|
| 45 | 4,773,970 / 34,451 | 777,753 / 4,242 | 44,667 / 350 |
| 171 | 21,807,104 / 220,977 | 6,099,429 / 15,185 | 116,150 / 889 |
| 535 | 97,623,525 / 1,174,990 | 33,921,904 / 46,360 | 680,963 / 6,424 |

**Variance investigation:** host variance was material for long ingestion/export loops (535 push 3.3–5.0 s, evidence 177–212 ms, projection ~73–84 ms) and for 45-round ingestion order effects; allocation bytes/counts were deterministic and matched prior Q5.2a/Q5.2b/C5 references. The large live-update improvement is explained by deterministic clone/install reductions (535 clone 77.35→0.37 ms; install 41.24→1.53 ms), not sample selection. No anomalous regression was attributable to C3.

### 3. Controlled cumulative memory (fresh process per recording/revision, n=3 medians, MiB)

Columns are private commit (`PrivateMemorySize64`) after loading the recording and after retaining 1, 2 and 3 snapshot clones; `peak` is the maximum observed `PeakPagedMemorySize64` across the run; `dropped` is after releasing all snapshots. Exact bytes and ranges are in the retained scratch logs.

| Revision | 45 loaded / r1 / r2 / r3 / peak / dropped | 171 loaded / r1 / r2 / r3 / peak / dropped | 535 loaded / r1 / r2 / r3 / peak / dropped |
|---|---|---|---|
| `dd48f28` | 8.6 / 13.2 / 18.4 / 23.5 / 23.5 / 4.6 | 31.9 / 55.7 / 81.0 / 106.3 / 106.3 / 3.5 | 144.9 / 255.8 / 372.6 / 489.1 / 489.1 / 5.8 |
| `73220b0` | 7.9 / 8.2 / 8.9 / 9.6 / 9.6 / 3.6 | 23.1 / 28.0 / 34.1 / 40.0 / 40.0 / 3.1 | 85.9 / 114.8 / 147.6 / 180.6 / 180.6 / 3.0 |
| `7171ece` | 7.8 / 7.9 / 7.9 / 7.9 / 8.4 / 3.6 | 23.0 / 23.0 / 23.0 / 23.1 / 23.8 / 3.3 | 86.0 / 86.0 / 86.0 / 86.0 / 86.0 / 2.8 |

C1+C2 removed payload/descriptor deep-copy growth; C3 removes the remaining per-activity growth. At 535 rounds, retaining three additional revisions increases private commit by ~21 MiB under C1+C2 (85.9→180.6 MiB peak) and by ~0 MiB under the combined implementation (86.0 MiB constant; peak 86.0 MiB versus 489.1 MiB at original ownership). Releasing snapshots returns process private commit to a few MiB baseline in fresh processes.

### 4. Sustained live behavior and live update cost attribution

#### Sustained live scenario (535, 3,500–3,963, 90 updates)

- Latency ms: all updates total 114.83 (95.30–174.48), p50 114.83, p95 154.14, max 174.48; UI-thread occupancy 103.72 (94.56–139.40). Read 0.07 (0.06–0.21); push 7.83 (0.07–66.13, reconciliation 7.42 (0.00–63.47)); clone 0.54 (0.34–0.79); install 0.96 (0.77–1.67); sync 96.41 (87.82–132.52); draw 6.23 (5.43–17.93). Ordinary small batches 112.50 (95.30–152.12); bursts 142.08 (115.01–174.48). The p95/max tail is explained by bursts triggering command reconciliation; no unexplained stall.
- Retained private commit / peak: base (loaded 535 prefix + projection) 105.8 MiB; update 15 109.5; update 30 111.9; update 60 114.5; before finish 118.2; peak private 118.3 MiB. Growth tracks legitimate ingestion of the remaining 464 records and projection size, not revision count. Releasing retained older snapshots (at updates 45 and 75) produced no private-commit growth change (`before_release` == `after_release`), showing allocator-retained capacity rather than unbounded live retention.
- After finalization (69 genuine detaches, 1,666 unchanged activities shared, 0 no-op detaches) private commit was 118.2 MiB; after releasing obsolete snapshots and dropping the current snapshot all private commit fell to 17.3 MiB (working set 23.8 MiB). `Arc` strong-count inspection after clearing older/previous snapshots showed max strong count 1 for all 1,735 activities (the 1,666 filter hits printed before clearing were the expected older retained snapshots).
- Full-recording structural sweep (767 published batches over all 3,964 records): 1,174 genuine detachments, 0 unnecessary/no-op detachments, 1,735 new activities; 658,061 of 659,235 retained-activity observations stayed shared (median 100%, max 716 detachments in the one compaction batch); finalization detached 69 genuine activities, kept 1,666/1,735 shared, 0 no-op detaches. Memory reached a stable plateau with fixed retained-snapshot count; no live-object leak or unexplained growth.

#### Live update cost attribution for accepted combined implementation (10 four-record updates; median (range) ms)

Values partition worker and UI work without double counting: `push_total` includes `reconciliation` (`parse_ingest = push_total - reconciliation`); `sync_total` includes `projection_build` (`semantic + wall + Context` plus small wall-id/live-id work), and `reindex_anchor = sync_total - projection_build`; total includes worker execution, slot transfer and UI work/redraw.

| Phase | 45 | 171 | 535 |
|---|---:|---:|---:|
| Read newly appended records (worker) | 0.10 (0.09–0.14) | 0.09 (0.09–0.10) | 0.10 (0.09–0.11) |
| Parsing + ingestion, excluding reconciliation (worker) | 0.21 (0.08–0.51) | 0.26 (0.11–0.40) | 0.54 (0.12–0.82) |
| Reconciliation (worker, nested in push) | 0.31 (0.00–0.50) | 3.04 (0.00–5.34) | 13.75 (0.00–21.21) |
| Push total (worker) | 0.48 (0.09–0.79) | 3.40 (0.11–5.67) | 14.22 (0.12–22.01) |
| Snapshot clone (worker) | 0.05 (0.04–0.06) | 0.12 (0.12–0.24) | 0.70 (0.64–1.09) |
| Publication store + channel take | 0.00 (0.00–0.00) | 0.00 (0.00–0.00) | 0.00 (0.00–0.00) |
| Previous snapshot disposal (UI) | 0.12 (0.10–0.23) | 0.26 (0.25–0.48) | 1.07 (1.02–1.99) |
| Install new snapshot (UI assignment) | 0.00 (0.00–0.00) | 0.00 (0.00–0.00) | 0.00 (0.00–0.00) |
| Semantic projection (UI) | 2.35 (2.11–2.80) | 13.32 (12.65–13.91) | 75.66 (73.79–77.31) |
| Wall projection (UI, semantic cached) | 0.90 (0.82–1.12) | 3.12 (2.90–3.55) | 17.73 (16.80–24.84) |
| Context projection (UI) | 0.10 (0.09–0.13) | 1.10 (1.00–1.38) | 6.81 (6.44–7.05) |
| Projection build total (UI) | 3.41 (3.07–3.90) | 17.77 (17.00–18.77) | 100.16 (98.86–109.55) |
| Reindex/anchor overhead (UI) | 0.04 (0.03–0.05) | 0.15 (0.14–0.23) | 0.43 (0.42–0.62) |
| Sync total (UI) | 3.45 (3.10–3.95) | 17.91 (17.14–18.92) | 100.59 (99.29–110.17) |
| First redraw (UI) | 1.25 (1.18–1.50) | 3.39 (3.32–4.21) | 6.46 (5.94–6.72) |
| **Worker occupied total** | **0.65 (0.22–0.93)** | **3.60 (0.34–5.89)** | **14.97 (1.30–22.80)** |
| **UI occupied total (primary Q5.3 baseline)** | **4.91 (4.41–5.26)** | **21.75 (20.76–22.63)** | **108.05 (107.05–117.49)** |
| Complete update latency | 5.65 (5.12–5.90) | 24.74 (21.45–28.15) | 122.74 (108.80–132.95) |

Reconciliation sample distributions include 0 on batches that do not mark commands dirty and up to 21 ms on reconciling batches; the reported median/maximum bound the worker cost. Publication/channel transfer is below 0.01 ms rounding. The UI thread is occupied overwhelmingly by projection construction (~93% at 535); disposal and reindex are now sub-millisecond to ~1 ms.

### 5. Compaction investigation

- Reproduced compaction at 535 line 3,213. Historical 535 mutation sweep COW-extra allocation was reproduced at **89,932,401 B / 47,900 allocations** (exclusive 912,456,953 B vs retained-per-record 1,002,389,354 B), consistent with Q5.2b's 89,866,897 B / 47,889; that ~90 MB figure is cumulative across all 2,193 detaching updates, not the single compaction batch. The isolated compaction batch itself performs **717 `activity_mut` visits, 716 genuine detachments, 0 no-op detachments**; retained-snapshot COW-extra allocation is **29,624,816 B / 22,695 allocations** (31,658,920 B / 32,785 allocations versus 2,034,104 B / 10,090 exclusive). Publication clone allocates 286,062 B / 2,194 allocations in all modes.
- Exclusive ownership: 0 detaching calls; compaction push 5.591 (5.316–8.624) ms, of which reconciliation 4.370 (4.108–6.637) ms; private commit +~0.46 MiB (`90.4→90.8 MiB`); UI occupancy 93.965 (89.868–99.501) ms (software setup with post-compaction snapshot, no prior published snapshot to dispose).
- One retained published snapshot: 716 genuine detaches; compaction push 30.762 (28.051–31.562) ms (reconciliation 5.694 (5.572–5.762) ms; COW adds ~25 ms); private commit before 100.0 MiB → after compaction 128.8 MiB → after publication 129.3 → after UI update 132.0 (peak 132.0) → after obsolete snapshots released 91.0 MiB; publication clone 0.337 (0.330–0.340) ms; UI install/disposal 0.973 (0.873–1.195) ms, sync 83.756 (83.031–97.709) ms (semantic 65.093, wall 10.427, Context 7.556), draw 6.030 (5.572–6.230), UI total 90.658 (89.798–104.912) ms.
- Multiple retained snapshots (installed + 2 older): same 716 genuine detaches and identical 29,624,816 B COW allocation; compaction push 29.192 (27.250–30.467) ms; private commit before 100.8 → after compaction 129.4 → after publication 129.9 → after UI update 132.5 (peak 132.5) → after releasing extra obsolete snapshots 91.2 MiB; publication clone 0.409 (0.381–0.450) ms; UI install 1.008 (0.883–1.460), sync 86.945 (86.867–87.916), draw 6.406 (5.911–6.493), UI total 94.811 (93.786–95.293) ms.
- **Assessment:** the compaction COW cost is an occasional transient of ~29.6 MB allocation/private commit and ~25 ms additional worker ingestion time on the one compaction update; it does not add UI-thread disposal cost (~1 ms install/disposal) beyond the normal projection rebuild (~84–87 ms at this revision), and memory returns to the loaded level (~91 MiB) after obsolete snapshots are released. Multiple retained older snapshots extend the lifetime of old activity allocations until release but do not multiply COW copies. This is acceptable occasional transient cost, not a practical live-session blocker; no finer-grained COW, descriptor interning or compaction-specific storage change is justified for Q5.2 acceptance.

### 6. Regression, equivalence and cumulative correctness

- Reviewed accepted Q5.2a and Q5.2b records/evaluation status and acceptance annotations; no unresolved finding carried into Q5.2c. Q5.2b-E1 acceptance is now recorded by `c3fde82`.
- Frozen-recording SHA-256 hashes were verified before and after all measurements and are unchanged.
- Controlled probe artifacts are byte-identical across `dd48f28`, `73220b0` and `7171ece` for all recordings: content `356b50c0…`/`3f2c6def…`/`8daa271b…`; raw_records `9facbcee…`/`743199d0…`/`16119eee…`; serialized Session `98b108e9…`/`1df84ff6…`/`dbbe9051…`; occurrences `6782ac30…`/`2aabd2b6…`/`b28f96ee…`; execution metadata `f4e8357d…`/`9705da7a…`/`644e2cbe…`; provenance `e4f91a56…`/`eb7ce24d…`/`a2dc9786…`; evidence `fdfdb89d…`/`2c4ff104…`/`2f5541a1…`; transcript `978da890…`/`41c35e36…`/`8f8fad5a…`. These match the original ownership/Q5.2a/Q5.2b artifact fingerprints.
- Reused established Q5.2b Q4/Q4P6 semantic fingerprints (baseline `73220b0` vs accepted `7171ece`): `diff -ru` over fixture/reference/prefix fingerprint directories is clean. Existing focused ownership/isolation/adversarial tests (including `session::shared_tests`, duplicate/missing IDs, retained snapshots across ingestion/reconciliation/compaction/finalization) were not duplicated unnecessarily; they run in the full suite.
- Complete serial Windows regression suite on the final accepted production revision (`cargo test --all-targets --jobs 1 -- --test-threads=1`): lib **1,038 passed / 0 failed / 24 ignored**; main **10 passed**; `duration_terminal` **1 passed**; bench/inspect **0 failed**. Final `cargo build --release --jobs 1` passed; `git diff --check` clean; temporary instrumentation/probe files removed; both audit reports unchanged.

### 7. Q5.3 baseline and readiness

Current live publication path with exact source references (`7171ece`):

- **Ingestion worker ownership:** `Reader::start` (`src/session/live.rs:119-175`) spawns the named `"recording"` thread owning `Stream`/`Ingestor`; `LiveBinding::attach` (`src/app/workspace.rs:2116-2130`) creates one reader per monitored live session. `Stream::batch` (`src/session/live.rs:65-100`) reads appended bytes and calls `Ingestor::feed`; `Ingestor::push`/`record` (`src/session/mod.rs:289-338`) parses/reduces and invalidates the cached semantic projection; command reconciliation runs inside `Codex::State::read` (`src/session/codex.rs:2195-2204`) and `finish` (`src/session/codex.rs:2208-2225`).
- **Snapshot publication boundary:** `src/session/live.rs:165-168` clones the ingested session on the worker and `publish` stores `Update::Snapshot` in the one-slot `Arc<Mutex<Option<Update>>>` (`live.rs:103-109,129`). Publication cadence is immediate when the batch drains or at `POLL = 150 ms` (`live.rs:10,165`). Finalization publishes `Update::Finished(input.finish(), partial)` on the worker (`live.rs:157-163`); errors publish `Update::Error` (`live.rs:172-173`).
- **Latest-wins replacement:** `publish` does `*out.lock().unwrap() = Some(update)` (`live.rs:129`), overwriting any unread slot value; UI-side `Reader::take` uses non-blocking `try_lock().ok()?.take()` (`live.rs:187-189`). There is no bounded multi-revision queue.
- **UI take and installation boundary:** `App::tick` (`src/app.rs:2097-2113`) calls `poll_managed` (`src/app/managed.rs:223-231`), which calls `Workspace::poll_live_readers` (`src/app/workspace.rs:1166-1205`) and `LiveBinding::poll` (`workspace.rs:2142-2208`). `poll` takes the update, assigns `self.installed = Some(session)` (`workspace.rs:2202`, dropping the previous installed snapshot on the UI thread), and reports `installed: true`; `poll_managed` then calls `App::sync_session` (`src/app/managed.rs:227-228`; `src/app.rs:1720-1744`) → `SessionRecord::reproject` (`workspace.rs:1650-1659`) → `Projection::build` (`workspace.rs:1403-1450`) → `App::apply_session_reindex` (`src/app.rs:1779-1882`). `App::next_wakeup` wakes every 50 ms while any live reader exists (`src/app.rs:2155-2156`).
- **Projection initialization location:** `Projection::build` calls `wall_projection` (`workspace.rs:1404`), which calls `session.semantic_projection()` (`src/session/group.rs:505-506`); semantic construction is lazy via `Session::semantic_projection` (`src/session/model.rs:501-504`). `Session::clone` resets `ProjectionCell` (`src/session/model.rs:478-495`), so every published revision arrives without a projection and builds it on the UI thread. `Ingestor` invalidates the cell on every record and at finish (`src/session/mod.rs:336,365`).
- **Revision/finalization handling:** `SessionRecord::revision` increments on `reproject` (`workspace.rs:1651`) and prepared installation (`workspace.rs:995`); `Update::Finished` removes the reader and sets lifecycle Ended/Disconnected (`workspace.rs:2172-2189`), while `Update::Error` sets Disconnected (`workspace.rs:2191-2198`). `Reader::finish` signals the worker (`live.rs:182-185`) and `Drop` joins it; `gev::ended` triggers draining (`workspace.rs:2160-2167`).
- **Remaining UI-thread disposal costs:** normal previous-snapshot disposal measured 1.07 (1.02–1.99) ms at 535 (0.12/0.26 ms at 45/171), included in `self.installed = Some(session)`; reindex/anchor 0.43 ms; first redraw 6.46 ms. Compaction UI install/disposal was ~0.97–1.01 ms. Structural sharing has reduced disposal to an acceptable UI-thread cost for Q5.3; a later drop-queue relocation is optional if measurements show otherwise.
- **Reusable recorded-session mechanisms:** `PreparedRecording { playback, snapshot, projection }` and the bounded `SessionLoader` worker (`src/app/loading.rs:20,34-38,449-531`) already build `Projection::build(&snapshot)` off the UI thread and deliver a prepared projection. `Workspace::install_prepared` (`workspace.rs:976-999`) atomically installs snapshot+projection+revision, and `App::install_prepared_session` (`src/app.rs:1858-1883`) reindexes bound views without rebuilding projection. Live sessions already have one worker thread and latest-wins slot; Q5.3 can reuse the projection-build-and-install pattern (not a new generic worker framework) by preparing `Projection` on the recording worker before publication and installing prepared revision+projection on the UI thread.
- **Measured Q5.3 target:** at 535 rounds, remove projection construction of **100.16 (98.86–109.55) ms** (semantic 75.66, wall 17.73, Context 6.81; complete `sync_session` 100.59 (99.29–110.17) ms) from the UI thread. Remaining UI occupancy after that move is approximately **7.96 ms** (previous disposal 1.07 + reindex 0.43 + first redraw 6.46; range ~7.5–8.7 ms) versus the measured **108.05 (107.05–117.49) ms** baseline. At 171: ~21.75 ms → ~3.8 ms; at 45: ~4.91 ms → ~1.4 ms. Worker occupied work is currently 14.97 (1.30–22.80) ms at 535; adding projection preparation moves total work (~115 ms) onto the worker while preserving latest-wins coalescing, so total freshness/work remains limited by full projection cost (~100 ms) until/unless incremental projection is later justified.

### 8. Remaining limitations

- Measurements are from one Windows host in release test binaries with `TestBackend` 120×32, not a physical terminal; long-loop timings show run-to-run host variance (reported as ranges; allocation bytes/counts are deterministic). Memory is Windows process working/private/peak commit sampled via `Get-Process`, not a heap profiler; fresh-process n=3 medians are reported, and allocator-retained capacity after release is not a live-object leak.
- Compaction process-memory runs retain the current installed snapshot when sampling `after_obsolete_release`; they release all obsolete older snapshots, and `extra_owners`/strong counts confirm no hidden owners. The probe's post-function "after_all_drop" line was not used as evidence because local App references remained until function exit; sustained-live `all_dropped` and strong-count checks provide the clean all-release evidence.
- Sustained UI latency/memory run used one fresh process over 90 mixed-cadence updates; the full-recording structural sweep used a separate process to avoid hashing overhead affecting latency. Allocation instrumentation was kept in a separate binary. No production optimization, background live implementation, descriptor interning or storage change was performed.
- Private probe sources, logs, memory/allocation outputs and fingerprints remain outside Git under `C:/Users/ncode/scripts/scratch/gevh/q5.2c/` (~0.4 MiB); temporary probes/instrumentation were removed before the final release build and regression suite. No push or merge was performed.

## Requirements checklist

- [x] Prerequisite closeout: record Q5.2b-E1 acceptance and complete its verified checklist; verify ancestry and production-code identity to `7171ece`; record exact verification starting revision (`bf78e74`).
- [x] Controlled performance comparison of `dd48f28`, `73220b0` and `7171ece` on frozen 45/171/535 recordings with hashes before/after, same target/config/allocator/fixtures/boundaries; separate instrumented allocation from ordinary timing; medians/ranges/n and variance investigation.
- [x] Live update cost attribution for accepted combined implementation by worker/UI thread with no double counting; total latency and UI-thread occupancy baseline.
- [x] Sustained live behavior: small batches, bursts, successive revisions, retained older snapshots, replacement/disposal/finalization; retained/peak/post-release memory, sharing, genuine/unnecessary detachments, latency distribution; plateau/allocator-retention distinction.
- [x] Compaction investigation: exclusive, one-retained and multiple-retained snapshots; mutations/detachments, COW allocation, latency, memory, publication/UI occupancy and post-release behavior; cost assessed without storage changes.
- [x] Cumulative correctness: reviewed accepted Q5.2a/Q5.2b records; complete serial Windows regression suite passed; frozen-recording fingerprints/artifacts equivalent to original ownership baseline; reused established Q4/Q4P6 artifacts.
- [x] Q5.3 readiness: current live publication path documented with exact source references; measured UI-thread cost target and reusable prepared-install mechanisms established.
- [x] Consolidated report produced, both architecture audit reports preserved, documentation committed locally, temporary instrumentation/probes removed, private artifacts outside Git, no push/merge.

## Original prompt (verbatim)

# Q5.2c — Combined Ownership Verification

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture

Accepted Q5.2b production revision:
7171ece60a9e8a3ee7b29dc43b14266c05e56d92

Closing verification record: bf78e74

## 0. Prerequisite closeout

Record Q5.2b-E1 acceptance and complete its verified checklist.

Verify ancestry and confirm that production code remains identical to the accepted revision.

Record the exact verification starting revision.

## 1. Objective

Complete the structural-sharing phase by establishing a controlled cumulative performance and memory comparison.

Verify sustained live behavior, quantify practical compaction costs, and establish the baseline for Q5.3 background projection preparation.

This is a verification milestone. Do not introduce production optimizations.

## 2. Comparison revisions

Use these three production revisions:

Original ownership, with F1 and F2 already implemented:
dd48f282073ba7648bbd458ec71468d432bac11a

C1+C2 shared payloads and occurrence strings:
73220b09e3a6cd54fe4b4a0847511fc29fce2d6a

C1+C2+C3 combined structural sharing:
7171ece60a9e8a3ee7b29dc43b14266c05e56d92

This isolates ownership improvements from the earlier document and provenance optimizations.

Reuse existing verification probes where practical.

Use the same Cargo target, release configuration, allocator instrumentation, fixtures and measurement boundaries across revisions.

Do not create additional Windows build worktrees or target directories.

## 3. Controlled performance comparison

Reuse the frozen 45-, 171- and 535-round recordings.

Verify their hashes before and after measurement.

Measure:

- Recorded-session ingestion and finalization.
- Semantic projection construction.
- Wall and Context projection construction.
- Snapshot clone latency.
- Clone allocation bytes and count.
- Snapshot disposal latency.
- Snapshot installation.
- Complete live update latency.
- Evidence and transcript export.

Separate instrumented allocation measurements from ordinary timing measurements where instrumentation materially affects results.

Use consistent warm-up procedures and sample counts.

Report medians, ranges and sample counts.

Investigate significant variance rather than selecting favorable samples.

Historical live update baselines have varied substantially. Establish a new comparable baseline rather than relying on cumulative comparisons between previous task reports.

## 4. Live update cost attribution

For the accepted combined implementation, measure the complete live update path.

Attribute costs separately to:

- Reading newly appended records.
- Parsing and ingestion.
- Reconciliation.
- Snapshot cloning.
- Publication and channel transfer.
- Previous snapshot disposal.
- Semantic projection construction.
- Wall and Context projection construction.
- UI installation and reindexing.
- First redraw.

Distinguish worker-thread work from UI-thread work.

Avoid double-counting nested timing regions.

Measure both total update latency and the time during which the UI thread is occupied.

The latter is the primary Q5.3 baseline.

## 5. Sustained live behavior

Exercise repeated incremental updates with realistic publication cadence.

Include:

- Ordinary small record batches.
- Bursts of appended records.
- Multiple successive published revisions.
- Retained older snapshots.
- Snapshot replacement and disposal.
- Session finalization.

Measure:

- Retained private commit.
- Peak private commit.
- Memory behavior after obsolete snapshots are released.
- Activity sharing across successive revisions.
- Genuine activity detachments.
- Unnecessary activity detachments.
- Update latency distribution.

Determine whether memory reaches a stable plateau or continues growing unexpectedly.

Distinguish allocator-retained memory from live object retention. Do not classify retained allocator capacity alone as a memory leak.

## 6. Compaction investigation

The previous implementation measured approximately 90 MB of additional COW allocation across 716 genuine activity mutations during compaction.

Reproduce the relevant compaction scenario using the existing reference recording or a representative fixture.

Compare:

- Exclusive activity ownership.
- One retained published snapshot.
- Multiple retained snapshots.

Measure:

- Genuine activity mutations and detachments.
- COW allocation volume.
- Compaction processing latency.
- Peak and retained private commit.
- Publication latency.
- UI-thread occupancy.
- Memory after obsolete snapshots are released.

Determine whether the observed cost represents a practical live-session problem or an acceptable occasional transient cost.

Do not implement finer-grained COW, descriptor interning or compaction-specific storage changes.

Report any limitation separately from the acceptance decision.

## 7. Cumulative correctness

Review the accepted Q5.2a and Q5.2b independent evaluation records.

Run the complete serial Windows regression suite on the final accepted production revision.

Confirm that frozen-recording fingerprints and serialized artifacts remain equivalent to the original ownership baseline.

Reuse existing verified artifacts where their provenance and revision identity are established.

Do not repeat every adversarial probe already covered by independent evaluation.

## 8. Q5.3 readiness

Document the current live publication path with exact source references.

Identify:

- Ingestion worker ownership.
- Snapshot publication boundary.
- Latest-wins replacement behavior.
- Projection initialization location.
- UI installation boundary.
- Revision and finalization handling.
- Remaining UI-thread disposal costs.

Determine which existing recorded-session preparation mechanisms can be reused for live sessions.

Establish the measured cost that Q5.3 should remove from the UI thread.

Do not implement background projection preparation or design a new generic worker framework.

## 9. Out of scope

- Production architecture changes.
- Additional ownership optimizations.
- Descriptor interning.
- Finer-grained activity COW.
- Incremental projection.
- Background live projection implementation.
- Document representation changes.
- Turn and Execution walls.
- Context retention correction.
- Unrelated cleanup.

## 10. Environment

Use the existing Windows repository and Cargo target.

- Cargo compilation with --jobs 1.
- One compilation at a time.
- Serial regression tests.
- Release builds for performance measurements.
- No additional build worktrees or target directories.
- Stop on allocation or system commit pressure.

Keep private recordings, temporary probes, fingerprints and benchmark artifacts outside Git.

Restore all temporary instrumentation before completion.

## 11. Deliverable

Produce a consolidated Q5.2 verification report containing:

- Exact compared revisions.
- Measurement methodology.
- Controlled cumulative performance table.
- Controlled cumulative memory table.
- Sustained live behavior results.
- Compaction cost assessment.
- Live update cost attribution by thread.
- Regression and equivalence results.
- Remaining limitations.
- Q5.3 baseline and readiness assessment.
- Recommendation: close Q5.2 or investigate a specific demonstrated blocker.

Record completion through Flowork.

Preserve both architecture audit reports.

Commit documentation locally.

Do not commit temporary probes or production changes.

Do not push or merge.
