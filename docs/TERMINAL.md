# Terminal input

Click a pane’s content or tab to focus it. Ctrl+Alt+arrow changes focus by geometry. Hovering and scrolling leave the keyboard and paste target alone. Each event uses the current frame’s content or control rectangles. Layout changes invalidate old targets. Each Session tab keeps its own navigation state — mode, selection, scroll, Follow, brick size and Context pan — while views of one shell share one PTY.

Plain Escape and Ctrl+C reach the focused terminal before, during and after recording. Modal controls take keys while open. Ctrl+C copies a valid text selection first. Use **Ctrl+G**, then **Ctrl+C** and **Enter** to quit from Shell. **Alt+Z** maximizes the focused pane and presses again to restore the split; it stays a workspace shortcut while a terminal has focus, like the other Alt chords. F12 opens Settings. See the [shortcut table](../README.md) for defaults and collisions.

## Detached terminals and recovery

A terminal’s presentation is its explicit `TabKind::Shell(ShellId)` tab; detached status is derived from the absence of any such placement, not from a second collection.

- Closing a Terminal tab terminates its process. Closing a panel detaches every pane-owned terminal in its strip. Applying a layout or preset detaches displaced terminals instead of terminating them, and replaces inspection views and Detail pins while preserving workspace sessions and terminal resources.
- Detach and Detached rows were removed from the tab dropdown. When detached resources exist, clicking the top-bar `· N detached` indicator (or pressing `t` in an open tab menu) opens the detached-terminal list, which shows `#id title · status` (`running`, `exited` or `unavailable`). Enter or a row click attaches the selected terminal to the focused pane. `x`, Delete, Backspace or the row’s `×` terminates or dismisses it.
- Attaching preserves the original `ShellId`, process, emulator state and available scrollback. Detached terminals keep processing PTY output at their last effective dimensions; `gevh` keeps polling while any terminal exists.
- The top bar appends `· N detached` while detached resources exist. Quit confirmation states how many detached terminals are still running. Exited output is retained until its entry is dismissed. Exiting `gevh` terminates all workspace-owned processes.
- Managed-session monitoring continues through detachment and reattachment. Closing a panel no longer ends observation; terminating the terminal (closing its tab or dismissing the detached entry) removes the shell and triggers the existing drain. Terminating or detaching does not erase the session record or its installed snapshot.
- Saved terminal slots keep the existing `layout.conf` format and add optional per-tab configuration in field 7 (sharing group, launch arguments, optional tab name and configured launch directory); the tab menu’s **r Rename shell** action sets or clears that display name without changing process identity, and restoration spawns fresh processes, never process identities or shell state. Tabs that saved one sharing group restore as one fresh shared shell. Detached terminals are not persisted across restarts. Reserved restoration slots (`pending_shells`) exist only until their validated layout spawns and are not detached resources. The test-only explicitly shared attachment model remains separate from detachment, and a saved sharing relationship restores its shared ownership.

## What a child receives

- The PTY reader updates the terminal emulator (Alacritty by default; the optional vt100 fallback is built with `--no-default-features --features vt100`). Input reads the parser under lock independently of rendering. DECCKM selects SS3 cursor keys. Modified navigation uses xterm modifier parameters. Application keypad digits, operators and Enter require a keypad flag from the outer terminal. Bracketed paste wraps a delivered paste event in CSI 200~ and CSI 201~ while mode 2004 is active. On Windows, gevh reads the outer VT input stream when the console supports virtual-terminal input, so a bracketed paste remains one logical event rather than per-key console records; otherwise it falls back to Crossterm.
- On the Windows VT path a lone ESC is disambiguated for 40 ms (monotonic clock; centralized as `ESCAPE_DISAMBIGUATION` in `src/host_input.rs`) before being delivered as Escape. Complete escape sequences and Alt+printable input arriving within that interval decode normally; a later printable cannot be modified by an expired ESC, and a second ESC does not collapse consecutive Escapes or corrupt `ESC ESC [ A` (Escape then an arrow). Standalone Escape followed quickly by a printable character is byte-identical to Alt+character, and double Escape is byte-identical to Alt+Escape; the parser intentionally decodes the former as Alt+character and the latter as two Escapes. Incomplete control sequences are bounded at 256 bytes and unsupported/malformed sequences recover without consuming a following valid sequence; incomplete sequences are not timed out once `ESC [`/`ESC O` is recognized. Unterminated bracketed paste is capped at 16 MiB: an oversized payload is discarded through its closing delimiter, reported as feedback (`Paste rejected · host paste exceeds ...`), never delivered as truncated keys, and later input resumes after the delimiter. Legitimate large multiline pastes remain bounded only by their size, not by an inactivity timeout.
- Paste text is validated before any terminal write: embedded bracketed-paste delimiters and C0 (except tab, newline and carriage return), DEL and C1 control characters are refused with feedback, while printable Unicode, tabs and supported newlines are preserved. Notepad uses one captured input-mode snapshot for both the multiline bracketed-paste requirement and payload framing; the child process can still change its mode concurrently with or after that snapshot, and delivery remains synchronous.
- Windows VT input cannot distinguish every legacy console key combination. Measured on Windows Terminal with VT input enabled: CSI modifier forms decode for Alt+arrow (`CSI 1;3D`), Shift/Ctrl navigation (`CSI 1;2A`, `CSI 1;5H`, `CSI 5;2~`), Ctrl+Shift navigation and Shift+Tab (`CSI Z`). Alt+Backspace is `ESC DEL`. Ctrl+Enter and Ctrl+J both arrive as `0x0a` (decoded as Ctrl+J, preserved verbatim toward children), and Shift+Enter matches plain Enter (`0x0d`); Ctrl+Backspace and Ctrl+H both arrive as `0x08` (decoded as Ctrl+Backspace so Notepad/prompt word delete remains reachable). Ctrl+Tab did not reach the application in the measured host because Windows Terminal handled it. CSI-u and modifyOtherKeys are not emitted by the measured default host and are not negotiated; unsupported complete sequences are dropped.
- Modes 9, 1000, 1002 and 1003 request presses, press/release, button motion and all motion respectively. Coordinates start at 1 within the content. Default and 1005 reports omit coordinates beyond 223 and 2015 respectively. Mode 1006 uses SGR. Drag and release stay with the pressed button’s original visible tab and clamp at the edges. Hold Shift before left press for host selection. Some terminals handle Shift themselves.
- Each vertical wheel event received from Crossterm produces one child report while mouse tracking is on, within the encoding limits above. Otherwise, on the alternate screen with explicit 1007, vertical wheel sends one cursor key. Otherwise vertical wheel scrolls three host lines. Up to 32 queued wheels can share a redraw. Each uses its own position and current modes.
- The reserved terminal gutter always scrolls host history and does nothing when history is empty. Passive pointer motion preserves that offset. Detail scrollbars scroll their own view. Borders, dividers, tab rows, Detail action rows and timeline controls ignore wheels.
- On this Windows installation, stock ConPTY passed all tested mouse modes with VT input enabled in the child. Default console input hid 1000/1002/1003/1005/1006, DECCKM and 1007. Alternate screens 47 and 1049 worked. ConPTY forwarded 1047 but vt100 did not switch. ConPTY requested focus on startup and suppressed the child’s 1004 reset, so gevh omits focus reports. No enhanced keyboard or pixel coordinates. See the [mode table](../tasks/archive/2026-12-14-t1.md#verification-log).
- Run `cargo test --lib terminal_input_bytes -- --ignored` with Python 3 to compare raw child input, including cross-pane gestures and recording transitions.

## Manual acceptance on Windows

1. Start a current build with `cargo run --release --locked --bin gevh` using a fresh Cargo target if preserving an older executable. Split with Alt+L then Alt+J. Print numbered lines in two shells. Focus one, wheel over the other and type. Check the caret, borders, empty tab space, dividers and scrollbars. Resize and maximize the window, switch tabs and collapse/expand a recording timeline. Repeat near corners.
2. In a shell run `gev open Cargo.toml`. Expand a long section or enter edit mode, scroll, resize and press Escape. Press `a`, check Monitoring, click the provider title and the active item. Cancel without saving or sending. Close the editor and check Session ended. Repeat in the same shell.
3. Open Codex locally. Use an existing long transcript to check wheel movement without sending a turn. Paste two lines without submitting, then press Ctrl+C. Check that gevh stays open. Try Shift+drag across a divider, paste into Notepad and verify only the starting pane’s text. Repeat after Ctrl+C with the selection highlighted.
4. In PowerShell run `1..100; Start-Sleep 60`. Wheel through history, interrupt with Ctrl+C and type another command. Resize rapidly during echo and check for PSReadLine errors. Use Ctrl+G then Ctrl+C to confirm workspace quit.

### Diagnose a physical wheel failure

1. In the same Windows Terminal window, use `codex resume` to open a long local transcript directly, then in a single gevh shell and in a split. Do not send a prompt. From the bottom, wheel up 12 times over previous messages, then down 12. Repeat over the input box. Codex 0.177.3 left the transcript still over the input box in [the direct test](../tasks/archive/2026-12-14-t1-scrolling.md#investigation).
2. In a split, focus the other pane. Repeat over messages, the last content column, the gutter and the divider. Try the same positions with numbered PowerShell history from step 4. Note the terminal version, window size, pane, focus, pointer position and which area moved. Leave out conversation text.
3. To isolate child delivery, run this wheel-only receiver in PowerShell 7.3+ with Python 3.8+ in place of Codex. Wheel over the same positions. Press Ctrl+C in that shell to finish. Inspect the newest `gevh-wheel-*.log` in `$env:TEMP` from another window. Each row gives direction (64 up, 65 down), one-based content column and row. The first content cell should give `1;1`. The gutter and dividers should give no rows. Compare the same receiver directly in Windows Terminal.

```powershell
python -c '
import ctypes, os, re, tempfile
k = ctypes.windll.kernel32
old = []
try:
    for stream, mode in [(-10, 512), (-11, 7)]:
        h, prev = k.GetStdHandle(stream), ctypes.c_uint()
        assert k.GetConsoleMode(h, ctypes.byref(prev))
        old.append((h, prev.value))
        assert k.SetConsoleMode(h, mode)
    with tempfile.NamedTemporaryFile(prefix="gevh-wheel-", suffix=".log", delete=False) as f:
        print("\x1b[?1003h\x1b[?1006h", end="", flush=True)
        buf = b""
        while (chunk := os.read(0, 4096)) and b"\x03" not in chunk:
            *reports, buf = (buf + chunk).split(b"M")
            for r in reports:
                if m := re.search(rb"\x1b\[<(6[45];\d+;\d+)$", r):
                    f.write(m[1] + b"\n")
            buf = buf[-24:]
finally:
    print("\x1b[?1006l\x1b[?1003l", end="", flush=True)
    for h, mode in old: k.SetConsoleMode(h, mode)
'
```
