# Execution colors and Detail timing

Press **F12**, switch to **Session** with Tab, then press **8** to switch Execution colors. **Rounds** is the default and keeps the existing group hues, shades and selection highlight. **Duration** colors imported Execution bricks and model dots by elapsed time. The selection underline leaves the timing color in place. Failure and cancellation still use distinct glyphs. Context keeps its origin hues.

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

In either profile the leading Execution timing row uses the duration scale. Recorded zero is green. An activity’s [own supported duration](ACTIVITY-DURATION.md) comes first, including explicit bounds or a qualified inferred script wrapper. The wrapper, native shell and nested commands keep separate measurements.

Some model dots lack an exact request duration. Their **Response** estimate runs from the last eligible sampled input to the correlated accounting observation. The UTC range shows those endpoints. **First output observed** can include hidden reasoning and does not establish when the first token arrived. A measurable but [uncertain interval](MODEL-RESPONSE-TIMING.md) stays gray and carries a warning. Metadata preserves own duration availability, source, observation span, cutoff and projection evidence. Neither playback nor simulated text reveal supplies timing.

## Same recording in both profiles

These are Ratatui test-backend cells from one private recording, arranged for comparison. Both walls show all 171 activities at 84 columns with the first model dot selected. The Detail excerpts omit all content and controls. The typeface and underline rendering depend on the terminal.

![Rounds and Duration with selected first dot, shell, wrapper and five model timing examples](duration-profile.svg)

Round 7 lacks sampled history. Round 27 takes 60.929 s and round 39 takes 45.119 s, both red. Round 38 measures 35.929 s but includes a 30.504 s gap after the last observed output. Its dot and Response row are gray. The eligibility rule is independent of the six color boundaries.
