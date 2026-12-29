Agent: Codex
Start time: 2026-12-29T15:19:26.7506044+08:00
End time: 2026-12-29T15:31:25.8124452+08:00
- Outcome: The foreground Windows Terminal keyboard regression reproduced on the baseline and passed with the rebuilt release.

## Requirements checklist

- [x] Diagnose the failed keyboard input after Codex exits in the same Windows Terminal PowerShell tab.
- [x] Handle the captured Win32 key records in TUI and attach and send attach's bracketed-paste reset before input teardown.
- [x] Retest in the affected tab and run focused host-input tests.
- [x] Commit and push once.

## What changed

- The Windows host parser decodes Win32 input-mode key-down records, including named keys, text and modifiers. Key-up and modifier-only records are ignored. Existing raw VT, mouse and paste parsing stays on the same input worker.
- Attach sends the existing bracketed-paste disable command before it waits for the input worker to stop and before leaving the alternate screen.
- Two focused parser tests cover the foreground capture, mixed mouse input, control keys and UTF-16 text.

## How

The owner reproduced the failure by exiting Codex and launching Gevh in the same Windows Terminal tab. A same-tab console probe captured F12, a and Alt+Shift+Q as CSI records ending in an underscore. For example, F12 down arrived as ESC [ 123;88;0;1;32;1 _. The old parser's default CSI case discarded these records. The lookup dates to the Windows VT parser introduced in c7b8630 and was unchanged by 5a6d11b and dd70c0c. The record format follows [Microsoft's Win32 input-mode specification](https://github.com/microsoft/terminal/blob/main/doc/specs/%234999%20-%20Improved%20keyboard%20handling%20in%20Conpty.md). Accepting the delivered format keeps terminal mode ownership with the host and avoids changing keyboard modes in the parent console.

## Verification

- Windows Terminal Preview 1.26.3552.0, PowerShell 7.6.11. The owner confirmed the rebuilt release worked after exiting Codex in the affected tab and confirmed the old release still left the TUI keyboard dead. Stopped the stuck TUI through its exact instance ID and confirmed the separate headless instance remained running.
- `cargo test --lib host_input --jobs 1` passed all 21 tests. Rustfmt and the staged diff check passed.
- Cargo linked the release application in the existing build target. Its final copy to `target/release/gevh.exe` was denied while the headless instance held the old binary open. A copy of the freshly linked application was tested as `../scratch/gevh/pwsh-attach-repro-1451/gevh-fixed.exe`.

## Left over

The old executable at `target/release/gevh.exe` is still in use by the separate headless server. The tested executable and capture are retained under `../scratch/gevh/pwsh-attach-repro-1451/`. Foreground attach and terminal-side bracketed-paste state were not separately retested. Full suites, cross-platform checks, latency measurements and CI polling were outside the requested verification. The existing edit to `tasks/archive/fix-unix-signal-waitid-1228-2030.md` stays unstaged.

## Original prompt
