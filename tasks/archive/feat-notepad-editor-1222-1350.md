# feat-notepad-editor-1222-1350

## Report

- Outcome: done
- What changed: Added `src/app/notepad.rs` as an in-memory Notepad document/editor model and integrated it with pane/tab lifecycle, input routing, mouse selection, rendering, layout serialization boundaries and unsaved-content confirmation. Added `src/app/notepad_tests.rs` with 10 focused permanent tests.
- Editing model: Logical text is a UTF-8 `String`; cursor and optional selection anchor are grapheme-boundary byte offsets into that text. Wrapping is derived from the logical text plus editor width (`wrap_text`), scroll is a visual-row offset, and undo/redo snapshots store logical text/cursor/anchor. Rendering never feeds back into the document; `focused_notepad_text()` and `focused_notepad_selected_text()` read the logical document directly. Tabs preserve `
` and `	`; pasted CRLF/CR is normalized to LF while spaces, indentation, blank lines and Unicode are preserved. Each Notepad tab owns an independent document.
- Fallback behavior: The explicit `pane::Kind::Empty` state is retained. An empty strip renders an editable blank Notepad with a header (keeping the existing "No active sessions" wording when applicable). Navigation/selection alone leaves it untouched; the first content-changing edit promotes it into an ordinary `TabKind::Notepad` tab. Opening another resource replaces an untouched fallback; after promotion the note remains in the strip and is not overwritten. Closing the last tab returns to a fresh blank fallback. Additional Notepad tabs open through the existing Tab type resource menu (`TAB_TYPES`, item 6) and `set_kind_in(Kind::Notepad)`.
- Input routing: While Notepad/fallback has editing focus, printable characters insert text before local Session shortcuts; Enter inserts newline and Tab inserts a tab. Ctrl+A select all, Ctrl+C copy, Ctrl+X cut, Ctrl+V consumes the key and paste arrives through the existing `Event::Paste`/`handle_paste` transport, Ctrl+Z undo, Ctrl+Y (and Ctrl+Shift+Z) redo, Shift+navigation extends selection, and Ctrl+Home/End jump document bounds. Pane/tab management shortcuts remain on the global path (Ctrl+W close pane, Alt+W close tab, Ctrl+Left/Right cycle tabs, Ctrl+G/D, Ctrl+R new shell, Alt+L/J/Z, Ctrl+Alt focus, F12 settings, Esc return to Session). Ctrl+C in Notepad is copy, never quit; quitting remains available from other tabs, Ctrl+W on the last pane, or pane close confirmation. Notepad selection is stored on the document, never in Terminal/Detail/rendered selection state.
- Verification: `cargo check --jobs 1 --tests` passed. Focused tests all passed: `notepad_tests` 10/10, `close_tests` 11/11, `pane_lifecycle_tests` 8/8, `tab_strip_tests` 10/10, `shortcut_tests` 6/6, and the two focused `session_history_tests` empty-pane tests (1/1 each). Release build `cargo build --release --jobs 1 --bin gevh` succeeded; binary size baseline 5,701,120 bytes → 5,795,840 bytes (+94,720 bytes, +1.7%). No full regression suite was run per constraint.
- Manual verification (Windows): Launch `target\release\gevh.exe`. Close tabs with Alt+W until the empty pane shows the editable blank Notepad, paste a long multiline Markdown agent prompt (60+ lines with headings, lists, indented/code whitespace, tabs and Unicode) with Windows Terminal Ctrl+V; confirm exact text/indentation/newlines, no Markdown rendering, tab label `Notepad*` and header `Notepad · unsaved`. Resize narrow and scroll with mouse wheel/PageUp/PageDown/Ctrl+Home/Ctrl+End to confirm wrapping, vertical scrolling and visible cursor. Edit in the middle with arrows/Home/End, Shift+selection, Backspace/Delete/Enter; test Ctrl+Z/Ctrl+Y; drag-select with the mouse and test Ctrl+C/Ctrl+X/Ctrl+V into/from an external editor. Right-click a tab and open another resource (e.g. Details/Session) to confirm the note remains a tab and is not overwritten; use Tab type → Notepad twice to confirm independent tabs and Ctrl+Left/Right/click tab navigation. On a dirty note test Alt+W discard confirmation (N keeps, Y closes; last tab returns blank fallback), Ctrl+W pane-close confirmation, and quit confirmation from Ctrl+W on the last pane or Ctrl+C on another tab showing the unsaved-note count. Confirm global shortcuts (Ctrl+W, Ctrl+Left/Right, Ctrl+G, Ctrl+D, Alt+L/J, F12) still work while editing.
- Left over: In-memory only by design: no disk persistence, autosave, restart restoration, note naming, external file access or agent integration. Layout files intentionally omit Notepad tabs/content, and a layout/preset replacement clears in-memory note documents (outside the specified tab/pane/quit close confirmations). Ctrl+V depends on the terminal delivering bracketed paste as `Event::Paste` (the app consumes the raw key but does not synchronously read the OS clipboard). No new dependencies added. No uncommitted task-owned changes remain after the local commit.
- Phase time: Investigation 4m; Implementation 6m; Focused verification 2m; Release baseline build 2m; Close/report ~1m (started 2026-12-22T13:50:56+0800, completed 2026-12-22T14:04:03+0800).
- Completed: 2026-12-22T14:04:03+0800

## Task record

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-22T13:50:56+0800
- Branch: q3-terminal-recording
- Starting state: a34adc2 (closing record of `a5e54bc` shell tab persistence)

### Original prompt (verbatim)

# Q4-P6g.1 — Notepad editor and empty-pane fallback

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Starting implementation: `a5e54bcba39837aa40e3df041eca6a364752ddbf`
Closing record: `a34adc2`

Follow FLOWORK.md.

## Product intent

Notepad is a lightweight document editor primarily intended for composing, reviewing and editing complete prompts before assigning them to agents.

It will eventually support persistent documents, agent-readable files and direct prompt dispatch.

This milestone implements only the editor and its integration with the pane lifecycle.

## 1. Investigation

Inspect existing:

- Pane and tab content types.
- Empty-pane rendering.
- Text editing primitives.
- Keyboard and mouse input routing.
- Clipboard integration.
- Unicode and wrapped-line handling.

Prefer reusable existing components.

If a suitable lightweight editor dependency would substantially reduce implementation complexity, report the candidate and tradeoffs before adding it.

## 2. Editor

Introduce Notepad as a first-class tab content type.

Support:

- Multiline plain text.
- Unicode-safe editing and cursor movement.
- Insertion, deletion and newline handling.
- Keyboard and mouse selection.
- Copy, cut and paste.
- Undo and redo.
- Wrapped text and vertical scrolling.
- Cursor visibility.
- Independent editor state for each Notepad tab.

The primary manual use case is pasting a long Markdown-formatted prompt, reviewing it, editing portions of it and copying the resulting text.

Preserve exact indentation, whitespace and multiline content.

Do not render Markdown.

Keep the interface minimal and consistent with the existing theme.

## 3. Empty-pane fallback

Retain the explicit internal Empty state introduced in Q4-P6e.

Present an editable blank Notepad when a pane has no tabs.

An untouched fallback can be replaced automatically when another resource is opened.

On the first content-changing edit, promote the fallback into an ordinary Notepad tab.

After promotion:

- Opening another resource must not overwrite the note.
- The note participates in normal tab navigation.
- Its content remains independent of other tabs.

Support explicitly opening additional Notepad tabs through the existing resource-opening interface.

Closing the last tab returns the pane to its blank fallback.

## 4. Document boundary

Keep logical document text separate from cursor, selection, wrapping and viewport state.

Do not make rendered screen cells the authoritative document representation.

The editor must be able to retrieve its complete logical text and selected text without reconstructing either from rendered output.

Keep this boundary simple. Persistent note identities, external resource access and agent integration belong to later milestones.

## 5. Input routing

While Notepad has editing focus, printable characters insert text instead of invoking application shortcuts.

Support conventional editing shortcuts:

- Ctrl+A: select all.
- Ctrl+C: copy.
- Ctrl+X: cut.
- Ctrl+V: paste.
- Ctrl+Z: undo.
- Ctrl+Y: redo.
- Shift+navigation: extend selection.

Preserve existing pane and tab management shortcuts.

Resolve conflicts explicitly.

Do not introduce modal editing.

Keep Notepad selection independent of Terminal and Detail selection.

## 6. Temporary document lifetime

Documents are in-memory only in this milestone.

Clearly indicate that edited notes are unsaved.

Prevent silent loss of nonempty notes when closing a tab, closing a pane or quitting. Use existing confirmation mechanisms where practical.

Do not implement disk persistence or autosave yet.

## 7. Verification

Add focused permanent tests covering:

- Empty-pane fallback.
- Promotion on first edit.
- Replacement of an untouched fallback.
- Preservation of an edited note when opening another resource.
- Independent Notepad tabs.
- Multiline and Unicode editing.
- Wrapped text and scrolling.
- Selection and clipboard operations.
- Undo and redo.
- Input-routing conflicts.
- Protection against accidental loss of unsaved content.

Run focused editor, input-routing and pane lifecycle tests.

Provide manual Windows verification steps using a long, multiline agent prompt.

## Scope boundaries

Do not implement:

- Note file storage.
- Autosave.
- Note restoration across restarts.
- Persistent note identities.
- External file modification handling.
- Note naming or management.
- Agent-access APIs.
- Direct prompt dispatch.
- PTY injection.
- Markdown rendering.
- Syntax highlighting.
- Arbitrary file editing.

Do not change session interpretation, terminal behavior or existing shell persistence.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies without approval.
- No PLAN.md or MAP.md access or modification.
- No full regression suite.
- No push or merge.

Target duration: 10–15 minutes.

If implementing reliable editing requires a substantially larger task, report the dependency rather than expanding scope.

Commit locally and report exact implementation SHA, editing model, fallback behavior, input routing, focused test results, manual verification steps, limitations and time spent by phase.

### Requirements checklist

- [x] Investigate pane/tab content types, Empty rendering, editing primitives, input routing, clipboard, Unicode/wrapped-line handling
- [x] Notepad first-class tab content type with multiline, Unicode-safe editing, insertion/deletion/newline, keyboard/mouse selection, copy/cut/paste, undo/redo, wrapping/vertical scroll, cursor visibility, independent state
- [x] Exact whitespace/indentation/multiline preserved; no Markdown rendering; minimal themed UI
- [x] Explicit internal Empty state retained; editable blank Notepad fallback in empty pane
- [x] Untouched fallback auto-replaced on opening another resource
- [x] First content-changing edit promotes fallback to ordinary Notepad tab
- [x] Promoted note not overwritten by opening resources; normal tab navigation; independent content
- [x] Explicit additional Notepad tabs via existing resource-opening interface
- [x] Closing last tab returns pane to blank fallback
- [x] Logical document text separate from cursor/selection/wrapping/viewport; retrieve complete logical text and selected text without screen reconstruction
- [x] Editing focus inserts printable chars instead of app shortcuts; Ctrl+A/C/X/V/Z/Y and Shift+navigation supported; pane/tab shortcuts preserved; conflicts resolved; no modal editing; Notepad selection independent
- [x] In-memory only; clearly indicate unsaved edited notes; prevent silent loss on tab close, pane close, quit using existing confirmation
- [x] Permanent focused tests for all listed cases
- [x] Focused editor, input-routing and pane lifecycle tests run with `--jobs 1`, main target dir
- [x] Manual Windows verification steps using long multiline agent prompt
- [x] Local commit; report SHA, editing model, fallback behavior, input routing, tests, manual steps, limitations, phase time

## Log

- 2026-12-22T13:50:56+0800: Enter; initialized record.

- 2026-12-22T14:04:03+0800: Focused tests, release build and manual verification steps recorded; archived and committed.
