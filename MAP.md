## Repo map — gevh

Verified against the local source on 2026-12-13 through semantic Detail integration. Refresh when the repository's structure or contracts change.

### What this repo is

One standalone Rust package, `gevh`, with a shared library, three binaries, and no Cargo workspace. `gevh` is the interactive Session TUI; `bench` renders the same application headlessly. A separate `inspect` binary reads local snapshots. All build into `target/`. Demo event streams and model answers are synthetic; shell tabs run real processes. There is no runtime integration with `gev`, `gev-editor`, or `gev-ai`.

### The map

#### Application (`src/`)

`src/lib.rs` — declares the shared application modules once. Application modules are private and selected types and functions are re-exported for the TUI and bench. Shared inline tests run in the library target.

`src/main.rs` — interactive entry point. Optional [recorded playback](docs/playback/README.md) with `--session codex|gev FILE` loads a static snapshot and its recording through `App::load_recording` before entering the terminal. `--gev FILE` starts a managed workspace without loading or saving the shared pane layout. No source flag starts the demo. Handles terminal setup/cleanup, preference loading/saving, metrics receiver, and dirty-frame event loop. Coordinates animation deadlines, 16 ms PTY polling, and 250 ms metrics checks; polling alone must not trigger redraws. Emits demo OSC 8 file links and requested OSC 52 clipboard writes after drawing because ratatui filters escapes from cells.

`src/app.rs` — `App` state and behavior: session clock, manual questions, input routing, settings, pane/tab ownership, split/close/resize, transient pane zoom, layout serialization, and OS file opening. Session presentation state is not global: each Session view owns its mode, brick size, selection, scroll, follow, Context pan and geometry in `src/session_view.rs`, and every operation names the view it acts on (`App::view_id`, `toggle_wall_in`, `refresh_layout(view, width)`). Every open Session tab owns one view: `sync_session_views` allocates on tab creation, split and layout restore, and drops the views of closed tabs, closed panes and replaced layouts, so two panels or two tabs in one panel inspect independently. `session_focus` records the view input last reached; it is the default source for unpinned Detail. Shared session data, the derived projection (`wall_ids`, `wall_groups`, `context`, `live_id`) and the recording clock stay on `App`. `App::toggle_zoom` records the focused pane as presentation state only; `App::pane_areas` returns that pane alone for the draw and hit-test pass, so the BSP tree, ratios, tabs and saved layout are never rewritten. `App::settle_zoom` drops an override whose pane lost focus or disappeared, and structural changes clear it. `pane::Kind` lives here; Session, detail (`D`), answer (`A`), System prompt, and shells are peer tab types. `tick()` reports changes; `next_wakeup()` supplies animation/event deadlines and elapsed-time refreshes for visible running Details. Removed bottom-bar diagnostics have no frame timing or self CPU sampler.

`src/session_view.rs` — per-view Session presentation and inspection state: Execution/Context mode, brick size per mode, selection, scroll, Follow, Context pan, the saved position of the other mode, reflow anchor, and the `Flow` geometry cache. `SessionView::slots` is the derived slot count of the current mode (activities vs round inputs); the live demo wall reads the shared arrival counter instead. `Views` is a registry keyed by stable `SessionViewId` that only allocates, looks up and drops views; identities increase and are never reused. `App` keeps the map from `(pane, tab)` to view id (`App::view_id(pane, tab)`), allocates a view per open Session tab and reindexes every view from the shared projection in `App::sync_wall`. Mode toggles, reflow and navigation live here so geometry and slot count always change together; a view cannot hold geometry built for another mode's slot domain.

`src/ui.rs` — full-frame rendering: BSP panes, tile board, tabs, detail/answer/prompt views, PTY cells, settings, menus, and scrollbars. Panes come from `App::pane_areas`, so a zoomed pane is drawn alone over the tree area with its tab strip, no dividers and a `ZOOM` badge on its top border. Both modes show the same Detail toolbar and bottom selectors. Imported dropdowns are read-only, with session status aligned right as space permits. Imports support Session, Detail and shell tabs. Rebuilds `App::hits` each frame; mouse handling must use these recorded rectangles rather than independently reconstructing geometry.

`src/selection.rs` — pane- and view-owned visible text ranges. Validates ranges against the current rendered glyphs, highlights wide glyphs as units, and extracts rows without pane chrome or scrollbar gutters.

`src/data.rs` — synthetic `Session`/`Event` model, deterministic generation, question/answer fixtures, and real demo files seeded under `<tempdir>/gevh-demo/`. Events are arrival-ordered; running/finished status is derived from the clock rather than mutated state.

`src/execution.rs` — presents `Session::semantic_activity` on the imported wall and in Detail. `wall_order` breaks same-row model and output ties for display and references. `App::sync_wall` counts preceding rounds in that order and resolves selection, viewport anchors and Detail by ID. `ui::draw_execution_tile` draws dots or activity glyphs using round hues or the Execution-only semantic duration palette in `src/appearance.rs`. Execution Detail leads with the matching measured or inferred timing and keeps endpoint evidence in Metadata. The six categories share header metrics, styled content and validated workspace file targets. Script wrappers and nested commands retain separate metrics. Expanded Metadata shows source records, identifiers and evidence.

`src/execution/reveal.rs` — clips styled Detail segments on grapheme or line boundaries using the playback age of the source record. Only a visible, unfinished reveal requests another frame. Metadata and Context occurrences stay unmodified.

`src/context.rs` — [Context wall](docs/context-wall/README.md) row ranges point into the shared `Round.inputs` arrays. The index tracks history membership, source records and compaction lines. `App::toggle_wall` maps dots by activity ID and inputs by recorded ownership, then reveals the destination after layout. `Context::sample_usage` selects up to four recorded input counts per snapshot. `ui::draw_input_references` shares `Flow::screen_x` with their model dots and reserves the right edge for the newest sample when its dot lies beyond it. `App::drag_context` uses the originating wall’s geometry. Shift+Left, Shift+Right and horizontal wheel events share `App::pan_horizontal`. `App::sync_wall` installs both indexes with the snapshot. `ui::draw_wall_area` looks up visible slots and reuses the Execution palette and dot renderer. For the selected input, `Session::semantic_input` and `execution::input_detail` reuse message and tool formatting. Fixture and interaction tests live in `src/context/tests.rs`.

`src/layout.rs` — four tile sizes and cached geometry (`Flow`), visible-slice lookup and row navigation. Execution and the demo use a single grid. Context uses a fixed number column and one unwrapped row per round. Horizontal scrolling is measured in occurrences. Width, count, glyph mode, size, mode switches or changed round lengths invalidate geometry. Both axes use `usize` until clipped to the terminal.

`src/bsp.rs` — pane tree, focus/neighbors, split/close/resize geometry, divider rectangles, pane membership (`contains`) and tree preferences. `Horizontal` divides width (side by side); `Vertical` divides height (stacked). Ratio belongs to the first child; reserve one divider cell and give the remaining space to the children without gaps.

`src/pty.rs` — `portable-pty` child lifecycle, background output reader, synchronized `vt100` parser, screen snapshots, input, scrollback, resize, and terminal replies. Assigns child-only GEVH_PANE_ID and private gev logging roots when unconfigured. Handles ConPTY cursor-report requests; dropping a tab kills and waits for its child.

`src/pty/input.rs` — PtyTab reads the current parser modes, encodes keys, paste and mouse reports and decides whether a wheel event needs host scrollback. App captures gestures by pane, shell and button, clamps them to visible content and reserves Shift+left drag for selection.

`src/shell.rs` — launching-shell detection through parent processes, installed-shell discovery, labels, and fallback executable selection. PTY creation uses this module; Bash starts in interactive login mode.

`src/answer.rs` — Markdown (`pulldown-cmark`) and static HTML to styled terminal lines. Attributes remain inert: model-output links/resources are not opened or executed.

`src/shortcuts.rs` — default bindings, scoped key resolution, settings search/rebinding, and shortcut serialization.

`src/appearance.rs` — palettes, configurable Session colors/text weight, platform config path, and shared temporary-file/rename preference writer.

`src/metrics.rs` — background system sampling every five seconds; platform implementations for CPU, RAM, GPU, disk, and network. Unavailable readings remain optional.

`src/session/` — public headless ingestion. `mod.rs` frames bytes and provides open snapshots and finalized imports. `gev.rs` and `codex.rs` reduce records into the shared model and projections in `model.rs`. Codex pairs message completion evidence with message activities by native ID and role. `semantic::SemanticActivity::duration` qualifies recorded, timestamp-derived and wrapper timing. Library tests replay `tests/fixtures/`.

`src/app/managed.rs` owns the live binding (PTY ShellId, harness, native ID, explicit path and reader lifecycle). App::discover polls eligible PTY roots together every 250 ms while free. The gev adapter in `src/session/gev.rs` validates direct children, and per-tab seen paths prevent repeats. App::register shares explicit attachment across ordinary and managed launches. App::poll_managed drains on session_end or loss of the pane. The bottom bar in `src/ui.rs` reports ambiguity and observation state.

`src/session/live.rs` polls one resolved file on a worker. Append batches go through Ingestor, with sidecar readiness delegated to gev. Only the latest changed snapshot waits for the UI.

`src/session/playback.rs` — caches native lines and gev payloads at load time and feeds due bytes to a fresh Ingestor. `App::snapshot` exposes the current open snapshot or the finalized session. `execution::session_progress` reads the selected activity’s first observation and the recording length from this same normalized schedule. The normal tick and wakeup path schedules bounded batches using Instant. For recordings only, `ui::draw_timeline` shares the playback frame deadline with Detail. The full-width row and bottom-bar expand button route through `HitRects` and `App::handle_mouse`. Transport actions use `App::playback_control`. `TimelineDrag` previews a time against the captured track. On release `Playback::seek` feeds the due prefix or suffix through the same delivery path, marks that prefix fully revealed and stops at EOF. `App::seek` reindexes both walls and Live Detail through `sync_wall` and clamps unavailable slots without changing pins. Each Detail can independently follow the latest explicit activity or observation by ID. The playback interaction tests live in `src/app/playback_tests.rs`.

`src/session/semantic.rs` with `semantic/tools.rs` and `semantic/response.rs` — [typed semantic views](docs/SEMANTIC-ACTIVITY.md) over the same session evidence. `Session::semantic` projects activities in observation order and `semantic_activity` reprojects one stable ID. Tool response timing checks a single scoped native call and result against the same observation clocks. Model response timing joins sampled round members to native observations in the current snapshot. It qualifies accounting gaps separately from activity duration. Independent of the renderer and the inspector JSON format.

`src/bin/inspect/main.rs` — thin JSON CLI for the [session library](docs/SESSION-IMPORT.md). No application state or rendering dependency.

`src/bin/bench.rs` — `TestBackend` render timing, `--widths` diagnostics, and `--dump` text/color-buffer captures. Uses the shared library for application state and rendering.

#### Repository support

`Cargo.toml`, `Cargo.lock` — package/dependencies; `default-run = "gevh"`. Rust 1.88+ required. Ask before changing dependency pins copied from `gev-editor`.

`tools/drive_pty.py` — Unix terminal interaction harness using `pyte`; exercises behavior absent from headless rendering.

`tools/idle_cpu.py` — Linux `/proc` CPU measurement through a PTY. `tools/dump_image.py` converts benchmark color dumps to PNG using Pillow and a Linux font path.

Historical `docs/` captures are deleted in the current working tree. Generate fresh captures with `bench --dump` and diagnostics with `bench --widths`; these remain supported.

`README.md`, `AGENTS.md` — usage/design background and editing rules. Historical measurement sections describe their original measurement environments.

`target/`, `chrome-headless-shell/`, `temp/`, `.exe/` — local build/tool/scratch material, not additional Cargo components. No CI configuration or separate integration-test directory is present.

### Cross-module contracts

**Preferences.** `main` owns disk I/O; `App`, BSP, and shortcuts serialize their respective state. Files are `appearance.conf`, `shortcuts.conf`, shared `layout.conf` under the platform config directory's `gevh/` (`APPDATA`, macOS Application Support, or XDG config/`~/.config`). The Display setting `timeline` defaults to true and is independent of the bottom bar. Optional `execution_size` and `context_size` entries in `appearance.conf` use the existing Size labels. The event loop saves toolbar and shortcut changes. Appearance can fall back to legacy `gev-pro/appearance.conf`. When the shared file is missing, a valid legacy `execution-layout.conf` can seed it without changing the original. Layout saves the tree, the focus and one line per pane with its whole tab strip in order — active position, extra Session tabs, closed defaults and terminal slots — so `App::pane_tab_slots` writes what `App::restore_layout` reads back; four-field lines from older builds still load unchanged and are upgraded on the next save. A terminal slot is `terminal` or `terminal@<shell>`: the second names the executable `PtyTab` was started with, `%`-escaping the `,` and `|` separators, so each tab reopens its own shell. The generic token keeps following the configured default and is pinned to that path on the next save. A saved shell that will not start becomes a `MissingShell`: the tab stays in the strip, its body says so, and the pane is never silently given a different shell. Terminal slots are rebuilt by `App::open_restored_terminals`, which `main` runs after a restore and `App::choose_layout` runs after a preset, so restoring a layout never starts a process by itself. Imports temporarily display Detail or Session in place of demo-only tabs. Pins and selections stay local to each launch.

**Shell identity and ownership.** `App` stores PTYs in a `BTreeMap<ShellId, PtyTab>` keyed by monotonically assigned, workspace-local IDs, and `PtyTab` records the executable it ran so the tab can be persisted by shell rather than by label. Key iteration gives creation order. Pane selections, closed-tab markers and UI hit targets use the same IDs. `App::insert_shell` takes the owning pane and is the only way in, so every shell a key press, a split, a managed launch or a restored tab creates belongs to exactly one pane: Ctrl+R gives the focused pane its own shell, and a split gives the new pane its own. Pane strips, saved layouts and restored terminals count only owned shells. An owner-less shell is the explicit-attachment model: it is displayed in every pane and survives layout replacement, but no user action creates one, so sharing cannot happen implicitly and it is never persisted. Closing a pane releases its owned shells, including hidden ones. Closing a shared shell tab or its selecting pane releases the shell when no remaining pane selects it. Validated layout replacement resets pane state, drops pane-owned PTYs, and retains shared PTYs under their existing IDs. Pane closure and layout replacement invalidate cached input targets tied to the old geometry.

**Detail and Answer viewports.** An unpinned Detail reads the Session view input last reached (else the first view allocated, which is the pane that existed before any split); `App::detail_in_context` uses the same view, so Detail presentation and its selection never disagree about the mode. Pinned Detail and Live are unchanged, and a tab binds to a demo event, imported activity or round input by ID with `p` or the Pin control. Each pane owns its Detail and Answer scroll geometry. Tab switching preserves it, and closing the owning tab or pane discards it. Layout replacement and demo restart clear pins. A recording restart retains pins and waits for their evidence. Live and Pin are mutually exclusive in each pane. Layout files retain the same format. Session input uses the receiving pane’s dimensions with that view’s Flow cache. The Session toolbar toggles Execution and Context on imports. Each mode remembers its own selection and scroll anchor. Input IDs use the model ID and input index, including when pinned in Execution.

**Rendering and input.** `main → App/ui`; UI consumes `App::pane_areas` (the BSP geometry, or the single zoomed pane) with Flow geometry and records hit targets for App input, so zoom needs no second mouse-routing path and `App::current_geometry` compares against the same list. Each pane resolves the Session view it draws with `App::view_id(pane, tab)` — one view per open tab, so the same frame can draw Execution and Context at different widths — and passes that id down; `ui::draw_wall_area` mutates only that view (reflow, reveal, ensure-visible) before the paint pass reads it, so no view is installed or swapped during a frame. PTY output updates the emulator off-thread and signals the application; the renderer consumes snapshots. Preserve wide-cell continuation handling when changing PTY rendering. Shell, Detail, Feedback, and Request register selectable content rectangles alongside control hit targets. App routes controls first and snapshots rendered glyphs only during a selection. Mouse release and Ctrl+C over an active selection queue a clipboard copy after render revalidation. Layout focus owns keys and paste. Terminal Ctrl+C and Escape bypass global shortcuts regardless of registration. Wheel and click handling resolve the receiving pane’s view before changing mode, selection, size or pan.

### Binary footprint

Measured on Windows on 2026-12-12 with `cargo build --release` before and after H3, both with the same pre-existing worktree edits. Sizes are executable bytes on disk.

| Binary | Before H3 | After H3 | Change |
|---|---:|---:|---:|
| `gevh.exe` | 1,620,992 | 1,645,056 | +24,064 (+1.5%) |
| `bench.exe` | 987,136 | 999,424 | +12,288 (+1.2%) |

L4.0a re-measured the same command on 2026-12-14 with the current toolchain, before (`b0d49a0`) and after the Session-view extraction: `gevh.exe` 2,553,856 → 2,575,872 (+0.86%), `bench.exe` 1,516,544 → 1,529,856 (+0.88%). Absolute sizes differ from the table above because the toolchain changed; only that pair is directly comparable.

L4.0b re-measured `cargo build --offline --release` on 2026-12-14, before (`753203c`, separate worktree) and after the per-tab view allocation: `gevh.exe` 2,575,872 → 2,610,176 (+1.33%), `bench.exe` 1,529,856 → 1,566,208 (+2.38%). Both binaries' `--dump` output is byte-identical to the baseline for eight configurations (defaults 120x34, `--large`, `--emoji`, `--select 5`, `--scroll 9`, `--split h`, `--split v --detail --select 2`, `--stress`), so single-pane rendering did not change.

### Checks

Run from the root: `cargo build --release`, `cargo test --all-targets`, `cargo clippy --all-targets -- -D warnings`, and `cargo fmt -- --check` (`cargo fmt` after Rust edits). Tests live inline in source and in `tests/duration_terminal.rs` for incremental Crossterm output; `cargo test --lib bsp::` focuses on pane geometry. For input/rendering edits, verify resize, tab focus, and mouse hit-testing in a real terminal; on Unix use `python tools/drive_pty.py target/release/gevh`. For performance edits, compare `cargo run --release --bin bench` before/after; use `-- --widths` for glyph diagnostics.
