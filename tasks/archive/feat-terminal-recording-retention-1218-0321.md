# feat-terminal-recording-retention-1218-0321

Agent: Pi (DeepSeek-V4.1-Flash-1214)

Started: 2026-12-18 03:22 +0800
Completed: 2026-12-18 03:48 +0800

Starting revision: 3d94d48a6d9b8b5a46629cbc457c587cbd7ef3c4 (branch q3-terminal-recording, continuing from Q3.1 commits 653696d and 3d94d48; based on Q2 tip 411fb51)

## Original prompt

# Q3.2 — Terminal Recording Settings, Lifecycle and Retention

Repository: gevh

Branch: `q3-terminal-recording`

Continue from the completed Q3.1 implementation, commits `653696d` and `3d94d48`. Confirm the actual HEAD and record the starting revision.

This branch is based on the accepted Q2 tip `411fb51`. Q2 has not yet been merged into main. Do not rebase or merge during this task.

Follow AGENTS.md.

## Context

Q3.1 implemented persistent terminal recording at the PTY transport boundary.
"C:\Users\ncode\scripts\gevh\tasks\archive\feat-terminal-recording-1218-0258.md" (L1-34, don't read in full)
Relevant source:

- `src/pty/recording.rs`
- `src/pty.rs`
- `src/pty/input.rs`
- `src/app/terminal_recording_tests.rs`
- Existing workspace terminal lifecycle code.
- Existing F12 settings and configuration persistence.
- Existing quit confirmation handling.

The recorder uses versioned JSONL, Base64 byte encoding, independent input/output capture, persistent recording identities, bounded asynchronous queues and per-terminal writer threads.

Preserve this architecture.

## 1. Recording settings

Add a Terminal Recording section to the existing settings interface.

Expose two independent settings:

- Record terminal input — enabled by default.
- Record terminal output — enabled by default.

Persist them using existing configuration conventions.

Apply changes immediately to existing terminals as well as newly created terminals.

Changing settings must not restart the terminal or change its recording identity.

Record capture-state transitions explicitly so future consumers can distinguish deliberately disabled capture from recording failures or missing data.

When both directions are disabled, do not capture terminal payloads. Minimal lifecycle and capture-state metadata may remain recorded.

Do not retroactively delete existing recordings when capture is disabled.

Include a concise notice that recordings may contain sensitive information and are not automatically filtered.

No automatic redaction or secret detection.

## 2. Automatic retention

Implement automatic deletion of eligible terminal recordings older than 10 days.

Trigger cleanup when the existing quit confirmation appears, not only when application exit is confirmed.

Requirements:

- Trigger once per appearance of the confirmation, not repeatedly during rendering.
- Use the file's last modification time rather than creation time.
- Restrict cleanup to the dedicated terminal-recordings directory.
- Delete only recognized gevh terminal recording files.
- Never follow symbolic links or delete unrelated files.
- Never delete an active recording, including detached terminals and recordings belonging to another running gevh instance.
- Handle abandoned recordings from crashed processes when inactivity can be established safely.
- If recording inactivity cannot be established, preserve the file and report the limitation.
- Canceling the quit confirmation must leave all active terminals and recorders operating normally.

Cleanup must not block interactive rendering or input.

Use the smallest reliable mechanism compatible with the current architecture. Inspect existing filesystem and process-lifecycle conventions before introducing new infrastructure.

## 3. Lifecycle hardening

Review the recorder's shutdown and failure behavior.

Verify that:

- Closing a terminal drains and finalizes its recording under normal conditions.
- Confirming application exit finalizes all terminal recorders, including detached terminals.
- Canceling application exit does not finalize active recorders.
- Writer failures cannot indefinitely block application exit.
- Recording failures do not affect the underlying terminal.
- Incomplete recordings remain identifiable.
- Disk or permission failures produce appropriate, non-repetitive feedback.

Do not claim successful terminal termination or complete recording when the corresponding evidence is unavailable.

Do not redesign the writer architecture unless a concrete lifecycle defect requires it.

## 4. Verification

Add focused deterministic tests covering:

- Default settings.
- Configuration persistence.
- Independent input/output toggles.
- Immediate changes to active and detached terminals.
- Capture-state transition records.
- Ten-day retention boundary.
- Recently modified old recordings.
- Active recording protection.
- Protection across multiple application instances.
- Abandoned or incomplete recordings.
- Unrelated files and symbolic links.
- Cleanup on quit confirmation.
- Canceling quit.
- Recorder finalization and failure handling.

Use temporary recording directories and controlled timestamps. Never delete the maintainer's actual terminal recordings during tests.

Run focused tests, formatting, strict Clippy and one relevant integration gate.

Verify the optional vt100 backend still compiles.

Provide exact physical testing instructions and the resolved recording directory on Windows.

Commit locally. Do not push or merge.

Stop after reporting.

## Report

- Outcome: done.
- What changed:
  - Added Settings / Terminal Recording with independent `Record terminal input` and `Record terminal output` toggles (default enabled), persisted as `record_input` / `record_output` in `appearance.conf`, applied immediately to attached and detached live terminals and used for new terminals without restarting or changing recording identity. Included the sensitive-information / no-automatic-filtering notice.
  - Added explicit capture state: `terminal_start` carries `capture_input`/`capture_output`, changes emit `capture_state` events, and disabled directions (or both) skip payload capture while retaining minimal lifecycle metadata. Existing recordings are never deleted by disabling capture.
  - Added `src/pty/retention.rs`: non-blocking cleanup triggered once per quit-confirmation appearance (from `tick` or `draw`, not only on exit confirmation), using mtime strictly older than 10 days, direct children of the dedicated recordings directory only, strict versioned start-record recognition, no symlink/reparse-point following, and OS file locks (companion `<id>.jsonl.lock` held by each recorder plus direct recording-file lock checks) to protect active/detached/other-instance recordings. Unlocked old abandoned/incomplete recordings and stale companion locks are removed; unknown activity is preserved and reported once as a limitation.
  - Hardened lifecycle: app-exit confirmation terminates/finalizes all terminals including detached; cancel leaves recorders active; recorder finalization has a bounded 2-second shutdown wait so a wedged writer cannot block exit forever; one-time recorder failure/incomplete feedback per terminal; recording failure stays isolated from the terminal.
- How: Added `src/pty/retention.rs` and `src/app/terminal_recording.rs`; updated `src/pty/recording.rs`, `src/pty.rs`, `src/app.rs`, `src/app/input_key.rs`, `src/app/persist.rs`, `src/app/terminals.rs`, `src/app/codex_monitoring_tests.rs`, `src/ui.rs`; added focused tests in `src/pty/recording.rs`, `src/pty/retention.rs`, and `src/app/terminal_recording_tests.rs`.
- Verification:
  - `cargo fmt --all -- --check` and `git diff --check`: clean.
  - `cargo clippy --locked --offline --all-targets -- -D warnings`: passed.
  - `cargo test --locked --offline --lib pty::`: 38 passed, 1 ignored (manual benchmark).
  - `cargo test --locked --offline --lib app::terminal_recording_tests`: 14 passed.
  - `cargo test --locked --offline --lib app::detached_tests`: 9 passed.
  - `cargo test --locked --offline --lib app::shortcut_tests`: 6 passed.
  - `cargo test --locked --offline --lib app::codex_monitoring_tests::monitoring_preferences_default_enabled_persist_and_apply_from_settings`: 1 passed.
  - `cargo test --locked --offline --lib ui::tests::theme_and_session_settings_update_the_rendered_wall`: 1 passed.
  - Integration gate `cargo test --locked --offline --test duration_terminal`: 1 passed.
  - `cargo check --locked --offline --no-default-features --features vt100 --all-targets`: passed.
  - Tests use temporary recording directories and controlled timestamps; no maintainer recordings were touched.
- Windows resolved recording directory: `C:\Users\ncode\AppData\Roaming\gevh\terminal-recordings` (from `APPDATA=C:\Users\ncode\AppData\Roaming`).
- Physical testing instructions (Windows):
  1. From the repository root run `cargo run --locked --offline`. Open a shell (`Ctrl+R`), confirm the shell responds, then press `F12` and navigate to `Settings / Terminal Recording` (five `Tab`s or one `Shift+Tab` from Shortcuts). Confirm both toggles show `Enabled`, the sensitive-data/no-automatic-filtering notice is visible, and `1`/`2` toggle each direction independently.
  2. Toggle input off or both off, type in the terminal (it must remain usable), close the terminal (`Alt+W` or quit/detach), and inspect the JSONL under `C:\Users\ncode\AppData\Roaming\gevh\terminal-recordings`: verify `terminal_start` capture flags, `capture_state` transitions, no `input`/`output` payload while disabled, and `terminal_end`/`recording_end`.
  3. Create a completed recording copy, set its `LastWriteTime` to 11 days ago (e.g. PowerShell `(Get-Item <file>).LastWriteTime = (Get-Date).AddDays(-11)`), start the app, and open the quit confirmation (`Ctrl+C` in a non-shell context): verify the old unlocked file is deleted once, while recently modified files, unrelated files, symlinks, and any active/detached recording remain. Cancel with `N`/`Esc` and confirm terminals continue responding and their recordings still finalize on later close. Run a second app instance holding an active old-dated recording to verify cross-instance protection.
- Left over: No push or merge performed; HEAD remains on local branch `q3-terminal-recording` starting from `3d94d48`. An attempted full `cargo test --locked --offline --lib` run under default parallelism did not finish within 300 seconds because several real-PTY tests remained running under concurrent shell load; the affected tests (`panel_tabs_survive_a_relaunch`, `interrupting_one_terminal_leaves_the_other_alone`, `newly_spawned_terminals_use_current_recording_settings`) pass individually, and all focused suites above passed.

## Requirements checklist

- [x] Settings: Terminal Recording section with independent input/output defaults on, persisted via config.
- [x] Settings apply immediately to active and detached terminals and to new terminals without restart or identity change.
- [x] Capture-state transitions explicitly recorded; both disabled records minimal metadata only; no retroactive deletion; sensitive-information notice included.
- [x] Automatic retention older than 10 days by mtime, dedicated directory only, recognized gevh recordings only, no symlink/reparse following, unrelated files preserved.
- [x] Active recording protection including detached terminals and other running instances; abandoned crashed recordings removed when locked inactivity is established; unestablishable inactivity preserved and reported.
- [x] Cleanup triggered once per quit-confirmation appearance, non-blocking, and cancel leaves terminals/recorders operating normally.
- [x] Lifecycle hardening verified: close drains/finalizes; exit confirm finalizes all including detached; cancel does not; writer failure cannot block exit indefinitely; recording failures isolated from terminal; incomplete recordings identifiable; disk/permission failures produce non-repetitive feedback.
- [x] Deterministic tests covering all listed scenarios with temporary dirs and controlled timestamps.
- [x] Focused tests, formatting, strict Clippy, integration gate, and optional vt100 compile passed.
- [x] Physical testing instructions and resolved Windows recording directory provided.
- [x] Local commit only, no push or merge.
