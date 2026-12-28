## Repo map — gevh

Maintainer-controlled: do not modify this file without explicit permission; report inaccuracies instead. Verified against the source on 2026-12-28. This map covers architecture, ownership boundaries, module responsibilities, relationships and navigation. Local contracts and invariants belong in source comments, product behavior in `docs/`, and historical decisions and verification evidence in `tasks/archive/`.

### Repository

One standalone Rust package, `gevh`: a shared library and three binaries, with no Cargo workspace.

| Binary | Role |
|---|---|
| `gevh` | Interactive Session TUI; also the `gevh terminal` CLI client for running instances |
| `bench` | Headless renders of the same application |
| `inspect` | Read-only JSON snapshot inspector |

Demo streams and model answers are synthetic; shell tabs run real processes. There is no runtime integration with `gev`, `gev-editor` or `gev-ai`.

### Architecture

```
App                      # coordination: state, input, event loop, preferences
├── Workspace            # resource ownership
│   ├── Sessions         # SessionRecord: source, snapshot, projection, clock/reader/playback
│   ├── Terminals        # shells, failed-start placeholders, ShellId allocator
│   └── Discovery        # scan -> policy -> register live
└── WindowState          # presentation ownership
    ├── Layout           # BSP pane tree and focus
    ├── TabStrip / Tab   # TabId allocator, ordering and resource references
    ├── Views            # SessionView per open Session tab
    └── Detail / Answer  # inspection state keyed by TabId
```

Dependency direction:

- `session` is the independent ingestion/model layer (library API and `inspect`); it depends on no application or rendering module.
- `main` owns the terminal, preference file I/O and the event loop; it drives `App` and `ui::draw`.
- `ui` draws `App` state, resolves each pane's Session view and records hit rectangles for input; it reads and writes `App` presentation fields directly while drawing.
- `App` coordinates `Workspace` and `WindowState`; neither owner holds a reference to `App` or the other, though `Workspace` still names shared `DetailId`/`Mode` types.
- `SessionView` binds a `SessionId` or the empty presentation and lives in `WindowState`; workspace entries never name panes, tabs or views.
- Discovery is split into scanning (`discovery::scan`), selection policy (`discovery::policy`) and registration (`Workspace::register_live`).
- `ipc` is the same-user local transport (Unix socket / Windows named pipe) behind `gevh terminal`; listener threads never touch `App` — bounded requests are forwarded to the main event-loop thread, which remains the sole owner of `App`/`Workspace`. See `docs/TERMINAL-ACCESS.md`.

### Ownership invariants

- `Workspace` owns every `SessionRecord`: its single `SessionSource` (`Demo`, `Static`, `Recorded`, `Live`), installed snapshot, shared projection, picker metadata and lifecycle. Every live record is monitored independently with its own reader. `default_session` names the default inspection target for new views and Detail fallbacks; `playback_session` selects the one active recorded playback transport; neither redirects another session's monitoring. `SessionId` is monotonic, never reused and never derived from another identity; views and stored Detail targets name sessions by `SessionId`, and a missing session resolves to nothing rather than falling back.
- `Workspace` owns every terminal resource and the monotonic `ShellId` allocator. Placement lives only in explicit `TabKind::Shell(ShellId)` strip tabs; a resource without placement is detached, with no second collection. Each explicit managed launch owns its own waiting record and `ShellId` association; registration attaches only to the waiting record owning its shell.
- `WindowState` owns the single window's layout, explicit ordered `TabStrip`s with window-local `TabId`s, view registry, interaction focus, tab-keyed Detail/Answer state and zoom. It owns no session data, snapshot, reader, playback engine or projection.
- Each open Session tab owns a distinct `SessionView` with its own mode, selection, scroll, Follow, pan, saved other-mode position and geometry cache; rendering and input always name the view they act on. Live registration gives each new session a Session tab; automatic and manual provenance is window-local to the view, never part of `SessionRecord` or saved layout.
- Stored Detail targets are session-qualified; unpinned Detail follows the last-interacted Session view, Live follows its source session's live target, and a pin stays fixed to its target. Live and Pin are mutually exclusive per pane; a missing session or target stays unavailable.
- Layout replacement validates the whole file before mutating state and never starts processes; restored terminals reserve fresh `ShellId`s and are spawned explicitly by `open_restored_terminals`. Saved tabs use the existing `layout.conf` vocabulary; explicitly shared shells are test-only and never persisted.
- `main` owns preference disk I/O; `App`, BSP and shortcuts serialize their state. Files are `appearance.conf`, `shortcuts.conf` and `layout.conf` under the platform config directory's `gevh/`.
- Rendering is hit-test driven: `ui::draw` rebuilds `App::hits` from the frame it drew; input validates recorded targets against current strips and state before acting. Selection text is revalidated against rendered glyphs, and clipboard copy follows the next draw.
- The event loop redraws only on change; `App::next_wakeup()` returns the next deadline or `None` when nothing can change.

### Source modules

| Location | Responsibility |
|---|---|
| `src/main.rs` | Interactive entry point: arguments, terminal setup, preferences, event loop, OSC 8 links and clipboard |
| `src/lib.rs` | Shared module declarations and public re-exports |
| `src/app.rs` | `App` state, input routing, frame scheduling, layout/zoom coordination and wall projection helpers |
| `src/app/workspace.rs` | Session and terminal ownership: `Workspace`, `SessionRecord`, `SessionId`, `ShellId` |
| `src/app/window.rs` | `WindowState`: layout, strips, views, focus, inspection state, zoom, restoration slots and render knobs |
| `src/app/tab_strip.rs` | `TabId`, `Tab`, `TabKind` and ordered active `TabStrip` invariants |
| `src/session_view.rs` | Per-view Session presentation and inspection state, session binding and the `Views` registry |
| `src/app/discovery.rs` | Discovery stages: candidate scan, selection policy and registration handoff |
| `src/app/sessions.rs` | Session picker: active and history sessions, view binding and explicit removal |
| `src/app/terminals.rs` | Terminal spawn/restore, explicit placement, detach/attach/terminate and detached recovery menu |
| `src/app/detail.rs` | Detail/Answer coordination over session-qualified targets and viewports |
| `src/app/playback.rs` | Playback transport, timeline preview, seek and restart/replacement transitions |
| `src/app/managed.rs` | Independent managed session launches, waiting records and registration |
| `src/app/tabs.rs` | Explicit-strip tab operations, automatic Session tab creation and compatibility accessors derived from strips |
| `src/app/panes.rs` | Split, close, nudge, zoom and `pane_areas` geometry |
| `src/app/persist.rs` | Layout/appearance serialization, validation, restore/replace and presets |
| `src/app/input_key.rs` | Keyboard dispatch and settings modal keys |
| `src/app/input_mouse.rs` | Mouse dispatch, drags, wheel, pan and selection gestures |
| `src/ui.rs` | Full-frame rendering, panes, tabs, Detail/Answer/prompt views, PTY cells, settings and hit recording |
| `src/selection.rs` | Selectable visible text ranges revalidated against rendered glyphs |
| `src/layout.rs` | Wall sizes, cached `Flow` geometry, visible-slice lookup and row navigation |
| `src/bsp.rs` | BSP pane tree, focus/neighbors, split/close/resize geometry and dividers |
| `src/context.rs` | Context wall index into round inputs and history references |
| `src/execution.rs`, `src/execution/reveal.rs` | Semantic activity presentation, wall ordering, Detail evidence and paced text reveal |
| `src/answer.rs` | Markdown/HTML to styled terminal lines with inert attributes |
| `src/appearance.rs` | Palettes, themes, color/weight settings, platform config path and atomic preference save |
| `src/shortcuts.rs` | Default bindings, scoped resolution, settings search/rebind and serialization |
| `src/pty.rs`, `src/pty/input.rs` | PTY lifecycle, background output reader, terminal emulator via `pty::emulator`, input encoding and scrollback |
| `src/shell.rs` | Launching-shell detection, installed-shell discovery, labels and fallback selection |
| `src/metrics.rs` | Background CPU/RAM/GPU/disk/network sampling with optional readings |
| `src/data.rs` | Synthetic demo session/event model, deterministic fixtures and demo files |
| `src/session/mod.rs` | Ingestor framing, snapshots, finalized imports and sidecar handoff |
| `src/session/gev.rs`, `src/session/codex.rs` | Harness adapters reducing records into the shared model and projections |
| `src/session/model.rs` | Shared session, activity, occurrence and projection model |
| `src/session/live.rs` | Append-only live recording reader and update publication |
| `src/session/playback.rs` | Normalized schedule and timed delivery of a fixed capture |
| `src/session/semantic.rs` (`tools.rs`, `response.rs`) | Typed semantic views and timing projections; see `docs/SEMANTIC-ACTIVITY.md` |
| `src/app/terminal_access.rs` | Transport-neutral terminal list/capture/input/create/kill operations over `Workspace` |
| `src/ipc/` | Local IPC: endpoint discovery, identity, protocol framing, server, and the `gevh terminal` CLI client |
| `src/bin/bench.rs` | Headless `TestBackend` render timing, `--widths` diagnostics and `--dump` captures |
| `src/bin/inspect/main.rs` | Thin JSON CLI over the session library |

Tests live beside the module they exercise (inline or child `tests.rs` / `*_tests.rs`), plus `tests/duration_terminal.rs` for incremental Crossterm output; shared fixtures live in `tests/fixtures/`.

### Repository support

- `Cargo.toml`, `Cargo.lock` — package and dependency pins copied from `gev-editor`; ask before changing pins.
- `tools/drive_pty.py` — Unix terminal interaction harness (`pyte`) for behavior headless rendering cannot cover. `tools/idle_cpu.py` measures PTY CPU through `/proc`; `tools/dump_image.py` converts bench color dumps to PNG.
- `docs/` — product and design documentation:
  - `docs/playback/README.md` — recorded playback, seeking and Live Detail.
  - `docs/context-wall/README.md` — Context wall, input references and panning.
  - `docs/SEMANTIC-ACTIVITY.md`, `docs/DURATION-PROFILE.md` — semantic views, duration/timing semantics and colors.
  - `docs/SESSION-IMPORT.md`, `docs/TERMINAL.md`, `docs/TERMINAL-ACCESS.md` — import/discovery behavior, terminal input/ownership, and CLI terminal access with its same-user trust boundary.
  - `docs/Flowork.md` — opt-in task management protocol.
- `README.md` — usage, shortcuts and design background. `AGENTS.md` — workflow and documentation rules. `tasks/` — task records and archived verification evidence.
- Local build and scratch trees such as `target/` are not repository components.

### Checks

From the repository root: `cargo build --release`, `cargo test --all-targets`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check`. For input/rendering work, verify resize, tab focus and mouse hit-testing in a real terminal (`python tools/drive_pty.py target/release/gevh` on Unix). For performance work, compare `cargo run --release --bin bench` and use `-- --widths` for glyph diagnostics.
