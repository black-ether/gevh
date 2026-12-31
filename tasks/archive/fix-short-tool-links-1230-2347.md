Agent: pi
Start time: 2026-12-30 23:47 +0800
End time: 2026-12-30 23:49 +0800

- Outcome: Bundled tool call/result links now show per-round alphabetic short codes (including spreadsheet-style past z) while file names and manifest addresses stay unchanged; goldens and focused tests updated, committed and pushed.

## Requirements checklist

- [x] Bundled tool call/result links display short per-round codes (`a0`/`a1`, `b0`/`b1`, ...) while file paths and names stay unchanged.
- [x] Lettering continues spreadsheet-style past `z` (`aa`, `ab`, ..., `az`, `ba`); 27th call uses `aa0`/`aa1`.
- [x] Applies to gev and codex bundles; goldens and focused tests updated.
- [x] Verification completed, committed and pushed on feat/transcript-bundle.

## What changed

Bundled tool call and result links now use short per-round display labels: calls are lettered `a`, `b`, ... in order, suffix `0` for call/request links and `1` for result links (for example `[b0](tools/t1-r1-call2-call.md)` and `[b1](tools/t1-r1-call2-result.md)`). After `z`, labels continue spreadsheet-style (`aa`, `ab`, ..., `az`, `ba`), so the 27th call uses `aa0`/`aa1`. Link destinations, spill file names, inline result block addresses, and manifest addresses remain unchanged. Applies to gev and codex bundles; goldens and focused tests updated.

## How

Refactored link formatting in `src/session/bundle.rs` into `link_with_label` while keeping the existing `link` behavior for non-tool links. Added spreadsheet-style `call_letter(index)` in `src/session/bundle/tools.rs`, computed per tools list/round, and passed `{letter}0`/`{letter}1` labels for bundled call and result links. Updated Gev and Codex golden transcripts and existing link assertions, and added unit coverage for the letter sequence plus 27-call integration fixtures for both harnesses.

## Verification

- `cargo test --test transcript_bundle`: 20 passed, 0 failed.
- `cargo test --lib session::bundle`: 2 passed, 0 failed (including `call_letters_extend_spreadsheet_style_past_z`).
- `cargo test --lib session::transcript_tests`: 7 passed, 0 failed.
- `rustfmt --edition 2021 --config skip_children=true --check src/session/bundle.rs src/session/bundle/tools.rs tests/transcript_bundle.rs`: passed.

## Left over

- Full `cargo test --all-targets` and CI remain merge gates.

## Original prompt
