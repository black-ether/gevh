# Bounded cleanup and coupling inspection

References are to the cleaned working tree; unrelated pre-existing edits remain outside this commit.

## Cleanup

All seven latest findings confirmed: narrowed FPS bookkeeping and prompt visibility; removed the redundant divider write; corrected keyboard-enhancement and dependency claims, obsolete simultaneous-pane limitation, missing capture references and map commentary, and stale block-size/wall-renderer comments. Also corrected stale automatic-question and persistence claims in README. No dependency, pane ownership, selection, pin, or viewport behavior changes.

## Original structural findings

- Dead automatic-question scheduling: confirmed. Production only assigned None; only a test armed it. Removed the field, deadline branch and test-only timing constant. Demo answer fixtures remain available to tests, and the answer-rendering test now submits directly. The idle-until-request regression remains (src/app.rs:2714). Existing live request behavior and benchmark generation remain intact.
- Layout validation constructing App: still present at src/app.rs:865. Deferred: separating parsing from application requires a cohesive parser/state change and atomic-restore verification; no change in this mechanical group.
- Modal precedence duplication: still present across src/app.rs:1176, :1851 and :2303, and overlay rendering in src/ui.rs:113. Keyboard, mouse and paste intentionally take different paths. Deferred: a unified modal policy would require behavior decisions.
- Tab enumeration: still present in src/app.rs:1552 and src/ui.rs:1090. Rendering also inserts the add-tab control, labels tabs and hides overflowing extra tabs; keyboard enumeration does not. Deferred: sharing this needs an explicit presentation contract to preserve ordering and narrow-pane behavior.
- Unicode truncation loops: still present at src/ui.rs:1025 and :1686. They differ in prefix versus suffix ellipsis and reserved width (three versus one cells). Deferred until text formatting work: unifying behavior would alter visuals; adding an abstraction solely to share the loop has little value here.

## Synthetic-session coupling

- Predetermined stream: App constructs generated sessions in src/app.rs:397 and :470; events() exposes the arrived prefix at :494. advance_session (:676) reveals events by start_ms and clamps time to total_ms. next_wakeup (:719) schedules the next already-known arrival. Session::submit_question (src/data.rs:496) trims future ambient work and schedules synthetic context and an answer in advance (:561–611). These scheduling mechanisms need replacement for observed updates.
- Known timing and token values: Event stores nonoptional start_ms, planned dur_ms and tokens (src/data.rs:125–136); status_at derives lifecycle from the simulated clock (:152–164). Tile rendering derives status and expensive-token styling from these values (src/ui.rs:705–714). Feedback reveals the preexisting answer after clock-derived completion (:1259). Detail displays elapsed/planned duration and token counts (:1399–1442). Unknown duration/usage and observed completion need an eventual model/rendering policy.
- Simulated time: App tick/advance_session and next_wakeup drive arrival, clock labels and spinners (src/app.rs:663–744); pinned completion wakeups rely on known end_ms (:750–760). The benchmark directly sets clock/arrival and advances the clock between frames (src/bin/bench.rs:59–68, :86–89, :125–135). Keep this synthetic path for demos and benchmarks when adding observations.
- Generator-independent components: BSP layout/focus (src/bsp.rs:205), Flow geometry keyed by count/width/size/glyphs (src/layout.rs:80), PTY lifecycle and screen snapshots (src/pty.rs:61, :227), visible-buffer text selection (src/selection.rs:76), and Markdown/HTML rendering (src/answer.rs:9) can remain unchanged when fed the same existing inputs. None ingests harness records itself. Detail pins/viewports use event IDs (src/app.rs:498–546) and can retain their mechanics if IDs remain stable; shared index selection and the arrived-prefix assumptions still need consideration at the update boundary.
- Prototype replacements eventually required: generator installation/restart, future-event reveal scheduling, request-to-fake-answer/context synthesis, clock-derived lifecycle, and mandatory planned totals. No session ownership or harness model was implemented.

## Future requirement

The multi-harness session model must support incremental observation as well as offline import. gevh should eventually observe live Codex, Claude Code and gev session records while those harnesses run interactively inside its existing PTY shell panes. This is deferred to the next development cycle.
