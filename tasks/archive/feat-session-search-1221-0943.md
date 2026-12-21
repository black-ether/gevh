# feat — Session-wide search

Agent: DeepSeek-V4.1-Flash-1214 (pi)
Started: 2026-12-21 09:43:07 +0800
Completed: 2026-12-21 10:02:46 +0800

## Report

## Report

- Outcome: done.
- Baseline: `19ed051892c14d2ce85c5cb961e0637c4a8e4c7b` on `q3-terminal-recording`.
- What changed:
  - Added session-wide search in `src/app/search.rs` over the existing installed snapshot: the session overview/supplementary document, every authoritative Round document in order, and the existing no-Round fallback documents (`document::action`, `document::inference`, `document::content`). Each document is built, scanned and dropped sequentially; no combined session document, index, database, dependency, reimport or second semantic projection was added.
  - Matching is case-insensitive literal text over pre-settings text-bearing blocks, so folded and globally hidden sections remain searchable while Metadata/retained-context builders are not searched. Results carry session, snapshot revision, Flow resource, authoritative Turn/Round IDs and numbers, section key/label/path, block index, character match offset and a short highlighted snippet.
  - Added a compact modal search popup (`src/ui.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/app.rs`) opened by the configurable Global shortcut `Ctrl+F` (`Search session`) and closed by Esc. It provides query input with paste, match count, scrollable result list, Turn/Round identifier, section label, snippet with highlighted match, keyboard Up/Down/PageUp/PageDown/Tab/BackTab/Enter/Esc navigation, mouse wheel, result click and click-outside close. Search runs only on Enter submission, not per keystroke.
  - Result activation updates the session Round wall selection, opens/focuses an unpinned Detail tab, and directly jumps the matching Flow place or ordinary Detail document. It focuses the target section, temporarily expands folded ancestors/section and reveals globally hidden ancestors/section through per-view expansion/reveal state; `DetailSettings` and persisted presentation settings are unchanged. Pinned Detail panes are skipped and never retargeted.
  - Added `Document::apply_detail_settings_with_reveals` and threaded per-view section reveals through ordinary Detail and `FlowContext`/`FlowCache` keys. Flow search jumps use the existing bounded place window from the target place only and do not construct preceding Round documents.
  - Search consumes one consistent snapshot revision at submission; `sync_session`/draw/navigation checks invalidate stale results when the revision changes (keeping the query for explicit resubmission) and never rerun per incoming live record. During playback, scanning filters blocks/gates through the shared `execution::reveal_complete` boundary and snapshots only the revealed prefix.
- How:
  - Reused `SessionAccess`, the existing semantic projection, `document::session_overview`/`round`, existing fallback builders, `FlowPlace`/`FlowCache`, `TextViewport` per-view disclosure and the existing `Reveal::complete` pacing formula. No wall mode, parser grammar, semantic ownership or ingestion path changed.
- Search interaction:
  - `Ctrl+F` opens the "Search session" popup for the currently focused/selected session; type query, press Enter to run, Up/Down/PageUp/PageDown/Tab/BackTab or mouse wheel move selection, Enter or click a result navigates, Esc closes. Editing the query clears old results so the next Enter runs a fresh search; stale results clear on revision change and Enter reruns.
- Navigation behavior:
  - Ordinary Detail and Flow both land on the authoritative Round or session overview (Supplementary), focus the section header, scroll to it and apply temporary per-view reveal/fold overrides. Pinned Detail stays on its independent target; other unpinned Detail panes follow. Flow caches only the target/visible following places, not preceding Rounds.
- Measurements (Windows release, single build, 5 samples each, median shown; search against already imported session, separate from ingestion):
  - 45-round reference (`reference-45-round.jsonl`, 171 activities / 45 rounds), query `the`: ingestion 617.637 ms; search median 10.405 ms (min 10.072 ms, max 10.846 ms); 790 matches. Query `example` (0 matches): search median 7.757 ms (min 7.440 ms, max 8.729 ms).
  - 171-round reference (`session-946aaba0d8bc.jsonl`, 568 activities / 171 rounds), query `the`: ingestion 15,080.563 ms; search median 37.816 ms (min 37.393 ms, max 42.545 ms); 1,970 matches.
- Verification:
  - `cargo fmt --all`; `git diff --check` clean.
  - New `app::search_tests`: 11 passed — Codex and gev case-insensitive matching with authoritative identity, multiple matches per section with distinct positions/highlights, folded and hidden content with temporary navigation reveal in ordinary Detail and Flow, supplementary content and sessions without rounds (including overview navigation), empty queries/no matches/settings preservation, ordinary Detail and Flow direct navigation without preceding Rounds, pinned Detail isolation, live snapshot revision invalidation/resubmit, playback future/unrevealed content boundaries, configurable shortcut/mouse/scroll, and release measurement harness.
  - Focused regressions passed: `app::search_tests` 11, `app::flow_detail_tests` 18, `app::detail_settings_tests` 14, `app::detail_tests` 10, `app::playback_tests` 18 passed/2 ignored, `app::shortcut_tests` 6, `ui::tests` 21, `session::transcript_tests` 7.
  - Full lib suite: 735 passed, 0 failed, 17 ignored.
- Left over:
  - Section-level landing only; exact within-section row scrolling was not added (optional per brief).
  - Playback visibility conservatively hides a block/reveal group until its reveal boundary completes, rather than exposing a partially typed prefix; this meets the no-leak boundary but delays partial hits until completion.
  - No-round fallback `Activity` results are scanned for completeness; navigation is wired through overview/Round resources (the existing fallback loop is empty for current no-round sessions because their activities are already in the overview/supplementary content).
  - Private reference measurements are single-machine release samples, not a new benchmark framework; private recordings were not modified or committed.
  - No push or merge performed.

## Original prompt

# Q4.2c — Session-wide search

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `19ed051892c14d2ce85c5cb961e0637c4a8e4c7b`

Follow AGENTS.md.

Reference: Q4-ARCH-SESSION-ARCHITECTURE-REVIEW.md, §4.

## Objective

Implement session-wide text search with direct navigation to matching Detail content.

Reuse the existing semantic projection, structured document builders and bounded Flow navigation.

## 1. Search scope

Search the currently selected session using its installed snapshot.

Default scope: pre-settings structured document content, including folded and hidden sections.

- Include session overview and supplementary content.
- Include all Round documents.
- Support sessions without rounds through existing document fallbacks.
- Do not search raw forensic evidence or retained context in this first version.
- Use case-insensitive literal text matching.

Search must not reimport the recording or create another semantic projection.

## 2. Search implementation

On query submission:

- Iterate existing searchable resources.
- Build one document at a time.
- Scan its text-bearing blocks.
- Collect matching snippets and resource/section identities.
- Drop intermediate documents.

Do not retain a full-session document or introduce a search index, database or dependency.

Each result should identify its session, snapshot revision, resource, section and matching text position.

Preserve authoritative Turn and Round identities.

## 3. Search interface

Provide a compact session search popup consistent with existing gevh UI conventions.

Include:

- Query input.
- Match count.
- Scrollable result list.
- Turn/Round identifier.
- Section label.
- Short matching snippet.
- Highlighted matching text.
- Keyboard and mouse navigation.

Use an available configurable keyboard shortcut. Check existing bindings before assigning it.

Run the search on submission rather than rebuilding every document on each keystroke.

## 4. Result navigation

Selecting a result should:

- Navigate to the corresponding wall resource.
- Jump directly to the corresponding Detail document.
- Locate and focus the matching section.
- Temporarily expand folded sections and reveal hidden sections when required.
- Preserve global presentation settings.
- Avoid constructing preceding Round documents.

Support ordinary Detail and Flow.

Do not silently retarget an independently pinned Detail pane.

Section-level landing is sufficient for this first version. Exact within-section row positioning is optional if already supported without substantial new machinery.

## 5. Live sessions and playback

Search against one consistent snapshot revision.

Detect stale search results after session revision changes. Refresh or invalidate them before navigation.

During playback, do not expose content beyond the current reveal boundary.

Do not automatically repeat expensive searches on every incoming live record.

## 6. Verification

Cover:

- Codex and gev.
- Case-insensitive matching.
- Multiple matches within a section.
- Folded and hidden content.
- Supplementary content.
- Sessions without rounds.
- Empty queries and no matches.
- Direct navigation in ordinary Detail and Flow.
- Pinned Detail isolation.
- Live snapshot invalidation.
- Playback reveal boundaries.
- Search closure without modifying global settings.

Measure search latency on the existing 45-round and 171-round references, if available.

Measure search against an already installed session separately from recording ingestion.

## Resource constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- Stop on allocation failures or abnormal resource pressure.

## Non-goals

- No Codex-specific transcript corrections.
- No parser or semantic ownership changes.
- No ingestion optimization.
- No search index, regex engine or embeddings.
- No cross-session search.
- No harness architecture migration.
- No new wall modes.
- No new dependencies.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Run formatting and focused regression tests. Commit locally.

Report exact SHA, search interaction, navigation behavior, measurements, tests and limitations.

## Requirements checklist

- [x] Search scope: selected session installed snapshot; pre-settings overview/supplementary + all Round docs + no-round fallbacks; no raw forensic evidence/retained context; case-insensitive literal; no reimport/extra projection
- [x] Search implementation: sequential one-document-at-a-time scan, drop intermediates, snippets/resource/section/position/session/revision, authoritative Turn/Round identities, no index/db/dependency
- [x] Search interface: compact popup with query input, match count, scrollable list, Turn/Round id, section label, snippet, highlighted match, keyboard/mouse; configurable available shortcut; submission-triggered
- [x] Result navigation: wall resource, direct Detail doc, focus/reveal section, temporary expand/reveal preserving global settings, no preceding rounds, ordinary Detail + Flow, pinned Detail isolation
- [x] Live/playback: consistent revision, stale invalidation before navigation, playback reveal boundary, no auto-repeat on live records
- [x] Verification: coverage list, latency measurements on 45-round/171-round refs separate from ingestion, fmt/focused tests, task archive, local commit only
