# fix-window-adoption-invalidation (Q4-P2a-C1)

Agent: DeepSeek-V4.1-Flash-1214 (pi coding agent)

Started: 2026-12-21 12:58:21 +0800
Completed: 2026-12-21 13:01:44 +0800

## Report

- Outcome: done.
- What changed: `src/session/codex.rs` `State::round()` now sets `reconcile_dirty` only when it actually adopts a window (`self.window` is absent and the record supplies a window) before assigning `self.window`, preserving existing window adoption rules. Added two permanent regression tests in `src/session/codex_tests.rs`: the four-record usage-window probe (`usage_window_adoption_revokes_inferred_command_parent`) and round adoption after compaction with no current window (`round_window_adoption_after_compaction_revokes_inferred_command_parent`). Both compare full eager/gated fingerprints after every record, assert inferred parent assignment, revocation and retention, and compare finalized fingerprints.
- How: Smallest local correction at the missing invalidation site; no centralized assignment, matching, precedence or finalization changes. Inspected all three `State` window assignment sites: `round()` (line 905) invalidates on actual adoption; `response_item` (line 1248) already invalidates when it adopts a supplied window; `compacted` (line 1414) is covered by the unconditional `reconcile_dirty = true` at the start of compaction.
- Verification: Against the uncorrected baseline, both new tests failed: `usage_window_adoption_revokes_inferred_command_parent` at `usage-window row 2` (record 3) and `round_window_adoption_after_compaction_revokes_inferred_command_parent` at `compaction-window row 3` (record 4), each from an eager/gated snapshot mismatch. After the correction both pass, including explicit parent-state assertions (both assign `call-a` inferred after record 2, both revoke after record 3, both retain no parent after record 4, both remain equivalent after finalization). Retained Codex equivalence suite: 7 passed, 2 ignored (env-gated probes). `session::tests::`: 34 passed. Focused hierarchy command/correlation tests: 5 passed. Q4-P1 and Q4-P2a code paths are otherwise unchanged; no new reconciliation path was added except the required pass when `round()` actually adopts a window while commands exist. Additional reconciliation-call counts were not separately instrumented; no broad performance rerun was performed.
- Left over: Env-gated reference/fingerprint tests were not run (they were not required); additional reconciliation-call counts were not measured; no push or merge performed.

## Requirements checklist

- [x] Ensure actual window adoption through `round()` invalidates command reconciliation
- [x] Permanent regression test reproducing the four-record probe with eager/gated equivalence after every record
- [x] Verify inferred parent assigned after record 2, revoked after record 3, retained revoked after record 4, finalization equivalent
- [x] Cover window adoption through `round()` following compaction with no current window
- [x] Confirm regression tests fail against uncorrected implementation and pass after correction
- [x] Run retained eager/gated equivalence, focused Codex ingestion/window/compaction/command correlation tests
- [x] Inspect all three window assignment sites for consistent invalidation
- [x] Preserve Q4-P1 and Q4-P2a performance improvements; report additional reconciliation calls if readily measurable
- [x] Local commit with exact SHA

## Original prompt

# Q4-P2a-C1 — Window adoption invalidation

Repository: `black-ether/gevh`
Branch: `q3-terminal-recording`
Baseline: `cb67b9b7820e3c8118433f222a2968c1db7fa84a`

Follow AGENTS.md.

Independent evaluation Q4-P2a-E1 returned Not-yet with one blocker. All other reconciliation dependencies were verified.

## Blocker

`codex::State::round()` at `codex.rs:902` can adopt a window without setting `reconcile_dirty`:

```rust
if self.window.is_none() {
    self.window = window.clone()
}
```

This is reachable through:

- `token_usage_record` carrying `window_id`.
- Round creation following compaction that leaves `self.window = None`.

The resulting window change can invalidate existing inferred command parents, but gated reconciliation does not run.

Finalization masks the discrepancy through its unconditional reconciliation pass.

## Correction

Ensure actual window adoption through `round()` invalidates command reconciliation.

Prefer the smallest local correction. Centralize window assignment only if doing so is simpler and preserves existing behavior.

Do not change window adoption rules, reconciliation matching, precedence or finalization semantics.

## Permanent regression tests

Reproduce Hana's four-record probe:

1. Tool call `call-a`, script `alpha`, turn `t1`.
2. Command completion, script `alpha`, window `w1`.
3. `token_usage_record` carrying `window_id: "w2"`.
4. Unrelated `token_count` record.

Verify eager and gated equivalence after every record.

Specifically verify:

- Both assign the inferred parent after record 2.
- Both revoke the parent after record 3.
- Both retain the revoked state after record 4.
- Finalization remains equivalent.

Also cover window adoption through `round()` following compaction with no current window.

Confirm the regression tests fail against the uncorrected implementation and pass after correction.

## Verification

- Run retained eager/gated equivalence tests.
- Run focused Codex ingestion, window/compaction and command correlation tests.
- Inspect all three window assignment sites for consistent invalidation.
- Preserve Q4-P1 and Q4-P2a performance improvements.

No broad performance rerun is required. Report any additional reconciliation calls introduced by the correction if readily measurable.

## Constraints

- All Cargo compilation uses `--jobs 1`.
- Reuse the main target directory.
- No additional worktrees or target directories.
- No candidate indexing yet.
- No unrelated refactoring.
- No new dependencies.
- Do not read or modify PLAN.md or MAP.md.
- Do not push or merge.

Commit locally and report exact SHA, correction, regression results and remaining limitations.
