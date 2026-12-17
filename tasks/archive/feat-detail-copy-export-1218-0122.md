# feat: detail-copy-export

- Agent: pi-coding-agent (DeepSeek-V4.1-Flash-1214, moyu)
- Started: 2026-12-18 01:22:07 +0800 CST
- Completed: 2026-12-18 01:35:34 +0800 CST
- Starting revision: `076d54d` (Q2.1 committed, branch `q2-session-content-access`)


## Report

- Outcome: done.
- What changed:
  - Detail Copy: `src/app/detail.rs` resolves the current Detail target on demand (`DetailId::Input` -> Context occurrence, Context round dot -> Context round, Execution -> activity) through `Workspace::session_access` and the shared Q2.1 `MarkdownSerializer`. `src/ui.rs` adds a functional `Copy` control after the existing `Edit` / `Clean` / `Restore` controls; `src/app/input_mouse.rs` handles clicks; `src/app.rs` and `src/main.rs` route queued Markdown through the existing crossterm clipboard emit. Feedback appears in the bottom bar; unavailable, demo, removed and stale targets are rejected and clear any older queued copy. Global Ctrl+C and terminal/rendered selection copy paths are unchanged.
  - Session Export: `src/app/export.rs` adds the Session-header `Export` control path prompt with a sanitized default filename derived from title/native/workspace identity, uses `create_new` so existing files are never overwritten, and reports the actual absolute saved path or failure reason in the prompt and bottom feedback. `src/ui.rs` draws the Session header control and export prompt/saved confirmation; `src/app/input_key.rs` and `src/app/input_mouse.rs` wire the modal path input. Export calls only `Workspace::session_access(session).markdown_execution()` from the shared serializer, including all activities regardless of wall mode or viewport, and borrows the coherent installed snapshot for live sessions.
  - Focused tests added in `src/app/content_access_tests.rs` for Execution/Context Copy, Pin versus Follow resolution, full content beyond viewport/scroll/metadata folding, invalid/removed targets, export under Context/narrow presentation, live snapshot export, sanitization/overwrite, write failure isolation, fixture verification and unchanged Ctrl+C/copy behavior.
- How: No serialization occurs in rendering, navigation, live ingestion or target-availability checks. Both controls resolve through workspace identity and borrow existing session snapshots; only the requested Markdown output is allocated. Export failures touch only prompt/feedback state and leave the session, live binding and workspace untouched.
- Verification:
  - Starting revision confirmed: `076d54d` (Q2.1 committed). Feature commits: `aac8110` (Detail Markdown copy), `c5527f5` (Session Markdown export); closing commit archives this task record.
  - `cargo test --lib app::content_access_tests` (15 passed) covers all focused requirements.
  - `cargo test --lib` (477 passed, 12 ignored), `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --test duration_terminal` (1 passed), `git diff --check`.
  - Exported Markdown verified byte-for-byte against `Workspace::session_access(...).markdown_execution()` for `tests/fixtures/gev/need/events.jsonl`, `tests/fixtures/codex.jsonl` and `tests/fixtures/broken.jsonl`, including content, metadata and unavailable-content markers.
  - Performance: no measurable blocking observed for the 169-activity Codex fixture in the focused suite (all export tests together under 1 s debug); serialization remains synchronous on request with no full-session clone, so no additional mechanism was added.
- Left over: none. Decisions: Export reuses the existing path-prompt convention instead of a native file dialog; the prompt pre-fills the sanitized filename in the current directory, Enter saves and Esc cancels, success remains visible until Enter/Esc/click, and failures stay editable. Copy feedback is a transient bottom-bar message cleared on the next key/click.
- Physical testing instructions:
  1. Run `cargo run -- --session gev tests/fixtures/gev/need/events.jsonl` (or `--session codex tests/fixtures/codex.jsonl`) in a terminal supporting OSC 52 clipboard (Windows Terminal, kitty, iTerm2 or WezTerm).
  2. Detail Copy (Execution): press `Ctrl+D` for Detail, select an activity, click `Copy` after `Edit` / `Clean` / `Restore`. Expect bottom feedback `Copied Markdown`; paste and verify complete `- Activity ID:` metadata and body, including content scrolled out of view or after toggling `Metadata` with Enter.
  3. Detail Copy (Context): on Session use the `Execution / Context` control to switch to Context; click a round dot and `Copy` -> paste starts with `# Round 01`; click an input occurrence and `Copy` -> paste starts with `Round 01 · Input ...` and includes its occurrence content. Click the pin glyph (or press `p`) on a round, change the selection, and `Copy` to confirm the pinned target; unpin and confirm Follow tracks the new selection. With no selection or on the demo session, `Copy` reports `Copy unavailable`.
  4. Export: focus Session and click `Export` in the panel header next to the size control. The prompt pre-fills a sanitized `.md` name; press Enter to save in the current directory or edit to an absolute path. Expect the modal `Saved session export to:` with the actual absolute path and bottom `Exported to ...`; press Enter/Esc to close. Open the UTF-8 file and verify every activity (`## Activity 1` through the last) appears even if Session is in Context mode, resized, or scrolled.
  5. Overwrite/failure: export again to the same path -> red prompt error ending `already exists.` with the file unchanged. Export to `no-such-dir/out.md` -> `Cannot create ...` with the session still usable and no file written; Esc cancels.
  6. Live: run `cargo run -- --watch-codex` with an active Codex rollout being appended, click `Export` while it is live, and verify the saved Markdown matches the current coherent observed snapshot while monitoring continues afterward.
  7. Clipboard regression: open a shell with `Ctrl+R`, drag-select terminal text and release -> copies as before; `Ctrl+C` with a selection copies it, and `Ctrl+C` without a selection still opens the quit confirmation. Detail `Copy` does not change either behavior.

## Original prompt

# Q2.2 — Detail Copy and Session Markdown Export

Repository: gevh

Branch: `q2-session-content-access`

Continue from the completed Q2.1 implementation. Confirm it is committed and record the starting revision.
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-session-content-access-1218-0035.md" (LINE1-18, don't read the whole file)

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Context

Q2.1 introduced borrowed structured session resource access and shared Markdown serialization.

Relevant implementation:

- `src/session/access.rs`
- `src/session/markdown.rs`
- `src/session/model.rs`
- `src/app/workspace.rs`
- `src/session/content_tests.rs`
- `src/app/content_access_tests.rs`

Existing interfaces include:

- `Workspace::session_access(SessionId)`
- `Session::access()`
- `SessionAccess::markdown_activity()`
- `SessionAccess::markdown_execution()`
- Context round and occurrence access
- `MarkdownSerializer`

Reuse these interfaces. Do not implement a second serializer.

## 1. Detail Copy

Add a functional `Copy` control to the Detail panel using the existing visual style and control conventions.

Copy the complete selected resource as clean Markdown through the Q2.1 serializer.

Requirements:

- Execution Detail copies the selected activity.
- Context Detail copies the selected occurrence or round according to the actual Detail target.
- Follow and Pinned Detail resolve their own current targets.
- Copy is independent of viewport size, scrolling and presentation folding.
- Preserve existing clipboard mechanisms and terminal selection behavior.
- Do not change global Ctrl+C semantics.
- Provide concise success or failure feedback.
- Disable or safely reject Copy when no valid resource is selected.
- Never copy stale content from a previously selected resource.

Preserve existing Detail controls.

## 2. Session Export

Add an `Export` control to the Session panel using the existing visual conventions.

Export the complete chronological Execution session as a UTF-8 Markdown file.

Requirements:

- Include every recorded activity, not merely visible or currently filtered bricks.
- Resolve the session through its workspace identity.
- Export a coherent snapshot for live sessions.
- Preserve original content, meaningful metadata and unavailable-content markers.
- Use the shared Q2.1 Markdown serializer.
- Export the Execution representation regardless of the current wall mode.
- Do not include the repeated full Context projection in this initial export.

Inspect existing file-save and path-input conventions before choosing the destination interaction.

Use a sensible filename derived from session identity or title. Sanitize filenames for supported platforms.

Never silently overwrite an existing file.

Provide clear feedback containing the actual saved path or failure reason.

Do not introduce a native file-dialog dependency solely for this feature.

## 3. Performance and ownership

Serialization must occur only when Copy or Export is requested.

Do not serialize during rendering, navigation or live ingestion.

Avoid unnecessary full-session clones.

Do not allow export failures to affect the underlying session, live reader or workspace.

If large exports introduce measurable UI blocking, report the observed behavior and implement only the smallest justified solution.

## 4. Verification

Add focused tests covering:

- Execution Detail Copy.
- Context Detail Copy.
- Pinned versus Follow target resolution.
- Complete content beyond the visible viewport.
- Invalid or removed targets.
- Export completeness under presentation filtering.
- Live snapshot export.
- Filename sanitization and overwrite protection.
- File-write failure handling.
- Existing terminal clipboard behavior remaining unchanged.

Verify exported Markdown against existing gev and Codex fixtures.

Run focused tests, formatting, strict Clippy and one relevant integration gate.

Provide exact physical testing instructions for the maintainer.

## Constraints

No new semantic model, duplicate serialization implementation or agent tools.

No Pi integration, terminal recording or command classification.

No unrelated UI redesign.

No MAP.md, PLAN.md or other permanent documentation changes.

Update only the task record.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Confirm Q2.1 committed; record starting revision
- [x] Detail Copy control and complete Markdown copy (Execution, Context, Follow/Pinned)
- [x] Detail Copy viewport/folding independence, feedback, invalid/stale rejection
- [x] Session Export control and complete chronological Execution Markdown export
- [x] Export snapshot, metadata/markers, serializer reuse, wall-mode independence
- [x] Filename sanitization, overwrite protection, path/failure feedback
- [x] Serialization only on request, no unnecessary clones, failure isolation
- [x] Focused tests for all listed cases
- [x] Verify exported Markdown against gev and Codex fixtures
- [x] Focused tests, formatting, strict Clippy, one integration gate
- [x] Physical testing instructions
- [x] Commit locally only

## Log

- 2026-12-18 01:22:07 +0800 CST: Created task record; confirmed Q2.1 committed at `076d54d`.
- Detail Copy: added Detail `Copy` control, on-demand target resolution through the shared serializer, clipboard queue and concise feedback; focused tests pass.
- 2026-12-18 01:34:47 +0800 CST: Session Export implemented with Session header control, path prompt, sanitized default filename, create-new write, complete Execution serializer output and live snapshot/failure tests; focused tests, full lib suite, integration gate, fmt and strict Clippy pass.
