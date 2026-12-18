# Changes tab: modified-file tiles and side-by-side diff popup (prototype)

- Agent: Hana
- Started: 2026-12-19 01:32 +08:00
- Completed:
- Base: `q3-terminal-recording` tip `f975d28`, scratch branch `scratch/diff-tab-prototype` (local only; push not authorized)
- Baseline release binary: 4,595,792 bytes (`cargo build --release`, Linux, before editing)

## Original prompt

> pull the latest tip at q3-terminal-recording in gevh repo, gevh, not gev. and prototype a new tab panel on a scratch branch that pops big files glyph  (U+F044) (shows in orange with file name underneath) when a file in the repo is been modified(could use git to track?) and pops up a new windows shows diff of the modified file, similar to the delta --side-by-side result. follow flowork.

Follow-up (scope): Jo approved checkout, build, tests and the prototype at `f975d28` after the execution-risk notice on the clone.

## Requirements

- [ ] New `Changes` tab panel in the pane tab strip (openable/closable like Detail/Answer/Request, layout-persisted).
- [ ] Track modified files in the repo with git (background poll, no UI-thread subprocess, `--no-optional-locks`).
- [ ] Each modified file pops as a big orange U+F044 glyph tile with the file name underneath; newly modified files visibly pop in; the tab label badges the count in orange.
- [ ] Selecting a tile (click or Enter) pops up a new window with a delta-style side-by-side diff (old left / new right, line numbers, red/green tints, intra-line emphasis, hunks with context).
- [ ] Diff window scrolls (keys + wheel), closes with Esc/click-outside, refreshes live if the file changes while open.
- [ ] Untracked, staged, deleted, renamed and binary files behave sensibly; clean tree and not-a-repo states explain themselves.
- [ ] No new dependencies; existing suite stays green; clippy/fmt clean for touched code.

## Decisions made without guidance

- Repo source priority: `GEVH_CHANGES_REPO` env override, then the inspected session's recorded repository root/working dir, then the launch directory. This prototype deliberately queries git live, unlike the recorded-metadata rule in `src/session/model.rs`.
- A modification does not steal focus or auto-open the diff; the tile pops in the panel and the tab badge appears. Click/Enter pops the diff window.
- Diff is HEAD vs working tree, so staged and unstaged changes show together.
- Polling starts only from the interactive binary (`App::enable_changes_watch`), so tests/bench never spawn git implicitly.

## Plan

1. `src/changes.rs`: git snapshot types, porcelain/numstat parsing, side-by-side row builder (bounded LCS, hunk folding, intra-line emphasis), unit tests.
2. Tab integration: `TabKind::Changes` / `pane::Kind::Changes`, canonical order, default strip, tab menu, layout persistence (`changes` token), Alt+G shortcut.
3. Panel + popup rendering in `ui.rs`, keyboard/mouse in `input_key.rs`/`input_mouse.rs`, background poll thread + state in `src/app/changes.rs`.
4. Verify: unit/integration tests, full suite, clippy, fmt, release size, live PTY drive against a scratch git repo with modified/untracked/deleted files.
