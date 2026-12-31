Agent: ether
Start time: 2026-12-31 18:00 +0800
End time: 2026-12-31 18:12 +0800

- Outcome: Slice 1 of `investigate-live-refresh-timeline-1231-1719.md` implemented at owner's word. A freshly loaded recording (gev or Codex, `--session` or picker) now becomes the active playback transport when async preparation installs, so the timeline row renders immediately. Previously `install_prepared` swapped in the `Recorded` source without selecting `playback_session`, and no timeline (or ▲ toggle) appeared until the same session was re-selected.

## Requirements checklist

- [x] Select playback session on async install
- [x] Regression test through the async load path
- [x] Focused + full library verification, PTY check with owner's recordings
- [x] Task record written; push when done

## What changed

- `src/app/workspace.rs` `install_prepared`: after installing the `Recorded` source/projection, call `select_playback_session(id)` — the same selection the synchronous insert path performs, restoring the invariant at `src/app.rs:1468-1470`. Previous transport is paused in place by the existing helper.
- `src/app/loading_tests.rs`: new `async_install_selects_playback_transport_and_shows_timeline` — for Codex and gev fixtures via `App::open_recording`, asserts no transport while loading, `playback_id`/`playback()` set after install, and timeline hit rect drawn.

## Verification

- New test passes with the fix and fails with the `workspace.rs` change stashed (measured both ways).
- `cargo test --lib loading`: 23 passed, 2 ignored. `cargo test --lib playback`: 51 passed, 3 ignored.
- `cargo test --lib`: 1321 passed, 0 failed, 28 ignored.
- PTY (140x40, isolated HOME, release build) with owner's recordings: recorded gev timeline row present, total `00:02:39:711`; recorded Codex timeline row present, total `00:01:03:373`. Both absent before the fix at `2dc0b73`.
- Not verified: Windows (Linux VM only); all-targets/integration suites not run.

## Left over

- Investigation slices 2-6 (reopen continuity, discovery-gate visibility, Codex baseline UX, completion pruning, minor playback items) not implemented; owner decisions pending as recorded there.

## Original prompt

Fix it: select playback on async install + regression test, push
