# Activity duration in Execution Detail

Across six fixtures and one private Codex recording, **167 of 368 activities** had duration evidence. The remaining 201 include all 93 Codex model rounds. The sample describes these recordings only. In particular, the tiny gev fixtures cannot predict production inference latency.

## Evidence and scope

`SemanticActivity::duration()` uses the current snapshot. Recorded milliseconds or a valid seconds/nanoseconds pair take precedence, including zero. Next come explicit start and completion times for the same activity. Reversed bounds fail. A single recognized script wrapper can supply an inferred fallback. The first body row shows this result when available. Model dots can otherwise show a [qualified response estimate](DURATION-PROFILE.md). Playback speed, observation intervals and text reveal do not affect it.

- **Model inference.** gev recorded three request durations. A matched request start/end pair can also supply boundaries. Codex usage rows lack request boundaries. Turn totals, reasoning item times, output times and time to first token cannot establish model duration.
- **Progress and final answers.** Codex emitted separate completed message items with millisecond bounds. The adapter previously discarded these. It joins by native ID and role in either arrival order, rejecting conflicting turns and duplicate identities. All 16 progress messages and five final answers across both Codex samples had matching evidence. This measures the message item only. User completion IDs did not match user activities.
- **Tool calls.** The private sample supplied 37 recognized script wrappers. The sanitized fixtures supplied none. Call completion status and arrival of a result alone establish no elapsed time. An explicit tool duration outranks the wrapper. Result sections retain wrapper metrics and each inferred command chunk, including chunks without a terminal exit.
- **Shell and files.** All 99 native commands recorded independent durations. Six file changes supplied explicit item bounds that were previously visible only as timestamps. Adjacent commands and parent tools can overlap. Never sum them to estimate session time.
- **Other activities.** gev recorded one zero-duration retrieval. Broken fixture records lacked usable timing. Instructions, compactions and the child activity had no duration evidence. The private capture also had an unmatched extension item with its own timing. Neither it nor reasoning items have standalone activities here.

## Distribution

Codex covers `codex.jsonl`, `window.jsonl` and `context-window.jsonl`. gev covers both `events.jsonl` fixtures and `broken.jsonl`. Reference is the local 382-record Codex capture. Only aggregates are reported.

Each finalized semantic activity contributes once. **Nested** counts recognized command chunks separately and is excluded from **All**. Percentiles use linear interpolation at zero-based rank `(n − 1) × p` on sorted available values. Times are milliseconds rounded to three decimal places. Bands use unrounded durations.

Band counts run left to right through **0–500 ms**, **>500 ms–2 s**, **>2–5 s**, **>5–15 s**, **>15–30 s**, **>30–60 s**, **>60 s**. Each finite upper endpoint is inclusive.

| Sample | Activity | Available | Unavailable | Min | Median | P75 | P90 | P95 | Max | Band counts |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| Codex | All | 69 | 121 | 152 | 1993.769 | 4233.135 | 7584.133 | 26976.132 | 58692.919 | 3 / 32 / 20 / 9 / 1 / 4 / 0 |
| Codex | Assistant | 0 | 4 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | Child | 0 | 1 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | Commentary | 4 | 0 | 682 | 1192 | 1478 | 1524.8 | 1540.4 | 1556 | 0 / 4 / 0 / 0 / 0 / 0 / 0 |
| Codex | Compaction | 0 | 2 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | Developer | 0 | 15 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | Files | 6 | 0 | 152 | 381 | 1014 | 1974 | 2382 | 2790 | 3 / 2 / 1 / 0 / 0 / 0 / 0 |
| Codex | FinalAnswer | 1 | 0 | 7563 | 7563 | 7563 | 7563 | 7563 | 7563 | 0 / 0 / 0 / 1 / 0 / 0 / 0 |
| Codex | Model | 0 | 48 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | Shell | 58 | 0 | 1222.659 | 2042.171 | 4557.398 | 8198.688 | 33025.273 | 58692.919 | 0 / 26 / 19 / 8 / 1 / 4 / 0 |
| Codex | System | 0 | 1 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | Tool | 0 | 44 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Codex | User | 0 | 6 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Reference | All | 94 | 77 | 442 | 1543.244 | 4378.914 | 10200 | 10715.248 | 20070.284 | 1 / 58 / 14 / 18 / 3 / 0 / 0 |
| Reference | BaseInstructions | 0 | 1 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Reference | Commentary | 12 | 0 | 442 | 968.5 | 1349 | 2006.6 | 2145 | 2277 | 1 / 9 / 2 / 0 / 0 / 0 / 0 |
| Reference | Developer | 0 | 22 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Reference | FinalAnswer | 4 | 0 | 1121 | 1540.5 | 2176.5 | 3019.8 | 3300.9 | 3582 | 0 / 3 / 1 / 0 / 0 / 0 / 0 |
| Reference | Model | 0 | 45 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| Reference | Nested | 46 | 0 | 0.012 | 1382.127 | 2433.499 | 9515.897 | 10013.108 | 10016.888 | 5 / 29 / 3 / 9 / 0 / 0 / 0 |
| Reference | Shell | 41 | 0 | 1147.317 | 1429.612 | 4132.622 | 10567.604 | 15827.903 | 20070.284 | 0 / 29 / 3 / 6 / 3 / 0 / 0 |
| Reference | Tool | 37 | 2 | 1400 | 2900 | 5700 | 10240 | 10300 | 11700 | 0 / 17 / 8 / 12 / 0 / 0 / 0 |
| Reference | User | 0 | 7 | — | — | — | — | — | — | 0 / 0 / 0 / 0 / 0 / 0 / 0 |
| gev | All | 4 | 3 | 0 | 2 | 3 | 3 | 3 | 3 | 4 / 0 / 0 / 0 / 0 / 0 / 0 |
| gev | Model | 3 | 2 | 1 | 3 | 3 | 3 | 3 | 3 | 3 / 0 / 0 / 0 / 0 / 0 / 0 |
| gev | Retrieval | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 0 | 1 / 0 / 0 / 0 / 0 / 0 / 0 |

## Recommendation for the next phase

Start with **500 ms, 2 s, 5 s, 15 s and 30 s**. The combined counts in those six bands are **8, 90, 34, 27, 4 and 4**. The 2 s and 5 s boundaries sit near the Codex samples’ medians and upper quartiles. The 500 ms boundary separates brief file and retrieval work. Above 15 s, only eight observations remain. Keep a single band above 30 s until longer recordings justify splitting at 60 s. Reserve a distinct unavailable state and keep recorded zero in the shortest band. No thresholds or colors are implemented.

## Historical Detail excerpts before G2

These 84-column TestBackend captures use synthetic data from `imported_exec_and_shell_keep_independent_metrics_across_resize`. The toolbar and trailing blank rows are omitted. The same test checks wrapping at 36 columns.

```text
#2 exec  Result recorded
j/k scroll · Home/End                                             ▸ Metadata [Enter]
Duration · 1.500 s · Inferred wrapper
Call item · completed

──── Input ────
text(await run())

──── Result ────
Script completed · 1.500 s · Inferred
Execution 1 · exit 1 · 42 ms · 9 original tokens · Inferred
Chunk  x

──── Output ────
first
second
```

```text
#3 Shell command  failed  exit 1
j/k scroll · Home/End                                             ▸ Metadata [Enter]
Duration · 42 ms · Recorded
──── Command ────
$ check
Shell  sh

──── Output ────
first
second
```
