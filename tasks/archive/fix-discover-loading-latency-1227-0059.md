Agent: pi
Start time: 2026-12-27 00:59:50 +0800
End time: 2026-12-27 01:14:47 +0800

- Outcome: Discover opens immediately: Codex rows render from lightweight metadata with unavailable round counts and populate counts on the existing bounded background loader, cached across popup lifetimes and invalidated by recording changes. Local release-mode Codex tab latency dropped from 4.17 s to 24.7 ms (cached 19.0 ms).

## Requirements checklist

- [x] Remove synchronous full session import and semantic projection from Discover catalog loading
- [x] Render catalog rows immediately using lightweight metadata
- [x] Populate unavailable Codex round counts in the background using existing counting logic
- [x] Cache completed counts across Discover popup lifetimes and invalidate when the recording changes
- [x] Reuse available counts from retained sessions without triggering synchronous projection
- [x] Preserve the existing lightweight Gev catalog path
- [x] Display unavailable counts as unavailable rather than zero
- [x] Reuse existing background-loading infrastructure where practical
- [x] Avoid new round reconstruction algorithm, persistent database or unrelated catalog redesign
- [x] Verify opening Discover, switching harnesses, reopening Discover and refreshing changed recordings
- [x] Measure release-mode popup latency against the same local corpus as the investigation

## What changed

- `src/app/catalog.rs`: `CatalogEntry.rounds` is now `Option<usize>`. Retained rows reuse `snapshot.semantic_round_count_if_built()`; disk Codex rows start with `None`; Gev metadata keeps its lightweight count as `Some(meta.rounds)` and uses `None` when metadata is unavailable. Added file fingerprint + `CountCache` and changed `recording_round_count` to return `Option<usize>` while keeping the existing full-import counting logic.
- `src/session/model.rs`: added `semantic_round_count_if_built`, which reads the cached semantic projection only when already built and never constructs one synchronously.
- `src/app/loading.rs`: extended the existing bounded `SessionLoader` scheduler with catalog-count jobs and a `CatalogCount` completion event, using the same worker limit, queue, channel and `poll_loading` path.
- `src/app/sessions.rs`: hydrate Codex counts from the cache or queue background jobs; apply completed counts to the cache and any open Discover cache; stale results for changed files are discarded; deletion forgets cached counts.
- `src/app.rs`: added the app-lifetime count cache field.
- `src/ui.rs`: unavailable round counts render as `unavailable` instead of `0 rounds`.
- `src/app/recording_browser_tests.rs`: updated round assertions and added coverage for background loading/caching/refresh/reopen invalidation and retained-session count reuse without synchronous projection.

## How

Catalog loading now reads only existing lightweight metadata and fingerprints Codex files (size + modification time). Codex rows with no built retained projection get `None`, are rendered immediately as `unavailable`, and are submitted to the existing bounded background loader; the worker calls the existing `recording_round_count` import/projection logic off the UI thread. Completed counts are stored by canonical path and fingerprint, applied to the open popup via `poll_loading`, and reused on reopen/refresh while fingerprints match; a changed or replaced file invalidates the cached entry and queues a fresh count. Gev keeps its existing event-file metadata scan without background work.

## Verification

Release-mode popup latency against the same local corpus as the investigation (`~/.gev/sessions`: 18 files; `~/.codex/sessions`: 122 files / 231 MB), measured with the same temporary probe before and after (probe removed before commit):

- Before: Gev open 13.1 ms; Codex tab switch 4,173 ms; 122 entries; 0 unavailable.
- After: Gev open 14.1 ms; Codex tab switch 24.7 ms with 122/122 entries immediately unavailable; first popup render 1.2 ms; background counts completed in 3.15 s with 0 remaining unavailable; Gev reopen 12.8 ms; cached Codex switch 19.0 ms; Codex refresh 19.4 ms.

Tests run:

- `cargo test --lib app::recording_browser_tests`: 22 passed (includes open/switch/reopen/refresh changed-recording and retained-count tests).
- `cargo test --lib app::loading_tests`: 19 passed, 2 ignored probes.
- `cargo test --lib app::codex_monitoring_tests`: 16 passed, 1 ignored.
- `cargo test --lib app::session_history_tests`: 8 passed.
- `cargo test --lib app::session_metadata_tests`: 8 passed.
- `cargo test --lib app::lifecycle_tests`: 5 passed.
- `cargo test --lib app::automatic_tab_lifecycle_tests`: 6 passed.
- `cargo check --all-targets` and `cargo check --release`: passed.
- `cargo test --lib`: 1167 passed, 11 failed; failures are pre-existing/environment-related (`ipc::tests::*`, content access title mismatch, terminal recording/paste/shell timing, and `background_live_tests::live_prepared_update_atomically_reindexes_multiple_views_without_ui_build`, which passes in isolation).
- `cargo fmt -- --check`: changed hunks are formatted; pre-existing repository formatting diffs remain in unrelated files. Clippy warnings in touched files are pre-existing (no new warnings from this change).

## Left over

- Pre-existing untracked `docs/GEV-SESSION-DATA-CONNECTION.md` remains untouched.
- Full-suite pre-existing environment failures listed above remain out of scope.

## Original prompt
