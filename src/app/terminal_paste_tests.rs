//! Focused terminal paste routing and recording regressions across panes.

use super::*;
use crate::pty::PtyTab;
use crate::Dir;
use serde_json::Value;
use std::time::{Duration, Instant};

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

fn spawn_sleep_tab_with_options(
    dir: &std::path::Path,
    options: crate::pty::RecorderOptions,
) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = portable_pty::CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "ping -n 5 127.0.0.1 >nul"]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = portable_pty::CommandBuilder::new("/bin/sh");
        command.args(["-c", "stty raw -echo; printf READY; sleep 5"]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    let tab = PtyTab::spawn_command_with_recording(
        80,
        24,
        &shell,
        command,
        Some(dir.to_path_buf()),
        options,
    )
    .unwrap();
    #[cfg(unix)]
    {
        let mut tab = tab;
        assert!(
            tab.wait_for_screen_text("READY", Duration::from_secs(5)),
            "terminal fixture did not become ready: {}",
            tab.screen_snapshot()
                .lines
                .iter()
                .map(|line| line
                    .iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        );
        return tab;
    }
    #[cfg(not(unix))]
    {
        tab
    }
}

fn spawn_sleep_tab(dir: &std::path::Path) -> PtyTab {
    spawn_sleep_tab_with_options(dir, crate::pty::RecorderOptions::default())
}

/// Non-reading child whose terminal output is intentionally not recorded.
/// The blocked 8 MiB paste can be echoed by the PTY host; recording that
/// unrelated echo would fill the bounded recorder queue and legitimately
/// produce `recording_gap` evidence instead of testing blocked input delivery.
fn spawn_blocked_input_tab(dir: &std::path::Path) -> PtyTab {
    spawn_sleep_tab_with_options(
        dir,
        crate::pty::RecorderOptions {
            capture: crate::pty::CaptureOptions {
                input: true,
                output: false,
            },
            ..Default::default()
        },
    )
}

fn spawn_tab_in(app: &mut App, dir: &std::path::Path, pane: crate::bsp::PaneId) -> ShellId {
    let tab = spawn_sleep_tab(dir);
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    id
}

fn spawn_blocked_input_tab_in(
    app: &mut App,
    dir: &std::path::Path,
    pane: crate::bsp::PaneId,
) -> ShellId {
    let tab = spawn_blocked_input_tab(dir);
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    id
}

fn wait_in_flight(tab: &PtyTab, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if tab.input_status().in_flight.is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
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

    assert!(
        app.ws.shells[&left_shell].wait_for_input_idle(Duration::from_secs(5)),
        "left pane pastes were not delivered before recording assertion"
    );
    assert!(
        app.ws.shells[&right_shell].wait_for_input_idle(Duration::from_secs(5)),
        "right pane pastes were not delivered before recording assertion"
    );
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

#[test]
fn shared_placements_route_through_one_ordered_delivery_authority() {
    let dir = temp_dir("delivery-shared-placements");
    let mut app = App::new();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    let tab = spawn_sleep_tab(dir.path());
    let shell = app.insert_shared_shell(tab);
    let path = app.ws.shells[&shell]
        .recording_path()
        .unwrap()
        .to_path_buf();
    app.set_kind_in(left, pane::Kind::Shell(shell));
    app.set_kind_in(right, pane::Kind::Shell(shell));
    app.win.layout.set_focus(left);
    app.handle_paste("from-left:");
    app.win.layout.set_focus(right);
    app.handle_paste("from-right");
    assert!(app.ws.shells[&shell].wait_for_input_idle(Duration::from_secs(3)));
    drop(app);
    assert_eq!(
        inputs(&path),
        vec![
            ("paste".into(), b"from-left:".to_vec()),
            ("paste".into(), b"from-right".to_vec()),
        ]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn detach_and_recover_preserve_delivery_order() {
    let dir = temp_dir("delivery-detach-recover");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = spawn_tab_in(&mut app, dir.path(), pane);
    let path = app.ws.shells[&shell]
        .recording_path()
        .unwrap()
        .to_path_buf();
    app.handle_paste("before-detach");
    assert!(app.detach_active_terminal(pane));
    app.ws
        .shells
        .get_mut(&shell)
        .unwrap()
        .paste("while-detached")
        .unwrap();
    assert!(app.attach_terminal(shell));
    app.win.layout.set_focus(pane);
    app.handle_paste("after-recover");
    assert!(app.ws.shells[&shell].wait_for_input_idle(Duration::from_secs(3)));
    drop(app);
    assert_eq!(
        inputs(&path),
        vec![
            ("paste".into(), b"before-detach".to_vec()),
            ("paste".into(), b"while-detached".to_vec()),
            ("paste".into(), b"after-recover".to_vec()),
        ]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn blocked_delivery_keeps_ui_responsive_and_termination_reports_cancelled_input() {
    let dir = temp_dir("delivery-app-blocked");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = spawn_blocked_input_tab_in(&mut app, dir.path(), pane);
    let recording_path = app.ws.shells[&shell]
        .recording_path()
        .unwrap()
        .to_path_buf();
    let payload = "a".repeat(8 * 1024 * 1024);
    let started = Instant::now();
    app.handle_paste(&payload);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "UI-thread enqueue blocked for {:?}",
        started.elapsed()
    );
    assert!(wait_in_flight(
        &app.ws.shells[&shell],
        Duration::from_secs(2)
    ));
    std::thread::sleep(Duration::from_millis(50));
    let blocked_status = app.ws.shells[&shell].input_status();
    assert!(
        blocked_status.in_flight.is_some(),
        "blocked delivery completed before termination: {blocked_status:?}"
    );
    let ui_started = Instant::now();
    app.pump_shells();
    app.tick();
    let ui_elapsed = ui_started.elapsed();
    assert!(
        ui_elapsed < Duration::from_secs(1),
        "UI loop stalled during blocked delivery for {ui_elapsed:?}"
    );
    app.handle_paste("queued-behind");
    let terminate_started = Instant::now();
    app.terminate_terminal(shell);
    let termination = terminate_started.elapsed();
    assert!(
        termination < Duration::from_secs(3),
        "termination blocked for {termination:?}"
    );
    eprintln!("blocked delivery: UI tick={ui_elapsed:?} termination={termination:?}");
    assert!(app.ws.shells.is_empty());
    let feedback = app.feedback.as_deref().unwrap_or("");
    assert!(
        feedback.contains("cancelled") || feedback.contains("unknown outcome"),
        "expected cancellation/unknown feedback, got {feedback:?}"
    );
    let all = records(&recording_path);
    let recorded_inputs = inputs(&recording_path);
    assert!(
        recorded_inputs.iter().all(|(origin, bytes)| {
            // Only bytes already confirmed written as a strict prefix of the
            // blocked paste may be recorded; cancelled queued input (including
            // queued-behind) and non-paste input must not appear.
            origin.as_str() == "paste"
                && bytes.len() < payload.len()
                && payload.as_bytes().starts_with(bytes)
        }),
        "recorded input must be a confirmed prefix of the blocked paste only; recorded lengths: {:?}",
        recorded_inputs
            .iter()
            .map(|(origin, bytes)| (origin.as_str(), bytes.len()))
            .collect::<Vec<_>>()
    );
    let gaps: Vec<_> = all
        .iter()
        .filter(|record| record["kind"] == "recording_gap")
        .collect();
    assert!(gaps.is_empty(), "unexpected recording gap: {gaps:?}");
    let end = all.last().unwrap();
    assert_eq!(end["kind"], "recording_end");
    assert_eq!(end["complete"], false);
    assert_eq!(end["input_evidence"], "unknown_in_flight");
    assert!(end["reason"]
        .as_str()
        .unwrap()
        .contains("input delivery outcome unknown"));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn application_shutdown_with_blocked_delivery_returns_promptly() {
    let dir = temp_dir("delivery-app-shutdown");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = spawn_blocked_input_tab_in(&mut app, dir.path(), pane);
    let payload = "b".repeat(8 * 1024 * 1024);
    app.handle_paste(&payload);
    assert!(wait_in_flight(
        &app.ws.shells[&shell],
        Duration::from_secs(2)
    ));
    std::thread::sleep(Duration::from_millis(50));
    let blocked_status = app.ws.shells[&shell].input_status();
    assert!(
        blocked_status.in_flight.is_some(),
        "blocked delivery completed before shutdown: {blocked_status:?}"
    );
    let started = Instant::now();
    drop(app);
    let shutdown = started.elapsed();
    assert!(
        shutdown < Duration::from_secs(3),
        "application shutdown blocked on input delivery for {shutdown:?}"
    );
    eprintln!("blocked delivery: application shutdown={shutdown:?}");
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn terminal_spawn_failure_uses_existing_feedback_line() {
    let mut app = App::new();
    app.open_shell_with(std::path::Path::new("definitely-missing-gevh-shell"));
    assert!(
        app.feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains("Cannot open terminal")),
        "spawn failure was not surfaced: {:?}",
        app.feedback
    );
    assert!(app.ws.shells.is_empty());
}
