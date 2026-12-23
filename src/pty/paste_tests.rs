//! Terminal paste encoding, destination and recording regressions.

use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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

fn spawn_recording_tab(dir: &std::path::Path) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "ping -n 3 127.0.0.1 >nul"]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "sleep 5"]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    PtyTab::spawn_command_with_recording(
        100,
        30,
        &shell,
        command,
        Some(dir.to_path_buf()),
        RecorderOptions::default(),
    )
    .unwrap()
}

fn finish(tab: PtyTab) -> (Vec<Value>, Vec<(String, Vec<u8>)>) {
    let path = tab.recording_path().unwrap().to_path_buf();
    drop(tab);
    let records = records(&path);
    let inputs = records
        .iter()
        .filter(|record| record["kind"] == "input")
        .map(|record| {
            (
                record["origin"].as_str().unwrap().to_owned(),
                decode_bytes(record),
            )
        })
        .collect();
    (records, inputs)
}

fn payload_block() -> &'static str {
    "  - item café\tαβ😀\n\n\tindented code line !@#$%^&*()\n"
}

fn long_payload(target: usize) -> String {
    let block = payload_block();
    let mut payload = String::new();
    while payload.len() + block.len() <= target {
        payload.push_str(block);
    }
    while payload.len() < target {
        payload.push('x');
    }
    payload
}

#[test]
fn paste_respects_negotiated_mode_and_changes_during_operation() {
    let dir = temp_dir("paste-modes");
    let mut tab = spawn_recording_tab(dir.path());
    let first = "one\n  two\tcafé αβ😀\n\nthree";
    tab.feed(b"\x1b[?2004h");
    tab.paste(first).unwrap();
    tab.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    tab.feed(b"\x1b[?2004l");
    let second = "raw\nlines\tαβ";
    tab.paste(second).unwrap();
    tab.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    tab.feed(b"\x1b[?2004h");
    let third = "again\nframed";
    tab.paste(third).unwrap();

    let (all, inputs) = finish(tab);
    assert!(
        all.iter().all(|record| record["kind"] != "recording_gap"),
        "{all:#?}"
    );
    assert!(inputs
        .iter()
        .all(|(origin, _)| matches!(origin.as_str(), "paste" | "key" | "protocol_reply")));
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin != "protocol_reply")
        .collect();
    assert_eq!(
        inputs,
        vec![
            (
                "paste".into(),
                format!("\x1b[200~{first}\x1b[201~").into_bytes()
            ),
            ("key".into(), b"x".to_vec()),
            ("paste".into(), second.as_bytes().to_vec()),
            ("key".into(), b"\r".to_vec()),
            (
                "paste".into(),
                format!("\x1b[200~{third}\x1b[201~").into_bytes()
            ),
        ]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn multiline_paste_with_mode_disabled_is_exact_raw_payload() {
    let dir = temp_dir("paste-disabled");
    let mut tab = spawn_recording_tab(dir.path());
    let payload = "first\n\n\tsecond café αβ😀\nthird";
    tab.paste(payload).unwrap();
    let (all, inputs) = finish(tab);
    assert!(
        all.iter().all(|record| record["kind"] != "recording_gap"),
        "{all:#?}"
    );
    assert!(inputs
        .iter()
        .all(|(origin, _)| matches!(origin.as_str(), "paste" | "protocol_reply")));
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin != "protocol_reply")
        .collect();
    assert_eq!(inputs, vec![("paste".into(), payload.as_bytes().to_vec())]);
    assert!(!inputs[0].1.contains(&b'\r'));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn paste_refuses_unsafe_content_without_writing_or_recording() {
    let dir = temp_dir("paste-unsafe");
    let mut tab = spawn_recording_tab(dir.path());
    tab.feed(b"\x1b[?2004h");
    let unsafe_payloads = [
        "safe\n\x1b[201~\necho SYNTHETIC_COMMAND\n",
        "\x1b[200~payload",
        "before\x03after",
        "before\x1bafter",
        "before\x7fafter",
        "before\x00after",
        "before\x07after",
        "before\x0bafter",
        "before\x0cafter",
        "before\u{0085}after",
        "before\u{009b}201~after",
    ];
    for payload in unsafe_payloads {
        assert!(tab.paste(payload).is_err(), "{payload:?}");
    }
    let (all, inputs) = finish(tab);
    assert!(
        all.iter().all(|record| record["kind"] != "input"),
        "unsafe pastes must not produce input records: {all:#?}"
    );
    assert!(inputs.is_empty(), "{inputs:?}");
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn paste_preserves_safe_unicode_tabs_indentation_and_newline_forms() {
    let dir = temp_dir("paste-safe-newlines");
    let mut tab = spawn_recording_tab(dir.path());
    let payload = "  indented\r\n\tline café αβ😀\rlast\nline";
    tab.feed(b"\x1b[?2004h");
    tab.paste(payload).unwrap();
    let (all, inputs) = finish(tab);
    assert!(
        all.iter().all(|record| record["kind"] != "recording_gap"),
        "{all:#?}"
    );
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin == "paste")
        .collect();
    assert_eq!(
        inputs,
        vec![(
            "paste".into(),
            format!("\x1b[200~{payload}\x1b[201~").into_bytes()
        )]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn interactive_control_keys_bypass_paste_validation() {
    let dir = temp_dir("paste-interactive-keys");
    let mut tab = spawn_recording_tab(dir.path());
    tab.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    tab.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    tab.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let (all, inputs) = finish(tab);
    assert!(
        all.iter().all(|record| record["kind"] != "recording_gap"),
        "{all:#?}"
    );
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin == "key")
        .collect();
    assert_eq!(
        inputs,
        vec![
            ("key".into(), vec![0x03]),
            ("key".into(), vec![0x1b]),
            ("key".into(), vec![0x0d]),
        ]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn long_multiline_paste_is_one_framed_write_and_one_recording_event() {
    let dir = temp_dir("paste-long");
    let mut tab = spawn_recording_tab(dir.path());
    let payload = long_payload(50 * 1024);
    assert!(payload.len() >= 50 * 1024);
    tab.feed(b"\x1b[?2004h");
    tab.paste(&payload).unwrap();
    let (all, inputs) = finish(tab);
    let mut expected = b"\x1b[200~".to_vec();
    expected.extend_from_slice(payload.as_bytes());
    expected.extend_from_slice(b"\x1b[201~");
    assert!(
        all.iter().all(|record| record["kind"] != "recording_gap"),
        "long paste generated recording gaps"
    );
    assert!(inputs
        .iter()
        .all(|(origin, _)| matches!(origin.as_str(), "paste" | "protocol_reply")));
    let pastes: Vec<_> = inputs
        .iter()
        .filter(|(origin, _)| origin == "paste")
        .collect();
    assert_eq!(pastes.len(), 1);
    assert_eq!(pastes[0].1, expected);
    assert!(!pastes[0].1[6..6 + payload.len()].contains(&b'\r'));
    let _ = std::fs::remove_dir_all(dir.path());
}
