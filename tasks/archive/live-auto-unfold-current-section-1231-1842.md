Agent: ether
Start time: 2026-12-31 18:42 +0800
End time: 2026-12-31 19:05 +0800

- Outcome: Live Detail now temporarily unfolds the current section even when its kind is configured Fold or Hide, the view catches up to the newest text, and turning live off restores the configured Fold/Hide presentation exactly. Nothing is stored: auto-reveal is computed per document build, so settings and manual folds are untouched.

## Requirements checklist

- [x] Hide included in auto-unfold, not just Fold
- [x] View catches up so no manual scroll-down is needed
- [x] Live off restores Fold/Hide as configured before
- [x] Manual fold of the current section respected
- [x] Tests + full library suite; task record; push

## What changed

- `src/session/document.rs`: `apply_detail_settings_with_auto_reveal` reveals the current section — last non-Metadata section plus its ancestor chain — through the existing reveals mechanism (which already overrides Hide for search landing). A manually folded section (explicit expansion override) blocks auto-reveal for its chain.
- Flow (`src/execution.rs`, `src/app/detail.rs`): `FlowContext.auto_reveal_place` names the live round place; only that place auto-unfolds, and `FlowDocKey` carries the flag so toggling live rebuilds. Live jumps align to the bottom instead of the round top.
- Non-Flow Detail (`src/execution.rs`, `src/ui.rs`): section disclosure tuple gained an auto-reveal flag (`SectionDisclosure`), set when the pane is live on a genuinely live record. `DetailDocKey` carries the flag for cache/selection identity.
- View catch-up, non-Flow: `TextViewport.stick_bottom` — armed when live starts or the live target changes, disarmed by scrolling up, re-armed by scrolling back to the bottom (wheel, keys, scrollbar, End).
- Correction 2026-12-31 19:07 +0800: the first version gated auto-reveal to genuinely live records, so live mode over a loaded/replaying session (the owner's actual use) did not unfold. Fixed: live toggle auto-unfolds regardless of source; during recorded playback the current section is the one at the reveal frontier (`Playback::delivered_records`, last section whose reveal/gate record has been delivered), during a genuinely live session it is the last section. `AutoReveal::{Off,Current,Frontier}` carries this through Flow and non-Flow builders.

## Verification

- New tests: `live_over_recording_auto_unfolds_frontier_hidden_section` (Flow on and off, reproduced failing before the correction), plus: `flow_live_auto_unfolds_current_hidden_section_and_restores_on_live_off` (unfold, previous round re-hides, manual fold respected, live-off restore), `non_flow_live_auto_unfolds_current_hidden_section_and_restores_on_live_off`, `stick_bottom_catches_growth_until_user_scrolls_up`.
- One regression caught and fixed during development: arming stick-to-bottom inside `fit` whenever scroll sat at the bottom broke Metadata expand-in-place (`detail_settings` suite); arming is now explicit only.
- `cargo test --lib`: 1325 passed, 0 failed, 28 ignored.
- Not verified: Windows; all-targets/integration suites; real live gev/Codex session on the owner's machine.

## Left over

- Detail copy/export still follows configured presentation, not the temporary live auto-unfold.
- Playback without live mode does not auto-unfold; live toggle is the switch, as requested.

## Original prompt

yeah maybe hide included and make the view catch with it so i don't have to scroll down to see it and when i turn off live mode, hide and fold applies back where it was before
