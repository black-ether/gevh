# feat-notepad-persistence-1222-1427

## Report

- Outcome: done
- What changed: Added persistent Notepad document identity, UTF-8 note file storage, title metadata, debounced autosave, Ctrl+S, save-failure protection, external-modification conflict detection, layout tab persistence/restoration with cursor/scroll, saved-note reopening and renaming through the existing tab menu/input prompt, single-authority open-document reuse, layout-replacement flush guards, shutdown flushing, and 14 focused permanent tests in `src/app/notes_tests.rs`. Preserved existing Notepad editor behavior and legacy layout/shell/empty-pane restoration.
- Storage representation: Note text is stored verbatim as UTF-8 bytes in `~/.gev/gevh/notes/<note-id>.txt` via same-directory temporary-file rename (reusing the existing atomic preference-writer pattern). Human-readable titles live in a lightweight `<note-id>.meta` sidecar as `title=<escaped>\n`. Metadata and content are separate; note text is never serialized into `layout.conf`. `ApplicationDataPaths` now exposes `notes = <root>/notes`, and `main` configures the App with it; tests configure isolated temporary directories.
- Document identity: Each promoted empty-pane fallback or explicitly created Notepad tab gets a random/stable 32-hex `NoteId` derived from time, PID and counter hashed with the existing `sha2` dependency. Id is independent of pane, tab index, runtime TabId, title and layout. Untouched empty-pane fallbacks have no id and are never written. Reopening an already-open id reuses/focuses its existing pane/tab; duplicate note ids in a saved layout are rejected. Renaming changes only title metadata/layout config, never id or filename.
- Save lifecycle: Content-changing edits (typing, paste, delete, cut, undo/redo) update dirty state from a SHA-256 digest of exact text versus the last saved/loaded digest and schedule autosave 750 ms after the last edit. `tick()`/`next_wakeup()` drive due saves. Ctrl+S saves immediately. Dirty notes flush before tab close, pane close, built-in layout/preset replacement, restore/layout replacement and quit acceptance (plus a final flush after the event loop). Clean saved tabs close their view without rewriting or deleting files. Save failure keeps the in-memory document dirty, records a per-document error/header indication and bottom feedback, does not mark saved, and blocks destructive close/quit/layout replacement until retried or explicitly confirmed. Missing restored documents are not silently recreated as empty files, including on Ctrl+S while untouched.
- Conflict handling: Last loaded/saved file bytes SHA-256 is retained in memory as the baseline. Before overwriting, the current file digest is read; a mismatch or external deletion/creation blocks the write, sets conflict state, preserves both the external file and in-memory text, and displays `external change` in the header/feedback. Retrying succeeds if the external file returns to the baseline. No merge, watching or collaboration was added.
- Restoration behavior: Layout field 8 carries per-Notepad-tab title, cursor byte offset and scroll offset; the tab token is `notepad@<id>` with active-name `notepad`. Fields 4/6/7 legacy layouts and shell configuration restoration remain compatible. Restore loads text from `<id>.txt` independently; missing/unreadable/invalid-UTF-8 files restore as an empty missing/unreadable note without blocking other panes/resources or creating files. Shell tabs, empty panes, tab order, active tab and pane focus restore through the existing mechanism. Closing a saved tab closes only the view; the existing tab menu now has `n Notes` submenu listing saved titles for reopening; F2 or tab-menu `r` renames via the existing prompt input.
- Verification: `cargo check --jobs 1 --all-targets` passed. Focused tests all passed with `--jobs 1` and main target dir: `notes_tests` 14/14, `notepad_tests` 10/10, `layout_tests` 31/31, `close_tests` 11/11, `pane_lifecycle_tests` 8/8, `tab_strip_tests` 10/10, `shortcut_tests` 6/6, `app_data` 6/6, and focused bin layout/shutdown tests 3/3 (`shutdown_cleanup_does_not_overwrite_the_saved_shell_layout`, `legacy_layout_only_seeds_a_missing_shared_workspace`, `layout_fallback_preserves_settings_and_does_not_overwrite_new_or_legacy`). No full regression suite was run per constraint.
- Manual verification (Windows): Build with `cargo build --release --jobs 1 --bin gevh` and run `target\release\gevh.exe`. (1) Close default tabs until the empty pane shows the editable blank Notepad; paste a multiline prompt with indentation, tabs, blank lines and Unicode. Confirm tab star/header `unsaved`, wait ~1 s for autosave (star clears) and inspect `%USERPROFILE%\.gev\gevh\notes\<id>.txt` for exact bytes; confirm `layout.conf` contains `notepad@<id>` and title but no document body. (2) Press F2 (or right-click tab → `r`) and rename; confirm tab/header title changes while filename/id stays; test Ctrl+S. (3) Edit the `.txt` externally in Notepad/PowerShell, make an in-app edit and wait/Ctrl+S; confirm external-change header/feedback, external file unchanged and in-app text preserved; restore the original content externally and Ctrl+S to recover. (4) Close a saved tab with Alt+W; confirm its file remains; right-click the tab strip/menu → `n Notes` → select by title to reopen; repeat to confirm an already-open note focuses its existing tab rather than adding a copy. (5) With an unsaved note, replace layout/apply a preset and confirm it flushes and files remain; simulate save failure (point notes storage at an unwritable/blocked path or make the notes directory unwritable) and confirm close/layout replacement/quit is blocked with understandable feedback until retried or explicitly confirmed. (6) Quit with a pending edit and confirm flush; on simulated failure confirm quit requires a second explicit confirmation. (7) Delete a note `.txt`, relaunch, and confirm other resources restore and the note shows missing/unreadable without recreating an empty file. (8) On an untouched empty fallback confirm no notes directory/file is created and layout still saves `empty`.
- Limitations: Conflict resolution is intentionally minimal (no merge/reload UI; preserve both and allow retry when the baseline matches). Note list is a simple title list without search/dashboard/deletion. Metadata sidecar and layout writes are atomic per file but not cross-file transactions. No new dependencies; no agent/prompt integration or public document-access API.
- Phase time: Entry/readiness and investigation ~2m; Implementation ~10m; Focused verification and fixes ~4m; Close/report ~1m (started 2026-12-22T14:27:01+0800, completed 2026-12-22T14:42:11+0800).
- Completed: 2026-12-22T14:42:11+0800

## Task record

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-22T14:27:01+0800
- Branch: q3-terminal-recording
- Starting state: ffe7adf49229669ac0c0a006a5775d7ffa19346c
- Reference: tasks/archive/feat-notepad-editor-1222-1350.md

### Original prompt (verbatim)

# Q4-P6g.2 — Notepad document persistence and restoration

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Starting implementation: `ffe7adf49229669ac0c0a006a5775d7ffa19346c`

Reference: `tasks/archive/feat-notepad-editor-1222-1350.md`

Follow Flowork.md.

## Objective

Make Notepad documents persistent and independently accessible from their pane and tab lifecycle.

Preserve the accepted editor behavior from P6g.1.

Do not address unrelated editor usability issues in this milestone.

## 1. Persistent document identity

Assign each promoted or explicitly created Notepad document a stable persistent identity.

Document identity must not depend on:

- Pane position.
- Tab index.
- Runtime resource identity.
- Display name.
- Current layout.

Keep untouched empty-pane fallbacks transient.

Separate document content and persistent metadata from editor presentation state.

Avoid introducing a general-purpose document framework.

## 2. Storage

Store note content as ordinary UTF-8 text files under:

`~/.gev/gevh/notes/`

Use stable filenames derived from note identity.

Keep note text outside layout.conf.

Support a human-readable note title independent of the filename and identity.

Use a lightweight metadata representation consistent with existing persistence conventions.

Preserve exact logical document content, including indentation, tabs, blank lines and Unicode.

Do not introduce a database.

## 3. Saving

Implement debounced autosave, approximately 500–1000 ms after the last content-changing edit.

Support Ctrl+S for immediate save.

Flush pending saves before:

- Closing a note.
- Closing a pane containing notes.
- Replacing the layout or applying a preset.
- Normal application shutdown.

Use atomic file replacement where supported by existing infrastructure.

Track saved versus modified state accurately.

If saving fails:
- Preserve the in-memory document.
- Display an understandable failure indication.
- Do not report the document as saved.
- Prevent destructive closure or replacement without explicit user confirmation.

Undo and redo remain content-changing operations and participate in persistence.

## 4. External file changes

Saved notes will eventually be accessed by external agents.

Record sufficient information about the last successfully loaded or saved file to detect external modification before overwriting it.

Prevent silent overwrite of externally changed files.

A conflict indication and preservation of both the external file and in-memory edits are sufficient.

Do not implement automatic merging, continuous file watching or collaborative editing.

## 5. Layout restoration

Persist Notepad tab configuration through the existing layout mechanism.

Restore:

- Note identity and title.
- Tab ordering.
- Active tab.
- Pane focus.
- Cursor position.
- Scroll position, where practical.

Load note text from its independent file.

Do not serialize document text into layout.conf.

Keep existing shell configuration restoration and legacy layout compatibility.

Missing or unreadable note files must not prevent other resources from restoring.

Do not silently replace a missing document with an empty saved file.

## 6. Closing and reopening notes

Closing a successfully saved Notepad tab closes its view, not its document.
Provide a minimal way to reopen existing saved notes through the existing resource-opening interface.
Display human-readable titles to distinguish notes.
Support renaming through a lightweight existing input mechanism if available.
Do not automatically delete note files.
Prevent multiple independent editable copies of the same note from silently overwriting one another. Reuse the existing open document or otherwise enforce a single authoritative in-memory document.

## 7. Layout replacement

Resolve the P6g.1 limitation where layout or preset replacement clears in-memory documents.
Before replacing a layout, flush modified documents.
If flushing fails, preserve the documents and prevent silent data loss.
Replacing a layout may close note views but must not delete saved documents.

## 8. Verification

Add focused permanent tests covering:

- Stable document identity.
- Exact UTF-8 content round-trip.
- Debounced autosave and explicit save.
- Dirty-state transitions.
- Save failure and recovery.
- External modification conflict.
- Close and reopen.
- Title changes without identity changes.
- Multiple independent notes.
- Reopening an already-open document.
- Layout round-trip with mixed resource types.
- Missing note files.
- Layout replacement.
- Shutdown flushing.
- Untouched empty fallback creating no persistent file.
- Existing shell and empty-pane restoration behavior.

Use isolated temporary storage for tests.

Run focused Notepad, layout, persistence and lifecycle tests.

Provide manual Windows verification steps.

## Scope boundaries

Do not implement:

- Direct prompt dispatch.
- Agent discovery or integration.
- PTY injection.
- Public document-access API.
- Copy file path action.
- Note search or management dashboard.
- Permanent note deletion.
- External file synchronization.
- Markdown rendering.
- Unrelated editor improvements.

These are either deferred to P6g.3 or outside the current milestone.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies without approval.
- No PLAN.md or MAP.md access or modification.
- No full regression suite.
- No push or merge.

Target duration: 10–15 minutes.

If persistence requires a substantial redesign of the existing editor or layout architecture, report the dependency before expanding scope.

Commit locally and report exact implementation SHA, storage representation, document identity, save lifecycle, conflict handling, restoration behavior, focused test results, manual verification steps, limitations and time spent by phase.

### Requirements checklist

- [x] Stable persistent document identity independent of pane/tab/runtime resource/name/layout; untouched fallbacks transient
- [x] Separate document content/persistent metadata from editor presentation state; no general document framework
- [x] UTF-8 text files under `~/.gev/gevh/notes/`, stable filenames, lightweight metadata, title independent of filename/identity
- [x] Debounced autosave ~500–1000 ms; Ctrl+S immediate
- [x] Flush before close note, close pane, layout/preset replacement, shutdown; atomic replacement; accurate saved/modified tracking
- [x] Save failure preserves memory, shows failure indication, does not mark saved, blocks destructive close/replacement without confirmation
- [x] Undo/redo participate in persistence
- [x] External modification detection via stored file state; no silent overwrite; conflict indication preserves both
- [x] Persist Notepad tab config in layout (identity/title/order/active/focus/cursor/scroll), load text from file, no text in layout.conf
- [x] Missing/unreadable note files do not block other restoration; do not silently create empty saved file
- [x] Closing saved tab closes view only; minimal reopen through resource-opening UI; human titles; rename; no auto delete; single authoritative open document
- [x] Layout replacement flushes modified docs; failure preserves and prevents loss; may close views, never delete documents
- [x] Focused permanent tests covering all listed points with isolated temporary storage
- [x] Run focused Notepad/layout/persistence/lifecycle tests with `--jobs 1` main target, no full suite
- [x] Manual Windows verification steps
- [x] Local commit; report SHA, storage, identity, save lifecycle, conflict handling, restoration, tests, manual steps, limitations, phase time

## Log

- 2026-12-22T14:27:01+0800: Enter; initialized record.
- 2026-12-22T14:42:11+0800: Implementation, focused verification and report completed; archived and committed.
