# L5.1b — On-Demand Codex Recording Inspection

## Report

**Outcome:** done

**What changed:**

- Added a metadata-only recording catalog (`codex_watch::catalog`) reusing the existing bounded `YYYY/MM/DD/rollout-*.jsonl` discovery, trusted-root, link and 8192-entry budget checks. Entries carry directory-derived date, thread UUID from the filename when present, and filename fallback; catalog scans never open recordings or modify the live watcher baseline.
- Added an on-demand recording browser (`RecordingMenu`) opened with `r` from the existing History picker (History now renders an empty-list hint so the browser is reachable), with case-insensitive filtering, selection navigation, Enter snapshot inspection, Ctrl+F explicit live following, Esc back to History, and mouse scroll/click support. The catalog is scanned once when opened and cached in memory; catalog root is configured on demand even without `--watch-codex`.
- Snapshot inspection imports full contents only for the selected path through existing `Playback::load`/`RecordedSession`, registers with a canonical recording key, binds a manual Session view and selects playback. Explicit following reuses the existing live `Reader`/`register_live` path without a shell or new question, or upgrades an already inspected snapshot in place preserving its `SessionId`.
- Canonical-path deduplication now resolves across live, recorded/snapshot and imported records (`session_for_recording`). Selection of an already registered recording reuses it without re-import or a duplicate record.
- Preserved automatic monitoring, removal/monitoring suppression and resume-on-growth. A previously inspected snapshot whose recording later grows is promoted to live following in place by the automatic watcher; already following or explicitly stopped live records stay untouched.

**How:**

Reused `codex_watch::discover` for catalog enumeration, existing `Playback::load`/`RecordedSession` and `LiveBinding`/`Reader`, `Workspace` registration and canonical key helpers, placeholder adoption, `SessionView` binding/playback selection, and existing automatic tab/scan paths. Focused changes in `src/app/codex_watch.rs`, `src/app/workspace.rs`, `src/app/sessions.rs`, `src/app/managed.rs`, `src/app.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/app/{panes,tabs,terminals}.rs`, `src/ui.rs`, `src/main.rs`; new tests in `src/app/recording_browser_tests.rs`. No dependencies added.

**Verification:**

- `cargo test --all-targets --no-fail-fast`: lib 420 passed, 0 failed, 12 ignored; `src/main.rs` 4 passed; `tests/duration_terminal.rs` 1 passed.
- New `recording_browser_tests`: 6 passed, covering startup existing recordings without auto-import, catalog metadata/filtering/date/UUID/fallback, snapshot inspection without growth or reader, explicit following of existing content plus subsequent growth without terminals, duplicate registration prevention, switching recorded sessions and playback, in-place snapshot promotion on explicit follow and on automatic resume-on-growth, and a 2000-entry catalog responsiveness check.
- Existing automatic resume-on-growth regression test `codex_monitoring_tests::startup_baseline_defers_resumed_recordings_until_growth` still passes; no demonstrated regression found in the existing baseline/resume path, and the snapshot inspection interaction is covered by the new promotion test.
- Large catalog debug timing: 2000 entries open in 31.5 ms; 50 selections + 5 rendered frames in 28.1 ms. Catalog interaction does not rescan on ticks.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check`, `git diff --check` all passed.

**Left over:**

- Catalog stays bounded by the existing 8192-entry scan budget; exceeding it surfaces the existing scan error rather than a partial list.
- Title-index integration, repository metadata expansion, process association, app-server integration and terminal inference were intentionally not implemented.
- Physical live Codex testing was not performed; coverage uses deterministic rollout fixtures.

---

## Task record

- **Agent:** coder-s
- **Started:** 2026-12-17 14:27 +0800
- **Completed:** 2026-12-17 14:47 +0800

### Original prompt (verbatim)

[Note: model was just switched from DeepSeek-V4.1-Flash-1214 to DeepSeek-V4.1-Flash-1214 via deepseek. Adjust your self-identification accordingly.]

# L5.1b — On-Demand Codex Recording Inspection

Follow AGENTS.md. Implement against current HEAD of gevh.

previuos task record:
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-live-codex-monitoring-1217-1338.md"

## Observation

Physical testing confirmed automatic Codex monitoring after submitting a new question. However, resuming an existing conversation without submitting another question does not discover its recording.

The user also needs to inspect finished Codex tasks without reopening the conversation or generating new inference activity.

## Objective

Make existing Codex recordings discoverable and inspectable on demand, independently of automatic live discovery.

## Implementation

- Reuse the existing Codex recording discovery mechanism to provide a lightweight recording catalog.
- Add a recording browser accessible through the existing History picker.
- List eligible recordings with date, recorded identity where cheaply available, and filename fallback.
- Support filtering and selection.
- Allow the user to inspect a selected recording as a snapshot or explicitly follow it as a live recording.
- Import full recording contents only when selected.
- Reuse existing session registration, playback, live Reader, projections and Session views.
- Avoid duplicate workspace records when the selected recording is already registered.
- Preserve existing automatic monitoring and resume-on-growth behavior.
- Preserve trusted-root restrictions, discovery budgets and explicit monitoring suppression.

Manual following must not require a new question or terminal association.

Do not automatically import the entire historical archive.

Do not infer which recording belongs to a resumed Codex terminal from timestamps or working directories.

## Verification

Cover existing recordings at startup, inspection without growth, explicit following, subsequent growth, duplicate registration prevention and switching between recorded sessions.

Verify that large recording catalogs do not make the interactive application unresponsive.

Check whether the existing automatic resume-on-growth path works correctly; fix any demonstrated regression.

## Constraints

No title-index integration, repository metadata expansion, process association, app-server integration or new dependencies.

Do not redesign the existing session architecture.

Only update the task record. No other documentation changes.

Commit locally. Do not push.

### Requirements checklist

- [x] Lightweight recording catalog reusing existing discovery (date, identity/fallback, bounded)
- [x] Recording browser through History picker with filtering and selection
- [x] Snapshot inspection or explicit live following; import only on selection
- [x] Reuse existing registration/playback/Reader/projections/views; no duplicate records
- [x] Preserve automatic monitoring, resume-on-growth, trusted root, budgets and suppression
- [x] Verification: startup recordings, snapshot no growth, follow + growth, dedup, switching, large catalog responsiveness, resume-on-growth check
