# Recorded-session playback, seeking and Live Detail

Opening a recording shows the complete static session with the red playhead at the end. The timeline spans the workspace above the bottom bar, even when a shell replaces a pane. Only loaded recordings have a timeline. Click **** to replay from the first native record. The same button becomes **** and pauses both record delivery and text reveal. Resume continues at the paused position. At EOF the importer finalizes the session, finishes any partial text and stops. Click **** again for another pass. Playback never launches a harness or monitors the file.

| Timeline | Action |
|---|---|
|  | One speed slower |
|  or  | Start, resume or pause |
|  | One speed faster |
| Current speed | Reset to 1.0 without changing the play state |
| Track | Click to seek or drag to preview, then release to seek |
| ▼ | Hide the row and put ▲ at the right of the bottom bar |

The speeds are 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0 and 32.0. The end buttons dim at their limits. Collapsing the timeline preserves the position, speed and play state. Click **▲** to expand it. If the bottom bar is hidden too, use **F12 → Display → 4**. The `timeline` preference in `appearance.conf` defaults to true and is independent of the other bars. For missing font glyphs, set `GEVH_ASCII=1` before launching. The compact buttons use `<`, `>` or `||`, and `+`. This fallback also applies with `TERM=dumb` or a non-single-cell icon width. Terminal applications cannot reliably detect missing font characters.

## Seeking

The red dot shows elapsed recording time. The heavy line marks time already played and the thin line shows what remains. The two clocks show current and total time as `HH:MM:SS:MS` with three millisecond digits. Changing speed only affects how fast the playhead advances. A clock marked **≈** includes a fallback interval. At narrow widths the current clock takes priority over the total.

Click anywhere on the track or drag the dot in either direction. The recording freezes on press. Only the dot and current clock preview the destination. Release to commit, even outside the row. The first and last cells select the exact endpoints. Intermediate cells divide elapsed time evenly, so a wider terminal gives finer control.

- From static inspection, pause or EOF, a seek leaves playback paused. During play it resumes from the destination. Reaching the end always stops playback.
- Time zero includes every record due immediately. A zero-length recording is already at EOF. For tied observations, seeking includes the entire group.
- A backward seek that removes records replays the prefix into a fresh Ingestor. A forward seek appends intervening bytes to the open reader. Both use the cached recording and sidecars. EOF runs the ordinary finalizer.
- Execution, Context, both color profiles, usage and Live Detail use the resulting snapshot. Content already present appears in full. Later records resume normal text reveal. A surviving selection stays on its identity. An unavailable selection is clamped or cleared. Pins wait for their exact activity or input to reappear.

## Detail behavior

- **Follow** shows the selection in the current wall. [Selection follows established relationships](../context-wall/README.md) across Execution and Context. Each wall remembers its own scroll and density.
- **Pin** or **p** keeps the current activity or round input in this pane. On replay the pane waits until that identity is available. A late result updates the same tool.
- **Live** highlights the button and releases the pin. It prefers activities with explicit running evidence. Otherwise it follows the latest observed activity. A message or tool wins a tie with its enclosing model. A later accounting update to an existing round updates its dot without displacing the content. A newly observed usage-only round can still become the target. Click Live again to follow the selection, or pin the current Live target.

Live is local to each Detail pane. The wall stays where you pan it. An inference dot represents a model round. It makes no claim that generation is in progress.

### Session progress

**Session** shows the selected activity’s position in Execution order, the final count and the rounded activity percentage. **Observed** uses only the current snapshot during replay, including pauses. An observed 8/8 means the eighth activity is the latest of eight visible activities. More can arrive. At EOF the label returns to Session.

The two clocks show the first observation associated with that activity and the full scheduled recording length at 1×. They stay independent of playback speed, playhead and activity percentage. Times show whole seconds, with milliseconds for positive intervals under one second. A missing or backward observation shows **—**. A schedule that has already used a fallback gap carries **≈**. Without a loaded schedule both clocks are unavailable.

An input’s session position belongs to its selected model round. The **first seen** time on the Origin row belongs to the source record when established, including retained results. Request-local copies have unknown origins. [Rendered examples and manual checks](../DURATION-PROFILE.md#manual-acceptance)

## What the timing means

The app keeps the loaded JSONL and local gev sidecars in memory. Starting over discards the previous snapshot and feeds a fresh Ingestor. The same digest checks and normal reducer rules apply. A request's usage becomes visible at the accounting observation. Context inputs, links, status and coverage come from the current snapshot. The app never plays a command contained in a recording.

The monotonic clock scales adjacent observation intervals from RFC 3339 timestamps or epoch milliseconds in `timestamp` or `ts`. The first record is due immediately. Equal timestamps have zero separation. For a missing, invalid or backward interval the fallback is **250 ms**. The next pair is evaluated independently. These intervals describe the recorder's observations. Actual model execution and individual token timings may differ.

During ordinary playback each pass through the event loop processes up to 64 due lines or stops after crossing 256 KiB, keeping an individual record intact. Large simultaneous bursts may span multiple frames. Any remaining due records keep their original deadlines. Files are read at load time, so opening very large recordings can take additional time and memory.

Detail uses **simulated streaming** only after the content arrives. When the same observation gives duration and time to first token, their positive difference sets the approximate text reveal span. Otherwise `GEVH_REVEAL_CPS` sets the rate in grapheme clusters per playback second, defaulting to 60. Tool and shell output advances by 16 clusters per 45 ms, and diffs advance one line per 65 ms. The first unit appears immediately. A reveal completes by six playback seconds or EOF. Visible unfinished content requests frames about every 33 ms, so faster playback batches more units per frame. No animation queue delays the next record. Metadata and historical Context inputs remain available in full as soon as recorded.

## Rendered examples

These 112 × 24 Ratatui frames use the [Codex fixture](../../tests/fixtures/codex.jsonl), a controlled clock and 10 graphemes per second. They show recorded fixture content only. The test `cargo test --lib rendered_playback_states -- --nocapture` prints playing, paused, Context, preview, release and collapsed states in text.

### Static inspection

The counter shows 169 activities. Detail follows the first brick.

![Static Execution with Live off and the playhead at EOF](playback-static.png)

### Playing at 1.0

At 7.367 playback seconds, Live shows the first four letters of the progress message. The selected brick remains at position 1.

![Execution showing eight observed activities and a partially revealed message](playback-playing.png)

### Paused with 2.0 selected

The text and activity count have frozen. The speed has changed and the play button occupies the same cells.

![Paused playback at the same observation with 2.0 selected](playback-paused.png)

### Resumed in Context

At 9.233 playback seconds the first usage observation has arrived. Live is showing the tool arguments while Context shows the round and its recorded input count. The tool result is still unknown.

![Context with 21.1k input tokens and the live tool input](playback-context.png)

### Preview, release and collapse

In Duration, dragging to 40% moves the clock to 00:04:27:921. Live still shows the ninth activity from the original prefix.

![Time preview with the original nine activities](playback-preview.png)

On release, 71 activities have appeared. Tool 71 shows its full input. Its first observation at 00:03:23 stays distinct from the timeline clock.

![Duration after release with the new tool and its complete input](playback-sought.png)

Collapsing returns one row to the workspace. The expand button appears beside the session status.

![Collapsed timeline with the same selection and Live Detail](playback-collapsed.png)

## Seek latency

Windows release build, 112 × 24 split workspace, one warm-up cycle and 30 measured cycles per recording. Each cell gives median / p95 milliseconds. The benchmark times `App::seek` including ingestion, finalization when due, wall indexes, Live target and viewport updates. It excludes initial load, terminal drawing and mouse delivery. Percentages refer to scheduled time.

| Recording | EOF → 50% | 50% → 90% | 90% → EOF |
|---|---:|---:|---:|
| Codex fixture | 2.959 / 4.823 | 2.344 / 3.983 | 1.216 / 2.245 |
| gev direct | 0.029 / 0.086 | 0.010 / 0.033 | 0.008 / 0.013 |
| gev NEED | 0.079 / 0.112 | 0.058 / 0.098 | 0.016 / 0.025 |
| gev broken | 0.013 / 0.037 | 0.008 / 0.016 | 0.010 / 0.021 |
| Private Codex reference | 12.928 / 16.601 | 3.698 / 5.453 | 2.306 / 4.448 |

These measurements support keeping the existing in-memory capture and prefix replay. Larger recordings may take longer. To repeat with the private Codex reference available locally, set `GEVH_REFERENCE` to its path and run `cargo test --release --lib measure_seek_latency -- --ignored --nocapture`. The benchmark reports only labels and durations.

## Manual verification

Run from the repository root in PowerShell. Use a Nerd Font and a terminal at least 112 columns wide and 24 rows high for the first check.

```powershell
cargo build --release --locked
$env:GEVH_REVEAL_CPS = '10'
.\target\release\gevh.exe --session codex tests/fixtures/codex.jsonl
```

1. Check the red dot at EOF. Click the middle of the track. Drag to the beginning and back. Check that only the preview changes until release. At time zero Codex has no selectable activities yet. Seek to the end again.
2. Start playback, increase speed and click ▼. After several seconds click ▲ and check that time advanced at the chosen speed. Collapse and relaunch to verify persistence. Toggle the setting with F12 → Display → 4, including with the bottom bar hidden.
3. Check the static counter and controls. If a saved layout hides Detail, split with Alt+L and select D. Enable Live, then start playback. Look for the early progress message around seven seconds. Pause mid-word, change speed, wait and resume. Click the number to return to 1.0.
4. Follow the first tool through its result. At 0.25, compare its call with the later usage shown in Context. Inspect the model dot and Metadata. Pin the tool to watch the result arrive without switching targets. Toggle Live twice to return to the manual selection.
5. At 16.0 or 32.0, try all four sizes with **t**. Switch walls, pan Context with middle drag and Shift+arrows, narrow the pane and check the right-edge count. Live should continue without recentering the wall.
6. Split or replace both panes and resize the terminal. Open a shell with Ctrl+R and type `echo playback`. Check that the controls stay visible and shell output appears. Pause, select text in Detail and check the clipboard in a terminal supporting OSC 52.
7. At EOF, compare the 169 activities and 42 model rounds with the original import. Play again and check that later records disappear. Quit and try the following shorter recordings.

```powershell
.\target\release\gevh.exe --session codex tests/fixtures/context-window.jsonl
.\target\release\gevh.exe --session codex tests/fixtures/window.jsonl
.\target\release\gevh.exe --session gev tests/fixtures/gev/need/events.jsonl
.\target\release\gevh.exe --session gev tests/fixtures/gev/direct/events.jsonl
```

Use 0.25 for the untimed compaction fixtures. Check the Cargo.toml file target on the first call in context-window and compare inputs before and after compaction. The gev recordings cover only milliseconds and may finish in a single visible frame. Check the direct round and the retrieval between the two NEED rounds after EOF. To test fallback icons, set `$env:GEVH_ASCII = '1'` and reopen the Codex fixture.

Seek across a tool result with a pin active. Check that the result disappears before its arrival, then that the pin waits before the call. Switch between Execution and Context and compare Rounds and Duration. Try a 40-column terminal with ASCII controls. Verify the row updates without resizing.

Manual visual acceptance is pending.
