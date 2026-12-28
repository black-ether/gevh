//! Terminal paste encoding, destination and recording regressions.

use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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

#[cfg(unix)]
fn wait_fixture_ready(mut tab: PtyTab) -> PtyTab {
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
    tab
}

#[cfg(not(unix))]
fn wait_fixture_ready(tab: PtyTab) -> PtyTab {
    tab
}

fn spawn_recording_tab(dir: &std::path::Path) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "ping -n 3 127.0.0.1 >nul"]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = CommandBuilder::new("/bin/sh");
        // Raw/no-echo keeps control bytes such as Ctrl+C from signalling the
        // fixture and avoids terminal echo filling the recorder queue.
        command.args(["-c", "stty raw -echo; printf READY; sleep 5"]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    wait_fixture_ready(
        PtyTab::spawn_command_with_recording(
            100,
            30,
            &shell,
            command,
            Some(dir.to_path_buf()),
            RecorderOptions::default(),
        )
        .unwrap(),
    )
}

fn spawn_consuming_recording_tab(dir: &std::path::Path) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "findstr /r /c:.* >nul"]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "stty raw -echo; printf READY; cat >/dev/null"]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    wait_fixture_ready(
        PtyTab::spawn_command_with_recording(
            100,
            30,
            &shell,
            command,
            Some(dir.to_path_buf()),
            RecorderOptions::default(),
        )
        .unwrap(),
    )
}

fn spawn_nonreading_recording_tab(dir: &std::path::Path, seconds: u32) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = CommandBuilder::new("cmd.exe");
        let count = seconds.max(1);
        command.args(["/d", "/c", &format!("ping -n {count} 127.0.0.1 >nul")]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = CommandBuilder::new("/bin/sh");
        // Raw/no-echo keeps the child non-reading without discard-on-overflow
        // or echo behaviour allowing an 8 MiB write to finish.
        command.args([
            "-c",
            &format!("stty raw -echo; printf READY; sleep {seconds}"),
        ]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    wait_fixture_ready(
        PtyTab::spawn_command_with_recording(
            100,
            30,
            &shell,
            command,
            Some(dir.to_path_buf()),
            RecorderOptions::default(),
        )
        .unwrap(),
    )
}

fn spawn_slow_consuming_recording_tab(dir: &std::path::Path) -> PtyTab {
    let (shell, command) = if cfg!(windows) {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args([
            "/d",
            "/c",
            "ping -n 2 127.0.0.1 >nul & findstr /r /c:.* >nul",
        ]);
        (std::path::PathBuf::from("cmd.exe"), command)
    } else {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args([
            "-c",
            "stty raw -echo; printf READY; sleep 0.2; cat >/dev/null",
        ]);
        (std::path::PathBuf::from("/bin/sh"), command)
    };
    wait_fixture_ready(
        PtyTab::spawn_command_with_recording(
            100,
            30,
            &shell,
            command,
            Some(dir.to_path_buf()),
            RecorderOptions::default(),
        )
        .unwrap(),
    )
}

fn wait_for_in_flight(tab: &PtyTab, timeout: Duration) -> bool {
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

fn finish(tab: PtyTab) -> (Vec<Value>, Vec<(String, Vec<u8>)>) {
    assert!(
        tab.wait_for_input_idle(Duration::from_secs(5)),
        "terminal input did not drain before recording finish"
    );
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
    // Consuming child: this fixture verifies byte-exact delivery, framing and
    // one recording event rather than OS pipe-buffer capacity.
    let mut tab = spawn_consuming_recording_tab(dir.path());
    let payload = long_payload(50 * 1024);
    assert!(payload.len() >= 50 * 1024);
    tab.feed(b"\x1b[?2004h");
    let enqueue_started = Instant::now();
    tab.paste(&payload).unwrap();
    let enqueue_elapsed = enqueue_started.elapsed();
    let delivery_started = Instant::now();
    assert!(tab.wait_for_input_idle(Duration::from_secs(5)));
    let delivery_elapsed = delivery_started.elapsed();
    eprintln!("50KiB framed paste: enqueue={enqueue_elapsed:?} delivery={delivery_elapsed:?}");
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

#[test]
fn slow_consuming_child_eventually_receives_exact_ten_thousand_line_paste() {
    let dir = temp_dir("paste-slow-ten-thousand");
    let mut tab = spawn_slow_consuming_recording_tab(dir.path());
    let mut payload = String::new();
    for line in 0..10_000 {
        payload.push_str(&format!("line {line}\talpha beta\n"));
    }
    tab.feed(b"\x1b[?2004h");
    let enqueue_started = Instant::now();
    tab.paste(&payload).unwrap();
    let enqueue_elapsed = enqueue_started.elapsed();
    assert!(
        enqueue_elapsed < Duration::from_millis(500),
        "large paste enqueue blocked for {enqueue_elapsed:?}"
    );
    let delivery_started = Instant::now();
    assert!(
        tab.wait_for_input_idle(Duration::from_secs(8)),
        "slow child did not receive the paste within the external deadline"
    );
    let delivery_elapsed = delivery_started.elapsed();
    eprintln!(
        "slow ten-thousand-line paste: enqueue={enqueue_elapsed:?} delivery={delivery_elapsed:?}"
    );
    let (all, inputs) = finish(tab);
    assert!(all.iter().all(|record| record["kind"] != "recording_gap"));
    let pastes: Vec<_> = inputs
        .iter()
        .filter(|(origin, _)| origin == "paste")
        .collect();
    assert_eq!(pastes.len(), 1);
    let mut expected = b"\x1b[200~".to_vec();
    expected.extend_from_slice(payload.as_bytes());
    expected.extend_from_slice(b"\x1b[201~");
    assert_eq!(pastes[0].1, expected);
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn non_reading_child_does_not_block_enqueue_or_termination() {
    let dir = temp_dir("paste-nonreading");
    let mut tab = spawn_nonreading_recording_tab(dir.path(), 5);
    let payload = "x".repeat(8 * 1024 * 1024);
    tab.feed(b"\x1b[?2004h");
    let started = Instant::now();
    tab.paste(&payload).unwrap();
    let enqueue = started.elapsed();
    assert!(
        enqueue < Duration::from_secs(2),
        "non-reading child blocked paste enqueue for {enqueue:?}"
    );
    let key_started = Instant::now();
    tab.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    assert!(
        key_started.elapsed() < Duration::from_secs(1),
        "non-reading child blocked interactive key enqueue"
    );
    assert!(
        wait_for_in_flight(&tab, Duration::from_secs(2)),
        "writer never entered the blocked delivery"
    );
    std::thread::sleep(Duration::from_millis(50));
    let status = tab.input_status();
    assert!(!status.writer_finished);
    assert!(
        status.in_flight.is_some(),
        "non-reading child did not keep the payload in flight: {status:?}"
    );
    let drop_started = Instant::now();
    drop(tab);
    let termination = drop_started.elapsed();
    eprintln!("non-reading child: enqueue={enqueue:?} termination={termination:?}");
    assert!(
        termination < Duration::from_secs(3),
        "termination blocked for {termination:?}"
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn child_exit_is_observed_while_delivery_is_blocked() {
    let dir = temp_dir("paste-child-exit");
    let mut tab = spawn_nonreading_recording_tab(dir.path(), 2);
    let payload = "y".repeat(8 * 1024 * 1024);
    tab.feed(b"\x1b[?2004h");
    tab.paste(&payload).unwrap();
    assert!(
        wait_for_in_flight(&tab, Duration::from_secs(2)),
        "writer never entered blocked delivery before child exit"
    );
    std::thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    let deadline = started + Duration::from_secs(10);
    while !tab.exited() {
        assert!(
            Instant::now() < deadline,
            "child exit was not observed independently of the blocked writer"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("child exit observed after {:?}", started.elapsed());
    let drop_started = Instant::now();
    drop(tab);
    assert!(
        drop_started.elapsed() < Duration::from_secs(3),
        "shutdown after child exit blocked for {:?}",
        drop_started.elapsed()
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn repeated_blocked_terminals_terminate_within_bounded_time() {
    // Isolate this test's per-terminal reservations and abandoned workers from
    // unrelated tests sharing the process-wide registry in parallel runs.
    let _scope = registry_scope(super::delivery::MAX_TERMINAL_RESOURCES);
    let dir = temp_dir("paste-repeated-blocked");
    let payload = "z".repeat(4 * 1024 * 1024);
    let before = super::delivery::global_resource_snapshot();
    for cycle in 0..3 {
        let mut tab = spawn_nonreading_recording_tab(dir.path(), 5);
        tab.feed(b"\x1b[?2004h");
        tab.paste(&payload).unwrap();
        assert!(
            wait_for_in_flight(&tab, Duration::from_secs(2)),
            "cycle {cycle}: writer did not enter blocked delivery"
        );
        std::thread::sleep(Duration::from_millis(50));
        let status = tab.input_status();
        assert!(
            status.in_flight.is_some(),
            "cycle {cycle}: blocked delivery completed before termination: {status:?}"
        );
        let started = Instant::now();
        drop(tab);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "cycle {cycle}: blocked termination took {:?}",
            started.elapsed()
        );
    }
    let after = super::delivery::global_resource_snapshot();
    eprintln!(
        "repeated blocked terminals (3 cycles): registry before={before:?} after={after:?} limit={}",
        super::delivery::MAX_TERMINAL_RESOURCES
    );
    assert!(
        after.2 <= super::delivery::MAX_TERMINAL_RESOURCES,
        "live input workers exceeded process-wide bound: {after:?}"
    );
    assert!(
        after.0.saturating_sub(before.0) <= 3,
        "repeated blocked terminals accumulated too many abandoned workers: before={before:?} after={after:?}"
    );
    assert!(
        after
            .1
            .saturating_sub(before.1)
            <= 3 * (4 * 1024 * 1024 + 12),
        "repeated blocked terminals retained too many payload bytes: before={before:?} after={after:?}"
    );
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn small_interactive_enqueue_latency_is_nonblocking() {
    let dir = temp_dir("paste-small-enqueue");
    let mut tab = spawn_consuming_recording_tab(dir.path());
    let mut samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let started = Instant::now();
        tab.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        samples.push(started.elapsed());
    }
    let total: Duration = samples.iter().sum();
    let max = samples.iter().max().copied().unwrap_or_default();
    let delivery_started = Instant::now();
    assert!(tab.wait_for_input_idle(Duration::from_secs(5)));
    let delivery_elapsed = delivery_started.elapsed();
    eprintln!(
        "small key enqueue (100): avg={:?} max={max:?} delivery={delivery_elapsed:?}",
        total / samples.len() as u32
    );
    let _ = finish(tab);
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn external_input_reuses_encoding_paste_safety_and_recording() {
    let dir = temp_dir("external-input-recording");
    let mut tab = spawn_recording_tab(dir.path());
    tab.feed(b"\x1b[?2004h");
    let run = tab
        .external_input(ExternalInputAction::Run {
            text: "echo café\nline2".into(),
        })
        .unwrap();
    let send = tab
        .external_input(ExternalInputAction::Send {
            text: "raw\nlines".into(),
        })
        .unwrap();
    let key = tab
        .external_input(ExternalInputAction::Key {
            key: InputKey::CtrlC,
        })
        .unwrap();
    for invalid in [
        "bad\x03",
        "bad\x1b",
        "bad\x1b[201~",
        "bad\x7f",
        "bad\u{0085}",
    ] {
        assert!(
            tab.external_input(ExternalInputAction::Send {
                text: invalid.into()
            })
            .map(|_| ())
            .is_err(),
            "unsafe external text was accepted: {invalid:?}"
        );
    }
    assert!(tab.wait_for_input_idle(Duration::from_secs(5)));
    assert!(matches!(
        run.outcome(),
        Some(InputOutcome::Confirmed { .. })
    ));
    assert!(matches!(
        send.outcome(),
        Some(InputOutcome::Confirmed { .. })
    ));
    assert!(matches!(
        key.outcome(),
        Some(InputOutcome::Confirmed { bytes: 1 })
    ));
    let (all, inputs) = finish(tab);
    assert!(all.iter().all(|record| record["kind"] != "recording_gap"));
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin != "protocol_reply")
        .collect();
    assert_eq!(
        inputs,
        vec![
            (
                "external".into(),
                b"\x1b[200~echo caf\xc3\xa9\nline2\x1b[201~".to_vec()
            ),
            ("external".into(), b"\r".to_vec()),
            ("external".into(), b"\x1b[200~raw\nlines\x1b[201~".to_vec()),
            ("external".into(), vec![0x03]),
        ]
    );
    let _ = std::fs::remove_dir_all(dir.path());

    let dir = temp_dir("external-input-raw-mode");
    let mut tab = spawn_recording_tab(dir.path());
    let send = tab
        .external_input(ExternalInputAction::Send {
            text: "first\nsecond".into(),
        })
        .unwrap();
    assert!(tab.wait_for_input_idle(Duration::from_secs(5)));
    assert!(matches!(
        send.outcome(),
        Some(InputOutcome::Confirmed { .. })
    ));
    let (_all, inputs) = finish(tab);
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin != "protocol_reply")
        .collect();
    assert_eq!(inputs, vec![("external".into(), b"first\nsecond".to_vec())]);
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn local_paste_key_and_external_origins_stay_distinct() {
    let dir = temp_dir("mixed-input-origins");
    let mut tab = spawn_recording_tab(dir.path());
    tab.paste("local-paste").unwrap();
    tab.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    let external = tab
        .external_input(ExternalInputAction::Send {
            text: "external".into(),
        })
        .unwrap();
    assert!(tab.wait_for_input_idle(Duration::from_secs(5)));
    assert!(matches!(
        external.outcome(),
        Some(InputOutcome::Confirmed { .. })
    ));
    let (_all, inputs) = finish(tab);
    let inputs: Vec<_> = inputs
        .into_iter()
        .filter(|(origin, _)| origin != "protocol_reply")
        .collect();
    assert_eq!(
        inputs,
        vec![
            ("paste".into(), b"local-paste".to_vec()),
            ("key".into(), b"k".to_vec()),
            ("external".into(), b"external".to_vec()),
        ]
    );
    let _ = std::fs::remove_dir_all(dir.path());
}
