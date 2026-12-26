Agent: DeepSeek
Start time: 2026-12-26 11:30:06 +0800
End time: 2026-12-26 11:57:03 +0800

- Outcome: done — implemented per-instance unique terminal resource names, conflict-rejecting manual renames, deterministic duplicate-name layout restoration, and name/instance-qualified-name CLI capture resolved at the CLI boundary without IPC protocol changes or a second terminal registry. Focused Windows tests, main tests, clippy inspection, release-binary build and an actual Windows ConPTY multi-instance interactive smoke passed; changes are committed and pushed on `q6-terminal-access`.

## Requirements checklist

- [x] Automatically assign unique default terminal names `bash`, `bash-2`, `bash-3`.
- [x] Reject conflicting manual terminal renames.
- [x] Enforce terminal-name uniqueness across visible, hidden, detached and retained exited terminals within each instance.
- [x] Shared placements retain the same terminal name.
- [x] Preserve terminal names across layout switches.
- [x] Handle duplicate names in persisted layouts deterministically.
- [x] Support `gevh terminal capture <name>`.
- [x] Support instance-qualified names for multi-instance disambiguation.
- [x] Preserve existing abbreviated and full canonical ID capture support.
- [x] Reject ambiguous names and unsafe resolution against incomplete discovery.
- [x] Prioritize names in human-readable inventory while retaining abbreviated IDs.
- [x] Preserve full canonical IDs in JSON output.
- [x] Resolve names at the CLI boundary without changing the IPC protocol or introducing another terminal registry.
- [x] Run focused Windows tests and an interactive smoke test covering naming, renaming, layout preservation, shared placements, ambiguity and all supported capture selectors.
- [x] Do not repeat unrelated regression suites or release measurements.
- [x] Record implementation and verification in the primary Flowork task record.
- [x] Commit and push after finishing.

## What changed

- `src/app/terminals.rs`: resource names now live in the existing `ShellOptions.title` metadata on each `Workspace` shell/missing placeholder or pending restoration slot; no second name registry was added. New live shells, failed placeholders and pending restored shells receive the first free name from the executable label (`bash`, `bash-2`, `bash-3`, …), avoiding every resource already in the instance. `terminal_resource_names` scans live/detached/hidden/exited shells, failed placeholders and pending slots; shared placements reference one resource and reserve one name. `rename_shell` rejects trimmed empty names and names already used by another resource without mutating state; `Some(same)` is allowed, `None` assigns a fresh unique shell-derived default. The prompt retains errors on rejection. Detached unavailable entries now show the assigned resource name.
- `src/app/persist.rs`: every newly reserved restored terminal receives a deterministic unique name in pane-id/strip order. Duplicate persisted names keep the first name and receive `-2`, `-3`, … in order; existing detached/resource names also reserve their names before restored slots. Reused shared shells are matched before naming so they retain their single name, and layout switches that reuse parked `ShellId` resources preserve names unchanged.
- `src/ipc/identity.rs`, `src/ipc/mod.rs`: added `TerminalSelector` and `TerminalSelectorError`. Selectors cover existing `<instance-prefix>:<shell-id>` canonical ID references, `<name>`, and `<instance-prefix>:<name>`. Bare numeric selectors remain rejected. Invalid prefix lengths, uppercase prefixes, malformed numeric suffixes and malformed qualified-name colons are rejected explicitly, preserving existing `TerminalReference` ID parsing.
- `src/ipc/cli.rs`, `src/main.rs`: `gevh terminal capture` now accepts names/instance-qualified names alongside full and abbreviated canonical IDs. Qualified names resolve the instance (including exact full-ID safety during incomplete discovery), list only that instance, match exact `summary.title`, reject zero/multiple matches, then send the existing canonical `capture` request. Bare names require complete discovery and a complete bounded inventory; ambiguous names return `EXIT_USAGE` with instance/terminal identities, stale/unknown names return `EXIT_STALE`, and incomplete discovery/inventory returns `EXIT_TIMEOUT` with explicit unsafe-resolution diagnostics. Human-readable `terminal list` prints `name<TAB>short-instance-prefix:shell-id<TAB>status<TAB>dimensions<TAB>placement`, prioritizing names while retaining abbreviated IDs. JSON list/capture and the wire protocol retain canonical full qualified IDs and existing `title` fields. Stdin/stdout behavior and capture output format are otherwise unchanged.
- Tests added/updated in `src/app/terminal_access_tests.rs`, `src/app/layout_tests.rs`, `src/app/detached_tests.rs`, `src/app/tab_interaction_tests.rs`, `src/app/ipc_integration_tests.rs` and `src/ipc/cli.rs`: default suffix naming; conflicts across detached/exited/missing/visible/hidden/shared resources; shared placement name and layout preservation; hidden reservation and switch restoration; deterministic duplicate persisted-name loading and collision with detached resources; UI rename conflict prompt retention; CLI bare/instance-qualified names, instance disambiguation, ambiguous names, unknown names, exited/unavailable name capture, incomplete discovery/inventory refusal, full-ID-with-name safety, canonical abbreviated/full ID round trips, canonical JSON IDs, plain inventory name-first formatting, and selector parsing.
- No documentation files changed; temporary smoke example and logs were removed.

## How

- Naming is metadata on existing terminal resources (`ShellOptions.title`), owned by the existing `Workspace`/`WindowState` lifecycle. Every creation path (`allocate_shell`, `insert_missing_shell`, pending restoration, failed restore) assigns a unique name before or at resource insertion; `rename_shell` validates against all current resource names excluding the target `ShellId`. Layout persistence already serializes field-7 `t=` names; reconstruction resolves duplicate/missing names against existing resources and earlier pending slots in deterministic pane/slot order, while parked-layout reuse keeps the live resource and name untouched.
- CLI name resolution is purely a boundary adapter over existing `request_list` and `request_capture`. `TerminalSelector` is parsed before discovery; names are matched only against the existing `TerminalSummary.title` returned by list, then converted to `QualifiedTerminalId` and sent through the unchanged capture IPC operation. Discovery/instance-prefix safety mirrors canonical ID resolution, and inventory deadlines/failures are treated as unsafe for uniqueness.
- Verification used focused Windows tests with `--jobs 1 --offline -- --test-threads=1` and no unrelated full regression or release measurement suite. The interactive smoke drove the actual release binary through Windows ConPTY with isolated HOME/APPDATA/GEV_TMP_DIR/CODEX_HOME.

## Verification

- Final focused Windows library suite (`cargo test --lib --jobs 1 --offline -- --test-threads=1 ipc:: app::ipc_integration_tests app::terminal_access_tests app::layout_tests app::detached_tests app::tab_interaction_tests app::note_conflict_tests app::notes_tests app::resource_lifecycle_tests app::terminal_replace_confirmation_tests app::workspace_tests`): **196 passed, 0 failed, 2 ignored** (existing release measurements). Includes all new naming, duplicate persistence, shared-layout, rename-conflict, CLI selector/name/disambiguation/incomplete-discovery tests and existing affected layout/detached/lifecycle coverage.
- `cargo test --bin gevh --jobs 1 --offline -- --test-threads=1`: **11 passed, 0 failed**.
- `cargo build --release --bin gevh --jobs 1 --offline` passed (prerequisite for the smoke; no release measurements run/repeated).
- Actual Windows ConPTY interactive smoke against `target/release/gevh.exe` with isolated dirs and 140×36 PTY: opened three shells and observed default names `bash`, `bash-2`, `bash-3`; executed a command in the third and captured it by name; renamed `bash-2` to `Build` through the real tab right-click/Rename shell UI; attempted a conflicting rename of `bash-3` to `Build`, observed the prompt error and unchanged old name, then renamed it to `Logs`; saved preset `Alpha` through the real layout menu; switched to built-in Single, verified hidden processes still executed/captured and their names remained reserved, opened a fourth shell with non-colliding name `bash-2`, verified all resources stayed attached (no detached), returned to Alpha and verified all resource IDs remained identical plus the restored active `Logs` shell accepted a new command; quit cleanly and verified persisted layout.conf retained `[preset Alpha]` and `t=Build`/`t=Logs`; started two fresh release instances from that layout, observed both with the same restored names, verified name-first plain inventory with abbreviated IDs and canonical full JSON IDs, verified bare names (`bash`, `Build`, `Logs`) were rejected as ambiguous with explicit `<instance_prefix>:<name>` guidance; verified short/full instance-qualified names, full/abbreviated canonical IDs, renamed `Build` in the second instance to `C Only` through the real UI, then verified bare `C Only` resolved that instance and bare `Build` resolved the other, while both short/full qualified-name and canonical-ID selectors returned canonical JSON IDs. Marker: `Q63_C2_INTERACTIVE_SMOKE_OK base=bash instances=20bc0a8f25109bceace3c34a2e587ff8,a3ade8eade4aaded214d4dda3f64e74d`.
- `cargo clippy --lib --bins --tests --jobs 1 --offline` completed with existing unrelated warnings; no warnings were reported in the new/changed production code (reported warnings in changed files were pre-existing `persist.rs` type complexity, `tab_interaction_tests.rs` map-clone and `terminal_access_tests.rs` lifetime lint outside added code).
- Task-owned smoke example and scratch logs/isolated dirs were removed after verification.

## Left over

- No IPC protocol, canonical identity generation, layout redesign, scrollback CLI, input injection or documentation changes.
- Cross-platform runtime verification and unrelated full regression suites were intentionally not run per scope; Windows focused tests and Windows release-binary ConPTY smoke were performed.
- Numeric-only names remain inaccessible via bare CLI name selectors because bare numeric identifiers stay rejected to preserve canonical/name ambiguity safety; ordinary names (including spaces, hyphens and Unicode) are supported.
- No uncommitted task-owned repository changes remain after the closing commit and push.

## Original prompt
