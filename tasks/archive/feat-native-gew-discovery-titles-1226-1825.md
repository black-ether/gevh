Agent: Pi
Start time: 2026-12-26 18:25:12 +0800
End time: 2026-12-26 18:43:32 +0800

- Outcome: Implemented native GEV discovery and loaded-session title resolution by recorded-title priority, first recorded user question/message fallback, and Untitled only when neither exists. Discovery now reads latest metadata updates without full ingestion or unnecessary payload loads, normalizes multiline titles only for display, preserves Codex behavior, and was verified against the local native GEV inventory and focused regressions. Release executable rebuilt; changes committed and pushed on `q6-terminal-access`.

## Requirements checklist

- [x] Resolve native GEV discovery titles by priority: latest non-empty recorded title, first non-empty user question/message, then Untitled.
- [x] Use identical title resolution semantics in discovery and loaded sessions.
- [x] Treat the first user message only as a fallback display title without modifying recordings.
- [x] Resolve titles without full ingestion or semantic projection; avoid unnecessary request/response payload reads.
- [x] Preserve responsive discovery across large inventories and reuse existing catalog caching/invalidation.
- [x] Refresh titles when recordings receive metadata updates.
- [x] Normalize multiline titles for single-line display without modifying recorded content.
- [x] Preserve existing filtering, sorting and Codex discovery behavior.
- [x] Add focused regressions for explicit titles, fallbacks, updates, empty/incomplete recordings, filtering and no full loading.
- [x] Validate against local native GEV inventory without committing personal recordings.
- [x] Measure discovery latency before and after.
- [x] Run focused regressions, rebuild release executable, commit and push.
- [x] No GEV production changes; no AI-generated titles; no M2 work.

## What changed

- `src/session/model.rs`: added shared `SessionTitle::resolved()` resolution, display-only `single_line_title()`/`normalized_text()`, non-serialized `Session::title_fallback`, and `Session::resolved_title()`. Recorded `metadata.title` states remain unchanged.
- `src/session/gev.rs`: records the first non-empty `turn_start.question` or recorded user payload message as fallback without altering recordings; exposes shared question/message/title helpers. Request sidecar scanning is only used when no explicit title or recorded question exists.
- `src/app/catalog.rs`: replaced the early-stopping bounded prefix metadata read with a metadata-only event-stream scan that keeps the latest `session_start`/`metadata_update` title and first user question fallback, validates session identity, skips malformed/incomplete lines safely, reads request payloads only for fallback when needed, and formats/filters with normalized single-line display titles. Existing catalog popup caching, explicit refresh, sorting and Codex behavior are unchanged.
- `src/app/workspace.rs`, `src/ui.rs`: loaded session titles, pickers, bottom status and retained catalog entries use `Session::resolved_title()` with single-line display normalization; Codex index-title separation is preserved.
- Tests updated/added in `src/session/tests.rs`, `src/app/recording_browser_tests.rs`, `src/app/session_metadata_tests.rs` for fallback, explicit override, later updates, payload fallback, malformed/incomplete/empty recordings, loaded/discovery parity, filtering, refresh after append, simulated restart, multiline normalization and no import during discovery.

## How

- Root cause: a native `session_start.title: null` becomes `SessionTitle::Cleared`, and the old `is_available()` early-stop treated that as final even though `session_start.title: null` precedes the actual `metadata_update` title in the native inventory. The old 64 KiB/128-line bound also missed later updates, and discovery had no first-user fallback.
- Discovery scans event rows line-by-line with cheap kind-marker filtering before JSON parsing, so irrelevant large event lines do not require parsing or projection; it never imports sessions or reads response payloads, and request payloads are opened only when no explicit title or recorded question exists.
- A shared resolver in the session model gives discovery and loaded snapshots identical priority and display normalization semantics. The first question/message is retained only as fallback display text, not written into recorded metadata or content.
- Existing Discover popup cache/refresh behavior reloads recordings on open/explicit refresh, so appended `metadata_update` records become visible on refresh/restart.

## Verification

- Local native GEV inventory (`~/.gev/sessions`): 47 `events.jsonl` recordings on disk, 46 catalog entries after existing deduplication; before change 0/46 titled (all Untitled), after change 46/46 titled. Personal recordings were read locally only and not copied/committed.
- Release discovery latency (same local inventory, warm process, 50 timed catalog loads): before median 23.646 ms (min 21.411, p95 26.664); after median 24.697 ms (min 22.794, p95 27.296), approximately +1.05 ms (+4.4%).
- Focused regressions passed: `session::` 236 passed / 9 ignored; `app::recording_browser_tests` 16 passed; `app::session_metadata_tests` 8 passed; `app::repository_metadata_tests` 5 passed; `app::codex_monitoring_tests` 16 passed / 1 ignored.
- New regressions cover sessions without titles showing first user question/message before opening, loaded/discovery title parity, recorded titles overriding fallbacks, later metadata updates replacing earlier titles, refresh after appended metadata update, simulated restart persistence, empty/malformed/incomplete recordings, normalized multiline display/filtering, and discovery not importing sessions or loading unnecessary payloads.
- `cargo build --release` succeeded; `target/release/gevh.exe` rebuilt for manual verification.
- Changed files are rustfmt clean. Full `cargo fmt -- --check` and `cargo clippy --all-targets -- -D warnings` still report pre-existing unrelated findings in untouched code; changed files have no new clippy findings.
- No GEV production changes, no AI-generated titles, no M2 work.

## Left over

- Interactive manual verification of the rebuilt release executable remains for the owner; automated headless/catalog tests and release build passed.
- No unresolved task-owned defects or uncommitted task-owned repository changes.

## Original prompt
