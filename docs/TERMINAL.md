# Terminal input

Click a pane’s content or tab to focus it. Ctrl+Alt+arrow changes focus by geometry. Hovering and scrolling leave the keyboard and paste target alone. Each event uses the current frame’s content or control rectangles. Layout changes invalidate old targets. Session views still share Session navigation state and views of one shell share one PTY.

Plain Escape and Ctrl+C reach the focused terminal before, during and after recording. Modal controls take keys while open. Ctrl+C copies a valid text selection first. Use **Ctrl+G**, then **Ctrl+C** and **Enter** to quit from Shell. F12 opens Settings. See the [shortcut table](../README.md) for defaults and collisions.

## What a child receives

- The PTY reader updates vt100. Input reads the parser under lock independently of rendering. DECCKM selects SS3 cursor keys. Modified navigation uses xterm modifier parameters. Application keypad digits, operators and Enter require a keypad flag from the outer terminal. Bracketed paste wraps a delivered paste event in CSI 200~ and CSI 201~ while mode 2004 is active.
- Modes 9, 1000, 1002 and 1003 request presses, press/release, button motion and all motion respectively. Coordinates start at 1 within the content. Default and 1005 reports omit coordinates beyond 223 and 2015 respectively. Mode 1006 uses SGR. Drag and release stay with the pressed button’s original visible tab and clamp at the edges. Hold Shift before left press for host selection. Some terminals handle Shift themselves.
- A wheel notch produces one child report while mouse tracking is on. Otherwise, on the alternate screen with explicit 1007, vertical wheel sends one cursor key. Otherwise vertical wheel scrolls three host lines. The scrollbar gutter always belongs to the host.
- On this Windows installation, stock ConPTY passed all tested mouse modes with VT input enabled in the child. Default console input hid 1000/1002/1003/1005/1006, DECCKM and 1007. Alternate screens 47 and 1049 worked. ConPTY forwarded 1047 but vt100 did not switch. ConPTY requested focus on startup and suppressed the child’s 1004 reset, so gevh omits focus reports. No enhanced keyboard or pixel coordinates. See the [mode table](../tasks/2026-12-14-t1.md#verification-log).
- Run `cargo test --lib terminal_input_bytes -- --ignored` with Python 3 to compare raw child input, including cross-pane gestures and recording transitions.

## Manual acceptance on Windows

1. Start a current build with `cargo run --release --locked --bin gevh` using a fresh Cargo target if preserving an older executable. Split with Alt+L then Alt+J. Print numbered lines in two shells. Focus one, wheel over the other and type. Check the caret, borders, empty tab space, dividers and scrollbars. Resize and maximize the window, switch tabs and collapse/expand a recording timeline. Repeat near corners.
2. In a shell run `gev open Cargo.toml`. Expand a long section or enter edit mode, scroll, resize and press Escape. Press `a`, check Monitoring, click the provider title and the active item. Cancel without saving or sending. Close the editor and check Session ended. Repeat in the same shell.
3. Open Codex locally. Use an existing long transcript to check wheel movement without sending a turn. Paste two lines without submitting, then press Ctrl+C. Check that gevh stays open. Try Shift+drag across a divider, paste into Notepad and verify only the starting pane’s text. Repeat after Ctrl+C with the selection highlighted.
4. In PowerShell run `1..100; Start-Sleep 60`. Wheel through history, interrupt with Ctrl+C and type another command. Resize rapidly during echo and check for PSReadLine errors. Use Ctrl+G then Ctrl+C to confirm workspace quit.
