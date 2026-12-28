# Execution colors and Detail timing

Press **F12**, switch to **Session** with Tab, then press **8** to switch Execution colors. **Rounds** is the default and keeps the existing group hues, shades and selection highlight. **Duration** colors imported Execution bricks and model dots by elapsed time. A selected brick uses a bright neutral fill and the theme’s dark ink. On a dot only the glyph and any outcome mark receive the fill. The timing row in Detail retains its actual color. Failure and cancellation still use distinct glyphs. Context keeps its origin hues.

## Appearance settings

Settings save to the existing platform configuration directory under `gevh/appearance.conf`. To adjust the scale, edit these entries while the application is closed.

```ini
color_profile=Duration
duration_thresholds_ms=[500, 2000, 5000, 10000, 15000, 30000]
```

The six positive integer upper bounds are in milliseconds and must increase strictly. Each bound belongs to the faster band. A missing or invalid list uses the entire default scale. A missing or unknown profile uses Rounds. The scale stays fixed across sessions and playback speeds.

| Default elapsed time | Color |
|---|---|
| 0 through 500 ms | Green |
| Above 500 ms through 2 s | Yellow-green |
| Above 2 through 5 s | Yellow |
| Above 5 through 10 s | Orange-yellow |
| Above 10 through 15 s | Orange |
| Above 15 through 30 s | Orange-red |
| Above 30 s | Red |
| Unavailable or excluded | Gray |

## Reading Detail

In either profile the leading Execution timing row uses the duration scale. Recorded zero is green. An activity’s [own supported duration](../tasks/archive/ACTIVITY-DURATION.md) comes first, including explicit bounds or a qualified inferred script wrapper. The wrapper, native shell and nested commands keep separate measurements.

**Call to result** measures the gap between one native call and one matching output after checking the call ID, event type, session, thread and turn. Recorded duration, explicit bounds and a qualified wrapper all take precedence. A delayed result may include waiting or delivery time. An explicitly scoped pair can span another turn. An unscoped result across a turn boundary, competing owners, partial or duplicate records, absent output, incompatible clocks and reversed endpoints stay unavailable. During replay the estimate can disappear if another result arrives. Accounting rows never supply these endpoints.

Across the six fixtures and the private recording, Duration coloring gained **43 activities**, rising from 252/368 to 295/368. The original [activity duration distribution](../tasks/archive/ACTIVITY-DURATION.md) excludes response estimates.

| Recording | Before | After | Added |
|---|---:|---:|---:|
| Codex fixture | 111/169 | 152/169 | 41 |
| Two window fixtures | 0/21 | 0/21 | 0 |
| gev direct, need and broken | 4/7 | 4/7 | 0 |
| Private Codex reference | 137/171 | 139/171 | 2 |

The reference added 29 ms for `request_user_input_async` and 20.024 s for `sleep`. The 29 ms measures the recorded tool response. It cannot establish when the user replied.

Some model dots lack an exact request duration. Their **Response** estimate runs from the last eligible sampled input to the correlated accounting observation. The UTC range shows those endpoints. **First output observed** can include hidden reasoning and does not establish when the first token arrived. A measurable but [uncertain interval](../tasks/archive/MODEL-RESPONSE-TIMING.md) stays gray and carries a warning. Metadata preserves own duration availability, source, observation span, cutoff and projection evidence. Neither playback nor simulated text reveal supplies timing.

## Same recording in both profiles

These are Ratatui test-backend cells from one private recording, arranged for comparison. Both walls show all 171 activities at 84 columns with the first model dot selected. The four density samples show the selected async tool. The Detail excerpts omit content and controls. Font rendering depends on the terminal.

![Rounds and Duration with the first dot selected, four tool selection sizes and eight Detail examples](duration-profile.svg)

Round 7 lacks sampled history. Round 27 takes 60.929 s and round 39 takes 45.119 s, both red. Round 38 measures 35.929 s but includes a 30.504 s gap after the last observed output. Its dot and Response row are gray. The eligibility rule is independent of the six color boundaries.

## Manual acceptance

Open `gevh --session codex tests/fixtures/codex.jsonl` with Session and Detail visible. The excerpts below are from TestBackend frames of that fixture.

1. Switch profiles several times with **F12 → Session → 8**. Select bricks and dots at each size with **t**. Look for readable glyphs, unchanged neighboring colors and intact Detail and status text before and after resizing.
2. In Context, select round 03, input 11. Switch to Execution and back. The tool owns the result and the same retained occurrence should return. Pin it and select a different round. The selected round’s session time and the result’s source time remain distinct.

```text
Session · 22/169 (13%) · 00:00:28 / 00:11:09
Round 03 · input 11 · custom_tool_call_output · line 24
Origin interval 02 · Inferred · first seen 00:00:11
Retained · Inferred · also in round 02
```

3. In Execution, enable Live and start playback. Pause around seven seconds. At 7.367 seconds the eighth activity is the latest observed item. Pin it, resume, and check that the denominator grows while the selected clock stays fixed. Narrow Detail to put the clocks on a second line.

```text
#8 Progress  done
Duration · 682 ms
Observed · 8/8 (100%) · 00:00:07 / 00:11:09
```

At EOF the same pinned item shows `Session · 8/169 (5%) · 00:00:07 / 00:11:09`. See [playback timing](playback/README.md#session-progress) for missing clocks and adjusted gaps.

## Timing semantics

An activity's own duration uses the strongest evidence available, in this
order: a recorded duration (including zero), explicit start and completion
times for the same activity, then a qualified inferred script wrapper.
Reversed bounds fail rather than clamp. Call-to-result pairing and the
model **Response** estimate are weaker, inferred intervals: the response
interval runs from the latest eligible sampled input observation to the
round's correlated accounting observation, and **First output observed**
uses the earliest associated projected output. Both can include dispatch,
queueing, streaming and recorder delays, and neither establishes exact
request duration or first-token time. An unknown newer input, ambiguous
call or accounting ownership, partial or duplicate records, absent output,
incompatible clocks or reversed endpoints leave an interval unavailable; a
measurable but uncertain interval stays gray with a warning and is excluded
from Duration coloring. Playback speed, observation intervals and text
reveal never supply timing, and overlapping activity durations must not be
summed to estimate session time. The evidence and coverage measurements
behind these rules are archived in
[activity duration](../tasks/archive/ACTIVITY-DURATION.md) and
[model response timing](../tasks/archive/MODEL-RESPONSE-TIMING.md).
