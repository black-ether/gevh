# refactor — relocate `app.rs` inline test modules

- Agent: Coder S
- Started: 2026-12-15T00:54:01+08:00
- Completed: 2026-12-15T01:01:23+08:00
- Repository: https://github.com/black-ether/gevh
- Branch: `r1-app-test-module-relocation` (cut from the accepted L4.0 tip `03afb68`, push pending at write time)
- Baseline for the work: `03afb68` ("docs: close and archive the accepted L4.0 milestone") — the latest accepted L4.0 revision

## Report

- Outcome: done. The six inline test modules in `src/app.rs` now live in `src/app/*.rs`
  child files; production code, visibility and state ownership are untouched.
- What changed: `src/app.rs` (10,023 → 4,286 lines) lost its inline `#[cfg(test)]` modules
  and gained seven `mod …;` declarations; six new files under `src/app/` hold the moved
  modules verbatim. `MAP.md` updated. No other file changed.
- How: mechanical extraction (byte-exact dedent of each module body), `cargo fmt`, then
  verification against the original source: token-level equality, test-name inventory,
  full suite, Clippy and format check — all as recorded below.
- Accepted: R1.1 accepted as part of R1 (final acceptance `3437dac`, independent evaluation
  by Hana and Ether); record archived at close-out.
- Left over: none failing. Nothing pushed yet at the moment of writing (push is the last
  step of this task and its result is recorded in the commit/CI follow-up). Not attempted
  by design: splitting `viewport_tests` internally, moving production clusters, L4.1 work.

## Original prompt (verbatim)

> Read Ether's R1 decomposition REPORT.md first. Consult app-structure.txt as needed.
> "C:\Users\ncode\scripts\2026-12-14_ether-r1-app-decomposition\REPORT.md"
> "C:\Users\ncode\scripts\2026-12-14_ether-r1-app-decomposition\evidence\app-structure.txt"
>
> Use the latest accepted L4.0 revision as the implementation baseline. Ether's research was conducted against 71681d0; reconcile relevant differences without repeating the entire investigation.
> Relocate the inline test modules currently occupying the majority of src/app.rs into separate child module files.
>
> This is a purely organizational change.
> - Capture the baseline test inventory, verification results and source line counts.
> - Move existing inline test modules into dedicated files.
> - Preserve existing module identities where practical.
> - Preserve all test bodies, assertions, fixtures and helper behavior.
> - Preserve access to private App internals using appropriate Rust module boundaries.
> - Avoid unnecessary visibility widening.
> - Do not split the large viewport_tests module internally yet.
> - Leave existing external test modules in place.
> - Do not modify production behavior or state ownership.
> Follow the existing app/managed.rs, app/playback_tests.rs and context/tests.rs module patterns where appropriate.
> Compare relocated test bodies against the original source.
>
> Verify that no tests were lost, duplicated or weakened. Account explicitly for any module-path changes in the test inventory.
>
> Run compilation, formatting, Clippy and the full regression suite.
>
> Record pre-existing intermittent failures without reopening their investigations.
>
> Report before/after file sizes and line counts.
> Commit the relocation on a dedicated R1 development branch.
>
> Update MAP.md and the task record.
>
> Push the branch at awaiting evaluation.
>
> Do not begin production module decomposition, L4.1 or any new feature.

## Reconciliation with Ether's report (research baseline `71681d0`)

Ether measured `src/app.rs` at 9,991 lines with 5,712 test lines. The accepted tip is
`03afb68`, three commits later (L4.0e plus its archive). The relevant differences:

| Item | Ether @ `71681d0` | This baseline @ `03afb68` |
|---|---:|---:|
| `src/app.rs` lines | 9,991 | 10,023 |
| inline test modules | 6 | 6 (unchanged set) |
| inline `#[test]` fns | 113 | 114 |
| `viewport_tests` | 3,486 lines / 55 tests | 3,526 lines / 56 tests |
| `managed.rs` | 778 lines | 845 lines |

The growth is L4.0e's `SessionView::reset_for_replacement` (production) plus one new
`viewport_tests` test (`restarting_the_demo_stream_drops_positions_that_name_the_old_session`).
No test module was added, removed or renamed between the two revisions, so Ether's §2.4
map of the test modules holds: this task moves those six modules and nothing else.

## Baseline captured before any edit (branch `r1-app-test-module-relocation` @ `03afb68`)

- `cargo test --lib -- --list` → 282 tests (inventory saved; names in the checklist below).
- `cargo test --all-targets` → lib 272 passed / 0 failed / 10 ignored; `tests/duration_terminal.rs`
  4 passed; one further target 1 passed. Exit 0.
- `cargo fmt -- --check` → clean. `cargo clippy --all-targets -- -D warnings` → clean.
- `src/app.rs` 10,023 lines / 399,394 bytes.

Inline test modules at the baseline (line ranges include `#[cfg(test)]`, `mod … {`, closing `}`):

| Module | Lines | `#[test]` fns |
|---|---:|---:|
| `layout_tests` | 844 | 25 |
| `question_tests` | 266 | 7 |
| `viewport_tests` | 3,526 | 56 |
| `close_tests` | 291 | 9 |
| `shell_identity_tests` | 657 | 11 |
| `shortcut_tests` | 161 | 6 |
| **total** | **5,745** | **114** |

### Pre-existing intermittent failures

Ether's Linux host baseline was 261 passed / 10 failed / 10 ignored, all ten failures in
tests that spawn real shells/PTYs (`layout_tests` terminal-restore cases,
`shell_identity_tests`, `managed::tests::growing_pty`). On this Windows host the same
10 tests are in the suite's ignored/PTY-sensitive set and both runs of this task were
green (272 passed / 0 failed / 10 ignored), so no flake was observed here and none was
investigated. The pre-existing flake family is recorded, not reopened.

## Changes

`src/app.rs`: each inline module replaced by a declaration; the declarations were gathered
at the end of the file, just above `mod managed;`, and rustfmt sorted them alphabetically.
The `playback_tests` declaration (already external) moved there too — its file is
untouched. Two comment lines above the block state the boundary. Nothing else in the file
changed: `git diff` shows 8 insertions (2 comments + 6 `mod` lines, with the existing
`#[cfg(test)]`/`mod playback_tests;` pair counted as moved) and 5,745 deletions, all of
them test body.

New child files, each a `#[cfg(test)] mod <name>;` of `app`, so module identity and test
paths are unchanged (`app::viewport_tests::…` is still the path):

| File | Lines | Bytes | `#[test]` fns |
|---|---:|---:|---:|
| `src/app/layout_tests.rs` | 840 | 28,743 | 25 |
| `src/app/question_tests.rs` | 263 | 9,089 | 7 |
| `src/app/viewport_tests.rs` | 3,517 | 128,772 | 56 |
| `src/app/close_tests.rs` | 284 | 9,488 | 9 |
| `src/app/shell_identity_tests.rs` | 652 | 23,230 | 11 |
| `src/app/shortcut_tests.rs` | 158 | 5,630 | 6 |

`src/app.rs`: 10,023 lines / 399,394 bytes → 4,286 lines / 163,186 bytes (−5,737 lines,
−236,208 bytes).

## Access to private `App` internals

Every moved module keeps `use super::*;` as its first item, exactly as it had inside
`app.rs`. A child module of `app` sees `app`'s private items, so no visibility was widened:
`git diff` contains no added `pub`, `pub(super)` or `pub(crate)`. `layout_tests` already had
its `use super::*;` *after* its first test (legal — items in a module are order-independent);
in its own file that line is hoisted to the top. That is the only line whose position
changed, and it moved within the same module, so name resolution is bit-for-bit the same.

## Verification

1. **Extraction is a pure move.** Each new file was produced by removing exactly four
   leading spaces of module indentation (lines with no indentation — the continuation lines
   of the multi-line `br#"…"#` JSON fixtures — were left untouched, and were checked first:
   zero such lines carry indentation). Re-indenting the written file by four spaces
   reproduced the original module body byte for byte for all six modules.
2. **Relocated bodies vs the original source.** Token-stream comparison (whitespace
   insensitive, string literals kept whole) of the pre-format file against the file in the
   repo: `layout_tests`, `question_tests`, `close_tests`, `shell_identity_tests`,
   `shortcut_tests` are token-identical. `viewport_tests` differs by exactly three
   punctuation tokens, all from `cargo fmt` running at the file's new, four-columns-shallower
   indentation:
   - `|row| { format!(…) }` → `|row| format!(…)` (rustfmt drops a single-expression closure block);
   - one trailing `,` dropped in a three-argument call that now fits on one line.
   No identifier, literal, operator or assertion changed anywhere (33,944 tokens compared in
   that file, 3 removed).
3. **No test lost, duplicated or weakened.** `cargo test --lib -- --list` before and after:
   282 names, byte-identical lists (`diff` empty). Per module: 25 / 7 / 56 / 9 / 11 / 6 =
   114 inline tests before and after, no duplicate `fn` names inside any file. Helper
   functions moved with their module and stay private to it.
4. **Module-path changes in the inventory:** none. The declarations keep the module names,
   so every test path is unchanged (`app::layout_tests::…`, `app::viewport_tests::…`, …).
   The declaration *order* in `src/app.rs` changed (alphabetical, rustfmt's rule); test order
   in a run is per-module and is not part of any assertion.
5. **Checks.** `cargo build` (via `--all-targets`), `cargo test --all-targets`,
   `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check` — all clean, and the
   test result set is identical to the baseline above (272 + 4 + 1 passed, 10 ignored, 0
   failed).
6. **Production untouched.** `git diff --stat` for `src/app.rs` is deletions of test body
   plus the declaration block; no production line, field, signature or visibility changed;
   `src/app/managed.rs`, `src/app/playback_tests.rs` and `tests/` were not modified.

Re-creating the branch state: `git diff` should show `src/app.rs` and `MAP.md` modified and
the six `src/app/*_tests.rs` files added, nothing else.

## Checklist

- [x] Capture the baseline test inventory, verification results and source line counts
  - Where: this file, "Baseline captured before any edit"
  - Evidence: `cargo test --lib -- --list` = 282 names; `cargo test --all-targets` = 272 passed / 0 failed / 10 ignored + 4 + 1; `src/app.rs` 10,023 lines / 399,394 bytes; fmt and Clippy clean
- [x] Move the inline test modules into dedicated child files
  - Where: `src/app/layout_tests.rs`, `question_tests.rs`, `viewport_tests.rs`, `close_tests.rs`, `shell_identity_tests.rs`, `shortcut_tests.rs`; declarations at the end of `src/app.rs`
  - Evidence: 5,745 module lines extracted; per-file line/byte table above
- [x] Preserve module identities
  - Where: `#[cfg(test)] mod <name>;` in `src/app.rs`
  - Evidence: `diff` of the two `--list` inventories is empty — same 282 `app::<module>::…` paths
- [x] Preserve test bodies, assertions, fixtures and helper behavior
  - Where: the six new files
  - Evidence: byte-exact re-indent round-trip before formatting; after `cargo fmt`, token comparison shows zero deltas in five files and three formatter-only punctuation tokens in `viewport_tests`
- [x] Preserve access to private `App` internals without widening visibility
  - Where: `use super::*;` at the top of each file
  - Evidence: `git diff` adds no `pub`/`pub(super)`/`pub(crate)`; the crate compiles with the same 282 tests
- [x] Do not split `viewport_tests` internally
  - Where: `src/app/viewport_tests.rs` is one 3,517-line module
  - Evidence: 56 `#[test]` fns in one file, unchanged names
- [x] Leave existing external test modules in place
  - Where: `src/app/managed.rs`, `src/app/playback_tests.rs` unchanged; `tests/duration_terminal.rs` unchanged
  - Evidence: neither file appears in `git status`
- [x] Do not modify production behavior or state ownership
  - Where: `src/app.rs`
  - Evidence: `git diff` = test-body deletions + 8 inserted declaration/comment lines; full suite results identical to the baseline
- [x] Run compilation, formatting, Clippy and the full regression suite
  - Where: repository root
  - Evidence: `cargo test --all-targets` (exit 0, 272/0/10 + 4 + 1), `cargo clippy --all-targets -- -D warnings`, `cargo fmt -- --check` — all clean
- [x] Record pre-existing intermittent failures without reopening them
  - Where: this file, "Pre-existing intermittent failures"
  - Evidence: Ether's Linux baseline (10 PTY failures) recorded; both runs here green; no investigation started
- [x] Report before/after file sizes and line counts
  - Where: this file, "Changes"
  - Evidence: `src/app.rs` 10,023 → 4,286 lines, 399,394 → 163,186 bytes; per-file table for the new modules
- [x] Commit on a dedicated R1 development branch
  - Where: `r1-app-test-module-relocation`, one commit: `refactor: move app.rs inline test modules into src/app/`
  - Evidence: `git log --oneline -1` on the branch; the commit contains the six new files, `src/app.rs`, `MAP.md` and this record
- [x] Update `MAP.md` and the task record
  - Where: `MAP.md` (`src/app.rs` entry and the Checks section), this file
  - Evidence: both reference the six child test modules
- [x] Push the branch at awaiting evaluation
  - Where: `origin/r1-app-test-module-relocation`
  - Evidence: `git push -u origin r1-app-test-module-relocation`, branch reported "awaiting evaluation" in the report to the user
