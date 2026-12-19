# feat: double-click / Enter opens file directly in Changes views

Agent: Hana
Started: 2026-12-19 21:34 +08:00
Completed: 2026-12-19 21:40 +08:00

## Original prompt

> make doble click or enter key on a file opens that file directly in the files view and the tree view

## Requirements

- [x] Double-click a file tile (grid) opens it in the configured editor
- [x] Double-click a tree entry (modified green or same-extension gray) opens it
- [x] Enter on the selected file (grid and tree) opens it directly
- [x] Diff stays reachable; tests + live check; commit locally only

## Decisions without guidance

- Single click now selects instead of popping the diff (file-manager
  convention; a click that pops a modal makes double-click impossible
  to read). Space opens the diff for the selected file.
- Double-click window 400 ms, same file.
- "Opens directly" = the Settings / Editor choice from fcb9e9b
  (default system app or custom editor path).

## Report

Outcome: in both grid and tree views, double-clicking a file or pressing
Enter on the selected file opens it directly in the configured editor
(Settings / Editor). Single click now selects; Space pops the diff.
Gray same-extension tree neighbours are hit-testable and open on
double-click too. Hint bar: Enter Open file · Space Diff.

Verification: new test drives real mouse events — grid single click
selects without diff/feedback, second click opens; Enter opens; tree
gray neighbour double-click opens; fake editor log confirms all three
file paths. Existing Enter-for-diff test moved to Space. changes-filter
suite 25 pass; clippy only the 2 pre-existing warnings. Live tmux:
Enter opened docs/guide.md in /bin/true from grid and tree, Space
popped the diff. Release binary 4,885,936 bytes (+7,104).
Committed locally only, not pushed.
