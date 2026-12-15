# Cross-platform PTY reliability — maintenance

- Agent: Coder S
- Started: 2026-12-15T21:01:14+08:00
- Status: deferred — separate maintenance task, not started

Recorded during the L4.1 evaluation close-out. Sources: `tasks/archive/evl-l4-1g-closeout-1215-2101.md`, `tasks/archive/evl-l4-1f-acceptance-1215-2011.md`, and the archived L4.1g reports in `tasks/archive/l4-1g-evaluation/`.

## Deferred observations

- **Known PTY launch/settle flakiness under load.** `detached_tests::wait_quiet` ("the shell never settled", new in L4.1d.2, pattern reproduced at baseline in `shell_identity_tests`) and `shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` (recorded at L4.0e) both pass in isolation. The launch-directory collision is tracked in `tasks/archive/fix-pty-launch-collision-1215-0018.md`.
- **Cross-platform verification gap.** L4.1f gate evidence is Windows-only; the independent Linux VM reproduced baseline-identical PTY settle failures and confirmed fmt/clippy/build/dumps, not a green cross-platform suite. No CI workflow exists at this revision.
- **Gate log evidence.** Past gate logs record `Finished ...` lines rather than command exit codes; the L4.1f record now states that limitation.

## Requirements (not started)

- [ ] Investigate deterministic PTY readiness/settle and the launch-directory collision.
- [ ] Establish cross-platform PTY test coverage and record command exit codes in gate evidence.
- [ ] Keep the approved terminal policy unchanged while improving reliability.
