# feat: single click opens diff, Space opens file

Agent: Hana
Started: 2026-12-19 21:42 +08:00
Completed: 2026-12-19 21:45 +08:00

## Original prompt

> swap that, single click open dff space key open file

## Requirements

- [x] Single click on a modified file (grid tile / green tree entry) pops its diff
- [x] Space on the selected file opens it directly in the editor
- [x] Enter still opens the selected file directly (unchanged)
- [x] Tests + live check; commit locally only

## Decisions without guidance

- Gray unmodified tree neighbours have no diff to pop, so a single
  click opens them directly.
- Double-click handling removed (first click now pops the modal diff).

## Report

Outcome: swapped per Jo — single click on a modified file (grid tile or
green tree entry) pops its diff again; Space opens the selected file
directly in the editor; Enter still opens it too. Gray tree neighbours
open on click (no diff to pop). Double-click handling removed.
Hint bar: Enter Open file · Space Open file.

Verification: updated test drives click->diff, Space->open, Enter->open,
gray click->open with fake-editor log; changes suite 25 pass. Live
tmux: Space opened docs/guide.md in /bin/true. Committed locally only.
