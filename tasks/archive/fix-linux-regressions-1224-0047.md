# Q4-P7B-C6 — Linux compatibility and regression closure

## Report

- Outcome: Done, awaiting independent evaluation by Hana. The 49 deterministic baseline failures are resolved; the default-backend suite is green apart from one pre-existing intermittent test (also failing at baseline, see Left over), and the vt100 suite is fully green.
- What changed:
  - Production (commit 7a6da43): two Linux compatibility defects in `src/pty.rs` (below).
  - Tests (commits 341ea97, e069252, 1009d4b, f027bd4): platform-assumption corrections in layout, codex-monitoring, managed, notepad-paste, resource, shell-identity, terminal-recording, viewport and playback tests, plus `tests/duration_terminal.rs`. No assertion was weakened to force green; every change either establishes the condition the test actually needs (deterministic wait, distinct fixture shell, explicit platform gate) or aligns an expectation with an already-accepted invariant.
- How: baseline-first per-binary bounded runs, isolation reproduction for every failure, root-cause probes (python-pty probes of dash/PTY semantics, in-test screen/status probes), then corrections grouped by demonstrated root cause.
- Verification: see Verification section. Final implementation revision before this record: f027bd47cbd22cd9ff480a440ad88e5f5b0b1898.
- Left over:
  - `app::terminal_paste_tests::blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input` is intermittently failing both at baseline 69f12c3 (3 of 4 isolation runs) and at the C6 revision (failed the final full default run; passed other full runs and the vt100 run). Pre-existing timing/concurrency flake in the C5b recorder/delivery area — a `recording_gap` record appears intermittently during the 8 MiB blocked paste. Not a C6 regression; not force-fixed, because the recorder queue mechanism belongs to the accepted C5b/C5b-C1 work awaiting evaluation.
  - `cargo clippy --all-targets -- -D warnings` fails at baseline and at C6 with an identical set of 57 pre-existing errors (none in files touched by C6); `cargo fmt -- --check` reports the same 115 pre-existing diff hunks at baseline and at C6 (the 3 hunks in a C6-touched test file pre-date C6). Neither was introduced or worsened by C6; fixing repo-wide lint/format debt is out of C6 scope.
  - Windows and macOS runtime behaviour is NOT verified by this task (Linux only). Windows verification commands are listed at the end.

## Entry

- Agent: Ether (Muse subagent)
- Started: 2026-12-24T00:47:50+08:00 (assignment start; first attempt paused on an execution-risk notice)
- Completed: 2026-12-24T01:31:55+08:00
- Authorisation: Jojo, 2026-12-24 00:49 CST, verbatim: "Go ahead — read, build and test the gevh clone at 69f12c3" — authorises reading, running git inside, and building/testing with Cargo the clone of black-ether/gevh despite the execution-risk notice that stopped the first attempt.
- Baseline revision (verified before implementation): 69f12c31f74ab54e2369391adb82c8cfb8451252 on branch q3-terminal-recording, clean tree.
- Implementation revision: f027bd47cbd22cd9ff480a440ad88e5f5b0b1898 (local commits 7a6da43, 341ea97, e069252, 1009d4b, f027bd4 on top of baseline; this record is committed separately). No push, no merge.
- References: Q4-P7B-EVALUATION.md and Q4-P7B-C5B-E1.md are NOT present as files in this repository (searched the repo tree at baseline and ~/workspace); their content is known only through summaries inside archived Q4-P7B correction records. Recorded plainly; no contents invented.
- C5b D1/D2 presence check: PRESENT in baseline. C5b-E1's D1/D2 were corrected by Q4-P7b-C5b-C1 in commit d3d4fb6 ("fix: contain terminal resources and record unknown input evidence"), which is in the baseline history, with archived record tasks/archive/fix-terminal-resources-1223-2142.md. C6 did not absorb or redo them.

## Environment (baseline)

- Linux htch-runtime 7.0.0-58-generic x86_64 (4 cores, ~1.5 CPU quota), rustc/cargo 1.100.0, running as root.
- Shells present: bash, sh (dash as /bin/sh), dash, zsh. Absent: fish, pwsh, powershell.
- Default shell detection in the test harness resolves to /bin/sh (an ancestor process is sh; SHELL unset) — this is what exposes the PS1 defect below.

## Baseline inventory (default backend, alacritty; per-binary bounded runs, cargo exit codes, full logs in scratch)

- lib (gevh-0ba84ead): 972 passed, 48 failed, 24 ignored, exit 101, 170.55s
- bin gevh: 10 passed, 0 failed
- bench: 0 tests; inspect: 0 tests
- tests/duration_terminal: 0 passed, 1 failed (WouldBlock in Terminal::resize)
- Total: 49 failing tests. No hangs (the C5b paste hang did not recur).
- Every failure was reproduced in isolation before classification (the 39 "shell never settled" failures, the 9 others, and duration_terminal).

## Root-cause classification

### G1 — Production compatibility defect (pre-existing, not a Q4 regression): sh/dash/ash prompt suppressed
39 failures ("the shell never settled" with a completely blank screen) across detached, shell-identity, tab-interaction, resource-lifecycle, terminal-replace-confirmation and terminal-recording tests. Root cause: `PtyTab` spawn set `PS1=""` for sh/dash/ash, intending the shell to fall back to its default prompt. A set-but-empty PS1 is honoured literally: dash prints no prompt at all. Demonstrated outside gevh with a python-pty probe: dash with PS1="" emits nothing at startup; with PS1 unset it emits its prompt. Present since the initial prototype commit c11c03e (git log -S), so pre-existing, exposed on Linux whenever the default shell is sh/dash. Fix (production): remove PS1 from the child environment (`env_remove`) instead of setting it empty; the bash-escape leak the original code guarded against is still prevented. This also fixes real interactive use: a gevh sh/dash tab previously showed no prompt.

### G2 — Production compatibility defect: config detection treats ENOTDIR as "configured"
1 failure (`pty::environment_tests::allocation_failure_is_reported_without_managed_or_temp_fallback`). `configured()` treated any ai.toml read error other than NotFound as an existing configuration. On Unix, reading `<home-file>/.config/gev/ai.toml` fails with NotADirectory, so a plain-file HOME was silently treated as configured and the managed-root allocation error the test requires never occurred. Fix (production): NotADirectory is treated like NotFound (no readable ai.toml); allocation then fails and is reported, as the test expects.

### G3 — Platform-dependent test fixture defect: fixture shell identical to default
3 layout failures (`terminal_tabs_remember_which_shell_they_run`, `each_panel_restores_its_own_shell_type`, `closing_a_shell_before_saving_removes_only_that_tab`). Non-Windows `other_shell()` hardcoded /bin/sh, which IS the detected default on this Linux host, so the "two shell types" were one. Fix: pick the first installed shell (bash/zsh/sh) that differs from the detected default, with an explicit expect message. Related: `an_unavailable_saved_shell_is_reported_not_replaced` asserted the rendered text contains "missing.exe" while its own non-Windows fixture path is ".../missing"; the assertion now uses the fixture's file name on both platforms.

### G4 — Outdated test expectation (superseded by accepted Q4-P7b-C2)
1 failure (`codex_monitoring_tests::closing_final_external_session_tab_does_not_kill_harness_or_rebind_on_discovery`). It expected closing the final Session view to delete the workspace record and mark the recording removed. C2 (commit 48bb14e) deliberately changed that invariant — closing a view never deletes the record — and updated close_tests accordingly, but missed this test. Updated to C2 semantics: record retained with the same identity, dependents purged, no tab recreated by discovery, harness file untouched. (Demonstrated regression evidence against C2 was considered and rejected: C2's record and its own updated tests show the change was intentional and accepted.)

### G5 — Platform-dependent test expectation: Linux PTY hangup ends the reader at leader exit
1 failure (`pty::resource_tests::detached_reader_retains_reservation_until_descendant_exits`). The test expects the detached reader to keep its resource reservation until a slave-holding descendant exits. Demonstrated by python-pty probe on Linux: when the PTY session leader exits, the kernel hangs up the terminal and master reads return EIO immediately, even though the descendant survives and still holds the slave (it completed and wrote its output file, but nothing more can be read from the master). The reader therefore legitimately ends and releases the reservation on Linux. The strict retention assertions are now explicitly gated to non-Linux Unix (e.g. macOS, where master reads block until all slave descriptors close); Linux still asserts bounded termination (<3s) and eventual release via wait_for_empty.

### G6 — Timing/concurrency fixture defect: pasted command racing async delivery and shell line editors
- `managed::tests::growing_pty`: the test sent a bare Esc keypress to a pane that already showed the shell (verified: kind was Shell before the Esc), so the Esc was forwarded to the PTY. dash's interactive line editor holds Esc as a pending meta prefix and consumes the next byte; the later pasted "echo PTY_READY" executed as "cho" (measured on the terminal screen and via input-status probes: Esc op written, 1 byte). cmd.exe absorbs a lone Esc, hiding this on Windows. Fix: removed the no-op Esc send; all assertions unchanged.
- `notepad_paste_tests::closed_destination_disables_paste_without_redirecting`: the test terminated the destination immediately after an accepted paste and then required the delivered paste in the recording. Since C5b, delivery is asynchronous and termination cancels queued operations, so the recording legitimately had no input record. Fix: the test now waits for `wait_for_input_idle` (deterministic condition, not a sleep) before terminating.
- `terminal_recording_tests::recorder_failure_...`: the injected recorder failure fires on the first write after 2 records; how many records startup output forms depends on host chunking (ConPTY emits several chunks, a POSIX shell may emit its prompt as one), so on Linux the threshold was never reached. Fix: the test drives an additional marker round-trip (paste_and_wait) before expecting the Incomplete status.

### G7 — Platform-dependent fixture assumption: POSIX prompt shares the output line
5 tests (`shell_identity` ENV_A line check and SELECTION_DONE wait, `viewport` ZOOM_BACKGROUND wait, `playback` GEVH_PLAYBACK_OK wait, `terminal_recording` run_marker, plus the latent H12_ROUTED check). When a POSIX shell reads queued commands from its input buffer, it may not print a prompt+echo per command, so command output can share a line with the prompt (measured screens: "# ENV_A:alpha", "# SELECTION_DONE"). Exact whole-line equality assertions therefore fail or flake under load on Linux, while cmd.exe's layout satisfied them on Windows. Fix: marker checks accept a line ending with the marker while excluding the echoed command line itself (which starts with "echo"); the underlying behaviour assertions are unchanged.

### G8 — Environmental prerequisite in a test: crossterm size query needs a live terminal
1 failure (`tests/duration_terminal`): `Terminal::resize` on a Fixed viewport calls the crossterm backend's `size()`, which on Unix interrogates the host terminal (ANSI 18t) and fails with WouldBlock in a headless test process, even though the backend writes to an in-memory buffer. Fix: the test creates a fresh Terminal per size over the same byte stream; all SGR assertions on the emitted stream are unchanged.

### Remaining intermittent failure (pre-existing, not C6)
`terminal_paste_tests::blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input` — see Left over. Demonstrated at baseline in a worktree at 69f12c3: 3 of 4 isolation runs failed with the same recording_gap assertion. Classification: timing/concurrency defect in the C5b recorder/delivery area, pre-existing, intermittent (passed the baseline full run, one C6 full run and the C6 vt100 run; failed other runs at both revisions).

## Implementation summary (commits on q3-terminal-recording, local only)

- 7a6da43 fix: restore POSIX shell prompt and config detection on Linux — src/pty.rs only (G1, G2).
- 341ea97 test: correct Linux platform assumptions in Q4 regression tests — layout fixtures (G3), codex expectation (G4), resource-test Linux gate (G5), duration_terminal (G8), managed Esc removal and notepad delivery wait (G6).
- e069252 test: correct POSIX prompt layout and recorder chunking assumptions — ENV_A / SELECTION_DONE (G7), recorder trigger (G6).
- 1009d4b test: tolerate POSIX prompt sharing an output line in shell markers — viewport ZOOM_BACKGROUND, shell-identity H12_ROUTED (G7).
- f027bd4 test: tolerate POSIX prompt sharing an output line in marker waits — playback GEVH_PLAYBACK_OK, recording run_marker (G7).

Files touched: src/pty.rs; src/app/{layout_tests,codex_monitoring_tests,managed,notepad_paste_tests,shell_identity_tests,terminal_recording_tests,viewport_tests,playback_tests}.rs; src/pty/resource_tests.rs; tests/duration_terminal.rs; this record. No production behaviour changed beyond G1/G2.

## Verification (all cargo runs --jobs 1, one build at a time, bounded per-binary timeouts, full logs retained in ~/workspace/scratch/gevh-c6-baseline, gevh-c6-after, gevh-c6-vt100)

- Focused: every baseline failure re-run in isolation after its fix — all pass; the three G6/G7 deterministic cases pass 3/3 in isolation.
- Full default-backend suite at f027bd4 (lib + bins + integration, per-binary): lib 1019 passed / 1 failed / 24 ignored (exit 101) — the one failure is the pre-existing intermittent blocked_delivery test above; bin gevh 10/0; bench 0; inspect 0; duration_terminal 1/0. A full run at e069252 was lib 1020/0. Doctests: 0 tests, exit 0.
- Full vt100-backend suite at f027bd4 (`--no-default-features --features vt100`): lib 1013 passed / 0 failed / 24 ignored; bin gevh 10/0; bench 0; inspect 0; duration_terminal 1/0. Fully green.
- `cargo clippy --all-targets -- -D warnings`: exit 101 with 57 errors — byte-identical error set at baseline 69f12c3 (verified in a baseline worktree); none in C6-touched files. Pre-existing.
- `cargo fmt -- --check`: exit 1 with 115 diff hunks — identical count at baseline; C6 edits added no new hunks (the two initially introduced were corrected before commit).

## Windows verification commands (for the owner; not run here)

From the repository root on Windows, at f027bd4 (plus the record commit):
- `cargo test --all-targets --jobs 1` (default alacritty backend)
- `cargo test --no-default-features --features vt100 --all-targets --jobs 1`
- `cargo clippy --all-targets -- -D warnings` (expect the pre-existing 57-error set unless the owner's toolchain differs)
- `cargo fmt -- --check`
- Spot-check the G1 fix interactively: open a tab running Windows PowerShell/cmd as usual (unaffected), and if WSL is used, a /bin/sh tab should show its prompt.

## Requirements checklist

- [x] Baseline default-backend suite on Linux, --jobs 1, bounded, full logs, cargo exit codes
- [x] Failure inventory + isolation reproduction + environment record
- [x] Root-cause classification with evidence
- [x] Corrections for demonstrated defects only; no weakened assertions/sleeps/skips
- [x] Focused regression tests per correction
- [x] Full default-backend suite after
- [x] Full vt100-backend suite after
- [x] cargo fmt --check and clippy (results above; both pre-existing-dirty at baseline, unchanged by C6)
- [x] Windows verification commands provided; no Windows/macOS claims
- [x] Record completed, archived, committed locally; no push/merge

## Original prompt (verbatim, condensed heading only — full text in assignment)

Q4-P7B-C6 — Linux compatibility and regression closure. Resolve B5: Linux compatibility and regression failures (original evaluation: 44 Linux test failures + one hanging PTY paste test; C5b resolved the paste hang, shell-settle and related failures remain). Establish baseline, classify by demonstrated root cause, implement corrections, verify default + vt100 suites, fmt/clippy, no push/merge, leave awaiting Hana's independent evaluation.
