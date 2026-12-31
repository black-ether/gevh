Agent: ether
Start time: 2026-12-31 17:19 +0800
End time: 2026-12-31 17:34 +0800

- Outcome: Investigation only, no fix. Recorded playback timeline is broken for both gev and Codex at `2dc0b73`: a freshly loaded recording never becomes the active playback transport, so no timeline row (and no ▲ toggle) renders. Root cause is the async-loading change `ae8de1c` (2026-12-21), not ui-redesign-3a. Live refresh itself works in both harnesses when the session is actually registered; the live-side breaks are registration/reopen semantics (gev shell-owned discovery with a silent ai.toml gate, Codex baseline-on-start, layout restore binding demo), detailed below with measured vs hypothesis split.

## Requirements checklist

- [x] Reproduce first: live gev, live Codex, recorded playback of each; report which combinations break
- [x] Root cause with file/line evidence: live binding/projection refresh, playback reveal gates, response evidence (`Evidence::Unavailable`), timeline duration computation
- [x] When it broke, bisectable check
- [x] Proposed fix scope, sliced
- [x] Distinguish measured facts from hypotheses
- [x] Task record written; push the record only, no code change

## 1. Reproduction (measured, Linux PTY 140x40, isolated HOME, release build at 2dc0b73)

Recordings supplied by owner: gev `20261225-051643-18f4674833415b68` (113 lines, span 159.711 s) and `20261227-032348-18f4fe6a432dddfc` (47 lines, 16.276 s) with payloads; Codex rollout `01a2676b…` (77 lines, span 63.373 s).

| Combination | Steps | Result |
|---|---|---|
| Recorded gev | `gevh --session gev <events.jsonl>` | Session renders in full, **no timeline row** (hints row then bottom bar). BROKEN |
| Recorded Codex | `gevh --session codex <rollout.jsonl>` | Same: full session, **no timeline row**. BROKEN |
| Recorded gev, parent `ae8de1c^` (`f607a41`) | same command, parent build | Timeline row present, total `00:02:39:711` = exact span. Works |
| Live gev | gevh → Ctrl+R shell → stub producer writes prefix (40/113 lines) into `$GEV_AI_LOG_DIR/<session>/events.jsonl` + payloads, appends 40→80 after 4 s, 80→end after 4 s | `gev1` tab auto-registers, bottom-bar duration 0.5 → 1.6 min on append: **refreshes**. On final append (`session_end`) the automatic `gev1` tab is pruned and Detail shows "no event selected" |
| Live Codex | `CODEX_HOME` temp, rollout prefix (30/77) present before `gevh --watch-codex`, append 30→60, 60→end | At start only demo (existing file baselined, not shown). First append registers `codex1`, duration 0.7 → 1.1 min: **refreshes** |
| Reopen | quit recorded-gev run, relaunch plain `gevh` with same HOME | Layout restored (split + Detail), Session tab binds **demo0**, no session, no timeline |
| ai.toml gate | HOME with `.config/gev/ai.toml` containing an array entry line starting with a quoted Windows path (`"C:\tools\thing.exe",`), Ctrl+R shell, `echo $GEV_AI_LOG_DIR` | `GEV_AI_LOG_DIR` empty: no recording root allocated, gev in that shell can never be discovered, no message shown |

Caveats: live gev producer was a stub writing the owner's real recording in chunks (tests gevh discovery/reader/projection, not gev's writer). Windows not reproduced; owner's ai.toml contents unknown (see hypotheses).

## 2. Root cause

### Timeline missing (measured, code + bisect)

- Timeline renders iff `app.playback().is_some() && app.show_timeline` (`src/ui.rs:87`, drawn `:161-165`); the ▲ expand toggle also requires `playback().is_some()` (`src/ui.rs:6672`). `playback()` is the one `playback_session` record's transport (`src/app.rs:1471-1473`, `src/app/workspace.rs:738-746`); only `SessionSource::Recorded` has one.
- `playback_session` is set in exactly one place on the load path: `insert_session` when the inserted source is already `Recorded` (`src/app/workspace.rs:340,365-367`, via `select_playback_session` `:393-414`).
- Since `ae8de1c`, `--session` and picker loads are async: `open_recording` inserts a `Loading` record (`src/app.rs:904-917`, `insert_loading` `workspace.rs:885-906`), and completion swaps the source to `Recorded` in `install_prepared` (`workspace.rs:975-993`) **without selecting the playback session**. No caller compensates: `poll_loading` → `install_prepared_session` (`src/app/loading.rs:718-722`, `src/app.rs:2272-2297`) only reindexes views.
- Picker selection cannot rescue a fresh load: `finish_discover_selection`/`select_playback_target` run before installation, when `switch_playback` still fails because the source is `Loading` (`src/app/sessions.rs:440,557,564-572`). Re-selecting an already-loaded recording does select it, which is why the timeline can reappear in-session.
- This breaks the invariant stated at `src/app.rs:1468-1470` ("Installing a recording selects the single playback transport"). Tests mask it: playback tests load via synchronous `load_recording`/`with_source` (`src/app.rs:882-899`), and `loading_tests.rs` never asserts `playback()`/timeline after async install.
- `show_timeline` persistence is not the cause here: default true (`src/app.rs:1319`), `timeline=` round-trips (`src/app/persist.rs:1214-1215,1286-1289`), fresh HOME reproduced the loss. A persisted `timeline=false` (▼ click) remains a possible additional cause on the owner's machine, checkable in `appearance.conf`.

### Live not refreshing (measured paths; which one is the owner's is hypothesis)

Refresh machinery itself is sound and measured working above: reader polls 150 ms (`src/session/live.rs:17,70-105`), projection installs atomically (`src/app/managed.rs:223-237`), tick/wakeup cadence cannot starve redraw (`src/app.rs:2510-2580`, `src/main.rs:1359-1549`). The breaks are registration and lifecycle:

- **gev is shell-owned only.** No global `~/.gev/sessions` watch; discovery scans per-shell recording roots (`src/app/discovery.rs:47-62`), and a root exists only if pane-env injection allocated one (`src/pty.rs:167-189`). Injection silently returns `None` when `configured()` (`src/pty.rs:97-124`): `GEV_AI_LOG_DIR` set, or ai.toml has any `log_dir` line, or any line **starting with a quote and containing a backslash** (Windows path in an array). Reproduced above. gev run outside a gevh shell, or in a restored fresh shell, is never discovered.
- **Codex baselines on start.** First scan records all existing rollouts and returns zero candidates (`src/app/codex_watch.rs:120-124`); only new files or growth register. Measured above. After reopen, an idle Codex session is invisible until it next writes.
- **Reopen restores layout, not sessions.** `layout.conf` stores tab kinds/slots only (`src/app/persist.rs:1-8,17-78`); restored Session tabs bind the default (demo on fresh start, `persist.rs:831,855-862`), terminals respawn with fresh recording roots. Measured above. So reopen ⇒ no timeline, no live reader for the previous gev session, Codex baselined.
- **Completion prunes the automatic tab.** `session_end` → Ended → `prune_terminal_automatic_tabs` (`src/app/managed.rs:234,412`). Measured: live gev tab vanished at completion, Detail emptied. Intended for automatic views, but indistinguishable from "stopped refreshing" if the owner was watching it.
- Smaller measured gaps: snapshot publish is line-count gated (`src/session/live.rs:810`; sidecar-only arrival publishes nothing until next line); closing/exiting the shell finishes the reader even if gev runs on detached (`workspace.rs:1197-1209,2488-2495`); gev `Duplicate` registration does not upgrade an inspected snapshot to live, unlike Codex `follow_existing_live` (`managed.rs:101-104` vs `:181-213`), and that Codex upgrade destroys playback/timeline mid-session (`workspace.rs:1013-1055`).

### Playback reveal gates (measured; not the cause)

Reveal exists only for `Recorded` source (`src/ui.rs:5160`, `workspace.rs:2183-2188`), so it cannot freeze a live session. Age-capped at 6 playback-seconds (`src/execution/reveal.rs:30,76`), 60 graphemes/s default, EOF flush (`src/session/playback.rs:415-418`). Only indefinite holds: paused transport, or an unreleased timeline drag (`src/app/playback.rs:157-159`, `src/app.rs:2574-2576` returns no wakeup). With no timeline rendered (root cause above), playback cannot even be started from a fresh load.

### Response evidence classification (measured; consequence, not cause)

`response::project` is Codex-only (`src/session/semantic/response.rs:353-355`); gev duration comes from recorded `duration_ms`/`time_to_first_token_ms` (top-level on all 11/11 and 5/5 `request_end` lines in the supplied recordings). An in-flight gev round shows "Response unavailable / Duration · Unavailable" until `request_end` lands (`src/session/document.rs:2995-3000`) — permanent-looking only if live updates stop. Codex `Evidence::Unavailable` (`response.rs:404,416`) fires on any `TimingGap` (missing/non-contiguous `history_sequence`, ambiguous ownership, duplicate/disputed accounting, mixed epoch-ms vs RFC3339 clocks, reversed stamps) and warning-gated rounds lose compact duration via `heatmap_eligible` (`response.rs:48-51`). The supplied Codex rollout satisfies every requirement measured (history_sequence 1..31 contiguous, accounting 0.003–0.111 s after last output); its Detail showed `≈3.795 s`, not Unavailable.

### Timeline duration computation (measured; correct for these recordings)

Schedule built at load (`src/session/playback.rs:164-198`): first record at 0, each gap = stamp difference, **idle gaps preserved verbatim, no compression** — the supplied gev recording has a 37.925 s max gap, so 1× playback sits apparently frozen mid-session (reveal done at 6 s, next record at +37.9 s). Fallback 250 ms per uncomputable gap (`:16,180`), one bad stamp poisons two gaps, `adjusted`/`≈` is cumulative. Units: numeric stamps assumed epoch **milliseconds** (`:70-78`), RFC3339 parsed as-is; both supplied recordings are RFC3339-ms throughout, totals exact (parent build showed `00:02:39:711`). Hypothetical only, untested: epoch-seconds (1000× too small), float epoch, offset-less RFC3339, mixed clocks (playback subtracts, response timing rejects — inconsistent).

## 3. When it broke

- Timeline on fresh recording load: **`ae8de1c` 2026-12-21** "feat: load recorded sessions off the UI thread" — measured by building parent `f607a41` (timeline present, exact total) vs head `2dc0b73` (absent), same recording/command/HOME shape. ui-redesign-3a (`origin/main..HEAD`) touches no discovery/live/playback/loading code.
- Reopen session loss, Codex baseline (`63642c4`, 2026-12-17), timeline condition (`7875cf3`, 2026-12-15), ai.toml gate (`421bb84`): all predate the branch; long-standing semantics, not regressions. Which combination the owner hit on Windows is not yet established.

## 4. Proposed fix scope, sliced (not implemented)

1. **Playback selection on async install (the timeline bug).** In `install_prepared` or `install_prepared_session`, select the installed record as playback session (respecting an explicitly selected other transport per existing switch semantics). Regression test through the async path (`open_recording` + poll to completion ⇒ `playback().is_some()` and timeline hit rect present), for both adapters. Small, self-contained.
2. **Reopen continuity (owner decision needed).** Persist recording path/session identity in layout and re-open/re-register on restore, or explicitly surface "previous session not restored" instead of silently binding demo. Larger; design first.
3. **gev discovery gate visibility.** When `configured()` suppresses pane injection, say so in the shell tab/status instead of silence; narrow the backslash heuristic to actual `log_dir` values if gev config semantics allow. Needs owner's ai.toml check first: does it contain a `log_dir` line or a quoted-backslash array entry?
4. **Codex baseline UX.** Register the most recent existing rollout on startup (paused/static or live-follow), or surface that existing sessions appear on next write.
5. **Completion pruning.** Keep the ended automatic session visible (or mark ended in place) instead of removing the tab under the watcher; owner call.
6. Minor, independent: `approximate(total)` drops `≈` at EOF (`src/session/playback.rs:289-292`); empty-recording `total()` unwrap panic path (`:352,393`, `src/ui.rs:6597`); gev Duplicate upgrade parity with Codex.

## Verification

- Release builds at `2dc0b73` and parent `f607a41`; PTY screens (pyte, 140x40) for recorded gev/Codex, live gev (stub producer, real recording chunks), live Codex (growth), reopen, ai.toml gate both forms (quoted-backslash array trips it; `shell = "C:\…"` assignment does not).
- Recording field measurement: timestamp field/format/span/gaps, `duration_ms`/`time_to_first_token_ms` presence, Codex `history_sequence` contiguity.
- No code changed; no tests run (investigation only, per prompt). Worktree clean except this record.

## Left over

- Owner checks, run 2026-12-31 17:57 +0800 on Windows: ai.toml exists, only `log_dir` matches are comment lines 136/142 (excluded by `configured()`, `src/pty.rs:115-118`), no quoted-backslash line, `GEV_AI_LOG_DIR` env empty — **ai.toml gate not tripped**. Both appearance.conf locations: `timeline=true`, `monitor_gev=true`, `monitor_codex=true` — **preference causes ruled out**. Remaining live-side candidates: gev run outside a gevh shell tab, reopen baseline/layout semantics, completion pruning, duplicate-registration asymmetry. Still open: (c) live gev inside a gevh shell tab or external terminal; (d) after reopen, Session tab showed demo/empty vs the previous session.
- Windows behaviour unverified from this Linux VM.

## Original prompt

2dc0b73 (HEAD -> feat/ui-redesign-3a, origin/feat/ui-redesign-3a) ui: reflow token-fragmented Detail thinking text

Investigation only, no fix yet. Reproduce first: live gev session and live Codex session if possible, plus recorded playback of each. Report: (1) exact reproduction steps and which combinations break (live/recorded × gev/Codex); (2) root cause with file/line evidence — check live binding and projection refresh, playback reveal gates, response evidence classification (Evidence::Unavailable paths), and timeline duration computation (units, start/end anchors, idle-gap handling); (3) when it broke, if bisectable; (4) proposed fix scope, sliced. Distinguish measured facts from hypotheses. Task record written with the report. Push the record when done.

Follow-ups from owner: "need recording data?" (gev sessions zip + Codex rollout supplied), "not refreshing live, and i don't even see the timeline after i reopen gevh now".
