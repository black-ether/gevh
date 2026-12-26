Agent: DeepSeek
Start time: 2026-12-26 10:51:14 +0800
End time: 2026-12-26 11:25:34 +0800

- Outcome: done — implemented unique instance-prefix terminal capture/listing and runtime preservation of live terminal tabs across layout switches without introducing another terminal registry or persisting live identities. Focused Windows tests, main tests, release build, and an actual Windows ConPTY interactive smoke against the release binary passed; changes are committed and pushed on `q6-terminal-access`.

## Requirements checklist

- [x] Default human-readable terminal list displays an eight-character instance prefix followed by the existing shell ID.
- [x] Extend the displayed prefix when necessary to distinguish instances.
- [x] Capture accepts both full qualified identifiers and unique qualified prefixes.
- [x] Reject ambiguous prefixes explicitly.
- [x] Preserve canonical full identifiers in JSON output and the IPC protocol.
- [x] Do not introduce bare numeric identifiers.
- [x] Do not resolve an identifier against incomplete discovery when uniqueness cannot be established safely.
- [x] No changes to canonical terminal identity generation.
- [x] Preserve live terminal identity, process, emulator state and recording across layout switches.
- [x] Preserve shell tab names, order, pane placement, active tab and shared terminal relationships across layout switches.
- [x] Switching layouts must not terminate, duplicate or unnecessarily recreate terminal processes.
- [x] Returning to a previously visited layout restores its existing live shell tabs.
- [x] Closing a restored terminal follows the existing terminal closure policy.
- [x] Distinguish terminals hidden in inactive layouts from genuinely detached terminals.
- [x] Ensure terminal list reports the correct placement state.
- [x] Preserve detached-terminal recovery.
- [x] Preserve existing disk layout persistence and fresh application startup behavior.
- [x] Do not persist live process handles or terminal identities across application restarts.
- [x] Use existing workspace and layout ownership mechanisms; no second terminal registry or duplicate emulator state.
- [x] Inspect layout deletion, replacement and reload paths for orphaned terminal ownership.
- [x] Verify full and abbreviated identifier capture; prefix collisions, stale identifiers and incomplete discovery.
- [x] Verify repeated switching between two layouts containing running terminals.
- [x] Verify stable terminal IDs and process identities across switches.
- [x] Verify continued command execution while a layout is inactive.
- [x] Verify restored tab names, order and placement.
- [x] Verify shared terminals and detached-terminal recovery.
- [x] Verify closing restored terminals without leaking resources.
- [x] Verify correct terminal list placement reporting.
- [x] Verify fresh application startup from persisted layouts.
- [x] Record implementation and verification in this primary Flowork task record.
- [x] Commit and push after finish.

## What changed

- `src/ipc/identity.rs`: added `TerminalReference` parsing `<instance-prefix>:<canonical-shell-id>` with an eight-character minimum and full 32-character acceptance. `InstanceId` generation and canonical `QualifiedTerminalId` remain unchanged.
- `src/ipc/cli.rs`, `src/ipc/mod.rs`, `src/main.rs`: human-readable `terminal list` now uses the shortest unique prefix of at least eight characters per discovered instance; JSON list/capture and all IPC requests/responses keep canonical full IDs. `terminal capture` resolves full or unique prefixes against verified discovery, explicitly rejects ambiguous prefixes (`EXIT_USAGE`), keeps bare numeric IDs rejected, and refuses short prefixes when discovery is incomplete because uniqueness cannot be established; a matched full canonical ID remains safe. Help text updated to `<instance_prefix>:<shell_id>`.
- `src/app/window.rs`, `src/app/persist.rs`: added runtime-only `LayoutKey`, `ParkedLayout` and `ParkedShell` history in `WindowState` (no processes/emulator state duplicated; layout.conf body is reused for normal validated restoration). Leaving a menu-addressable layout parks its body plus group-to-`ShellId` bindings and placement counts; switching back restores the preset/built-in layout with the same live/failed shell resources, tab order, names, pane placement and active tab. Identical live presets saved from the current/built-in layout are matched by body so they reuse those shells. Direct/startup layout loads clear preserved history and retain existing fresh-spawn/detach behavior. Preset overwrite and orphaned preset removal prune parked state; explicit termination records excluded groups so closed terminals are never resurrected.
- `src/app/terminals.rs`, `src/app/terminal_access.rs`: terminal placement is counted across the active and preserved inactive layouts; hidden terminals are reported as attached, not detached, and are excluded from detached recovery counts/views. Explicit termination removes and excludes the shell from every preserved layout.
- `src/app/notes.rs`: layout restoration conflict continuation carries the layout target so deferred preset/built-in switches keep the reuse/parking semantics.
- Tests updated and added in `src/app/detached_tests.rs`, `src/app/layout_tests.rs`, `src/app/ipc_integration_tests.rs`, and `src/ipc/cli.rs`: prefix formatting/collisions/resolution, abbreviated/full/stale/incomplete CLI behavior, repeated preset switches with running terminals, hidden placement reporting, inactive output, shared restored terminals, restored closure/non-resurrection, orphaned preset deletion to detached recovery, and fresh startup from persisted layouts.
- No documentation files changed; the interactive smoke harness and its scratch artifacts were removed.

## How

- Prefix resolution is a transport-neutral addition: `TerminalReference` is parsed at CLI syntax time, then resolved only after bounded discovery against verified live instances. List display computes the shortest unique prefix >= 8 from all discovered live instance IDs; JSON and wire types still construct canonical `QualifiedTerminalId`.
- Layout preservation uses the existing layout serialization/validation/restoration path rather than a second terminal system. `serialize_layout_body` already assigns layout-local group IDs; it now also returns runtime group -> `ShellId` bindings and placement counts. `WindowState::inactive_layouts` stores only this presentation snapshot; `Workspace` remains the sole owner of `PtyTab`/emulator/recording resources. Restoring a parked layout maps saved groups back to existing workspace resources instead of reserving `pending_shells`; excluded groups are skipped and active focus falls back to the nearest surviving tab. Placement counting sums active shells and unique inactive snapshots; equality-deduplicated alias snapshots avoid double counting copies of the same saved layout. Direct restores clear history, preset updates/orphan pruning drop stale entries, and termination removes hidden placements from every parked layout.
- Verification used focused Windows tests with `--jobs 1 --offline -- --test-threads=1`, the existing target, no full unrelated regression suite, and bounded real-PTY tests. An actual Windows ConPTY interactive smoke drove the release binary through real keyboard/mouse layout-menu input and external CLI processes.

## Verification

- Final focused Windows suite (`cargo test --lib --jobs 1 --offline -- --test-threads=1 ipc:: app::ipc_integration_tests app::layout_tests app::detached_tests`): 76 passed, 0 failed, 2 ignored measurement tests. Coverage included CLI parsing/plain/JSON/Unicode, full/abbreviated capture, stale routes, incomplete discovery refusal for short prefixes with full-ID success, prefix collision/ambiguity/resolution helpers, layout preset/built-in reuse, real-PTY inactive execution, shared placements, closure/non-resurrection, orphaned preset deletion to detached recovery, and fresh startup persistence.
- Additional focused runs: `app::detached_tests::removed_preset_releases_its_hidden_terminals_to_detached_recovery`, `app::note_conflict_tests::built_in_layout_and_preset_conflict_preserve_workspace_and_recover`, `app::notes_tests::layout_and_preset_replacement_flushes_and_never_deletes_notes`, `app::resource_lifecycle_tests` (20), and `app::terminal_access_tests` (6) passed. After final clippy-equivalent cleanup (`window.rs` `contains`, test borrows), the affected CLI-prefix and orphan-recovery tests passed (3 passed).
- `cargo test --bin gevh --jobs 1 --offline -- --test-threads=1`: 11 passed, 0 failed.
- `cargo build --release --bin gevh --jobs 1 --offline` passed; release binary used for smoke was rebuilt with the prefix fix. Final post-smoke edits were clippy-equivalent in `window.rs` placement deduplication and test-only borrow cleanup; focused tests passed after them.
- Actual Windows ConPTY interactive smoke against `target/release/gevh.exe` (isolated HOME/GEV_TMP_DIR/APPDATA/CODEX_HOME, 120x32): opened a real shell via Ctrl+R, verified plain list showed the eight-character prefix while JSON kept the canonical full ID, abbreviated and full capture matched, saved presets Alpha/Beta through the real layout menu/mouse+keyboard, observed a delayed command complete while Alpha was hidden in Columns, switched repeatedly between Alpha and Beta with stable terminal IDs and attached placement for hidden terminals, verified no detached entries, confirmed layout.conf retained both presets and active terminal tabs, and restarted a fresh release process from the persisted layout with one freshly spawned attached terminal. Output marker: `Q63_C1_INTERACTIVE_SMOKE_OK`.
- `cargo clippy --lib --bins --tests --jobs 1 --offline` completed with pre-existing unrelated warnings; introduced warnings in `window.rs` (`manual_contains`) and `cli.rs` test borrows were corrected. No warnings in changed production code remained after correction. Temporary smoke harness/examples and task scratch files were removed.

## Left over

- No scrollback CLI, terminal input injection, new IPC operations, general layout redesign or documentation changes were added.
- Cross-platform runtime verification and unrelated full regression suites were intentionally not repeated per scope; Windows focused tests and release-binary interactive smoke were performed.
- No uncommitted task-owned repository changes remain after the closing commit and push.

## Original prompt
