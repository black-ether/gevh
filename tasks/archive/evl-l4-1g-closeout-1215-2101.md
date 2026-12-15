# L4.1 — Evaluation Close-out

- Agent: Coder S
- Started: 2026-12-15T21:01:14+08:00
- Completed: 2026-12-15T21:15:40+08:00

## Report

- Outcome: done — required corrections applied, both independent evaluations archived and dispositioned; verification gate passed; nothing merged and L4.2 not started.
- What changed: fixed `TabStrip::retain` neighbor fallback, cleared obsolete `pending_shells` on layout replacement, validated pinned Input targets through the shared projection lookup, corrected the L4.1f record's PTY classification/evidence limitations, corrected MAP.md and source comments, and documented preset inspection reset with workspace-resource preservation. Archived both L4.1g evaluation reports and recorded deferred findings in future task records.
- How: focused regressions for each code fix plus one final verification gate (`cargo fmt -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `cargo build --release`). The first gate run exposed an obsolete context test expectation for vanished Input pins; it was updated to the corrected NB-4 contract and the final gate passed once.
- Left over: deferred observations are recorded in the four `tasks/current/` records listed below; ten `#[ignore]` opt-in tests remain unrun with unchanged prerequisites; no interactive run.
- Binary size: not applicable (no dependency or large feature).

## Requirements

- [x] Correct Ether NB-1: make `TabStrip::retain` use the documented neighboring-tab fallback; add a focused regression.
  - Where: `src/app/tab_strip.rs`, `TabStrip::retain`; `src/app/tab_strip.rs` test `retain_removes_active_with_the_same_neighbor_fallback_as_remove`.
  - Evidence: targeted `cargo test --lib app::tab_strip` 14 passed; final gate 333 lib passed / 0 failed.
- [x] Correct Ether NB-2: clear obsolete pending terminal reservations during accepted layout replacement; add a focused regression.
  - Where: `src/app/persist.rs`, `replace_layout` clears `self.win.pending_shells`; `src/app/layout_tests.rs` test `built_in_layout_replacement_drops_obsolete_pending_shell_reservations`.
  - Evidence: targeted test 1 passed; final gate 333 lib passed / 0 failed.
- [x] Address Ether NB-4: validate pinned input targets consistently, preserving playback's existing waiting semantics; add a focused regression.
  - Where: `src/app/detail.rs`, `resolve_target` delegates to `target_event_index`; `src/app/session_target_tests.rs` test `a_pinned_input_stops_resolving_when_its_projection_slot_disappears`; `src/context/tests.rs` `later_sampling_shifts_slots_without_retargeting_input_or_pin` updated from the pre-fix retained-pin expectation to the corrected cleared-pin contract.
  - Evidence: targeted new regression 1 passed; targeted playback test `seek_clamps_both_walls_and_keeps_input_pin_by_source` 1 passed; `pins_remain_correct_across_playback_seek_and_restart` and `a_pinned_detail_keeps_its_identity_across_sources_and_seeks` passed in the final gate, confirming playback waiting is preserved; final gate 333 lib passed / 0 failed.
- [x] Correct the L4.1f verification record's PTY failure classification and evidence limitations.
  - Where: `tasks/archive/evl-l4-1f-acceptance-1215-2011.md` Report, Final verification, and Outstanding defects.
  - Evidence: classification now distinguishes the new L4.1d.2 `detached_tests::wait_quiet` settle-flake pattern (pre-existing mechanism, first observed during L4.1e) from the recorded L4.0e `shell_identity_tests` flake; notes the overwritten first-run log, the invalid `targeted-rerun.log`, valid rerun logs, missing exit-code evidence and Windows-only gate evidence.
- [x] Correct inaccurate MAP.md clauses and source comments identified by Hana; keep MAP.md concise.
  - Where: `MAP.md` (direct `ui` mutation, shared type names, placeholder retirement/run-scoped retention, monitored fallback/demo resurrection, tab-close-terminates vs panel/layout detach, `ShellId` ownership location, monitored-gated polling, preset reset); `src/app/workspace.rs` L4.2 comments; `src/app/managed.rs` module doc.
  - Evidence: `MAP.md` remains 115 lines; comment-only source edits compile and pass Clippy/final gate.
- [x] Document that applying a layout preset replaces inspection views and pins while preserving workspace resources.
  - Where: `MAP.md` layout invariant; `src/app/persist.rs` `replace_layout` comment; `docs/TERMINAL.md`; `README.md`.
  - Evidence: docs/comment changes present in diff; no production behavior changed beyond NB-2 pending-reservation cleanup.
- [x] Preserve the approved terminal policy: closing a Terminal tab terminates it; closing a panel or replacing a layout detaches its terminals.
  - Where: terminal logic untouched; policy stated in `MAP.md`, `docs/TERMINAL.md`, `README.md`.
  - Evidence: final gate passed `built_in_layout_replacement_detaches_pane_shells_and_keeps_shared_shells`, `panel_closure_detaches_every_terminal_in_the_panel`, `explicit_termination_removes_only_the_target_terminal`, and `layout_replacement_detaches_old_processes_and_spawns_fresh_slots`.
- [x] Record deferred observations in the appropriate task records.
  - Where: `tasks/current/feat-l4-2-multi-session-policy-1215-2101.md`, `tasks/current/feat-layout-inspection-bindings-1215-2101.md`, `tasks/current/refactor-encapsulation-cleanup-1215-2101.md`, `tasks/current/fix-pty-cross-platform-reliability-1215-2101.md`; disposition table below.
  - Evidence: all five deferred groups mapped to a record; no deferred item implemented.
- [x] Run targeted regression tests for the corrections, followed by one final verification gate; do not repeatedly rerun full suites for a green result.
  - Where: targeted `app::tab_strip`, layout reservation test, Input pin test, playback input-pin test, then one final gate.
  - Evidence: final gate: `cargo fmt -- --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `cargo test --all-targets` exit 0 (lib 333 passed / 0 failed / 10 ignored of 343; main 4 passed; duration_terminal 1 passed; bench/inspect 0); `cargo build --release` exit 0. The earlier gate run's single failure was the stale context test expectation, fixed before the final gate.
- [x] Archive both independent evaluation reports and document the disposition of their findings.
  - Where: `tasks/archive/l4-1g-evaluation/Ether-REPORT.md` (SHA-256 `16a0c374c589ed572e8f95b4b61fd694654b1de1a265ab3c82973735d84b96c7`), `tasks/archive/l4-1g-evaluation/Hana-L4.1g-EVALUATION.md` (SHA-256 `f7e6e4ed023f8af370013b94f8d492ecead8708db50b41d2e88df3236799dd3e`), disposition below.
  - Evidence: archived copies hash-identical to the supplied reports.
- [x] Commit and push; report the final revision and stop. Do not begin L4.2 or introduce further architectural restructuring.
  - Where: implementation commit `a7c834e` on `l4-1a-session-ownership`; this push-status record update follows it.
  - Evidence: `git push origin l4-1a-session-ownership` exit 0 (`a861922..a7c834e`); working tree clean after the push-status commit.

## Disposition of independent evaluation findings

Reports evaluated `a861922` and returned ACCEPT WITH NON-BLOCKING OBSERVATIONS.

| Finding | Disposition |
|---|---|
| Ether NB-1 `TabStrip::retain` fallback | Corrected with focused regression (`src/app/tab_strip.rs`). |
| Ether NB-2 `replace_layout` pending reservations | Corrected with focused regression (`src/app/persist.rs`, `src/app/layout_tests.rs`). |
| Ether NB-3 monitored removal fallback / demo resurrection | Deferred to L4.2 record `tasks/current/feat-l4-2-multi-session-policy-1215-2101.md`; current behavior documented in `MAP.md`. |
| Ether NB-4 pinned `DetailId::Input` validation | Corrected through `target_event_index` with focused regression; playback waiting semantics preserved and verified. |
| Ether NB-5 `Discovery.enabled` / failed registration | Deferred to L4.2 record; discovery gating, failed-registration handling and seen-marking captured. |
| Ether NB-6 L4.1f flake wording/evidence | Corrected in `tasks/archive/evl-l4-1f-acceptance-1215-2011.md`. |
| Ether NB-7 gate evidence limits | Documented in the L4.1f record; Windows-only/cross-platform gate limitation recorded in the PTY maintenance record. |
| Ether NB-8 unreachable restore branch | Deferred to cleanup record `tasks/current/refactor-encapsulation-cleanup-1215-2101.md`. |
| Hana A1 monitored/current global policy hub | Deferred to L4.2 record. |
| Hana A2 monitored removal fallback and demo resurrection | Deferred to L4.2 record; behavior stated in `MAP.md`; decision preserved. |
| Hana A3 legacy `pane::Kind` operations | Deferred to L4.2 record. |
| Hana A4 test-only shared-shell model | Deferred to cleanup record. |
| Hana A5/A6 conventional encapsulation and derived state | Deferred to cleanup record; discovery-related items carried in L4.2 record. |
| Hana §2 layout/preset resets bindings and pins | Current behavior documented (`MAP.md`, `README.md`, `docs/TERMINAL.md`, `persist.rs`); preserving bindings deferred to future design record `tasks/current/feat-layout-inspection-bindings-1215-2101.md`. |
| Hana §3 L4.2 single-reader "one place" comments | Corrected in `src/app/workspace.rs` and `src/app/managed.rs`; six-gate scope recorded in L4.2 record. |
| Hana §5 MAP.md wording/omissions | Corrected in `MAP.md`: direct `ui` writes, shared `DetailId`/`Mode` naming, placeholder retirement/run-scoped retention, monitored fallback/demo resurrection, tab-close-terminates exception, `ShellId` location in `app.rs`, monitored-gated polling, preset reset. |
| Hana terminal policy decision | Preserved: Terminal-tab close terminates; panel close and layout replacement detach; documented in `MAP.md`, `README.md`, `docs/TERMINAL.md`. |
| Cross-platform PTY reliability / Windows-only gate | Deferred to separate maintenance record `tasks/current/fix-pty-cross-platform-reliability-1215-2101.md`. |

## Files touched

- `src/app/tab_strip.rs`, `src/app/persist.rs`, `src/app/detail.rs`, `src/app/workspace.rs`, `src/app/managed.rs`
- `src/app/layout_tests.rs`, `src/app/session_target_tests.rs`, `src/context/tests.rs`
- `MAP.md`, `README.md`, `docs/TERMINAL.md`
- `tasks/archive/evl-l4-1f-acceptance-1215-2011.md`
- `tasks/archive/l4-1g-evaluation/Ether-REPORT.md`, `tasks/archive/l4-1g-evaluation/Hana-L4.1g-EVALUATION.md`
- `tasks/archive/evl-l4-1g-closeout-1215-2101.md` (this record)
- Deferred records under `tasks/current/`: `feat-l4-2-multi-session-policy-1215-2101.md`, `feat-layout-inspection-bindings-1215-2101.md`, `refactor-encapsulation-cleanup-1215-2101.md`, `fix-pty-cross-platform-reliability-1215-2101.md`.

## Original prompt (verbatim)

# L4.1 — Evaluation Close-out

Both Hana and Ether independently evaluated `a861922` and returned ACCEPT WITH NON-BLOCKING OBSERVATIONS.

Read both evaluation reports.

## Required corrections

1. Correct Ether NB-1: make TabStrip::retain use the documented neighboring-tab fallback. Add a focused regression.
2. Correct Ether NB-2: clear obsolete pending terminal reservations during accepted layout replacement.
3. Address Ether NB-4: validate pinned input targets consistently, preserving playback's existing waiting semantics.
4. Correct the L4.1f verification record's PTY failure classification and evidence limitations.
5. Correct inaccurate MAP.md clauses and source comments identified by Hana. Keep MAP.md concise.
6. Document that applying a layout preset replaces inspection views and pins while preserving workspace resources.

## Deferred

Record the remaining observations in the appropriate task records:

- Monitored-session fallback and demo resurrection: L4.2.
- Discovery gating, failed-registration handling and seen-marking: L4.2.
- Preserving inspection bindings across layout replacement: future layout/workspace design.
- Test-only shared-terminal cleanup and broader encapsulation: defer.
- Cross-platform PTY reliability: separate maintenance task.

Preserve the approved terminal policy: closing a Terminal tab terminates it; closing a panel or replacing a layout detaches its terminals.

## Verification

Run targeted regression tests for the corrections, followed by one final verification gate.

Do not repeatedly rerun full suites to obtain a green result.

Archive both independent evaluation reports and document the disposition of their findings.

Commit and push. Report the final revision and stop.

Do not begin L4.2 or introduce further architectural restructuring.
