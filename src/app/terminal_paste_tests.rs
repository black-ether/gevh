//! Focused terminal paste routing and recording regressions across panes.

use super::*;
use crate::pty::PtyTab;
use crate::Dir;
use serde_json::Value;

fn temp_dir(label: &str) -> crate::temp::TestDir {
    crate::temp::TestDir::new(label)
}

fn decode_bytes(record: &Value) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text = record["bytes"].as_str().unwrap();
    let bytes = text.as_bytes();
    let mut output = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let value = |byte: u8| {
            TABLE
                .iter()
                .position(|&candidate| candidate == byte)
                .unwrap() as u32
        };
        let a = value(bytes[i]);
        let b = value(bytes[i + 1]);
        let c = if bytes[i + 2] == b'=' {
            0
        } else {
            value(bytes[i + 2])
        };
        let d = if bytes[i + 3] == b'=' {
            0
        } else {
            value(bytes[i + 3])
        };
        output.push(((a << 2) | (b >> 4)) as u8);
        if bytes[i + 2] != b'=' {
            output.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
        }
        if bytes[i + 3] != b'=' {
            output.push((((c & 0x03) << 6) | d) as u8);
        }
        i += 4;
    }
    output
}

fn records(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn inputs(path: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    records(path)
        .iter()
        .filter(|record| record["kind"] == "input" && record["origin"] != "protocol_reply")
        .map(|record| {
            (
                record["origin"].as_str().unwrap().to_owned(),
                decode_bytes(record),
            )
        })
        .collect()
}

fn spawn_tab_in(app: &mut App, dir: &std::path::Path, pane: crate::bsp::PaneId) -> ShellId {
    let (shell, command) = if cfg!(windows) {
        let mut command = portable_pty::CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "ping -n 3 127.0.0.1 >nul"]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = portable_pty::CommandBuilder::new("/bin/sh");
        command.args(["-c", "sleep 5"]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    let tab = PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell,
        command,
        Some(dir.to_path_buf()),
        crate::pty::RecorderOptions::default(),
    )
    .unwrap();
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    id
}

#[test]
fn clipboard_paste_to_terminal_refuses_unsafe_content_without_recording() {
    let dir = temp_dir("paste-clipboard-unsafe");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = spawn_tab_in(&mut app, dir.path(), pane);
    let path = app.ws.shells[&shell]
        .recording_path()
        .unwrap()
        .to_path_buf();
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .feed(b"\x1b[?2004h");
    let cases = [
        ("safe\n\x1b[201~\necho SYNTHETIC_COMMAND\n", "bracketed-paste"),
        ("\x1b[200~payload", "bracketed-paste"),
        ("before\x03after", "U+0003"),
        ("before\x1bafter", "U+001B"),
        ("before\x7fafter", "U+007F"),
        ("before\u{0085}after", "U+0085"),
    ];
    for (payload, expected) in cases {
        app.feedback = None;
        app.handle_paste(payload);
        assert!(
            app.feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains(expected)),
            "expected {expected:?} in feedback for {payload:?}, got {:?}",
            app.feedback
        );
    }
    drop(app);
    assert!(inputs(&path).is_empty(), "{:?}", inputs(&path));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn multiple_panes_respect_each_negotiated_paste_mode_and_destination() {
    let dir = temp_dir("paste-panes");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let left_shell = spawn_tab_in(&mut app, dir.path(), left);
    let right_shell = spawn_tab_in(&mut app, dir.path(), right);
    let left_path = app.ws.shells[&left_shell]
        .recording_path()
        .unwrap()
        .to_path_buf();
    let right_path = app.ws.shells[&right_shell]
        .recording_path()
        .unwrap()
        .to_path_buf();

    app.ws
        .shells
        .get_mut(&left_shell)
        .unwrap()
        .feed(b"\x1b[?2004h");
    app.win.layout.set_focus(left);
    app.handle_paste("left\nline\tcafé αβ😀");
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE), 24);

    app.win.layout.set_focus(right);
    app.handle_paste("right\nraw");
    app.ws
        .shells
        .get_mut(&right_shell)
        .unwrap()
        .feed(b"\x1b[?2004h");
    app.handle_paste("right\nframed");

    drop(app);
    let left_inputs = inputs(&left_path);
    let right_inputs = inputs(&right_path);
    assert_eq!(
        left_inputs,
        vec![
            (
                "paste".into(),
                "\x1b[200~left\nline\tcafé αβ😀\x1b[201~"
                    .as_bytes()
                    .to_vec()
            ),
            ("key".into(), b"x".to_vec()),
        ]
    );
    assert_eq!(
        right_inputs,
        vec![
            ("paste".into(), b"right\nraw".to_vec()),
            ("paste".into(), b"\x1b[200~right\nframed\x1b[201~".to_vec()),
        ]
    );
    for path in [&left_path, &right_path] {
        let all = records(path);
        assert!(all.iter().all(|record| record["kind"] != "recording_gap"));
        for (_, bytes) in inputs(path) {
            assert!(!bytes.contains(&b'\r'));
        }
    }
    let _ = std::fs::remove_dir_all(dir.path());
}
