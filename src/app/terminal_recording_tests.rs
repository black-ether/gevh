//! Terminal recording ownership and lifecycle regressions.

use super::*;
use crate::pty::recording::RecordingState;
use crate::pty::PtyTab;
use std::time::{Duration, Instant};

fn temp_dir(label: &str) -> crate::temp::TestDir {
    crate::temp::TestDir::new(label)
}

fn spawn_recorded_shell(app: &mut App, dir: &std::path::Path) -> (crate::bsp::PaneId, ShellId) {
    spawn_recorded_shell_with(
        app,
        Some(dir.to_path_buf()),
        crate::pty::RecorderOptions::default(),
    )
}

fn spawn_recorded_shell_with(
    app: &mut App,
    dir: Option<std::path::PathBuf>,
    options: crate::pty::RecorderOptions,
) -> (crate::bsp::PaneId, ShellId) {
    let shell = crate::shell::executable();
    let command = portable_pty::CommandBuilder::new(&shell);
    let tab = PtyTab::spawn_command_with_recording(80, 24, &shell, command, dir, options).unwrap();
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
        .paste(&format!(" echo {marker}\r"))
        .unwrap();
    pump_until(
        app,
        shell,
        |text| text.contains(marker),
        &format!("shell never echoed {marker}"),
    );
    assert!(
        app.ws.shells[&shell].wait_for_input_idle(Duration::from_secs(5)),
        "pasted input for {marker} did not drain before recording assertion"
    );
}

pub(super) fn read_records(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Reads only complete output records already flushed to an active recording.
fn recorded_output_text(path: &std::path::Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let mut bytes = Vec::new();
    for line in text.lines() {
        if let Ok(record) = serde_json::from_str::<serde_json::Value>(line) {
            if record["kind"] == "output" && record["bytes"].as_str().is_some() {
                bytes.extend(decode_bytes(&record));
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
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

pub(super) fn input_bytes(records: &[serde_json::Value], origin: &str) -> Vec<u8> {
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
        Some(dir.to_path_buf()),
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
        Some(dir.to_path_buf()),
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

fn run_marker(app: &mut App, shell: ShellId, marker: &str) {
    let tab = app.ws.shells.get_mut(&shell).unwrap();
    let command = format!("echo {marker}");
    tab.paste(&format!(" {command}")).unwrap();
    tab.key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    ));
    pump_until(
        app,
        shell,
        |text| {
            text.lines().any(|line| {
                // The marker output may share a line with the POSIX prompt
                // ("# MARKER"); exclude the echoed command itself, which can
                // still carry a shell prompt prefix ("$  echo MARKER").
                let line = line.trim();
                line.ends_with(marker) && !line.contains(&command)
            })
        },
        &format!("shell never printed {marker}"),
    );
    assert!(
        app.ws.shells[&shell].wait_for_input_idle(Duration::from_secs(5)),
        "input for {marker} did not drain before recording assertion"
    );
}

fn set_old(path: &std::path::Path) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap_or_else(|error| {
            panic!(
                "cannot open recording {} to age it: {error}",
                path.display()
            )
        });
    file.set_modified(
        std::time::SystemTime::now() - std::time::Duration::from_secs(11 * 24 * 60 * 60),
    )
    .unwrap_or_else(|error| {
        panic!(
            "cannot set modified time on recording {}: {error}",
            path.display()
        )
    });
}

fn start_record(id: &str) -> String {
    format!(
        "{{\"format\":\"gevh-terminal-recording\",\"version\":1,\"seq\":1,\"timestamp_unix_ms\":1,\"kind\":\"terminal_start\",\"recording_id\":\"{id}\",\"encoding\":\"base64\",\"shell\":{{\"path\":\"/bin/sh\",\"title\":\"sh\",\"argv\":[\"/bin/sh\"]}},\"initial_columns\":80,\"initial_rows\":24,\"working_directory\":null,\"capture_input\":true,\"capture_output\":true}}"
    )
}

fn write_old_recording(dir: &std::path::Path, id: &str) -> std::path::PathBuf {
    let path = dir.join(format!("{id}.jsonl"));
    let end = "{\"format\":\"gevh-terminal-recording\",\"version\":1,\"seq\":2,\"timestamp_unix_ms\":1,\"kind\":\"recording_end\",\"complete\":true,\"event_count\":1,\"terminal_end_confirmed\":true}";
    std::fs::write(&path, format!("{}\n{}\n", start_record(id), end)).unwrap();
    set_old(&path);
    path
}

fn wait_for(app: &mut App, what: &str, ready: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick();
        if ready(app) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn render_rows(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol().to_owned())
                .collect::<String>()
        })
        .collect()
}

fn status_of(app: &App, shell: ShellId) -> crate::pty::recording::RecordingStatus {
    app.ws.shells[&shell].recording_status().unwrap()
}

fn wait_status(app: &mut App, shell: ShellId, want: RecordingState) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        if status_of(app, shell).state == want {
            // One more pump surfaces the status through the feedback path.
            app.pump_shells();
            if status_of(app, shell).state == want {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "status stuck at {:?}",
            status_of(app, shell)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn recording_settings_default_persist_toggle_independently_and_render() {
    let mut app = App::new();
    assert!(app.record_terminal_input);
    assert!(app.record_terminal_output);
    assert_eq!(
        app.terminal_recording_capture(),
        crate::pty::CaptureOptions {
            input: true,
            output: true
        }
    );
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("record_input=true\n"), "{prefs}");
    assert!(prefs.contains("record_output=true\n"), "{prefs}");

    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::F(12),
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    assert!(app.settings_open);
    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::BackTab,
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::BackTab,
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    assert_eq!(app.settings_page, SettingsPage::Recording);
    let text = render_rows(&mut app, 100, 24).join("\n");
    assert!(text.contains("Settings / Terminal Recording"), "{text}");
    assert!(text.contains("1 Record terminal input"), "{text}");
    assert!(text.contains("2 Record terminal output"), "{text}");
    assert!(text.contains("sensitive data"), "{text}");
    assert!(text.contains("not automatically filtered"), "{text}");
    assert_eq!(text.matches("Enabled").count(), 2, "{text}");

    let press = |app: &mut App, key: char| {
        app.handle_key(
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char(key),
                crossterm::event::KeyModifiers::NONE,
            ),
            24,
        );
    };
    press(&mut app, '1');
    assert!(!app.record_terminal_input);
    assert!(app.record_terminal_output);
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("record_input=false\n"), "{prefs}");
    assert!(prefs.contains("record_output=true\n"), "{prefs}");
    let text = render_rows(&mut app, 100, 24).join("\n");
    assert_eq!(text.matches("Disabled").count(), 1, "{text}");
    assert_eq!(text.matches("Enabled").count(), 1, "{text}");

    press(&mut app, '2');
    assert!(!app.record_terminal_input && !app.record_terminal_output);
    let text = render_rows(&mut app, 100, 24).join("\n");
    assert_eq!(text.matches("Disabled").count(), 2, "{text}");
    let prefs = app.appearance_preferences();
    assert!(prefs.contains("record_input=false\n"), "{prefs}");
    assert!(prefs.contains("record_output=false\n"), "{prefs}");

    press(&mut app, '1');
    assert!(app.record_terminal_input && !app.record_terminal_output);
    let prefs = app.appearance_preferences();
    let mut restored = App::new();
    restored.restore_appearance(&prefs);
    assert!(restored.record_terminal_input);
    assert!(!restored.record_terminal_output);
    assert_eq!(restored.appearance_preferences(), prefs);
}

#[test]
fn recording_settings_apply_immediately_to_active_and_detached_terminals() {
    let dir = temp_dir("settings-live");
    let mut app = App::new();
    let (pane, shell) = spawn_recorded_shell(&mut app, &dir);
    wait_for_output(&mut app, shell);
    let id = app.ws.shells[&shell].recording_id().unwrap().to_owned();
    let path = app.ws.shells[&shell].recording_path().unwrap();
    assert!(app.detach_terminal(pane, shell));
    assert_eq!(app.detached_terminals(), [shell]);

    app.set_terminal_input_recording(false);
    assert_eq!(
        app.ws.shells[&shell].recording_capture(),
        Some(crate::pty::CaptureOptions {
            input: false,
            output: true
        })
    );
    assert_eq!(app.ws.shells[&shell].recording_id(), Some(id.as_str()));
    run_marker(&mut app, shell, "REC_IN_OFF");

    app.set_terminal_output_recording(false);
    assert_eq!(
        app.ws.shells[&shell].recording_capture(),
        Some(crate::pty::CaptureOptions {
            input: false,
            output: false
        })
    );
    run_marker(&mut app, shell, "REC_BOTH_OFF");
    assert_eq!(app.ws.shells[&shell].recording_path().unwrap(), path);

    app.set_terminal_input_recording(true);
    run_marker(&mut app, shell, "REC_IN_ON");
    app.set_terminal_output_recording(true);
    run_marker(&mut app, shell, "REC_BOTH_ON");
    assert_eq!(app.ws.shells[&shell].recording_id(), Some(id.as_str()));
    assert_eq!(app.ws.shells[&shell].recording_path().unwrap(), path);

    app.terminate_terminal(shell);
    assert!(!app.ws.shells.contains_key(&shell));
    let records = read_records(&path);
    let starts = records
        .iter()
        .filter(|record| record["kind"] == "terminal_start")
        .count();
    assert_eq!(
        starts, 1,
        "settings must not restart or re-identify terminal"
    );
    assert_eq!(records[0]["recording_id"], id);
    for (index, record) in records.iter().enumerate() {
        assert_eq!(record["seq"], (index + 1) as u64);
    }
    let transitions: Vec<(bool, bool)> = records
        .iter()
        .filter(|record| record["kind"] == "capture_state")
        .map(|record| {
            (
                record["input"].as_bool().unwrap(),
                record["output"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        transitions,
        vec![(false, true), (false, false), (true, false), (true, true)]
    );
    let output = output_text(&records);
    assert!(output.contains("REC_IN_OFF"), "{output}");
    assert!(output.contains("REC_BOTH_ON"), "{output}");
    assert!(!output.contains("REC_BOTH_OFF"), "{output}");
    assert!(!output.contains("REC_IN_ON"), "{output}");
    let pasted = String::from_utf8_lossy(&input_bytes(&records, "paste")).into_owned();
    assert!(!pasted.contains("REC_IN_OFF"), "{pasted}");
    assert!(!pasted.contains("REC_BOTH_OFF"), "{pasted}");
    assert!(pasted.contains("REC_IN_ON"), "{pasted}");
    assert!(pasted.contains("REC_BOTH_ON"), "{pasted}");
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn default_terminal_recording_uses_isolated_unified_directory() {
    let mut app = App::new();
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_for_output(&mut app, shell);
    let path = app.ws.shells[&shell].recording_path().unwrap();
    let expected = crate::pty::recording::terminal_recordings_dir().unwrap();
    assert_eq!(path.parent(), Some(expected.as_path()));
    assert!(expected.ends_with(
        std::path::Path::new(".gev")
            .join("gevh")
            .join("terminal-recordings")
    ));
    assert!(
        expected.starts_with(crate::temp::tests_root()),
        "unit tests must not write to the developer's real home: {}",
        expected.display()
    );
    app.terminate_terminal(shell);
    let records = read_records(&path);
    assert_eq!(records.last().unwrap()["kind"], "recording_end");
    assert_eq!(records.last().unwrap()["complete"], true);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(crate::pty::recording::recording_lock_path(&path));
}

#[test]
fn quit_confirmation_runs_retention_once_and_cancel_keeps_terminals_running() {
    let dir = temp_dir("quit-retention");
    let mut app = App::new();
    app.set_recording_directory_override(dir.to_path_buf());
    let (_pane, shell) = spawn_recorded_shell(&mut app, &dir);
    wait_for_output(&mut app, shell);
    let active_path = app.ws.shells[&shell].recording_path().unwrap();
    set_old(&active_path);
    let old = write_old_recording(&dir, "10000000000000000000000000000001");
    let recent_id = "10000000000000000000000000000002";
    let recent = dir.join(format!("{recent_id}.jsonl"));
    std::fs::write(&recent, format!("{}\n", start_record(recent_id))).unwrap();

    app.confirm_quit = true;
    let _ = render_rows(&mut app, 100, 24);
    wait_for(&mut app, "retention did not finish", |app| {
        app.last_retention_report.is_some()
    });
    assert!(!old.exists(), "old unlocked recording should be deleted");
    assert!(recent.exists(), "recent recording preserved");
    assert!(active_path.exists(), "active recording preserved");
    let report = app.last_retention_report.clone().unwrap();
    assert_eq!(report.deleted, 1, "{report:?}");
    assert!(report.preserved_active >= 1, "{report:?}");

    // Still the same confirmation appearance: further renders/ticks must not
    // trigger cleanup again.
    let second_old = write_old_recording(&dir, "10000000000000000000000000000003");
    for _ in 0..5 {
        let _ = render_rows(&mut app, 100, 24);
        app.tick();
    }
    std::thread::sleep(Duration::from_millis(50));
    let _ = render_rows(&mut app, 100, 24);
    app.tick();
    assert!(
        second_old.exists(),
        "cleanup must trigger once per confirmation appearance"
    );

    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    assert!(!app.confirm_quit && !app.quit);
    let before = std::fs::read_to_string(&active_path).unwrap_or_default();
    assert!(
        !before.contains("\"kind\":\"recording_end\""),
        "cancel must not finalize active recorder"
    );
    run_marker(&mut app, shell, "REC_AFTER_CANCEL");
    assert!(app.ws.shells.contains_key(&shell));

    app.confirm_quit = true;
    wait_for(&mut app, "second retention did not finish", |_| {
        !second_old.exists()
    });
    assert!(active_path.exists());
    app.terminate_terminal(shell);
    let records = read_records(&active_path);
    assert_eq!(records.last().unwrap()["kind"], "recording_end");
    assert_eq!(records.last().unwrap()["complete"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(windows)]
fn recorded_fixture_command() -> (std::path::PathBuf, Vec<&'static str>) {
    (
        std::path::PathBuf::from("cmd.exe"),
        vec!["/d", "/c", "echo READY & ping -n 30 127.0.0.1 >nul"],
    )
}

#[cfg(not(windows))]
fn recorded_fixture_command() -> (std::path::PathBuf, Vec<&'static str>) {
    (
        std::path::PathBuf::from("/bin/sh"),
        vec!["-c", "printf READY; exec sleep 30"],
    )
}

#[test]
fn retention_preserves_active_recording_from_another_app_instance() {
    let dir = temp_dir("other-instance");
    let mut first = App::new();
    first.set_recording_directory_override(dir.to_path_buf());
    let mut second = App::new();
    // Use a fixed silent-after-startup child and wait until its READY output is
    // flushed: late prompt output or a pending recorder flush after set_old
    // would update the recording mtime and turn this into preserved_recent.
    let (shell_path, args) = recorded_fixture_command();
    let mut command = portable_pty::CommandBuilder::new(&shell_path);
    command.args(args);
    let tab = PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell_path,
        command,
        Some(dir.to_path_buf()),
        crate::pty::RecorderOptions::default(),
    )
    .unwrap();
    let pane = second.win.layout.focus();
    let shell = second.insert_shell(tab, pane);
    second.set_kind_in(pane, pane::Kind::Shell(shell));

    let active = second.ws.shells[&shell]
        .recording_path()
        .expect("recording path unavailable");
    let not_ready = format!("recording {} did not flush READY output", active.display());
    wait_for(&mut second, &not_ready, |_| {
        recorded_output_text(&active).contains("READY")
    });
    set_old(&active);
    first.confirm_quit = true;
    wait_for(&mut first, "retention did not finish", |app| {
        app.last_retention_report.is_some()
    });
    let report = first.last_retention_report.clone().unwrap();
    assert_eq!(report.deleted, 0, "{report:?}");
    assert!(report.preserved_active >= 1, "{report:?}");
    assert!(
        active.exists(),
        "other instance's active recording preserved"
    );
    second.terminate_terminal(shell);
    let records = read_records(&active);
    assert_eq!(records.last().unwrap()["kind"], "recording_end");
    assert_eq!(records.last().unwrap()["complete"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cancel_does_not_finalize_and_confirm_exit_finalizes_attached_and_detached() {
    let dir = temp_dir("exit-finalize");
    let mut app = App::new();
    let (pane, detached) = spawn_recorded_shell(&mut app, &dir);
    wait_for_output(&mut app, detached);
    let detached_path = app.ws.shells[&detached].recording_path().unwrap();
    assert!(app.detach_terminal(pane, detached));
    let (_pane, attached) = spawn_recorded_shell(&mut app, &dir);
    wait_for_output(&mut app, attached);
    let attached_path = app.ws.shells[&attached].recording_path().unwrap();

    app.confirm_quit = true;
    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('n'),
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    assert!(!app.confirm_quit && !app.quit);
    for path in [&detached_path, &attached_path] {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        assert!(!text.contains("\"kind\":\"recording_end\""), "{text}");
    }
    assert_eq!(app.ws.shells.len(), 2);

    app.confirm_quit = true;
    app.handle_key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('y'),
            crossterm::event::KeyModifiers::NONE,
        ),
        24,
    );
    assert!(app.quit);
    assert!(app.ws.shells.is_empty());
    assert!(app.detached_terminals().is_empty());
    for path in [&detached_path, &attached_path] {
        let records = read_records(path);
        let terminal_end = records
            .iter()
            .find(|record| record["kind"] == "terminal_end")
            .expect("confirmed terminal end");
        assert_eq!(terminal_end["confirmed"], true);
        let end = records.last().unwrap();
        assert_eq!(end["kind"], "recording_end");
        assert_eq!(end["complete"], true);
        assert_eq!(end["terminal_end_confirmed"], true);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn recorder_failure_does_not_affect_terminal_and_feedback_is_not_repeated() {
    let dir = temp_dir("failure-feedback");
    let mut app = App::new();
    let options = crate::pty::RecorderOptions {
        fail_once_after_records: Some(2),
        ..Default::default()
    };
    let (_pane, shell) = spawn_recorded_shell_with(&mut app, Some(dir.to_path_buf()), options);
    wait_for_output(&mut app, shell);
    // The injected failure fires on the first write after two records.
    // How many records a shell's startup output forms depends on how the
    // host terminal chunks it (ConPTY emits several chunks; a POSIX shell
    // may emit its prompt as one), so drive further records explicitly
    // instead of assuming startup output alone reaches the threshold.
    paste_and_wait(&mut app, shell, "REC_TRIGGER");
    wait_status(&mut app, shell, RecordingState::Incomplete);
    let path = app.ws.shells[&shell].recording_path().unwrap();
    let feedback = app.feedback.clone().expect("recording failure feedback");
    assert!(
        feedback.contains("Terminal recording incomplete") && feedback.contains("injected"),
        "{feedback}"
    );
    app.feedback = None;
    app.pump_shells();
    app.tick();
    assert!(
        app.feedback.is_none(),
        "same failure must not be reported repeatedly: {:?}",
        app.feedback
    );
    paste_and_wait(&mut app, shell, "REC_AFTER_WRITE_FAILURE");
    app.terminate_terminal(shell);
    let records = read_records(&path);
    assert!(records
        .iter()
        .any(|record| record["kind"] == "recording_failure"));
    let end = records.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], false);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn recording_open_failure_reports_once_and_terminal_still_runs() {
    let root = temp_dir("open-failure-app");
    let blocker = root.join("not-a-directory");
    std::fs::write(&blocker, b"blocker").unwrap();
    let mut app = App::new();
    let (_pane, shell) = spawn_recorded_shell_with(
        &mut app,
        Some(blocker.join("recordings")),
        Default::default(),
    );
    wait_status(&mut app, shell, RecordingState::Failed);
    let feedback = app.feedback.clone().expect("open failure feedback");
    assert!(
        feedback.contains("Terminal recording failed")
            && feedback.contains("cannot create recording directory"),
        "{feedback}"
    );
    app.feedback = None;
    app.pump_shells();
    app.tick();
    assert!(
        app.feedback.is_none(),
        "same open failure must not be repeated: {:?}",
        app.feedback
    );
    paste_and_wait(&mut app, shell, "REC_AFTER_OPEN_FAILURE");
    app.terminate_terminal(shell);
    assert!(!app.ws.shells.contains_key(&shell));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn restoring_recording_preferences_updates_existing_terminals_without_restart() {
    let dir = temp_dir("restore-live");
    let mut app = App::new();
    let (_pane, shell) = spawn_recorded_shell(&mut app, &dir);
    wait_for_output(&mut app, shell);
    let id = app.ws.shells[&shell].recording_id().unwrap().to_owned();
    let path = app.ws.shells[&shell].recording_path().unwrap();
    app.restore_appearance("record_input=false\nrecord_output=false\n");
    assert_eq!(
        app.ws.shells[&shell].recording_capture(),
        Some(crate::pty::CaptureOptions {
            input: false,
            output: false
        })
    );
    assert_eq!(app.ws.shells[&shell].recording_id(), Some(id.as_str()));
    app.terminate_terminal(shell);
    let records = read_records(&path);
    assert_eq!(records[0]["kind"], "terminal_start");
    assert_eq!(records[0]["recording_id"], id);
    let transitions: Vec<&serde_json::Value> = records
        .iter()
        .filter(|record| record["kind"] == "capture_state")
        .collect();
    assert_eq!(transitions.len(), 1, "{records:#?}");
    assert_eq!(transitions[0]["input"], false);
    assert_eq!(transitions[0]["output"], false);
    assert_eq!(records.last().unwrap()["complete"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn newly_spawned_terminals_use_current_recording_settings() {
    let dir = temp_dir("new-settings");
    let mut app = App::new();
    app.set_recording_directory_override(dir.to_path_buf());
    app.set_terminal_input_recording(false);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let shell = app.focused_shell_id();
    wait_for_output(&mut app, shell);
    let path = app.ws.shells[&shell].recording_path().unwrap();
    assert!(path.starts_with(&dir));
    let id = app.ws.shells[&shell].recording_id().unwrap().to_owned();
    run_marker(&mut app, shell, "REC_NEW_TERMINAL");
    app.terminate_terminal(shell);
    let records = read_records(&path);
    assert_eq!(records[0]["kind"], "terminal_start");
    assert_eq!(records[0]["recording_id"], id);
    assert_eq!(records[0]["capture_input"], false);
    assert_eq!(records[0]["capture_output"], true);
    assert!(!records.iter().any(|record| record["kind"] == "input"));
    let output = output_text(&records);
    assert!(output.contains("REC_NEW_TERMINAL"), "{output}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn retention_limitation_is_preserved_and_reported_once() {
    let dir = temp_dir("retention-limitation");
    let id = "10000000000000000000000000000004";
    let path = write_old_recording(&dir, id);
    let lock_path = crate::pty::recording::recording_lock_path(&path);
    // A directory at the companion lock path makes inactivity impossible to
    // establish safely.
    std::fs::create_dir(&lock_path).unwrap();
    let mut app = App::new();
    app.set_recording_directory_override(dir.to_path_buf());
    app.confirm_quit = true;
    let _ = render_rows(&mut app, 100, 24);
    wait_for(&mut app, "retention did not finish", |app| {
        app.last_retention_report.is_some()
    });
    assert!(
        path.exists(),
        "file must be preserved when inactivity is unknown"
    );
    let report = app.last_retention_report.clone().unwrap();
    assert_eq!(report.preserved_unknown_activity, 1, "{report:?}");
    let feedback = app.feedback.clone().expect("limitation feedback");
    assert!(
        feedback.contains("preserved") && feedback.contains("inactivity"),
        "{feedback}"
    );
    app.feedback = None;
    for _ in 0..3 {
        let _ = render_rows(&mut app, 100, 24);
        app.tick();
    }
    assert!(
        app.feedback.is_none(),
        "retention limitation must not be reported repeatedly: {:?}",
        app.feedback
    );
    let _ = std::fs::remove_dir_all(dir);
}
