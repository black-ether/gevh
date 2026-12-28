Agent: Pi
Start time: 2026-12-28T12:26:37+08:00
End time: 2026-12-28T12:32:17+08:00

- Outcome: Confirmed that a long wrapped shell prompt redrawn on SIGWINCH/resize overwrites earlier output, including in normal Gevh use. Updated the zoom test to set a short fixed prompt and assert the marker remains visible both zoomed and unzoomed; reported the remaining user-facing output-loss behavior rather than hiding it. Verified locally on Windows and Linux target; committed and pushed once.

## Requirements checklist

- [x] Verify whether the wrapped prompt is redrawn on resize and overwrites the zoom marker.
- [x] If confirmed, give the test shell a short fixed prompt without weakening the survival assertion.
- [x] Report if normal Gevh use can lose output this way instead of hiding it.
- [x] Verify locally as possible; commit and push once; do not watch or poll CI.

## What changed

- `src/app/shell_identity_tests.rs` (`zooming_a_pane_does_not_change_its_terminal`):
  - After the initial narrow-split render, set shell B to a fixed short prompt per shell flavor: POSIX `PS1='> '; PROMPT_COMMAND=''`, cmd `prompt $G$S`, PowerShell `function prompt { '> ' }`, then wait for the shell to settle.
  - Keep the marker-free zoom commands and changed the cmd arm to `echo ZOOM_KE^EPS`; the previous `%GEVH_ZOOM_EMPTY%` placeholder did not expand when the test ran from cmd, so `ZOOM_KEEPS` never appeared.
  - Added assertions that `ZOOM_KEEPS` remains visible after zooming and after unzooming. Removed the scrollback fallback helper `retained_terminal_text`; the original visible-screen survival assertion is now used without weakening.
  - Comment documents that the test-only short prompt isolates terminal preservation from shell prompt redraw and does not fix the user-facing wide-prompt behavior.

## How

- Verified the hypothesis with a temporary probe in the real Gevh app flow using an interactive Git Bash shell in a 42-column split pane:
  - With `PS1='runner@CI-MACOS-ARM64:gevh-workspace/very/long/path$ '` (wraps across rows), `printf 'ZOOM_%s\n' KEEPS` displayed `ZOOM_KEEPS` before zoom; after zooming to 117 columns and returning to 42, the marker was gone from both the visible screen and all scrollback, and repeated wrapped prompt lines appeared in its place.
  - With `PS1='$ '` the marker remained visible before and after zoom, and remained in retained scrollback.
  - With the long initial prompt followed by the fixed short-prompt command, the marker remained visible both zoomed and unzoomed.
  - This confirms the shell's SIGWINCH prompt redraw clears reflowed rows and erases prior output; the short prompt avoids the redraw hazard in this test.
- Product report: normal Gevh use can lose previously printed output this way. When a shell prompt is wider than its pane and wraps across multiple rows, zooming or resizing the pane can cause the shell's prompt redraw to erase output from both the viewport and scrollback. Reproduced locally on Windows with real interactive Bash; macOS runtime is unavailable locally, but the CI failure is consistent with this mechanism. The test-only fixed prompt does not resolve this user-facing behavior, and whether other terminal emulators share the shell redraw issue was not tested.

## Verification

- Windows `app::shell_identity_tests::zooming_a_pane_does_not_change_its_terminal`: passed under the default local shell, under `pwsh -NoProfile`, and under `cmd.exe`.
- Temporary probes: long wrapped prompt confirmed output loss after zoom; short fixed prompt confirmed marker survival before/after zoom.
- `cargo check --locked --all-targets --target x86_64-unknown-linux-gnu`: succeeded (pre-existing dead-code warnings only).
- `rustfmt --edition 2021 --check src/app/shell_identity_tests.rs`: clean.
- `git diff --check`: clean. No CI dispatch, watch, or polling performed.

## Left over

- Owner-monitored CI remains end-to-end confirmation on macOS.
- User-facing output loss with long wrapped prompts on resize/zoom remains unfixed and is reported above; the test-only short prompt must not be treated as fixing normal use.

## Original prompt
