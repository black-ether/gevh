# feat: consolidate temporary artifacts (M2b)

- Agent: pi
- Started: 2026-12-18 16:58:15 +0800
- Completed: 2026-12-18 17:11:09 +0800

## Report

- Outcome: done.
- What changed:
  - Added centralized temporary-artifact resolution in `src/app_data.rs` (`TMP_DIR_ENV`, `TMP_OWNER`, `TMP_TESTS`, `TMP_RUNTIME`, `temporary_paths_with`), reusing home/application-data resolution.
  - Added `src/temp.rs` with RAII `TestDir` (gevh-owned test fixtures) and `RuntimeDir` (short-lived runtime artifacts), unique pid/timestamp/counter allocations, and automatic recursive cleanup on drop. Test fixtures resolve under `~/.gev/tmp/gevh/tests/`; runtime artifacts resolve under `~/.gev/tmp/gevh/runtime/`, both honoring `GEV_TMP_DIR`.
  - Consolidated test temporary-directory helpers across lib, binary and session/pty/app suites onto `TestDir`; shared test recording homes use a per-test-thread RAII fixture so recordings and managed roots clean up with the test thread.
  - Moved the demo workspace from OS temp `gevh-demo` into the unique runtime purpose; the interactive demo now uses `seed_workspace_guarded()` and removes its workspace on exit. Synthetic sessions remain in-memory; only their clickable file links use the guarded runtime workspace.
  - Preserved production persistent paths (`<home>/.gev/gevh`, including terminal recordings and preferences) outside disposable scratch directories.
- How:
  - `src/app_data.rs` derives `<GEV_TMP_DIR or ~/.gev/tmp>/gevh/{tests,runtime}` from the shared home chain; `src/temp.rs` allocates unique child directories with exclusive creation and drop guards.
  - All test fixture helpers now return or hold guards instead of building ad-hoc OS-temp paths; manual cleanup remains harmless and guards also clean on panic unwind.
  - Demo workspace path is shared through a process-local slot that the guarded workspace clears on drop.
- Verification:
  - Added focused tests: `app_data::tests::temporary_roots_follow_gev_owner_purpose_layout_and_override`, `temp::tests::*` (owner/purpose layout, drop cleanup, concurrent unique test/runtime allocations), and `data::demo_workspace_tests::guarded_demo_workspace_uses_runtime_root_and_cleans_up_on_drop`.
  - Full suite passed on Windows with isolated `GEV_TMP_DIR=C:\Users\ncode\scripts\gevh\target\m2b-scratch` and `cargo test -- --test-threads=4`: 580 lib, 9 main, 1 integration test passed; 13 existing ignored tests. After the run the isolated scratch root contained only empty `gevh/tests` and `gevh/runtime` directories.
- Left over:
  - Default fully-parallel Windows run hit the environment's ConPTY 32-console limit; rerun with `--test-threads=4` passed. Unix-native tests were not run in this Windows checkout.
  - Intentional exceptions and M3 ownership convention:
    - Exact convention: `<GEV_TMP_DIR if set and non-empty, else <home>/.gev/tmp>/<owner>/<purpose>/<artifact>`. gevh owns only `gevh/tests` (test fixtures) and `gevh/runtime` (short-lived runtime artifacts). Future cleanup may remove only entries beneath those known owner/purpose directories, never the shared tmp root, another owner's subtree, or persistent trees.
    - `src/temp.rs` fallback: when neither `GEV_TMP_DIR` nor a home directory resolves, the OS temp root `std::env::temp_dir()/gev-tmp` is used with the same `gevh/{tests,runtime}` layout.
    - `src/app/catalog.rs` still scans the OS temp directory read-only for legacy `gevh-*` launch roots; it creates no artifacts and no migration/cleanup was added.
    - Public `seed_workspace()` remains an unguarded compatibility helper that deliberately retains its runtime workspace for callers needing it beyond the call; the interactive demo uses `seed_workspace_guarded()` and cleans up automatically.

## Prompt

M2b — Temporary Artifact Consolidation
Repository: gevh

Expected checkout: C:\Users\ncode\scripts\gevh
Repository guard
Verify repository root, current branch, HEAD and working-tree status.

Follow AGENTS.md. Do not modify the sibling gev repository.
Background
M2a is complete in gev at commit 0b60a3c on shell-execution.

The shared temporary-storage convention is:

<GEV_TMP_DIR or ~/.gev/tmp>/<owner>/<purpose>/<artifact>

Relevant implementation references in the sibling gev repository:
- ai/src/paths.rs
- ai/src/temp.rs
- tasks/archive/feat-temp-consolidation-1218-1630.md
These may be inspected read-only to establish the exact allocation and ownership conventions. Do not introduce a dependency on the sibling repository.
Objective
Consolidate suitable gevh temporary artifacts under:
- ~/.gev/tmp/gevh/tests/
- ~/.gev/tmp/gevh/runtime/
Honor the same GEV_TMP_DIR override established by gev.
Requirements
- Reuse centralized application path resolution in src/app_data.rs.
- Consolidate existing temporary-directory helpers where practical.
- Adopt the M2a ownership convention for future safe cleanup.
- Use unique allocations that remain safe under concurrent tests and application instances.
- Automatically clean up successful test fixtures through appropriate lifetime management.
- Preserve deliberately retained diagnostic artifacts.
- Inspect demo and synthetic session generation as possible sources of temporary clutter.
- Preserve necessary OS-specific temporary locations.
- Keep persistent AI recordings, terminal recordings, settings and workspace data entirely outside disposable scratch directories.
- Preserve all Q3 recording lifecycle, retention and locking guarantees.
- Preserve Q4.0b round projection and Detail behavior.
The maintainer has already removed unwanted legacy temporary data. No migration or historical cleanup is required.
Verification
Add focused coverage for path resolution, override handling, concurrent isolation and automatic cleanup.

Verify affected regression suites using an isolated GEV_TMP_DIR.

Report intentional exceptions and the exact directory ownership convention required by M3 Data & Storage.

Update only the task record. Do not modify MAP.md, PLAN.md or other permanent documentation.

Commit locally. Do not push or merge.

Out of scope: Clean Data UI, historical data migration, changes to gev and unrelated refactoring.

## Requirements checklist

- [x] Reuse centralized application path resolution in `src/app_data.rs` for temporary artifacts.
- [x] Consolidate existing temporary-directory helpers under `~/.gev/tmp/gevh/tests/` and `~/.gev/tmp/gevh/runtime/`.
- [x] Adopt the M2a `<owner>/<purpose>/<artifact>` ownership convention.
- [x] Allocate unique artifacts safe under concurrent tests and application instances.
- [x] Automatically clean up successful test fixtures through lifetime management.
- [x] Preserve deliberately retained diagnostic artifacts and necessary OS-specific temporary locations.
- [x] Inspect demo and synthetic session generation as sources of temporary clutter.
- [x] Keep persistent AI recordings, terminal recordings, settings and workspace data outside disposable scratch directories.
- [x] Preserve Q3 recording lifecycle/retention/locking and Q4.0b round projection/Detail behavior.
- [x] Add focused coverage for path resolution, override handling, concurrent isolation and automatic cleanup.
- [x] Verify affected regression suites with isolated `GEV_TMP_DIR`; report exceptions and M3 ownership convention.
- [x] Update only task record; commit locally.
