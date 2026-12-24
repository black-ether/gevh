# Q5.0 — Terminal backend consolidation

- Agent: pi (DeepSeek-V4.1-Flash-1214)
- Started: 2026-12-24 11:40 +0800
- Repository: `black-ether/gevh`
- Branch: `q5-architecture`
- Baseline: `e33eca0dbffb84efdff5b3f46ac7b3ac7d92e0b9`

## Current report

- **Outcome**: done — vt100 fallback removed; Alacritty is the sole terminal emulator backend. Implementation awaits independent evaluation.
- **Implementation revision**: `4c90926a343217dbbedb1b86e9e2c2befccc6838` (branch `q5-architecture`).
- **What changed**: removed `src/pty/emulator/vt100.rs`, the `vt100` dependency, and all backend Cargo features; made `alacritty_terminal =0.26.0` unconditional; regenerated `Cargo.lock` removing only the `vt100` package (228 → 227); removed compile-time backend selection and `supports_scrollback_selection` with simplified call sites; deleted obsolete feature gates and vt100 expectation branches while retaining all tests; updated `README.md`, `docs/TERMINAL.md`, and `MAP.md`. Production Rust net -214 lines; test Rust net -31 lines.
- **How**: followed the audit sequence directly in place on the existing branch and Cargo target (`--jobs 1`, serial tests); preserved `Emulator`, normalized screen/input types, Alacritty compatibility shims, and historical records.
- **Verification**: baseline and post-change `cargo test --all-targets --jobs 1 -- --test-threads=1` passed (1021 lib + 10 main + 1 integration, 24 ignored, 0 failed), including all 12 emulator conformance tests, the previously gated scrollback selection tests, mouse/input, bracketed paste, asynchronous delivery, recording and lifecycle tests. `cargo build --release --jobs 1` passed. Clippy and formatting match the existing baseline findings exactly (29 pre-existing clippy errors; same pre-existing fmt diff hunks in 14 files), with no unrelated cleanup. `Cargo.lock` diff is vt100-only; active-source/config/docs sweep is clean. No manual Windows or cross-platform verification was performed.
- **Left over**: owner manual Windows acceptance checklist below; pre-existing clippy/fmt findings; independent evaluation. No next Q5 phase started.

Completed: 2026-12-24 12:07 +0800
- Branch: `q5-architecture`

## Original prompt

# Q5.0 — Terminal backend consolidation

Follow AGENTS.md and Flowork.

Repository: black-ether/gevh
Branch: q5-architecture
Baseline: e33eca0dbffb84efdff5b3f46ac7b3ac7d92e0b9

Reference: Q5.0-VT100-REMOVAL-AUDIT.md
"C:\Users\ncode\scripts\gev-docs\Q5.0-VT100-REMOVAL-AUDIT.md"

## Objective

Remove the vt100 fallback and make Alacritty the sole terminal emulator, eliminating the dual-backend build and verification configurations.

Preserve the behavior of the existing default build.

## Approved scope

1. Remove the vt100 dependency, implementation and backend feature flags.
2. Make alacritty_terminal an unconditional dependency without changing its pinned version.
3. Regenerate Cargo.lock without unrelated dependency upgrades.
4. Remove compile-time backend selection and the scrollback selection capability predicate, simplifying its call sites.
5. Retain the Emulator façade, normalized screen and input types, and Alacritty compatibility shims.
6. Retain all existing emulator conformance and shell identity tests. Remove obsolete feature gates and vt100-specific expectations.
7. Update active documentation and build instructions to reflect the single backend. Preserve historical records.

Follow the audit's implementation sequence where applicable.

## Constraints

- No terminal behavior changes beyond removing the fallback configuration.
- No unrelated dependency upgrades.
- No session ownership, snapshot, document construction or presentation refactoring.
- No broad formatting or lint cleanup.
- No historical task record rewriting.
- Preserve scratch/diff-tab-prototype and research/pi-harness.
- No push or merge.

## Verification

Establish the baseline and verify the resulting single configuration.

On Windows, use the existing Cargo target directory, limit compilation to one job and execute tests serially. Do not create additional build worktrees or target directories. Do not modify exsisting documents in the repo.

Run:

```bash
cargo test --all-targets --jobs 1 -- --test-threads=1
cargo build --release --jobs 1
cargo clippy --all-targets --jobs 1 -- -D warnings
cargo fmt -- --check
```

Compare formatting and clippy findings against the existing baseline. Do not fix unrelated pre-existing findings.

Specifically verify:

- All 12 emulator conformance tests.
- Previously feature-gated scrollback selection tests.
- Mouse tracking and input encoding.
- Bracketed paste and asynchronous input delivery.
- Terminal recording and lifecycle tests.
- No remaining vt100 dependency or active backend-selection feature.
- No unintended Cargo.lock changes.
- No stale backend references in active source, configuration, build instructions or documentation.

Prepare a concise manual Windows acceptance checklist for the owner covering terminal interaction, scrollback selection, mouse handling, resizing and recording.

Report actual verification results. Do not claim manual or cross-platform verification that was not performed.

## Closeout

Record the implementation revision, actual source reduction, dependency changes, retained abstractions, verification results and remaining limitations.

Leave the implementation awaiting independent evaluation.

Do not begin the next Q5 phase.

## Requirements checklist

- [x] Remove vt100 dependency, implementation and backend feature flags.
- [x] Make `alacritty_terminal =0.26.0` unconditional; regenerate `Cargo.lock` with only `vt100` removed.
- [x] Remove compile-time backend selection and `supports_scrollback_selection` predicate/call sites.
- [x] Retain `Emulator` façade, normalized screen/input types and Alacritty compatibility shims.
- [x] Retain all emulator conformance and shell identity tests; remove obsolete gates and vt100 expectations.
- [x] Update active docs/build instructions; preserve historical records.
- [x] Baseline and post-change verification commands, grep sweep, Cargo.lock check and manual Windows checklist.
- [x] Commit, archive task record, report; leave awaiting independent evaluation.

## Implementation summary

- Removed `src/pty/emulator/vt100.rs`, the `vt100` dependency, and the `default`/`alacritty`/`vt100` Cargo features.
- Made `alacritty_terminal = { version = "=0.26.0", default-features = false }` unconditional; `Cargo.lock` regenerated with only the `vt100` package and its `gevh` dependency entry removed (228 → 227 packages, no upgrades).
- Made `src/pty/emulator/mod.rs` import the Alacritty engine unconditionally; deleted `Emulator::supports_scrollback_selection` and `PtyTab::supports_scrollback_selection`; simplified both `src/app/input_mouse.rs` call sites so selection starts whenever the shell exists.
- Retained the `Emulator` façade, `ScreenSnapshot`/`Cell`, `InputModes`/`MouseTracking`/`MouseEncoding`, selection API, and Alacritty `CompatTerm`/`Listener` compatibility shims.
- Retained all 12 emulator conformance tests and all shell identity tests; removed the 12 obsolete `#[cfg(feature = "alacritty")]` attributes and the vt100-specific expectation branches.
- Updated `README.md`, `docs/TERMINAL.md`, and `MAP.md`; left `tasks/archive/` historical records untouched.
- Actual source reduction: production Rust net -214 lines (`vt100.rs` -184, `emulator/mod.rs` -15, `pty.rs` -4, `input_mouse.rs` -11); test Rust net -31 lines (`emulator/tests.rs` -24, `shell_identity_tests.rs` -7); total Rust net -245 lines. `Cargo.lock` -12 lines (1 package).

## Verification

Baseline at `e33eca0dbffb84efdff5b3f46ac7b3ac7d92e0b9`:

- `cargo test --all-targets --jobs 1 -- --test-threads=1`: passed — lib 1021 passed / 0 failed / 24 ignored; main 10 passed; duration integration 1 passed.
- `cargo clippy --all-targets --jobs 1 -- -D warnings`: failed with 29 pre-existing errors (baseline saved for comparison).
- `cargo fmt -- --check`: failed with pre-existing diffs in 14 files.

After implementation:

- `cargo test --all-targets --jobs 1 -- --test-threads=1`: passed — lib 1021 passed / 0 failed / 24 ignored; main 10 passed; duration integration 1 passed. All 12 `pty::emulator::tests` passed, including the 4 previously gated selection tests and the reflow/1049 expectations. The 3 previously gated shell identity selection/mouse tests passed. Mouse/input mode (`pty::input::tests`), bracketed paste (`pty::paste_tests`, `app::terminal_paste_tests`), asynchronous delivery (`pty::delivery::tests`), recording (`pty::recording::tests`), and lifecycle (`pty::resource_tests`) tests passed.
- `cargo build --release --jobs 1`: passed.
- `cargo clippy --all-targets --jobs 1 -- -D warnings`: failed with the same 29 pre-existing errors; summary diff against baseline is empty.
- `cargo fmt -- --check`: failed with the same pre-existing diff hunks in the same 14 files (only line numbers in `input_mouse.rs` shifted); no new formatting diffs.
- `Cargo.lock` package count is 227; diff contains only removal of the `vt100` package and `gevh`'s `vt100` dependency entry.
- Active-source/config/docs sweep for `vt100`, `supports_scrollback_selection`, and `no-default-features` is clean (only historical `tasks/archive/` records retain references).
- No manual Windows acceptance or cross-platform test execution was performed in this task.

## Manual Windows acceptance checklist for the owner

1. **Terminal interaction**: open a shell, run a command, check typing/arrow/function keys and Ctrl+C; split panes, move focus, switch tabs, and verify the caret and output in each pane.
2. **Scrollback selection**: print >200 lines, wheel/scoll into history, Shift+drag across wrapped and Unicode lines, release to copy, then Ctrl+C and paste into another pane/Notepad; check eviction and clearing with Esc.
3. **Mouse handling**: run a child requesting modes 9/1000/1002/1003/1005/1006; verify press, drag, wheel, SGR/UTF-8 coordinates, alternate-screen 1007 wheel-to-arrow, and Shift override; check the reserved gutter and pane boundaries.
4. **Resizing**: resize the Windows Terminal window and split dividers while output is streaming; verify reflow, scrollback retention, cursor placement, and no PSReadLine/ConPTY errors.
5. **Recording**: start a terminal recording, run output/input/paste/resize/detach/attach, stop and replay/inspect the record; confirm the `recording_end` status, recorded bytes/sequence, and that detach/reattach preserves emulator state.

## Remaining limitations

- Manual Windows interaction and non-Windows platforms were not executed here; the checklist above remains for the owner.
- Pre-existing clippy and formatting findings remain untouched per scope.
- Implementation awaits independent evaluation; no next Q5 phase started.
