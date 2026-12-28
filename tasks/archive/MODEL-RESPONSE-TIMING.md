# Model response timing in Execution Detail

The response interval runs from the latest eligible sampled input observation to the round’s correlated accounting observation. The first-output interval uses the same input and the earliest associated projected output. That output can be reasoning, a message or a call. Both intervals are inferred from records and can include dispatch, queueing, streaming and recorder delays. Activity duration and native observation times retain their own evidence.

The estimate uses the current snapshot’s round membership, sampling cutoff and source records. Replaced history supplies context. A fresh input observation in the active window is required. An unknown newer input, ambiguous call or accounting ownership, or reversed clocks can leave an interval unavailable. An accounting-first round can gain both intervals after its output arrives. If output timing is missing, the accounting interval may still be measurable.

Heatmap eligibility is a separate check for the [Duration profile](DURATION-PROFILE.md). The fallback requires usable accounting and sufficiently consistent output evidence. Accounting observed more than one second after the last output produces a warning and excludes the fallback. This threshold is provisional. Late or competing output evidence can also disqualify an otherwise measurable interval.

## Coverage in the production implementation

| Recording | Rounds | Exact request duration | To accounting | To projected output | Eligible response fallback |
|---|---:|---:|---:|---:|---:|
| Private Codex | 45 | 0 | 44 | 44 | 43 |
| `codex.jsonl` | 42 | 0 | 42 | 42 | 42 |
| `window.jsonl` | 2 | 0 | 0 | 0 | 0 |
| `context-window.jsonl` | 4 | 0 | 0 | 0 | 0 |
| gev direct and need | 3 | 3 | 0 | 0 | 0 |
| `broken.jsonl` | 2 | 0 | 0 | 0 | 0 |
| **Total** | **98** | **3** | **86** | **86** | **85** |

All coverage counts agree with the accepted investigation, including 88 potential heatmap entries when the three exact durations are included. A local comparison checked all 45 ledger entries against production semantic output for cutoff, input, first and last projected output, accounting line, elapsed time and eligibility. The implementation uses the projected endpoint described in the investigation. In the private sample, 41 first-output times increased by 1–14 ms and the median increased from 4.2295 s to 4.236 s. The accounting times matched throughout. [Accepted investigation and ledger](../tasks/archive/2026-12-13-response-intervals.md)

| Private round | Input | First projected output | Accounting | To first output | To accounting | Qualification |
|---|---:|---:|---:|---:|---:|---|
| 7 | — | — | 54 | — | — | No sampled history |
| 27 | 212 | 215 | 217 | 35.645 s | 60.929 s | Eligible. Last output preceded accounting by 23 ms |
| 38 | 312 | 315 | 316 | 5.425 s | 35.929 s | Excluded. Accounting followed the only output by 30.504 s |
| 39 | 318 | 321 | 325 | 1.876 s | 45.119 s | Eligible. Long output span and a 51 ms accounting gap |

## Verification

- Across all seven imports, finalized and line-by-line imports produced identical semantic data, Execution and all 98 Context projections. Activity IDs remained resolvable at each incremental step. A comparison with `86ec337` matched Execution, Context, activity IDs, qualified durations and native timing fields.
- Regression tests exercise missing and incompatible clocks, parallel and orphaned results, intervening input inside and outside the cutoff, usage-first rounds, delayed accounting across compaction, duplicate accounting, ambiguous ownership, recorded zero and playback at all eight speeds.
- A fresh Windows export of `11024cf` passed `cargo fmt --all -- --check`, `cargo clippy --offline --locked --all-targets --quiet -- -D warnings` and `cargo test --offline --locked --all-targets --quiet`. The clean suite passed 177 library and three main tests. All three opt-in private reference tests passed separately.
- Test-backend rendering passed at 84 and 36 columns. Manual terminal review and other platforms remain unverified.
