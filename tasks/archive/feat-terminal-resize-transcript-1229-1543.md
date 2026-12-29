Agent: pi (DeepSeek-V4.1-Flash-1214)
Start time: 2026-12-29T15:43:00+08:00
End time: 2026-12-29T16:28:00+08:00

- Outcome: done — added additive v1 `terminal resize` and `terminal transcript` IPC/CLI verbs over the existing Kill/Capture pattern. `resize` validates with the existing geometry limits, calls `PtyTab::resize`, reports previous/new dimensions, and records the resize event. `transcript` fetches only recording metadata over IPC, reads the local JSONL recording, renders decoded output/input/resize/gap records with a 2,000-line default tail, and handles partial live lines plus distinct missing/disabled/failed exits. Docs/help updated, focused Windows and Linux suites passed, cross-target all-target checks passed, and the required 40x10→160x48 wrap/unwrap smoke passed. Committed and pushed with this closing commit as instructed; see Verification for exact state.

## Requirements checklist

- [x] `gevh terminal resize <selector> --cols <n> --rows <n> [--json]` IPC operation follows Kill/Capture pattern across protocol Operation, wire request/result, App dispatcher, and CLI parsing.
- [x] Resize validates with existing `validate_terminal_geometry` in CLI, protocol, and App access paths (same bounds as `terminal new --cols/--rows`); no new limits.
- [x] Server dispatcher calls existing `PtyTab::resize` (`src/pty.rs:1201`) so PTY, emulator, and recording resize event stay consistent; no new geometry authority and later attach/TUI viewport changes still win.
- [x] Resize `--json` reports selector plus previous and new dimensions; plain output is one line; exit codes mirror kill (no instance 3 / unknown selector 6 / success 0); never auto-starts a server.
- [x] `gevh terminal transcript <selector> [--tail <lines>] [--json]` adds an additive IPC operation returning only recording id, path, and state; CLI reads the file locally, never streaming contents over IPC.
- [x] Plain transcript rendering: decoded output bytes lossily in record order, input as `[input:<origin>] <text>`, resize as `[resize <cols>x<rows>]`, gap as `[recording gap: <dropped_events> events, <dropped_bytes> bytes]`; gaps never silently omitted.
- [x] Transcript bounded to last 2,000 rendered lines by default; `--tail <lines>` overrides; `--tail 0` shows all; bound stated in `--help`.
- [x] Transcript `--json`: one object with recording id/state/complete flag plus bounded records (seq, timestamp, kind, origin where present, decoded text); no base64 in JSON output.
- [x] Live recordings tolerate a partial final line by skipping it without error; missing/disabled/failed recordings give clear stderr errors and distinct exit codes 14/15/16 with no empty success.
- [x] Neither verb auto-starts a server. Transcript works for exited-but-retained terminals while the selector still resolves; no retention widening.
- [x] Focused tests cover resize parse/validation/dispatch, geometry visible in `list --json` after resize, resize event present in recording, and transcript rendering for input origins, resize, gap, partial last line, `--tail` bound, and missing/disabled/failed recording errors.
- [x] Windows and Linux focused suites and all-target checks passed; CI state reported in Verification/Left over.
- [x] Smoke passed: create 40x10, run wrapping command, resize to 160x48, re-run, capture shows unwrapped; transcript shows both runs with the resize marker between them.
- [x] Updated `docs/TERMINAL-ACCESS.md` and terminal `--help` (plus top-level help lines) for both verbs, plainly stating recordings contain raw input including typed passwords and raw output with no secrets filter, to treat recording files like shell history.

## What changed

- `src/pty.rs`, `src/pty/recording.rs`: made the existing `PtyTab::recording_id`, `recording_status`, and `recording_capture` accessors available outside `#[cfg(test)]` (and underlying recorder capture/id accessors) for server-side metadata without exposing file contents.
- `src/app/terminal_access.rs`, `src/app.rs`, `src/lib.rs`: added `TerminalResize` (`previous`, `dimensions`), `TerminalRecording`, `TerminalRecordingState` (`active`, `complete`, `incomplete`, `failed`, `disabled`, `missing`), `App::resize_terminal` (validates geometry, resolves existing/missing/unknown terminal, calls `PtyTab::resize`, returns previous/new actual dimensions), and `App::recording_terminal` (metadata only; derives disabled when both input and output capture are off, failed from recorder status, missing when no path/recorder exists). Re-exported new types.
- `src/ipc/protocol.rs`: additive v1 `Operation::Resize { terminal, columns, rows }` and `Operation::Recording { terminal }`; wire request `resize` carries geometry JSON in the existing `text` field and `recording` uses `id` (so an older strict v1 server still reaches structured `unknown_operation`); `WireResizeTerminal`, `WireRecordingState`, wire result arms `Resize { terminal, previous, dimensions }` and `Recording { terminal, recording_id, path, state }`; request validation rejects malformed fields and invalid geometry with `invalid_geometry`; response limits/decoding/identity validation updated. `recording`/`transcript` incoming op aliases both resolve to the metadata operation.
- `src/ipc/client.rs`, `src/ipc/mod.rs`: added `request_resize`, `request_recording`, and `request_transcript` alias plus remote response types and all mismatched-response exhaustive arms.
- `src/ipc/app.rs`: dispatches `Resize` and `Recording` through the existing instance-id check and App access methods.
- `src/ipc/transcript.rs` (new): local JSONL v1 reader/renderer with standard padded base64 decoding, lossy UTF-8 text conversion, streaming `BufRead` line parsing that skips a newline-less final partial line, format/version/encoding validation, rendered-line tail trimming including partial-record trimming, recording_end complete capture, RFC3339 timestamp formatting, input/resize/gap rendering, and unit tests for origins/resize/gap/partial line/tail/malformed input.
- `src/ipc/cli.rs`: strict `resize` parsing (`--cols`, `--rows` required, `--json`, `--help`, duplicate/unknown rejection, existing dimension limits and geometry validation), strict `transcript` parsing (`--tail` nonnegative integer default 2,000, `--tail 0` all, `--json`), `TerminalCommand::Resize`/`Transcript`, local selector resolution with existing no-instance/stale exits and no auto-start, resize plain/JSON receipts, transcript local file read after metadata check, distinct recording exit constants `EXIT_RECORDING_MISSING=14`, `EXIT_RECORDING_DISABLED=15`, `EXIT_RECORDING_FAILED=16`, transcript plain/JSON output with no base64, help text including sensitive-recording warning and tail bound, parser tests, and top-level `src/main.rs` help lines.
- `src/ipc/tests.rs`, `src/app/ipc_integration_tests.rs`: added protocol round-trip/old-wire-field/old-unknown-operation/validation tests; integration tests for resize geometry/list JSON/resize recording event/unknown selector, transcript plain/JSON/input origin/resize/tail/partial final line/exited-retained, and missing/disabled/failed distinct errors.
- `docs/TERMINAL-ACCESS.md`: documented both commands, geometry/authority/resize JSON and exits, transcript local-read/tail/JSON/partial/error semantics, raw-input/no-filter warning (treat like shell history), and exit codes 14–16.

## How

- `resize` reuses the existing `validate_terminal_geometry` bounds at all three layers and calls `PtyTab::resize` directly from the App access layer, so emulator, master PTY and recorder resize events stay in one path and later attach/local viewport sizes remain authoritative. The protocol payload is nested JSON in the existing `text` field for old-server field compatibility.
- `transcript` separates metadata discovery from content transfer: the server only returns the existing recording id/path/state over the bounded IPC frame, and the CLI reads the JSONL recording from the local filesystem. The reader streams complete newline-terminated lines, skips an incomplete trailing line, decodes base64 bytes to lossy text, and retains only the last N rendered line pieces so both memory/output stay bounded by default. Recording metadata distinguishes missing (no path/recorder), disabled (both capture flags off), failed (recorder failed state) and incomplete (renderable with complete false) before local reading.
- Exit codes 14/15/16 were added for missing/disabled/failed transcript recordings so none can look like empty success; resize reuses the existing selector/kill exit mapping.

## Verification

- Repository/branch: started on `feat/headless-server` at `462824c` (`Decode Windows Terminal Win32 key records`), clean except pre-existing owner-modified `tasks/archive/fix-unix-signal-waitid-1228-2030.md` (left untouched and unstaged). Scratch resources under `../scratch/gevh/terminal-resize-transcript*` and temp logs removed.
- Windows focused suite final: `cargo test --lib --jobs 1 --offline -- --test-threads=1 ipc:: pty:: app::ipc_integration_tests app::terminal_access_tests app::terminal_recording_tests app::detached_tests` → **285 passed, 0 failed, 4 ignored**.
- Windows bin tests final: `cargo test --bin gevh --jobs 1 --offline -- --test-threads=1` → **13 passed, 0 failed**.
- Linux (WSL Debian, rustc/cargo 1.98.1) focused suite final with separate scratch target dir: same focused filter → **294 passed, 0 failed, 5 ignored**; Linux bin tests → **13 passed, 0 failed**.
- All-target checks final: `cargo check --all-targets --jobs 1 --offline` (Windows) passed; `cargo check --target x86_64-unknown-linux-gnu --all-targets --jobs 1 --offline` passed with only pre-existing Linux dead-code warnings; WSL `cargo check --all-targets` also passed with pre-existing warnings.
- Clippy: `cargo clippy --all-targets --jobs 1 --offline` completed with repository pre-existing warnings only; changed new code was cleaned of introduced warnings (`is_multiple_of`, single-match test binding); no warnings in new transcript/protocol/client/app/pty/terminal-access files.
- Formatting: changed Rust files formatted with `rustfmt --edition 2021 --config skip_children=true`; `git diff --check` clean (only line-ending notices).
- Smoke (isolated Windows debug binary with isolated HOME/USERPROFILE/GEV_TMP_DIR/APPDATA, real headless server and CLI): created `smoke` at 40x10, ran a 62-character marker command, capture JSON at 40x10 had wrapped rows and no full-marker row; resized to 160x48 (`previous {40,10}`, `new {160,48}`), cleared and re-ran marker, capture JSON at 160x48 had an unwrapped row containing the full marker; transcript plain had resize index 600 with marker occurrences 4 before and 5 after `[resize 160x48]`; transcript JSON had `state: "active"` and no `bytes` fields/base64. Scratch removed and server stopped cleanly.
- CI state: not dispatched/run; branch push occurs with this closing commit per task instruction. No merge performed.

## Left over

- Out of scope intentionally untouched: emulator scrollback, attach scrollback navigation, read-only/no-inject gating, retention changes, and merge.
- macOS runtime/compile was not run locally (target not available); shared Unix code was exercised by Linux WSL focused suites and the Linux/Windows cross-target checks. CI remains unverified until run.
- Pre-existing modified `tasks/archive/fix-unix-signal-waitid-1228-2030.md` remains an owner change outside this task and was not committed by this task.

## Original prompt
