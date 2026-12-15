# Structural consolidation

- H1 — Workspace and shell ownership
  - H1.1 — Implemented. Built-in and saved layout replacements release the old panes’ shells, including when a preset reuses pane IDs. Shared shells stay available, and invalid restores preserve the workspace. Three live-PTY regression tests cover these paths on Windows.
  - H1.2 — Implemented. Monotonic `ShellId` keys in a `BTreeMap` preserve creation order and remove shell index repair from tab and pane closure.
  - H1.3 — Provisionally accepted. Built-in and saved layouts share a reset path, pane closure clears invalid input targets through the same cleanup, and tab closure detaches the closed tab before releasing an unselected shell. Ownership stays in `App` because these operations already coordinate tab and input state there.
- H3 — Accepted. Both binaries use the package library in `src/lib.rs`. Shared inline tests run once in the library, and entry-point responsibilities stay in the binaries.
- H4 — Accepted. Detail tabs follow shared Session selection or pin a live event by ID. Detail and Answer scroll independently per pane, and Session navigation uses the receiving pane’s tile geometry. Independent Session scroll positions are deferred.
- H5 — Layout parsing and validation.
- H6 — Modal input routing and tab enumeration.
- H7 — Dead code, minor duplication and documentation cleanup.
- H2 — Benchmark correctness, deferred until structural consolidation is complete. Preserve the synthetic rendering benchmark and visual fixtures in the meantime.

# Feature development

- T1 — Implemented, pending manual acceptance. [Terminal input and Windows checks](docs/TERMINAL.md) cover focus, pane hit-testing, negotiated input and the stock ConPTY limits.

- Native pane-aware text selection — Implemented for Shell, Detail, Feedback, and Request. Mouse release and Ctrl+C with an active selection copy through OSC 52. A focused terminal receives Ctrl+C without a selection. Ctrl+G shows Session for workspace shortcuts. Selection is limited to the visible viewport. Shift+left drag selects terminal text when the outer terminal delivers it.

# Multi-harness sessions

- First implementation — Headless gev and Codex import, Execution and round Context implemented. [Contract, fixtures and Windows verification](docs/SESSION-IMPORT.md). Accepted for the documented offline fixtures only. Managed gev verification is tracked below.
- Incremental ingestion — Accepted after focused verification of stable IDs, delayed correlation and replay in `gevh::session`. See the [append contract](docs/SESSION-IMPORT.md#append-api).
- Real-data Execution wall — Implemented for explicit local snapshots. One brick per normalized activity in observed order. Detail follows selection or pins by full activity ID. Missing timing and usage stay unknown. Commands retain their own outcomes. Both modes share `layout.conf` and preserve the Detail toolbar and bottom selectors. Imported dropdowns are read-only. A valid `execution-layout.conf` seeds a missing shared layout and remains untouched. Imported Detail shows content and results first, with UTC epoch times and full identifiers in metadata.
- Imported session fidelity — Codex base instructions, recorded messages, and final answers appear in source order alongside model rounds, tool calls and recorded shell and file activities. Detail presents visible reasoning and structured execution fields, with source records and evidence in metadata. Verified locally against a private four-turn rollout. [Milestone and coverage](tasks/archive/2026-12-13-imported-session-fidelity/index.md).
- Semantic accuracy — G1 and G2 accepted within their verified scope. Same-row model ties use wall order, response boundaries and coverage have separate labels, and nested commands keep their own evidence. [Milestone](tasks/archive/2026-12-13-semantic-accuracy.md) and [rendered comparisons](docs/SEMANTIC-ACTIVITY.md#rendered-detail-examples).
- Inference dots and Execution grouping — Accepted after manual visual evaluation of `85c532f`. Each model closes a hue interval in wall order. Three shades distinguish input, operations and output. [Milestone](tasks/archive/2026-12-13-inference-dots.md) and [rendered comparisons](docs/inference-dots/README.md).
- Context wall — Accepted after manual visual verification of `f6f027f`. [Original milestone](tasks/archive/2026-12-13-context-wall.md).
- Session density and Context axes — Accepted after manual visual verification. Four sizes, unwrapped rounds and sampled input-token references. [Milestone](tasks/archive/2026-12-13-session-density.md) and [rendered comparisons](docs/context-wall/README.md#density-comparisons).
- Context panning and latest input indicator — Accepted after manual visual verification. [Milestone](tasks/archive/2026-12-13-context-pan.md).
- Recorded-session playback and Live Detail — Accepted. The timeline controls replay native observations through the Ingestor. Live follows activity IDs in either mode and Detail simulates streaming from recorded content. [Milestone](tasks/archive/2026-12-13-playback.md) and [rendered states and manual checks](docs/playback/README.md).
- Activity duration — Accepted. Imported Execution Detail shows the activity’s duration and its source. [Milestone](tasks/archive/2026-12-13-duration.md) and [coverage, threshold recommendations and rendered examples](docs/ACTIVITY-DURATION.md).
- Model response intervals — Accepted within the verified scope. Imported Execution Detail shows sampled input-to-accounting and first projected output intervals with native observation times. A provisional accounting-gap check qualifies heatmap use. [Milestone](tasks/archive/2026-12-13-model-timing.md) and [coverage and rendered Detail](docs/MODEL-RESPONSE-TIMING.md).
- Duration profile and compact Execution timing — Accepted after the [terminal rendering correction](tasks/archive/2026-12-13-duration-terminal.md). [Rendered comparison and settings](docs/DURATION-PROFILE.md) · [Milestone](tasks/archive/2026-12-13-duration-profile.md)
- Timing fallback, selection continuity and session progress — Accepted after manual verification. [Milestone](tasks/archive/2026-12-13-timing-selection-progress.md) · [Rendered examples and checks](docs/DURATION-PROFILE.md#manual-acceptance)
- Collapsible playback timeline and seeking — Accepted for recorded sessions. The full-width timeline previews elapsed time during a drag and installs the corresponding Ingestor snapshot on release. [Milestone](tasks/archive/2026-12-13-playback-timeline.md) · [Rendered examples, measurements and checks](docs/playback/README.md#rendered-examples)
- Managed gev — Accepted. [Task](tasks/archive/2026-12-13-managed-gev.md) and [launch and lifecycle](docs/SESSION-IMPORT.md#managed-gev).
- L3 — Ordinary terminal attachment implemented locally, awaiting manual acceptance. [Task](tasks/archive/2026-12-13-l3.md) and [workflow, ownership and limitations](docs/SESSION-IMPORT.md#ordinary-terminal-panes). Future harnesses need explicit path registration and reliable session-end evidence.
- Deferred — Clickable related-activity navigation after correctness evaluation, general recording discovery, Claude reader, profile and session discovery and runtime control.

# Independent Session views

- L4.0 — Accepted; the milestone is complete and physically verified on 2026-12-15. Each open Session tab owns its identity, display mode, brick size, selection, scroll, Follow, Context pan and geometry; rendering, input, Detail routing, live updates, playback and recording replacement all name the view they act on, with one reset implementation for every replacement path. [Acceptance matrix, evidence and limitations](tasks/archive/evl-l4-0e-acceptance-1215-0005.md).
- L4.0a — Accepted (integrated acceptance L4.0e). Session presentation and inspection state lives per view in `src/session_view.rs`, and rendering and input name the view they act on. [Task](tasks/archive/refactor-session-view-state-1214-2051.md).
- L4.0b — Accepted (physical acceptance: independent display modes across Session tabs). Each open Session tab owns its view, so two panels or two tabs in one panel render and inspect independently; an unpinned Detail reads the Session view input last reached. [Task](tasks/archive/feat-independent-view-rendering-1214-2158.md).
- L4.0c — Accepted. Navigation and input respect that ownership across two panels, two tabs in one panel, both modes at once, resizing, zoom, tab close/reopen and Detail routing; a Context pan now becomes the Detail source and the demo prompt reveal targets a Session view that is on display. [Task](tasks/archive/feat-independent-session-input-1214-2253.md).
- L4.0d — Accepted. Shared session updates, recorded playback and Detail linking hold per view: one clock, one projection, a deterministic Detail source with a fallback when it closes, pins that wait through seeks, and restart/seek/replacement reset rules; a resize no longer re-scrolls a parked wall onto its own selection. [Task](tasks/archive/feat-live-detail-playback-1214-2326.md).
- L4.0e — Accepted. Integrated acceptance of L4.0a–d: the fifteen-part contract is verified item by item, three of the ten opt-in tests ran on this host (raw PTY bytes, discovery cost, idle probe) and one timing harness ran with a fixture substituted for the private rollout, the rest are recorded as unavailable. Two reset defects were reproduced and corrected: attaching a different live recording and restarting the demo stream both let a Context pan, a saved mode position and a pending mapped reveal name slots of a session that was gone. One reset method now covers every replacement path, and the eight `bench --dump` configurations are byte-identical to the checkpoint. [Task, acceptance matrix and physical checklist](tasks/archive/evl-l4-0e-acceptance-1215-0005.md).
- L4.1a — Implemented, awaiting evaluation. A session is an owned resource: `SessionRecord` in a `BTreeMap` registry in `src/app/workspace.rs`, identified by a monotonic, never-reused `SessionId` independent of shells, views and panes. One `SessionSource` enum distinguishes live, static, recorded and demo sessions; the record owns the reader and binding lifecycle, the installed snapshot (which survives reader teardown), the playback engine and recording clock, the demo data and clock, the Execution/Context projection and the Live target. `App` keeps only delegating accessors and window-local playback gestures. Single-session operation is unchanged: registration replaces the current record, and no history is retained. [Task, ownership map, tests and evidence](tasks/feat-l4-1a-session-ownership-1215-1030.md).
- Outstanding (maintenance) — PTY launch-directory collision: two shells spawned in one clock tick collide on `gevh-<pid>-<nanos>` and the second launch fails with `AlreadyExists`. Two full-suite test failures in L4.0e traced to PTY launches rather than Session views; `split_focused` also hides a `spawn_shell` error by showing Detail. Pre-existing, not investigated. [Record](tasks/fix-pty-launch-collision-1215-0018.md).
- Outstanding (verification) — five opt-in tests still need prerequisites this host lacks: three private-rollout cases need `GEVH_REFERENCE`, and both `installed_gev` cases need an installed gev whose editor extension is registered with environment inheritance. [Prerequisites and results](tasks/archive/evl-l4-0e-acceptance-1215-0005.md#opt-in-tests).

## Trying the Session walls

Run in PowerShell from the repository root. The final example selects the most recently modified rollout from the default local Codex sessions directory.

```powershell
cargo build --release
.\target\release\gevh.exe --session gev tests/fixtures/gev/direct/events.jsonl
.\target\release\gevh.exe --session gev tests/fixtures/gev/need/events.jsonl
.\target\release\gevh.exe --session codex tests/fixtures/codex.jsonl
.\target\release\gevh.exe --session codex tests/fixtures/window.jsonl
.\target\release\gevh.exe --session codex tests/fixtures/context-window.jsonl
.\target\release\gevh.exe --session gev tests/fixtures/broken.jsonl
$rollout = Get-ChildItem "$HOME/.codex/sessions" -Recurse -File -Filter 'rollout-*.jsonl' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if ($rollout) { .\target\release\gevh.exe --session codex $rollout.FullName }
```

Execution opens by default. Click **Execution / Context** in the Session toolbar to switch walls. Use `t` or the toolbar minus and plus buttons to change size independently in each mode. Select a brick or dot by clicking or using the arrows. In Context, drag with the middle button or pan horizontally with Shift+Left, Shift+Right, a horizontal wheel or Shift+wheel. Each upward arrow lines up with a sampled model dot. A right arrow keeps the newest recorded input count visible when its dot is farther right. Enter opens Detail in the current pane. If a saved layout opens on Detail, select the Session tab to return to the wall. Press `p` in Detail to pin or resume following. Use Page Up and Page Down to scroll. Click Live in Detail to follow recorded activities and use the timeline to replay or seek. Click ▼ to collapse it and ▲ in the bottom bar to expand it. F12 → Display → 4 also toggles the timeline. Imported text stays inert. Open the file again to see newly appended records. Run `gevh` without arguments for the synthetic demo.

# Application decomposition (R1)

Behaviour-preserving split of `src/app.rs` before independent evaluation. No architecture, state-ownership or rendering change; the [R1 responsibility map](docs/R1-RESPONSIBILITY-MAP.md) has the per-file before/after and the list of responsibilities kept centralized for L4.1.

- R1.1 — Accepted. The six `#[cfg(test)]` modules that filled most of `src/app.rs` (5,745 lines, 114 tests) moved to `src/app/*_tests.rs` as child modules, so every test keeps its `app::<module>` path and private-`App` access; the 282-test inventory is unchanged. [Task](tasks/archive/refactor-app-test-module-relocation-1215-0107.md).
- R1.2 — Accepted. Six operational responsibilities moved into child `impl App` modules: keyboard dispatch, mouse dispatch and gestures, terminal ownership, layout/appearance persistence, tab operations, pane operations. 30 methods, 3 types and 2 fields widened to `pub(super)`; 84 + 70 = 154 methods accounted for; the eight `bench --dump` configurations are byte-identical. [Task](tasks/archive/refactor-r1-2-app-decomposition-1215-0110.md).
- R1.3 — Accepted. Detail/Answer coordination moved to `src/app/detail.rs` and the playback transport to `src/app/playback.rs`; `src/app/viewport_tests.rs` (3,517 lines, 56 tests) split by responsibility into `view_tests`, `nav_tests`, `detail_tests`, `live_tests`, the narrowed `viewport_tests` and a shared `test_support`, with 37 test-path changes and no test-body edits. [Task](tasks/archive/refactor-r1-3-module-boundaries-1215-0148.md).

- R1 close-out — Accepted at `3437dac` after independent evaluation by Hana and Ether, neither reporting a blocking defect. The close-out restored the 59 baseline comment lines the test split dropped, wrote the counting conventions into the responsibility map, and removed visibility the compiler proves unnecessary (`insert_missing_shell`, nine `Inspection` fields). [Acceptance and corrections](docs/R1-RESPONSIBILITY-MAP.md#acceptance).
- Outstanding (maintenance) — ten shell/PTY tests fail on the Linux evaluation host (`layout_tests` terminal-restore cases, `shell_identity_tests`, `managed::tests::growing_pty`). Pre-existing since L4.0e, recorded in the R1.3 task and L4.0e acceptance, not investigated.
- Outstanding (maintenance) — one integration-target failure on the Linux evaluation host; `tests/duration_terminal.rs` is the only integration target. Reported by evaluation, pre-existing, not investigated here.
- Outstanding (verification) — no cross-platform CI. Linux results come from the evaluators' manual runs, so the Windows-only PTY and shell behaviour has no automated Linux coverage.
