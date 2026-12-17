# fix-detail-copy-header-progress

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18 02:18:11 CST +0800
- Completed: 2026-12-18 02:24:24 CST +0800

## Report

- Outcome: done.
- What changed: Collapsed Metadata Detail Copy now keeps the visible compact Detail header (`#8 Progress  done` style), timing rows such as `Duration · 959 ms`, and session/live progress such as `Session · 8/350 (2%) · 00:00:04 / 00:20:11` ahead of the semantic body.
- How: Detail Copy derives the summary from existing execution presentation helpers (`title`, `timing`, `execution_timing`, `session_progress`/live progress) for the target pane's current activity or Context occurrence, while still omitting internal IDs, source paths, evidence sections and raw metadata unless Metadata is expanded.
- Verification: Focused `app::content_access_tests` (19 passed) and `session::content_tests` (13 passed); `cargo fmt --all -- --check`; `cargo clippy --all-targets -- -D warnings`; `git diff --check`. Added a recorded-fixture expected-output test for the visible header, duration and session progress lines.
- Left over: none.

## Prompt

you've removed too much, keep these 
#8 Progress  done
Duration · 959 ms
Session · 8/350 (2%) · 00:00:04 / 00:20:11

## Requirements checklist

- [x] Determine where the requested Detail header, duration, and session progress lines belong in collapsed Metadata copy.
- [x] Keep them without reintroducing excluded internal metadata.
- [x] Add focused regression tests.
- [x] Run focused tests, formatting and strict Clippy.
- [x] Commit locally; do not push or merge.

## Report

- Outcome:
- What changed:
- How:
- Verification:
- Left over:
