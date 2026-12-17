# L5.2 — Harness-Aware Session Catalog

## Report

**Outcome:** done

**What changed:**

- Tab dropdowns now show `s Sessions` and `h Discover` only when opened on a Session tab; non-Session tabs keep the existing type, detach, detached and shell operations and hide the session entries. The old `h History` and separate Recording menu/navigation are gone; no `Recordings` entry exists.
- Added one Discover popup with Codex and gev harness tabs, clickable by mouse and switchable by Tab/BackTab/Left/Right. It combines retained workspace sessions with discoverable on-disk recordings for the selected harness, deduplicated by native identity and canonical recording path, and preserves retained-history binding, removal (`x`), snapshot inspection (Enter / Inspect), explicit live following (Ctrl+F / Follow) and explicit refresh (Ctrl+R / F5).
- Discover catalogs load lazily only when Discover opens, a harness tab is first selected or refresh is requested. Per-harness caches serve filtering, navigation and rendering; no catalog scan occurs at startup, during ticks/rendering or when opening the tab menu.
- Added a metadata-only catalog (`src/app/catalog.rs`) with full native IDs retained internally, first-eight-character IDs for rows, `short ID · title · date` ordering, neutral `Untitled` fallback, and title/full-ID/date filtering. Codex reuses `codex_watch::catalog` and reads the sibling `session_index.jsonl` matched to UUID thread IDs, keeping index titles (`CatalogTitleSource::CodexIndex`) distinct from recorded metadata titles (`CatalogTitleSource::RecordingMetadata`). gev uses only known roots (open shell recording roots, retained recording roots, `GEV_AI_LOG_DIR`, `ai.toml` `log_dir`, and bounded gevh temporary launch roots) with a bounded metadata prefix read for session ID, title and date.
- Full conversation import still happens only on Inspect or Follow through existing registration, playback, Reader, Session view, deduplication, removal suppression and live monitoring paths. Automatic `--watch-codex` monitoring is unchanged and independent; the bottom status-bar suffix abbreviation and compact Session tab labels were not changed.

**How:**

Reused `codex_watch::catalog`/discovery, `gev::recordings`, `Playback::load`, `recorded_snapshot`/`register_live`/`follow_existing_live`, `Workspace` canonical paths and removal suppression, `Reader` live polling, and existing Session view/playback selection. Focused changes in `src/app.rs`, `src/app/catalog.rs` (new), `src/app/sessions.rs`, `src/app/workspace.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/ui.rs`, `src/app/codex_watch.rs`, `src/app/managed.rs`, `src/app/{panes,tabs,terminals}.rs`, and updated/added tests in `src/app/recording_browser_tests.rs` and affected existing app tests. No dependencies added.

**Verification:**

- `cargo test --all-targets --no-fail-fast`: lib 428 passed, 0 failed, 12 ignored; `src/main.rs` 4 passed; `tests/duration_terminal.rs` 1 passed; bench/inspect 0 tests.
- New focused tests (`recording_browser_tests`, 12 passed) cover menu scoping, lazy catalog loading/caching/refresh, keyboard and mouse harness switching, Codex index title correlation and provenance, gev bounded metadata titles and Untitled fallback, full-ID/title/date filtering, identity and canonical-path deduplication, retained-history access/removal suppression, Inspect/Follow mouse actions and growth, independent `--watch-codex` monitoring, narrow-width controls, and the large catalog fixture. New `catalog` tests cover bounded temp-root scanning and `ai.toml` `log_dir` parsing.
- Catalog opening cost, 2000-entry synthetic Codex catalog: debug build ~84.5 ms open and ~32.2 ms for 50 selections + 5 frames; release build ~71.7 ms warm (139 ms first cold run) and ~5.2 ms for 50 selections + 5 frames. Thread-local load counter confirmed zero catalog loads while Discover was closed through startup, ticks, rendering and tab-menu opening, no rescans on cached navigation/harness switching, and a scan only on explicit refresh.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check`, `git diff --check` all passed.

**Left over:**

- gev catalog metadata reads are bounded to a 64 KiB / 128-line prefix; titles beyond that prefix display the neutral `Untitled` fallback. Codex index reads are bounded to 4 MiB / 8192 lines. Gev scanning is bounded to 256 roots / 8192 entries.
- Physical Codex/gev harness live testing was not performed; coverage uses deterministic fixture trees.

---

## Task record

- **Agent:** coder-s
- **Started:** 2026-12-17 15:25 +0800
- **Completed:** 2026-12-17 16:19 +0800

### Original prompt (verbatim)

[Note: model was just switched from DeepSeek-V4.1-Flash-1214 to DeepSeek-V4.1-Flash-1214 via deepseek. Adjust your self-identification accordingly.]

Follow AGENTS.md. Implement against current HEAD of gevh.
Before you start anything, create a task record according to AGENTS.md and mark task start time.
previous task record, read if necessary
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-codex-recording-browser-1217-1427.md"
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-live-codex-monitoring-1217-1338.md"

Consolidate historical session access into a discoverable, harness-aware interface with on-demand catalog loading.
- Show Sessions and Discover only when opening the dropdown on a Session tab.
- Replace the History entry with h Discover.
- Do not introduce a separate Recordings entry.
- Preserve general tab operations and their existing behavior.
Replace the existing History/Recordings navigation with one popup containing harness tabs:
- Codex
- gev
Make harness tabs mouse-clickable and keyboard-accessible.

Include retained workspace sessions and discoverable on-disk recordings for the selected harness. Deduplicate by existing identity and canonical recording path.

Preserve access to retained history, existing removal operations, snapshot inspection and explicit live following.

Reuse existing recording discovery, registration, playback and monitoring infrastructure.

For gev, use existing known recording sources and supported logging locations. Do not introduce unrestricted filesystem searches.
Do not scan historical recording catalogs during startup, normal rendering or tab-menu opening.

Load the selected harness catalog only when Discover opens or its harness tab is selected.

Cache catalog entries while browsing. Filtering and navigation must operate on the cached entries.

Allow explicit refresh if needed.

Preserve independent automatic live monitoring, including --watch-codex.

Do not import complete conversation histories until the user selects Inspect or Follow.
For Codex, inspect and reuse session_index.jsonl where available. Match recorded titles to native thread IDs using authoritative identifiers.

For gev, use authoritative title metadata from its existing recordings and retained session resources.

Keep catalog metadata reads lightweight and bounded.

Display rows in this order:

short native ID · conversation title · date

Use the first eight characters of the native ID for catalog presentation. Preserve full IDs internally and allow filtering by title, full ID or date.

Use a neutral Untitled fallback when titles are unavailable. Do not generate titles or infer them from conversation contents.

Keep Codex index titles distinguishable from historical metadata recorded inside a session.

Do not change the existing suffix-based identity abbreviation in the bottom status bar or compact Session tab labels.
Provide visible, clickable Inspect and Follow actions.

Preserve keyboard navigation and filtering. Essential controls must remain discoverable at narrow terminal widths.
Verify menu scoping, lazy catalog loading, harness switching, title correlation, filtering, deduplication, retained-history access, inspection and following.

Measure catalog opening cost and confirm that no historical catalog scans occur while Discover is closed.

Run focused regression tests.
No SQLite dependency, app-server integration, terminal association, repository metadata expansion or unrelated redesign.

Only update the task record. No other documentation changes.

Commit locally. Do not push.

### Requirements checklist

- [x] Sessions/Discover scoped to Session-tab dropdown; History replaced by `h Discover`; no Recordings entry; general tab operations preserved
- [x] One popup with Codex/gev harness tabs, mouse-clickable and keyboard-accessible
- [x] Retained workspace sessions + on-disk recordings per harness, deduplicated by identity and canonical recording path
- [x] Retained history, removal operations, snapshot inspection, explicit live following preserved
- [x] Reuse existing discovery/registration/playback/monitoring; gev known sources only, no unrestricted search
- [x] No catalog scan at startup/rendering/tab-menu open; load selected harness only on Discover open or tab select; cache; explicit refresh
- [x] Automatic live monitoring (--watch-codex) independent and preserved
- [x] No full history import before Inspect/Follow
- [x] Codex session_index.jsonl titles matched to native thread IDs by authoritative identifiers
- [x] gev authoritative title metadata from recordings/retained resources
- [x] Lightweight bounded metadata reads
- [x] Row order: short native ID (first 8) · title · date; full IDs preserved; filter by title/full ID/date
- [x] Neutral Untitled fallback; no generated/inferred titles
- [x] Codex index titles distinguishable from in-session metadata titles
- [x] Bottom status bar and compact Session tab labels unchanged
- [x] Visible clickable Inspect/Follow actions; keyboard nav/filtering; narrow-width discoverability
- [x] Verification: menu scoping, lazy loading, harness switching, title correlation, filtering, dedup, retained history, inspection, following
- [x] Catalog opening cost measured; confirm no scans while Discover closed
- [x] Focused regression tests; no SQLite/app-server/terminal association/repo metadata/unrelated redesign
- [x] Only task record updated; committed locally, not pushed
