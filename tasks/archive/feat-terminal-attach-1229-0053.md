Agent: Codex
Start time: 2026-12-29 00:53:36 +08:00
End time: 2026-12-29 01:26:20 +08:00

- Outcome: Implemented `gevh attach` on `feat/headless-server` from base `09d59e2`. Focused Windows and Linux verification passed.

## Requirements checklist

- [x] Fullscreen attach with latest-frame rendering, cursor, cell styles and Ctrl+] detachment.
- [x] Ordered mode-aware keyboard, mouse and paste input recorded with origin `attach`.
- [x] Client-driven PTY and emulator resize, shared geometry across subscribers and clipped or padded stale frames.
- [x] Bounded duplex IPC, instance resolution, old-server errors and lifecycle reporting.
- [x] Command help, protocol documentation, focused tests and Windows and Linux all-target checks.
- [ ] Real Windows console smoke and host restoration across an actual attach session. Reserved for independent verification.

## What changed

- Added `gevh attach <selector> [--instance <prefix>]`, with fullscreen ratatui rendering, Ctrl+] to detach, and a host-terminal guard for normal exits, failures and unwinding.
- Added a duplex `attach` operation. The client sends typed key, mouse, paste, resize and detach messages. The server returns the existing frame and lifecycle messages.
- Added `InputOrigin::Attach`, attach resize handling, shared terminal-cell drawing, and typed frame deserialization. Updated `docs/TERMINAL-ACCESS.md` and CLI help.

## How

- Attach shares the existing frame producer, subscriber cap and latest-frame delivery. The server reads input on a separate thread with one event per client pending at the app dispatcher. Windows named pipes use separate read and write completion events.
- The server encodes events against the current emulator modes and enqueues bytes through the existing delivery FIFO. Attach input leaves the server viewport offset alone. Attach paste uses the existing 16 MiB input limit and rejects invalid text before delivery.
- The latest client resize sets both PTY and emulator geometry. A local pane redraw cannot override it while clients are attached. Detach leaves that geometry in place, and the next actual local pane size change can resize the PTY again.

## Verification

- Windows and Debian WSL each passed 11 focused library tests (`app::ipc_integration_tests::attach`, `ipc::attach`, `attach_old_server`, `screen_frame_color`) and the focused `gevh` binary test (`attach`). Builds ran sequentially with `--jobs 10` in the existing target.
- Windows and native Linux `cargo check --all-targets` passed. Linux reported the existing `host_input` dead-code warnings.
- Tests exercised ordered recorded bytes with application cursor, bracketed paste and mouse reporting enabled and disabled. They covered oversized paste, two attach clients plus a plain `frames` subscriber, detach during a blocked frame write, final-frame exit ordering, server stop and silent death, selector and instance errors, old-server rejection, color round-trip and stale-geometry rendering.
- The exit tests verified Windows code 7 and Linux SIGKILL with effective code 137. The Windows release executable printed the documented Ctrl+] chord in `attach --help`.
- Comparable Windows release link outputs were 7,703,552 bytes at the base and 7,944,704 bytes with attach (+241,152 bytes). Both were linked to scratch using the existing release build target.
- `git diff --cached --check` and rustfmt checks for the three new Rust files passed.

## Left over

- Independent verification still covers the scripted interactive Windows session, real host mode restoration and orphan-process inspection. Full suites, CI and performance evaluation were outside this verification run.
- The task scratch directory was removed. The existing local edit to `tasks/archive/fix-unix-signal-waitid-1228-2030.md` is the only unstaged change. Delivery is a local commit.

## Original prompt
