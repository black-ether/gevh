# feat: detail-copy-export

- Agent: pi-coding-agent (DeepSeek-V4.1-Flash-1214, moyu)
- Started: 2026-12-18 01:22:07 +0800 CST
- Completed: TBD
- Starting revision: `076d54d` (Q2.1 committed, branch `q2-session-content-access`)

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

- [ ] Confirm Q2.1 committed; record starting revision
- [x] Detail Copy control and complete Markdown copy (Execution, Context, Follow/Pinned)
- [x] Detail Copy viewport/folding independence, feedback, invalid/stale rejection
- [x] Session Export control and complete chronological Execution Markdown export
- [x] Export snapshot, metadata/markers, serializer reuse, wall-mode independence
- [x] Filename sanitization, overwrite protection, path/failure feedback
- [x] Serialization only on request, no unnecessary clones, failure isolation
- [x] Focused tests for all listed cases
- [x] Verify exported Markdown against gev and Codex fixtures
- [ ] Focused tests, formatting, strict Clippy, one integration gate
- [ ] Physical testing instructions
- [ ] Commit locally only

## Log

- 2026-12-18 01:22:07 +0800 CST: Created task record; confirmed Q2.1 committed at `076d54d`.
- Detail Copy: added Detail `Copy` control, on-demand target resolution through the shared serializer, clipboard queue and concise feedback; focused tests pass.
- 2026-12-18 01:34:47 +0800 CST: Session Export implemented with Session header control, path prompt, sanitized default filename, create-new write, complete Execution serializer output and live snapshot/failure tests; focused tests, full lib suite, integration gate, fmt and strict Clippy pass.

## Report

TBD
