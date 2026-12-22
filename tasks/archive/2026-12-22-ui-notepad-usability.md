# Q4-P6g-C1 — Notepad editor usability

## Report

- Outcome: done.
- What changed:
  - Added logical line-number gutter (wrapped continuations unnumbered, width follows document line count, content/hit alignment preserved) with a persistent global `notepad.line_numbers` setting (default on) and compact Notepad settings popup.
  - Added cached wrapped layout per width/text revision, vertical scrollbar with thumb dragging/track clicks, wrapped extent, selection/cursor preservation, and cursor-follow on navigation.
  - Added conventional Ctrl+Backspace word deletion (Unicode grapheme/word boundaries, whitespace/punctuation), Ctrl+Home/End document navigation with Shift selection, and configurable `Start of document`/`End of document` shortcuts.
  - Added per-note Notepad search reusing Detail's matching, search-bar rendering, navigation wrapping, highlighting styles, and scrollbar rendering: Ctrl+F, Enter/Shift+Enter, mouse prev/next/close, Esc editor focus return, live edit/undo/redo match refresh, wrapped match reveal, and independent state per note.
- How: carried search state in `NotepadDoc`; cached layout on `NotepadDoc`; reused `case_insensitive_matches`, `step_match_index`, shared `draw_search_bar`, `SearchBarHits`, `search_highlight_styles`, `Scrollbar`/`draw_scrollbar`, and existing shortcuts/appearance configuration. Detail resource traversal and Flow positioning were left unchanged.
- Verification:
  - `cargo test --jobs 1 app::notepad`: 24 passed (includes new 9 Notepad usability regressions, existing Notepad and terminal paste tests).
  - `cargo test --jobs 1 app::notes_tests`: 14 passed.
  - `cargo test --jobs 1 app::search_tests`: 11 passed (existing Detail search regressions).
  - `cargo test --jobs 1 app::detail_settings_tests`: 14 passed.
  - `cargo test --jobs 1 app::shortcut_tests`: 6 passed.
  - `cargo test --jobs 1 notepad_settings`: 1 passed.
  - `cargo test --jobs 1 preference_fallback_tests`: 4 passed.
  - `cargo check --all-targets --jobs 1`: passed.
  - `cargo clippy --all-targets --jobs 1 -- -D warnings` and `cargo fmt -- --check` still report repository-wide pre-existing issues outside this change; no new clippy warning from the new code remained after fixing the one introduced warning, and new files were rustfmt-formatted.
- Left over: no full regression suite, release build, or real Windows terminal session was run in this job; manual Windows steps are listed below. Pre-existing owner edit `docs/Flowork.md` remains uncommitted and is not part of this commit.

Agent: codex

Started: 2026-12-22 17:43:24 +0800

Branch: `q3-terminal-recording`
Starting implementation: `c7a8cfcff6a5762d62583287448d52ae6c7a378a` or its current descendant.

## Original prompt

# Q4-P6g-C1 — Notepad editor usability

Branch: `q3-terminal-recording`
Starting implementation: `c7a8cfcff6a5762d62583287448d52ae6c7a378a` or its current descendant.

Follow Flowork.md

## Objective

Improve Notepad's usability as a prompt composition and general text-editing panel. Preserve existing document persistence, terminal paste and clipboard behavior.

## 1. Line numbers

- Add a line-number gutter.
- Display logical document line numbers, not wrapped visual row numbers.
- Wrapped continuation rows do not receive additional line numbers.
- Size the gutter according to the document's line count.
- Keep cursor positioning, selection, mouse hit testing and horizontal content alignment correct.
- Add a persistent line-number visibility setting, enabled by default.

## 2. Scrollbar

Add a vertical scrollbar consistent with existing gevh panel styling.

- Reflect the current viewport position and document extent.
- Support mouse dragging and track interaction.
- Account for wrapped visual rows.
- Preserve selection and cursor position during viewport scrolling.
- Keep the cursor visible when editing or navigating.
- Avoid unnecessary full-document layout work on every redraw.

## 3. Editor navigation

Implement or verify existing behavior:

- Ctrl+Backspace: delete the preceding word using conventional text-editor word-boundary semantics.
- Ctrl+Home: move to the beginning of the document.
- Ctrl+End: move to the end of the document.
- Shift-modified navigation extends selection where applicable.
- Word deletion respects Unicode boundaries and undo/redo.

Make document-start and document-end key bindings configurable through the existing shortcut configuration mechanism where available.

Inspect existing implementations before adding new handlers. Do not duplicate working behavior or introduce a separate keybinding framework.

## 4. Search

Add Notepad search with the same interaction model as existing Detail search.
- Ctrl+F opens and focuses the persistent search bar.
- Case-insensitive literal matching.
- Display current match and total match count.
- Enter advances to the next match.
- Shift+Enter moves to the previous match.
- Mouse controls for previous, next and close.
- Esc returns focus to the editor without unnecessarily discarding the query.
- Highlight current and secondary matches in the actual document.
- Scroll the current match into view.
- Keep search state independent between notes.
- Recalculate or invalidate matches correctly after document edits, undo and redo.
- Search the current in-memory document, including unsaved changes.

Search navigation must not modify document text or create undo entries.

Inspect the existing Detail search implementation. Reuse generic matching, search-bar rendering, navigation and highlighting components where practical.
Extract small shared components if necessary, but keep Detail-specific resource traversal, Flow positioning and section revelation separate.
Do not introduce a parallel search subsystem or broadly refactor Detail search.

## 5. Settings

Add a compact Notepad settings control consistent with the Detail settings control.
Persist applicable editor preferences using existing configuration mechanisms.
Do not store global editor preferences separately in each note.

## Verification

Add focused regression tests for:

- Logical line numbering with wrapping and resizing.
- Line-number visibility persistence.
- Scrollbar position and navigation.
- Ctrl+Backspace with whitespace, punctuation and Unicode.
- Document-start/end navigation and selection.
- Undo/redo after word deletion.
- Search matching, navigation and wrapping.
- Match highlighting and viewport positioning.
- Search correctness after document edits.
- Independent search state between notes.
- Existing Detail search behavior if shared components are modified.
- Existing Notepad persistence and terminal paste behavior.

Provide manual Windows verification steps.

## Scope boundaries

- No harness detection or automatic submission.
- No workspace content-access API.
- No syntax highlighting or language-server integration.
- No search-and-replace feature.
- No broad editor, search or terminal architecture rewrite.
- No unrelated documentation changes.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies.
- No full regression suite.
- No push or merge.

If an improvement requires a substantial architectural change, report the finding rather than expanding scope unnecessarily.

Commit locally and report the implementation SHA, changes, reused components, verification results and remaining limitations.

## Requirements checklist

- [x] Line-number gutter (logical lines, wrapping, sizing, hit testing, persistent visibility)
- [x] Vertical scrollbar (position/extent, drag/track, wrapping, cursor visibility, cached layout)
- [x] Editor navigation (Ctrl+Backspace, Ctrl+Home/End, shift selection, configurable shortcuts)
- [x] Notepad search reusing Detail search components
- [x] Notepad settings consistent with Detail settings
- [x] Focused regression tests and manual Windows verification steps
- [x] Local commit and report

## Verification evidence

New focused regression tests live in `src/app/notepad_usability_tests.rs`:

- `logical_line_numbers_follow_wrapping_sizing_and_content_alignment`
- `line_number_visibility_setting_is_persistent_and_global`
- `scrollbar_tracks_wrapped_extent_and_preserves_cursor_and_selection`
- `ctrl_backspace_deletes_words_with_whitespace_punctuation_and_unicode`
- `document_start_end_navigation_selection_and_configurable_shortcuts`
- `search_matches_navigates_wraps_highlights_and_uses_mouse_controls`
- `search_tracks_edits_undo_redo_without_adding_undo_entries`
- `search_state_is_independent_between_notes`
- `detail_search_shared_bar_still_renders_and_navigates`

Additional focused runs covered existing Notepad persistence (`app::notepad_tests`, `app::notes_tests`), terminal paste (`app::notepad_paste_tests`), Detail search (`app::search_tests`), Detail settings, shortcuts and preference fallback. Existing data was not modified by search navigation; search matches refresh after edits, undo and redo.

## Manual Windows verification

1. Build/run locally with `cargo build --jobs 1` and launch `target\debug\gevh.exe` (or `cargo run --jobs 1`).
2. Open a Notepad tab or paste text into an empty pane. Enter at least 10 lines including one long wrapped line; verify logical line numbers, blank numbering on wrapped continuation rows, greedy gutter width change at line 10, and correct alignment while clicking/dragging selections across wrapped rows. Resize the terminal narrower/wider.
3. Add enough long lines to overflow the pane. Verify the vertical scrollbar appears, drag its thumb, click the track above/below the thumb, and use the mouse wheel. Confirm selection/cursor stay put during viewport scrolling and Ctrl+Home/Ctrl+End keep the cursor visible.
4. Click the Notepad header gear and toggle Line numbers off/on. Close and relaunch; verify `appearance.conf` under the gevh platform config directory persists `notepad.line_numbers=false`/`true`, and verify layout/note files do not store this global preference.
5. In Notepad test Ctrl+Backspace on `alpha beta   `, `alpha,beta`, `alpha...`, and `café 世界😀`; verify expected word deletion and Ctrl+Z/Ctrl+Y undo/redo. Verify Ctrl+Home/Ctrl+End and Shift+Ctrl+Home/End selection; optionally change `Ctrl+Home = Alt+Home`/`Ctrl+End = Alt+End` in shortcut settings or `shortcuts.conf` and verify the new chords navigate document start/end.
6. Press Ctrl+F, search mixed-case and Unicode text including a match near the bottom of a wrapped line. Verify match count (`1/N`), current/secondary highlighting, Enter/Shift+Enter, mouse arrows and close, Esc returning to the editor while retaining the query, and scrolling to the current match. Edit, undo, and redo while searching; verify counts/highlights refresh. Repeat in a second Notepad tab and verify each note keeps independent query/selection state.
7. Use the Notepad Paste destination selector and Paste button to send multiline text to a bracketed-paste-enabled terminal; verify exact delivery and that saving/autosaving/reopening the note still preserves content. Check the Detail pane's Ctrl+F search bar and arrows still behave as before.

Completed: 2026-12-22 18:01:13 +0800
