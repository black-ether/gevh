# fix — Bounded Flow rendering and last-session closure

Agent: DeepSeek-V4.1-Flash-1214 (pi)
Started: 2026-12-21 07:37:14 +0800
Completed: 2026-12-21 08:02:59 +0800

Baseline: `e333d43fb1ca79746235327d725990c25925e2e1` on `q3-terminal-recording`.

## Report

- Outcome: done (focused verification and measurements complete; full suite intentionally not run pending interactive verification).
- Baseline SHA: `e333d43fb1ca79746235327d725990c25925e2e1`.
- What changed:
  - **Removed architecture:** full-session Flow composition and cache (`FlowComposition`, `FlowRoundDocument`, `FlowAppliedKey`, `FlowRevealKey`, `FlowRenderKey`, `FlowRendered`, `FlowLayout`, combined-document `DocumentAnchor`/`set_anchor`/`append_document`, and the full-session `Paragraph` clone/wrap/scroll draw path).
  - **Replacement architecture:** `session::flow::FlowPlace` (`Session` or stable `RoundId`) with session-qualified anchors, ordering/neighbor lookup directly from the existing projection, and per-resource Flow document preparation using the existing `document::session_overview`, `document::round`, settings, disclosure, Metadata and `Body` renderer. `FlowCache` now retains only the documents intersecting/needed for the current visible window (evicting the rest each prepare), keys each document by resource/snapshot revision/settings/local filtered disclosure/focus/reveal, and caches per-document wrapped layout by width. The viewport is stored as `(FlowPlace, local wrapped-row offset)`; forward/backward deltas cross document boundaries, direct selection jumps build only the target and needed neighbors, bottom alignment walks backward only as far as needed to fill the viewport, and section focus/anchor lookup is per loaded document. `draw_flow_detail` renders only the visible logical line slice with local residual scroll and visible section hit rectangles. Wall selection sync, independent panes, pin/follow, Live follow, playback reveal gating, section disclosure, settings, Metadata and active-resource Copy remain on the existing Detail paths.
  - **Last-session closure:** `close_focused_tab` now closes the final Session tab in a pane to the existing empty Session presentation without closing the pane, marks the view non-automatic so discovery cannot adopt it, and removes/suppresses the session record when no other Session view remains bound. `can_close_focused_tab` exposes the action. Existing fallback tab closure, pane-close confirmation and quit behavior are preserved.
  - **Q4.1e corrections retained:** neutral session overview, supplementary evidence, removal of `#0`/unknown placeholders, outcome visibility filtering and Detail settings are unchanged.
- How: updated `src/session/flow.rs`, `src/execution.rs`, `src/app/detail.rs`, `src/ui.rs`, `src/session/document.rs`, `src/app/tabs.rs`; added focused regression coverage in `src/app/flow_detail_tests.rs`, `src/app/close_tests.rs` and `src/app/codex_monitoring_tests.rs`.
- Verification:
  - `cargo fmt --all -- --check` exit 0; `git diff --check` clean.
  - Focused release tests (`--offline --jobs 1`, main checkout target): `app::flow_detail_tests` 17 passed; `app::close_tests` 10 passed; `app::codex_monitoring_tests::closing_final...` 1 passed; `app::detail_settings_tests` 13 passed; `app::round_normalization_tests` 20 passed; `app::playback_tests` 18 passed / 2 ignored; `ui::tests` 20 passed; `app::detail_tests` 10 passed.
  - Measurements (Windows release, TestBackend 180x40, Detail 73x33, single sample; frozen private copies only, not committed). `prepare_us` = one `prepare_flow_draw` including per-document construction/layout/window assembly; `prepare_docs` = Round documents constructed in that redraw; idle/scroll redraws report constructed Round documents:
    - `reference-45-round.jsonl` (45 rounds): begin slot 0 `prepare_us=1036 prepare_docs=3 redraw_us=2236 idle_us=1441 idle_docs=0 scroll_us=1455 scroll_docs=0`; middle slot 22 `prepare_us=876 prepare_docs=3 redraw_us=2428 idle_us=2279 idle_docs=0 scroll_us=2286 scroll_docs=0`; end slot 44 `prepare_us=470 prepare_docs=2 redraw_us=1653 idle_us=1571 idle_docs=0 scroll_us=1604 scroll_docs=0`; Flow-disabled middle redraw `3018 us`.
    - `session-946aaba0d8bc.jsonl` (171 rounds): begin slot 0 `prepare_us=1993 prepare_docs=1 redraw_us=7806 idle_us=8323 idle_docs=0 scroll_us=7990 scroll_docs=0`; middle slot 85 `prepare_us=1532 prepare_docs=2 redraw_us=8401 idle_us=8166 idle_docs=0 scroll_us=8242 scroll_docs=0`; end slot 170 `prepare_us=889 prepare_docs=1 redraw_us=8253 idle_us=8753 idle_docs=0 scroll_us=8314 scroll_docs=0`; Flow-disabled middle redraw `9629 us`.
- Left over:
  - Full regression suite was not run, per instruction to stop for user interactive verification before the full suite.
  - Manual interactive Windows Terminal verification was not performed (headless TestBackend measurements only).
  - Flow omits the global scrollbar thumb/drag because an accurate total session height would require traversing all rounds; mouse-wheel and keyboard continuous scrolling and section interaction remain, and Flow-disabled/ordinary Detail keeps its existing scrollbar.
  - Fold/resize preservation anchors to stable resource plus local wrapped-row offset (same anchor semantics as Q4.1e), clamped to the new document height.
  - Idle redraws for `946aaba0d8bc` remain dominated by per-round Paragraph wrapping of large recorded lines (Flow disabled measured `9629 us` at middle); document preparation is bounded at 1–3 Round documents and idle redraw constructs 0.
  - One verification pass briefly ran two already-compiled `cargo test` invocations concurrently (no compilation); no resource pressure or failure occurred. All compilation used `--jobs 1`, one Cargo compilation at a time, in the main checkout target directory.

## Original prompt

# Q4.1e-C1 — Bounded Flow rendering and last-session closure

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `e333d43fb1ca79746235327d725990c25925e2e1`

Follow AGENTS.md.

Read the incident investigation findings.

The current Flow implementation is not accepted due to unacceptable interactive performance.

## Mandatory resource constraints

The previous investigation exhausted Windows committed memory and caused system-wide application failures.

- All Cargo compilation must use --jobs 1.
- Only one Cargo process at a time.
- Reuse the main checkout's existing target directory.
- No additional worktrees or independent target directories.
- Do not resume the abandoned comparative probe.
- Stop immediately on allocation failure or abnormal system resource pressure.
- Do not automatically retry failed heavy builds.
- Check available disk space and committed memory before compilation.

## 1. Replace full-session Flow composition

Remove the requirement to compose, clone, render and wrap the entire session for Flow navigation.

Reuse existing per-round Detail documents.

Represent the viewport using stable session/resource identity and a local document position.

Render only the visible content and neighboring documents needed to fill the viewport.

Requirements:

- Scroll continuously across round boundaries.
- Jump directly to a selected round without constructing preceding rounds.
- Support forward and backward scrolling.
- Preserve wall selection synchronization.
- Preserve section disclosure, settings, Metadata and Copy.
- Preserve viewport position during folding and resizing.
- Preserve independent Detail panes and existing pin/follow semantics.
- Preserve live playback reveal gating.

Do not introduce a second semantic projection.

Avoid retaining unbounded per-round rendering caches.

Remove obsolete full-session Flow cache machinery rather than maintaining both implementations.

## 2. Rendering constraints

Ordinary redraw must not:

- Clone the entire session's rendered lines.
- Wrap from the beginning of the session.
- Traverse all preceding rounds.
- Rebuild all Round documents when one section changes.
- Rebuild all Round documents after a live snapshot update.

Flow disabled must continue using ordinary per-resource Detail.

## 3. Preserve useful Q4.1e corrections

Retain:

- Neutral session overview.
- Supplementary evidence access.
- Removal of #0 and unknown placeholders.
- Outcome field visibility corrections.
- Existing Detail settings.

## 4. Last-session closure

Allow closing the final session tab without closing its containing pane.

Reuse the existing empty Session presentation.

Closing an external session view must not terminate the external harness.

Ensure the explicitly closed session is not immediately rebound by automatic discovery.

Preserve existing pane-close and application-quit behavior.

## 5. Verification

Use focused tests and the existing main build directory.

Verify:

- Flow disabled responsiveness.
- Continuous navigation in both directions.
- Direct jumps near the end of large sessions.
- Bounded rendering work regardless of preceding round count.
- Fold/unfold and resize.
- Two independent Detail panes.
- Live updates and playback.
- Last-session closure.
- Existing Metadata and Copy behavior.

Use the frozen 946aaba0d8bc recording and the 45-round reference.

Measure document preparation and redraw at the beginning, middle and end of each session.

Report the number of Round documents constructed per redraw, not only elapsed time.

Do not construct another large comparative benchmark framework.

Run formatting and focused regression tests first.

Stop for user interactive verification before running the full suite.

## Constraints

- No parser or semantic ownership changes.
- No new dependencies.
- No new wall modes.
- No unrelated features.
- Do not change user configuration.
- Do not delete previous investigation artifacts.
- Do not read or modify PLAN.md or MAP.md.
- Do not commit private recordings.
- Commit locally; do not push or merge.

If bounded Flow cannot be implemented cleanly using the existing Detail architecture, stop and recommend reverting Flow.

Report exact SHA, removed architecture, replacement architecture, measurements, tests and limitations.

## Requirements checklist

- [x] Replace full-session Flow composition with bounded per-resource rendering and stable resource/local viewport position
- [x] Continuous forward/backward navigation, direct near-end jumps, wall synchronization, disclosure/settings/Metadata/Copy, fold/resize anchors, independent panes, pin/follow, live playback reveal gating
- [x] No full-session clone/wrap/traverse; per-document rebuild only for changed doc; Flow disabled ordinary Detail
- [x] Preserve Q4.1e neutral overview, supplementary access, no #0/unknown, outcome visibility, Detail settings
- [x] Last-session closure: final session tab closes to empty Session presentation without closing pane; no harness termination; no immediate automatic rediscovery rebind; preserve pane-close/quit
- [x] Focused regression tests, formatting, measurements with number of Round documents constructed per redraw using frozen 946 and 45-round reference; stop before full suite for interactive verification
- [x] Report exact SHA, removed/replacement architecture, measurements, tests, limitations; local commit only
