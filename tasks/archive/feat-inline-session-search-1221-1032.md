# feat — Inline session search and match highlighting

Agent: DeepSeek-V4.1-Flash-1214 (pi)
Started: 2026-12-21 10:32:54 +0800
Completed: 2026-12-21 10:45:20 +0800

## Report

- Outcome: done.
- Baseline: `2f7f187ed162770e32ee5ebd8a27e82728ad3e3a` on `q3-terminal-recording`.
- What changed:
  - Replaced the modal search popup with a one-row inline search bar reserved at the bottom of the hosting unpinned Detail pane (`src/ui.rs`). Detail content is laid out above it, never overlaid; it shows query input with caret/horizontal scroll, current/total count, `↑`/`↓` buttons and `✕` close.
  - Search state is now non-modal (`src/app/search.rs`): `focused` tracks input focus while the bar stays visible; `closed_searches` retains the query/results per session for same-revision reopen. `Ctrl+F` (or the configured binding) opens/focuses the bar; Enter submits a new query or advances (wrapping) to the next match; Shift+Enter/Up/previous button goes backward with wrap; Esc releases input focus; clicking Detail releases focus without closing; explicit close removes the bar and highlights. Stale revision invalidation keeps query text, clears results, and displays `Stale · Enter to re-search` until explicit resubmission.
  - Added transient rendered-text highlighting (`src/execution.rs`, `src/ui.rs`): `Body` emits a parallel `LineMap` per rendered line recording the source block origin and per-character source offset; `apply_line_highlights` splits rendered spans only at matched character intervals and patches theme-aware current (accent background) and secondary (tinted background/underline) styles, preserving syntax styles outside matches. Cached Flow documents remain highlight-free; highlighting is applied only to visible window lines at draw time.
  - Added one `origin` block index to `document::Block` (assigned on first settings application and preserved through filtering/appends) plus shared `document::block_text`; search results now also carry `match_len`. Exact navigation uses the existing block index/offset with `locate_match`, `FlowCache::match_row`, a line-wrapper row helper matching ratatui `Wrap { trim: false }`, and existing section reveal/focus paths. Flow jumps target only the result place (no preceding Rounds); same-place navigation reuses cached Flow documents.
  - No new dependencies, parser/semantic changes, second document representation, full-session rendered cache, reimport, or projection rebuild. Clipboard/transcript/export code paths were untouched; rendering text is unchanged.
- How:
  - Verified search navigation keeps the bar open and reuses `results`/`by_resource` without calling `search_session`; only the target rendered document/window is highlighted. Pinned Detail panes are skipped for host/navigation/highlighting.
  - Added regression tests in `src/app/search_tests.rs` covering inline open/focus/Esc/click/close, query persistence and result reuse, Enter/Shift+Enter and mouse arrow wrap, multiple matches in one section/line, current/secondary styles, theme change, folded/hidden temporary reveal, long tool-result exact navigation, wrapped Unicode text, ordinary Detail and Flow (including no preceding/cached rebuild), pinned isolation, configurable shortcut, live revision stale/resubmit, playback reveal boundaries, and clipboard/transcript equality.
- Verification:
  - `cargo fmt --all -- --check`; `git diff --check` clean.
  - `app::search_tests`: 11 passed.
  - Focused regressions: `app::flow_detail_tests` 18, `app::detail_settings_tests` 14, `app::detail_tests` 10, `app::playback_tests` 18 passed/2 ignored, `app::shortcut_tests` 6, `ui::tests` 21, `session::transcript_tests` 7 passed.
  - Full lib suite: 734 passed, 1 failed (`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`, a terminal timing flake in an unrelated shell test); rerunning that single test passed. 17 ignored.
  - Manual Windows verification procedure:
    1. Run `cargo run --release -- tests/fixtures/codex.jsonl` (or use a saved recording) on Windows Terminal, split a Detail pane (`Alt+L`) and select a Round with folded ToolResult content.
    2. Press `Ctrl+F` (or rebound shortcut): confirm a one-row bar appears at the bottom of Detail, content above is not obscured, and typing edits the query.
    3. Type a term found multiple times in one section and press Enter: confirm count shows `1/N`, the bar stays open, current match has accent background, other visible matches have secondary highlight, and Detail scrolls to the actual matched text.
    4. Press Enter and Shift+Enter repeatedly through matches: confirm wrap at ends and that the bar remains open. Click `↑`/`↓`: confirm same navigation. Click inside Detail: confirm the bar stays open and typing no longer edits until `Ctrl+F`.
    5. Search text inside a long tool result / folded or hidden section and a wrapped Unicode line: confirm folded/revealed content opens temporarily, actual text is visible, global Detail settings are unchanged after closing.
    6. Toggle Detail Flow and repeat; confirm bounded Flow navigation still lands and no preceding Rounds are built.
    7. Press Esc (releases focus, bar remains), click `✕` (bar/highlights disappear), press `Ctrl+F` again on the same session: confirm previous query is restored.
    8. Switch themes in Settings: confirm highlight colours follow the palette. Copy Detail Markdown and export transcript before/during search: confirm identical output and no highlight escapes.
    9. For a live/playing session, let it grow: confirm the bar shows the stale notice, query text stays, and Enter re-searches.
- Left over:
  - Manual interactive Windows smoke procedure was documented but not performed by hand; all automated verification ran on the Windows host.
  - Markdown-rendered final answers use a sequential rendered-to-source character alignment for offsets; plain text/code/fields/commands/diffs map exactly, while heavily transformed Markdown (for example generated list markers or decoded entities) may map synthetic glyphs without a highlight offset.
  - Round header summary matches (fixed header lines outside the scrollable body) still land on the Round/section but are not rendered with in-body spans.
  - The full-suite shell timing failure was unrelated and passed on focused rerun.
  - No push or merge performed.

## Original prompt

# Q4.2c-C1 — Inline session search and match highlighting

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `2f7f187ed162770e32ee5ebd8a27e82728ad3e3a`

Follow AGENTS.md.

## Objective

Replace the modal session search popup with a persistent inline search interface integrated into Detail.

The existing search engine is satisfactory. This task concerns interaction, navigation and highlighting, not search architecture.

Use the non-modal AI panel in gev as the interaction reference.

## 1. Inline search bar

Replace the existing modal search popup with a compact search bar at the bottom of the Detail pane.

- Reserve one or two terminal rows.
- Do not overlay or obscure existing content.
- Include query input, current match/total count, clickable up/down arrows and close control.
- Keep the existing configurable Ctrl+F shortcut.
- Ctrl+F opens or focuses the search bar.
- Enter submits a new query or advances to the next match.
- Shift+Enter navigates to the previous match.
- Previous/next navigation wraps around the result list.
- Clicking Detail or navigating to a match must not close the search bar.
- Esc releases search input focus.
- Explicit close removes the search bar and highlights.

Retain the previous query when reopening search for the same session.

Do not retain the old modal popup as a second search interface.

## 2. Persistent search results

Reuse the existing search results throughout navigation.

- Do not require the query to be retyped.
- Do not rebuild documents or rerun the search merely to advance to another match.
- Preserve existing snapshot revision validation.
- Retain query text when live growth invalidates results.
- Require explicit resubmission when results become stale.
- Clearly indicate stale results.

## 3. Highlight actual matching text

Highlight matching text inside the rendered Detail content, not just the section heading or search snippet.

- Current match: prominent highlight.
- Other visible matches: secondary highlight.
- Support multiple occurrences within the same section and line.
- Preserve case-insensitive matching.
- Preserve existing syntax highlighting outside matched spans.
- Use theme-aware highlight colours.

Highlighting is transient presentation state. It must not modify the underlying Document, semantic resources, clipboard content or exported Markdown.

## 4. Exact match navigation

Use the existing result block index and match offset to locate the matching text in rendered Detail.

- Expand folded ancestors and temporarily reveal hidden sections as required.
- Scroll the actual matching text into the visible viewport.
- Support wrapped lines, multiline blocks and code blocks.
- Navigate between distinct matches within the same section.
- Support ordinary Detail and bounded Flow.
- Preserve wall selection synchronization.
- Preserve independently pinned Detail panes.

Reuse existing document-to-line rendering and layout machinery.

Add only the minimal positional mapping required for reliable navigation.

Do not introduce a second document representation or full-session rendered cache.

## 5. Performance

Previous/next navigation must reuse the existing result collection.

Highlight only the relevant rendered documents or visible content.

Do not:

- Reimport recordings.
- Rebuild the semantic projection.
- Construct preceding Round documents.
- Scan the entire session on each redraw.
- Restore the previous unbounded Flow implementation.

Preserve bounded Flow rendering.

## 6. Verification

Cover:

- Search remains open after navigating to a match.
- Query persistence.
- Previous/next navigation and wraparound.
- Multiple matches within one section.
- Current and secondary highlights.
- Exact navigation to matches inside long tool results.
- Wrapped lines and Unicode text.
- Folded and hidden sections.
- Ordinary Detail and Flow.
- Pinned Detail isolation.
- Mouse arrow controls.
- Live revision invalidation.
- Playback reveal boundaries.
- Theme changes.
- Closing search clears transient highlights without changing global settings.
- Clipboard and transcript output remain unaffected.

Provide a manual Windows verification procedure.

## Resource constraints

- All Cargo compilation uses `--jobs 1`.
- One build process at a time.
- Reuse the main target directory.
- No additional worktrees or target directories.
- Stop on allocation failures or abnormal resource pressure.

## Non-goals

- No search index or database.
- No parser or semantic changes.
- No transcript corrections.
- No harness architecture migration.
- No new dependencies.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Run formatting and focused regression tests. Commit locally.

Report exact SHA, interaction changes, positional mapping approach, tests and limitations.

## Report

## Requirements checklist

- [x] Inline non-overlaying bottom search bar with query/count/arrows/close, configurable Ctrl+F focus, Enter/Shift+Enter wrap navigation, Esc unfocus, explicit close, query retained per session
- [x] Persistent results reused across navigation, revision validation, stale retention/resubmission/indicator
- [x] Theme-aware transient in-render current/secondary highlighting without modifying Document/clipboard/export
- [x] Exact block/offset navigation with fold/reveal, wrapped/multiline/code/Unicode, ordinary Detail + bounded Flow, wall sync, pinned isolation
- [x] Performance constraints preserved (no rerun/reimport/reprojection/preceding rounds/redraw session scan; bounded Flow)
- [x] Verification coverage, manual Windows procedure, fmt/focused tests, archive, local commit
