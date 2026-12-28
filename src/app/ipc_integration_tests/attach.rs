use super::*;
use crate::app::terminal_recording_tests::{input_bytes, read_records};
use crate::ipc::{
    report_attach_outcome, subscribe_attach, write_attach_message, AttachConnection, AttachEnd,
    AttachMessage, AttachScreen, ClientError,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};

fn open_attach(ipc: &mut AppIpc, app: &mut App, id: ShellId) -> AttachConnection {
    drive_client(ipc, app, "connect attach", move |instance| {
        let id = QualifiedTerminalId::new(instance.instance_id().clone(), id);
        AttachConnection::connect(&instance, &id, Duration::from_secs(3)).unwrap()
    })
}

fn pump_until<T>(ipc: &mut AppIpc, app: &mut App, mut ready: impl FnMut(&App) -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        ipc.dispatch_pending(app);
        ipc.publish_terminal_frames(app);
        if let Some(result) = ready(app) {
            return result;
        }
        assert!(Instant::now() < deadline, "attach test timed out");
        thread::sleep(Duration::from_millis(2));
    }
}

fn set_size(
    ipc: &mut AppIpc,
    app: &mut App,
    client: &mut AttachConnection,
    id: ShellId,
    cols: u16,
    rows: u16,
) {
    client.send(AttachMessage::Resize { cols, rows }).unwrap();
    pump_until(ipc, app, |app| {
        (app.ws.shells[&id].dimensions() == (cols, rows)).then_some(())
    });
    assert_eq!(app.ws.shells[&id].master_dimensions(), (cols, rows));
}

fn wait_for_screen(
    ipc: &mut AppIpc,
    app: &mut App,
    client: &AttachConnection,
    size: (u16, u16),
) -> AttachScreen {
    pump_until(ipc, app, |_| {
        let update = client.take_update();
        assert!(update.end.is_none(), "{:?}", update.end);
        update
            .screen
            .filter(|screen| (screen.cols, screen.rows) == size)
    })
}

#[test]
fn attach_resizes_pty_and_both_clients_and_plain_frames_observe_latest_size() {
    let (_base, root) = runtime_root("attach-resize");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 80, 24);
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let (frame_stream, instance, _) = open_screen_stream(&mut ipc, &mut app, id);
    assert_eq!(read_screen_message(&frame_stream, &instance)["cols"], 80);

    let mut first = open_attach(&mut ipc, &mut app, id);
    let mut second = open_attach(&mut ipc, &mut app, id);
    for (client, size) in [(&mut first, (72, 19)), (&mut second, (50, 12))] {
        set_size(&mut ipc, &mut app, client, id, size.0, size.1);
        // Consume off this client only after both resizes below, to exercise
        // the single latest-screen slot on each connection.
    }
    for client in [&first, &second] {
        let screen = wait_for_screen(&mut ipc, &mut app, client, (50, 12));
        assert_eq!(screen.lines.len(), 12);
        assert!(screen.lines.iter().all(|line| line.len() == 50));
    }
    loop {
        let frame = read_screen_message(&frame_stream, &instance);
        assert_eq!(frame["type"], "frame");
        if frame["cols"] == 50 {
            assert_eq!(frame["rows"], 12);
            break;
        }
    }
    app.ws.shells.get_mut(&id).unwrap().resize_for_view(62, 16);
    assert_eq!(app.ws.shells[&id].dimensions(), (50, 12));

    for client in [&mut first, &mut second] {
        client.send(AttachMessage::Detach).unwrap();
        assert!(client.wait_for_end(Duration::from_secs(2)).end.is_some());
    }
    wait_for_subscriber_count(
        &mut ipc,
        &mut app,
        1,
        "only the plain frames client remains",
    );
    app.ws.shells.get_mut(&id).unwrap().resize_for_view(62, 16);
    assert_eq!(app.ws.shells[&id].dimensions(), (50, 12));
    assert_eq!(app.list_terminals()[0].status, TerminalStatus::Running);
}

#[test]
fn attach_input_is_recorded_in_order_using_server_modes() {
    let (_base, root) = runtime_root("attach-input");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd.exe", &["/d", "/c", "echo READY & findstr /r /c:.*"])
    } else {
        ("/bin/sh", &["-c", "echo READY; cat"])
    };
    let mut command = portable_pty::CommandBuilder::new(program);
    command.args(args);
    let recording_root = crate::temp::TestDir::new("attach-input-recordings");
    let tab = PtyTab::spawn_command_with_recording(
        80,
        24,
        Path::new(program),
        command,
        Some(recording_root.path().to_owned()),
        RecorderOptions::default(),
    )
    .unwrap();
    let path = tab.recording_path().unwrap();
    let id = app.insert_shell(tab, pane);
    let mut ipc = AppIpc::start_in(&root).unwrap();
    pump_capture_until(&mut ipc, &mut app, id, "READY", "terminal startup");
    let mut client = open_attach(&mut ipc, &mut app, id);
    let up = || AttachMessage::Key {
        event: KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
    };
    let paste = |text: &str| AttachMessage::Paste {
        text: text.to_owned(),
    };
    let wheel = |column| AttachMessage::Mouse {
        event: MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column,
            row: 2,
            modifiers: KeyModifiers::NONE,
        },
    };

    // Exercise the emulator's modes directly. In default console mode
    // ConPTY can suppress a child's mode-setting sequences.
    app.ws
        .shells
        .get_mut(&id)
        .unwrap()
        .feed(b"\x1b[?1l\x1b[?2004l\x1b[?1000l");
    for event in [up(), paste("plain"), wheel(5)] {
        client.send(event).unwrap();
    }
    set_size(&mut ipc, &mut app, &mut client, id, 81, 24);
    app.ws
        .shells
        .get_mut(&id)
        .unwrap()
        .feed(b"\x1b[?1h\x1b[?2004h\x1b[?1000h\x1b[?1006h");
    for event in [up(), paste("bracketed"), wheel(5), wheel(81)] {
        client.send(event).unwrap();
    }
    set_size(&mut ipc, &mut app, &mut client, id, 82, 24);
    assert!(app.ws.shells[&id].wait_for_input_idle(Duration::from_secs(3)));
    client.send(AttachMessage::Detach).unwrap();
    assert!(client.wait_for_end(Duration::from_secs(2)).end.is_some());
    assert_eq!(app.list_terminals()[0].status, TerminalStatus::Running);
    ipc.shutdown_with_app(&mut app);

    let records = read_records(&path);
    assert_eq!(
        input_bytes(&records, "attach"),
        b"\x1b[Aplain\x1bOA\x1b[200~bracketed\x1b[201~\x1b[<64;6;3M",
    );
    for origin in ["key", "mouse", "paste", "external"] {
        assert!(input_bytes(&records, origin).is_empty(), "{origin}");
    }
}

#[test]
fn attach_reads_input_during_a_blocked_frame_write() {
    let (_base, root) = runtime_root("attach-duplex");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 240, 60);
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let subscription = drive_client(
        &mut ipc,
        &mut app,
        "connect stalled attach",
        move |instance| {
            let id = QualifiedTerminalId::new(instance.instance_id().clone(), id);
            subscribe_attach(&instance, &id, Duration::from_secs(3)).unwrap()
        },
    );
    let (stream, _, _) = subscription.into_parts();
    // Wait until the large initial frame has started writing, then leave
    // its body unread while sending a resize followed by detach.
    let mut byte = [0];
    assert_eq!(
        stream
            .read(&mut byte, Instant::now() + Duration::from_secs(2))
            .unwrap(),
        1
    );
    write_attach_message(
        stream.as_ref(),
        AttachMessage::Resize { cols: 51, rows: 13 },
    )
    .unwrap();
    write_attach_message(stream.as_ref(), AttachMessage::Detach).unwrap();
    pump_until(&mut ipc, &mut app, |app| {
        (app.ws.shells[&id].dimensions() == (51, 13)).then_some(())
    });
    wait_for_subscriber_count(
        &mut ipc,
        &mut app,
        0,
        "detach while frame writer is blocked",
    );
    assert_eq!(app.list_terminals()[0].status, TerminalStatus::Running);
}

#[test]
fn attach_terminal_exit_keeps_final_frame_and_reports_effective_status() {
    let (_base, root) = runtime_root("attach-exit");
    let config = config_for(&root);
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = if cfg!(windows) {
        spawn_terminal(&mut app, pane, 80, 24, "cmd.exe", &["/d", "/q"])
    } else {
        spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &[])
    };
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let client = open_attach(&mut ipc, &mut app, id);
    wait_for_screen(&mut ipc, &mut app, &client, (80, 24));
    let target = format!("{}:{id}", ipc.instance_id());
    let command = if cfg!(windows) {
        "echo ATTACH_FINAL & exit 7"
    } else {
        "printf 'ATTACH_%s' FINAL; kill -KILL $$"
    };
    let (code, _, err) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", &target, command],
    );
    assert_eq!(code, 0, "{err}");
    let update = drive_client(&mut ipc, &mut app, "attach final frame", move |_| {
        client.wait_for_end(Duration::from_secs(4))
    });
    let screen = update.screen.expect("final frame preceding end");
    assert!(screen.lines.iter().any(|line| {
        line.iter()
            .map(|cell| cell.text.as_str())
            .collect::<String>()
            .contains("ATTACH_FINAL")
    }));
    assert!(matches!(update.end, Some(AttachEnd::Exited { .. })));
    let mut err = Vec::new();
    assert_eq!(
        report_attach_outcome(Ok(update.end), ipc.instance_id(), &mut err),
        0
    );
    let err = String::from_utf8(err).unwrap();
    if cfg!(windows) {
        assert_eq!(err, "gevh: terminal exited with code 7\n");
    } else {
        assert_eq!(
            err,
            "gevh: terminal exited with code 137 (signal SIGKILL (9))\n"
        );
    }
}

#[test]
fn attach_reports_graceful_stop_and_silent_death() {
    for graceful in [true, false] {
        let (_base, root) = runtime_root("attach-server-close");
        let mut app = App::new();
        let pane = app.win.layout.focus();
        let id = spawn_idle_terminal(&mut app, pane, 40, 10);
        let mut ipc = AppIpc::start_in(&root).unwrap();
        let client = open_attach(&mut ipc, &mut app, id);
        wait_for_screen(&mut ipc, &mut app, &client, (40, 10));
        if graceful {
            ipc.shutdown_with_app(&mut app);
        } else {
            ipc.shutdown();
        }
        let end = client.wait_for_end(Duration::from_secs(3)).end.unwrap();
        let mut err = Vec::new();
        let code = report_attach_outcome(Ok(Some(end)), ipc.instance_id(), &mut err);
        let err = String::from_utf8(err).unwrap();
        if graceful {
            assert_eq!(code, 0);
            assert!(err.contains("server stopping"), "{err}");
        } else {
            assert_eq!(code, EXIT_UNAVAILABLE, "{err}");
            assert!(err.contains("closed unexpectedly"), "{err}");
        }
    }
}

#[test]
fn attach_selection_errors_match_frames_and_spawn_nothing() {
    let (_base, root) = runtime_root("attach-cli-selection");
    let config = config_for(&root);
    let (code, out, err) = drive_cli(
        &mut [],
        &config,
        &["attach", "missing", "--instance", "deadbeef"],
    );
    assert_eq!(code, EXIT_NO_INSTANCES, "{err}");
    assert!(out.is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

    let mut app = App::new();
    let mut other = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let mut other_ipc = AppIpc::start_in(&root).unwrap();
    let id = ipc.instance_id().to_string();
    let other_id = other_ipc.instance_id().to_string();
    let mut targets = [(&mut ipc, &mut app), (&mut other_ipc, &mut other)];
    let (code, out, err) = drive_cli(&mut targets, &config, &["attach", "missing"]);
    assert_eq!(code, EXIT_USAGE);
    assert!(out.is_empty());
    assert!(
        err.contains("ambiguous") && err.contains(&id) && err.contains(&other_id),
        "{err}"
    );
    let (code, out, err) = drive_cli(
        &mut targets,
        &config,
        &["attach", "missing", "--instance", &id[..8]],
    );
    assert_eq!(code, EXIT_STALE, "{err}");
    assert!(out.is_empty());
    assert!(
        err.contains("terminal name `missing` does not exist"),
        "{err}"
    );
}

#[test]
fn attach_oversized_paste_reports_error_without_sending_partial_input() {
    let (_base, root) = runtime_root("attach-paste-bound");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 80, 24);
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let mut client = open_attach(&mut ipc, &mut app, id);
    let text = "a".repeat(crate::host_input::MAX_PASTE_BYTES + 1);
    let error = client.send(AttachMessage::Paste { text }).unwrap_err();
    assert!(matches!(error, ClientError::Protocol(error) if error.code == WireErrorCode::TooLarge));
    set_size(&mut ipc, &mut app, &mut client, id, 81, 24);
    assert!(app.ws.shells[&id].wait_for_input_idle(Duration::from_secs(1)));
}
