# gevh

**A terminal workspace for humans and AI agents.**

gevh brings terminals, AI sessions and execution history into a single interactive workspace. Instead of reducing agent activity to a scrolling conversation, gevh makes it possible to inspect how sessions execute, what context they consume and how their activity evolves over time.

Run agents in terminal panes, monitor concurrent sessions, explore their execution and context, inspect individual activities and revisit recorded conversations.

gevh is designed to work across agent harnesses rather than replace them.

### Direction

The long-term goal is a shared workspace where both humans and AI agents can observe and interact with the resources around them.

Terminals, sessions, conversation histories and execution records become independently addressable resources rather than isolated streams of text.

Humans navigate these resources visually. Future native gev integration will allow agents to discover and inspect the same resources programmatically.

The objective is to make agent work observable, navigable and accessible without requiring every piece of information to occupy the model's context.

Implemented today: terminal panes with detach and attach, concurrent live monitoring of recorded `gev` sessions and Codex rollouts (both enabled by default and configurable in Settings → Monitoring), the harness-aware Discover catalog, Execution and Context walls, Detail inspection, recorded playback with seeking, and the local `gevh::session` library with `inspect` and `bench` binaries. Planned: native `gev` integration that exposes sessions, terminals and execution records to agents, and further harnesses beyond the current `gev` and Codex adapters.

## Build and run

Needs Rust ≥ 1.88 (`ratatui 0.30.2` sets `rust-version = 1.88.0`) and a real terminal on stdout.

```sh
cargo build --release
cargo run --release                 # synthetic demo; submit a request to start
cargo run --release -- --stress     # 5,000-brick stress demo
cargo run --release -- --gev FILE   # managed gev editor pane for FILE
cargo run --release -- --watch-codex # force Codex monitoring for this run
cargo run --release -- --session codex tests/fixtures/codex.jsonl
cargo run --release -- --session gev tests/fixtures/gev/need/events.jsonl
cargo run --release -- --help       # usage, no terminal needed
```

Pins are copied from `gev-editor` and exact: `ratatui =0.30.2` (`crossterm_0_29`), `crossterm =0.29.0`, `unicode-width =0.2.3`. Further dependencies provide grapheme boundaries (`unicode-segmentation`), PTYs (`portable-pty`), terminal parsing (`alacritty_terminal` by default, optional `vt100` fallback), Markdown rendering (`pulldown-cmark`) and Windows system APIs (`windows-sys`). See `Cargo.toml` and `Cargo.lock`.

The default build uses the Alacritty emulator. To build or run with the optional vt100 fallback instead:

```sh
cargo build --release --no-default-features --features vt100
cargo run --release --no-default-features --features vt100
```

Other binaries:

```sh
cargo run --release --bin bench                                  # headless render timings
cargo run --release --bin inspect -- gev <events.jsonl> [round]  # read-only JSON snapshot
```

## Live sessions

Start `gevh`, open a shell with `Ctrl-R` (or split with `Alt-L` / `Alt-J`) and run `gev open Cargo.toml` from the repository. Press `a` in the editor to start logging; no request is needed. The Session shows **Monitoring**, and the recording attaches to the shell's private logging directory. Recordings may contain prompts, files and answers and remain on disk. An existing `GEV_AI_LOG_DIR` or `ai.toml` logging destination disables automatic attachment. See [session discovery, history and recording import](docs/SESSION-IMPORT.md#ordinary-terminal-panes).

Every live recording is monitored concurrently with its own reader, whether it comes from a gev terminal or a Codex rollout. Records stay inspectable after completion or disconnection. In a Session tab's menu, `s` lists active sessions and `h` opens **Discover**, the harness-aware catalog of retained workspace sessions and on-disk recordings with Codex and gev tabs; the selected harness catalog refreshes when Discover opens, other tabs load on demand, entries are cached only while the popup is open, and reopening or Ctrl+R reloads recordings and Codex index titles. Enter inspects, Ctrl+F follows live, `x` removes a retained record and Ctrl+R refreshes. Each new live session gets a Session tab labelled with its harness and session id (for example `gev1`); automatic tabs close when their session ends, while manually opened or rebound views stay. When the last automatic Session tab has nowhere to fall back to, it shows an empty **No active sessions** view, which the next live session adopts.

Codex rollouts under `CODEX_HOME/sessions` (default `~/.codex/sessions`) are monitored automatically by default without terminal association; existing recordings are baselined as history, and new or growing recordings are followed as they append. Disable automatic gev or Codex discovery on the Settings **Monitoring** page; existing readers, retained sessions, terminals and explicit Discover following stay available. `--watch-codex` forces Codex monitoring for one run without changing the saved preference. Recorded working directory and session-start branch and commit come from the rollout itself; the conversation title comes from Codex's `session_index.jsonl` and is kept distinct from recorded metadata. See [session discovery, history and recording import](docs/SESSION-IMPORT.md#live-codex-monitoring).

`--gev FILE` opens a managed pane running `gev open FILE` with its own private logging directory. The installed gev-editor extension must inherit its environment. Press `a` in the editor to start logging. Logs may include document text and prompts. Each launch has its own waiting record, terminal association and lifecycle. See [managed gev](docs/SESSION-IMPORT.md#managed-gev).

## Recorded playback

`--session codex <rollout.jsonl>` or `--session gev <events.jsonl>` opens a static snapshot. The timeline above the bottom bar replays it: play or pause, change speed, and click or drag the track to seek. In Detail, **Live** follows newly observed activities and **Pin** (or `p`) keeps the current target. Playback never launches a harness or monitors the file. See [recorded playback and Live Detail](docs/playback/README.md) and [recorded files](docs/SESSION-IMPORT.md#recorded-files).

## Interface

- **Panes**: the area under the top bar is a BSP pane tree. `Alt-L` and `Alt-J` split the focused pane side by side or stacked, `Alt-Z` zooms it, `Alt-↑` / `Alt-↓` resize it by 2%, dragging a divider resizes both sides, and `Ctrl+Alt+arrows` move focus. On terminals at least 76×24, startup opens a workspace: imported sessions split off a Detail pane, while the synthetic demo opens Feedback and Request panes.
- **Tabs**: every pane has a tab strip: Session, `D` (Detail), Feedback, Request, Notepad and one tab per shell. Right-click a tab for the type menu (`1`–`6`), which replaces the clicked tab in place; `r` renames the note or shell, `5`/`→` opens detected shells, `6`/`n` opens the Notepad picker (new or saved notes), `s` lists sessions and `h` opens Discover (session and Discover entries appear only on a Session tab). `+` adds a Session tab and Shift-click `+` reopens closed tabs. Closing a Terminal tab terminates its process; closing a pane detaches its terminals, which keep running and can be reattached or dismissed from the top-bar `N detached` indicator (or `t` in a tab menu).
- **Session wall**: Execution shows activities as bricks; Context shows model rounds with their ordered inputs. Click **Execution / Context** in the toolbar to switch; each Session view keeps its own mode, selection, scroll, Follow state, pan and brick size. `←` / `→` step through arrival order, `k` / `j` move by row, and `Enter` opens Detail. Brick grammar, density, panning and the input-token axis are in [the Context wall guide](docs/context-wall/README.md); Execution Detail content is in [Semantic activities](docs/SEMANTIC-ACTIVITY.md), [activity duration](docs/ACTIVITY-DURATION.md) and [model response timing](docs/MODEL-RESPONSE-TIMING.md); Execution colors are in [duration profiles](docs/DURATION-PROFILE.md). `t` cycles brick size Small → Large → Micro → Compact; `e` switches text glyphs to emoji mode, which draws glyphs on a black board without block fills; `a` toggles animation while the synthetic demo is running.
- **Detail**: `D` shows the selected activity or context input: header with status, direction, token count and elapsed time, the clickable `↗ file` link (`o` opens it), and the recorded content. `p` pins or unpins the Detail target, `Enter` toggles Metadata, and **Live** follows current observation progress. `--no-osc8` disables OSC 8 hyperlink emission; clicking the link and `o` still open the file.
- **Feedback and Request**: in the synthetic demo, the Request tab accepts a question and `Enter` starts local context gathering; Feedback renders the mock answer as Markdown or static HTML. Imported sessions inspect recorded answers and prompts in Detail instead.
- **Text selection**: drag with the left mouse button in Shell, Detail, Feedback or the Request input row. Release copies through OSC 52; `Ctrl+C` copies an active selection again, `Esc` clears it, and Shift+left drag selects in a child that requests mouse events. Some terminals ignore OSC 52 or intercept the gesture. See [Terminal input](docs/TERMINAL.md) for selection, child input encoding, detached terminals and the Windows manual checks.

## Keys

Defaults shown on screen and editable in Settings:

| key | action |
|---|---|
| `Ctrl+C` | copy the active selection; otherwise interrupt a focused terminal; otherwise open the quit prompt |
| `Ctrl-R` | open a new shell tab with the launching shell |
| `Alt-L` / `Alt-J` | split the focused pane vertically (side by side) / horizontally (stacked) |
| `Alt-Z` | toggle pane zoom |
| `Alt-↑` / `Alt-↓` | resize the focused pane by 2% |
| drag a border | resize the two panes beside it |
| `Ctrl-G` | show the Session in the focused pane |
| `Ctrl-D` | show the Detail tab |
| `F12` | open Settings |
| `Alt-W` | close the active tab in the focused pane (a Terminal tab terminates its process) |
| `Ctrl-W` | close the focused pane (its terminals detach); on the last pane, open the quit prompt |
| `Ctrl-←` / `Ctrl-→` | previous / next tab |
| `Ctrl+Alt+Arrow` | move focus to the neighboring pane |
| Right-click a tab | type menu (`1`–`6`) replacing the clicked tab, `r` rename note/shell, `s` sessions, `h` Discover |
| Shift-click `+` | restore closed tabs in that pane |
| `←` / `→`, `k` / `j` | select a brick by arrival order / by row |
| `Enter` | submit the prompt or open Detail for the selection |
| `o` | open the selected event's file with the OS opener |
| `p` | pin or unpin the Detail target |
| `Esc` | return to Session, or send Escape to a focused terminal |
| `Home` / `End` | jump to the top / follow the newest |
| `PgUp` / `PgDn` | scroll the Session by a page |
| `t` | cycle brick size: Small → Large → Micro → Compact |
| `e` | toggle text glyphs ↔ emoji mode |
| `a` | toggle animation (synthetic demo) |
| `s` / `r` | synthetic demo: toggle stress mode / restart the session |
| mouse click / wheel | select a tile, tab or control / scroll the content under the pointer |

## Settings

`F12` opens Settings; `Tab` and `Shift+Tab` switch pages; `Esc` closes it.

- **Shortcuts**: `/` searches by action or key; arrows select a binding, `Enter` records a replacement, `Delete` restores the default.
- **Display**: top bar, bottom bar, shortcut hint bar and playback timeline visibility.
- **Theme**: Slate, Ocean, Forest, Plum.
- **Session**: input and output context colors, brick text weight, Session background, Request and Answer brick colors, selection highlight, and Execution colors (Rounds or Duration; see [duration profiles](docs/DURATION-PROFILE.md)).
- **Monitoring**: independent automatic discovery toggles for gev terminals and Codex rollouts, both enabled by default; disabling stops new automatic discovery without affecting existing readers, retained sessions, terminals or explicit Discover following.

Changes apply immediately and are restored on restart. Preferences live in `appearance.conf`, `shortcuts.conf` and `layout.conf` under the platform config directory's `gevh/`. Saved layouts restore the split tree, ratios, focus and each pane's tab strip; terminal tabs reopen as fresh shells, and detached terminals are never persisted. A managed `--gev` launch uses a temporary layout and preserves saved pane arrangements.

## Documentation

- [Session discovery, inspection and recording import](docs/SESSION-IMPORT.md) — terminal-pane discovery, session history, managed launches, recording formats, the append API and built-in readers.
- [Recorded playback, seeking and Live Detail](docs/playback/README.md)
- [Context wall](docs/context-wall/README.md) — brick grammar, densities, panning and input-token references.
- [Terminal input](docs/TERMINAL.md) — child input encoding, wheel behavior, detached terminals and Windows checks.
- [Execution colors and Detail timing](docs/DURATION-PROFILE.md) — Rounds and Duration profiles, thresholds and manual acceptance.
- [Semantic activities](docs/SEMANTIC-ACTIVITY.md), [activity duration](docs/ACTIVITY-DURATION.md), [model response timing](docs/MODEL-RESPONSE-TIMING.md) — library-level projections used by the Execution wall and Detail.
