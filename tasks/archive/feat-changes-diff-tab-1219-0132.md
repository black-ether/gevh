# Changes tab: modified-file tiles and side-by-side diff popup (prototype)

## Report

- Outcome: done (prototype on local scratch branch `scratch/diff-tab-prototype`, not pushed)
- What changed: a `Changes` tab in every pane strip (Alt+G, tab menu, layout-persisted as `changes`); its label badges `\u{f044} N` in orange while files are modified. The panel shows each modified file as a tile with a big orange U+F044 glyph, file name underneath, directory, status and +/− counts; newly modified files pop to the front with a fading orange highlight. Clicking a tile or pressing Enter pops up a modal window with a delta-style side-by-side diff (HEAD left, working tree right, line numbers, red/green tints, intra-line emphasis, `@@` hunks with 3 context lines, unified fallback under 64 columns).
- How: background thread polls `git --no-optional-locks status --porcelain=v1 -z` plus `diff HEAD --numstat -z` every 700 ms (started only by the interactive binary); repo = `GEVH_CHANGES_REPO`, else the inspected session's recorded root, else launch directory. Diff rows are a bounded LCS with replace-block fallback; no new dependencies. Pre-Changes `layout.conf` files load and round-trip byte-identically (Changes stays out of the hidden-field cross-check).
- Verification: 11 new tests (porcelain/numstat parsing, diff pairing/folding/emphasis, selection/pop state, real-repo panel+popup render with orange-glyph cell check, layout round-trip). Full suite: 518 passed / 28 failed / 13 ignored; the 28 failures are the identical shell/PTY environment set at baseline `f975d28` (507/28/13). Clippy: only the 2 pre-existing `pty/` warnings. `cargo fmt --check` clean. Live tmux drive of the release binary against a scratch repo: badge `\u{f044} 3` appeared, Alt+G opened tiles (modified/untracked/deleted), Enter and mouse click both popped the side-by-side diff, Esc closed it, and a file created mid-run popped in as a new tile with the badge going 3 → 4. Release binary 4,595,792 → 4,762,448 bytes (+166,656, +3.6%, Linux, same command).
- Left over: not pushed (awaiting Jo); Windows/ConPTY and Nerd Font glyph rendering unverified (Linux VM only); no syntax highlighting in the diff (delta has it); diff is HEAD vs worktree only (no staged-only view); files over 1 MiB and binary files show a message instead of a diff; tile list caps at 300 files.

- Agent: Hana
- Started: 2026-12-19 01:32 +08:00
- Completed: 2026-12-19 01:54 +08:00
- Base: `q3-terminal-recording` tip `f975d28`, scratch branch `scratch/diff-tab-prototype` (local only; push not authorized)
- Baseline release binary: 4,595,792 bytes (`cargo build --release`, Linux, before editing)

## Original prompt

> pull the latest tip at q3-terminal-recording in gevh repo, gevh, not gev. and prototype a new tab panel on a scratch branch that pops big files glyph  (U+F044) (shows in orange with file name underneath) when a file in the repo is been modified(could use git to track?) and pops up a new windows shows diff of the modified file, similar to the delta --side-by-side result. follow flowork.

Follow-up (scope): Jo approved checkout, build, tests and the prototype at `f975d28` after the execution-risk notice on the clone.

## Requirements

- [x] New `Changes` tab panel in the pane tab strip (openable/closable like Detail/Answer/Request, layout-persisted).
- [x] Track modified files in the repo with git (background poll, no UI-thread subprocess, `--no-optional-locks`).
- [x] Each modified file pops as a big orange U+F044 glyph tile with the file name underneath; newly modified files visibly pop in; the tab label badges the count in orange.
- [x] Selecting a tile (click or Enter) pops up a new window with a delta-style side-by-side diff (old left / new right, line numbers, red/green tints, intra-line emphasis, hunks with context).
- [x] Diff window scrolls (keys + wheel), closes with Esc/click-outside, refreshes live if the file changes while open.
- [x] Untracked, staged, deleted, renamed and binary files behave sensibly; clean tree and not-a-repo states explain themselves.
- [x] No new dependencies; existing suite stays green; clippy/fmt clean for touched code.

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
