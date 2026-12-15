# PTY launch-directory collision (maintenance item)

- Outcome: recorded only, not investigated, not scheduled, not fixed. Recorded during L4.0e on request so the observation is not lost with the milestone.
- What changed: nothing.
- How: the observation and the failing output were copied from the L4.0d record and from `src/pty.rs`; no reproduction was attempted.
- Left over: the fix, and any decision about it.
- Binary size: n/a.

Agent: Coder S
Started: 2026-12-15T00:18:00+08:00
Completed: 2026-12-15T00:18:00+08:00

## Observation

`pty::launch_root` names its directory `gevh-<process-id>-<nanoseconds-since-epoch>` under the
OS temporary directory and creates it with `DirBuilder::create`, which fails when the path already
exists. Two shells spawned inside one clock tick therefore collide and the second
`PtyTab::spawn_command` returns `Os { code: 183, kind: AlreadyExists }`.

Observed once, as a test failure rather than a user report:

```
app::shell_identity_tests::closing_a_pane_releases_hidden_owned_shell_and_only_unselected_active_shared_shell
failed with Os { code: 183, kind: AlreadyExists } from spawn_shell
```

One targeted rerun passed, and three later full-suite runs were green. It did not recur during
L4.0e until the suite gained a test that spawned an extra shell. While that version was in place,
two other full-suite runs failed on tests that only need a working launch: the terminal-interruption
test, and `app::close_tests::close_tab_targets_the_focused_pane_when_the_pointer_is_elsewhere`
(`expected a shell in the focused pane`, which is what `split_focused` leaves behind when
`spawn_shell` returns an error). Both passed in isolation, the baseline worktree was green in
three of three runs, and five consecutive runs were green once the extra spawn was removed. Those
two failures are recorded as launch failures, not as evidence for the collision mechanism: the
`io::Error` behind them was not captured.

## Why it is not fixed here

It is pre-existing, unrelated to Session views, and its failure mode in production would be a
failed tab launch rather than a wrong one, so nothing in L4.0 depends on it. L4.0e's instruction
was to record it as a maintenance item and not investigate it during the assignment.

## When it is picked up

Reproduce with two `PtyTab::spawn_command` calls in one test thread without an intervening clock
tick, confirm the `AlreadyExists` error, then fix the naming (for example a retry loop, a
per-attempt counter, or `create_dir` plus `tempfile`-style random suffix) and add the failing test
as its regression. Check `pty::launch_root` callers that assume the directory is fresh.
