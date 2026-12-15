## Repo map — gevh

Verified against the source on 2026-12-15. This map covers architecture, ownership boundaries, module responsibilities, relationships and navigation. Local contracts and invariants belong in source comments, product behavior in `docs/`, and historical decisions and verification evidence in `tasks/archive/`. Refresh it when boundaries, responsibilities or relationships change.

### Repository

One standalone Rust package, `gevh`: a shared library and three binaries, with no Cargo workspace.

| Binary | Role |
|---|---|
| `gevh` | Interactive Session TUI |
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
- `SessionView` binds one `SessionId` and lives in `WindowState`; workspace entries never name panes, tabs or views.
- Discovery is split into per-root scanning (`discovery::scan`), register-all policy (`discovery::policy`) and concurrent registration (`Workspace::register_live`).

### Ownership invariants

- `Workspace` owns every `SessionRecord`: its single `SessionSource` (`Demo`, `Static`, `Recorded`, `Live`), installed snapshot, shared projection, picker metadata and lifecycle. Real records and their snapshots are retained for the lifetime of the run until explicitly removed; installing a real source retires demo placeholders, a live registration retires only its own matching waiting-launch placeholder in place in a waiting record without changing the record identity, and removing the default promotes the newest active live session over retained history or creates a fresh demo in the configured mode when none remain. Default selection is explicit: installation and managed launch select the new record, while automatic registration replaces only a demo default. `default_session` names the default inspection target for new views and fallbacks, while active monitoring covers every live record with its own reader. Each explicit managed launch owns its own waiting record and `ShellId` association; registration attaches only to the waiting record owning its shell, and failed launches resolve independently. `playback_session` selects the one active recorded playback transport; selecting another recorded session through the picker switches it and pauses the previous transport in place without resetting its position, while live discovery and inspection never redirect it. `removed_recordings` suppresses automatic rediscovery of explicitly removed paths. Discovery is per-root and register-all with candidate retry cooldown. `SessionId` is monotonic, never reused and never derived from another identity; views and stored Detail targets name sessions by `SessionId`, and a missing session resolves to nothing rather than falling back.
- `Workspace` owns every terminal resource and the monotonic `ShellId` allocator. Placement lives only in explicit `TabKind::Shell(ShellId)` strip tabs; a resource without placement is detached, with no second collection. Closing a Terminal tab terminates that terminal; closing a panel or replacing a layout detaches its pane-owned terminals. `pending_shells` is a restoration plan, not a terminal resource.
- `WindowState` owns the single window's layout, explicit ordered `TabStrip`s with window-local `TabId`s, view registry, interaction focus, tab-keyed Detail/Answer state and zoom. It owns no session data, snapshot, reader, playback engine or projection.
- Each open Session tab owns a distinct `SessionView` with its own mode, selection, scroll, Follow, pan, saved other-mode position and geometry cache; rendering and input always name the view they act on. A Session tab's compact label is derived from its view's record harness prefix (at most five characters) and `SessionId`, so every view of one session shows the same label. Successful live registration ensures one Session tab for the new session: rebound demo/waiting placeholder views are reused, otherwise one Session tab is appended to the focused Session-containing pane, else the last-interacted valid Session pane, else an existing Session-containing pane, else the focused pane, without changing focus or active tabs; duplicate registration, polling and continued ingestion never add or recreate a tab. Automatic vs manual provenance is window-local on `SessionView` (never on `SessionRecord` or in persisted layout): automatic registration tabs, default pane-strip Session views and the restored default slot-0 view are automatic and are pruned when their session reaches `Lifecycle::Ended` or `Lifecycle::Disconnected` (active tabs use the existing tab fallback, without moving focus; other sessions continue), while manually created or deliberately rebound views stay open; records, snapshots, metadata, Detail pins and picker history remain, SessionIds are never reused, and incomplete ingestion/inactivity never closes a tab.
- Stored Detail targets are session-qualified; unpinned Detail follows the last-interacted Session view, Live follows its source session's live target, and a pin stays fixed to its target. Live and Pin are mutually exclusive per pane; a missing session or target stays unavailable.
- Layout replacement validates the whole file before mutating state and never starts processes; restored terminals reserve fresh `ShellId`s and are spawned explicitly by `open_restored_terminals`. Applying a layout preset replaces inspection views and pins while preserving workspace sessions and terminal resources. Saved tabs use the existing `layout.conf` vocabulary; explicitly shared shells are test-only and never persisted.
- `main` owns preference disk I/O; `App`, BSP and shortcuts serialize their state. Files are `appearance.conf`, `shortcuts.conf` and `layout.conf` under the platform config directory's `gevh/`.
- Rendering is hit-test driven: `ui::draw` rebuilds `App::hits` from the frame it drew; input validates recorded targets against current strips and state before acting. Selection text is revalidated against rendered glyphs, and clipboard copy follows the next draw.
- The event loop redraws only on change; `App::next_wakeup()` returns the next deadline or `None` when nothing can change.

### Source modules

| Location | Responsibility |
|---|---|
| `src/main.rs` | Interactive entry point: arguments, terminal setup, preferences, event loop, OSC 8 links and clipboard |
| `src/lib.rs` | Shared module declarations and public re-exports |
| `src/app.rs` | `App` state (including `ShellId`), input routing, frame scheduling, layout/zoom coordination and wall projection helpers |
| `src/app/workspace.rs` | Session and terminal ownership: `Workspace`, `SessionRecord`, `SessionId`, retention and discovery state |
| `src/app/window.rs` | `WindowState`: layout, strips, views, focus, inspection state, zoom, restoration slots and render knobs |
| `src/app/tab_strip.rs` | `TabId`, `Tab`, `TabKind` and ordered active `TabStrip` invariants |
| `src/session_view.rs` | Per-view Session presentation/inspection state and the `Views` registry |
| `src/app/discovery.rs` | Discovery stages: independent per-root candidate scan, register-all policy, per-root error collection |
| `src/app/sessions.rs` | Session picker: enumerate, bind one view, switch recorded playback target, explicitly remove a record |
| `src/app/terminals.rs` | Terminal spawn/restore, explicit placement, detach/attach/terminate and detached recovery menu |
| `src/app/detail.rs` | Detail/Answer coordination over session-qualified targets and viewports |
| `src/app/playback.rs` | Playback transport, timeline preview, seek and restart/replacement transitions |
| `src/app/managed.rs` | Independent managed session launches, waiting-record association, concurrent registration and unconditional live-reader polling |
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
| `src/pty.rs`, `src/pty/input.rs` | PTY lifecycle, background output reader, `vt100` screen snapshots, input encoding and scrollback |
| `src/shell.rs` | Launching-shell detection, installed-shell discovery, labels and fallback selection |
| `src/metrics.rs` | Background CPU/RAM/GPU/disk/network sampling with optional readings |
| `src/data.rs` | Synthetic demo session/event model, deterministic fixtures and demo files |
| `src/session/mod.rs` | Ingestor framing, snapshots, finalized imports and sidecar handoff |
| `src/session/gev.rs`, `src/session/codex.rs` | Harness adapters reducing records into the shared model and projections |
| `src/session/model.rs` | Shared session, activity, occurrence and projection model |
| `src/session/live.rs` | Append-only live recording reader and update publication |
| `src/session/playback.rs` | Normalized schedule and timed delivery of a fixed capture |
| `src/session/semantic.rs` (`tools.rs`, `response.rs`) | Typed semantic views and timing projections; see `docs/SEMANTIC-ACTIVITY.md` |
| `src/bin/bench.rs` | Headless `TestBackend` render timing, `--widths` diagnostics and `--dump` captures |
| `src/bin/inspect/main.rs` | Thin JSON CLI over the session library |

Tests live beside the module they exercise (inline or child `tests.rs` / `*_tests.rs`), plus `tests/duration_terminal.rs` for incremental Crossterm output; shared fixtures live in `tests/fixtures/`.

### Repository support

- `Cargo.toml`, `Cargo.lock` — package and dependency pins copied from `gev-editor`; ask before changing pins.
- `tools/drive_pty.py` — Unix terminal interaction harness (`pyte`) for behavior headless rendering cannot cover. `tools/idle_cpu.py` measures PTY CPU through `/proc`; `tools/dump_image.py` converts bench color dumps to PNG.
- `docs/` — product and design documentation:
  - `docs/playback/README.md` — recorded playback, seeking and Live Detail.
  - `docs/context-wall/README.md` — Context wall, input references and panning.
  - `docs/SEMANTIC-ACTIVITY.md`, `docs/ACTIVITY-DURATION.md`, `docs/MODEL-RESPONSE-TIMING.md`, `docs/DURATION-PROFILE.md` — semantic views, duration evidence, response timing and colors.
  - `docs/SESSION-IMPORT.md`, `docs/TERMINAL.md` — import/discovery behavior and terminal input/ownership.
  - `docs/inference-dots/README.md` — Execution wall visual review.
  - `docs/R1-RESPONSIBILITY-MAP.md` — historical R1 decomposition record.
- `README.md` — usage, shortcuts and design background. `AGENTS.md` — workflow and documentation rules. `tasks/` — task records and archived verification evidence.
- Local build and scratch trees such as `target/` are not repository components.

### Checks

From the repository root: `cargo build --release`, `cargo test --all-targets`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check`. For input/rendering work, verify resize, tab focus and mouse hit-testing in a real terminal (`python tools/drive_pty.py target/release/gevh` on Unix). For performance work, compare `cargo run --release --bin bench` and use `-- --widths` for glyph diagnostics.
