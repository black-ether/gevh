- Outcome — Done locally in three commits. Ready for manual visual acceptance.
- What changed — F12 → Session → 8 switches between Rounds and Duration. Detail leads with color-matched timing. [Rendered comparison](../docs/duration-profile.svg) and [configuration](../docs/DURATION-PROFILE.md).
- How — Reused semantic timing and eligibility. Formatting, strict Clippy, 183 clean Windows tests and three private checks passed.
- Left over — Manual terminal review and other platforms remain unverified. I kept the Detail timing color in both profiles. Unrelated edits were preserved. No paid requests.
- Binary size — 2,304,512 → 2,306,048 bytes on Windows with cargo build --release --bin gevh.

# Duration profile

Agent: Codex
Completed: 2026-12-13T19:10:49+08:00
Started: 2026-12-13T19:00:36+08:00

## Plan

1. Add persistent Duration colors and selection to the Execution wall
2. Lead Execution Detail with qualified color-matched timing
3. Document Duration profiles and verify rendered timing comparisons

- [x] G1 settings, thresholds, wall, legend and selection
  - Where: src/app.rs, src/appearance.rs, src/execution.rs and src/ui.rs
  - Evidence: cargo test --lib duration_ passed all four tests including profile persistence, thresholds, selection and Context. Existing Rounds dot selection passed separately.
- [x] G2 compact timing, endpoints, uncertainty and Metadata
  - Where: src/execution.rs and src/ui.rs
  - Evidence: 15 imported_ and 13 execution::tests passed. Updated one old assertion to check the missing-sample reason in Metadata.
- [x] G3 rendered examples, private checks and regression suite
  - Where: src/app/playback_tests.rs, docs/DURATION-PROFILE.md and docs/duration-profile.svg
  - Evidence: Captured all 171 cells after increasing the test viewport from five to seven rows. Matched the colors of dots 1, 7, 27, 38 and 39 to Detail and checked the UTC endpoints against the rollout. The comparison includes a recorded shell and inferred wrapper.
  - Clean export of d74ac95 plus the playback regression passed cargo fmt --all -- --check, cargo clippy --offline --locked --all-targets --quiet -- -D warnings, cargo test --offline --locked --lib --quiet -- --ignored (3 private), then cargo test --offline --locked --all-targets --quiet (180 library and 3 main, including controls, Metadata, Follow, Live and pins).

## Original prompt

# Duration color profile and simplified timing presentation

The model response interval milestone is accepted within its verified scope.

Implement the configurable Duration color profile and simplify the timing presentation in Detail.

## G1 — Duration color profile

Add a Session color profile option:

- Rounds: existing hue grouping and luminosity.
- Duration: activity timing heatmap.

Keep Rounds as the default.

Integrate the profile with the existing appearance settings and persistence mechanism.

Apply Duration coloring to Execution mode only. Context retains its existing origin hues.

### Timing source

Reuse the existing semantic timing accessors.

Prefer:

1. The activity's own supported duration.
2. An eligible inferred response interval for model dots lacking their own duration.
3. Neutral gray when neither is available.

Do not introduce additional duration calculations.

Respect existing timing uncertainty and heatmap eligibility.

Never use playback intervals or simulated streaming duration.

### Color palette

Use seven ordered colors:

- Green.
- Yellow-green.
- Yellow.
- Orange-yellow.
- Orange.
- Orange-red.
- Red.

Reserve neutral gray for unavailable or ineligible timing.

Use these default upper boundaries:

500 ms, 2 s, 5 s, 10 s, 15 s and 30 s.

Values above 30 s use red.

### Configurable thresholds

Add the six thresholds to the existing appearance configuration.

Illustrative configuration:

duration_thresholds_ms = [500, 2000, 5000, 10000, 15000, 30000]

Follow the existing configuration syntax.

Requirements:

- Six positive, strictly increasing boundaries.
- Inclusive upper bounds.
- Preserve recorded zero.
- Reject malformed values safely and retain valid defaults.
- Document the configuration and its units.
- Do not automatically normalize thresholds against each session.
- Preserve configuration compatibility.

A dedicated threshold editor is unnecessary for now.

### Visual behavior

- Preserve all four brick densities.
- Preserve existing glyphs and inference dots.
- Maintain readable contrast across themes.
- Preserve failure and cancellation distinctions.
- Use a contrasting selection underline or equivalent in Duration mode.
- Do not replace the selected brick's heatmap color with green.
- Preserve existing green selection in Rounds mode.

Expose a compact color legend through existing appearance settings or help.

Explain that some model dots use qualified response intervals rather than exact request durations.

## G2 — Simplify timing in Detail

The current timing presentation exposes too much implementation terminology.

For model rounds with an inferred response interval, prefer a compact presentation such as:

Response · ≈3.808 s
First output observed · ≈2.830 s
15:15:41.373 – 15:15:45.181 UTC · Inferred

Requirements:

- Lead with the most useful available timing measurement.
- Use the corresponding duration-profile color for that measurement.
- Do not lead with Duration unavailable when a useful response interval exists.
- Preserve exact duration availability in Metadata.
- Preserve the approximation marker for inferred intervals.
- First observed output must not be presented as time to first token.
- Display the actual endpoints of the response interval.
- Do not confuse the activity's observation span with the response interval.
- Move technical accounting, projection, cutoff and source explanations into Metadata.
- Retain important uncertainty warnings in the primary Detail presentation.

For activities with their own supported duration, use a compact format:

Duration · 1.279 s

Qualify inferred wrapper timing where applicable.

When neither duration nor a response interval is available, retain a concise unavailable indication.

Do not add a large timing chart or another panel.

Preserve independent wrapper, shell and nested command measurements.

The timing value shown in Detail must agree with the value used for heatmap coloring.

## G3 — Verification

Verify:

- Rounds and Duration profile switching.
- Configurable threshold boundaries.
- Invalid and missing configuration values.
- Recorded zero versus unavailable timing.
- Eligible and excluded model response intervals.
- Private rounds 7, 27, 38 and 39.
- Correct absolute timestamp endpoints.
- Timing colors during incremental playback.
- Selection visibility across all four densities and themes.
- Unchanged Context origin hues.
- Configuration persistence.
- Existing Detail controls, Metadata, Follow, Live and pins.

Provide rendered comparisons of the same session using both color profiles.

Include representative Detail examples for:

- Recorded shell duration.
- Inferred model response interval.
- Inferred wrapper duration.
- Unavailable timing.
- Response interval excluded from heatmap coloring.

## Constraints

- No changes to timing reconstruction unless a concrete correctness defect is discovered.
- No timeline or seeking changes.
- No new ingestion architecture.
- No additional panels.
- No fabricated timing.
- Preserve unrelated workspace edits.
- No paid model requests.

Run focused regression tests, formatting, strict Clippy and one final clean local test suite.

Commit separately, update milestone documentation and stop for manual visual acceptance.
