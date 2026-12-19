# feat: new files green, modified orange, in grid and tree

Agent: Hana
Started: 2026-12-19 21:46 +08:00
Completed: 2026-12-19 21:50 +08:00

## Original prompt

> make newly created file show as green in the file view. as well as the tree view, make the modified file orange to match the color in the file view

## Requirements

- [x] Newly created file (untracked or staged-added) green in grid view
- [x] Tree view: new files green, modified files orange (matching grid)
- [x] Tests + screenshot; commit locally only

## Report

Outcome: one color language in both views — newly created files
(untracked or staged-added, `ChangedFile::is_new`) are green
(126,211,141), modified files orange (255,149,0). Grid: tile glyph
color per file. Tree: entry name green/orange, +/− counts unchanged,
gray neighbours unchanged. Deleted/renamed/conflict stay orange.

Verification: grid test asserts green glyph for untracked fresh.txt;
tree test adds untracked fresh.rs and asserts green + orange cells.
changes suite 25 pass. Live screenshots with a brand-new.txt in the
demo repo (removed after). Committed locally only.
