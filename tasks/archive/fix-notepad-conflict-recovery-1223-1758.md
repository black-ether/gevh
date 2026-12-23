# Q4-P7b-C3 — Notepad conflict recovery

## Report

- Outcome: Done. B4 conflict recovery, unavailable-file states and destructive-action guards are corrected; implementation awaits independent evaluation.
- Confirmed root causes:
  - `save_note_tab` treated any disk/baseline mismatch as a permanent conflict: it set `conflict = true`, cleared the autosave timer and returned an error, while the only code clearing conflict was a successful save behind the same check. There was no reload, overwrite or save-as path.
  - `load_note` collapsed existing unreadable and invalid-UTF-8 files into `missing = true` with `disk_digest = None`. Editing that empty replacement made the next save compare `Some(disk_digest)` against `None` and report a misleading external-change conflict.
- Document-state distinctions:
  - Added `NoteAvailability` (`Loaded`, `New`, `Missing`, `Unreadable(error)`, `InvalidUtf8`) and `NoteConflictKind` (`None`, `Modified`, `Deleted`), plus disk probes (`NoteDiskContent`: missing, valid text + digest, invalid UTF-8 + digest, unreadable error) and typed save errors (`Conflict`, `Unavailable`, `Io`).
  - Existing unreadable/invalid files keep `missing = false`, are non-editable, render an unavailable-document message and header, and never enter the external-change path. Ordinary I/O failures set `save_error` without setting conflict. Genuine missing files remain distinct from new documents and from externally deleted open documents.
- Conflict-resolution behavior:
  - Explicit save conflict opens a modal with Save as new note, Overwrite, Reload and Cancel, defaulting to Cancel; Esc cancels without side effects. The modal reuses the existing modal/hit-rectangle pattern and supports keyboard and mouse.
  - Save as new note allocates a fresh `NoteId`, writes metadata/content under a `(copy)` title, preserves the original file/identity, and switches the tab only after successful persistence while retaining text, cursor, selection and history. Both notes are independently reopenable; failure preserves original identity, text and dirty state.
  - Overwrite requires a separate destructive confirmation, revalidates the observed disk state both when opening and applying confirmation, renews the decision if the file changed again, uses the existing atomic write, and updates baseline only after success.
  - Reload requires confirmation, re-reads and validates current disk content before replacing the editor, refuses missing/unreadable/invalid content, and resets undo/redo, selection, scroll and search state on success.
  - External deletion offers Save as new note, confirmed Recreate (Overwrite), and Cancel while Reload is disabled because no readable disk version exists. Unavailable-file prompts offer Retry load, Save as new note and Cancel with no overwrite action, preserving the original path/bytes.
- Interaction with dirty-document protection:
  - Autosave/flush conflicts preserve dirty state and the persistent header indication without opening modals or overwriting external content; explicit Ctrl+S opens resolution.
  - Tab close, pane close, tab replacement, built-in/preset/public layout restoration and quit reuse the existing dirty guards (`pending_discard`, `confirm_quit`, flush helpers) and retain the pending destructive action while conflict resolution is open. Cancellation clears the pending action and preserves workspace/document; resolution success resumes the original action; destructive contexts additionally offer an explicit Discard choice. No second dirty-document lifecycle was introduced.
- Production changes:
  - `src/app/notes.rs`: availability/conflict/disk-state model, typed load/save/flush results, conflict/unavailable prompts and handlers, save-as/overwrite/reload/resume/discard operations, revalidation and baseline updates.
  - `src/app/notepad.rs`: document state fields, unavailable edit guards, reload/missing state transitions, availability feedback and status/header support.
  - `src/app.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`: prompt state, hit rects, key/mouse modal routing and paste/focus blocking.
  - `src/app/tabs.rs`, `src/app/panes.rs`, `src/app/persist.rs`, `src/app/terminal_recording.rs`: conflict-aware close/replace/layout/quit continuation paths reusing existing guards.
  - `src/ui.rs`: conflict/unavailable modal rendering and hit regions, unavailable-document body message and distinct header statuses.
- Regression tests and results:
  - Added 28 focused tests in `src/app/note_conflict_tests.rs` covering external modification save-as/overwrite/reload, cancel/Esc/default Cancel, deletion recreate/save-as, invalid UTF-8 and unreadable restoration, retry load, failed reload/save-as/overwrite, file-changing-again revalidation, autosave conflict without modals, ordinary save/autosave and I/O-failure distinction, tab/pane close, tab replacement, built-in/preset/public layout restoration, quit, destructive Discard, reopening/identity and mouse controls. Updated existing conflict/missing tests in `src/app/notes_tests.rs` to the new state distinctions.
  - Reproduced B4 before corrections with three failing regressions (default Cancel inserted a newline instead of opening the modal; invalid-UTF-8 and unreadable paths were marked missing); all now pass.
  - Verified on the final working tree with `--jobs 1` and the existing target directory: `cargo check --all-targets` passed; `note` group 75 passed; `layout_tests` 31; `close_tests` 11; `tab_interaction_tests` 10; `workspace_tests` 11; `lifecycle_tests` 37; `pane_lifecycle_tests` 8; `resource_lifecycle_tests` 18; `terminal_replace_confirmation_tests` 10; `terminal_recording_tests` 15. No full regression suite was run. `git diff --check` clean. `cargo clippy --all-targets --jobs 1 -- -D warnings` remains blocked by pre-existing unrelated findings (29 errors in untouched code); repository-wide `cargo fmt -- --check` reports pre-existing drift, while the new test file was rustfmt-formatted.
- Manual Windows verification steps:
  1. Build/run `target\release\gevh.exe`, open a Notepad, type `v1`, press Ctrl+S, then edit the note `.txt` externally and type ` + local` in gevh. Press Ctrl+S: confirm the conflict modal defaults to Cancel, Esc/Enter leave both versions intact, and the header keeps `external change`.
  2. Repeat and choose Save as new note: confirm the original file still has the external text, the new file/tab has the local text and a `(copy)` title, cursor/selection survive, and both notes reopen from the Notepad picker. Repeat with blocked notes storage and confirm failure preserves the original identity/content.
  3. Repeat and choose Overwrite, confirm the destructive confirmation, then verify the file contains local text. While that confirmation is pending, change the file externally again and confirm the action is refused with a renewed-decision notice; repeat the confirmation to complete. Test Reload confirmation and verify undo/search/selection reset and external disk content is loaded; change the file to invalid bytes or delete it while confirming and verify editor content survives.
  4. Delete the note file externally, edit locally and press Ctrl+S: confirm Reload is disabled/unavailable, Save as new note preserves the absent original, and Overwrite presents a confirmed Recreate that restores the original identity with local content.
  5. Replace a note `.txt` with invalid UTF-8 bytes or an unreadable directory and relaunch/restore: confirm the pane shows unavailable/invalid-UTF-8 rather than external change, typing/paste is refused, Ctrl+S offers Retry load/Save as new note/Cancel with no Overwrite, retrying still preserves the path/bytes, and repairing the file then retrying loads it.
  6. With an autosave conflict (wait ~1 s after an edit), confirm the dirty header persists without any modal and further typing does not open modals; then press Ctrl+S to enter resolution.
  7. Trigger a conflict and attempt tab close (Alt+W), pane close, tab replacement, built-in/preset layout replacement and quit: confirm the conflict modal appears, Esc preserves the workspace/document, resolution resumes the original action, and the destructive Discard choice proceeds only when explicitly selected.
- Remaining limitations: revalidation reads the external file immediately before the atomic rename, but there is still a TOCTOU race if another process changes it between that probe and the rename; no locks, watchers or automatic merge were added. Existing metadata/content writes remain separate files without fsync or cross-file transaction guarantees. Clippy/full-format checks are not globally clean due to pre-existing unrelated findings; no full suite, push or merge was run per scope.
- Implementation SHA: reported in closing reply after local commit.
- Started: 2026-12-23T17:58:54+08:00
- Completed: 2026-12-23T18:26:03+08:00

## Task record

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Branch: q3-terminal-recording
- Starting state: 48bb14e04cbfdcc67229e590242d1b151499abba
- Reference: Q4-P7b independent evaluation finding B4

## Original prompt

# Q4-P7b-C3 — Notepad conflict recovery

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`

Accepted starting implementation:
`48bb14e04cbfdcc67229e590242d1b151499abba` or its current descendant.

Follow AGENTS.md and Flowork.

## 1. Objective

Correct blocking finding B4 from Q4-P7b.

Provide a reliable recovery path when an open Notepad document conflicts with its underlying file, without silently losing editor content or overwriting external changes.

Correct the misleading conflict behavior for existing but unreadable or invalid-UTF-8 files.

## 2. Confirmed findings

In `src/app/notes.rs`:

- `save_note_tab` detects external changes by comparing the current disk digest against the saved baseline.
- A conflict prevents saving and clears the pending autosave timer.
- No built-in reload, overwrite or save-as resolution exists.
- Invalid-UTF-8 and unreadable files are loaded with a missing digest despite existing on disk.
- Editing such a document can produce a misleading external-change conflict.

The existing conflict detection protects external content correctly. Preserve that protection while providing explicit recovery.

## 3. Document state

Distinguish at least the following conditions using the existing document state model where practical:

- Successfully loaded document.
- New or genuinely missing document.
- Externally modified document.
- Externally deleted document.
- Existing but unreadable document.
- Existing document containing invalid UTF-8.
- Ordinary save failure.

Do not represent an unreadable existing file as equivalent to a nonexistent file.

Do not silently initialize an existing unreadable or invalid document as an editable empty replacement.

Provide clear feedback describing the actual condition.

## 4. Conflict-resolution interface

Reuse existing modal and confirmation mechanisms.

When an explicit save encounters an external-change conflict, provide these choices:

### Save as new note

- Allocate a new stable NoteId.
- Save the current editor content as a separate document.
- Preserve the original disk file and its identity.
- Associate the current editor tab with the new document only after successful persistence.
- Preserve editor content, cursor and selection where practical.
- Give the new note a distinguishable title.
- Make both documents independently reopenable where the original remains readable.
- If saving fails, retain the original editor state and unsaved content.

### Overwrite

- Require an explicit destructive confirmation.
- Replace the external version with the current editor content using the existing atomic-write mechanism.
- Update the saved baseline only after successful persistence.
- Revalidate the external file state before applying the confirmed action.
- If the file changes again while confirmation is pending, require a renewed decision.

### Reload

- Require explicit confirmation before discarding unsaved editor content.
- Read and validate the current disk content before changing the editor.
- Replace the editor content and baseline only after a successful read.
- Do not discard editor content if the file is missing, unreadable or invalid.
- Reset incompatible undo/redo, selection and search state appropriately.

### Cancel

- Close the conflict dialog.
- Preserve editor content, disk content, dirty state and document identity.
- Default modal focus to Cancel.
- Esc performs cancellation without side effects.

## 5. Autosave behavior

Autosave must never silently resolve a conflict or overwrite external content.

When autosave detects a conflict:

- Preserve the dirty document.
- Expose a persistent, understandable conflict indication.
- Avoid repeatedly opening modal dialogs while the user is typing.
- Allow explicit save to enter the conflict-resolution interface.

Do not introduce continuous filesystem polling or automatic merging.

Distinguish external conflicts from ordinary transient I/O failures.

## 6. Missing and unreadable files

Handle external deletion explicitly.

- Preserve in-memory edits.
- Allow Save as new note.
- Allow explicit recreation of the original file through an appropriate confirmed overwrite/recreate action.
- Disable reload when no readable disk version exists.

For existing unreadable or invalid-UTF-8 files:

- Preserve the original file.
- Present a clear unavailable-document state rather than a false external-change conflict.
- Allow retrying the load.
- Allow creating a separate new note without overwriting the unavailable file.
- Do not enable destructive overwrite merely because loading failed.

## 7. Close, replacement and quit behavior

Preserve the existing dirty-document protection.

A conflict must not allow unsaved content to disappear through:

- Tab closure.
- Pane closure.
- Tab replacement.
- Layout or preset restoration.
- Application quit.

Provide access to conflict resolution when a pending destructive action encounters a conflicting note.

Do not proceed with the original destructive action until the document is successfully saved or the user explicitly chooses to discard it.

Cancellation preserves the original workspace and document.

Avoid creating a second independent dirty-document lifecycle mechanism.

## 8. Investigation and verification

Reproduce B4 before applying corrections.

Add focused regression tests covering:

- External modification followed by Save as new note.
- External modification followed by confirmed Overwrite.
- External modification followed by confirmed Reload.
- Cancel and Esc preserving both versions.
- External deletion and explicit recreation.
- External deletion followed by Save as new note.
- Invalid-UTF-8 file restoration.
- Existing unreadable-file handling.
- Failed reload preserving unsaved edits.
- Failed save-as preserving original identity and content.
- Failed overwrite preserving dirty state.
- External file changing again while confirmation is pending.
- Autosave conflict without repeated modal interruption.
- Conflict recovery during tab close, pane close, replacement, layout restoration and quit.
- Stable note identity and reopening after successful resolution.
- Unchanged ordinary autosave and explicit-save behavior.

Use synthetic documents and temporary directories.

Run relevant Notepad, notes, layout, close, tab interaction and workspace lifecycle test groups.

Provide focused manual Windows verification steps.

## 9. Scope boundaries

- No automatic merge or document version history.
- No filesystem watcher.
- No external editor integration.
- No note storage format redesign.
- No general undo-memory optimization.
- No metadata/content transaction redesign.
- No new power-loss durability guarantees.
- No terminal input or asynchronous PTY delivery changes.
- No unrelated refactoring.
- No new dependencies.

Preserve the existing atomic replacement mechanism. Document any remaining filesystem race limitations accurately.

All Cargo compilation uses `--jobs 1`.

Reuse the existing target directory. Do not create additional worktrees or target directories.

Do not run the full regression suite, push or merge.

## 10. Deliverable

Commit the correction locally.

Report:

- Confirmed root causes.
- Document-state distinctions.
- Conflict-resolution behavior.
- Interaction with existing dirty-document protection.
- Production changes.
- Regression tests and results.
- Manual Windows verification steps.
- Remaining limitations.
- Implementation SHA.
- Actual start and completion timestamps.

Leave the implementation awaiting independent evaluation.

## Requirements checklist

- [x] Reproduce B4 before applying corrections.
- [x] Distinguish loaded, new/missing, externally modified/deleted, unreadable, invalid-UTF-8 and ordinary save failure.
- [x] Existing unreadable/invalid files are not editable empty replacements and do not enter false external-change conflicts.
- [x] Explicit-save conflict modal offers Save as new note, Overwrite, Reload and Cancel; default focus Cancel; Esc cancels without side effects.
- [x] Save as new note allocates stable identity, persists separately, preserves original file/identity, updates tab only on success, preserves content/cursor/selection where practical, distinguishes title, both reopenable, failure preserves original.
- [x] Overwrite requires destructive confirmation, uses atomic write, updates baseline after success, revalidates and renews decision if file changes again.
- [x] Reload requires confirmation, validates before replacing, refuses missing/unreadable/invalid, resets undo/redo/selection/search on success.
- [x] Autosave preserves dirty conflict without modal interruption or silent overwrite; distinguishes conflicts from I/O failures.
- [x] External deletion preserves edits, allows save-as and confirmed recreation, disables reload.
- [x] Unavailable files preserve original, offer retry load and separate new note, never enable overwrite.
- [x] Tab/pane close, replacement, layout/preset restoration and quit preserve dirty protection and expose conflict resolution; cancel preserves workspace.
- [x] Add focused regression tests for all listed scenarios.
- [x] Run relevant Notepad, notes, layout, close, tab interaction and workspace lifecycle groups with --jobs 1.
- [x] Provide manual Windows verification steps, limitations, SHA and timestamps; commit locally.
