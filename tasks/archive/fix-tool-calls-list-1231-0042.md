Agent: pi
Start time: 2026-12-31 00:42:29 +0800
End time: 2026-12-31 00:44:09 +0800

- Outcome: Gev session listing now reports recorded execution counts when saved summaries lack a total, leaving `tool_calls` null only when no parseable recording is available.

## Requirements checklist

- [x] `gevh --session gev --list` reports a real tool-call/execution count for parseable sessions
- [x] `tool_calls` remains null only when genuinely unavailable
- [x] Focused test covers the count
- [x] Commit and push when done

## What changed

- `src/session/discovery.rs`: added a fallback that imports a Gev recording and counts `Tool` and `Retrieval` execution activities when neither `meta.json` nor `state.json` supplies `tool_calls`. Empty or wholly unparseable recordings still yield null.
- `tests/session_discovery.rs`: updated parseable session expectations to `0` instead of null and added a focused test covering recorded tool calls, retrieval executions, a malformed/unavailable recording, and preservation of saved totals.

## How

Saved `meta.tool_calls` and `state.tool_calls` remain authoritative when present. Otherwise discovery imports the session with the existing Gev adapter and counts activities of the same `Tool`/`Retrieval` kinds that the session model treats as executions. A successfully parsed recording without executions reports `0`; files with no parseable records or import failures report `null`.

## Verification

- Baseline `cargo run --quiet --bin gevh -- --session gev --list --sessions-root tests/fixtures/gev` reported `tool_calls:null` for the bundle fixture despite three recorded executions.
- After the change the same command reports `tool_calls:3` for `completeness` and `bundle`, `1` for `need`, and `0` for `direct`.
- `cargo test --test session_discovery -- --test-threads=1`: 8 passed.
- `cargo test --test transcript_bundle -- --test-threads=1`: 20 passed.
- `rustfmt --edition 2021 --check src/session/discovery.rs tests/session_discovery.rs` and `git diff --check`: passed. Repository-wide `cargo fmt -- --check` still reports pre-existing unrelated formatting differences across other files.

## Left over

N/A

## Original prompt
