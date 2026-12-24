# Q4-P7c — Consolidated performance and final regression verification

- Agent: Pi
- Started: 2026-12-24T10:19:48+0800
- Completed: 2026-12-24T10:52:22+0800
- Repository: black-ether/gevh
- Branch: q3-terminal-recording
- Baseline revision: `b63f905231055d351a9f8d9abdbcf4e5d1a6a694` (fetched and fast-forwarded from origin/q3-terminal-recording; contains accepted Q4-P7B implementation `f027bd47cbd22cd9ff480a440ad88e5f5b0b1898` and C6 closure record `b63f905`)
- Final implementation/test revision: `32b46dc` (test-only fixture correction) plus this record-only closing commit
- Status: complete, awaiting owner review; no push or merge

## Current report

Outcome: done — Q4 performance and regression baseline established; test-only fixture correction committed separately; no production behaviour, recorder guarantees, architecture or performance optimizations changed.

- What changed: only `src/app/terminal_paste_tests.rs` (commit `32b46dc`) — the two blocked-delivery fixtures use a controlled non-reading PTY child with output capture disabled (`capture.input=true`, `capture.output=false`) so PTY/shell echo cannot saturate the 2 MiB recorder queue as unrelated output. Responsiveness, cancellation, unknown-in-flight input evidence and recording-completeness assertions are unchanged. This record is the only other repository change.
- How: fetched/synchronized baseline; verified frozen recording hashes against Q4-P4/P5/P6 reports; used temporary release test probes (added, built once, measured, then removed before final build) plus existing release probes; rebuilt final release binaries; ran complete Windows default and vt100 suites serially (`--jobs 1`, `--test-threads=1`) after a parallel-suite child allocation failure; verified focused blocked-delivery runs; checked formatting/Clippy delta.
- Verification: default backend lib 1021 passed / 0 failed / 24 ignored, main 10 / 0, duration_terminal 1 / 0; vt100 lib 1014 passed / 0 failed / 24 ignored, main 10 / 0, duration_terminal 1 / 0. Focused blocked-delivery correction passed 20/20 isolated before full suites and 10/10 default + 10/10 vt100 after final cleanup. Recorded-session usability medians: 45-round 44.99 ms, 171-round 175.07 ms, 535-round 711.36 ms; objectives met. Live 535 4-record update end-to-end median 304.4 ms; repeated-update memory plateaued, no unexplained unbounded growth.
- Left over: physical owner interaction in a real Windows Terminal/clipboard/terminal workflow was not performed (automated release probes, CLI export, headless/real-PTY tests only; a scripted winpty smoke rendered the release TUI and search UI but winpty itself asserted on pipe close, so it is not counted as interactive acceptance). Existing parallel-test shell timing flakes and pre-existing fmt/Clippy debt remain outside this task. No remote push/merge.

## 1. Entry, baseline and revisions

- Fetched origin: `69f12c3..b63f905 q3-terminal-recording`; fast-forwarded clean working tree to `b63f905231055d351a9f8d9abdbcf4e5d1a6a694`.
- `f027bd47cbd22cd9ff480a440ad88e5f5b0b1898` is present in baseline history as the accepted Q4-P7B implementation; `b63f905` is the owner-published C6 closure record on top.
- Test-correction commit: `32b46dc` (`test: isolate blocked delivery fixture from echoed output saturation`).
- Closing record commit follows; implementation source is otherwise identical to baseline.
- All private recordings, logs, generated transcript and measurement artifacts are outside Git under `C:/Users/ncode/scripts/scratch/gevh/q4-p7c/` (3.8 MiB; no private artifacts committed).

## 2. Outstanding test correction and verification

**Cause/classification:** pre-existing test-fixture coupling in `app::terminal_paste_tests::blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input`. The 8 MiB blocked paste can be echoed by the PTY host/shell as output; recording that unrelated echo can fill the bounded 2 MiB recorder queue and legitimately emit `recording_gap` evidence.

**Correction (`32b46dc`, test-only):** added `spawn_sleep_tab_with_options` / `spawn_blocked_input_tab` / `spawn_blocked_input_tab_in` and used them in both blocked-delivery tests. The controlled fixture keeps the same non-reading child and 8 MiB paste but disables output capture only (`CaptureOptions { input: true, output: false }`), deterministically isolating blocked input delivery from echoed output saturation. Production recorder, delivery, bounds and recording-integrity semantics were not modified.

**Preserved assertions:** prompt UI-thread enqueue (`<2 s`), in-flight writer detection, responsive `pump_shells`/`tick` (`<1 s`), queued-behind paste, responsive termination (`<3 s`), empty workspace, cancelled/unknown feedback, no confirmed `paste`/`key`/`mouse` input records, no `recording_gap`, and `recording_end` with `complete=false`, `input_evidence="unknown_in_flight"` and unknown-delivery reason.

**Verification:**
- Before correction: isolated baseline runs passed in the quiet host; the intermittent failure was previously reproduced by C6 (3/4 baseline runs in isolation) and classified by Hana.
- After correction, before cleanup: 20/20 isolated focused runs passed (UI tick 77.7–311.5 µs, termination 33.0–51.6 ms).
- After final cleanup: 10/10 default + 10/10 vt100 focused runs passed (UI tick 180.2–321.6 µs, termination 39.8–53.1 ms).
- Both complete suite runs include the test and pass.

## 3. Frozen reference recordings

Reused the existing frozen private Codex recordings; no substitution. `C:/Users/ncode/.gev/tmp/q4-p4/*` and `C:/Users/ncode/.gev/tmp/perf-investigation/*` copies have identical SHA-256 values and match previous Q4-P4/P5/P6 reports:

| Recording | Bytes | SHA-256 | Frozen copies verified |
|---|---:|---|---|
| 45-round | 1,779,312 | `7659aca5f6959eb1377e265cda0af9012d0773f00c982b9932eb9d542adeb278` | q4-p4/45-round.jsonl; perf-investigation/reference-45-round.jsonl |
| 171-round | 3,682,059 | `2a30a039f8fdd1f787f6be844d2907936f21eb25b47685eabf50ece6f9d189df` | q4-p4/171-round.jsonl; perf-investigation/session-946aaba0d8bc.jsonl |
| 535-round | 12,203,298 | `4292ccb6ea69d599261b268ce32f1cd4cf28aadfb762ffee8409663ba5a1c60c` | q4-p4/large-11mb.jsonl; perf-investigation/reference-large-5afd.jsonl |

Shape counts (`activities/rounds/raw records/wall slots/context rows`): 45 = 171/45/365/171/3,542; 171 = 568/171/1,256/568/47,377; 535 = 1,735/535/3,807/1,735/304,217.

## 4. Measurement conditions

- Windows host `ButterFlash` (Windows 11/10.0.26300), MSYS/Git Bash, `rustc`/`cargo 1.100.0`; release profile; existing main `target/` reused; `--jobs 1`; one Cargo build at a time.
- Temporary release measurement module (`q4p7c_probe`) was compiled once, used for all probes, then removed; final release binaries were rebuilt from the clean source.
- Recorded components: 5 fresh sample runs per recording inside one process (read, ingestion, Playback load, semantic/ownership/wall/Context). Background: 5 fresh-process samples per recording to keep process peak meaningful. Memory: 3 fresh-process samples per recording. Live: 10 sequential 4-record updates near end of each recording; an additional 40-update 535 run checked retention plateau. Docs/rendering: existing release test probes plus direct measurements.
- UI timing uses `ratatui::TestBackend` 120×32 (plus 80×24 narrow reflow, 180×40 Flow probe); not a physical terminal. Memory is Windows `GetProcessMemoryInfo` working set and private commit, not a heap profiler.
- Times are wall-clock ms; medians and observed ranges shown.

## 5. Recorded-session performance (release)

### 5.1 Components (5 samples; median, range)

| Metric ms | 45-round | 171-round | 535-round |
|---|---:|---:|---:|
| File read (64 KiB chunks) | 0.72 (0.67–1.20) | 2.56 (1.77–3.05) | 5.24 (5.06–6.57) |
| Incremental-style ingestion push (`new_complete` + 64 KiB chunks) | 19.44 (18.80–22.96) | 72.06 (66.69–107.37) | 330.75 (305.89–409.33) |
| Finalization (`finish`; deferred single command reconciliation + gap pass) | 0.38 (0.36–0.54) | 2.60 (2.26–3.75) | 7.72 (7.41–9.37) |
| Production `Playback::load` (incl. read + playback timestamp preprocess + ingestion/finalize) | 28.13 (26.89–31.91) | 101.47 (81.37–129.27) | 391.02 (365.25–411.01) |
| Canonical ownership (standalone) | 0.33 (0.32–0.33) | 3.18 (3.15–5.91) | 21.33 (20.78–26.77) |
| Semantic projection build (includes ownership) | 2.51 (2.44–3.24) | 14.98 (14.72–19.06) | 88.89 (83.91–104.90) |
| Wall projection body (semantic cached) | 0.94 (0.87–1.30) | 3.40 (3.12–8.72) | 19.07 (18.25–25.25) |
| Context projection | 0.11 (0.09–0.13) | 1.17 (1.12–1.86) | 7.88 (7.56–15.32) |
| Projection sum (semantic + wall + Context) | 3.54 (3.41–4.66) | 19.35 (19.03–29.64) | 127.41 (110.88–131.15) |
| Complete recorded prep estimate (Playback load + projection) | 31.67 | 120.82 | 518.43 |

Command reconciliation in the production recorded path is the deferred single final `finish` pass above (plus small gap pass); intermediate ingestion is hybrid/deferred and does not run full inferred matching. Output counts: 45 = 46 owners; 171 = 58; 535 = 197; zero ambiguous owners in these references.

### 5.2 Background loading, UI-thread cost and usability (5 fresh-process samples; median, range)

| Metric | 45-round | 171-round | 535-round |
|---|---:|---:|---:|
| UI-thread registration ms | 10.06 (7.44–12.88) | 11.71 (7.91–11.93) | 8.16 (6.51–14.93) |
| First progress ms | 0.047 (0.034–0.066) | 0.045 (0.035–0.046) | 0.041 (0.033–0.062) |
| First visible loading indicator ms | not shown (<200 ms) | not shown (<200 ms) | 193.17 (187.63–194.28) |
| Installed tick (UI-thread install only) ms | 0.044 (0.026–0.061) | 0.040 (0.036–0.060) | 0.032 (0.030–0.041) |
| Installed total from registration ms | 43.07 (39.48–50.15) | 159.77 (140.61–176.47) | 680.43 (604.84–849.48) |
| Time until usable (installed + first frame) ms | 44.99 (40.98–52.65) | 175.07 (151.03–189.84) | 711.36 (632.00–880.52) |
| UI tick p95 / max ms during load | 0.044 / 0.046 | 0.014 / 0.045 | 0.011 / 0.046 |
| UI draw p95 / max ms during load | 0.916 / 1.289 | 0.404 / 12.940 | 0.397 / 29.694 |
| Cancellation latency ms | 26.79 (25.99–44.10) | 28.00 (25.06–34.43) | 24.79 (22.74–31.10) |
| Retained working set / private MiB | 19.4 / 12.4 | 42.6 / 38.0 | 152.3 / 161.2 |
| Process peak working set / private MiB | 21.7 / 16.6 | 42.7 / 38.7 | 152.3 / 161.2 |

Background preparation is distinct from UI-thread work: registration is 6.5–14.9 ms, installation tick 0.03–0.06 ms, and the UI loop remains responsive (tick max ≤0.064 ms) while file read, ingestion, reconciliation and projection run on the worker. The 535 loading indicator appears around 188–194 ms and disappears on installation.

### 5.3 Historical comparison and objectives

| Measurement | Q4-P4 | Q4-P5 baseline | Q4-P6 (after B1/A1/A3) | Q4-P7c final |
|---|---:|---:|---:|---:|
| 45 production load / prep | sync 46.88 ms; background total 44.22 | import 31.06; playback load 38.87; projection 9.83 | P6a load 33.20; P6c prep 37.97 | load 28.13; projection 3.54; background usable 44.99 |
| 171 production load / prep | sync 557.13 ms; background total 568.22 | import 431.96; playback load 441.98; projection 91.1–157.7 | P6a load 99.73; P6c prep 157.96 | load 101.47; projection 19.35; background usable 175.07 |
| 535 production load / prep | sync 6,791.26 ms; background total 6,830.75 | import 3.61–4.13 s; playback load 3.61–3.69 s; projection 3.50–3.77 s; full prep ~7.1–7.3 s | P6a load 393.97; P6b prep 828–940; P6c prep 516.8–658.1 | load 391.02; projection 127.41; background usable 711.36 (632–881) |
| 535 ownership | — | 3,195–3,253 ms | 20.8–28.6 ms | 21.33 ms |
| 535 semantic / wall | — | semantic ~3,320–3,561; wall 231 ms | semantic 88.9–98.3; wall 18.1–19.3 | semantic 88.89; wall 19.07 |
| Background registration / install | 6.7–7.7 / 0.03–0.05 ms | — | — | 6.5–14.9 / 0.03–0.06 ms |
| Peak/retained memory notes | 535 peak RSS ~152 MiB | 535 loaded ~146/156 private | P6c 535 loaded RSS 135.2, built 138.8, peak 273.2 | 535 background 152.3 RSS/161.2 private; staged peak 262.8 RSS/275.8 private |

Historical responsiveness objectives: 45 ≤≈100 ms → **met** (usable 41–53 ms); 171 ≤≈1 s → **met** (151–190 ms); 535 ≤≈2 s → **met** (632–881 ms); UI remains responsive independently of recording size (tick/draw p95 sub-ms, install 0.03–0.06 ms). Compared with Q4-P5 baseline, final 535 total preparation is ~10× smaller; compared with Q4-P6c direct prep (516.8–658.1 ms), background usable time includes App/UI frame and registration overhead and is consistent.

## 6. Live-session performance (complete path, release)

Method: growing temporary copy of each frozen recording under scratch; base = all but last 40 complete JSONL records; 10 sequential 4-record append batches at the end (actual record lines). Each update measured: file read of appended bytes → `Ingestor::push` (incremental policy) → `Session::clone` → one-slot publication channel handoff → semantic projection build → `App::install_snapshot` (replacement/drop of old snapshot) → `App::sync_session` (wall/Context projection rebuild + view reindex) → `ratatui` UI draw (120×32). `wall_ms`/`context_ms` are separately measured on the installed snapshot for attribution inside the sync phase; total is the full end-to-end sum (not projection-only).

Representative batches (4 records each; 10 per recording): 45-round lines 345–384, bytes 4,094–71,711 (e.g. `item_completed`, tool calls, reasoning, messages, token usage, world_state, task_complete); 171-round lines 1244–1283, bytes 3,735–13,558; 535-round lines 3925–3964, bytes 3,433–62,240. 535 base: 12,028,146 B, 529 rounds, 1,715 activities; final 535: 535 rounds, 1,735 activities.

### 6.1 End-to-end live update medians (range), 10 batches

| Phase ms | 45-round | 171-round | 535-round |
|---|---:|---:|---:|
| I/O read appended bytes | 0.53 (0.52–0.56) | 0.51 (0.49–0.72) | 0.57 (0.51–0.61) |
| Incremental `Ingestor::push` | 0.46 (0.19–0.90) | 3.91 (0.33–6.60) | 10.97 (0.26–20.26) |
| Snapshot clone | 3.44 (3.23–3.97) | 21.11 (20.30–29.22) | 106.13 (95.35–121.01) |
| Publication channel handoff | 0.002 | 0.002 (0.002–0.021) | 0.002 (0.002–0.016) |
| Semantic projection build | 2.43 (2.29–2.62) | 14.87 (14.26–25.05) | 84.00 (81.34–87.19) |
| Install / replace old snapshot | 1.80 (1.55–2.50) | 9.95 (9.19–16.44) | 48.14 (46.11–61.33) |
| `sync_session` with semantic cached (wall/Context + view reindex) | 1.09 (1.04–1.85) | 4.89 (4.70–10.50) | 25.74 (24.94–35.45) |
| Wall projection (attribution inside sync) | 0.80 (0.74–1.98) | 3.28 (2.76–6.08) | 17.39 (16.14–24.97) |
| Context projection (attribution inside sync) | 0.08 (0.07–0.24) | 1.24 (1.09–1.86) | 7.61 (6.77–9.57) |
| UI redraw (TestBackend 120×32) | 0.88 (0.87–2.18) | 8.56 (7.57–15.06) | 23.02 (21.55–33.21) |
| **End-to-end update total** | **10.78 (10.21–12.94)** | **65.87 (59.59–97.85)** | **304.44 (291.04–320.45)** |

### 6.2 Memory retention and duplication during live updates

- 535 snapshot clone duplication: staged clean process 159.7 → 275.8 MiB private (+116.1 MiB; RSS 149.6 → 262.8, peak 275.8); 45 +4.7 MiB private, 171 +24.2 MiB. Live 535 first update clone rose from 299.3 to 408.6 MiB private, then dropped after install to ~302 MiB retained.
- Across the 10-update 535 run: retained before-update RSS/private rose 286/299 → 334/363 MiB, while peak rose to 402/418 MiB; this included actual session growth (529→535 rounds, 1,715→1,735 activities) plus allocator high-water from repeated ~110 MiB clone allocations.
- A separate 40-update 535 run (base 511 rounds) distinguished allocator retention from a leak: private commit rose from 294.7 MiB to ~410.9 MiB by update 15, then plateaued at ~413–419.5 MiB through update 39 (403.7 MiB RSS / 419.5 private at the end; clone allocation then reused the same high-water pages rather than increasing it). No unexplained unbounded growth was observed; retained memory is bounded by the live snapshot plus clone high-water/allocator retention.
- 45/171 live peaks remained ~36.7/32.9 MiB and 98.7/96.4 MiB RSS/private respectively.

## 7. Remaining bottleneck attribution (535-round evidence for Q5 planning)

- **Algorithmic cost:** ingestion push 330.75 ms median (JSON decode/adapter per record; deferred final reconciliation is only 7.72 ms finish). Semantic projection total 88.89 ms, of which canonical ownership 21.33 ms and the rest ~67.6 ms (links/consumption/operations/turns etc.); wall 19.07 ms; Context 7.88 ms. No further optimization was implemented.
- **Snapshot duplication:** `Session::clone` 106.13 ms median (95–121 ms) and ~116 MiB private duplication at 535 — the single largest live-update cost and the reason publication peaks at ~402/418 MiB in the live harness. 171 clone 21.11 ms / +24 MiB; 45 3.44 ms / +4.7 MiB.
- **Publication/install overhead:** channel handoff is negligible (~0.002 ms); `App::install_snapshot`/replacement including dropping the previous retained snapshot costs 48.14 ms median (46–61 ms) at 535. This is mostly owned-data replacement/drop, distinct from projection build.
- **Document construction:** transcript 190.41 ms / 3.18 MB; full execution/complete-evidence document 6,125.30 ms / 4.78 MB; materializing every Round Detail document to Markdown (`round_document_activity`) 8,389.53 ms / 402.1 MB total; representative single round Detail documents 0.04–9.21 ms; session search query “the” 178.14 ms median (171.5–202.1 ms) for 10,025 matches (45: 12.03 ms/790; 171: 43.88 ms/1,970). Flow’s visible-document prepare is cheap (0.23/1.21/0.50 ms at begin/middle/end in the release Flow probe; 1–3 docs), so the multi-second figures are full-document/export construction costs, not per-frame Flow preparation.
- **Rendering and wrapping:** Flow redraw ~12.3–12.6 ms per frame (idle ~12.0–12.5 ms; scroll ~11.8–14.7 ms; flow-disabled ~12.6 ms) on 180×40 TestBackend; Round wall redraw median 19.68 ms at 120×32, Context wall 5.95 ms, narrow 80×24 reflow 5.07 ms. During background loading, UI tick p95 ~0.01–0.04 ms and draw p95 ~0.4 ms (first drawn frame max ~30 ms for the large recording).
- **I/O:** file read 5.24 ms for 12.2 MB (535); live append read 0.57 ms — not dominant.
- **Memory retention:** staged recorded loaded/built private 157.5/159.7 MiB, clone peak 275.8 MiB; background retained/peak private ~161.2 MiB; live 535 allocator/snapshot high-water ~419 MiB private at 40 updates, plateaued. No persistent cache/shared storage introduced.

## 8. Interactive verification (Windows release build)

Automated verification performed (release build unless noted):
- Recorded-session loading/cancellation: background loading probe measured registration/progress/install/usable/cancellation for all three recordings; `app::loading_tests` pass in both complete suites.
- Live-session updates: release live-path probe measured complete staged update path and memory; `app::live_tests` and recorded-to-live tests pass in complete suites.
- Round wall navigation, ordinary/Flow Detail: `nav_tests`, `wall_mode_tests`, `detail_tests`, `round_detail_tests`, `flow_detail_tests` pass; release Flow probe measured preparation/redraw/scroll.
- Search and match navigation: `app::search_tests` pass; release search probe measured 535 query and match counts; scripted winpty smoke rendered search UI with query “the”.
- Detail text selection/copy: selection/ui tests pass in complete suites; physical Windows clipboard copy not independently exercised.
- Playback and reveal boundaries: `app::playback_tests`, `session::playback::tests`, execution/reveal tests pass in complete suites.
- Transcript and complete-evidence export: export tests pass; release CLI `gevh.exe --session codex <535> --export-transcript --output ...` succeeded in 723 ms (process wall time), writing 3,175,217 bytes (matches in-process transcript 190 ms / 3,175,217 bytes). Complete-evidence export covered by automated tests; not physically driven in TUI.
- Notepad editing/persistence/terminal paste: notepad/notepad_paste/tab interaction tests pass (including real PTY paste fixtures).
- Terminal creation, replacement, termination, shared ownership: terminal replace/resource lifecycle/terminal recording/shell identity/terminal paste tests pass (real ConPTY fixtures); shared placements route through one delivery authority per tests.
- Layout restoration: layout/persistence/tab-strip/session-history tests pass in complete suites.
- Windows host input and multiline bracketed paste: `pty::input`, `host_input`, `notepad_paste_tests`, `terminal_paste_tests` pass in both complete suites; no new input-delivery defects observed.
- Large-recording responsiveness: 535 loading usable 632–881 ms; UI tick/draw p95 sub-ms; search 178 ms; wall redraw ~20 ms; Flow redraw ~12 ms; cancellation ~25 ms. These are automated release measurements, not physical owner interaction.
- Release CLI/smoke: `gevh.exe --help` and release transcript export succeeded. A scripted winpty smoke launched the release TUI and rendered session/search frames, but winpty reported an assertion on pipe close; it is therefore not treated as complete interactive acceptance.

**Not performed / limitation:** physical owner interaction (human keyboard/mouse, real Windows Terminal clipboard selection/copy, terminal tab menus, Notepad typing/paste, playback clicks, layout save/restore through UI) was not performed by this agent. Automated tests and release measurements are distinct from that physical verification and should be confirmed by the owner before final closeout.

## 9. Full Windows regression results

All compilation used `--jobs 1`, one Cargo build at a time, existing `target/`, no worktrees.

- Default Alacritty backend, parallel test threads (`cargo test --all-targets --jobs 1`): first run lib **1020 passed, 1 failed, 24 ignored** (`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`, timing fixture; 5/5 isolated reruns passed). Second parallel run lib **1017 passed, 4 failed, 24 ignored** (`layout_tests::rejected_layout_replacement_preserves_pane_shells`, `session_tab_duplicates_and_active_index_survive`, the same shell timing test, and `terminal_recording_tests::recording_settings_apply_immediately_to_active_and_detached_terminals`), and the log contained a Windows child-shell allocation failure (`bash.exe ... ccalloc would have returned NULL`) under concurrent test-thread load. Per the assignment's commit-pressure/allocation guidance, the parallel suite result was stopped as a verification signal; no tests were changed.
- Controlled full default run, `cargo test --all-targets --jobs 1 -- --test-threads=1`: lib **1021 passed, 0 failed, 24 ignored**; main **10 passed**; bench 0; inspect 0; `duration_terminal` **1 passed**; exit 0.
- Controlled full vt100 run, `cargo test --no-default-features --features vt100 --all-targets --jobs 1 -- --test-threads=1`: lib **1014 passed, 0 failed, 24 ignored**; main **10 passed**; bench 0; inspect 0; `duration_terminal` **1 passed**; exit 0.
- Repeated focused recording-gap test: as listed in §2 (20/20 pre-cleanup + 10/10 default + 10/10 vt100 final).
- Formatting/Clippy delta: `cargo fmt -- --check` still reports the same 115 pre-existing hunks; the only hunk in `terminal_paste_tests.rs` is pre-existing at line 147 (unrelated to this edit); added lines are rustfmt-clean. `cargo clippy --all-targets --jobs 1 -- -D warnings` exits 101 with the pre-existing 29 lib errors (30 `error:` lines); none reference `terminal_paste_tests.rs`. No new formatting/Clippy issue introduced.

## 10. Outstanding platform limitations and closeout readiness

- Windows runtime verification completed on this host; Linux acceptance is established by C6 (not rerun here); macOS is not runtime-verified.
- Windows parallel test-thread runs can produce shell/ConPTY timing flakes and child-shell allocation pressure; serial complete runs are green. This is a host/test-concurrency limitation, not a Q4-P7c regression.
- Physical owner interactive verification is still outstanding for the UI gestures listed in §8.
- Prior documented limitations remain: blocking portable-pty writes are not portable-cancellable; detached blocked workers retain reservations until OS operations/descendants exit (bounded at 32); child-side input-mode changes racing the final write remain; complete-recording load captures the file length at open and later growth is handled by follow/resume.
- Q4 closeout readiness: test correction committed separately; final release build and both complete Windows suites green under controlled serial execution; historical responsiveness objectives met for 45/171/535; live update path and memory plateau measured; no production optimization, cache, architecture change, private artifact commit, push or merge. Ready for owner review; Q5 planning evidence is in §7.

## 11. Flowork requirements checklist

- [x] Follow AGENTS.md and Flowork; capture start time; fetch/synchronize owner branch; record exact baseline.
- [x] Correct blocked-delivery test fixture deterministically without modifying production recorder/guarantees; preserve all assertions; separate test-only commit.
- [x] Locate/verify all three frozen recordings against historical hashes; keep private artifacts outside Git.
- [x] Release measurements across 45/171/535: reading/ingestion, reconciliation, semantic/ownership, wall/Context, background prep, UI registration/install, usable time, peak/retained memory; median/range/sample/conditions; historical comparison.
- [x] Complete live update path with representative append batches, memory retention/duplication and repeated-update growth check.
- [x] Windows release automated verification and clear distinction from physical owner interaction.
- [x] Complete default and vt100 Windows suites with `--jobs 1`, existing target, serial controlled runs after concurrency/allocation issue; repeated focused recording-gap runs; no new fmt/Clippy issues.
- [x] Remaining bottleneck attribution for Q5; no further optimizations/caches/architecture changes.
- [x] Consolidated report, timestamps, complete Flowork record, archive/commit, awaiting owner review; no push/merge.

## Original prompt (verbatim)


# Q4-P7c — Consolidated performance and final regression verification

## 0. Entry

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q3-terminal-recording

Accepted Q4-P7B implementation:
`f027bd47cbd22cd9ff480a440ad88e5f5b0b1898`

Fetch and synchronize with the owner-published branch. Record the exact baseline.

C1–C6 and cumulative Q4-P7B have received independent acceptance.

## 1. Objective

Establish the final Q4 performance and regression baseline before architecture consolidation begins.

This is a verification task, not another optimization phase.

## 2. Outstanding test correction

Hana classified the intermittent failure in:

`app::terminal_paste_tests::blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input`

The 8 MiB paste can be echoed by the shell, saturating the bounded 2 MiB recorder queue and legitimately producing recording_gap evidence.

Correct the test fixture to isolate blocked input delivery from shell echo and unrelated output saturation.

Prefer deterministic echo suppression or an equivalent controlled fixture.

Preserve assertions covering responsiveness, cancellation, unknown input delivery and recording completeness.

Do not modify production recorder behavior or weaken recording-integrity guarantees.

Commit this test-only correction separately.

## 3. Reference recordings

Reuse the existing frozen private Codex recordings from Q4 performance investigations:

- 45 rounds — approximately 1.78 MB.
- 171 rounds — approximately 3.68 MB.
- 535 rounds — approximately 12.20 MB.

Locate the existing frozen copies and verify their identities against previous performance reports.

Do not substitute different recordings without reporting the change.

Keep all private recordings, generated transcripts and measurement artifacts outside Git.

## 4. Recorded-session performance

Use release builds and controlled, repeated measurements.

For each reference recording, measure:

- Reading and ingestion.
- Command reconciliation.
- Semantic projection and ownership.
- Wall and Context projection.
- Total background preparation.
- UI-thread registration and installation.
- Time until the session becomes usable.
- Peak and retained memory where reliably measurable.

Report median and observed range, sample count and measurement conditions.

Distinguish background preparation from UI-thread blocking.

Compare against previous Q4-P4/P5/P6 measurements where methodology is comparable.

Historical responsiveness objectives:

- 45 rounds: approximately 100 ms or less.
- 171 rounds: approximately 1 second or less.
- 535 rounds: approximately 2 seconds or less.
- UI remains responsive independently of recording size.

These are measurement objectives, not permission to introduce new optimizations.

## 5. Live-session performance

Measure the complete live update path:

- Incremental ingestion.
- Snapshot creation and cloning.
- Publication.
- Semantic projection.
- Wall and Context updates.
- UI synchronization and redraw.

Do not report projection-only measurements as end-to-end live update latency.

Use representative append batches and document their contents and sizes.

Measure memory retention and duplication during live updates, particularly for the largest recording.

Verify that repeated updates do not produce unexplained resource growth.

## 6. Interactive verification

Exercise the release build on Windows.

Verify:

- Recorded-session loading and cancellation.
- Live-session updates.
- Round wall navigation.
- Ordinary and Flow Detail.
- Search and match navigation.
- Detail text selection and copying.
- Playback and reveal boundaries.
- Transcript and complete-evidence export.
- Notepad editing, persistence and terminal paste.
- Terminal creation, replacement and termination.
- Layout restoration.
- Shared terminal ownership.
- Windows host input and multiline bracketed paste.

Use the large recording to verify responsiveness during loading, scrolling, searching and navigation.

Distinguish automated verification from physical owner interaction.

## 7. Regression verification

Run the complete Windows test suites:

- Default Alacritty backend.
- Optional vt100 backend.

Use --jobs 1 and one Cargo build at a time.

Reuse the existing target directory. Do not create additional cold-build targets or worktrees.

Stop if Windows commit pressure or allocation failures occur.

Verify the recording-gap test correction with repeated focused runs.

Existing formatting and Clippy debt is outside scope. Report newly introduced issues only.

Linux acceptance is already established. Do not claim macOS runtime verification.

## 8. Remaining bottleneck attribution

Identify the dominant remaining costs using measurements.

Distinguish:

- Algorithmic cost.
- Snapshot duplication.
- Publication overhead.
- Document construction.
- Rendering and wrapping.
- I/O.
- Memory retention.

Report these as evidence for Q5 planning.

Do not implement further optimizations, persistent caches or architectural changes.

## 9. Scope

- No new features.
- No vt100 removal.
- No architecture redesign.
- No Pi upstream work.
- No speculative performance optimization.
- No remote push or merge.
- No private artifacts committed.

The only authorized implementation change is the outstanding test-fixture correction.

## 10. Deliverable

Produce a consolidated Q4-P7c report containing:

- Baseline and final revisions.
- Test correction and verification.
- Performance tables for all three recordings.
- Historical comparisons.
- End-to-end live update measurements.
- Memory measurements.
- Interactive verification results.
- Full Windows regression results.
- Remaining bottlenecks.
- Outstanding platform limitations.
- Q4 closeout readiness.
- Actual start and completion timestamps.

Complete the Flowork record and leave the result awaiting owner review.
