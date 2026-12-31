Agent: pi
Start time: 2026-12-31 12:11:28 +0800
End time: 2026-12-31 12:18:45 +0800

- Outcome: Pane borders now support `vintage` (default, existing rounded glyphs and palette behavior) and `modern` (`BorderType::Plain` thin glyphs) with persisted optional focused/unfocused `#rrggbb` color overrides; popups and pane geometry are unchanged.

## Requirements checklist

- [x] Name current rounded pane border `vintage` (default, unchanged)
- [x] Add `modern` style using `BorderType::Plain` thin borders in `draw_pane` (`src/ui.rs`), same geometry, glyphs/colors only
- [x] Persisted config keys via appearance/settings: optional `border_style = vintage|modern`, `border_focused_color = #rrggbb`, `border_unfocused_color = #rrggbb`
- [x] Unset colors preserve today's palette behavior exactly (including light-pane colors); set colors win in both styles
- [x] Invalid values fall back to defaults; never panic or block startup
- [x] Split panes only; popups keep current borders; no settings-UI picker
- [x] Acceptance: default rendering unchanged, modern renders thin with focused/unfocused distinguishable, both color keys honored in both styles
- [x] Focused parse/fallback/selection tests pass; clippy clean on touched files
- [x] Task record written; final tree state reported

## What changed

- `src/appearance.rs`: added `BorderStyle` (`Vintage` default, `Modern`) with `label`/`parse`; added strict `#rrggbb` color parser/formatter and focused unit tests.
- `src/app.rs`: added shared appearance fields `border_style`, `border_focused_color` and `border_unfocused_color` with defaults (`Vintage`, unset colors).
- `src/app/persist.rs`: serializes `border_style` and non-unset color keys in `appearance_preferences`; restores them in `restore_appearance` with invalid values falling back to defaults; added parse/fallback/round-trip test.
- `src/ui.rs`: `draw_pane` selects rounded `vintage` or plain `modern` `BorderType` and applies focused/unfocused color overrides over the existing palette/light-pane colors while keeping non-border chrome styling and popups unchanged; added split-pane rendering/color test covering both styles and light panes.

## How

Border style and optional colors live alongside `theme`/`brick_weight` in `App` and use the existing `appearance.conf` `key=value` mechanism. `draw_pane` computes the existing palette/light-pane color first, then substitutes the configured focused or unfocused color when present; border glyph style comes from a `BorderType` mapping on the same `Block`. Unset color keys are omitted when saving, while invalid saved values reset to `None`/`Vintage`.

## Verification

- `cargo test --lib appearance::tests`: 2 passed.
- `cargo test --lib app::persist::tests::border_preferences_parse_fallback_and_round_trip`: 1 passed.
- `cargo test --lib ui::tests::border_styles_select_glyphs_and_color_overrides`: 1 passed.
- `cargo test --lib --quiet`: 1300 passed, 0 failed, 27 ignored.
- `rustfmt --check` on touched files: modified hunks are clean; remaining diffs (`src/ui.rs:3103`, `src/ui.rs:3268`) are pre-existing outside changed lines.
- `cargo clippy --all-targets --message-format=short -- -D warnings`: no diagnostics on changed lines; repository retains pre-existing warnings in touched files and elsewhere (`src/ui.rs:2226,3388,5824,6073,6525`; `src/app/persist.rs:544`).
- No baseline measurements required (N/A).

## Left over

- Pre-existing repository-wide clippy failures (76 total) remain untouched.
- No task-owned scratch files or uncommitted changes remain after the closing commit.

## Original prompt
