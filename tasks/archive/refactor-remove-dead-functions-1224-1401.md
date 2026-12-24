# refactor — Remove verified dead helper functions

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Completed: 2026-12-24 14:01:26 +0800

## Report

- Outcome: removed the 10 verified dead helpers plus the newly-unused
  `flush_pane_notes_checked` on branch `refactor/remove-dead-functions` created
  from `main` (`e33eca0`). Local code commit: `a396d16`. Not pushed or merged.
- Investigation findings (independent checks in temporary copies of exact
  `main` `e33eca0` and `q5-architecture` `64b4a91` trees):
  - No `cfg`-gated or feature-gated callers exist; `Cargo.toml` defines no
    features. No active task or documentation describes planned use. Only
    historical archived mentions exist: `fit_status` in
    `feat-session-metadata-1216-1359.md` and `register_recorded_snapshot` in
    `feat-nonblocking-session-loading-1221-1635.md`.
  - Verdicts were identical on both trees and all were safe to remove:
    `src/execution.rs::{grouped_playback_detail, action_playback_detail_interactive, supplementary_playback_detail_interactive}`,
    `src/ui.rs::{fit_status, native_id_label}`,
    `src/app/workspace.rs::register_recorded_snapshot`,
    `src/app/notes.rs::{flush_note_tab, flush_pane_notes}`,
    `src/session/document.rs::{push_section, apply_section_expansion}`.
  - Removing `flush_pane_notes` makes `flush_pane_notes_checked` unused because
    `flush_pane_notes` was its only caller; `flush_pane_notes_checked_with`
    remains the active path used by `src/app/panes.rs`.
    `flush_note_tab_checked` remains used by `flush_note_tab_checked_exempt`, and
    `short_session_id` remains used elsewhere.
  - Temporary-copy checks: `main` single-threaded had one path-length-sensitive
    render failure that also occurred on the baseline control at that temp path;
    `q5-architecture` single-threaded passed all 1021 lib tests. Default
    parallel runs showed pre-existing terminal resource/fork flakiness.
- Changes: removed the 10 helpers plus `flush_pane_notes_checked`, including
  their doc comments and `#[allow(dead_code)]` tags. `grouped_playback_detail_interactive`
  was left untouched because it was not part of the requested 10 removals (it
  retains its existing allow attribute). No other code changed. Diff: 5 files,
  150 deletions.
- Verification on the branch:
  - `cargo check --all-targets`: exit 0, no warnings.
  - `cargo test -- --test-threads=1`: exit 0; lib 1021 passed, 0 failed,
    24 ignored; main binary 10 passed; `duration_terminal` 1 passed; other
    binaries and doc-tests 0 failed.
  - Full output log: `target/remove-dead-functions.log`; pp logs:
    `.pp/runs/oneshot.0r16ux` (check) and `.pp/runs/oneshot.0WdNgC` (test).
  - No new warnings or failures versus baseline, so the removal was committed.
- Left over: none. Report commit is local on the same branch; not pushed or
  merged.
