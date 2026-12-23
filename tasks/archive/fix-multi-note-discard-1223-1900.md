# Q4-P7b-C3-C1 — Multi-note discard protection

## Report

- Outcome: done — D1 corrected locally and awaiting independent evaluation.
- Confirmed root cause: `discard_note_conflict` resumed destructive operations in forced forms (`quit_after_save_failure = true`, `close_pane_confirmed`, `restore_layout_inner(..., skip_flush = true)`, `apply_built_in_layout`, or replacement with `allow_unsaved_note = true`) instead of re-entering the guarded operation. After discarding the first conflicting note, those paths skipped checks for every remaining note. Reproduced before the correction with `multi_note_quit_discard_prompts_for_remaining_conflicting_note`, which failed at "quit executed after discarding only first note".
- What changed: `NoteConflictContinuation` now pairs the pending action with a set of stable `NoteId` discard authorizations scoped to that operation. `discard_note_conflict` records only the current document's stable identity and re-enters the existing guarded operation (quit, pane close, tab close, tab replacement, saved/preset layout restore, built-in layout). Flush guards exempt only the matching authorized identity from saving without changing dirty/conflict state or editor content; remaining documents continue to be checked and prompt individually. Accumulated authorization travels through subsequent conflict prompts for the same operation and is dropped when the operation completes or is cancelled.
- How: updated guarded entry points and continuations in `src/app/notes.rs`, `src/app/panes.rs`, `src/app/persist.rs`, `src/app/tabs.rs`, `src/app/terminal_recording.rs`, and re-exports in `src/app.rs`; added 15 permanent multi-note and single-note regression tests in `src/app/note_conflict_tests.rs`.
- Verification: `cargo test --jobs 1 --lib note_conflict` — 43 passed, 0 failed; `notes_tests` — 14 passed; `notepad_tests` — 10 passed; `close_tests` — 11 passed; `pane_lifecycle_tests` — 8 passed; `layout_tests` — 31 passed; targeted terminal-recording quit/cancel lifecycle tests — 2 passed. `cargo fmt -- --check` remains failing on pre-existing unrelated formatting across the repository; changed code was left without broad reformatting.
- Left over: no full regression suite run by scope; pre-existing probe-to-rename TOCTOU and open B1/B5 issues remain; conflict dialog and persistence model unchanged.

Completed: 2026-12-23 19:16:05 +0800 CST

Agent: Pi

Started: 2026-12-23 19:00:38 +0800 CST

## Original prompt

# Q4-P7b-C3-C1 — Multi-note discard protection

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `048f57308369bbdf923a8b29624627fc4eb8b9de`

Evaluation reference:
"C:\Users\ncode\scripts\gev-docs\Q4-P7B-C3-E1.md"

Follow AGENTS.md and Flowork.

## Objective

Correct D1, the sole blocking finding from C3-E1.

Discard authorization for one note must never bypass dirty-document protection for another note.

## Required correction

Inspect `discard_note_conflict` and `resume_note_conflict_continuation` in `src/app/notes.rs`.

Replace the forced multi-document continuation paths with guarded continuation.

- Record discard authorization for the specific document and pending operation.
- Re-enter the existing guarded operation.
- Exempt only the explicitly authorized document from saving.
- Continue checking every remaining document.
- Present subsequent conflicts individually.
- Execute the pending operation only after all affected documents have been successfully saved, resolved or explicitly authorized for discard.

Keep discard authorization scoped to the pending operation and stable document identity.

Do not mark an unsaved document as successfully saved merely to bypass the guard.

Do not discard editor content prematurely. If the user discards Note A and subsequently cancels while resolving Note B, both editor documents must remain intact and the original operation must be cancelled.

Clear accumulated discard authorization when the operation completes or is cancelled.

Preserve existing Save as, Overwrite, Reload and single-document Discard behavior.

## Affected operations

- Application quit.
- Pane closure.
- Saved layout restoration.
- Preset restoration.
- Built-in layout replacement.

Inspect any other continuation that can remove multiple documents.

## Regression coverage

Reproduce Hana's two-note quit failure before correcting it.

Add permanent tests covering:

- Discard first note, prompt for second.
- Discard both notes, complete operation exactly once.
- Discard first note, cancel second, preserve both editor documents.
- Discard first note, successfully resolve second.
- Resolve first note, prompt for second.
- Three conflicting notes with mixed resolution decisions.
- Ordinary save failure following an authorized discard.
- Cancelled operation followed by a new operation, requiring fresh discard authorization.
- Stale document identity cannot authorize another document's discard.
- Unchanged single-note tab closure and replacement behavior.

Exercise multi-note quit, pane closure and layout replacement paths.

Assert actual editor content, disk content, dirty state, workspace state and operation completion.

Run the existing note-conflict tests and directly affected lifecycle tests.

## Scope

- Correct D1 only.
- No conflict dialog redesign.
- No global Discard all option.
- No persistence redesign.
- No unrelated refactoring.
- No new dependencies.
- No full regression suite.

Use `--jobs 1` and the existing target directory.

Commit locally. Do not push or merge.

Report the confirmed root cause, correction, regression results, implementation SHA, remaining limitations and actual start/completion timestamps.

Leave the correction awaiting independent evaluation.

## Requirements checklist

- [x] Reproduce two-note quit discard failure before correcting.
- [x] Record discard authorization scoped to pending operation and stable document identity.
- [x] Re-enter guarded continuation from Discard; exempt only authorized document.
- [x] Check every remaining document and prompt subsequent conflicts individually.
- [x] Do not mark unsaved document saved; do not discard editor content prematurely.
- [x] Preserve both editor documents if discarding A then cancelling B; cancel operation.
- [x] Clear accumulated discard authorization on completion/cancellation.
- [x] Preserve Save as, Overwrite, Reload and single-document Discard behavior.
- [x] Cover quit, pane close, saved layout, preset, built-in layout, other multi-document continuations.
- [x] Add permanent regression tests listed in prompt.
- [x] Run note-conflict tests and directly affected lifecycle tests with `--jobs 1`.
- [x] Commit locally; do not push or merge.
