# Model response intervals

- Outcome — Done. 44 of 45 private rounds support an inferred response interval. None has an exact request duration.
- What changed — This local report documents the evidence for each round and compares all six fixtures. Production code is unchanged.
- How — Checked reconstructed inputs and outputs against native records, ran seven synthetic checks and passed 41 repository tests offline.
- Left over — I recommend coloring 43 private rounds. Round 7 lacks sampled inputs and round 38 has an unexplained 30.504 s gap. The thresholds remain provisional. No paid requests or commits.

## What a dot could mean

The private median was **7.4405 s from the last sampled input observation to response accounting** and **4.2295 s to the earliest associated output observation**. The first measures the observed wait through accounting. The second includes time spent producing the first recorded item, which can be hidden reasoning. Neither measures model execution, time to first token or time to first visible text. Both can include dispatch, queueing, streaming, retries, buffering and recorder delays.

### Coverage

Each round contributes once to the first three timing categories, with own duration taking precedence. “First” counts independently calculable Codex output intervals. “Color” counts model dots with an own duration or the conservative fallback proposed below.

| Source | Rounds | Exact | Inferred to accounting | Neither | First | Color |
|---|---:|---:|---:|---:|---:|---:|
| Private Codex | 45 | 0 | 44 | 1 | 44 | 43 |
| codex.jsonl | 42 | 0 | 42 | 0 | 42 | 42 |
| window.jsonl | 2 | 0 | 0 | 2 | 0 | 0 |
| context-window.jsonl | 4 | 0 | 0 | 4 | 0 | 0 |
| gev/direct | 1 | 1 | 0 | 0 | — | 1 |
| gev/need | 2 | 2 | 0 | 0 | — | 2 |
| broken.jsonl (gev) | 2 | 0 | 0 | 2 | — | 0 |
| Fixtures alone | 53 | 3 | 42 | 8 | 42 | 45 |
| All | 98 | 3 | 86 | 9 | 86 | 88 |

“Exact” means a recorded request duration or valid explicit request bounds at the source’s precision. The three gev requests have recorded durations. There are no extra exact cases from bounds alone. With the conservative filter, **43 private inferred intervals and 2 unavailable for color** become **85 inferred and 10 unavailable** across all imports, alongside the 3 exact ones.

### Distributions

All times below are **milliseconds**. Linear interpolation at sorted rank `(n − 1) × p`, as in [the operation study](../docs/ACTIVITY-DURATION.md). Missing observations are excluded. Alternative endpoints and the filtered subset describe the same rounds and are never added together.

| Sample and endpoint | n | Min | Median | P75 | P90 | P95 | Max |
|---|---:|---:|---:|---:|---:|---:|---:|
| Private → accounting | 44 | 2909 | 7440.5 | 14776.25 | 29184 | 35684.5 | 60929 |
| Private → accounting, excluding R38 | 43 | 2909 | 7026 | 13968 | 27286 | 33792.3 | 60929 |
| Private → earliest linked output | 44 | 1867 | 4229.5 | 5588.5 | 7422.6 | 10936.7 | 35638 |
| Private → first Round.outputs row | 44 | 1876 | 4236 | 5596.75 | 7433.6 | 10948.55 | 35645 |
| codex.jsonl → accounting | 42 | 4283 | 7356.5 | 8220 | 13035.4 | 16794.45 | 35908 |
| codex.jsonl → earliest linked output | 42 | 4265 | 6479.5 | 7538.75 | 8192.3 | 8626 | 16927 |
| codex.jsonl → first Round.outputs row | 42 | 4265 | 6481 | 7543.75 | 8192.3 | 8628.15 | 16927 |
| Both → accounting | 86 | 2909 | 7356.5 | 10573.5 | 19076.5 | 33032.25 | 60929 |
| gev recorded requests | 3 | 1 | 3 | 3 | 3 | 3 | 3 |
| Private tool wrappers, inferred | 37 | 1400 | 2900 | 5700 | 10240 | 10300 | 11700 |
| Private shell, recorded | 41 | 1147.317 | 1429.612 | 4132.622 | 10567.604 | 15827.903 | 20070.284 |
| codex.jsonl shell, recorded | 58 | 1222.659 | 2042.171 | 4557.398 | 8198.688 | 33025.273 | 58692.919 |

There are no inferred values to summarize for the other five fixtures. Two private tools and all 44 fixture tools lack their own duration. The 37 wrapper measurements are estimates. All 99 shell durations are recorded. The private model median exceeds both tool and shell P75. A long shell command can still be as slow as the longest response interval. Overlapping tasks and nested command chunks must never be summed.

## Evidence and calculation

I built the current `inspect` binary offline, read its finalized Execution and numbered Context projections and joined occurrence lines to native JSONL locally. Line numbers are one-based. The ledger uses relative milliseconds and omits payloads, paths and native identifiers.

1. Use [State::round](../src/session/codex.rs) and [Round](../src/session/model.rs) for ownership. Match session, thread, compatible turn and window, then native response identity where available. In the two timed Codex captures, usage provides 45 and 42 distinct response IDs respectively. The outputs lack response IDs. The reducer correlates each group to unique compatible accounting by exclusion, cutoff and turn. This is an inferred association. Private passthrough turn IDs agreed with the selected inputs at the cutoff and all associated outputs.
2. Require evidence of a fresh input in the active history. For every timed group I verified that input sequences were exactly 1 through the cutoff and that every sibling output carried the same cutoff. Prior outputs remain context. Use the latest observed eligible member of the sampled inputs, including instructions, configuration, user messages and uniquely matched tool results. In this sample it was always the highest included sequence. Do not take a maximum over the entire file or carry a previous turn’s answer forward as the new trigger.
3. Subtract that input’s top-level `timestamp` from the correlated `token_usage_record.timestamp`. Separately subtract it from the earliest observation of an associated output. For the latter, include a preceding `item_completed` only if the native item ID, kind and turn link it uniquely to a round output. Otherwise use the earliest linked `response_item`. The table also gives distributions using only the existing output projection, which is simpler to implement.
4. Validate chronology and attribution separately for each metric. Missing or invalid required times, a reversal among relevant observations, incompatible clocks, ambiguous competing groups, unresolved calls or an unknown newer input at the boundary invalidate that estimate. Do not sort away a reversal, clamp it to zero or silently substitute an older input. Equal timestamps may mean zero at recorder resolution. Unrelated observations need no timestamp. Both timed files had monotone record clocks and no missing record timestamps.

### Native timing inventory

- **Inputs.** Private L1 carries base instructions at offset zero. L3–7 and L8 are initial history, followed by user L12. All 24 developer, 7 user and 39 tool-result history rows appear in the ledger. The 44 starts split into 6 user, 18 developer and 20 tool-result rows. The fixture starts split into 1 configuration update, 11 developer and 30 tool-result rows. Context membership is reconstructed partial history. The actual outbound Codex envelope is unavailable.
- **Items.** All 33 private reasoning and 16 assistant outputs matched unique completed items by ID, type and turn. The first observation came from 33 reasoning completions, 8 assistant completions and 3 calls. All 14 fixture reasoning and 5 assistant items matched too. Item `started_at_ms` and `completed_at_ms` describe item lifetimes. Their containing record times describe observation. L24 is an unmatched zero-length AgentMessage. None of six UserMessage completion IDs matches a private user history ID. The L51 Extension diagnostic concerns a separate operation. None supplies a model boundary.
- **Other clocks.** Nested `internal_chat_message_metadata_passthrough.create_time` is present on 23 developer, 7 user, 39 result, 16 assistant and 39 call rows, absent on reasoning. Relative to record time, one call was created 42.245 s earlier and another 90 ms later after rounding. Avoid mixing these clocks. L2/172/196/295 open turns. L170/194/293/382 report turn start, completion and duration. Their turn-level first-token values are 3270/1564/4830/3498 ms respectively. These fields cover four turns. No request start, end, elapsed, first-token or server latency field appeared on individual Codex usage records. Token totals, `token_count`, ordinals, world state and playback timing supply no such bounds.

## Cases that change the answer

- **First request.** R1 sampled through 7. L12 at 15:15:36.864 UTC to L17 at 15:15:39.773 gives 2909 ms. L14 at 15:15:38.998 gives 2134 ms to first observation. L15 gives 2136 ms through the projection. The assistant item itself lasted 573 ms. First requests R22, R25 and R36 start from L174, L198 and L298, excluding idle gaps between turns.
- **Sequential and parallel work.** L16’s result L19 anchors R2 through L25. L23’s result L26 anchors R3 through L29. In R12, L87 at 15:18:17.831 is superseded by sampled instruction L89 at 17.860, giving 8393 ms to L95. In `codex.jsonl` R22, result L162 → usage L171 is 9030 ms. Concurrent shell completions L164–167 are outside the input set. Starting at L167 would give only 2236 ms. For multiple distinct calls, join results by scoped call ID, use the latest included result or later sampled instruction, and ignore outstanding or excluded siblings. No timed real group here had two fresh results.
- **Usage first and user interruption.** R7 has only L54. Subtracting L52 would suggest 1292 ms but no output, cutoff or membership supports it. L56 arrives 11 ms after L54. L59/61/62 sample through 25, including L56, and belong to R8 with L63. A user beyond the cutoff must not reset an older round. If usage arrives first, wait for the eventual uniquely linked output and input set. Keep valid endpoints separate and flag reversed arrival order for color. Multiple plausible owners without disambiguation mean no estimate.
- **A long wait versus unexplained silence.** R27 L212 → L217 spans 60929 ms with first observation L214 at 35638 ms and last output L216 only 23 ms before accounting. R39 L318 → L325 spans 45119 ms despite first observation after 1867 ms. Its last call L324 is 51 ms before accounting. R38 L312 → L316 spans 35929 ms, but reasoning L314/315 is the only output and L315 → L316 alone spans 30504 ms. The gap could be unobserved work or delayed accounting. The records cannot distinguish them. Report the observed interval with a warning and withhold its color. L318 belongs to the next sample.
- **Compaction and duplicates.** Neither window fixture has timestamps. In `window.jsonl`, L2 replaces history, L4 samples it, L5–6 repeat the same response ID with differing usage, and L9 lacks a cutoff and accounting. Never use the last update as elapsed time by default. In `context-window.jsonl`, L9 replaces the old window and L10 sees only the replacement. A copied message has no new original input time. Require a clear new sampled trigger after replacement or a separately identified fresh retrieval. Keep delayed old-window evidence with its original round.
- **Retrieval.** In `gev/need` L5 is a recorded 0 ms retrieval after L3–4 and before L6–7. The second envelope includes four inputs. Respect the recorded 3 and 1 ms requests even though the request timestamp differences are 4 and 3 ms. Direct L3–4 likewise records 3 ms against a 4 ms difference. The gev response payload is only observed at request end. There is no separate streamed output observation here. In `broken.jsonl` L1 and L4 belong to different turns and have no times. L5 cannot bridge them.

## Recommendation for implementation

Keep three properties on the existing semantic path, with independent provenance.

1. **Activity duration** stays with `SemanticActivity::duration()` in [semantic.rs](../src/session/semantic.rs), retaining recorded, explicit same-activity bounds and qualified wrapper sources. Preserve zero. Never populate request bounds from Codex history or change duration totals.
2. **Response interval** is an optional model-only estimate attached to semantic model evidence. Supply input and accounting line references, cutoff, confidence or exclusion reason, and optional first-output interval with its endpoint kind. Reuse the reducer’s correlated round and line-indexed native observations. The semantic model’s recorded request messages alone do not contain reconstructed Codex membership. A first version can use the first projected output, labeled accordingly. Including earlier completions requires retaining the ID join for reasoning that the adapter currently skips.
3. **Native observations** keep `Timing.first_observed`, `last_observed` and the underlying event timestamps. The model activity’s own first row is often already output. Preserve item clocks separately in Metadata. In Detail show “Duration · Unavailable” and “Response interval · ≈2.909 s · Inferred, input to accounting” together for R1.

For the **Duration profile**, prefer an activity’s own qualified duration. Only a model lacking one may use a defensible input-to-accounting interval. Mark estimated dots in the legend and Detail, ideally with a distinct glyph or outline as well as color. Never substitute first output for missing accounting. Retain a neutral unavailable state. During playback compute from the current snapshot only, re-evaluate on late evidence or conflicts and never use future timestamps or playback speed. The UI should consume the semantic value and qualification without harness checks.

For a provisional quality check, flag accounting more than **1 s after the last associated output** and suppress the fallback when flagged, when accounting precedes output or when competing work makes attribution uncertain. This is a display heuristic. Across the other 85 pairs the maximum gap was 276 ms private and 175 ms fixture. The sole exception was 30504 ms. A large first-to-last output span alone is no reason to discard a round. Revisit this gate with more recordings.

**Use upper bounds of 500 ms, 2 s, 5 s, 10 s, 15 s and 30 s**, then one open band. This adds a 10 s split to the previous scale. It separates the cluster of model waits around 7 s from slower work while retaining sensitivity to short file operations and the long shell tail. Inclusive upper bounds, unrounded values. The prior 167 timed activities include the three exact gev requests and qualified wrappers, excluding nested chunks.

| Color basis | ≤0.5 s | >0.5–2 s | >2–5 s | >5–10 s | >10–15 s | >15–30 s | >30 s |
|---|---:|---:|---:|---:|---:|---:|---:|
| Existing durations | 8 | 90 | 34 | 19 | 8 | 4 | 4 |
| Private estimates eligible | 0 | 0 | 14 | 14 | 6 | 6 | 3 |
| Fixture estimates eligible | 0 | 0 | 3 | 33 | 3 | 2 | 1 |
| Combined, 252 of 368 activities | 8 | 90 | 51 | 66 | 17 | 12 | 8 |

The remaining 116 activities stay neutral. Including R38 would add one to the last band. Only one observed interval exceeds 60 s. Two timed Codex samples and tiny gev fixtures do not justify a separate band there.

## Verification and limits

- Built with `cargo build --offline --locked --bin inspect`. Inspected all 98 numbered projections. Checked sequence membership, shared output cutoffs, distinct accounting identities, call/result joins, item identity and time ordering for the two timed Codex files. Recounted bands from the local operation study’s nanosecond measurements.
- Seven local synthetic inspector checks covered reverse-order parallel results with a later user excluded or included, delayed accounting matched by explicit ID, usage before output, and a missing, backward or too-late final result time. These tested reconstruction and a local calculation only. Existing [session tests](../src/session/tests.rs) also cover ambiguous usage, late outputs and compaction.
- `cargo test --lib --offline --locked session:: --quiet` passed 39 with one opt-in test skipped. `cargo test --lib --offline --locked private_reference --quiet -- --ignored` then passed both opt-in tests. No UI, production implementation, network model calls or full build matrix. The proposed color gate and thresholds have no independent validation sample.

## Private round ledger

All times are milliseconds relative to L1, 15:15:35.336 UTC. Each entry uses line@observation offset. The cutoff is also the input count because every sampled prefix was contiguous. Inputs show only newly introduced developer instructions (D), user history (U) and tool results (T) since the preceding evidenced group. The last entry supplies the start. Earlier inputs and prior outputs remain members through the stated cutoff. A dash means missing evidence. R7 leaves the prior history intact.

R and A give the completion record line followed by native reasoning or assistant item start–end offsets. First gives the earliest linked record observation. Outputs lists all projected response item lines in order. Usage is the correlated accounting observation. The last two columns give elapsed times from the selected input. R38 is included for inspection only.

| Round | Cutoff | New inputs | Item bounds | First | Outputs | Usage | To first | To usage |
|---:|---:|---|---|---|---|---|---:|---:|
| 1 | 7 | D3@56, D4@56, D5@56, D6@56, D7@56, U8@56, U12@1528 | A14 3089–3662 | 14@3662 | 15, 16 | 17@4437 | 2134 | 2909 |
| 2 | 10 | T19@6037 | R21 7891–8863 | 21@8863 | 22, 23 | 25@9845 | 2826 | 3808 |
| 3 | 13 | T26@9848 | — | 28@13206 | 28 | 29@13236 | 3358 | 3388 |
| 4 | 15 | T31@14727 | — | 33@19973 | 33 | 34@20090 | 5246 | 5363 |
| 5 | 17 | T36@21532 | R38 23479–23891 | 38@23891 | 39, 40 | 41@25504 | 2359 | 3972 |
| 6 | 20 | T43@27252 | R45 29179–29732 / A47 29749–31482 | 45@29732 | 46, 48, 49 | 50@31648 | 2480 | 4396 |
| 7 | — | — | — | — | — | 54@52924 | — | — |
| 8 | 25 | T52@51632, U56@52935 | R58 54610–55093 / A60 55109–56050 | 58@55093 | 59, 61, 62 | 63@58321 | 2158 | 5386 |
| 9 | 29 | T65@59873 | R67 61650–64987 | 67@64987 | 68, 69 | 70@77884 | 5114 | 18011 |
| 10 | 32 | T72@79433 | R74 81746–83830 | 74@83831 | 75, 76 | 77@113732 | 4398 | 34299 |
| 11 | 35 | T79@123003 | R81 124618–129146 / A83 129154–130150 | 81@129146 | 82, 84, 85 | 86@152235 | 6143 | 29232 |
| 12 | 40 | T87@162495, D89@162524 | R91 164119–165972 | 91@165972 | 92, 94 | 95@170917 | 3448 | 8393 |
| 13 | 44 | T97@173751, D99@173771 | R101 175411–176533 | 101@176533 | 102, 103 | 104@181734 | 2762 | 7963 |
| 14 | 48 | T106@186151, D108@186168 | R110 187732–191733 | 110@191733 | 111, 112 | 113@200999 | 5565 | 14831 |
| 15 | 51 | T115@202761 | R117 206293–206774 / A119 206786–209063 | 117@206774 | 118, 120, 121 | 122@210616 | 4013 | 7855 |
| 16 | 56 | T124@214059, D126@214081 | R128 215413–221524 | 128@221524 | 129, 130 | 131@222803 | 7443 | 8722 |
| 17 | 59 | T134@225682 | — | 136@230143 | 136 | 137@230171 | 4461 | 4489 |
| 18 | 62 | T139@234097, D141@234115 | R143 237159–239136 | 143@239136 | 144, 145 | 146@239755 | 5021 | 5640 |
| 19 | 65 | T148@244265 | R150 246205–247149 | 150@247149 | 151, 152 | 153@248884 | 2884 | 4619 |
| 20 | 69 | T155@251789, D157@251808 | R159 254424–254772 | 159@254773 | 160, 161 | 162@255430 | 2965 | 3622 |
| 21 | 72 | T164@256795 | A166 261144–262852 | 166@262852 | 167 | 168@262858 | 6057 | 6063 |
| 22 | 74 | U174@280331 | A176 281841–282589 | 176@282590 | 177, 178 | 179@285161 | 2259 | 4830 |
| 23 | 77 | T181@286479 | R183 288160–288849 | 183@288849 | 184, 185 | 186@290470 | 2370 | 3991 |
| 24 | 80 | T188@291792 | A190 293350–296932 | 190@296932 | 191 | 192@296942 | 5140 | 5150 |
| 25 | 82 | U198@345199 | A200 349977–350857 | 200@350858 | 201, 202 | 203@354185 | 5659 | 8986 |
| 26 | 85 | T205@355793 | R207 359860–367324 | 207@367324 | 208, 209 | 210@368971 | 11531 | 13178 |
| 27 | 88 | T212@370232 | R214 398314–405870 | 214@405870 | 215, 216 | 217@431161 | 35638 | 60929 |
| 28 | 92 | T218@441436, D220@441541 | R223 443703–445362 | 223@445362 | 224, 225 | 226@448567 | 3821 | 7026 |
| 29 | 96 | T228@450065, D230@450083 | R232 453656–455418 / A234 455440–456661 | 232@455418 | 233, 235, 236 | 237@458618 | 5335 | 8535 |
| 30 | 100 | T239@460131 | R241 463286–467500 | 241@467500 | 242, 243 | 244@489203 | 7369 | 29072 |
| 31 | 104 | T245@499412, D247@499437 | R249 501481–506812 | 249@506812 | 250, 252 | 253@514195 | 7375 | 14758 |
| 32 | 108 | T255@521068, D257@521086 | R259 523322–525146 | 259@525147 | 260, 261 | 262@537383 | 4061 | 16297 |
| 33 | 112 | T264@539032, D266@539050 | R268 545817–546618 / A270 546636–547676 | 268@546619 | 269, 271, 272 | 273@549844 | 7569 | 10794 |
| 34 | 117 | T275@561552, D277@561572 | R279 563803–564540 | 279@564540 | 280, 281 | 282@566944 | 2968 | 5372 |
| 35 | 121 | T285@571703, D287@571726 | A289 575098–576471 | 289@576471 | 290 | 291@576480 | 4745 | 4754 |
| 36 | 124 | D296@716116, U298@717557 | A300 719546–719988 | 300@719988 | 301, 302 | 303@721806 | 2431 | 4249 |
| 37 | 127 | T305@723497 | R307 725496–739692 | 307@739692 | 308, 309 | 310@740847 | 16195 | 17350 |
| 38 | 130 | T312@742334 | R314 744470–747745 | 314@747745 | 315 | 316@778263 | 5411 | 35929 |
| 39 | 132 | U318@778272 | R320 779817–780139 / A322 780156–780886 | 320@780139 | 321, 323, 324 | 325@823391 | 1867 | 45119 |
| 40 | 136 | T327@832406 | R329 835507–835805 | 329@835805 | 330, 331 | 332@838035 | 3399 | 5629 |
| 41 | 140 | T333@848195, D335@848222 | R338 852700–855292 | 338@855293 | 339, 340 | 341@860186 | 7071 | 11964 |
| 42 | 144 | T342@870327, D344@870349 | R346 872206–872575 / A348 872583–874620 | 346@872575 | 347, 349, 351 | 352@881123 | 2226 | 10774 |
| 43 | 149 | T354@886772, D356@886791 | R358 890368–892221 | 358@892221 | 359, 360 | 361@906933 | 5430 | 20142 |
| 44 | 153 | T364@912346, D366@912364 | R368 914302–914507 | 368@914507 | 369, 370 | 371@917026 | 2143 | 4662 |
| 45 | 157 | T374@922768, D376@922788 | A378 925332–926453 | 378@926453 | 379 | 380@926459 | 3665 | 3671 |

## Original request

# Model response interval investigation

The activity-duration implementation is satisfactory, but all Codex model rounds currently display Duration unavailable.

This substantially limits the usefulness of the proposed duration heatmap.

Investigate whether existing native timestamps and reconstructed model-round relationships can provide useful inferred response intervals.

## 1. Inspect native timing evidence

For each model round in the private reference recording, identify available:

- User and instruction timestamps.
- Relevant tool-result timestamps.
- Sampling cutoffs and input membership.
- Reasoning and assistant item start/completion timestamps.
- First associated model output observation.
- Response accounting timestamp.
- Any overlooked native request timing fields.

Distinguish actual execution timestamps from record observation timestamps.

## 2. Evaluate inferred response intervals

Investigate deriving an interval between the latest relevant input observation and the correlated response accounting observation.

Use existing round relationships, input membership and native identities.

Do not blindly subtract adjacent record timestamps.

Account for:

- First inference in a turn.
- Sequential and parallel tools.
- Multiple tool results.
- Retrieval and compaction.
- Usage-first rounds.
- Intervening user input.
- Delayed accounting.
- Missing and nonmonotonic timestamps.
- Ambiguous attribution.

Where supported, also calculate the interval from input observation to the first associated output observation.

Do not claim that either measurement represents exact model execution time.

## 3. Report coverage and distributions

For the 45 private model rounds and existing fixtures, report:

- Number with exact duration.
- Number with a defensible inferred response interval.
- Number remaining unavailable.
- Minimum, median, P75, P90, P95 and maximum inferred intervals.
- Representative source-line references demonstrating the calculation.
- Cases where inference would be misleading.

Compare the inferred model intervals against existing tool and shell duration distributions.

Recommend revised duration heatmap thresholds that account for both model response intervals and recorded operation durations.

## 4. Recommend implementation

Evaluate exposing three independent timing properties:

- Recorded or explicitly derived activity duration.
- Inferred model response interval.
- Native observation timestamps.

Recommend how the future Duration color profile could use the response interval as a qualified fallback for model dots.

Preserve exact duration and inferred response intervals as distinct metrics.

Do not modify production code yet.

Keep private contents local. No paid model requests.

Stop after the investigation and report.
