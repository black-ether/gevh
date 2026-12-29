Agent: Codex
Start time: 2026-12-29 10:58:41 +08:00
End time: 2026-12-29 11:12:25 +08:00
- Outcome: Fixed the Windows attach redraw stall on feat/headless-server. Measured Enter-to-marker latency fell from 6.51–6.52 seconds to 114–149 ms.

## Requirements checklist

- [x] Reproduce the Windows Enter delay before a fix.
- [x] Timestamp frame production, receipt and rendering.
- [x] Fix only the measured cause and verify Windows latency.
- [x] Close with one commit and one push. CI polling is out of scope.

## What changed

- The Windows host-input reader checks for a character-producing console record before calling the synchronous VT byte read. It drains queued releases, standalone modifiers and other records that cannot supply bytes. It preserves Alt+numpad commits and the layout-specific NUL keystroke.
- Added a focused regression test for Enter release, modifiers, character presses, synthetic VT bytes, Alt+numpad and NUL.

## How

- Reproduced on Windows build 26300.10251 at base `fb23c3b` with an isolated headless server, a 120×32 native ConPTY hosting `gevh attach`, and `cmd.exe /d /q` as the remote shell. Typed `echo LATENCY^MARK01`, waited 250 ms, then sent Windows Terminal's Win32 input-mode Enter key-down and key-up sequences 85 ms apart. The escaped input line let the harness distinguish the command's output marker from input echo.
- A plain VT carriage return rendered promptly. In the key-release reproducer, the baseline marker was already visible to `terminal wait --pattern` in 152–158 ms. The host poll entered `ReadFile` on a lone Enter release and stayed there until the harness sent a wake key 6.5 seconds after Enter. The attach reader had already deserialized the frame and placed it in the mailbox. In the first sample, `ReadFile` entered at Unix time 1798513433.423643 and returned at 1798513439.852829. Microsoft's raw console path accepts character key-downs, Alt+numpad commits and the NUL keystroke. [Microsoft Console Host character reader](https://github.com/microsoft/terminal/blob/main/src/host/stream.cpp#L117-L241)

## Verification

The same release-mode probe ran three isolated sessions on each version. Timestamps are Unix seconds on the same Windows host. Produced marks completed server serialization, received marks completed client deserialization and rendered marks completed the Ratatui draw. The host VT output was also checked for the actual marker.

| Build | Frame seq | Produced | Received | Rendered | Received to rendered | Enter to marker |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline | 21 | 1798513433.459281 | 1798513433.462077 | 1798513439.856772 | 6394.69 ms | 6518.8 ms |
| Baseline | 21 | 1798513551.793506 | 1798513551.795700 | 1798513558.208787 | 6413.09 ms | 6510.8 ms |
| Baseline | 22 | 1798513559.578750 | 1798513559.581075 | 1798513565.951303 | 6370.23 ms | 6507.2 ms |
| Fixed | 22 | 1798513653.740276 | 1798513653.744145 | 1798513653.775993 | 31.85 ms | 149.3 ms |
| Fixed | 21 | 1798513655.159674 | 1798513655.161964 | 1798513655.169416 | 7.45 ms | 115.4 ms |
| Fixed | 21 | 1798513656.557181 | 1798513656.560977 | 1798513656.566010 | 5.03 ms | 114.4 ms |

- All three fixed runs rendered the marker without a wake key. Production-to-receipt took 2.19–3.87 ms across the six runs. Each attach detached with Ctrl+] and each isolated server stopped.
- Windows passed 20 host-input library tests, all 17 tests in the broader attach filter on a serial rerun, the attach binary test, and the all-target check. The first parallel attach run missed the final output marker in a PowerShell recording test. That test passed on its own and in the serial run.
- Rustfmt for the changed Rust file and the staged diff check passed.

## Left over

- Measurements used the Windows console and actual attach CLI under ConPTY with injected key events. Physical-key timing and frontend paint timing were outside this probe.
- The temporary tracing and task scratch directory were removed. The pre-existing local edit to the archived Unix signal task was left unstaged.

## Original prompt
