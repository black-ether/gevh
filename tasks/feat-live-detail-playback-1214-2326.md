# L4.0d — Detail Linking, Live Updates and Playback

- Outcome: (filled in at completion)
- What changed: (filled in at completion)
- How: (filled in at completion)
- Left over: (filled in at completion)
- Binary size: (filled in at completion)

Agent: Coder S
Started: 2026-12-14T23:26:29+08:00
Completed: (pending)

## Plan

1. Audit every read/write of shared session data, the projection, the playback
   clock and the unpinned Detail source in the paths the requirements name
   (`sync_wall`, `seek`, `control_at`, `advance_playback`, `refresh_view_geometry`,
   `default_view_id`/`note_session_input`, `detail_id`/`detail_event_id`,
   `sync_session_views`, `managed::register`, `replace_layout`, `restart_session`).
2. Write the verification tests against unchanged production code: shared updates
   during playback, Execution+Context domains at once, Detail source switching,
   pinned/live Detail, seek forward/back with several views, restart vs seek vs
   replacement reset rules, closing the source view and closing every Session view.
3. Classify every failure (real defect / wrong expectation in a new test / existing
   documented semantic). Correct only demonstrated defects, with the fix confirmed
   by reverting it and watching its test fail.
4. Full regression gate, release build, `bench --dump` comparison, MAP.md, this record.

## Requirements

- [ ] Audit the shared-update, playback and Detail-source paths before editing.
- [ ] New recording data reaches every Session view.
- [ ] A following view advances with incoming activity.
- [ ] A parked view retains its selection and inspection position.
- [ ] Execution and Context views update their respective projections correctly.
- [ ] Hidden Session tabs receive updates without losing their inspection state.
- [ ] Background ingestion does not change the default Detail source.
- [ ] Session data and projections are not duplicated unnecessarily.
- [ ] Forward playback and backward seeking with multiple independent views.
- [ ] Independent Follow states during playback.
- [ ] Selection preservation by activity or occurrence identity where possible.
- [ ] Safe handling of selections outside the currently revealed recording.
- [ ] Restoration of valid selections as activities become available again.
- [ ] Pin identity preservation across seeking.
- [ ] Playback restart and completion behavior.
- [ ] Correct geometry and slot counts in Execution and Context simultaneously.
- [ ] One shared playback clock; no independent playback clocks introduced.
- [ ] Restart, seek and session replacement documented with distinct reset rules.
- [ ] Detail source switching between Session views.
- [ ] Detail mode and selected content remain consistent.
- [ ] Pinned Detail remains associated with its pinned identity.
- [ ] Live Detail follows the latest recorded activity.
- [ ] Background updates and passive rendering never change the default source.
- [ ] Closing the current source view selects a valid, deterministic fallback.
- [ ] Closing all Session views is handled safely.
- [ ] Reopening a Session view restores normal Detail operation.
- [ ] Preserve existing behavioural assertions; no explicit linking controls added.
- [ ] Record what already worked, which defects were found, and what was corrected.
- [ ] Commit verified changes, build the release binary, update this record.

## Original prompt (verbatim)

# L4.0d — Detail Linking, Live Updates and Playback

L4.0c accepted. mark it as done and archive the task file.
Continue from its latest committed checkpoint.

Read the L4.0a–c task records.

## Objective

Verify and complete the interaction between independent Session views and their shared underlying session lifecycle.

Follow the successful L4.0c approach: audit existing behavior, write tests against unchanged production code, and correct only demonstrated defects.

## Shared session updates

Verify that:

- New recording data reaches every Session view.
- A following view advances with incoming activity.
- A parked view retains its selection and inspection position.
- Execution and Context views update their respective projections correctly.
- Hidden Session tabs receive updates without losing their inspection state.
- Background ingestion does not change the default Detail source.
- Session data and projections are not duplicated unnecessarily.

## Recorded playback

Preserve one shared playback clock for the underlying session.

Verify:

- Forward playback and backward seeking with multiple independent views.
- Independent Follow states during playback.
- Selection preservation by activity or occurrence identity where possible.
- Safe handling of selections that are outside the currently revealed recording.
- Restoration of valid selections as activities become available again, according to existing playback semantics.
- Pin identity preservation across seeking.
- Playback restart and completion behavior.
- Correct geometry and slot counts in Execution and Context simultaneously.

Distinguish restarting playback, seeking within the same recording, and replacing the underlying session. Document their respective state-reset rules.

Do not introduce independent playback clocks.

## Detail behavior

Preserve the existing default rule: unpinned Detail follows the most recently interacted Session view.

Verify:

- Switching the interaction source between Session views.
- Detail mode and selected content remain consistent.
- Pinned Detail remains associated with its pinned identity.
- Live Detail follows the latest recorded activity.
- Background updates and passive rendering never change the default source.
- Closing the current source view selects a valid, deterministic fallback.
- Closing all Session views is handled safely.
- Reopening a Session view restores normal Detail operation.

Do not introduce explicit linking controls or a generalized linking framework.

## Verification

Use existing recording fixtures, playback mechanisms, actual input dispatch and rendered output wherever appropriate.

Exercise multiple Session views with different modes, selections, widths, Follow states and visibility.

Preserve existing behavioral assertions.

Record which requirements already worked, which defects were discovered, and what was corrected.

If the known terminal-interruption test fails, record it and perform at most one targeted rerun. Do not reopen that investigation.

## Scope boundaries

No concurrent session registry, workspace server, IPC, new visualization modes, terminal emulator migration or unrelated persistence work.

Complete L4.0d only.

Commit verified changes, build the release binary, update the task record and stop at awaiting evaluation.
