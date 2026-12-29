#![cfg(windows)]

use std::fs::OpenOptions;
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use gevh::host_input::HostInput;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{
    FlushConsoleInputBuffer, SetStdHandle, WriteConsoleInputW, ENHANCED_KEY, INPUT_RECORD,
    KEY_EVENT, KEY_EVENT_RECORD, LEFT_CTRL_PRESSED, STD_INPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, MAPVK_VK_TO_VSC, VK_CONTROL, VK_DOWN, VK_LEFT, VK_OEM_6, VK_RETURN, VK_RIGHT,
    VK_UP,
};

const CHILD: &str = "GEVH_TEST_NATIVE_CONSOLE_CHILD";
const TEST: &str = "native_console_key_presses_and_releases";
const SW_HIDE: u16 = 0;

#[test]
fn native_console_key_presses_and_releases() {
    if std::env::var_os(CHILD).is_some() {
        exercise_console();
        return;
    }

    // Never write input records into the console running cargo or leave a
    // hung character read behind when this regression test fails.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--nocapture"])
        .env(CHILD, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NEW_CONSOLE)
        .show_window(SW_HIDE)
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() >= Duration::from_secs(10) {
            let _ = child.kill();
            let output = child.wait_with_output().unwrap();
            panic!(
                "isolated console test timed out: {}",
                String::from_utf8_lossy(&output.stderr),
            );
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "isolated console test failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn exercise_console() {
    // Under a redirected test runner, the console exists while standard
    // handles can still refer to pipes. Use this new console's input buffer.
    let console = OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONIN$")
        .unwrap();
    let handle = console.as_raw_handle();
    assert_ne!(unsafe { SetStdHandle(STD_INPUT_HANDLE, handle) }, 0);
    assert_ne!(unsafe { FlushConsoleInputBuffer(handle) }, 0);
    let mut input = HostInput::new().unwrap();

    for (virtual_key, ch, state, code) in [
        (u16::from(b'A'), b'a', 0, KeyCode::Char('a')),
        (u16::from(b'1'), b'1', 0, KeyCode::Char('1')),
        (VK_RETURN, b'\r', 0, KeyCode::Enter),
        (VK_UP, 0, ENHANCED_KEY, KeyCode::Up),
        (VK_DOWN, 0, ENHANCED_KEY, KeyCode::Down),
        (VK_LEFT, 0, ENHANCED_KEY, KeyCode::Left),
        (VK_RIGHT, 0, ENHANCED_KEY, KeyCode::Right),
    ] {
        write_key(handle, virtual_key, ch, state, true);
        expect_press(&mut input, code, KeyModifiers::NONE);
        write_key(handle, virtual_key, ch, state, false);
        assert!(
            !input.poll(Duration::from_millis(25)).unwrap(),
            "{code:?} release"
        );
    }

    write_key(handle, VK_CONTROL, 0, LEFT_CTRL_PRESSED, true);
    assert!(!input.poll(Duration::from_millis(25)).unwrap());
    for (virtual_key, ch, code) in [
        (u16::from(b'C'), 3, KeyCode::Char('c')),
        // The VT byte parser decodes 0x1d as Ctrl+5. Attach consumes it
        // as the Ctrl+] detach chord before forwarding keyboard input.
        (VK_OEM_6, 29, KeyCode::Char('5')),
    ] {
        write_key(handle, virtual_key, ch, LEFT_CTRL_PRESSED, true);
        expect_press(&mut input, code, KeyModifiers::CONTROL);
        write_key(handle, virtual_key, ch, LEFT_CTRL_PRESSED, false);
        assert!(!input.poll(Duration::from_millis(25)).unwrap());
    }
    write_key(handle, VK_CONTROL, 0, 0, false);
    assert!(!input.poll(Duration::from_millis(25)).unwrap());
    // Drop must return even though there's no next character to finish a read.
    drop(input);
}

fn expect_press(input: &mut HostInput, code: KeyCode, modifiers: KeyModifiers) {
    assert!(
        input.poll(Duration::from_millis(500)).unwrap(),
        "no event for {code:?}"
    );
    assert_eq!(
        input.read().unwrap(),
        Event::Key(KeyEvent::new(code, modifiers))
    );
}

fn write_key(handle: HANDLE, virtual_key: u16, ch: u8, state: u32, down: bool) {
    let mut key = KEY_EVENT_RECORD {
        bKeyDown: down.into(),
        wRepeatCount: 1,
        wVirtualKeyCode: virtual_key,
        wVirtualScanCode: unsafe { MapVirtualKeyW(u32::from(virtual_key), MAPVK_VK_TO_VSC) } as u16,
        dwControlKeyState: state,
        ..Default::default()
    };
    key.uChar.UnicodeChar = u16::from(ch);
    let mut record = INPUT_RECORD {
        EventType: KEY_EVENT as u16,
        ..Default::default()
    };
    record.Event.KeyEvent = key;
    let mut written = 0;
    let ok = unsafe { WriteConsoleInputW(handle, &record, 1, &mut written) };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    assert_eq!(written, 1);
}
