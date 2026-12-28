Agent: pi
Start time: 2026-12-27 00:53:04 +0800
End time: 2026-12-27 00:56:58 +0800

- Outcome: Opening Discover is slow because the Codex catalog synchronously fully imports and projects every on-disk rollout just to populate round counts; on this machine that is 122 files / 231 MB and about 4.2-5.0 s release time. The GEV catalog path itself is fast (~5 ms on local sessions).

## Requirements checklist

- [x] Identify what makes opening the Discover tab slow
- [x] Measure the contributing paths with comparable evidence

## What changed

No production code changes (investigation only). Task record only.

## How

Inspected Discover catalog loading (`src/app/catalog.rs`) and measured the actual work against the local session roots using a temporary release-mode scratch binary (removed after measurement):

- `load_codex` calls `recording_round_count("codex", &path)` for every disk-only row. That helper calls `crate::session::import(adapter, path)` and then `session.access().info().round_count`.
- `session::import` parses every line and payload of the rollout, and `access().info()` initializes the semantic projection. Both happen synchronously inside `open_discover_menu`/`select_discover_harness` on the UI thread before the popup renders.
- Measured local Codex root (`~/.codex/sessions`): 122 rollout files, 231,051,161 bytes total. Release run: `import` 3.47 s + semantic projection/count 0.73 s = 4.19 s warm (5.04 s cold); 8,632 rounds counted. The largest single file was 12.2 MB and took ~417 ms.
- Measured local GEV root (`~/.gev/sessions`): 18 files, 349,184 event bytes. Metadata scan before the round-count change: 3.47 ms; with request_start/request_end round counting: 4.87 ms (+1.4 ms). Full GEV import of all 18 files (not what Discover uses) took 146 ms.
- Retained rows also call `snapshot.access().info().round_count`, which can build the semantic projection if it was not already initialized, adding another one-time cost per retained session.
- Note: the popup opens on `gev` by default, so opening it with only the local GEV root is fast; the multi-second stall occurs when the Codex harness tab is loaded/switched to, and repeats on every popup lifetime because the catalog cache is popup-scoped.

## Verification

- Temporary release-mode measurement binary against real local data; scratch directory removed afterward.
- Existing synthetic test `large_catalog_stays_bounded_and_interactive` reports 2000 tiny Codex rows open in ~500 ms, showing the per-file full-import cost scales with file count and is far worse with real multi-MB rollouts.

## Left over

- Cause is confirmed but not fixed (investigation only). A fix would avoid full `session::import`/projection for round counting during catalog loading, e.g. lightweight streaming round counting or lazy/asynchronous per-row counts.

## Original prompt
