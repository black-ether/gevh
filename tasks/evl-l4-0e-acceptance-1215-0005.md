# L4.0e — Integrated acceptance

- Outcome: pending.
- What changed: pending.
- How: pending.
- Left over: pending.
- Binary size: pending.

Agent: Coder S
Started: 2026-12-15T00:05:00+08:00
Completed: pending

## Plan

1. Reproduce the recorded `managed::register` observation with a test against
   unchanged code: attaching a different live recording keeps the saved
   other-mode position, the Context pan and the pending mapped reveal, so those
   records name slots of the recording that is no longer loaded.
2. Correct only demonstrated defects, with the fix confirmed by reverting it and
   watching its test fail. Keep one reset method per lifecycle operation so the
   table below has one implementation per row.
3. Run the L4.0 contract as an acceptance matrix: existing tests plus the ten
   opt-in tests whose prerequisites are available on this host; record the rest
   as unavailable with the reason.
4. Release binary, `bench --dump` preservation check, PLAN.md / MAP.md / records,
   commits, push, stop at awaiting evaluation.

## Requirements

- [ ] Reproduce the `managed::register` stale-inspection-state observation before correcting it.
- [ ] Consistent reset rules across seek, restart, recorded replacement and live attach; documented as a table.
- [ ] View identity and presentation preferences preserved where appropriate.
- [ ] Selection anchors, saved inspection positions and Context pan never name an unrelated recording.
- [ ] Existing pin and Follow semantics preserved unless a demonstrated defect requires a change.
- [ ] PTY launch-directory collision recorded as a separate maintenance item; not investigated.
- [ ] L4.0 contract verified item by item with evidence.
- [ ] Ten opt-in tests reviewed; applicable ones run once; unavailable prerequisites recorded.
- [ ] Acceptance matrix, limitations, release binary, physical checklist.
- [ ] PLAN.md, MAP.md and task records updated; commits pushed; nothing merged into main.

## Log

1. Reproduction (unchanged code). Two failing tests written before any fix:

   - `app::managed::tests::attaching_a_different_recording_drops_positions_that_name_the_old_one`
     attaches recording `first`, finishes it, gives the view a Context pan (`left = 6`,
     `context_panned`), a saved Execution position (`other_wall`) that names activity
     `stale-activity`, a `wall_anchor` on that identity and a pending `reveal_mapped`,
     then attaches recording `second`. Observed failure:

     ```
     panicked at src\app\managed.rs:380:9:
     assertion `left == right` failed: a Context pan survived the replacement
       left: 6
      right: 0
     ```

     `managed::register` reset `sel`, `slots`, `scroll`, `wall_anchor` and `flow` only, so the
     Context pan, the saved other-mode position (selection, anchor, scroll, Follow) and the
     pending mapped reveal all survived into a different recording. Imported activity IDs can
     repeat across recordings, so a surviving `DetailId::Imported` resolved to a slot of the
     new recording: a saved position that named an unrelated activity.

   - `app::viewport_tests::restarting_the_demo_stream_drops_positions_that_name_the_old_session`
     sets the same positions and calls `restart_session` (the demo's `r` and `s` keys). Observed
     the same failure shape: `a Context pan survived the restart`, `left: 6`, `right: 0`.
     `SessionView::reset_inspection` reset only `sel`, `scroll`, `follow` and `flow.width`, so a
     demo restart kept the pan, the saved other-mode position, the anchor and the mapped reveal.

2. Correction. One method, `SessionView::reset_for_replacement(follow)`, drops `sel`, `slots`,
   `scroll`, `wall_anchor`, `other_wall`, `reveal_mapped`, `left`, `context_panned` and `flow`;
   the caller decides Follow. It replaces `reset_inspection` and is used by all three call sites:
   `managed::register` (keeps each view's current Follow), `App::control_at` restart (`false`)
   and `App::restart_session` (`true`, a live stream keeps following). `managed::register` also
   clears an in-flight Context drag. View identity, display mode and both brick sizes are
   untouched, and pins stay per Detail (cleared by `register` as before).

3. Gate after the correction: `cargo test --offline --all-targets` — lib 272 passed / 0 failed /
   10 ignored, `main` 4, `duration_terminal` 1; `cargo clippy --offline --all-targets --
   -D warnings` and `cargo fmt -- --check` clean. Both new tests pass; both failed against
   unchanged code (logs above).

## Original prompt (verbatim)

# L4.0e — Integrated Acceptance

L4.0d accepted.

Continue from checkpoint `71681d007b917e03c8999eadcdb18b0ed1547ed6` on `l4-0a-session-view-state`.

The branch has already been published to origin.

## Objective

Complete integrated acceptance of L4.0a–d and close the independent Session view milestone.

This is primarily an evaluation and verification assignment, not another architectural refactor.

## Outstanding correction

Investigate the recorded observation that `managed::register` retains recording-specific inspection state across session replacement.

Establish consistent reset rules across:

- Seeking within the same recording.
- Restarting the same recording.
- Replacing the underlying recording.
- Attaching a different live recording.

Preserve view identity and presentation preferences where appropriate, but prevent selection anchors, saved inspection positions and Context pan from referring to an unrelated recording.

Reproduce the defect before correcting it. Preserve existing pin and Follow semantics unless a demonstrated defect requires a change.

Record the PTY launch-directory collision as a separate maintenance item. Do not investigate it during this assignment.

## Integrated verification

Verify the complete L4.0 contract:

- Independent Session view identities and lifecycles.
- Different display modes across panels and tabs.
- Independent selection, scrolling, Follow, brick size and Context pan.
- Correct keyboard and mouse targeting.
- Different panel widths, resizing and zoom.
- Tab closure, recreation and layout persistence.
- Shared session data and projection ownership.
- Live updates with following and parked views.
- Hidden Session tab updates.
- Shared playback clock and bidirectional seeking.
- Recording replacement and restart.
- Default Detail source routing.
- Pinned and Live Detail behavior.
- Independent terminal ownership and shell persistence.
- T1 input-routing regressions.

Review the existing ten opt-in tests. Run applicable tests once where their prerequisites are available. Record unavailable prerequisites rather than undertaking unrelated environment setup.

Use existing fixtures and verification infrastructure. Do not duplicate tests unnecessarily.

## Final deliverables

- Complete L4.0 acceptance matrix with evidence.
- Remaining limitations and deferred issues.
- Release binary.
- Short physical acceptance checklist for the user.
- Updated PLAN.md, MAP.md and task records.
- Final implementation and documentation commits.

Push the completed development branch to origin.

Do not merge into main.

Do not begin module decomposition, L4.1, multi-session registration or workspace-server implementation.

Stop at awaiting evaluation, regardless of whether every verification check passes.
