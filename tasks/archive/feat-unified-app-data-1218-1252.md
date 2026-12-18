# feat-unified-app-data-1218-1252

- Agent: Pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-18T12:52:47+08:00
- Completed: 2026-12-18T13:08:48+08:00

## Report

- Outcome: done.
- What changed:
  - Added centralized application-data path resolution in `src/app_data.rs`. Defaults resolve to `<absolute home>/.gev/gevh/` using M1b's home precedence (`HOME`, then `USERPROFILE`, then `HOMEDRIVE` + `HOMEPATH`, empty values unset), independent of working directory and `GEV_CONFIG_DIR`. Resolution performs no directory creation. Relative homes are rejected explicitly.
  - Moved default appearance (`appearance.conf`), shortcuts (`shortcuts.conf`), layout (`layout.conf`) and terminal recordings (`terminal-recordings/`) to the new root while preserving filenames, formats and explicit path/override APIs (`preferences_path`, `save_preferences(path, ...)`, `recording_directory_override`, `GEV_AI_LOG_DIR`/`GEV_CONFIG_DIR` for gev remain separate).
  - `src/main.rs` reads preferences from the new path first, then legacy platform locations. Appearance: old `gevh/appearance.conf`, then old `gev-pro/appearance.conf`. Shortcuts: old `gevh/shortcuts.conf`. Layout: old `gevh/layout.conf`, then old `gevh/execution-layout.conf` (existing normalization and one-time seeding of the new `layout.conf` from execution-layout preserved). Reading legacy files never creates/overwrites the new file; non-empty legacy files are loaded in place and subsequent normal saves write only the new path. Existing new files always win.
  - Terminal recordings continue through the unchanged Q3 recorder architecture, format, capture settings, locks, lifecycle, detach/reattach and 10-day retention, now under `<home>/.gev/gevh/terminal-recordings/`. Production has no Temp fallback; missing home/unavailable storage produces `Failed` recording status and existing terminal-operation isolation. `main` reports missing resolution, read failures and save failures explicitly on stderr (save errors once per distinct message) while continuing to run terminals. Legacy terminal recordings are not moved, deleted or scanned by the new default retention path.
- Resulting directory tree:
```text
<home>/.gev/
├── gevh/
│   ├── appearance.conf                  # default preferences (appearance + recording/monitoring settings)
│   ├── shortcuts.conf                   # default shortcut bindings
│   ├── layout.conf                      # default layout/workspace presets
│   └── terminal-recordings/
│       ├── <32-hex-recording-id>.jsonl  # new Q3 terminal recordings
│       └── <32-hex-recording-id>.jsonl.lock  # companion lock while active
└── sessions/                            # unchanged gev recording root (M1a/M1b)
    └── managed/<launch-id>/             # unchanged managed gev launches
```
  Directories are created lazily by the writer/save/first-launch path, never by path resolution.
- Compatibility behavior:
  - Previous platform directory is still read for fallback: `%APPDATA%\gevh` on Windows, `~/Library/Application Support/gevh` on macOS, `$XDG_CONFIG_HOME/gevh` or `~/.config/gevh` elsewhere. Relative/empty legacy roots are ignored.
  - No legacy file is overwritten by a new-location file or vice versa; no legacy terminal recording is automatically moved or deleted. Legacy retention files remain protected by the existing lock/validation logic wherever managed.
  - Migration procedure (run with every gevh instance closed; non-overwriting, leaves originals in place).

PowerShell on Windows:
```powershell
$legacy = Join-Path $env:APPDATA 'gevh'
$new = Join-Path $HOME '.gev\gevh'
New-Item -ItemType Directory -Force -Path $new | Out-Null
foreach ($name in 'appearance.conf','shortcuts.conf','layout.conf') {
  $src = Join-Path $legacy $name
  $dst = Join-Path $new $name
  if ((Test-Path -LiteralPath $src) -and -not (Test-Path -LiteralPath $dst)) {
    Copy-Item -LiteralPath $src -Destination $dst -ErrorAction Stop
  }
}
$appearanceDst = Join-Path $new 'appearance.conf'
$gevPro = Join-Path (Split-Path $legacy -Parent) 'gev-pro\appearance.conf'
if ((Test-Path -LiteralPath $gevPro) -and -not (Test-Path -LiteralPath $appearanceDst) -and -not (Test-Path -LiteralPath (Join-Path $legacy 'appearance.conf'))) {
  Copy-Item -LiteralPath $gevPro -Destination $appearanceDst -ErrorAction Stop
}
$layoutDst = Join-Path $new 'layout.conf'
$executionLegacy = Join-Path $legacy 'execution-layout.conf'
if ((Test-Path -LiteralPath $executionLegacy) -and -not (Test-Path -LiteralPath $layoutDst) -and -not (Test-Path -LiteralPath (Join-Path $legacy 'layout.conf'))) {
  Copy-Item -LiteralPath $executionLegacy -Destination $layoutDst -ErrorAction Stop
}
# Optional: copy legacy terminal recordings without overwriting; originals stay untouched.
$legacyRecordings = Join-Path $legacy 'terminal-recordings'
$newRecordings = Join-Path $new 'terminal-recordings'
if (Test-Path -LiteralPath $legacyRecordings) {
  New-Item -ItemType Directory -Force -Path $newRecordings | Out-Null
  Get-ChildItem -LiteralPath $legacyRecordings -File | ForEach-Object {
    $dst = Join-Path $newRecordings $_.Name
    if (-not (Test-Path -LiteralPath $dst)) {
      Copy-Item -LiteralPath $_.FullName -Destination $dst -ErrorAction Stop
    }
  }
}
```
POSIX equivalent (macOS uses `"$HOME/Library/Application Support/gevh"`):
```sh
legacy="${XDG_CONFIG_HOME:-$HOME/.config}/gevh"
new="$HOME/.gev/gevh"
mkdir -p "$new"
for f in appearance.conf shortcuts.conf layout.conf; do
  if [ -f "$legacy/$f" ] && [ ! -e "$new/$f" ]; then cp -- "$legacy/$f" "$new/$f"; fi
done
if [ ! -e "$new/appearance.conf" ] && [ ! -f "$legacy/appearance.conf" ] && [ -f "$(dirname "$legacy")/gev-pro/appearance.conf" ]; then
  cp -- "$(dirname "$legacy")/gev-pro/appearance.conf" "$new/appearance.conf"
fi
if [ ! -e "$new/layout.conf" ] && [ ! -f "$legacy/layout.conf" ] && [ -f "$legacy/execution-layout.conf" ]; then
  cp -- "$legacy/execution-layout.conf" "$new/layout.conf"
fi
# Optional: copy legacy terminal recordings without overwriting; originals stay untouched.
if [ -d "$legacy/terminal-recordings" ]; then
  mkdir -p "$new/terminal-recordings"
  find "$legacy/terminal-recordings" -maxdepth 1 -type f -exec sh -c 'for src; do dst="$1/$(basename "$src")"; [ -e "$dst" ] || cp -- "$src" "$dst"; done' sh "$new/terminal-recordings" {} +
fi
```
- How: Added `src/app_data.rs` (public path/candidate API and internal resolver), wired `src/appearance.rs`, `src/lib.rs`, `src/pty.rs`, `src/pty/recording.rs`, `src/main.rs` and added focused tests in `src/app_data.rs`, `src/main.rs`, `src/pty/recording.rs` and `src/app/terminal_recording_tests.rs`. Did not change recording format, terminal lifecycle, gev code, session storage or permanent docs.
- Verification:
  - `cargo fmt -- --check`, `cargo clippy --offline --all-targets -- -D warnings`, `git diff --check`: clean.
  - New focused suites: `app_data::tests` 5 passed; `preference_fallback_tests` 4 passed; `pty::recording::tests` 25 passed, 1 ignored (including canonical location, lazy creation, missing/unwritable destinations); new app default-location test passed.
  - Regression: `cargo test --offline --lib -- --skip app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` 552 passed, 13 ignored; `cargo test --offline --bin gevh` 9 passed; `cargo test --offline --bins` passed; `cargo test --offline --test duration_terminal` 1 passed. That skipped PTY interrupt test passes standalone (3/3 runs) but fails intermittently under full parallel load (observed with and without this change); all other tests passed in the same runs. Real user `~/.gev` was absent after final verification; tests use isolated temp homes (unit tests under `cfg(test)` temp home, bin tests explicit temp paths).
- Left over:
  - Legacy preferences are read-only fallback; no automatic copy/migration is performed. Once a new-location file exists, old legacy edits are ignored; use the procedure above to migrate.
  - Legacy terminal recordings remain untouched in the old directory and are not auto-discovered or auto-cleaned by the new default retention path; copying them manually into the new directory brings them under the existing retention protections.
  - Full parallel suite has the pre-existing intermittent `app::shell_identity_tests::interrupting_one_terminal_leaves_the_other_alone` timing failure noted above (passes standalone).
  - `MAP.md` still describes preferences under the platform config directory's `gevh/` and does not list `src/app_data.rs`; left unmodified per instruction and reported here.

## Original prompt

# M1c — Unified Application Data Directory

Repository: `gevh`

Expected checkout: `C:\Users\ncode\scripts\gevh`

Branch: `q3-terminal-recording`

Baseline: `bce2a75`

## Repository guard

Verify the repository root, branch, HEAD and working-tree status.

If the repository is not gevh, stop. Do not modify the sibling gev repository.

Follow AGENTS.md.

## Background

M1a established `~/.gev/sessions/` as the canonical gev recording root.

M1b moved managed gev recordings into `~/.gev/sessions/managed/<launch-id>/`.

M1c consolidates gevh's own persistent application data under the same home directory.

## Objective

Establish `~/.gev/gevh/` as the default persistent application data directory for gevh.

## Requirements

### 1. Centralized path resolution

- Reuse the home-resolution convention established in M1b.
- Centralize gevh application-data path resolution.
- Identify all existing persistent application-data locations.
- Relocate default preference, appearance, shortcut, layout, workspace and terminal-recording paths under `~/.gev/gevh/`, where applicable.
- Preserve existing filenames, formats and explicit path overrides.
- Keep path resolution independent of the working directory and GEV_CONFIG_DIR.
- Create directories only when needed.

### 2. Terminal recordings

New terminal recordings must use:

`~/.gev/gevh/terminal-recordings/`

Preserve Q3 behavior, including:

- Input/output capture settings.
- Recording identities and formats.
- Asynchronous writing, flushing and shutdown.
- Active-recording locks.
- Existing 10-day retention policy.
- Detach and reattach behavior.
- Failure isolation from terminal operation.

Do not modify the recording format or terminal lifecycle architecture.

### 3. Existing application data

Preserve compatibility with the previous platform application-data directory, including `%APPDATA%\gevh` on Windows.

For preferences and settings, prefer the new location and support reading existing legacy files when their replacement does not yet exist. Subsequent normal saves should use the new location.

Do not overwrite existing new-location files with legacy files.

Do not automatically move or delete legacy terminal recordings. Preserve the existing retention protections wherever legacy recordings remain managed.

Provide an exact, non-overwriting migration procedure for existing data, to be performed with all gevh instances closed.

### 4. Failure handling

Missing home resolution or unavailable storage must be handled explicitly.

Do not silently create another persistent data directory in Temp.

Preserve terminal operation when recording or preference persistence fails.

### 5. Verification

Add focused tests covering:

- Home resolution and canonical application-data paths.
- Preference persistence and legacy fallback.
- Existing settings preservation.
- Explicit overrides.
- Terminal recording location, lifecycle and retention.
- Missing or unwritable destinations.
- Isolation from the real user's home.

Run the relevant regression suites.

## Out of scope

- Changes to gev.
- AI session recording storage changes.
- Temporary test/runtime artifact consolidation.
- Clean Data UI.
- Legacy AI recording migration.
- Session wall projection changes.
- Recording format changes.
- New dependencies unless demonstrated necessary.

## Report

Report the exact resulting directory tree, compatibility behavior, migration procedure and unresolved limitations.

Update only the task record. Do not modify MAP.md, PLAN.md or permanent documentation without authorization.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Centralize gevh application-data path resolution under `<home>/.gev/gevh/` using M1b home precedence; independent of cwd and `GEV_CONFIG_DIR`; create directories only when needed.
- [x] Relocate appearance, shortcuts, layout and terminal recordings defaults; preserve filenames, formats and explicit path overrides.
- [x] Preserve legacy preference compatibility (`%APPDATA%\gevh` and platform equivalents, plus legacy `gev-pro`/`execution-layout` fallbacks) with new-location preference and no overwrite from legacy.
- [x] Keep terminal recording location at `<home>/.gev/gevh/terminal-recordings/` with Q3 settings, format, lifecycle, locks, retention, detach/reattach and failure isolation unchanged.
- [x] Leave legacy terminal recordings untouched and preserve retention protections.
- [x] Handle missing home and unavailable storage explicitly without Temp fallback; keep terminal operation on recording/preference failure.
- [x] Add focused tests for all required areas with isolated homes; run regression suites.
- [x] Report exact tree, compatibility, migration procedure and limitations; update only task record; commit locally, no push/merge.

## Plan

1. Add centralized application-data path module and switch preferences/terminal recordings/resolve_home to it.
2. Add preference read fallback and explicit failure handling in main without overwriting new files.
3. Add focused tests for path resolution, fallback/preservation, overrides, recording location/failure and isolation.
4. Run formatting, clippy and regression suites; commit locally.
