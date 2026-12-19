# feat: hand-rolled mini tokenizer for diff code color

Agent: Hana
Started: 2026-12-19 22:07 +08:00
Completed: 2026-12-19 22:20 +08:00

## Original prompt

> i think we can try the hand-rolled mini tokenizer now
(replying to the 10:07 diff-color recommendation)

## Requirements

- [x] Zero-dependency tokenizer: keywords/strings/comments/numbers/
      types/functions; Rust, TS/JS, Python, Go, Bash/PowerShell,
      JSON/TOML/Markdown (+ C-like); unknown extension stays plain
- [x] Whole old+new file highlighted once at popup open (stateful
      block comments / multiline strings), ranges mapped to diff rows
- [x] Muted palette that sits on red/green tints; intra-line emphasis
      still wins over syntax color
- [x] Tests + before/after screenshot; binary size; commit locally only

## Report

Outcome: `src/highlight.rs` (~640 lines with tests), zero dependencies.
Language from extension only (Rust, TS/JS, Python, Go, Bash/PowerShell,
JSON/TOML/Markdown, C-like); unknown extension plain. Whole old+new
file tokenized once in `build_diff` (tab-expanded lines, spans per
line), stateful across lines: nested Rust block comments, Python
triple-quoted strings, JS template / Go raw strings, Rust raw strings
(single-line close; multiline raw is approximated). Tokens: keyword,
string, comment, number, type (capitalized/builtin/JSON key/Rust
attribute/Python decorator/shell $var), function (call/macro/TOML key).
Muted palette in `ui::token_style` sits on red/green tints; intra-line
emphasis overrides syntax. Shell $vars inside double quotes colored.

Verification: 4 tokenizer tests (Rust nesting, Python triple+decorator,
JSON keys, shell vars, Markdown, unknown plain); changes suite 25
pass; clippy back to the 2 pre-existing warnings. Before/after live
screenshots on a demo engine.rs (demo repo restored after).
Binary 4,885,264 -> 4,915,016 bytes (+29,752, +0.6%) same release
command/platform. Committed locally only.
