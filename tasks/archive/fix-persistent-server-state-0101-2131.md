Agent: pi
Start time: 2027-01-01 21:31 +0800
End time: 2027-01-01 21:47 +0800

- Outcome: Headless server now loads persisted appearance, shortcuts and layout, persists attached changes to the same stores, runs the resource sampler, and ships Ctrl+Shift+Q as Quit while Ctrl+C always reaches the focused terminal; verified with focused and full tests.

## Requirements checklist

- [x] Verify root cause: headless server uses session-only settings/layout/shortcut defaults
- [x] Headless server loads persisted layout, settings, and shortcuts at start
- [x] Changes made while attached persist to the same stores
- [x] Resource sampler runs in server mode
- [x] Shipped default quit binding becomes Ctrl+Shift+Q; Ctrl+C always passes through to focused terminal
- [x] Acceptance: plain gevh reopen restores custom layout/shortcuts/live meter; Ctrl+Shift+Q opens quit choice; Ctrl+C interrupts focused terminal
- [x] Focused coverage for server loading persisted state and default quit binding
- [x] Clippy clean on touched files, tests pass
- [x] Task record written and archived
- [x] Commit and push

## What changed

- `src/main.rs`: headless startup now loads persisted appearance, shortcuts and layout (with legacy candidates in production) and spawns restored terminals; headless loop captures/persists preference snapshots to the canonical stores, preserves pre-quit layout on Close, and polls `start_metrics()` into `App::system_metrics` for attached rendering. Added focused tests for loading persisted state and saving attached changes; updated help text.
- `src/shortcuts.rs`: shipped Quit binding is now `Ctrl+Shift+q` (`C.union(S)`); added `Shortcuts::is_quit`; old files migrate customized `Ctrl+c = <non-default>` quit overrides while dropping the old `Ctrl+c = Ctrl+c` default.
- `src/app/input_key.rs`: quit dispatch uses `is_quit` and excludes Ctrl+C so Ctrl+C never opens the quit choice; shell pass-through still owns Ctrl+C. `src/ui.rs`: quit hint uses Ctrl+Shift+Q and shows on focused shells.
- `src/ipc/cli.rs`: updated embedded attach/terminal help to describe persisted headless state.
- Tests: added headless load/save round-trip coverage in `src/main.rs` and default/legacy quit binding coverage in `src/app/shortcut_tests.rs`; updated quit assertions and chords in `quit_choice_tests.rs`, `content_access_tests.rs`, `notepad_tests.rs`, `ipc/workspace/view/tests.rs`, and `main.rs`; workspace view coverage now opens Quit from a focused terminal and checks Ctrl+C forwarding.

## How

Root cause verified before editing: `headless_app_with_data_paths` created `App::new()` plus `configure_headless_startup`/notes only, `run_headless` never loaded/saved preference files or called `start_metrics`, and the default Quit chord was `Ctrl+C` (so shell pass-through intercepted it and UI hints referenced it). The app-thread headless loop now mirrors the standalone TUI's preference boundaries: `main` loads on startup, snapshots the three stores, saves differences after dispatch/workspace rendering, uses the pre-event layout when quit cleanup removes runtime terminals, and samples metrics on the same 250 ms cadence. Input dispatch identifies the Quit action independently of its key and blocks Ctrl+C from ever triggering it.

## Verification

- Baseline regression evidence: the new persisted-state load test failed before the fix (loaded default `top=true/hints=true/theme=Slate` instead of saved custom state), and the new default-binding test failed (`Ctrl+Shift+q = Ctrl+Shift+q` missing).
- `cargo test --all-targets --no-fail-fast -- --test-threads=4`: passed, 1354 lib + 15 bin + 1 duration + 8 session discovery + 22 transcript bundle + 1 windows input tests, 27 ignored. A default-parallel run had one unrelated pre-existing IPC `incomplete IPC frame` flake, which passed individually (`app::ipc_integration_tests::attach::attach_resizes_pty_and_both_clients_and_plain_frames_observe_latest_size`).
- Focused tests: `src/main.rs` headless load and save tests (`headless_startup_loads_persisted_appearance_shortcuts_and_layout`, `headless_changes_persist_to_the_same_preference_stores`) passed; `app::shortcut_tests` 8/8 including default Ctrl+Shift+Q / Ctrl+C-never-quits and legacy migration; `app::quit_choice_tests` 2/2; workspace view detach/reopen/Close test passed with shell-focused Ctrl+Shift+Q; updated Detail copy/global quit and notepad protection assertions passed.
- Production smoke check: built `target/debug/gevh`, launched `gevh --headless` with isolated temporary HOME/APPDATA/GEV_TMP_DIR and a copied persisted `layout.conf`; `gevh terminal list --json` showed the restored layout terminal running and attached; `terminal server stop` stopped it cleanly.
- `cargo clippy --all-targets`: no warnings in touched files (remaining warnings are pre-existing in untouched files).
- `cargo fmt -- --check`: no formatting diffs in touched files.

## Left over

N/A. Out-of-scope restore/respawn after server death, named sessions and remote were not attempted. Product docs were left untouched per repository documentation scope rule; embedded CLI help was updated.

## Original prompt
