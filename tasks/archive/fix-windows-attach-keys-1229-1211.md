Agent: Codex
Start time: 2026-12-29 12:11:09 +08:00
End time: 2026-12-29 12:24:31 +08:00
- Outcome: Replaced the Windows input readiness filter with a worker that keeps console byte reads off the redraw loop. Native keyboard records and delayed ConPTY output passed.

## Requirements checklist

- [ ] Reproduce the reported Windows Terminal failure at 5a6d11b. The private-console baseline accepted the keys.
- [x] Restore typing, Enter, arrows, Ctrl+C and Ctrl+] without restoring the Enter delay.
- [x] Add a native console test using key press and release records.
- [x] Report Ctrl+] behavior and close with one commit and push without polling CI.

## What changed

- The Windows host input reader now lets the console translate keyboard records into VT bytes in a dedicated worker. A bounded channel feeds the existing parser. The redraw loop can finish its poll interval even while the console read is blocked on a release or modifier.
- Host cleanup disconnects the channel and cancels and joins an idle console reader before restoring the input mode.
- Added a test in a fresh, hidden Windows Console Host process that writes real Win32 key-down and key-up input records through `WriteConsoleInputW` and exercises the production polling and parsing path.

## How

- Started from `5a6d11b` on `feat/headless-server`. The baseline native Console Host and ConPTY probes accepted the requested keys locally, so the reported Windows Terminal keyboard loss was not reproduced in those probes. The character-readiness filter is gone. The blocking read uses the same Windows console byte path as before the filter, off the redraw loop.

## Verification

- Windows Console Host on build 26300.10251 accepted normal typing and Enter, Up recalled command history, and Ctrl+C cleared the recalled command and left attach running. Ctrl+] exited attach with code 0 and the headless terminal remained running. Ctrl+] also worked in the baseline harness.
- The permanent native test covers ordinary typing, Enter, all four arrows, Ctrl+C, Ctrl+], standalone Ctrl, separate releases and shutdown while waiting for more input. It passed with the actual OS console input buffer.
- A 120×32 ConPTY probe sent Windows Terminal Win32-mode press and release input, releasing Enter after 55 ms. Its remote command handler intentionally waited 150 ms before writing. The baseline rendered in 184–198 ms. Three runs of the rebuilt release executable rendered in 186–188 ms with no wake key. Ctrl+] detached and left the terminal running.
- Passed Windows native-console integration, 19 host-input library tests, 17 attach-filtered library tests, the attach binary test, Windows all-target check, rustfmt for the changed files, and the final staged diff check.

## Left over

- Windows Terminal's foreground UI was outside the automated measurements. The probes covered native Console Host records and the Windows Terminal wire input format through ConPTY.
- The scratch directory was removed. The existing local archive edit remains unstaged.

## Original prompt
