# feat-notepad-terminal-paste-1222-1702

## Report

- Outcome: done
- What changed: Added a compact right-side Notepad header terminal destination selector and Paste action. The selector lists available terminals (running workspace shells, placed or detached) by existing display name, disambiguates duplicate names with first pane/tab placement, deduplicates shared shells by ShellId, and opens an existing-style bordered popup picker. Paste is enabled only when a valid destination and non-empty note exist; stale selected destinations display `Destination unavailable` and disable Paste without fallback. Delivery reads the complete current document (including unsaved edits) and calls the existing `PtyTab::paste`, refusing multiline payloads unless the destination has negotiated bracketed paste; no clipboard access, no appended Enter/submission key, and the Notepad document is unchanged.
- Interface behavior: Notepad header shows `To: <terminal> ▾` (or `No terminal` / `Destination unavailable`) and `Paste`. Clicking the selector opens a `Paste to` popup listing destinations with selection highlighting; click or keyboard Up/Down/Enter/Space selects a ShellId target (Esc closes). Clicking Paste routes to that target. Disabled Paste is muted and has no hit target. Feedback reports success, refusal, or closed destination.
- Reused mechanisms: Workspace `ws.shells`/`ShellId`, `terminal_title`, explicit `TabKind::Shell` strip placement, `ShellId` resolution, `PtyTab::paste` and negotiated `InputModes` (new read-only `PtyTab::bracketed_paste`), Notepad document access (`notepad_text_in`/`focused_notepad_text`), existing hit-rect mouse/menu patterns and `feedback`. No terminal registry, delivery engine or harness abstraction added.
- Verification: `cargo check --jobs 1 --all-targets` passed. Focused tests passed with `--jobs 1` and main target dir: new `app::notepad_paste_tests` 5/5 (exact current document incl. unsaved edit, selected destination among multiple terminals, shared dedup, closed destination no redirect, empty note disabled, bracketed framing/no CR/unchanged document/no clipboard modification, unsafe multiline refusal and single-line delivery); `app::notepad_tests` 10/10; `app::terminal_paste_tests` 1/1; `pty::paste_tests` 3/3. No full regression suite run per constraint.
- Manual Windows verification steps: Build with `cargo build --release --jobs 1 --bin gevh` and run `target\release\gevh.exe`. (1) Split into three panes (e.g. Alt+L then split one side; Alt+J) and start two shells, then show a Notepad tab in the third pane. In one shell run Pi (or another app that enables bracketed paste) and optionally give the two terminal tabs/panes identical titles to check the selector suffix `pane N tab M`. (2) In Notepad enter a synthetic multiline prompt with indentation, tabs, blank lines and Unicode; leave it unsaved. (3) Click the Notepad header destination selector, confirm both terminals are listed (shared instances once if tested), pick the intended terminal, click Paste, and confirm the exact prompt appears once with no automatic Enter/submission; confirm Notepad text is unchanged and an external clipboard copy was not altered. (4) Select a terminal that has not enabled bracketed paste, attempt multiline Paste, and confirm it is refused with the bracketed-paste explanation and nothing reaches the shell; a single-line note is still delivered. (5) Close or exit the selected terminal, confirm the selector shows unavailable and Paste is disabled, and confirm the other terminal receives nothing when Paste is attempted. (6) Clear the note and confirm Paste is disabled.
- Left over / limitations: Destination list is derived live from running workspace shells; exited/missing shells are excluded and a previously selected exited/closed ShellId remains stale (no automatic switch). Detached running shells are listed as destinations using existing identity/title; duplicate detached names use existing detached placement info. No harness/session/busy-state detection, automatic submission or agent protocols. Existing manual terminal paste behavior unchanged; no new dependencies, docs/MAP changes, worktrees, push or merge. Pre-existing owner edit to `docs/Flowork.md` was left uncommitted and untouched.
- Phase time: Entry/investigation ~2m; Implementation ~5m; Focused verification/formatting ~3m; Close/report ~1m (started 2026-12-22T17:02:38+08:00, completed 2026-12-22T17:11:00+08:00).
- Completed: 2026-12-22T17:11:00+08:00

## Task record

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-22T17:02:38+08:00
- Branch: q3-terminal-recording
- Starting state: c7b8630eae9fcaf16d9bc6dbefc40545a9687686 (current descendant a0684a2)
- Pre-existing work: `docs/Flowork.md` has an owner-owned unstaged edit (left untouched).

### Original prompt (verbatim)

# Q4-P6g.3 — Notepad terminal paste

Branch: `q3-terminal-recording`
Starting implementation: `c7b8630eae9fcaf16d9bc6dbefc40545a9687686` or its current descendant.

Follow FLOWORK.md.

## Objective

Add a lightweight mechanism for transferring the entire current Notepad document into a selected existing terminal without using the clipboard.

This is primarily a convenience feature for workspaces containing multiple terminals running different agent harnesses.

Manual Windows testing has confirmed that the corrected multiline paste mechanism works with Pi and remains responsive with a 10,000-line payload.

## Requirements

### Interface

Add a compact terminal destination selector and a Paste action to the Notepad interface.

- List existing available terminal instances using their existing display names.
- Distinguish terminals with identical names using existing pane or tab information.
- Use stable ShellId identity for destination routing, not positional indexes or display names.
- Do not duplicate shared terminal instances in the selector.
- Disable Paste when no valid destination exists or the note is empty.
- Handle closed or unavailable destinations without silently redirecting input.

Keep the interface consistent with existing gevh controls.

### Delivery

When Paste is activated:

- Read the complete current Notepad text, including unsaved edits.
- Route it directly to the selected terminal through the existing PtyTab::paste mechanism.
- Respect the destination terminal's negotiated paste mode.
- Preserve multiline text, indentation, blank lines, tabs and Unicode under existing terminal paste semantics.
- Do not use or modify the system clipboard.
- Do not append Enter or automatically submit the prompt.
- Retain the Notepad document unchanged.

If the destination has not negotiated bracketed paste, refuse multiline programmatic delivery with a concise explanation rather than risk unintended shell execution. Do not change existing manual paste behavior.

### Architecture

Reuse existing terminal identity, lookup, input routing and Notepad content-access mechanisms.

Do not introduce a separate terminal registry, text-delivery engine or harness abstraction.

### Verification

Add focused tests covering:

- Exact current document delivery, including unsaved edits.
- Correct destination among multiple terminals.
- Shared terminal deduplication.
- Destination closure or unavailability.
- Empty document behavior.
- Multiline paste framing.
- Refusal when multiline delivery is unsafe.
- No appended submission keystroke.
- Unchanged Notepad content.

Provide manual Windows verification steps using two terminal panes and a Notepad pane.

## Out of scope

- Harness detection or identification.
- Agent session association.
- Busy or idle state detection.
- Automatic submission.
- Agent-specific protocols.
- Workspace content-access APIs.
- Additional Notepad editor features.
- Unrelated terminal input changes.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or targets.
- No new dependencies.
- No unrelated documentation changes.
- No full regression suite.
- No push or merge.

Target duration: 5–15 minutes.

Commit locally and report the implementation SHA, interface behavior, reused mechanisms, focused verification results, limitations and time spent.

### Requirements checklist

- [x] Compact terminal destination selector and Paste action in Notepad interface
- [x] List available terminals by display name; disambiguate duplicate names with pane/tab info; route by ShellId; deduplicate shared instances
- [x] Disable Paste for no valid destination or empty note; handle closed/unavailable destination without silent redirect
- [x] Deliver complete current document (including unsaved edits) via PtyTab::paste, respecting modes and preserving exact content; no clipboard/Enter/submission; document unchanged
- [x] Refuse unsafe multiline delivery when bracketed paste not negotiated; manual paste unchanged
- [x] Reuse existing identity/lookup/input/Notepad mechanisms; no new registry/delivery engine/harness abstraction
- [x] Focused tests covering all listed points
- [x] Manual Windows verification steps
- [x] Local commit (no push/merge); report SHA, behavior, reused mechanisms, verification, limitations, time

## Log

- 2026-12-22T17:02:38+08:00: Enter; initialized record.
- 2026-12-22T17:11:00+08:00: Implementation, focused verification and report completed; archived and committed.
