//! Terminal recording ownership and lifecycle regressions.

use super::*;
use crate::pty::recording::RecordingState;
use crate::pty::PtyTab;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> std::path::PathBuf {
    let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "gevh-app-terminal-recording-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn_recorded_shell(app: &mut App, dir: &std::path::Path) -> (crate::bsp::PaneId, ShellId) {
    let shell = crate::shell::executable();
    let command = portable_pty::CommandBuilder::new(&shell);
    let tab = PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell,
        command,
        Some(dir.to_path_buf()),
        crate::pty::RecorderOptions::default(),
    )
    .unwrap();
    let pane = app.win.layout.focus();
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    (pane, id)
}

fn screen(app: &App, shell: ShellId) -> String {
    app.ws.shells[&shell]
        .screen_snapshot()
        .lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|cell| cell.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn pump_until(app: &mut App, shell: ShellId, ready: impl Fn(&str) -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        let text = screen(app, shell);
        if ready(&text) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}; screen:\n{text}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_output(app: &mut App, shell: ShellId) {
    pump_until(
        app,
        shell,
        |text| !text.trim().is_empty(),
        "shell never produced output",
    );
}

fn paste_and_wait(app: &mut App, shell: ShellId, marker: &str) {
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .paste(&format!(" echo {marker}\r"));
    pump_until(
        app,
        shell,
        |text| text.contains(marker),
        &format!("shell never echoed {marker}"),
    );
}

fn read_records(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn decode_bytes(record: &serde_json::Value) -> Vec<u8> {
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

fn output_text(records: &[serde_json::Value]) -> String {
    let mut bytes = Vec::new();
    for record in records {
        if record["kind"] == "output" {
            bytes.extend(decode_bytes(record));
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn input_bytes(records: &[serde_json::Value], origin: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for record in records {
        if record["kind"] == "input" && record["origin"] == origin {
            bytes.extend(decode_bytes(record));
        }
    }
    bytes
}

#[test]
fn detach_and_reattach_preserve_recording_identity_and_continuity() {
    let dir = temp_dir("detach");
    let mut app = App::new();
    let (pane, shell) = spawn_recorded_shell(&mut app, &dir);
    let id = app.ws.shells[&shell].recording_id().unwrap().to_owned();
    let path = app.ws.shells[&shell].recording_path().unwrap();
    wait_for_output(&mut app, shell);

    paste_and_wait(&mut app, shell, "REC_DETACH_BEFORE");
    assert!(app.detach_terminal(pane, shell));
    assert_eq!(app.detached_terminals(), [shell]);
    assert_eq!(app.ws.shells[&shell].recording_id().unwrap(), id);
    assert_eq!(app.ws.shells[&shell].recording_path().unwrap(), path);

    paste_and_wait(&mut app, shell, "REC_DETACH_DURING");
    assert_eq!(app.ws.shells[&shell].recording_id().unwrap(), id);
    assert_eq!(app.ws.shells[&shell].recording_path().unwrap(), path);

    assert!(app.attach_terminal(shell));
    assert_eq!(app.ws.shells[&shell].recording_id().unwrap(), id);
    assert_eq!(app.ws.shells[&shell].recording_path().unwrap(), path);
    paste_and_wait(&mut app, shell, "REC_DETACH_AFTER");

    app.terminate_terminal(shell);
    assert!(!app.ws.shells.contains_key(&shell));
    let records = read_records(&path);
    let starts: Vec<&serde_json::Value> = records
        .iter()
        .filter(|record| record["kind"] == "terminal_start")
        .collect();
    assert_eq!(starts.len(), 1, "{records:#?}");
    assert_eq!(starts[0]["recording_id"], id);
    let text = output_text(&records);
    for marker in ["REC_DETACH_BEFORE", "REC_DETACH_DURING", "REC_DETACH_AFTER"] {
        assert!(text.contains(marker), "missing {marker} in output: {text}");
    }
    let pasted = String::from_utf8_lossy(&input_bytes(&records, "paste")).into_owned();
    for marker in ["REC_DETACH_BEFORE", "REC_DETACH_DURING", "REC_DETACH_AFTER"] {
        assert!(pasted.contains(marker), "missing pasted {marker}: {pasted}");
    }
    let terminal_end = records
        .iter()
        .find(|record| record["kind"] == "terminal_end")
        .expect("closing the terminal records a confirmed end");
    assert_eq!(terminal_end["confirmed"], true);
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], true);
    assert_eq!(end["terminal_end_confirmed"], true);
    for (index, record) in records.iter().enumerate() {
        assert_eq!(record["seq"], (index + 1) as u64);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closing_a_terminal_tab_finalizes_its_recorder() {
    let dir = temp_dir("close-tab");
    let mut app = App::new();
    let (_pane, shell) = spawn_recorded_shell(&mut app, &dir);
    let path = app.ws.shells[&shell].recording_path().unwrap();
    wait_for_output(&mut app, shell);
    paste_and_wait(&mut app, shell, "REC_CLOSE_TAB");
    app.close_focused_tab();
    assert!(!app.ws.shells.contains_key(&shell));
    assert!(app.detached_terminals().is_empty());
    let records = read_records(&path);
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], true);
    assert_eq!(end["terminal_end_confirmed"], true);
    assert!(records
        .iter()
        .any(|record| record["kind"] == "terminal_end"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn independent_terminals_have_distinct_concurrent_recordings() {
    let dir = temp_dir("independent");
    let mut app = App::new();
    let (_pane, first) = spawn_recorded_shell(&mut app, &dir);
    let first_id = app.ws.shells[&first].recording_id().unwrap().to_owned();
    let first_path = app.ws.shells[&first].recording_path().unwrap();
    let (_pane, second) = spawn_recorded_shell(&mut app, &dir);
    let second_id = app.ws.shells[&second].recording_id().unwrap().to_owned();
    let second_path = app.ws.shells[&second].recording_path().unwrap();
    assert_ne!(first_id, second_id);
    assert_ne!(first_path, second_path);
    wait_for_output(&mut app, first);
    wait_for_output(&mut app, second);

    paste_and_wait(&mut app, first, "REC_FIRST_ONLY");
    paste_and_wait(&mut app, second, "REC_SECOND_ONLY");

    app.terminate_terminal(first);
    app.terminate_terminal(second);
    let first_records = read_records(&first_path);
    let second_records = read_records(&second_path);
    assert_eq!(first_records[0]["recording_id"], first_id);
    assert_eq!(second_records[0]["recording_id"], second_id);
    let first_output = output_text(&first_records);
    let second_output = output_text(&second_records);
    assert!(first_output.contains("REC_FIRST_ONLY"));
    assert!(!first_output.contains("REC_SECOND_ONLY"));
    assert!(second_output.contains("REC_SECOND_ONLY"));
    assert!(!second_output.contains("REC_FIRST_ONLY"));
    assert_eq!(first_records.last().unwrap()["complete"], true);
    assert_eq!(second_records.last().unwrap()["complete"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn newly_spawned_terminal_gets_a_new_recording_identity() {
    let dir = temp_dir("new-identity");
    let shell = crate::shell::executable();
    let first = PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell,
        portable_pty::CommandBuilder::new(&shell),
        Some(dir.clone()),
        crate::pty::RecorderOptions::default(),
    )
    .unwrap();
    let first_id = first.recording_id().unwrap().to_owned();
    drop(first);
    let second = PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell,
        portable_pty::CommandBuilder::new(&shell),
        Some(dir.clone()),
        crate::pty::RecorderOptions::default(),
    )
    .unwrap();
    let second_id = second.recording_id().unwrap().to_owned();
    assert_ne!(first_id, second_id);
    let status = second.recording_status().unwrap();
    assert_ne!(status.state, RecordingState::Failed);
    drop(second);
    let _ = std::fs::remove_dir_all(dir);
}
