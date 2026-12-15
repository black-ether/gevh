# gevh (gev harness) — Session prototype

For ordinary shells, start `gevh` (or `cargo run --release`), press **Alt-L** for a terminal split, run `gev open Cargo.toml` and press **a**. Look for **Monitoring** in Session. Press Escape and then `q` to leave an unchanged file. **Session ended** remains visible until another recording attaches. Run the command again in the same shell to start a fresh session.

**Privacy.** Eligible shells and their descendants inherit a private temporary logging directory. gev recordings can contain prompts, files and answers and remain on disk. An existing `GEV_AI_LOG_DIR` or `ai.toml` logging destination disables automatic attachment. Only one recording can be live. See [pane discovery and conflicts](docs/SESSION-IMPORT.md#ordinary-terminal-panes).

Run `cargo run --release -- --gev Cargo.toml` to open an existing file in a managed gev pane. This runs `gev open Cargo.toml` with a private logging directory. The installed gev-editor extension needs environment inheritance. Press `a` in the editor to start logging. No model request is required to check attachment. The logs may include document text and prompts. See [managed gev](docs/SESSION-IMPORT.md#managed-gev) for storage, lifecycle and acceptance checks.

For a local Codex or gev recording, open `cargo run --release -- --session codex tests/fixtures/codex.jsonl` or `cargo run --release -- --session gev tests/fixtures/gev/need/events.jsonl`. Static inspection opens first. Use the timeline above the bottom bar to play or seek. Enable Live in Detail to follow newly observed activities. See the [rendered examples and manual guide](docs/playback/README.md).

## Run it

```sh
cargo run --release
```

Plain `cargo run` starts the synthetic demo. The package also includes the headless bench and session inspector.

```sh
cargo run --release                # live context demo; submit a request to start
cargo run --release -- --stress    # 5,000 events, everything already finished
cargo run --release --bin bench    # headless render-cost numbers (see Measurements)
cargo run --release -- --help      # usage, no terminal needed
```

Needs Rust ≥ 1.88 (`ratatui 0.30.2` sets `rust-version = 1.88.0`). Pins are copied from
`gev-editor` and are exact: `ratatui =0.30.2` (`crossterm_0_29`), `crossterm =0.29.0`,
`unicode-width =0.2.3`. Additional dependencies provide grapheme boundaries (`unicode-segmentation`), PTYs (`portable-pty`), terminal parsing (`vt100`), Markdown rendering
(`pulldown-cmark`), and Windows system APIs (`windows-sys`). See `Cargo.toml` and `Cargo.lock`.

### Keys (also on screen)

| key | action |
|---|---|
| `Ctrl+C` | copy an active selection, send interrupt to a focused terminal, or open the quit prompt |
| `Alt-L` | vertical split, with panes side by side |
| `Alt-J` | horizontal split, with panes stacked |
| `Alt-Z` | maximize the focused pane, tabs and all, over the workspace; press it again to restore the split |
| `Alt-↑` / `Alt-↓` | resize the focused pane by 2% (works even while a shell has focus) |
| drag the border | resize the two panes either side of it, including the Session |
| `Ctrl-G` | show the Session in the focused pane |
| `F12` | open Settings |
| `Ctrl-R` | open a new PTY tab using the shell that launched gevh |
| `Alt+W` | close the active tab in the focused pane (a Terminal tab terminates its process) |
| Right-click a tab | open its type dropdown, then click a type or press 1–5; `d` detaches the pane's active terminal, `t` lists detached terminals, `s` lists registered sessions |
| Shift-click `+` | restore hidden tabs in that pane |
| `Ctrl-W` | close the focused pane (its terminals detach) or open the quit prompt if it is the last pane |
| `Ctrl-←` / `Ctrl-→` | previous / next terminal tab |
| `Ctrl+Alt+Arrow` | move focus to the neighboring pane |
| `←` / `→` and `k` / `j` | select brick (up/down move by Session row, left/right by arrival order) |
| `Enter` | show the `D` detail tab for the selection |
| `o` | open the selected event's file with the OS opener |
| `Esc` | send Escape to a focused terminal, otherwise return to Session |
| `j`/`k` | on the `D` tab: scroll the fake context a line at a time |
| `Home` / `End` | jump to top / follow the newest |
| `PgUp` / `PgDn` | scroll the Session |
| `t` | cycle Small (default) → Large → Micro → Compact. Use **−** or **+** in the Session toolbar for one step |
| `e` | toggle text glyphs ↔ emoji: emoji mode drops the block fills and goes to a black board |
| `a` | toggle animation (reduced motion) |
| `s` | toggle stress mode (5,000 bricks) |
| `r` | restart the session |
| mouse click | select a tile and update the detail view. Click the `↗ path` link to open the file. |
| wheel | scroll the content under the pointer without moving keyboard focus |

### Settings

The shortcut table shows the defaults. In Settings, press `/` to search by action or key, then Enter to use the filtered list. Use the arrow keys to select a binding, Enter to record a replacement, Delete to restore its default, and Esc to close. Changes apply for the current run.

In Settings, use Tab and Shift+Tab to switch pages. Display controls bar visibility.
Theme lets you cycle through Slate, Ocean, Forest, and Plum. Session lets you set the
tab background, input and output context brick colors, request and answer brick colors,
selected brick highlight, and brick text weight.
Display, Theme, and Session options apply immediately and are restored on restart.

### Questions and answers

Use the tab strip to open Request and Feedback views, or split panes to keep them visible together.
The live demo waits for a nonempty request. Click inside Request, type a question, and press
`Enter` to start synthetic context gathering. An answer brick appears when the local prototype
response is ready. Feedback shows the latest response or the response associated with a selected
question or answer brick. It renders Markdown and static HTML as styled terminal text.

`D` shows the selected event's model context and the prompt associated with a question brick.
Edit, Clean, and Restore are placeholders for context editing.

`SESSION_WALL_DEBUG_MOUSE=1` logs mouse events and recorded rects to `/tmp/session-wall-mouse.log`
(kept because the hit-test loop is the part most worth re-checking by hand).

## How it is put together

- `data.rs` — plain `Event` structs: kind, read/write, planned outcome, start/duration, parent,
  fake output. Running vs finished is **derived from a clock** (`status_at`), not stored, so the
  demo never needs a state machine. Deterministic LCG instead of `rand`.
- `layout.rs` — cached uniform bricks. Execution and demo wrap at pane width.
  Context uses one horizontal row per model round. See the [density and axes guide](docs/context-wall/README.md).
- `ui.rs` — drawing only. Bricks draw straight into the frame buffer and record their rect into
  `HitRects` during the draw (same pattern as `ai.outer_rect`); mouse handling only ever reads
  those recorded rects.
- `app.rs` — state, input, and the redraw schedule. `next_wakeup()` returns `None` when nothing
  can change; the loop then blocks on input with no timer at all.

## Layout

```
┌ Session ─────────────────────────────────────────────┐   rolling window: 5 block rows max,
│  s  e  ▁w▁  p  e  w  ✗  s  r  …                   │   newest at the bottom, old rows
│  p  e  p  ⠦  ⠦  r  ⠦  ⠦  w  …                     │   scroll off the top; g/G and the
└──────── window 3/12 · 30 per row · 3×1 ───────────┘   wheel scroll it
┌ Session   D   1   2  + (A-l split · [/] resize) ─────┐   every pane has the same strip:
│ Session   D   1   2                                  │   `Session`, then `D`, then the shells
│ D  1   2  3   + (Ctrl-R new · Ctrl-W close)       │   the selected event, with long
│ #0 git diff --stat  done write  tokens 484k       │   scrollable context. Then one tab
│ file  ↗/tmp/gevh-demo/note.md             │   per shell: separate scrollback,
│ output · 165 lines · j/k scroll · G end     19%   │   input line and cursor from
│  003  → edit_file("src/ui.rs", 406+47 lines)      │   the shell running in the PTY
│ ❯                                                 │
└───────────────────────────────────────────────────┘
 Ctrl+C quit   ←/→/j/k select   Enter details   Ctrl-←/→ switch tabs …
```

- The Session hugs its window (5 block rows + border); everything else goes to the terminal.
- The Session is a **rolling window**, not a wrapped dump: the flow is still laid out in full, but only
  the last 5 rows are drawn, and `scroll` counts block rows from the top. Following is the default;
  `Home`/`End` and the wheel move it, and the title shows `window 3/12` so you can see where you are.
- **There is no separate detail pane any more.** It used to be a chunk of its own between the Session
  and the terminal, which overlapped the terminal once the terminal grew. Detail is now the
  permanent first tab (`D`) of the panel, so the layout has one fixed shape: a 5-row Session,
  then one panel of whatever height is left.

## The `D` detail tab

Always present, always first, whatever the selection — with nothing selected it explains itself
rather than leaving a hole. Showing an event it gives:

- a header row: `#id title · status · direction · tokens (with `(!)` past 10M) · elapsed`;
- the clickable `file ↗…` link (OSC 8, `o` as a keyboard fallback);
- a footer row with the line count, the keys, and a scroll percentage in the corner;
- the mock context itself: ~165 lines per event, in labelled sections (`request`, `tool calls`,
  `context windows read`, `diff`, `result`), including deliberately long lines and JSON blobs so
  wrapping and truncation are both exercised.

`j`/`k` (or the wheel) scroll the context a line at a time, `Home`/`End` jump to the ends. `Home`/`End` are
context-sensitive: with the detail tab in front they move the context, otherwise they still jump the
wall. The offset clamps at draw time, so `End` cannot scroll past the end or leave a blank pane.

## The Session is an explicit window

Every pane has the same tab strip, and `Session` is the first tab in it — a peer of `D` and the shells,
not a special pane with a label of its own:

```
│ Session   D   1   2  + (A-l split→ · A-j split↓ · [/] resize) │
```

That means any pane can be switched to the Session (`Ctrl-G`, `Ctrl-←`/`Ctrl-→` cycling, or a click on the tab),
which is how you get the Session back in a pane that was showing a shell. With several panes you can
have the Session in more than one of them at once, and each renders independently.

## The Session is a pane

The Session used to be a fixed chunk at the top of the screen, which had two consequences: nothing
could resize it, and its animation drove frames while you were typing in a shell. It is now **pane 0
of the same BSP tree** as everything else. The whole area under the header is the tree:

```
┌ Session ──────────────────────────┐│┌ 1 (shell) ──────────────┐
│ s  ✗  r  n  r  ✗  r  w  w  ✗   │││ ❯ cargo test            │   Alt-L / Alt-J split whichever
│ r  ⠦  r  s  r  r  w  ⠦  ⠦  n   │││    Finished in 0.84s    │   pane has focus; drag the │ to
│ ⠦  r  s  r  r  w  ⠦  ⠦  n  ⠦   │││ ❯                       │   resize, or [ / ] / Alt-arrows
└────────────────────────────────┘│└─────────────────────────┘
```

- Every pane is separated by a real divider line that the mouse can grab, including the Session's own
  bottom edge — that is the fix for "mouse resize works, just not on the Session".
- `Alt-↑`/`Alt-↓` resize the focused pane from the keyboard, and they work *while a
  shell has focus*, because resizing is pane management rather than content.
- Splitting opens a pane beside or below the current pane, with one real shell tab.

## Split panes: herdr's BSP in ~330 lines

The answer to "does herdr do free splitting": **yes.** Herdr models every workspace as a binary
space partitioning tree and both splits are first-class (`prefix+v` right, `prefix+minus` down);
resizing is a mouse drag on the border, or `prefix+r` then `hjkl`. `src/bsp.rs` copies that design
directly:

```rust
enum Node { Pane(PaneId), Split { id, dir, ratio, first, second } }
```

- The tree's root pane is the Session, so there is no special case anywhere in the geometry.
- `ratio` is the share given to the **first** child, clamped to `[0.1, 0.9]` — herdr's
  `valid_split_ratio`.
- The first child gets `round(len * ratio)` and the second gets `saturating_sub` remainder, so the
  two children tile the parent with **no lost columns** (herdr's `split_rect`). This prototype
  steals one cell for a real divider line, so the line itself is hit-testable instead of being
  shared between two panes.
- Splitting a leaf replaces it with a split whose first child is the old pane and second is the new
  one — no reparenting pass.
- Closing a pane replaces its parent split with the surviving sibling, which is exactly herdr's
  trick for close-without-rebalance.
- Naming follows herdr, which follows Vim: `Horizontal` divides **width**, `Vertical` divides
  **height**. tmux uses the opposite names.

Each pane displays the Session, event details, or a shell. The focused pane has the brighter border
and forwards input to its shell tab.

Dragging is relative to where the grab started, not absolute to the pointer, so the line does not
jump to the cursor on the first move. Verified in a pty harness: press on the `│` at column 61 of a
100-column panel, drag right 12 cells, and the pane split moves from 61 to 73; drag left and it
comes back; same for a `─` rule. Five unit tests cover the geometry (`bsp::tests`), including
"panes plus divider lines exactly fill the parent".

Shortcuts changed after testing in a real terminal: `Ctrl-V` and `Ctrl--` were wrong. Windows
Terminal maps `Ctrl-V` to paste (and asks for confirmation, so it arrives late or not at all),
`Ctrl-Shift--` is three keys on most layouts, and my `Ctrl-V` meant side-by-side while Vim's
`:vsplit` means the opposite. `Alt-L` (right) and `Alt-J` (down) are one modifier no shell steals,
and they read as vim directions.

What it does not do: no zoom, no swap, no move-pane-between-tabs, no `prev_focus` history, and no
persistence — all of which herdr has. The tree is rebuilt only on split/close, so resizing a
terminal just re-renders the same ratios.

## The real shell tab (`Ctrl-R`)

Right-click a pane tab and choose **Shell** to open the default shell. Click the arrow to the
right of **Shell** to choose a detected shell. You can also press Right to open the picker,
then use Up/Down and Enter. Choosing a shell opens a fresh tab and switches the pane to it.
Choose **Custom…** to type or paste the path to an executable, such as your Python interpreter.
Press Enter to open it or Esc to cancel.

Detaching a terminal removes its tab without stopping its process. Right-click a tab and press
`d` (or click **d Detach**) to detach the pane's active terminal. The same menu's **t Detached (N)**
submenu lists detached terminals by identity, title and status; press Enter or click a row to
attach one in the focused pane, and press `x`, Delete or Backspace (or click the row's `×`) to
terminate or dismiss it. Closing a Terminal tab terminates its process, while closing a panel or
applying a layout or preset detaches displaced terminals, replaces inspection views and Detail pins,
and preserves workspace sessions and terminal resources. Attaching reuses the original `ShellId`,
process, emulator state and scrollback. Detached terminals keep processing output at their last
effective dimensions and continue managed-session monitoring; the top bar shows `· N detached`
while they exist, the quit prompt counts detached running terminals, and exited output stays
until dismissed. Exiting gevh terminates every workspace-owned process. Saved terminal slots
still reopen fresh shells; detached processes are never persisted.

Registered sessions are retained after completion or disconnection, with their snapshots and
projections. Right-click a tab and press `s` (or click **s Sessions (N)**) to list active live
sessions only (waiting, following or draining), or press `h` (or click **h History (N)**) to list
retained inactive sessions, including completed, disconnected and imported or recorded sessions,
by identity, harness and lifecycle status; press Enter or click a row to bind that pane's Session
tab to the selected session, and press `x`, Delete or Backspace (or click the row's `×`) to remove
a retained session. The first real recording replaces the demo as the default inspection
target; later discoveries do not change an existing valid real-session default, and each live
recording has its own reader and is monitored concurrently. Ordinary discovery registers every
valid distinct recording from every eligible terminal root, and existing real-session views and
pins stay bound to their original sessions, while the initial demo placeholder view binds to the
first real session. A new Session tab follows the focused Session view's binding when available,
otherwise the default session. Each newly registered live session also gets one Session tab
automatically: an existing demo or waiting-placeholder view is reused, otherwise one Session tab is
appended to the focused Session pane, else the last-interacted Session pane, else any
Session-containing pane, else the focused pane, without changing focus or active tabs. Duplicate
registration and continued recording updates never add or recreate an automatic tab, and closing it
closes only its view while monitoring continues. Automatic Session tabs, including a demo or
restored default view adopted by the first discovered session, close when their session reaches a
confirmed terminal state (ended or disconnected); manually created or deliberately rebound views
stay open, and completed records and their pins remain inspectable through the session picker.
Temporary ingestion gaps and inactivity never close a tab. When the final automatic Session tab has
no fallback tab to close into, it becomes an empty Session presentation showing "No active
sessions" (bound to no record and creating no synthetic session); the next discovered live session
adopts that empty presentation without adding another tab, while manual or rebound historical
views stay available. Session tabs are labelled with a short harness
prefix and workspace session id (for example `gev1`, `gev2`); every view of one session shows the
same label. Selecting a recorded session in the picker makes it the active
playback target and pauses the previous transport at its position; live discovery and inspection
never redirect playback. Each explicit managed launch owns its own waiting record and lifecycle;
the recording of a waiting launch keeps that record's identity when it attaches. Inspecting a
retained session or removing one does not stop other live monitoring or terminate an associated
terminal, and a view or pinned Detail whose session was removed shows an unavailable state.

See [terminal input and Windows acceptance](docs/TERMINAL.md). The wheel sends one report per event to a mouse-enabled child. With alternate screen and explicit alternate scroll it sends one cursor key. Otherwise the wheel scrolls host history by three lines. Drag the right scrollbar to review history. Paste is bracketed when the child requests it. Each tab
keeps up to 2,000 lines of scrollback and returns to the live view when you type.

Each new tab starts a shell in a PTY with the app's working directory and environment. gevh
looks for the launching shell in its process ancestry, including when started through Cargo.
For example, starting it from PowerShell 7 opens that `pwsh.exe` installation. If no launching
shell is found, it uses `$SHELL`, then `powershell.exe` on Windows or `/bin/sh` on Unix.
Bash starts as an interactive login shell and loads its login profiles. Bash settings in
`~/.bashrc` are loaded when a login profile sources that file.

```
│ D  1   2   … $3:sh  +  ...  │   Ctrl-R opened tab 3: a real /bin/sh on /dev/pts/1
│ red-text $ ls               │   the shell's own prompt, line editing, history, completion
│ Cargo.toml ... src  tools   │   colour, alt-screen (less/vim), Ctrl-C, job control
```

Verified in a pty harness: `echo $0 $SHELL; tty` → `/bin/sh /bin/sh` / `/dev/pts/1`, `export`
visible through the tab, `printf '\033[31mRED'` renders red, `less README.md` draws its alt-screen
and restores the shell on `q`, `exit` shows `exited: Success` instead of a frozen tab, and closing
the tab kills the child rather than orphaning it.

What it costs and what it does not do:

- **Two dependencies added** (both approved): `portable-pty 0.9.0` (UNIX `forkpty` / Windows
  ConPTY) and `vt100 0.18.1` (pure-Rust emulator). Herdr vendors a *patched* `portable-pty` and
  embeds `ghostty-vt` through C FFI; `vt100` is the lighter stand-in and is visibly less faithful —
  bounded scrollback, no child OSC 52, imperfect wide-cell
  handling on some sequences.
- **The loop only repaints when something changed.** That sounds obvious, but the first version
  repainted unconditionally, and with a real shell focused that was ~10 KB/s of terminal traffic
  and 300 cursor moves a second: the shell's caret strobed and looked like it was ignoring
  keystrokes. Now `tick()` reports whether anything *visible* changed (a brick arrived, a pty byte
  landed, a visible Detail elapsed time or the spinner phase moved), and bare clock changes or
  mouse movement do not repaint. Bottom-bar frame/FPS/draw-time/process-CPU collection is removed. Measured: 10 frame draws
  over 5 idle seconds with a real shell focused, down from ~300; keystroke echo latency 1 ms.
- **Animation is suppressed while a real shell has focus.** Every redraw repositions the host
  terminal's cursor, so a 90 ms spinner next to a caret is a fight the caret loses. None of the
  wall's animation is worth a flickering prompt.
- **Keyboard enhancement was removed.** `PushKeyboardEnhancementFlags` changes how the host encodes
  keys, which is a bad pairing with a hand-written encoder that only understands plain xterm
  sequences; on some terminals it is another source of "keys do nothing".
- **Keyboard and paste follow pane focus.** Click content or a tab, or use Ctrl+Alt+arrow.
  Moving the pointer and scrolling leave focus alone. Borders, tab rows and dividers do not scroll Session.
- **Keys are encoded by hand** (`src/pty/input.rs`): Up uses `ESC[A` or application `ESCOA`, `Ctrl-A` → `0x01`,
  `Alt-x` → `ESC x`, `Backspace` → `0x7f`, F1–F12. Enhanced keyboard reporting
  is not enabled; the host terminal's key reporting is left unchanged.
- **Global single-letter keys stop working while a real shell has focus** — plain `d`/`q` used to be
  eaten while typing `RED`, which is exactly the kind of bug a real terminal exposes immediately.
  Use `Ctrl-R`, `Ctrl-W`, `Ctrl-D`, and `Ctrl-←`/`Ctrl-→` for pane and tab management.
  The shell receives `Tab` for completion.
- **The event loop polls every 16 ms whenever a real tab is open**, because a shell can emit output
  at any time. The loop redraws when shell output arrives.
- **`less`/`vim` work; nested TUIs will not all be perfect.** The emulator is `vt100`, not
  `ghostty-vt`. Scroll regions and some SGR combinations degrade.

## Block shape

Execution and the demo wrap left to right. In Context, hold the middle mouse button and drag to pan, or use `Shift+Left` and `Shift+Right` to move three occurrences. Round numbers stay fixed horizontally. A count with `→` in the [token footer](docs/context-wall/README.md#input-token-references) marks the latest recorded input whose dot is beyond the right edge. Use `t` or the Session toolbar to change brick size. Execution and Context remember their sizes independently in `appearance.conf`.

For imported Execution, use F12 → Session → 8 to switch between Rounds and Duration. See [color thresholds and rendered examples](docs/DURATION-PROFILE.md).

| size | block | gutter | notes |
|---|---|---|---|
| `1x1` Micro | 1 cell × 1 row | none | wide glyphs fall back to their text equivalents |
| `2x1` Compact | 2 cells × 1 row | none | fits a wide glyph |
| `3x1` Small (default) | 3 cells × 1 row | none | centres a one-cell glyph exactly |
| `4x2` Large | 4 cells × 2 rows | 1 cell | square on screen (cells are ~1:2), reads as a board; the gutter carries the live ring |

```
3x1:  ███ ███ ███ ███     one row each, fully packed      live node → the near-white block
4x2:  ████ ████ ████      dark = input, light = output     live node → white gutter ring
```

- **One cell per occurrence at Micro.** Every brick and inference dot remains selectable.
- **No borders by default.** At `4x2` exactly one block is ringed — the current live node — in the
  gutter, so the ring costs no extra rows and the pitch never shifts. At `3x1` there is no gutter,
  so the live node is the one block that flips to near-white instead. Selection gets an accent ring
  (large) or an accent tint (compact), so it is always findable.
- **Shade = direction**, minimally: inputs dark, outputs light. Each family has a small ramp
  (completed pale, running mid and pulsing, failed deep, cancelled dimmed), so status is readable
  without a legend while the board still reads as one surface.
- **Glyph = kind**: `e` exec, `s` shell, `r` read, `w` write, `n` net, `t` think, `p` spawn.
  Running replaces it with a spinner, failed shows `✗`. Emoji mode swaps in
  `⚙ 💻 📄 ✏ 🌐 🧠 🧩` and fits the same blocks, so the grid does not move.

### Centring

Glyphs are placed by leftover space, not by dividing in half: `x + (w - glyph_w) / 2`. At 3 cells
that puts a 1-cell glyph exactly in the middle with one cell either side; at 2 cells it would sit
flush left, which is why 2×1 is not offered. Emoji are 2 cells wide, so in a 3-cell block they sit
one cell in, and in the 4-cell block they centre exactly.

### Expensive events: rapid blink + underline

Every event carries a mock `tokens` figure (seeded random, lognormal-ish: most under 1M, a long tail
past 80M). Anything **above 10,000,000** gets `Modifier::RAPID_BLINK | Modifier::UNDERLINED` and
yellow ink on top of whatever the block already looks like:

```
 s   e  ▁w▁  p   e      <- underlined + blinking = over 10M tokens
```

Both are cell attributes, so this costs **zero extra space** — the block stays 3×1. The `D` tab
shows the figure (`tokens 12.3M (!)`) and the mock output repeats it with the threshold.

Two honest caveats:

- **Rapid blink is terminal-dependent.** It is SGR `6`, which the prototype does emit (verified on
  the wire: `ESC[4m ESC[6m`). Windows Terminal ignores both blink codes; conhost honours them;
  xterm honours them unless blink is disabled; most modern GPU terminals and tmux either ignore
  them or render a static underline. The underline is the part that reliably survives, so the
  colour and underline carry the meaning and the blink is decoration.
- In a live session the flashing is *a lot* — several blocks blinking at once is exactly the
  sensory problem the reduced-motion key exists for. Press `a` and the blink is still emitted, but
  nothing on the Session is animating, so it reads as a static yellow underline. If this makes it into
  a real build, blink should be gated on the same reduced-motion setting as the spinner.

## Emoji mode: black board, no blocks

Pressing `e` switches the board to plain black and **drops the block fills entirely** — the emoji
*is* the block. Direction moves to ink colour (blue-ish for inputs, warm for outputs) and the live
node / selection are marked by ink weight instead of fill, because there is no fill to change.

What this buys and costs:

- The Session becomes pure glyphs on black at whatever density the glyphs allow, which is what the
  emoji mode is for: seeing exactly how a terminal lays out double-width glyphs.
- The shade cue for read/write is gone in this mode; it is the diagnostic view, not the readable one.
- In the PNG captures the emoji render as boxes only because DejaVu Mono has no emoji coverage. In
  a real terminal their appearance depends on the terminal font. Use `bench --dump --emoji`
  to generate a current capture.

## The `D` tab: jumping to a local file

Each event carries a real path under `<tempdir>/gevh-demo/` (seeded at startup, ~10 small
files). The `D` tab draws it as `↗ /tmp/gevh-demo/note.md`, and there are two ways to
open it:

1. **Click the link** — the rect is recorded at draw time into `hits.file_link`, same pattern as the
   tiles, so the click target is exactly the text on screen.
2. **`o`** with the event selected.

Both call the OS opener (`cmd /C start`, `open`, `xdg-open`) with a proper `file://` URL.
Opening is best effort, without a status line.

**OSC 8 caveat, and why it is emitted after the frame.** ratatui 0.30 filters control characters
out of the cell buffer (`set_stringn` drops anything matching `char::is_control`), so a raw
`ESC ] 8 ; ; …` sequence cannot travel through a `Text`/`Span`. The demo therefore positions the
cursor at the link rect *after* `terminal.draw()` and emits the OSC 8 wrapper directly to the
backend — zero width, so the visible text and the hit rect stay identical. Terminals that support
it (Windows Terminal, kitty, iTerm2, WezTerm) additionally make the link ctrl/cmd-clickable; all
others just see the styled text, which is why the click path is the primary interaction rather than
the escape. `--no-osc8` turns the emission off.

## Measurements

Headless render cost, `cargo run --release --bin bench` (this container, release build, 120 frames
after a warm-up frame):

| mode | size | events | rows | avg | p95 | max |
|---|---|---|---|---|---|---|
| live | 80×24 | 97 | 21 | 0.07 ms | 0.09 ms | 0.11 ms |
| live | 200×60 | 97 | 9 | 0.45 ms | 0.53 ms | 0.58 ms |
| stress | 80×24 | 5,000 | 1,002 | 0.09 ms | 0.12 ms | 0.13 ms |
| stress | 120×40 | 5,000 | 654 | 0.17 ms | 0.21 ms | 0.23 ms |
| stress | 200×60 | 5,000 | 387 | 0.39 ms | 0.43 ms | 0.47 ms |

Tiles are smaller again, so a screenful holds more of them; frame time at 200×60 (0.39 ms) is
dominated by the number of blocks on screen, not by the 5,000 in the list.

**Scrolling stays smooth in stress mode.** Frame time is ~0.15 ms at a normal size, an order of
magnitude inside a 60 Hz budget, and it does not grow with the number of events — only with the
number of rows on screen. Paging 30 times through 12,500 rows was limited by the pty harness, not
the app.

The first naive version was 27 ms/frame at 5,000 bricks, because it cloned the whole event list per
frame. Fixing the borrows (borrow events immutably, take the buffer mutably) took it to 0.15 ms.
That is the one structural lesson worth keeping.

### Idle CPU (measured, 40×130 pty, `tools/idle_cpu.py`)

| state | CPU |
|---|---|
| animation on, arrivals and spinners running | 0.50 % of one core |
| animation off (`a`), Session still live | 0.10 % |
| stress mode, 5,000 tiles, nothing moving | 0.00 % |
| stress mode, paging | ~0.00 % |

Without an open shell tab, the event loop waits on input and session updates.

Idle with nothing animating writes **zero bytes to the terminal** (verified over a 5 s window in
stress mode: 0 bytes emitted). With animation on, redraws are timer-driven at the spinner cadence
(90 ms), previously reported by the removed on-screen counter as ~9–14 fps. That is the spinner cadence, not a
performance ceiling: a frame costs 0.1–0.4 ms, so the Session could redraw ~250× faster than it does.

## What looked good

- Border style carrying read/write works better than expected. At a glance the Session reads as
  "thin boxes are reads, fat boxes are writes" without any legend, and it survives a monochrome
  terminal, which colour alone does not.
- The filled-block board is a much better fit than boxed bricks: with no borders, shade does the
  work, and one white ring pulls the eye to the live node immediately. The single-glyph tile is
  much easier to scan than the text-bearing brick: the Session reads as a
  status board (border = read/write, colour = state) and you find things by shape, not by reading.
- Concurrency is still visible at this size: several spinners turn at once and finished tiles go
  green around them.
- Wrapping by width and re-flowing on resize is unremarkable in the good way: nothing jumps.
- The rects-recorded-at-draw-time pattern held up under mouse testing with no drift, including
  while the layout was re-flowing and the Session was scrolling underneath the click.
- 5,000 bricks is a non-event once only visible rows are touched. There is no need for any
  virtualisation smarter than a binary search over row offsets.

## What did not

- **A detail pane next to a growing terminal is the wrong shape.** The first version had detail as
  its own vertical chunk; as soon as the terminal earned more height the two fought over the same
  rows and the layout had to guess. Making detail a tab removed the argument — one panel, one
  height, and the tab bar says what is in it. Independent panes now let you watch Detail while typing in a Shell or Request pane.
- **Bricks are not stable across a resize.** Inserting one event re-flows everything downstream of
  it, so a brick visibly jumps rows when a neighbour arrives. Fine for a wall that reads as a ticker;
  wrong if a user expects to find a brick where they left it. This is the biggest thing that would
  change the design note: either accept the jump (wall = stream) or pin bricks to slots (wall =
  grid) and give up tight packing.
- Follow-mode plus wrapping means the whole wall shifts every time the newest row wraps. It is
  livelier than a log but harder to keep your place in.
- Thick vs plain borders are only subtly different at small sizes, and `Double` for read+write is
  busier than the other two. Three border styles is the practical limit; a fourth distinction
  (e.g. cancelled) cannot also be carried by the border.
- Emoji mode is only a diagnostic now that tiles carry no titles. That is the point of the toggle — it makes width problems
  visible — but it also means emoji is not a serious default, only a diagnostic.
- The spinner at 90 ms is a lot of motion across a full wall of running tiles. A slower, calmer
  pulse (or animating only the newest row) is probably the better default.

## Emoji in real terminals

The crate's glyph widths were printed with `bench --widths` (`unicode-width 0.2.3`):

- `⠋ ✓ ✗ ⊘ ▶ ← → ↔` → 1 cell. `✅ ❌ 🚫 ⏳ 🕐 💻 📄 🌐 🧠 🧩 📥 📤 🔁` → 2 cells.
- Surprises: `⚙` (U+2699, no VS16) and `✏` (U+270F) are **1 cell** by `unicode-width`, while every
  other emoji in the set is 2. So the "emoji" mode is really 1- and 2-cell glyphs mixed, which is
  exactly the case worth stress-testing.

What I could verify here (Linux, xterm-256color under a pty, rendered with `pyte`): 2-cell glyphs
occupy 2 cells, the brick width math (`unicode-width`) agrees with the layout, and no brick
overflows its border. `pyte` follows the same wcwidth table as `unicode-width`, so this checks the
layout arithmetic, **not** the terminal's font.

**Not verified: Windows Terminal and conhost.** I have no Windows machine in this environment, so I
am deliberately not reporting observed Windows behaviour. What I would expect to test, and what the
one-cell/two-cell split above predicts:

- Windows Terminal maps most of these to 2 cells (its emoji font, Segoe UI Emoji, is double-width),
  so bricks will look consistent with Linux but noticeably wider.
- `conhost` (and the default raster font, or `Consolas`) has no emoji coverage. Expect tofu boxes,
  and expect `unicode-width`'s 2-cell assumption to break for any glyph it draws as 1 cell — the
  brick's right border is the first thing to shift. `⚙` and `✏` as 1-cell glyphs behave fine
  everywhere; the plain-ASCII and box-drawing glyphs (default mode) are the safe fallback.
- The cheap mitigation is already in place: default to text glyphs, and treat the `e` toggle as the
  diagnostic. If emoji ever become a real default, width should be measured per-glyph at runtime or
  the mode should be gated on `WT_SESSION`/`ConEmuANSI`/`TERM_PROGRAM` rather than assumed.

## What would change the design note

1. Flow layout vs stable slots is a real fork in the road (see above). Deciding that decides whether
   navigation should be "next/previous event" (linear) or "brick below" (spatial). This prototype
   implements both (`←→` linear, `↑↓` spatial) and spatial navigation is what actually feels right
   on a wrapped wall.
2. If bricks must be addressable by position, the Session needs pinned slots and the packing gets
   looser; if not, the current re-flow is cheaper and denser.
3. Border style can carry exactly one binary distinction plus one tertiary. Read/write is the right
   thing to put there. Status belongs in the glyph. Do not try to put lifecycle state on the border.
4. Reduced motion should be a real setting, not just a key. The difference between 0.6 % and 0.1 %
   CPU is not the problem — the problem is a wall full of spinners being visually loud. Consider
   "animate only bricks newer than N seconds".
5. Detail output is the expensive part of a real implementation, not the Session: the fake output here
   is ~90 short lines. Real stdout will be long, unbounded and arrive incrementally, so the pane
   needs a wrap-aware scroll cache rather than wrapping the whole buffer every frame.

## Not done (deliberately)

This prototype keeps synthetic session events in memory; appearance, shortcuts, and layout preferences
are saved to disk. A saved layout carries the split tree and ratios, the focused pane and, for every
pane, its whole tab strip: order, duplicates, the active tab and the default tabs you closed. Terminal
tabs come back as fresh shells in the same positions; detached processes are never persisted. The PTY driver and CPU
measurement scripts live in `tools/`.

## Selecting pane text

Drag with the left mouse button in Shell, Detail, Feedback, or the Request input row. The selection stays inside the pane where the drag started. Release the mouse button to copy and keep the highlight. With a selection active, `Ctrl+C` copies it again. `Ctrl+Shift+C` also copies if the chord is unassigned in Shortcuts. Press `Esc` or click elsewhere to clear the selection. In Shell, use Shift+left drag to select when a child requests mouse events. Some outer terminals intercept this gesture for their own selection. The Session brick wall is excluded.

Copy uses OSC 52 over the active terminal connection. The terminal must allow OSC 52 clipboard writes. Multiplexers must forward clipboard writes, and terminals that ignore OSC 52 (including macOS Terminal.app) need a different terminal or terminal-native copy. gevh receives no clipboard acknowledgement. The copied text uses visible screen rows, including wraps, and trims trailing spaces from each row. Scrolling, resizing, and visible content changes can clear the selection.

### Interrupting an embedded shell

In a terminal, plain Escape clears the highlight and reaches the child. Ctrl+C without a selection interrupts the child, regardless of recording status. To quit, press Ctrl+G to show Session, then Ctrl+C and Enter. You can also rebind Quit to F6. F12 and global shortcuts remain reserved, including Ctrl+R/W/G/D (which can shadow history search, word erase, cancel and EOF), Ctrl+Left/Right, Ctrl+Alt+arrows and Alt+W/L/J/Z/Up/Down. Rebind conflicting actions in Settings. Keep plain Escape and Ctrl+C free for terminal use.


### Manual Windows check

1. In Windows Terminal, enable OSC 52 clipboard writes in the profile's Terminal Emulation settings.
2. Run `cargo run --release`. Open two adjacent Shell panes with `Ctrl+R` and `Alt+L`, and print a different marker in each with `echo`. Use `Alt+J` to try stacked panes too.
3. Start a drag on one marker and release over the neighboring pane. Paste into Notepad immediately after release. Press `Ctrl+C` while the selection is still highlighted and paste again. Verify only text from the originating pane appears. Repeat from the other pane and drag backward across two rows.
4. Check that `Esc` clears the highlight, `Ctrl+C` interrupts a running shell command after clearing the selection, and the divider still resizes the panes.
