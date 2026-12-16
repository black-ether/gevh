# Material removed from PLAN.md in D2b (2026-12-16)

Unique historical notes removed while replacing `PLAN.md` with the maintainer-authored roadmap, where the same material was not found in `tasks/archive/` or `docs/`.

## Deferred multi-harness items (old PLAN.md)

> Deferred — Clickable related-activity navigation after correctness evaluation, general recording discovery, Claude reader, profile and session discovery and runtime control.

Related-activity navigation remains on the roadmap under Deferred maintenance; the Claude reader and other harness adapters remain under Future.

## L3 follow-up note (old PLAN.md)

> Future harnesses need explicit path registration and reliable session-end evidence.

## Verification notes (old PLAN.md)

- One integration-target failure on the Linux evaluation host; `tests/duration_terminal.rs` is the only integration target. Reported by evaluation, pre-existing, not investigated here.
- No cross-platform CI: Linux results come from the evaluators' manual runs, so the Windows-only PTY and shell behaviour has no automated Linux coverage.
- Ten shell/PTY tests failed on the Linux evaluation host (`layout_tests` terminal-restore cases, `shell_identity_tests`, `managed::tests::growing_pty`); recorded in the R1.3 task and L4.0e acceptance, not investigated. (Also recorded in `tasks/archive/fix-pty-cross-platform-reliability-1215-2101.md`.)

## Superseded status notes (old PLAN.md)

- T1 — Implemented, pending manual acceptance at the time of the old plan; the scrolling follow-up was closed by user instruction with physical mouse acceptance waived (`tasks/archive/2026-12-14-t1-scrolling.md`). T1 manual acceptance is not recorded as passed.
- L3 — "Done locally, awaiting manual acceptance" (`tasks/archive/2026-12-13-l3.md`); later acceptance is not recorded in the archive.
- L4.2a, L4.2b, L4.3a task records say "awaiting evaluation"; the maintainer has provisionally accepted them through direct discussion and physical smoke testing.
- L4.1a–L4.1e entries said "Implemented, awaiting evaluation"; L4.1 evaluation closed with ACCEPT WITH NON-BLOCKING OBSERVATIONS (`tasks/archive/evl-l4-1g-closeout-1215-2101.md`).
