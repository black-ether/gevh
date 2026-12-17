//! Small ConPTY child for exercising alternate screen and terminal modes.
//! Enables VT output processing and VT input negotiation (the latter is what
//! makes ConPTY expose cursor/mouse modes to the host terminal), then writes
//! raw VT sequences. Run inside a PTY by the self-test.

use std::io::{self, Write};
use std::thread;
use std::time::Duration;

#[cfg(windows)]
fn enable_vt_modes() {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_INPUT,
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if (out as isize) != -1 {
            let mut mode = 0u32;
            if GetConsoleMode(out, &mut mode) != 0 {
                let _ = SetConsoleMode(out, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
        let input = GetStdHandle(STD_INPUT_HANDLE);
        if (input as isize) != -1 {
            let mut mode = 0u32;
            if GetConsoleMode(input, &mut mode) != 0 {
                let _ = SetConsoleMode(input, mode | ENABLE_VIRTUAL_TERMINAL_INPUT);
            }
        }
    }
}

#[cfg(not(windows))]
fn enable_vt_modes() {}

fn main() {
    enable_vt_modes();
    let mut out = io::stdout();
    let _ = out.write_all(b"\x1b[?1049h\x1b[?1h\x1b[?1000h\x1b[?1006h\x1b[?2004hALT-MARK\r\n");
    let _ = out.flush();
    thread::sleep(Duration::from_millis(1800));
    let _ = out.write_all(b"\x1b[?2004l\x1b[?1006l\x1b[?1000l\x1b[?1l\x1b[?1049lDONE-ALT\r\n");
    let _ = out.flush();
    thread::sleep(Duration::from_millis(300));
}
