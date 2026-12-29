Agent: Codex
Start time: 2026-12-29T14:37:33.1751525+08:00
End time: 2026-12-29T14:41:38.0009899+08:00
- Outcome: The owner confirmed that both TUI and attach keyboard input worked on the baseline in Windows Terminal with Git Bash. The reported failure did not recur.

## Requirements checklist

- [x] Retest the baseline in foreground Windows Terminal with Git Bash, covering TUI and attach.
- [ ] Reproduce the reported keyboard failure. The owner reported both paths worked.
- [ ] Isolate the root cause and introducing commit, fix it and add a regression test. The stop-on-nonreproduction instruction applies.
- [ ] Verify a fix in foreground Windows Terminal and run focused host-input tests. There was no fix to verify.

## What changed

This record only. Production code, tests and build artifacts were untouched.

## How

Identified the existing release build and asked the owner to run it in foreground Windows Terminal. The computer-use skill prohibits automating terminal applications. The owner reported that both paths worked after repeating the check with Git Bash.

## Verification

- Baseline `feat/headless-server` at `dd70c0c51b9e317f53c601cf80e2ea5ccdbd0c10`, matching the tracking ref. Used the existing `target/release/gevh.exe` from the previous task.
- Windows Terminal Preview `1.26.3552.0`, Windows build `26300`. Default and current tool-environment profile `bash`, GUID `{eba3a351-9931-4837-97b6-bad7b2cac23a}`, launching `C:\Program Files\Git\bin\bash.exe`. The owner confirmed Git Bash for the retest. Profile defaults are empty, mouse cursor repositioning is enabled, and no explicit input mode override or Windows Terminal binding for F12, Ctrl+Shift+Q, or Ctrl+] was found in the user settings. The local Gevh shortcuts file maps F12 to F12 and changes the default quit binding from Ctrl+C to Alt+Shift+Q.
- The owner confirmed the TUI and attach paths both worked in the foreground retest. Individual keystrokes and mouse behavior were not independently observed.

## Left over

The original occurrence, byte delivery, root cause and introducing commit remain unverified. No new parser fixture or test, latency run, or CI check was performed. If the failure recurs, capture the effective input modes and actual read bytes in the affected tab before changing code. The pre-existing edit to `tasks/archive/fix-unix-signal-waitid-1228-2030.md` stays unstaged.


## Original prompt
