Agent: pi
Start time: 2026-12-30 23:38 +0800
End time: 2026-12-30 23:41 +0800

- Outcome: Short bundled thinking now renders inline at <=600 chars for gev and codex; longer thinking still spills; goldens and focused tests updated, committed and pushed.

## Requirements checklist

- [x] Short bundled thinking (<=600 chars) renders inline in place of the Thinking line for both gev and codex, without header, link, file or manifest item.
- [x] Longer bundled thinking (>600 chars) keeps the existing Thinking: [link] spill.
- [x] Goldens and focused tests updated for both harnesses.
- [x] Verification completed, committed and pushed on feat/transcript-bundle.

## What changed

Bundled transcript rendering prints thinking inline when its text is <=600 characters, replacing the Thinking line and emitting no header, link, narration file or manifest item. Thinking over 600 characters keeps the existing `**Thinking:** [t1-r1-thinking](narration/t1-r1-thinking.md)` spill. Applies to both gev and codex bundles; non-bundled markdown export and NDJSON narration are unchanged. Updated Gev and Codex golden transcripts, link counts, baseline bundle manifest hash, and existing bundle tests. Added boundary tests for 600 vs 601 chars for both harnesses.

## How

Added `THINKING_CHARS = 600` in `src/session/bundle.rs` and branched in bundled thinking rendering on `thinking.text.chars().count() <= THINKING_CHARS`, writing the text directly without calling `export.spill`; longer texts retain the existing spill path. Extended `tests/transcript_bundle.rs` with `assert_thinking_rendering` plus Gev and Codex boundary fixtures, and updated existing golden/manifest assertions.

## Verification

- `cargo test --test transcript_bundle`: 18 passed, 0 failed.
- `cargo test --lib session::bundle`: 1 passed, 0 failed.
- `cargo test --lib session::transcript_tests`: 7 passed, 0 failed.
- `rustfmt --edition 2021 --config skip_children=true --check tests/transcript_bundle.rs src/session/bundle.rs`: passed.
- `cargo fmt -- --check` fails on pre-existing unrelated formatting differences across the repository; no diff remained in changed files after formatting.
- `cargo clippy --all-targets -- -D warnings` fails on 69 pre-existing unrelated errors elsewhere; no diagnostics referenced `src/session/bundle.rs` or `tests/transcript_bundle.rs`.

## Left over

- Full `cargo test --all-targets` and CI remain merge gates.

## Original prompt
