# feat: M3 data & storage management

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18T18:33:48+08:00
- Completed: 2026-12-18T19:01:41+08:00

## Report

- Outcome: done.
- What changed:
  - Added `Settings / Data & Storage` to the settings pages (between Session and Monitoring, preserving existing forward/backward navigation positions) showing the resolved application data root, persistent AI session recording usage (`<home>/.gev/sessions`), terminal recording usage (`<app-data>/terminal-recordings`), `gev` scratch usage read-only, `gevh` scratch usage, the existing 10-day terminal-recording retention period, reclaimable cleanup preview, and the last cleanup report.
  - Storage scans run on a background worker only when the Data & Storage page becomes visible (settings opened on that page or page selected) or when Refresh is explicitly invoked (`r` or the clickable Refresh control). Rendering and input only read state, start workers, or poll result channels; no filesystem inspection runs on those paths.
  - Added minimal lifetime protection to `src/temp.rs`: every `TestDir`/`RuntimeDir` artifact now contains a versioned ownership marker (`format=gevh-disposable-artifact-v1`, owner, purpose), a companion lifecycle lock held exclusively for the artifact's lifetime, and an optional `.gevh-retain` sentinel via `TestDir::retain()`. Active locks protect live artifacts across processes; retained fixtures/experiments and unknown directories are preserved.
  - Clean Data (`c` or clickable control) previews reclaimable storage from the scan and opens an explicit confirmation (`Enter/Y` or clickable Delete; `Esc/N` or clickable Cancel). Deletion runs on a worker and only removes verified inactive disposable artifacts that are direct children of `gevh/tests` or `gevh/runtime` with matching ownership marker/purpose, no retain sentinel, an acquirable lifecycle lock, no symbolic link/junction anywhere in the artifact, and unchanged directory/lock identity and contents on revalidation immediately before deletion. The lock stays held through deletion. Reports count removed artifacts, reclaimed bytes, skipped items and errors.
  - `gev` scratch is displayed as `(read-only)` and is never included in cleanup. No session recordings, terminal recordings (beyond existing retention), credentials, config, workspace data, legacy Temp migration, broad Temp scanning, Discover, Q4 projections or terminal lifecycle code were changed.
- How: Added `src/storage.rs` (root resolution including existing `GEV_TMP_DIR`/home/fallback convention, non-following accounting, preview/cleanup and revalidation), `src/app/storage.rs` (background state, confirmation/keyboard/mouse actions), and `src/app/storage_tests.rs`; updated `src/temp.rs` (marker/lock/retain lifetime and cleanup metadata), `src/app.rs`, `src/app/input_key.rs`, `src/app/input_mouse.rs`, `src/ui.rs`, `src/lib.rs`, and two main tests that expected `TestDir` to be an empty plain directory after manual `remove_dir` (now rely on its Drop cleanup).
- Verification:
  - `cargo fmt --all -- --check` and `git diff --check`: clean.
  - `cargo clippy --lib -- -D warnings`: passed. `cargo clippy --lib --tests -- -D warnings -A clippy::useless-format`: passed (all-targets strict Clippy is blocked only by two pre-existing `clippy::useless_format` lints in untouched `src/app/shell_identity_tests.rs`).
  - `cargo check --no-default-features --features vt100 --all-targets`: passed.
  - Focused storage suites with isolated `GEV_TMP_DIR`: `cargo test --lib storage -- --test-threads=2` 11 passed; `cargo test --lib temp:: -- --test-threads=2` 6 passed.
  - Binary and integration gates with isolated `GEV_TMP_DIR`: `cargo test --bin gevh` 9 passed; `cargo test --test duration_terminal` 1 passed.
  - Full lib suite (`--test-threads=4`, isolated `GEV_TMP_DIR`): 591 passed, 13 ignored; two pre-existing real-PTY tests (`app::detached_tests::process_and_output_survive_detachment_and_reattachment_recovers_the_terminal`, `app::shell_identity_tests::terminals_in_two_panes_keep_working_directory_and_environment_separate`) failed only under parallel load and both passed standalone. One earlier all-targets run hung in a pre-existing real-PTY layout relaunch test under parallel load; it passed standalone.
  - New focused tests cover storage accounting without following links, temp resolution override/fallback, preview/confirmation, keyboard and mouse controls, active-lock protection, retained fixtures/experiments, unknown directories, symlink/junction and marker-purpose preservation, cleanup-root rejection, replacement/failure handling and no scan on rendering.
- Left over:
  - Full parallel Windows real-PTY tests remain load-flaky as above (unrelated to storage); strict `cargo clippy --all-targets -- -D warnings` still reports the two pre-existing lints in untouched `shell_identity_tests.rs`.
  - `cargo fmt` normalized two pre-existing formatting differences in `src/main.rs` and `src/pty.rs` while formatting the modified tree.
  - Local commit only; no push or merge. No maintainer data/session/terminal recordings were touched; all tests used isolated `GEV_TMP_DIR`/temporary roots.

## Physical verification instructions (Windows)

1. Create a disposable inactive fixture and a retained/unknown fixture under the real gevh test scratch (adjust `$env:USERPROFILE` if using the HOME fallback):
   ```powershell
   $root = Join-Path $HOME '.gev\tmp\gevh\tests'
   $a = Join-Path $root 'physical-clean'
   New-Item -ItemType Directory -Force $a | Out-Null
   [IO.File]::WriteAllText((Join-Path $a '.gevh-artifact'), "format=gevh-disposable-artifact-v1`nowner=gevh`npurpose=tests`n")
   [IO.File]::WriteAllText((Join-Path $a '.gevh-active.lock'), '')
   [IO.File]::WriteAllText((Join-Path $a 'payload.txt'), 'reclaim me')
   $r = Join-Path $root 'physical-retained'
   New-Item -ItemType Directory -Force $r | Out-Null
   [IO.File]::WriteAllText((Join-Path $r '.gevh-artifact'), "format=gevh-disposable-artifact-v1`nowner=gevh`npurpose=tests`n")
   [IO.File]::WriteAllText((Join-Path $r '.gevh-active.lock'), '')
   [IO.File]::WriteAllText((Join-Path $r '.gevh-retain'), "retained`n")
   $u = Join-Path $root 'physical-unknown'
   New-Item -ItemType Directory -Force $u | Out-Null
   [IO.File]::WriteAllText((Join-Path $u 'keep.txt'), 'keep')
   ```
2. Run `cargo run --release`. Press `F12`; navigate to `Settings / Data & Storage` with `Tab` four times (or `Shift+Tab` three times). Confirm it shows the data root, AI session recordings, terminal recordings, `gev scratch (read-only)`, `gevh scratch`, `10 days`, and `Reclaimable: 1 artifact ... skipped ... items`. Confirm the page starts in `Scanning storage…` and no scan runs just by drawing the main workspace.
3. While the app is still running, note that the active demo runtime workspace under `runtime` is counted as usage but not reclaimable; create another inactive fixture as above and press `r` (or click `[r] Refresh`): usage and reclaimable preview update only on that explicit refresh.
4. Press `c` (or click `[c] Clean Data`). Verify the confirmation preview appears and `physical-clean` still exists. Press `Esc` and verify it remains (cancel). Press `c` then `n`; verify cancellation. Press `c` then `Enter` (or click Delete). Verify the page reports `Last cleanup: Removed 1 artifact · reclaimed ... · skipped ... items`, `physical-clean` is gone, and `physical-retained`, `physical-unknown`, active runtime artifacts, `gev` scratch, session recordings and terminal recordings remain untouched.
5. Repeat using mouse clicks on Clean Data, Delete, Cancel and Refresh. Optionally create a junction/symlink under `$root` (or inside a marker-bearing artifact) and verify cleanup skips it and leaves its target intact. Use `GEV_TMP_DIR` to repeat the same steps with an alternate scratch root; with no resolvable home, verify the existing `%TEMP%\gev-tmp` fallback path is displayed and used.

## Original prompt

M3 — Data & Storage Management
Repository: gevh

Expected checkout: C:\Users\ncode\scripts\gevh

M2b reference: 376f314.

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

Objective
Add a compact Data & Storage settings page for inspecting application storage and safely cleaning disposable artifacts.
Storage inspection
Display:
- Resolved application data root.
- Persistent AI session recording usage.
- Terminal recording usage.
- gev temporary artifact usage.
- gevh temporary artifact usage.
- Existing terminal recording retention period.
Resolve temporary storage using the established GEV_TMP_DIR or ~/.gev/tmp convention, including the existing fallback where applicable.

Scan only when opening the settings page or explicitly refreshing. Keep filesystem inspection off the rendering and input paths.
Clean Data
Provide visible keyboard and mouse controls.

Preview reclaimable storage and request confirmation before deletion.

Initially restrict deletion to verified inactive, disposable gevh artifacts under gevh/tests and gevh/runtime.

Reuse existing ownership and locking mechanisms where sufficient. Add a minimal reliable lifetime protection mechanism if necessary. Directory names, modification times and PID strings alone are insufficient proof that an artifact is inactive.

Preserve active artifacts, deliberately retained fixtures and experiments, symbolic links, junctions, unknown directories and all persistent user data. Apply the filesystem safety principles already established in Q3 retention.

Show gev scratch usage as read-only until compatible cross-application cleanup ownership has been established.

Report the number of removed artifacts, reclaimed storage and skipped items.
Preservation
- No session-recording deletion.
- No terminal-recording deletion beyond the existing retention policy.
- No credential, configuration or workspace deletion.
- No legacy Temp migration or broad system Temp scanning.
- No changes to Discover, Q4 projections or terminal lifecycle.
Verification
Add focused tests for storage accounting, confirmation, active-artifact protection, retained artifacts, path containment and failure handling.

Provide physical verification instructions.

Update only the task record. Commit locally without pushing or merging.

## Requirements checklist

- [x] Data & Storage settings page shows resolved data root, persistent AI session usage, terminal recording usage, `gev` scratch (read-only), `gevh` scratch, and existing 10-day terminal retention.
- [x] Temp resolution reuses `GEV_TMP_DIR`/`~/.gev/tmp` convention including existing `%TEMP%/gev-tmp` fallback; scans only on page open or explicit refresh and stay off render/input paths.
- [x] Visible keyboard and mouse controls for Clean Data; preview reclaimable storage and require confirmation before deletion.
- [x] Deletion restricted to verified inactive disposable gevh artifacts directly under `gevh/tests` and `gevh/runtime` using ownership marker, retain sentinel and lifetime lock.
- [x] Preserve active artifacts, retained fixtures/experiments, symlinks/junctions, unknown directories and persistent user data; apply Q3 identity/lock/revalidation safety principles.
- [x] `gev` scratch usage shown read-only and never cleaned.
- [x] Reports removed artifact count, reclaimed storage, skipped items and errors.
- [x] Preservation constraints honored (no session/terminal/etc deletion, no migration, no Discover/Q4/lifecycle changes).
- [x] Focused tests for accounting, confirmation, active protection, retained artifacts, path containment and failure handling.
- [x] Physical verification instructions provided; task record only updated and archived; local commit without push or merge.
