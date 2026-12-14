# Terminal input

Click a pane’s content or tab to focus it. Ctrl+Alt+arrow changes focus by geometry. Hovering and scrolling leave the keyboard and paste target alone. Each event uses the current frame’s content or control rectangles. Layout changes invalidate old targets. Session views still share Session navigation state and views of one shell share one PTY.

Plain Escape and Ctrl+C reach the focused terminal before, during and after recording. Modal controls take keys while open. Ctrl+C copies a valid text selection first. Use **Ctrl+G**, then **Ctrl+C** and **Enter** to quit from Shell. F12 opens Settings. See the [shortcut table](../README.md) for defaults and collisions.

## What a child receives

- The PTY reader updates vt100. Input reads the parser under lock independently of rendering. DECCKM selects SS3 cursor keys. Modified navigation uses xterm modifier parameters. Application keypad digits, operators and Enter require a keypad flag from the outer terminal. Bracketed paste wraps a delivered paste event in CSI 200~ and CSI 201~ while mode 2004 is active.
- Modes 9, 1000, 1002 and 1003 request presses, press/release, button motion and all motion respectively. Coordinates start at 1 within the content. Default and 1005 reports omit coordinates beyond 223 and 2015 respectively. Mode 1006 uses SGR. Drag and release stay with the pressed button’s original visible tab and clamp at the edges. Hold Shift before left press for host selection. Some terminals handle Shift themselves.
- Each vertical wheel event received from Crossterm produces one child report while mouse tracking is on, within the encoding limits above. Otherwise, on the alternate screen with explicit 1007, vertical wheel sends one cursor key. Otherwise vertical wheel scrolls three host lines. Up to 32 queued wheels can share a redraw. Each uses its own position and current modes.
- The reserved terminal gutter always scrolls host history and does nothing when history is empty. Passive pointer motion preserves that offset. Detail scrollbars scroll their own view. Borders, dividers, tab rows, Detail action rows and timeline controls ignore wheels.
- On this Windows installation, stock ConPTY passed all tested mouse modes with VT input enabled in the child. Default console input hid 1000/1002/1003/1005/1006, DECCKM and 1007. Alternate screens 47 and 1049 worked. ConPTY forwarded 1047 but vt100 did not switch. ConPTY requested focus on startup and suppressed the child’s 1004 reset, so gevh omits focus reports. No enhanced keyboard or pixel coordinates. See the [mode table](../tasks/2026-12-14-t1.md#verification-log).
- Run `cargo test --lib terminal_input_bytes -- --ignored` with Python 3 to compare raw child input, including cross-pane gestures and recording transitions.

## Manual acceptance on Windows

1. Start a current build with `cargo run --release --locked --bin gevh` using a fresh Cargo target if preserving an older executable. Split with Alt+L then Alt+J. Print numbered lines in two shells. Focus one, wheel over the other and type. Check the caret, borders, empty tab space, dividers and scrollbars. Resize and maximize the window, switch tabs and collapse/expand a recording timeline. Repeat near corners.
2. In a shell run `gev open Cargo.toml`. Expand a long section or enter edit mode, scroll, resize and press Escape. Press `a`, check Monitoring, click the provider title and the active item. Cancel without saving or sending. Close the editor and check Session ended. Repeat in the same shell.
3. Open Codex locally. Use an existing long transcript to check wheel movement without sending a turn. Paste two lines without submitting, then press Ctrl+C. Check that gevh stays open. Try Shift+drag across a divider, paste into Notepad and verify only the starting pane’s text. Repeat after Ctrl+C with the selection highlighted.
4. In PowerShell run `1..100; Start-Sleep 60`. Wheel through history, interrupt with Ctrl+C and type another command. Resize rapidly during echo and check for PSReadLine errors. Use Ctrl+G then Ctrl+C to confirm workspace quit.

### Diagnose a physical wheel failure

1. In the same Windows Terminal window, use `codex resume` to open a long local transcript directly, then in a single gevh shell and in a split. Do not send a prompt. From the bottom, wheel up 12 times over previous messages, then down 12. Repeat over the input box. Codex 0.177.3 left the transcript still over the input box in [the direct test](../tasks/2026-12-14-t1-scrolling.md#investigation).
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

### Physical wheel diagnostics (opt-in)

The `gevh` binary writes one JSON line per vertical wheel event when `GEVH_WHEEL_LOG` names a file. Nothing is drawn on screen, the shell is unchanged, and no keyboard input, conversation text or environment values are recorded. Each line carries the sequence number and timestamps, direction, the raw Crossterm cell, the outer terminal size and pixel size, the last drawn frame, keyboard focus and every pane body, the resolved pane and content rectangles, the pane-relative cell, the child's PTY and emulator sizes, its mouse tracking mode and encoding, the routing policy, the exact bytes written to the child, and the host scroll offset before and after. For the workspace's own panes it also records the target pane's scroll offset, maximum and follow/live state before and after routing, so a log shows the effect and not only the dispatch. The first line describes the frame and panes at that moment.

```
$env:GEVH_WHEEL_LOG = "$env:TEMP\gevh-wheel-1.jsonl"
& C:\Users\ncode\scripts\gevh\target\release\gevh.exe
```

Delete an old log before a run: the file is appended to. If `gevh` is started without the variable, nothing is written.

#### 3 x 3 physical test

Use one log file per scenario (`-1` … `-5`). Maximize the window, leave it alone during a scenario, and do not move the pointer between the up and down passes at one point.

1. Divide the pane's content (inside the border, below the tab row) into thirds. The nine points are left/center/right crossed with top/middle/bottom.
2. At each point: 4 wheel notches up, pause, 4 notches down. Record one of `scrolls`, `partial` or `nothing`, and whether the first notch already moves it. Rough first-notch behaviour matters more than the total distance.
3. Send the log files back together with the table. Gevh's raw coordinates for each point, the resolved pane and the policy are in the log; that is enough to tell whether events never arrived, arrived with wrong coordinates, were routed elsewhere, or reached the child and were ignored.

Scenarios:

1. Codex directly in Windows Terminal, no gevh: `codex resume`, pick an existing long transcript, do not submit a prompt. Record behaviour only; no log. This is the control.
2. Codex in a single gevh pane: Ctrl+R for a shell, `codex resume`, same nine points.
3. Codex in the upper pane of a split (Alt+L then Alt+J) with a shell below; then the same nine points over the shell pane. Note the keyboard focus for each pane.
4. An ordinary shell with history: `1..300` in PowerShell, then the nine points over its content.
5. The Session and Detail panes of the demo workspace: the nine points over each, wheel only.

Codex's composer (the input box at the bottom of its pane) ignores the wheel by design, and an empty chat area may too. Judge the bottom third on the transcript rows above the composer and note the composer's position separately; do not count it as a failure. Dividers, borders, tab rows and the reserved right-hand gutter column are chrome and may legitimately scroll host history or nothing.
