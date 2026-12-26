Agent: pi
Start time: 2026-12-27 00:48:11 +0800
End time: 2026-12-27 00:50:00 +0800

- Outcome: Discover rows now show the short ID, trimmed title and round total only; dates are no longer displayed.

## Requirements checklist

- [x] Remove the date display from Discover rows
- [x] Trim long Discover titles so rows stay neat

## What changed

- `src/ui.rs`: removed `entry.date` from Discover row labels and trimmed titles to the available width (capped at 40 columns) with the existing ellipsis helper while preserving the short ID, round total and delete button.
- `src/app/recording_browser_tests.rs`: updated row expectations for date-free labels and added coverage for long-title trimming and date omission.

## How

The row layout reserves space for the short ID, separators, round suffix and delete button, then budgets the remaining row width for the title up to 40 columns before truncating with `…`. Narrow rows trim the title accordingly so the round count stays visible.

## Verification

- `cargo test --lib app::recording_browser_tests`: 20 passed.
- `cargo check --release`: passed.
- `cargo fmt -- --check` and clippy still report pre-existing repository-wide failures outside the changed lines; changed lines were checked against rustfmt output.

## Left over

- Pre-existing untracked `docs/GEV-SESSION-DATA-CONNECTION.md` remains untouched.

## Original prompt
