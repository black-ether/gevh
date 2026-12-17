# Monitoring settings and Discover catalog freshness

## Report

**Outcome:** done

**What changed:**

- Added a Monitoring page to F12 Settings with independent gev and Codex automatic-discovery toggles, both enabled by default. Changes apply immediately and persist in `appearance.conf` (`monitor_gev`, `monitor_codex`).
- Normal startup now starts Codex monitoring when enabled; `--watch-codex` forces it for the current run without modifying the saved preference.
- Disabling gev monitoring stops automatic terminal-recording discovery; disabling Codex monitoring drops only the watcher. Existing readers, retained sessions, terminals and explicit Discover Inspect/Follow remain available. Re-enabling Codex starts a fresh watcher, preserving startup baselining and resume-on-growth.
- Discover keeps its popup-scoped catalog cache: the selected harness loads fresh on open, other tabs load on demand, closing and reopening (or Refresh) reloads recordings and Codex index titles, and no catalog scan runs while Discover is closed or during rendering/filtering/navigation.
- Updated affected usage text in `README.md` and `docs/SESSION-IMPORT.md` in place.

**How:** implemented in `src/app.rs`, `src/app/managed.rs`, `src/app/persist.rs`, `src/app/input_key.rs`, `src/app/workspace.rs`, `src/ui.rs`, `src/main.rs`; focused tests added in `src/app/codex_monitoring_tests.rs`, `src/app/monitoring_tests.rs`, `src/app/recording_browser_tests.rs`, `src/main.rs`; one navigation fixture in `src/ui.rs` updated for the added Settings page.

**Verification:**

- `cargo test --lib app::codex_monitoring_tests`: 15 passed, 0 failed, 1 ignored
- `cargo test --lib app::monitoring_tests`: 12 passed, 0 failed, 1 ignored
- `cargo test --lib app::recording_browser_tests`: 15 passed, 0 failed
- `cargo test --lib app::shortcut_tests`: 6 passed, 0 failed
- `cargo test --lib app::repository_metadata_tests`: 7 passed, 0 failed
- `cargo test --lib ui::tests`: 20 passed, 0 failed
- `cargo test --bin gevh`: 5 passed, 0 failed
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check`, `git diff --check`: passed

**Left over:** Discover's popup-scoped reload behavior was already present at HEAD; the requirement is now locked down by focused tests, with no further behavioral change there. Physical Codex/gev manual testing was not performed; verification uses deterministic fixtures and unit tests.

## Task record

- **Agent:** coder-s
- **Started:** 2026-12-17 18:35 +0800
- **Completed:** 2026-12-17 18:54 +0800

### Original prompt (verbatim)

[Note: model was just switched from DeepSeek-V4.1-Flash-1214 to DeepSeek-V4.1-Flash-1214 via deepseek. Adjust your self-identification accordingly.]

# L5.3 Follow-up — Persistent Monitoring and Catalog Freshness

Repository: gevh

Branch: `l4-2a-concurrent-monitoring`

Known HEAD: `aa537ef`

Follow AGENTS.md. Implement against current HEAD.

## Context

Gevh now supports concurrent live monitoring of gev and Codex recordings, independent session ownership, recorded playback, session metadata and on-demand historical discovery.

Codex monitoring was initially opt-in through `--watch-codex`. The Discover popup was subsequently introduced to enumerate historical recordings lazily, without importing their full contents.

Physical testing confirmed that both features work, but identified two usability problems:

- Normal startup does not discover live Codex sessions without `--watch-codex`.
- Discover retains stale catalog entries after new recordings are created.

The underlying monitoring, ingestion, identity and session ownership architecture is already implemented and verified. Do not redesign it.

Relevant implementation locations:

- `src/app/codex_watch.rs` — Codex discovery and title-index reader.
- `src/app/catalog.rs` — harness-specific recording catalogs.
- `src/app/sessions.rs` — session selection and Discover operations.
- `src/app/workspace.rs` — session resources and monitoring.
- `src/app/persist.rs` — persistent preferences.
- `src/app/input_key.rs`, `src/ui.rs` — settings and interaction.
- `src/main.rs` — startup arguments.

## 1. Persistent monitoring settings

Add a Monitoring page to the existing F12 Settings interface with independent gev and Codex monitoring toggles.

- Default both to enabled.
- Apply changes immediately and persist them across restarts.
- Retain `--watch-codex` as an explicit startup override without silently changing the saved preference.
- Disabling monitoring stops automatic discovery for that harness. Existing readers, retained sessions and terminal processes remain unaffected.
- Explicit manual following remains available.
- Preserve trusted-root restrictions, discovery budgets, startup baselining and resume-on-growth behavior.

Normal startup must not import the entire historical archive.

## 2. Discover catalog freshness

The existing Discover popup contains Codex and gev tabs, cached catalogs, filtering, Inspect, Follow and Refresh.

Change the cache lifetime:

- Opening Discover refreshes the selected harness catalog.
- Visiting another harness tab loads its catalog on demand.
- Cache entries for the duration of the popup.
- Closing and reopening Discover starts a fresh catalog load.
- Explicit Refresh remains available.

Ensure newly created recordings and updated index titles become visible after reopening Discover.

Do not scan historical catalogs during startup, ordinary rendering, filtering or navigation. Automatic live monitoring remains independent.

Preserve existing deduplication, retained-history access, title provenance, inspection and following behavior.

## 3. Verification

Add focused tests for:

- Monitoring defaults and preference persistence.
- Startup override.
- Runtime monitoring toggles.
- Preservation of existing session readers.
- Catalog refresh after closing and reopening Discover.
- Updated titles and newly created recordings.
- Zero historical catalog scans while Discover is closed.

Run focused regression tests only.

Update affected usage instructions in README.md and docs/SESSION-IMPORT.md. Replace outdated statements rather than adding new sections.

No other documentation changes, architectural investigations, new dependencies or unrelated refactoring.

Commit locally. Do not push.

Stop after reporting.

### Requirements checklist

- [x] Monitoring Settings page with independent gev and Codex toggles, default enabled
- [x] Toggles apply immediately and persist across restarts
- [x] `--watch-codex` startup override without changing the saved preference
- [x] Disabling stops automatic discovery per harness; readers, sessions, terminals untouched; manual following stays available
- [x] Normal startup does not import historical recordings; existing baselining/resume-on-growth preserved
- [x] Discover refreshes selected harness on open, loads other tabs on demand, caches only for the popup lifetime, explicit Refresh preserved
- [x] New recordings and updated index titles visible after reopening Discover; no catalog scans while closed
- [x] Focused tests added and focused regression tests pass
- [x] README.md and docs/SESSION-IMPORT.md updated in place
