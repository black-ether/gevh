# feat-persistent-managed-storage-1218-1228

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18T12:28:40+08:00
- Completed: 2026-12-18T12:36:05+08:00

## Report

- Outcome: done.
- What changed:
  - **Storage layout.** New gevh-managed gev recordings use the persistent layout:
    - Managed launch root: `<home>/.gev/sessions/managed/<unique-launch-id>/` (passed as `GEV_AI_LOG_DIR` and stored as the terminal's `recording_root`).
    - Gev recording below it: `<home>/.gev/sessions/managed/<unique-launch-id>/<YYYYMMDD-HHMMSS>-<native-session-id>/{events.jsonl,payloads/}`.
    - Standalone gev recordings remain `<home>/.gev/sessions/<YYYYMMDD-HHMMSS>-<native-session-id>/{events.jsonl,payloads/}`.
    - `<home>` follows gev's convention: non-empty `HOME`, then `USERPROFILE`, then `HOMEDRIVE` + `HOMEPATH`. The managed root is independent of `GEV_CONFIG_DIR`, and the home path is made absolute before use.
  - **Allocation mechanism.** `src/pty.rs` resolves home from the child command environment, creates `<home>/.gev/sessions/managed` and allocates one leaf with `DirBuilder::create` using an atomic per-process counter plus `pid` and epoch nanoseconds as `gevh-<pid>-<nanos>-<counter>`. The leaf is created exclusively (0700 on Unix), retries on `AlreadyExists`, and failures return a contextual `io::Error`; there is no temporary fallback. `GEVH_PANE_ID` is the launch-directory name. Explicit non-empty `GEV_AI_LOG_DIR` or configured `ai.toml` `log_dir` is preserved and skips managed allocation; a managed launch still reports the existing private-attachment conflict, while ordinary shells keep the explicit destination.
  - **Discovery behavior.** `src/app/catalog.rs` adds `<home>/.gev/sessions` (standalone recordings), `<home>/.gev/sessions/managed` plus its bounded child launch directories (managed recordings), while retaining active shell roots, retained recording roots, non-empty `GEV_AI_LOG_DIR`, configured `ai.toml` `log_dir`, and bounded legacy `<temp>/gevh-*` launch roots. Roots are canonical-path deduplicated; catalog loading keeps canonical recording-path and native-identity deduplication, native identity/title metadata, lazy loading only when Discover opens/selects/refreshes, `MAX_GEV_ROOTS`/`MAX_GEV_ENTRIES` bounds, empty-recording filtering and active terminal monitoring. No tick/render history scan was added.
  - **Persistence and failure handling.** Persistent launch and recording directories are never removed on terminal or gevh exit. `launch_gev` allocates before `attach_gev`, so allocation failure returns before any shell insert or waiting-session record; failure is covered by both allocator and application-level regression tests. Existing recording roots are not migrated, rewritten or deleted.
- How: Updated `src/pty.rs`, `src/app/catalog.rs` and `src/app/managed.rs` only, with focused regression tests in those modules. `launch_root` is now test-only and managed allocation uses the new persistent helpers.
- Verification:
  - `cargo fmt` and `git diff --check`: clean (only Git's expected CRLF warnings on modified files).
  - `cargo check --all-targets`: passed.
  - `cargo test`: 544 unit tests passed, 13 ignored; 5 binary tests passed; 1 integration test passed; doc tests 0 passed/0 failed.
  - New/updated focused tests passed: `pty::environment_tests` (5), `app::catalog::tests` (4, including persistent standalone/managed/legacy/configured discovery and duplicate/empty filtering), `app::managed::tests::persistent_managed_launches_stay_isolated_and_survive_terminal_exit`, `app::managed::tests::launch_allocation_failure_leaves_no_waiting_session_or_terminal`.
  - All fixtures used isolated temporary test roots; `~/.gev` was not created or written.
- Left over: none blocking. Compatibility limitations:
  - Existing legacy temporary recordings are still discovered while present under the OS temp directory with the `gevh-` prefix, subject to the existing root/entry scan bounds; there is no migration, rewrite or deletion.
  - Discover enumerates at most `MAX_GEV_ROOTS` managed launch directories and scans one recording level below each launch root; excess historical launch roots are not listed. Discover remains on-demand and does not automatically monitor inactive persistent roots.
  - If no home can be resolved or persistent storage is unavailable, automatic managed/ordinary recording-root allocation fails rather than falling back to temp; an explicitly configured destination still works.
  - Discovery includes both non-empty `GEV_AI_LOG_DIR` and configured `log_dir` roots for historical visibility, even though gev runtime chooses `GEV_AI_LOG_DIR` over configured `log_dir`.
  - As before, persistent recordings may contain sensitive data and are only deleted by explicit user action.
  - Out of scope and untouched: gev changes, terminal-recording relocation, preferences relocation, test-directory consolidation, Clean Data controls, historical migration, Q4, `MAP.md`, `PLAN.md` and other permanent documentation.

## Requirements checklist

- [x] Replace automatic temporary managed recording-root allocation with persistent `<home>/.gev/sessions/managed/<unique-launch-id>/` storage matching gev home resolution.
- [x] Preserve launch isolation, concurrent launch safety, absolute paths, explicit overrides, intentional recording behavior and no temp fallback.
- [x] Handle allocation failures without crashing or leaving misleading waiting-session state.
- [x] Keep persistent recording directories after terminal/gevh exit.
- [x] Discover standalone, managed, explicitly configured and legacy temporary recordings with existing dedup, identity, lazy loading, bounds, empty filtering and monitoring behavior.
- [x] Keep existing recordings untouched; no new managed temporary recordings.
- [x] Add focused tests for root resolution, concurrent allocation, overrides, persistence after exit, standalone/managed/legacy discovery, duplicate prevention, allocation failure and monitoring/lifecycle.
- [x] Use isolated test roots and avoid the user's real gev home.
- [x] Update only this task record; commit locally without pushing or merging; do not modify permanent docs.

## Original prompt

# M1b — Persistent Managed Session Storage

Repository: `gevh`

Expected checkout: `C:\Users\ncode\scripts\gevh`

## Repository guard

Verify the repository root, current branch, HEAD and Git status before making changes.

If the repository is not gevh, stop immediately. Do not switch repositories automatically or modify the sibling gev repository.

Follow AGENTS.md.

## Background

M1a has been implemented in gev at commit `2cbdab7` on `shell-execution`.

The current gevh implementation creates launch-specific recording roots under the operating system's temporary directory and passes them to gev through `GEV_AI_LOG_DIR`.

Relevant locations identified previously:

- `src/pty.rs`
- `src/app/managed.rs`
- `src/app/catalog.rs`
- Associated shell, monitoring, discovery and recording-browser tests.

We are moving persistent recordings out of Temp while preserving reliable managed-launch association.

## Authoritative gev storage contract

M1a established:

- Canonical default recording root: `<home>/.gev/sessions`.
- Home resolution: HOME, then USERPROFILE, then HOMEDRIVE + HOMEPATH.
- Recording root is independent of GEV_CONFIG_DIR.
- Non-empty GEV_AI_LOG_DIR overrides the configured log_dir.
- CLI and daemon recording remain explicitly requested through --log.
- Editor recording remains opt-in through a non-empty GEV_AI_LOG_DIR or configured log_dir.
- Each recording directory remains `<root>/<YYYYMMDD-HHMMSS>-<native-session-id>/`, containing events.jsonl and payloads/.
- Native identity and recording formats are unchanged.

The gev implementation task record is `tasks/archive/feat-persistent-session-storage-1218-1214.md` in the gev repository. The contract above is sufficient for this implementation.

## Objective

Store new gevh-managed gev recordings under:

`~/.gev/sessions/managed/<unique-launch-id>/`

Preserve unique launch ownership and existing monitoring behavior.

## Requirements

### 1. Managed recording roots

- Replace automatic temporary recording-root allocation with persistent allocation under the managed directory.
- Match gev's home-resolution convention.
- Preserve launch-specific isolation, concurrent launch safety and absolute-path handling.
- Preserve existing explicit environment overrides and intentional recording behavior.
- Do not silently fall back to temporary recording storage if persistent storage is unavailable.
- Handle allocation failures without crashing or leaving misleading waiting-session state.
- Do not remove persistent recording directories when a terminal or gevh exits.

### 2. Discovery compatibility

Extend gev Discover to recognize:

- Standalone recordings under `~/.gev/sessions/`.
- Managed recordings under `~/.gev/sessions/managed/`.
- Existing explicitly configured recording roots.
- Legacy temporary launch directories.

Preserve canonical-path deduplication, native session identity, lazy catalog loading, scan bounds, empty-session filtering and active monitoring.

Do not introduce continuous recursive history scans during application ticks or rendering.

### 3. Existing recordings

Do not migrate, rewrite or delete existing recordings automatically.

Legacy temporary recordings must remain discoverable. No new permanent recording should be created in Temp by the managed-launch mechanism.

### 4. Verification

Add focused tests covering:

- Persistent root resolution consistent with gev.
- Concurrent managed-launch isolation.
- Explicit environment overrides.
- Recording-directory persistence after terminal exit.
- Standalone and managed recording discovery.
- Legacy temporary recording discovery.
- Duplicate prevention.
- Allocation failure.
- Existing monitoring and session lifecycle behavior.

Use isolated test roots. Do not write fixtures into the actual user's gev home.

## Report

Report the exact resulting storage layout, allocation mechanism, discovery behavior, failure handling and compatibility limitations.

Update the task record only. Do not modify MAP.md, PLAN.md or other permanent documentation without authorization.

Commit locally according to AGENTS.md. Do not push or merge.

Out of scope: gev changes, terminal-recording relocation, preferences relocation, test-directory consolidation, Clean Data controls, historical recording migration and Q4 implementation.

Stop after reporting.
