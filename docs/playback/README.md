# Recorded-session playback and Live Detail

Opening a recording shows the complete static session. Click **** to replay from the first native record. The same button becomes **** and pauses both record delivery and text reveal. Resume continues at the paused position. At EOF the importer finalizes the session, finishes any partial text and stops. Click **** again for another pass. Playback never launches a harness or monitors the file.

| Global bottom bar | Action |
|---|---|
|  | One speed slower |
|  or  | Start, resume or pause |
|  | One speed faster |
| Current speed | Reset to 1.0 without changing the play state |

The speeds are 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0 and 32.0. The end buttons dim at their limits. The demo and sessions without a recording have disabled controls. If the bar is hidden, enable **Bottom bar** in Settings. For missing font glyphs, set `GEVH_ASCII=1` before launching. The compact buttons use `<`, `>` or `||`, and `+`. This fallback also applies with `TERM=dumb` or a non-single-cell icon width. Terminal applications cannot reliably detect missing font characters.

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

Each pass through the event loop processes up to 64 due lines or stops after crossing 256 KiB, keeping an individual record intact. Large simultaneous bursts may span multiple frames. Any remaining due records keep their original deadlines. Files are read at load time, so opening very large recordings can take additional time and memory.

Detail uses **simulated streaming** only after the content arrives. When the same observation gives duration and time to first token, their positive difference sets the approximate text reveal span. Otherwise `GEVH_REVEAL_CPS` sets the rate in grapheme clusters per playback second, defaulting to 60. Tool and shell output advances by 16 clusters per 45 ms, and diffs advance one line per 65 ms. The first unit appears immediately. A reveal completes by six playback seconds or EOF. Visible unfinished content requests frames about every 33 ms, so faster playback batches more units per frame. No animation queue delays the next record. Metadata and historical Context inputs remain available in full as soon as recorded.

## Rendered examples

These 112 × 24 Ratatui frames use the [Codex fixture](../../tests/fixtures/codex.jsonl), a controlled clock and 10 graphemes per second. They show recorded fixture content only. The test `cargo test --lib rendered_playback_states -- --nocapture` prints the three playback states in text.

### Static inspection

The counter shows 169 activities. Detail follows the first brick.

![Static Execution with Live off and the global play button](playback-static.png)

### Playing at 1.0

At 7.367 playback seconds, Live shows the first four letters of the progress message. The selected brick remains at position 1.

![Execution showing eight observed activities and a partially revealed message](playback-playing.png)

### Paused with 2.0 selected

The text and activity count have frozen. The speed has changed and the play button occupies the same cells.

![Paused playback at the same observation with 2.0 selected](playback-paused.png)

### Resumed in Context

At 9.233 playback seconds the first usage observation has arrived. Live is showing the tool arguments while Context shows the round and its recorded input count. The tool result is still unknown.

![Context with 21.1k input tokens and the live tool input](playback-context.png)

## Manual verification

Run from the repository root in PowerShell. Use a Nerd Font and a terminal at least 112 columns wide and 24 rows high for the first check.

```powershell
cargo build --release --locked
$env:GEVH_REVEAL_CPS = '10'
.\target\release\gevh.exe --session codex tests/fixtures/codex.jsonl
```

1. Check the static counter and controls. If a saved layout hides Detail, split with Alt+L and select D. Enable Live, then start playback. Look for the early progress message around seven seconds. Pause mid-word, change speed, wait and resume. Click the number to return to 1.0.
2. Follow the first tool through its result. At 0.25, compare its call with the later usage shown in Context. Inspect the model dot and Metadata. Pin the tool to watch the result arrive without switching targets. Toggle Live twice to return to the manual selection.
3. At 16.0 or 32.0, try all four sizes with **t**. Switch walls, pan Context with middle drag and Shift+arrows, narrow the pane and check the right-edge count. Live should continue without recentering the wall.
4. Split or replace both panes and resize the terminal. Open a shell with Ctrl+R and type `echo playback`. Check that the controls stay visible and shell output appears. Pause, select text in Detail and check the clipboard in a terminal supporting OSC 52.
5. At EOF, compare the 169 activities and 42 model rounds with the original import. Play again and check that later records disappear. Quit and try the following shorter recordings.

```powershell
.\target\release\gevh.exe --session codex tests/fixtures/context-window.jsonl
.\target\release\gevh.exe --session codex tests/fixtures/window.jsonl
.\target\release\gevh.exe --session gev tests/fixtures/gev/need/events.jsonl
.\target\release\gevh.exe --session gev tests/fixtures/gev/direct/events.jsonl
```

Use 0.25 for the untimed compaction fixtures. Check the PLAN.md file target on the first call in context-window and compare inputs before and after compaction. The gev recordings cover only milliseconds and may finish in a single visible frame. Check the direct round and the retrieval between the two NEED rounds after EOF. To test fallback icons, set `$env:GEVH_ASCII = '1'` and reopen the Codex fixture.

Manual visual acceptance and independent evaluation are pending.
