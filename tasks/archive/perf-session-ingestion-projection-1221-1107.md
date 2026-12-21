# Q4-PERF — Session ingestion and projection performance investigation

Agent: DeepSeek-V4.1-Flash-1214 (pi)  
Started: 2026-12-21 10:42:00 +0800  
Completed: 2026-12-21 11:08:00 +0800

Repository: `black-ether/gevh`, branch `q3-terminal-recording`, baseline `b1933cdc1da90475fb899c7ed6ee73a54ab87644`.

Research only. Temporary instrumentation was added to the working tree for measurement and removed afterward. Production source is back at the baseline with no modifications; no production optimization, parser change, dependency, commit, push or merge was performed. `PLAN.md` and `MAP.md` were not read or modified. Private recordings and raw measurement logs stayed outside the repository under `C:/Users/ncode/.gev/tmp/perf-investigation/`.

## 1. Baseline and measurement methodology

### Environment and method

- Windows release build, one compile job at a time (`cargo build --release --jobs 1 --offline --bin perf_probe`), reusing the main `target/` directory. Disk and system-commit headroom were checked before compiling (36 GiB free disk, ~19 GiB free physical memory).
- Measurements used the frozen recordings already present under `C:/Users/ncode/.gev/tmp/perf-investigation/`:
  - 45-round reference: `reference-45-round.jsonl` (1,779,312 bytes, 384 JSONL records).
  - 171-round reference: `session-946aaba0d8bc.jsonl` (3,682,059 bytes, 1,283 JSONL records).
  - Fixtures: `tests/fixtures/codex.jsonl` (76,367 bytes, 305 records) and `tests/fixtures/gev/direct/events.jsonl` (1,586 bytes, 6 records).
- Prefix scaling files (`prefix-25/50/75/100.jsonl`) were produced outside the repository by taking the first `round(1283 * percent / 100)` complete lines of the frozen 171-round recording, preserving full JSONL record boundaries (bytes and line counts in §4).
- Temporary instrumentation (`perf_probe` module plus guards in the relevant session/app functions) accumulated per-category elapsed time, invocation counts and workload counters, and queried process working set/private commit via `GetProcessMemoryInfo`. It was removed after measurement; only this report remains.
- All timings below are from one process per run, sequentially executed, release build. File reading, ingestion and projection were measured in-process; clone, wall projection, context construction and semantic-view access were measured in separate timed phases on the same snapshot. Live updates were simulated by feeding complete records incrementally into an `Ingestor`, cloning the snapshot as `Reader` does, installing it into an `App` session record and calling `App::sync_session`.

### Baseline totals (probe hooks disabled)

| Recording | Rows | Bytes | Ingestion (read + push + finish) | Projection build | Semantic views (all activities) | Wall projection | Context | Snapshot clone |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 45-round reference | 384 | 1,779,312 | 578.2 ms (push 574.9 + finish 3.3) | 14.60 ms | 1.55 ms | 4.98 ms | 0.09 ms | 4.01 ms |
| 171-round reference | 1,283 | 3,682,059 | 15,361.2 ms (push 15,335.1 + finish 26.2) | 1,647.69 ms | 9.37 ms | 63.29 ms | 1.15 ms | 23.89 ms |

The enabled-breakdown runs gave 45-round ingestion 613.5 + 3.3 ms and projection 15.21 ms; 171-round ingestion 15,474.0 + 26.9 ms and projection 1,590.68 ms. Small differences are single-machine variance plus timer overhead; attribution below uses the enabled run and totals above use the disabled run. The 45-round and 171-round numbers are consistent with the earlier reference measurements (≈702 ms / 15 ms and ≈16,222 ms / 1,703 ms), within run-to-run variation.

### Recording shape

| Recording | Activities | Rounds | Turns | Details | Records (activity observations) | Content entries (new / dedup) | Raw records | Round inputs | Round outputs |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 45-round reference | 171 | 45 | 4 | 165 | 299 | 163 / 4 extra item calls | 365 | 3,497 | 88 |
| 171-round reference | 568 | 171 | 2 | 567 | 1,089 | 552 / 20 deduped | 1,256 | 47,206 | 350 |
| Codex fixture | 169 | 42 | 1 | 168 | 270 | 106 | 293 | 2,680 | 60 |
| gev direct fixture | 1 | 1 | 1 | 0 | 2 | 3 | 6 | 2 | 1 |

## 2. Ingestion timing breakdown

All times are cumulative elapsed milliseconds in one import run. Nested categories are marked; the non-overlapping top level is `FileRead + RecordTotal + finalization`, with `RecordTotal = JsonDecode + AdapterRead + RawInsert + small overhead`. Time inside `AdapterRead` is dominated by the nested categories below, which overlap each other where one calls another.

| Category (module/function) | 45-round ms | 171-round ms | 171 calls / workload | Share of 171 push |
|---|---:|---:|---|---:|
| File read (`session::import` loop, 16 KiB buffer) | 1.963 | 4.615 | 226 reads; 3,682,059 bytes | 0.03% |
| `Ingestor::record` total | 608.997 | 15,464.334 | 1,283 records | 99.94% |
| JSON decode (`serde_json::from_slice`) | 7.359 | 14.238 | 1,283 | 0.09% |
| Adapter read (`codex::State::read`) | 600.774 | 15,448.615 | 1,283 | 99.84% |
| Raw record insert (`raw_records`) | 0.115 | 0.566 | 1,256 | 0.004% |
| **Command/tool reconciliation (`State::reconcile_commands`)** | **589.261** | **15,386.681** | **1,085 calls** | **99.44%** |
| Content extraction/hash/dedup (`Session::item`) (nested) | 5.473 | 14.126 | 723 calls; 552 new / 20 dedup | 0.09% |
| Activity ID hashing (`Session::activity_id`) (nested) | 0.844 | 2.636 | 737 calls | 0.02% |
| Activity linear lookup (`Session::activity`) (nested) | 0.167 | 2.592 | 568 calls; 161,028 scanned entries | 0.02% |
| Codex identity lookup (`codex::lookup`) (nested) | 0.688 | 15.071 | 511 calls | 0.10% |
| Response/round reconstruction (`State::round`) (nested) | 1.919 | 24.125 | 521 calls | 0.16% |
| Sampled-history occurrence cloning (`State::round` loop) (nested) | 1.159 | 16.942 | 171 calls; 47,206 occurrences cloned | 0.11% |
| Message completion reconciliation (`MessageMatch::reconcile`) | 0.007 | 0.010 | 57 calls | <0.001% |
| `event_msg item_completed` branch | 3.493 | 11.182 | 351 calls | 0.07% |
| `response_item` branch (incl. nested lookups/round) | 6.708 | 43.676 | 553 calls | 0.28% |
| Compaction branch | 0 | 0 (not present) | 0 | 0% |
| Finalization (`Ingestor::finish`) | 3.286 | 26.949 | 1 call; includes final command reconcile | not in push |

Workload counters confirm the source of the ingestion cost:

| Counter | 45-round | 171-round |
|---|---:|---:|
| `reconcile_commands` invocations | 312 | 1,085 |
| Command iterations inside reconcile | 6,436 | 95,091 |
| Tool scans (`tools.len() * commands.len()` upper bound) | 179,759 | 10,738,321 |
| `tool_call_matches_script` calls | 20,612 | 1,099,187 |
| Activity lookup entries scanned | 14,535 | 161,028 |
| `lookup` calls | 123 | 511 |
| Sampled-history occurrences cloned into rounds | 3,497 | 47,206 |

`codex::State::read` calls `reconcile_commands` at the end of every record once `self.commands` is non-empty (`src/session/codex.rs`). In the 171-round file the first command is encountered early; the remaining 1,085 records each re-run a full scan of tools and commands. Each scan filters all tools for every command, then may parse/compare JSON tool arguments, decoded JS script literals, and output text (`tool_call_matches_script` / `result_contains_output`), which explains 1.10 million script-match attempts. This is not just invocation overhead: the work per call grows with session length.

Other measured categories are small in comparison, but worth noting for completeness:

- File read and JSON decode are ~19 ms combined on the 3.68 MB / 1,283-record file.
- Content hashing/dedup is 14 ms; the content map had 552 new entries and 20 deduplicated occurrence insertions.
- Linear activity lookup and activity-ID hashing total ~5 ms; `codex::lookup` ~15 ms; both scan activity vectors, but are currently far below reconciliation.
- Round/history construction is ~41 ms combined, mostly cloning 47,206 sampled-history occurrences into `Round.inputs` (~17 ms) and response lookup (~24 ms). This clone also creates the memory duplication measured in §6.
- Message completion reconciliation is 0.01 ms across 57 calls. The compaction branch was not exercised by either reference recording (0 `compacted` records); a tiny fixture (`window.jsonl`/`context-window.jsonl`) exercised one compaction record at 0.019 ms, so large compaction workloads remain unmeasured.

## 3. Semantic projection timing breakdown

Non-overlapping segments of `projection::build` (one call per snapshot revision). Values are elapsed ms.

| Segment / function | 45-round ms | 45 share | 171-round ms | 171 share |
|---|---:|---:|---:|---:|
| **Total projection build** | **15.207** | 100% | **1,590.683** | 100% |
| Execution order + pointer/ID indexes | 0.185 | 1.2% | 0.631 | 0.04% |
| Turn rows / turn identity ordering | 0.022 | 0.1% | 0.042 | 0.003% |
| Ownership (`group::activity_ownership`) | 3.548 | 23.3% | 49.142 | 3.09% |
| Round links | 0.027 | 0.2% | 0.110 | 0.01% |
| Command parents | 0.015 | 0.1% | 0.064 | 0.004% |
| Association resolution | 0.026 | 0.2% | 0.078 | 0.005% |
| Commands by execution | 0.009 | 0.1% | 0.022 | 0.001% |
| Rounds init / executions / owned | 0.034 | 0.2% | 0.106 | 0.01% |
| Rounds standalone/final-answer loop | 0.033 | 0.2% | 0.245 | 0.02% |
| **Consumption attribution (`build_consumption`)** | **9.545** | **62.8%** | **1,535.755** | **96.55%** |
| Operations analysis (`analyze_all_executions`) | 1.608 | 10.6% | 3.733 | 0.23% |
| Turn construction / messages / timing | 0.063 | 0.4% | 0.133 | 0.01% |
| Unassociated/ambiguous + usage/progress tail | 0.076 | 0.5% | 0.596 | 0.04% |

### Consumption attribution detail

`build_consumption` is the dominant projection cost at scale:

| Sub-work | 45-round | 171-round |
|---|---:|---:|
| `ConsumptionSeenScan` elapsed | 7.835 ms | 1,511.221 ms |
| Seen checks (`round.inputs` occurrences) | 3,497 | 47,206 |
| Prior-occurrence comparisons (`seen.len()` upper bound) | 6,133,064 | 1,116,373,348 |
| `ConsumptionSeenClone` elapsed | 1.016 ms | 14.556 ms |
| Occurrences cloned into `seen` | 3,585 | 47,556 |
| Result-candidate scans (`results.iter`) | 1,521 comparisons / 0.023 ms | 28,900 comparisons / 1.081 ms |

The implementation keeps `seen: Vec<Occurrence>`, clones every round input/output into it, and checks every new input occurrence with `same_retained_occurrence` against all prior `seen` occurrences. With 171 rounds and 47,206 sampled round inputs, this becomes ~1.1 billion prior-occurrence comparisons. The same function also scans the `results` vector linearly for every `_output` input. At the 45-round size it is already 62.8% of projection; at 171 rounds it is 96.55%.

### Operations and Code Mode interpretation

| Sub-work | 45-round ms | 171-round ms | 171 workload |
|---|---:|---:|---|
| Operations total (`analyze_all_executions`) | 1.608 | 3.733 | 170 executions |
| Prepare activity (`prepare_activity`) | 0.551 | 1.167 | 170 calls |
| Analyze one execution (`analyze_projected_one`) | 0.638 | 1.361 | 170 calls |
| Parse Code Mode JS (`parse_js_operations`) | 0.351 | 0.364 | 142 calls / 160,857 bytes |
| Lifecycle correlation (`apply_projected_lifecycle`) | 0.301 | 0.833 | 1 call |
| Store clone (`Store::clone`) | 0.012 | 0.121 | 312 calls |

Code Mode interpretation is eager for every execution during projection build, but measured cost is small on these recordings (3.7 ms total, 142 JS parses). Execution lifecycle/correlation is ~0.8 ms. This is not a measured bottleneck at current sizes, though it remains eager work if sessions with larger JS payloads appear.

### Semantic response reconstruction and repeated resource access

- Projection build itself calls semantic projection only 3 times (0.008 ms) for user-request classification.
- Projecting semantic views for all 568 activities after projection build took 8.89 ms; for 171 model activities, `semantic::model` took 7.06 ms, of which `response::project` (sampled response timing) took 6.90 ms. These are uncached views rebuilt per call. Wall projection called `semantic_activity` 339 times (2.31 ms), mostly for command/shell classification and related labels.
- These costs are small offline compared with ingestion/projection, but would be multiplied if UI/document composition repeatedly requests semantic views without caching.

### Duplicated computation between semantic and wall projections

| Work | Semantic projection | Wall projection | Note |
|---|---:|---:|---|
| `activity_ownership` | 49.142 ms (1 call) | 49.044 ms (1 call) | Same function recomputed from scratch |
| `execution_order` | 0.631 ms combined segment | 0.409 ms | Recomputed in both |
| Semantic activity views | — | 2.311 ms / 339 calls | Re-derives shell/related view content |
| Context construction | — | 1.417 ms | Separate activity/round input scan |

`wall_projection` in `src/session/group.rs` recomputes ownership, execution order and command-parent links that `projection::build` also computes. Measured wall projection total is 64.83 ms on the 171-round snapshot, of which ownership is 49.04 ms (75.7%): approximately 49 ms of duplicated computation per app reprojection. Wall projection also called `semantic_activity` 339 times (2.31 ms) and its remaining grouping/slot loops took 16.12 ms.

## 4. Same-recording prefix scaling

Prefixes are complete-record prefixes of `session-946aaba0d8bc.jsonl`. `n = 1283` lines, so the chosen line boundaries are 321, 642, 962 and 1,283 lines (25%, 50%, 75%, 100% by line count; byte shares and round counts differ because records are not uniformly distributed). All rows below are finalized sessions (`push` + `finish`); ingestion push time is the unfinished-snapshot processing time, and `finish` is the added finalization pass.

| Prefix | Bytes | Lines | Activities | Rounds | Turns (turn observations) | Round inputs | Ingestion push ms | Finish ms | Projection ms | Ownership ms | Consumption ms | Seen comparisons | Operations ms | Wall ms | Clone ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 25% | 1,609,770 | 321 | 148 | 41 | 1 (2) | 2,837 | 599.1 | 5.2 | 9.5 | 0.98 | 6.9 | 4,041,923 | 1.30 | 2.14 | 3.65 |
| 50% | 2,427,268 | 642 | 290 | 86 | 1 (2) | 12,047 | 3,422.7 | 16.3 | 92.0 | 7.39 | 81.7 | 72,803,703 | 2.13 | 10.33 | 8.32 |
| 75% | 3,101,540 | 962 | 428 | 128 | 2 (5) | 26,454 | 8,857.2 | 21.7 | 484.6 | 21.59 | 454.0 | 350,764,851 | 6.89 | 29.62 | 15.24 |
| 100% | 3,682,059 | 1,283 | 568 | 171 | 2 (6) | 47,206 | 15,474.0 | 26.9 | 1,590.7 | 49.14 | 1,535.8 | 1,116,373,348 | 3.73 | 64.78 | 22.48 |

### Ingestion scaling detail

| Prefix | Reconcile calls | Command iterations | Tool scans | Script-match attempts | JSON decode ms | Round/history clone ms | Codex lookup ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 25% | 262 | 6,399 | 173,645 | 33,218 | 4.37 | 1.61 (+0.85 clone) | 0.87 |
| 50% | 539 | 24,957 | 1,407,202 | 206,789 | 8.83 | 7.22 (+4.33 clone) | 4.81 |
| 75% | 811 | 54,323 | 4,595,042 | 596,550 | 10.52 | 14.20 (+9.28 clone) | 9.60 |
| 100% | 1,085 | 95,091 | 10,738,321 | 1,099,187 | 14.24 | 24.13 (+16.94 clone) | 15.07 |

The same-recording prefix series shows superlinear scaling rather than merely a larger constant:

- Bytes grow 2.29× from 25% to 100%, rounds 4.17×, round inputs 16.64×.
- Ingestion push grows 25.8× (599 ms → 15,474 ms); `reconcile_commands` grows 26.5× and its tool-scan upper bound grows 61.8×, matching a growing full-session scan on every record.
- Projection grows 166.8× (9.5 ms → 1,590.7 ms); consumption comparisons grow 276× for 16.6× round inputs, the expected quadratic shape of the `seen` scan.
- Ownership grows 50× over the same range because it combines growing candidate sets and round inputs; it is linear in different dimensions, not as sharp as consumption.
- Wall projection and snapshot clone also grow sharply (30× and 6×) as round inputs and session structures grow; wall ownership mirrors semantic ownership.

### Other comparison points

| Recording/session | Bytes | Activities / rounds | Ingestion push ms (finish) | Projection ms | Consumption ms | Ownership ms | Wall ms | Clone ms |
|---|---:|---|---:|---:|---:|---:|---:|---:|
| 45-round reference | 1,779,312 | 171 / 45 | 613.5 (3.3) | 15.21 | 9.55 | 3.55 | 5.62 | 4.89 |
| Codex fixture | 76,367 | 169 / 42 | 24.40 (0.18) | 8.48 | 6.62 | 1.19 | 2.28 | 1.63 |
| gev direct fixture | 1,586 | 1 / 1 | 0.98 (0.004) | 0.17 | 0.016 | 0.014 | 0.014 | 0.074 |

The gev fixture confirms the minimal path has no meaningful ingestion/projection cost; it is too small to characterize large gev sessions.

### Unfinished-prefix vs finalized-session semantics

The prefix files end on complete JSONL records, so no torn-line tail exists. On these recordings, pushing the prefix without `finish()` already produces the same activity and round counts as finalizing (`50%`: 290 activities / 86 rounds unfinished and finalized; `100%`: 568 / 171 unfinished and finalized). Finalization is not a no-op semantically: `Ingestor::finish` / `codex::State::finish` performs a final command reconciliation (26.9 ms at 100%, matching one command-reconcile pass) and adds final gap/diagnostic observations (for example unconfirmed response boundaries, missing call/result gaps) and applies adapter finalization. Unfinished live snapshots are therefore provisional and must not be treated as finalized evidence; their projection can be built, but completion/gap fields and the final reconciliation are only guaranteed after `finish`. The timing above separates the two (push = unfinished processing; finish = finalization delta).

## 5. Live-session update measurements

Simulated incremental delivery on the 171-round recording: one sequential `Ingestor` was advanced through the file; at each checkpoint the next fixed batch of up to 4 complete records was timed separately for (1) `Ingestor::push` (unfinished snapshot), (2) `Session::clone` (reader publication), and (3) installing the clone and running `App::sync_session`, which includes `SessionRecord::reproject` (wall projection, Context, semantic projection build triggered while materializing wall round IDs, and view reindexing).

| Checkpoint | Line / total | Activities / rounds | Batch lines / bytes | Push ms | Clone ms | Sync total ms | Semantic build ms | Wall ms | Context ms | Wall-IDs incl. semantic ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10% | 132 / 1283 | 63 / 16 | 4 / 11,445 | 4.17 | 1.97 | 1.71 | 1.25 | 0.42 | 0.019 | 1.25 |
| 25% | 324 / 1283 | 149 / 41 | 4 / 17,255 | 22.76 | 3.79 | 11.25 | 8.96 | 2.16 | 0.079 | 8.97 |
| 50% | 645 / 1283 | 292 / 87 | 4 / 7,567 | 48.36 | 8.68 | 108.59 | 98.33 | 9.81 | 0.339 | 98.36 |
| 75% | 966 / 1283 | 429 / 128 | 4 / 10,097 | 64.43 | 15.60 | 502.19 | 474.78 | 26.53 | 0.687 | 474.82 |
| 90% | 1158 / 1283 | 515 / 156 | 4 / 7,029 | 49.25 | 19.65 | 1,140.55 | 1,091.42 | 47.49 | 1.394 | 1,091.46 |
| 100% | 1283 / 1283 | 568 / 171 | 3 / 3,571 | 77.96 | 21.84 | 1,649.90 | 1,585.09 | 63.33 | 1.176 | 1,585.13 |

For comparison, the 45-round reference at 100% with a 3-record / 6,572-byte batch: push 9.84 ms, clone 3.89 ms, sync 19.06 ms (semantic build 13.79 ms, wall 5.09 ms, context 0.105 ms).

Interpretation:

- **Processing a small append repeatedly revisits the entire historical session.** A 3–4-record append costs 4 ms at 10% but ~78 ms at 100% because `reconcile_commands` re-scans the whole session on each of the appended records; at 100% each record in the batch is a full command/tool reconciliation.
- **Snapshot publication is a deep clone.** Reader publication clones all activities/content/raw records and resets the `ProjectionCell`; it costs 22 ms and ~25 MiB of private commit at 100% (45-round: 3.9 ms / ~4.3 MiB).
- **Semantic projection is rebuilt from scratch on every published snapshot** because the clone invalidates the projection and `reproject` materializes `access().rounds()` to fill wall IDs. At 100%, 1,585 ms of the 1,650 ms sync is this rebuild; consumption attribution alone is ~1.5–2.0 s within it. This is not incremental projection.
- **Wall/Context reprojection also repeats work on every update** (63 ms wall + 1.2 ms context at 100%), including another full ownership computation (~49 ms) even though the semantic projection build computes the same ownership data immediately before/after it in the reproject path.
- The update cost grows far faster than linearly as the session grows. Even after the ingestion and consumption fixes, the deep clone and full-session wall recomputation remain visible at the largest size; those belong to the later shared-snapshot/consolidation work.

Process memory during the live run rose from 8.2 MiB working set at start to 16.9 MiB at the first update, then to 69.8 MiB working set / 68.7 MiB private commit (peak 86.5 MiB) at 100% with the ingestor and installed app snapshot both alive (allocator also retains prior allocations).

## 6. Memory observations

### Process memory (measured)

| Point | Working set MiB | Peak WS MiB | Private commit MiB | Pagefile MiB |
|---|---:|---:|---:|---:|
| 171-round process start | 3.9 | 3.9 | 0.7 | 0.7 |
| After 171-round ingestion | 34.3 | 34.3 | 32.2 | 32.2 |
| After semantic projection | 34.7 | 47.3 | 32.2 | 32.2 |
| Before snapshot clone | 35.1 | 47.3 | 32.6 | 32.6 |
| After snapshot clone (clone alive) | 59.7 | 59.7 | 57.7 | 57.7 |
| After clone drop | 36.8 | 59.7 | 36.0 | 36.0 |
| Live run at 100% (ingestor + installed snapshot, peak) | 69.8 | 86.5 | 68.7 | 68.7 |

45-round comparison: after ingest 13.2 MiB WS / 9.4 MiB private; after clone 18.9 / 14.5; after clone drop 14.8 / 11.5 (allocator retains ~1.3 MiB). Codex fixture after ingest: 7.1 MiB WS / 3.4 MiB private; after clone 9.9 / 5.9. These are process working set/private commit measurements, not exact heap accounting.

### Structural estimates (measured sizes and counts)

| Item | Value |
|---|---:|
| `size_of::<Session>()` / `Activity` / `Round` / `Occurrence` / `Observation` | 896 / 328 / 168 / 136 / 112 bytes |
| 171-round `raw_records` | 1,256 entries, 3,561,257 bytes serialized JSON |
| 171-round `content` | 552 entries, 2,013,744 bytes serialized JSON |
| Retained `Activity` + `Round` occurrence data | 47,206 round inputs + 350 outputs; 382 distinct content IDs in round occurrences; 34,619 duplicate content-ID occurrences; 12,555 occurrences without a content ID |
| `Occurrence` inline size for round inputs alone | 47,206 × 136 ≈ 6.13 MiB (plus cloned `role`/`content_id` strings and allocation overhead) |
| Projection retained indexes (171) | 568 execution-order / activity IDs, 2 turns, 171 rounds, 568 associations, 568 round links, 132 command-parent map entries, 170 result-consumption entries, 170 executions, 366 operations, 185 unresolved results, 203 consumed inputs, 25 progress entries; round vec capacity estimate ~18 KiB |
| Projection transient allocations (171) | `seen` clones 47,556 occurrences (~6.47 MiB inline + strings), contributing to a +13 MiB peak working-set rise during projection build |
| Snapshot clone breakdown (171, total 22.48 ms) | activities 14.12 ms, raw records 6.25 ms, content 2.09 ms, metadata/records/turns/diagnostics <0.1 ms |

Key memory findings:

1. **Raw and extracted content are both retained.** The raw JSON value map (3.56 MB serialized) and the SHA-deduped content map (2.01 MB serialized) remain on the snapshot; parsed `serde_json::Value` trees and maps are larger than their serialized byte lengths.
2. **Sampled-history occurrence duplication is the dominant structural duplication.** `codex::State::round` clones sampled history into every round's `inputs` (47,206 occurrences for 382 distinct content IDs in round occurrences), then `build_consumption` clones 47,556 occurrences again into a temporary `seen` vector. The first duplication is retained for the snapshot lifetime (and copied again on every snapshot clone); the second is temporary.
3. **Clone-per-publish nearly doubles live memory.** At 100% the live process held the ingestor copy and installed app copy at ~69 MiB private commit, consistent with the measured ~25 MiB private-commit delta per full snapshot clone plus double buffering/allocator retention.
4. **Projection retained storage is small; temporary interpretation allocations are not.** Projection retained indexes are modest (hundreds of index entries), while projection build's temporary `seen` vector and string clones create a measurable transient working-set peak. No new allocator or profiling framework was introduced, per brief.

## 7. Ranked bottlenecks

Ranking combines measured elapsed contribution, scaling behavior, live impact, memory impact, implementation complexity and semantic correctness risk.

| Rank | Bottleneck | Measured evidence | Scaling | Live-session impact | Memory impact | Complexity / correctness risk |
|---|---|---|---|---|---|---|
| 1 | **Per-record full command/tool reconciliation** — `src/session/codex.rs::State::read` tail → `reconcile_commands`, `terminal_times`, `tool_call_matches_script`, `result_contains_output`, `lookup` | 15,386.7 ms of 15,474.0 ms ingest push (99.44%) at 171 rounds; 589.3/613.5 ms (96.0%) at 45; 1,085 calls / 10.74M tool scans / 1.10M script-match attempts | Superlinear; 25%→100% tool scans 0.17M→10.74M, push 0.60 s→15.47 s | Append of 3–4 records costs ~78 ms at 100% vs 4 ms at 10%; every new command/tool record re-scans history | Transient candidate/parse allocations per call; not retained, not separately measurable without allocator | Medium implementation complexity; **high semantic risk** (command parent ownership, evidence, ambiguity) |
| 2 | **Quadratic consumption attribution** — `src/session/projection.rs::build_consumption`, `same_retained_occurrence`, `same_membership` | 1,535.8 ms of 1,590.7 ms projection (96.55%) at 171; 9.55/15.21 ms (62.8%) at 45; 1,116,373,348 prior-occurrence comparisons over 47,206 seen checks | Quadratic in total round occurrences: 4.04M comparisons at 25% → 1.116B at 100% (276× for 16.6× inputs) | Semantic projection rebuild every publish: 1.25 ms at 10% → 1,585 ms at 100%; also dominates every app reproject | Temporary `seen` clone of 47,556 occurrences (~6.5 MiB inline + strings); peak WS +13 MiB during build | Low–medium complexity; **medium–high semantic risk** (recorded/inferred/ambiguous attribution, gev retained history, first-seen suppression) |
| 3 | **Deep snapshot clone + sampled-occurrence duplication** — `Session::clone` (`src/session/model.rs`), `State::round` history clone (`codex.rs`), `Reader` publish (`session/live.rs`) | Clone 22.48 ms and +24.6 MiB WS / +25.1 MiB private per publish at 171; 4.89 ms / +4.3 MiB at 45; 47,206 retained round inputs vs 382 distinct content IDs | Grows with total retained occurrences/content/raw records; live publish every ≤~6.7/s | Clone 21.8 ms at 100% plus ~2× live memory; every publish also resets the projection cache | High: duplicate occurrence strings, retained 34,619 duplicate content-ID occurrences; raw+content both retained | High implementation complexity (storage ownership/Arc/CoW); medium correctness risk (IDs/snapshot immutability/invalidation) |
| 4 | **Duplicated ownership/order in wall projection** — `src/session/group.rs::wall_projection`/`activity_ownership`, `Session::execution_order`, `app/workspace.rs::SessionRecord::reproject` | Wall total 64.78 ms at 171; ownership 49.04 ms duplicated against projection ownership 49.14 ms; execution order 0.41 ms duplicated; wall semantic views 2.31 ms/339 calls; Context 1.42 ms | Grows with rounds/activities/inputs; becomes a larger share after ranks 1–2 are fixed | Every live update pays wall reprojection (63 ms at 100%); semantic projection then separately recomputes the same ownership | Clones brick/group/slot strings/maps per reproject | Medium complexity; medium correctness risk (brick/group/slot/action/ambiguity semantics must remain identical) |
| 5 | **Repeated uncached semantic views / response timing** — `src/session/semantic.rs::project`/`model`, `semantic/response.rs::project` | All 568 activity views 8.89 ms at 171; 171 model views 7.06 ms with 6.90 ms response timing; wall calls 339 views (2.31 ms) | Roughly linear in viewed activities/rounds; repeated per document/view request | Minor during one reproject (~2 ms), but repeated if Detail/Flow/transcript/search rebuild many documents | Small per-view allocations; caching would trade memory for fewer recomputations | Low–medium complexity; low correctness risk if revision-keyed, but low immediate payoff |
| 6 | **Other ingestion/projection fixed costs** — JSON decode, item hash/dedup, `lookup`, `State::round`, operations analysis, turns/tail, `Context::new` | JSON 14.24 ms, item 14.13 ms, activity hash/lookup 5.23 ms, codex lookup 15.07 ms, round 24.13 ms, operations 3.73 ms, turns/tail <1 ms, Context 1.42 ms at 171 | Mostly linear in records/activities; small constants on these recordings | Small except round history cloning (counted in rank 3) | Small retained indexes | Low priority; don't optimize before ranks 1–4 |

### Recommended optimizations, by class

#### A. Cheap removal of redundant work

- **A1 — Coalesce per-record command reconciliation** in `src/session/codex.rs::State::read` (currently called at the end of every `read` when `self.commands` is non-empty) and `State::finish`.
  - Only run reconciliation when command/tool-relevant state changes: a new/updated `Command` or `Tool` activity (new call, result/output, or replacement record), a compaction/window change, or a turn boundary that can alter fallback scope; keep the final `finish()` pass.
  - Also avoid reconstructing the same `ToolCandidate` data (`id`, `call_ms`, `terminal`, `turn`, `session_ids`) for every command scan if the trigger does not invalidate that data.
  - **Invariant:** final `Activity.links` must contain exactly the same `Parent` links, `Evidence` and ambiguity resolution as eager repeated reconciliation; `Recorded` links are never replaced; historical-window/compaction filters, `wait` tool exclusion, turn-conflict rules, process-id/output/script priority order and unresolved behavior are unchanged.
  - This is the smallest first slice, but gating alone only removes redundant calls; it should be followed by B2 to remove the O(commands × tools) inner scan on records that do trigger reconciliation.

#### B. Targeted algorithm/data-structure improvements

- **B1 — Replace `build_consumption`'s `seen` linear scan and occurrence clone** in `src/session/projection.rs::build_consumption` with membership-key hash sets (or equivalent indexes), and index result occurrences by membership instead of scanning `results` for each output input.
  - Keys must preserve both branches of `same_membership` (reference-based `(reference, line, role)` versus line/role/content-id), plus the extra `same_retained_occurrence` gev rule for non-`_output`/non-`result` roles with matching `content_id`. Store keys or occurrence references, not cloned `Occurrence` strings.
  - **Invariant:** identical `consumed_inputs`, `result_consumptions`, `consumed_results` and `ConsumptionAttribution` values, exact first-seen suppression semantics, intervening usage-only ambiguity logic, multi-match ambiguity handling, and no occurrence cloned into a temporary `seen` vector. Existing hierarchy/consumption/gev tests and private-reference counts must pass unchanged.
- **B2 — Index/cache command reconciliation candidates** in `src/session/codex.rs::reconcile_commands` / `ToolCandidate` construction.
  - Precompute per-tool session IDs, output texts, script variants and parsed-call forms once per reconciliation or incrementally when a tool changes; index by session/process ID and match keys so `commands × tools` scans and repeated `serde_json`/`tool_call_matches_script` parsing are not re-done per command.
  - **Invariant:** the same candidate ordering and matching precedence (explicit process/session ID → recorded output → script/input → turn fallback), same uniqueness/ambiguity/exclusion rules, same `Recorded` vs `Inferred` evidence, and identical final parent links as the current exhaustive path.
- **B3 — Make wall projection consume semantic ownership/round links** rather than recomputing them: `src/session/group.rs::wall_projection` and `src/session/projection.rs` share `execution_order`/`activity_ownership` data (or reorder `SessionRecord::reproject` to build semantic projection first and pass its indexes to wall grouping). Retain a single source for command-parent/round ownership.
  - **Invariant:** exactly the same `WallProjection { bricks, groups, actions, slots }`, action ownership/evidence, related-activity labels/status/slot mapping, Round wall IDs and Context rows/references/live target; no changes to ownership or ambiguity semantics.
  - Complexity medium; do this after A1/B1/B2, and it is also a natural fit with Q4 step 5 / Q5 presentation consolidation.

#### C. Architectural changes to combine with Q5 harness consolidation

- **C1 — Shared snapshot/occurrence storage instead of deep clone-per-publish.** Move `Session::clone` publication (`session/model.rs`, `session/live.rs`), retained sampled-history occurrences (`codex::State::round` `r.inputs`), and content/raw representation toward `Arc`/copy-on-write or shared occurrence indexes. This is the main remaining live-session memory and clone cost (22 ms + ~25 MiB per publish at 171 rounds). Combine with the Q5 `HarnessId`/adapter seam so occurrence storage and sampled-history representation are harness-independent and stable IDs/content references are defined once. Preserve snapshot immutability, per-revision projection isolation (`ProjectionCell` must not be inherited), and occurrence metadata/reference/content IDs.
- **C2 — Incremental/lazy projection for live revisions.** Currently every clone resets `ProjectionCell` and `SessionRecord::reproject` eagerly materializes rounds/wall IDs, forcing a full semantic projection on each published snapshot. After B1/B2, consider decoupling the cheap round list/wall IDs from full semantic projection or supporting incremental projection/reuse across revisions. This touches `session/projection.rs`, `session/access.rs`, `app/workspace.rs::SessionRecord::reproject` and `app.rs::sync_session`; it should be designed with Q5 layer consolidation because it changes invalidation/access boundaries. Preserve projection revision scoping, authoritative Turn/Round/Execution identities and live-view reindex behavior.

## 8. Recommended implementation sequence

1. **First small implementation task: A1 (dirty-gate `codex::State::reconcile_commands`)** with a regression that compares the final parent links to the current eager path across a fixture containing multiple commands/tools, late tool results and an unresolved command that is later resolved by a new tool. Verify the private 45-round reference counts and links unchanged. This is a small, file-local change that immediately removes the bulk of redundant reconciliation calls. Because gating alone leaves an O(commands × tools) scan on relevant updates, immediately follow it with B2 candidate indexing (or include B2 in the same task if the change remains localized and reviewable).
2. **B1 projection consumption membership index** in `projection.rs::build_consumption`: replace the quadratic `seen` scan/clone and index result matching. Expected large reduction of the 1.54 s projection cost and the live semantic-build cost; verify hierarchy/consumption/gev tests and private-reference counts/attributions.
3. **B2 indexed/cached command candidate reconciliation** in `codex.rs::reconcile_commands`: remove the residual `commands × tools` and repeated script/output parsing cost. Re-measure ingestion on 45/171 and prefixes.
4. **B3 reuse semantic ownership in wall projection** and reorder/consolidate reprojection: target the duplicated ~49 ms ownership and wall grouping per live update; verify wall/detail/Context tests and live-view reindexing.
5. **C1 shared snapshot/occurrence storage** and **C2 incremental/lazy projection**, sequenced with Q5 harness consolidation, after re-measuring the reduced per-update costs. Do not undertake these before A1/B1/B2 because cheap fixes substantially change the remaining profile and the shared storage/invalidation risk is higher.
6. Re-measure transcript generation and session search after the above (existing 28 ms / 38 ms reference measurements should improve with projection fixes); defer semantic-view caching unless repeated document/UI access shows it remains material.

## 9. Limitations and unmeasured areas

- Measurements are single-machine Windows release samples from one process per run; no statistical p95/CI or benchmark framework was added. Small runs show a few percent timer noise; disabled-hook totals are reported alongside enabled breakdown.
- The temporary instrumentation itself adds overhead (observed run-to-run differences of up to ~6–7% on the smallest runs and <1–2% on the large ingestion total); category totals are best read as attribution, while baseline totals come from disabled-hook runs and are consistent with the earlier reference measurements.
- Prefix files end on complete JSONL record lines; they are not torn-record or partial-line tests. Prefix distribution means 25% of lines corresponded to 41 of 171 rounds, so prefix timing is not a pure round-count normalization. Do not project complexity from just two unrelated recordings; same-recording prefixes and counters were used.
- Compaction reconciliation was not exercised by the 45-round or 171-round references (0 `compacted` records). The small `context-window`/`window` fixtures exercised one compaction record at ~0.02 ms; large or chained compaction workloads remain unmeasured.
- The gev fixture is tiny (1 activity/round) and cannot characterize large gev retained-history or multi-round projection costs; the same `build_consumption` quadratic path applies structurally to gev retentions, but no large gev recording was available in this investigation.
- Live simulation measures in-process components (`push`, `clone`, `sync_session`/`reproject`, semantic build, wall/Context) with a fixed batch of up to 4 records at six checkpoints. It excludes reader-thread sleep/contention, actual filesystem tail polling, UI draw/Flow document rendering, and continuous full-file replay over all 1,283 records. It does include the real `Session::clone` publication behavior and full `SessionRecord::reproject` path.
- Memory is process working set/private commit/pagefile via `GetProcessMemoryInfo`, plus structural size/count estimates. Exact heap allocation, fragmentation and transient parse allocations per category were not measured; no allocator or memory-profiling framework was introduced.
- Semantic-view/response timing was measured by a synthetic all-activities semantic pass and wall calls; full transcript/search document rebuilds were not re-measured in this investigation beyond the existing reference figures.
- No production optimization was implemented; no `PLAN.md`/`MAP.md` was read or modified; no push or merge. Temporary instrumentation and private probe artifacts were removed/outside the repository, and production source was restored to baseline `b1933cd`.
