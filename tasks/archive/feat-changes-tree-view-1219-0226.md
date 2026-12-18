# Changes tab: dsa compact tree view

## Report

- Outcome: done (local scratch branch `scratch/diff-tab-prototype`, not pushed)
- What changed: one-button `⇄ tree` / `⇄ grid` switch in the Changes header (key `g`, registered shortcut, mode persists as `changes_tree`). Tree view follows `dsa -c`: root/, ├──/╰── branches, dirs first, single-child chains flattened (`src/app.rs`, `app/mod.rs`), files packed in columns with `--lines`-style counts. Only extensions present among modified files appear — every other extension is filtered out; modified files are green bold with `+added −deleted` and total `NL`, unmodified same-extension files gray with `NL`. Footer announces the filter (`showing .md .png .rs .txt · 9 of 10 files`). Modified entries are clickable and Enter opens the diff; arrows move among modified files in tree order; wheel scrolls.
- How: `git ls-files --cached --others --exclude-standard` (capped 20k, shown capped 3k) fetched only in tree mode and rebuilt on snapshot change; line counts cached by size+mtime, binary/oversized skipped. No new dependencies.
- Verification: new real-repo test (extension filter excludes .css/.md, green modified with counts, gray neighbour, switch button hit rect, persistence). Full suite 522 passed / 28 failed / 13 ignored — same shell/PTY environment failure categories as baseline. Clippy only the 2 pre-existing `pty/` warnings; fmt clean. Live tmux drive on a demo repo: tree rendered with .css filtered out, click on a green entry opened its diff. Release binary 4,861,888 bytes.
- Left over: not pushed; Windows unverified, as before.

- Agent: Hana
- Started: 2026-12-19 02:26 +08:00
- Completed: 2026-12-19 02:34 +08:00
- Base: local scratch branch `scratch/diff-tab-prototype` at `f470158` (not pushed)

## Original prompt

> great, add another dsa compact repo tree style view in the file tab as a one button switch, display modified files(filter out every other extension that does not appear in the file grid) with line counts and highlight them in green with other files with the same extension been gray.

## Requirements

- [x] One-button switch in the Changes panel header between tile grid and tree view (plus a key); mode persists.
- [x] Tree follows `dsa -c` style: root/, ├──/╰── branches, dirs first, single-child chains flattened, files packed in columns, line counts like `--lines`.
- [x] Only extensions that appear among modified files are shown; other extensions filtered out entirely.
- [x] Modified files highlighted green with +/- and line counts; unmodified same-extension files gray with line counts.
- [x] Modified entries clickable / Enter opens diff; selection and scrolling work; tests + live check.
