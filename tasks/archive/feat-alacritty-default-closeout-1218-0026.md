# feat: Alacritty default engine and migration closeout

- Agent: pi
- Started: 2026-12-18 00:25:57 +0800
- Completed: 2026-12-18 00:30:17 +0800
- Branch: q1-terminal-engine-migration

## Report

- Outcome: done — Alacritty is the default compile-time backend and vt100 remains an optional fallback; final verification passes.
- What changed:
  - `Cargo.toml`: default feature is now `alacritty`; `vt100` remains an optional feature (`--no-default-features --features vt100`); dependency comments updated.
  - `README.md` and `docs/TERMINAL.md`: documented the default Alacritty emulator and exact vt100 fallback build/run commands; README dependency list now reflects `alacritty_terminal` with optional `vt100` fallback.
  - Updated stale backend wording in `src/pty.rs`, `src/pty/emulator/{mod,vt100,alacritty}.rs` and `src/ui.rs`. No emulator boundary, backend isolation, behavior or runtime selection changes.
  - `src/pty/emulator/alacritty.rs`: initialized `Config` with a struct literal to fix the `clippy::field_reassign_with_default` error now reached by default `-D warnings` builds.
  - Included the maintainer's pre-existing token-usage additions to the two archived task records.
- How: switched the Cargo default feature to `alacritty`, kept compile-time-only backend selection, and made factual documentation/comment updates.
- Verification:
  - `cargo fmt --all -- --check` — passed.
  - `cargo clippy --offline --locked --all-targets -- -D warnings` — passed.
  - `cargo test --offline --locked --all-targets -- --test-threads=4` — passed: 453 lib (12 ignored), 5 main, 1 `duration_terminal`.
  - `cargo build --offline --locked --release` — passed.
  - `cargo check --offline --locked --no-default-features --features vt100 --all-targets` — passed.
  - `cargo test --offline --locked --no-default-features --features vt100 pty::emulator::tests -- --test-threads=4` — 8 passed.
  - `cargo tree --offline --locked -e features -i alacritty_terminal` — default feature includes `alacritty_terminal v0.26.0`; `vt100` is absent from the default tree.
- Release binary size (Windows, `target/release/gevh.exe`): before edit default vt100 `3,120,128 B`; final default Alacritty `3,238,400 B`.
- Exact launch commands:
  - Default (Alacritty): `cargo run --release`
  - Fallback (vt100): `cargo run --release --no-default-features --features vt100`
- Left over: none. `experiments/`, the experimental branch and untracked `bash.exe.stackdump` were left untouched; no `MAP.md` or `PLAN.md` changes; committed locally only, not pushed or merged.

## Original prompt

Q1.1c — Alacritty Default Engine and Migration Closeout

Repository: gevh

Branch: `q1-terminal-engine-migration`

Latest accepted implementation: `b518e0f`

before you start, follow AGENTS.md, create the task record for this session and log the log start time before you do anything else

## Context

Q1.0 established the advantages of alacritty_terminal 0.26.0 over vt100 0.18.1.

Q1.1a introduced an isolated emulator boundary with both backends.

Q1.1b implemented scrollback-aware terminal selection. Both backend test suites passed, and the maintainer has physically tested and accepted the new selection behavior.

## Implementation

- Make Alacritty the default Cargo feature.
- Retain vt100 as an optional compile-time fallback.
- Ensure ordinary `cargo build --release` and `cargo run --release` use Alacritty.
- Preserve the existing emulator boundary, backend isolation and terminal behavior.
- Do not introduce runtime engine selection.
- Update relevant terminal documentation and README dependency/build information to reflect the new default and fallback command.
- Make only factual documentation changes directly related to this migration.

## Verification

Run one final verification gate against the new default:

- `cargo fmt --all -- --check`
- `cargo clippy --offline --locked --all-targets -- -D warnings`
- `cargo test --offline --locked --all-targets -- --test-threads=4`
- `cargo build --offline --locked --release`

Verify that the optional vt100 backend still compiles and passes focused emulator tests.

Do not repeat Q1.0 benchmarks or the previous comprehensive dual-backend test suites.

## Housekeeping

about the modified task records, i just manully added the token usage and forget to add them, you can commit the change all together.

Do not delete the experimental branch or its artifacts.

Record the final release binary size and exact default/fallback launch commands.

No MAP.md or PLAN.md changes.

Commit locally. Do not push or merge.

Stop after reporting.

## Requirements checklist

- [x] Alacritty is the default Cargo feature; vt100 retained as optional fallback.
- [x] Default release build/run use Alacritty; no runtime engine selection.
- [x] Emulator boundary, backend isolation and terminal behavior preserved.
- [x] Terminal docs and README updated with default and fallback commands.
- [x] Final verification gate passes on default backend.
- [x] vt100 fallback compiles and passes focused emulator tests.
- [x] Modified task records committed together.
- [x] Final release binary size and exact default/fallback launch commands recorded.
- [x] No MAP.md or PLAN.md changes; branch and artifacts retained; committed locally, not pushed/merged.

## Plan

1. Inspect Cargo features, docs, README and existing task records.
2. Switch default feature to Alacritty and update factual docs.
3. Run verification gate and focused vt100 checks.
4. Record binary size and commands, archive task, commit locally.
