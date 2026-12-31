Agent: pi
Start time: 2026-12-31 16:26 +0800
End time: 2026-12-31 16:42 +0800

- Outcome: Detail thinking and narration prose now reflow soft line breaks within paragraphs and wrap through the existing pane-width layout, while blank-line breaks, code fences, headings, lists, indented blocks, and tool/command/code/diff/user blocks keep their structure. Reflowed lines carry exact source maps for search and selection; focused unit and search/selection integration coverage added.

## Requirements checklist

- [x] Reflow Detail thinking/narration prose paragraphs: join soft line breaks within paragraphs and wrap to pane width
- [x] Preserve blank-line paragraph breaks, code fences, lists, headings, and tool/command blocks unchanged
- [x] Keep line maps/search/selection correct over reflowed text
- [x] Update assertions where rendering changes (none required; existing assertions remained valid)
- [x] Add focused coverage for prose reflow vs preserved blocks
- [x] Clippy clean on touched files
- [x] Task record written
- [x] Push when done

## What changed

- Added `reflow_prose_lines` and paragraph joining in `src/execution.rs`. Consecutive prose physical lines join into one logical paragraph line with a single space; the inserted space maps to the preceding source newline offset, and all characters retain exact source character offsets.
- Blank lines, fenced code blocks, ATX headings, list lines, indented continuation/code lines, blockquotes, tables, and horizontal rules remain standalone with their original line breaks.
- Applied reflow to Thinking text blocks and narration message roles that do not use the Markdown renderer (notably Commentary). FinalAnswer/Assistant keep the existing Markdown renderer; user/instruction text, commands, code blocks, diffs, metadata, fields, and tool results keep their existing rendering.
- No existing assertions required updates. Added focused tests in `src/execution.rs` for prose reflow vs preserved blocks and maps, narration vs user messages, plus an app-level search/selection test in `src/app/search_tests.rs` covering ordinary and Flow Detail.

## How

- Added line classifiers and `ProseLine` accumulation in `src/execution.rs`; paragraphs flush to joined lines with trimmed boundary whitespace and a separator mapped to the source newline.
- Added `Body::prose_with_base_styled` and routed Thinking `BlockKind::Text` and narration plain-message parts through it, preserving existing style handling and reveal glyph insertion.
- Kept `LineMap` source offsets absolute so `locate_match`, `apply_line_highlights`, wrapped-row layout, search navigation, and document-anchored selection operate over the joined logical lines without changing the document/search block model.

## Verification

- Before implementation, the new reflow tests failed on the unmodified renderer, showing separate source lines for thinking and narration prose.
- Focused tests passed: `execution::tests::prose_reflow_joins_soft_breaks_and_preserves_structure_and_maps`, `execution::tests::narration_prose_reflows_while_other_messages_keep_source_lines`, `app::search_tests::search_and_selection_follow_reflowed_thinking_prose`.
- `cargo test --all-targets` passed: library 1311 passed, 27 ignored; main 13 passed; integration `duration_terminal` 1, `session_discovery` 8, `transcript_bundle` 20, `windows_console_input` 1 passed.
- An intermediate full library run had one unrelated flaky terminal test (`app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone`) fail; it passed individually and on the final all-targets run.
- `cargo clippy --lib --tests --message-format=short` filtered to touched files: no warnings. Existing repository-wide clippy/fmt differences outside touched regions remain untouched.
- `git diff --check`: clean.

## Left over

- Pre-existing untracked `bash.exe.stackdump` left untouched.
- Pre-existing formatting differences elsewhere in the repository left untouched; touched files have no clippy warnings.

## Original prompt
