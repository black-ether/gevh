//! Focused App dispatcher and terminal CLI integration tests.

use super::*;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use crate::ipc::{
    discover_instances_in, parse_terminal_command, read_event_stream, read_frame_stream,
    request_capture, request_list, run_terminal_cli_with, stalled_probe_artifact, subscribe_events,
    subscribe_frames, AppIpc, CliConfig, DiscoveredInstance, EventStreamRead, InstanceId,
    LocalStream, QualifiedTerminalId, TerminalCommand, TerminalSelector, WireErrorCode,
    APP_IPC_POLL_INTERVAL, EXIT_INPUT_REJECTED, EXIT_NO_INSTANCES, EXIT_NO_TERMINALS,
    EXIT_RECORDING_DISABLED, EXIT_RECORDING_FAILED, EXIT_RECORDING_MISSING, EXIT_REQUEST,
    EXIT_STALE, EXIT_TIMEOUT, EXIT_UNAVAILABLE, EXIT_USAGE, MAX_DISPATCH_PER_ITERATION,
    MAX_SUBSCRIBERS,
};
use crate::pty::{PtyTab, RecorderOptions};

mod attach;

#[cfg(unix)]
struct ShortTestBase {
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for ShortTestBase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
fn short_test_dir(_label: &str) -> (ShortTestBase, PathBuf) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(format!("/tmp/gevh-q63-t-{}-{unique}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    (ShortTestBase { path: path.clone() }, path)
}

#[cfg(not(unix))]
fn short_test_dir(label: &str) -> (crate::temp::TestDir, PathBuf) {
    let base = crate::temp::TestDir::new(label);
    let path = base.path().to_path_buf();
    (base, path)
}

fn runtime_root(label: &str) -> (impl Sized, PathBuf) {
    let (base, base_path) = short_test_dir(label);
    let root = base_path.join("runtime");
    #[cfg(windows)]
    crate::ipc::create_owned_directory_all(&root).unwrap();
    #[cfg(not(windows))]
    fs::create_dir_all(&root).unwrap();
    (base, root)
}

fn shell(id: u64) -> ShellId {
    ShellId::parse_decimal(&id.to_string()).expect("valid shell id")
}

fn spawn_terminal(
    app: &mut App,
    pane: crate::bsp::PaneId,
    cols: u16,
    rows: u16,
    shell: &str,
    args: &[&str],
) -> ShellId {
    let mut command = portable_pty::CommandBuilder::new(shell);
    command.args(args);
    let tab = PtyTab::spawn_command_with_recording(
        cols,
        rows,
        Path::new(shell),
        command,
        None,
        RecorderOptions::default(),
    )
    .unwrap();
    let id = app.insert_shell(tab, pane);
    app.set_kind_in(pane, pane::Kind::Shell(id));
    id
}

fn spawn_idle_terminal(app: &mut App, pane: crate::bsp::PaneId, cols: u16, rows: u16) -> ShellId {
    if cfg!(windows) {
        spawn_terminal(
            app,
            pane,
            cols,
            rows,
            "cmd.exe",
            &["/d", "/c", "ping -n 30 127.0.0.1 >nul"],
        )
    } else {
        spawn_terminal(app, pane, cols, rows, "/bin/sh", &["-c", "sleep 30"])
    }
}

fn spawn_exit_terminal(app: &mut App, pane: crate::bsp::PaneId, marker: &str) -> ShellId {
    if cfg!(windows) {
        spawn_terminal(
            app,
            pane,
            80,
            24,
            "cmd.exe",
            &["/d", "/c", &format!("echo {marker}")],
        )
    } else {
        spawn_terminal(
            app,
            pane,
            80,
            24,
            "/bin/sh",
            &["-c", &format!("printf {marker}")],
        )
    }
}

fn wait_for_capture(
    app: &mut App,
    id: ShellId,
    what: &str,
    mut ready: impl FnMut(&TerminalCapture) -> bool,
) -> TerminalCapture {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        let capture = app
            .capture_terminal(id)
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        if ready(&capture) {
            return capture;
        }
        assert!(
            Instant::now() < deadline,
            "{what}; last capture: {capture:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn drive_client<T: Send + 'static>(
    ipc: &mut AppIpc,
    app: &mut App,
    label: &str,
    f: impl FnOnce(DiscoveredInstance) -> T + Send + 'static,
) -> T {
    let instance = ipc.instance().expect("active ipc instance").clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let result = f(instance);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ipc.dispatch_pending(app);
        ipc.publish_terminal_frames(app);
        match rx.try_recv() {
            Ok(result) => {
                handle.join().unwrap();
                return result;
            }
            Err(TryRecvError::Disconnected) => {
                let _ = handle.join();
                panic!("{label}: client thread panicked");
            }
            Err(TryRecvError::Empty) => {}
        }
        assert!(Instant::now() < deadline, "{label}: watchdog expired");
        thread::sleep(Duration::from_millis(2));
    }
}

fn drive_cli(
    targets: &mut [(&mut AppIpc, &mut App)],
    config: &CliConfig,
    args: &[&str],
) -> (i32, String, String) {
    let argv: Vec<OsString> = args.iter().map(Into::into).collect();
    let config = config.clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = if argv.first().is_some_and(|arg| arg == "attach") {
            crate::ipc::run_attach_cli_with(&argv[1..], &config, &mut out, &mut err)
        } else {
            run_terminal_cli_with(&argv, &config, &mut out, &mut err)
        };
        let _ = tx.send((code, out, err));
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        for (ipc, app) in targets.iter_mut() {
            ipc.dispatch_pending(app);
            ipc.publish_terminal_frames(app);
        }
        match rx.try_recv() {
            Ok((code, out, err)) => {
                handle.join().unwrap();
                return (
                    code,
                    String::from_utf8(out).expect("utf8 stdout"),
                    String::from_utf8(err).expect("utf8 stderr"),
                );
            }
            Err(TryRecvError::Disconnected) => {
                let _ = handle.join();
                panic!("CLI thread panicked");
            }
            Err(TryRecvError::Empty) => {}
        }
        assert!(Instant::now() < deadline, "CLI watchdog expired");
        thread::sleep(Duration::from_millis(2));
    }
}

fn drive_cli_pumping(
    ipc: &mut AppIpc,
    app: &mut App,
    config: &CliConfig,
    args: &[&str],
) -> (i32, String, String) {
    let argv: Vec<OsString> = args.iter().map(Into::into).collect();
    let config = config.clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_terminal_cli_with(&argv, &config, &mut out, &mut err);
        let _ = tx.send((code, out, err));
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        ipc.dispatch_pending(app);
        app.pump_shells();
        match rx.try_recv() {
            Ok((code, out, err)) => {
                handle.join().unwrap();
                return (
                    code,
                    String::from_utf8(out).expect("utf8 stdout"),
                    String::from_utf8(err).expect("utf8 stderr"),
                );
            }
            Err(TryRecvError::Disconnected) => {
                let _ = handle.join();
                panic!("CLI thread panicked");
            }
            Err(TryRecvError::Empty) => {}
        }
        assert!(Instant::now() < deadline, "CLI pumping watchdog expired");
        thread::sleep(Duration::from_millis(2));
    }
}

fn spawn_cli(
    config: &CliConfig,
    args: &[&str],
) -> (
    thread::JoinHandle<()>,
    mpsc::Receiver<(i32, String, String)>,
) {
    let argv: Vec<OsString> = args.iter().map(Into::into).collect();
    let config = config.clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_terminal_cli_with(&argv, &config, &mut out, &mut err);
        let _ = tx.send((
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        ));
    });
    (handle, rx)
}

fn pump_capture_until(ipc: &mut AppIpc, app: &mut App, id: ShellId, needle: &str, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ipc.dispatch_pending(app);
        app.pump_shells();
        if app
            .capture_terminal(id)
            .map(|capture| capture.rows.iter().any(|row| row.text.contains(needle)))
            .unwrap_or(false)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{label}: terminal never showed {needle:?}: {:?}",
            app.capture_terminal(id)
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn config_for(root: &Path) -> CliConfig {
    CliConfig {
        runtime_root: Some(root.to_path_buf()),
        ..CliConfig::default()
    }
}

fn entry(terminals: &[crate::ipc::RemoteTerminal], id: ShellId) -> &crate::ipc::RemoteTerminal {
    terminals
        .iter()
        .find(|terminal| terminal.summary.id == id)
        .unwrap_or_else(|| panic!("terminal {id} missing from {terminals:?}"))
}

#[test]
fn app_ipc_dispatches_real_list_and_capture_across_terminal_kinds() {
    let (_base, root) = runtime_root("app-ipc-real");
    let mut app = App::new();
    let first_pane = app.win.layout.focus();
    let second_pane = app
        .split_focused_layout(crate::bsp::Dir::Horizontal, 0.6)
        .expect("split layout");
    let running = spawn_idle_terminal(&mut app, first_pane, 80, 24);
    app.rename_shell(running, Some("Build".into())).unwrap();
    let detached = spawn_idle_terminal(&mut app, first_pane, 72, 20);
    assert!(app.detach_terminal(first_pane, detached));
    let shared = {
        let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
        app.insert_shared_shell(tab)
    };
    let exited = spawn_exit_terminal(&mut app, second_pane, "EXITED_MARKER");
    let unavailable = app.insert_missing_shell(
        second_pane,
        PathBuf::from("missing-shell"),
        "could not start".into(),
    );
    app.ws
        .shells
        .get_mut(&running)
        .unwrap()
        .feed("héllo 世界 e\u{301}\r\nsecond\r\n".as_bytes());
    wait_for_capture(&mut app, exited, "exited retained", |cap| {
        cap.terminal.status == TerminalStatus::Exited
            && cap
                .rows
                .iter()
                .any(|row| row.text.contains("EXITED_MARKER"))
    });

    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let directory = ipc.instance().unwrap().directory().to_path_buf();
    let listed = drive_client(&mut ipc, &mut app, "list", |instance| {
        request_list(&instance, Duration::from_secs(2)).unwrap()
    });
    assert_eq!(listed.terminals.len(), 5, "{listed:?}");
    assert_eq!(entry(&listed.terminals, running).summary.title, "Build");
    assert_eq!(
        entry(&listed.terminals, running).summary.placement,
        TerminalPlacement::Attached { placements: 1 }
    );
    assert_eq!(
        entry(&listed.terminals, detached).summary.placement,
        TerminalPlacement::Detached
    );
    assert_eq!(
        entry(&listed.terminals, shared).summary.placement,
        TerminalPlacement::Attached { placements: 2 }
    );
    assert_eq!(
        entry(&listed.terminals, exited).summary.status,
        TerminalStatus::Exited
    );
    assert_eq!(
        entry(&listed.terminals, unavailable).summary.status,
        TerminalStatus::Unavailable
    );
    assert_eq!(
        entry(&listed.terminals, unavailable).summary.dimensions,
        None
    );

    for (id, expected_placement) in [
        (running, TerminalPlacement::Attached { placements: 1 }),
        (detached, TerminalPlacement::Detached),
        (shared, TerminalPlacement::Attached { placements: 2 }),
    ] {
        let target = QualifiedTerminalId::new(instance_id.clone(), id);
        let captured = drive_client(&mut ipc, &mut app, "capture", move |instance| {
            request_capture(&instance, &target, Duration::from_secs(2)).unwrap()
        });
        assert_eq!(captured.capture.terminal.placement, expected_placement);
        if id == running {
            assert!(captured
                .capture
                .rows
                .iter()
                .any(|row| row.text.contains("héllo 世界 e\u{301}")));
            assert!(captured.capture.rows.iter().any(|row| row.text == "second"));
        }
    }
    let exited_target = QualifiedTerminalId::new(instance_id.clone(), exited);
    let exited_capture = drive_client(&mut ipc, &mut app, "capture exited", move |instance| {
        request_capture(&instance, &exited_target, Duration::from_secs(2)).unwrap()
    });
    assert_eq!(
        exited_capture.capture.terminal.status,
        TerminalStatus::Exited
    );
    assert!(exited_capture
        .capture
        .rows
        .iter()
        .any(|row| row.text.contains("EXITED_MARKER")));

    let unavailable_target = QualifiedTerminalId::new(instance_id.clone(), unavailable);
    let unavailable_error =
        drive_client(&mut ipc, &mut app, "capture unavailable", move |instance| {
            request_capture(&instance, &unavailable_target, Duration::from_secs(2))
                .unwrap_err()
                .wire_error()
                .map(|error| error.code)
        });
    assert_eq!(unavailable_error, Some(WireErrorCode::UnavailableTerminal));

    let unknown_target = QualifiedTerminalId::new(instance_id.clone(), shell(999));
    let unknown_error = drive_client(&mut ipc, &mut app, "capture unknown", move |instance| {
        request_capture(&instance, &unknown_target, Duration::from_secs(2))
            .unwrap_err()
            .wire_error()
            .map(|error| error.code)
    });
    assert_eq!(unknown_error, Some(WireErrorCode::UnknownTerminal));

    ipc.shutdown();
    assert!(!directory.exists(), "shutdown removes runtime artifact");
    assert!(!ipc.is_active());
    ipc.shutdown();
}

#[test]
fn cli_plain_and_json_output_cover_qualified_ids_unicode_and_errors() {
    let (_base, root) = runtime_root("app-cli-output");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let running = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(running, Some("Unicode".into())).unwrap();
    let detached = spawn_idle_terminal(&mut app, pane, 60, 18);
    assert!(app.detach_terminal(pane, detached));
    let exited = spawn_exit_terminal(&mut app, pane, "CLI_EXIT_MARKER");
    let unavailable = app.insert_missing_shell(
        pane,
        PathBuf::from("missing-cli-shell"),
        "could not start".into(),
    );
    app.ws
        .shells
        .get_mut(&running)
        .unwrap()
        .feed("héllo 世界 e\u{301}\r\nsecond line\r\n".as_bytes());
    wait_for_capture(&mut app, exited, "exited ready", |cap| {
        cap.terminal.status == TerminalStatus::Exited
            && cap
                .rows
                .iter()
                .any(|row| row.text.contains("CLI_EXIT_MARKER"))
    });
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let config = config_for(&root);
    let running_id = format!("{instance_id}:{running}");
    let short_instance = &instance_id.as_str()[..8];
    let running_short = format!("{short_instance}:{running}");

    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list"]);
    assert_eq!(code, 0, "stderr: {stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{stdout}");
    let running_line = lines
        .iter()
        .find(|line| line.contains(&format!("\t{running_short}\t")))
        .expect("running line");
    assert!(
        running_line.starts_with("Unicode\t")
            && running_line.contains(&format!("\t{running_short}\trunning\t80x24\tattached(1)")),
        "{running_line}"
    );
    let detached_id = format!("{instance_id}:{detached}");
    let detached_short = format!("{short_instance}:{detached}");
    assert!(lines.iter().any(
        |line| line.contains(&format!("\t{detached_short}\t")) && line.ends_with("\tdetached")
    ));
    let exited_short = format!("{short_instance}:{exited}");
    assert!(lines
        .iter()
        .any(|line| line.contains(&format!("\t{exited_short}\t")) && line.contains("\texited\t")));
    let unavailable_id = format!("{instance_id}:{unavailable}");
    let unavailable_short = format!("{short_instance}:{unavailable}");
    assert!(lines.iter().any(|line| {
        line.starts_with("missing-cli-shell\t")
            && line.contains(&format!("\t{unavailable_short}\t"))
            && line.contains("\tunavailable\t-\t")
    }));

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["incomplete"], false);
    let terminals = json["terminals"].as_array().unwrap();
    assert_eq!(terminals.len(), 4);
    let running_json = terminals
        .iter()
        .find(|terminal| terminal["id"] == running_id)
        .expect("running json");
    assert_eq!(running_json["title"], "Unicode");
    assert_eq!(running_json["status"], "running");
    assert_eq!(running_json["dimensions"]["columns"], 80);
    assert_eq!(running_json["dimensions"]["rows"], 24);
    assert_eq!(running_json["placement"]["kind"], "attached");
    assert_eq!(running_json["placement"]["placements"], 1);
    let detached_json = terminals
        .iter()
        .find(|terminal| terminal["id"] == detached_id)
        .expect("detached json");
    assert_eq!(detached_json["placement"]["kind"], "detached");
    let unavailable_json = terminals
        .iter()
        .find(|terminal| terminal["id"] == unavailable_id)
        .expect("unavailable json");
    assert_eq!(unavailable_json["status"], "unavailable");
    assert!(unavailable_json["dimensions"].is_null());
    let exited_id = format!("{instance_id}:{exited}");
    let exited_title = terminals
        .iter()
        .find(|terminal| terminal["id"] == exited_id)
        .expect("exited json")["title"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &exited_title],
    );
    assert_eq!(code, 0, "exited by name: {stderr}");
    assert!(stdout.contains("CLI_EXIT_MARKER"), "{stdout}");
    let unavailable_title = unavailable_json["title"].as_str().unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", unavailable_title],
    );
    assert_eq!(code, EXIT_UNAVAILABLE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("unavailable"), "{stderr}");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &running_id],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(
        !stdout.contains('\x1b'),
        "plain capture must not contain ANSI styling"
    );
    assert!(
        !stdout.starts_with('{'),
        "plain capture must not be a JSON wrapper"
    );
    let lines: Vec<_> = stdout.lines().collect();
    let first = lines
        .iter()
        .position(|line| line.contains("héllo 世界 e\u{301}"))
        .expect("unicode row");
    let second = lines
        .iter()
        .position(|line| *line == "second line")
        .expect("second row");
    assert_eq!(second, first + 1, "physical row order: {stdout:?}");
    assert_eq!(
        lines.len(),
        2,
        "plain capture removes outer blank rows but keeps content rows: {stdout:?}"
    );

    let (code, short_stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &running_short],
    );
    assert_eq!(code, 0, "abbreviated capture stderr: {stderr}");
    assert_eq!(
        short_stdout, stdout,
        "abbreviated capture matches full capture"
    );

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &running_id, "--json"],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let capture: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(capture["id"], running_id);
    assert_eq!(capture["instance_id"], instance_id.to_string());
    assert_eq!(capture["terminal"]["status"], "running");
    assert_eq!(capture["alternate"], false);
    let rows = capture["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 24);
    assert!(rows.iter().any(|row| row["text"]
        .as_str()
        .is_some_and(|text| text.contains("世界"))));
    assert!(capture["cursor"]["visible"].is_boolean());

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &unavailable_id],
    );
    assert_eq!(code, EXIT_UNAVAILABLE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("unavailable"), "{stderr}");

    let unknown_id = format!("{instance_id}:999");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &unknown_id],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("does not exist"), "{stderr}");

    let stale_id = format!("{}:{}", InstanceId::generate(), running);
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &stale_id],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("stale"), "{stderr}");

    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["capture", "0"]);
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("ambiguous"), "{stderr}");
}

#[test]
fn cli_routes_multiple_instances_by_qualified_identity_and_rejects_stale_ids() {
    let (_base, root) = runtime_root("app-cli-multi");
    let mut app_a = App::new();
    let pane_a = app_a.win.layout.focus();
    let term_a = spawn_idle_terminal(&mut app_a, pane_a, 80, 24);
    app_a
        .ws
        .shells
        .get_mut(&term_a)
        .unwrap()
        .feed(b"FIRST_INSTANCE_MARKER\r\n");
    let mut app_b = App::new();
    let pane_b = app_b.win.layout.focus();
    let term_b = spawn_idle_terminal(&mut app_b, pane_b, 80, 24);
    app_b
        .ws
        .shells
        .get_mut(&term_b)
        .unwrap()
        .feed(b"SECOND_INSTANCE_MARKER\r\n");
    let mut ipc_a = AppIpc::start_in(&root).unwrap();
    let mut ipc_b = AppIpc::start_in(&root).unwrap();
    let id_a = format!("{}:{term_a}", ipc_a.instance_id());
    let id_b = format!("{}:{term_b}", ipc_b.instance_id());
    assert_ne!(ipc_a.instance_id(), ipc_b.instance_id());
    let config = config_for(&root);

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["list", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let terminals = json["terminals"].as_array().unwrap();
    assert_eq!(terminals.len(), 2, "{json}");
    assert!(terminals.iter().any(|t| t["id"] == id_a));
    assert!(terminals.iter().any(|t| t["id"] == id_b));

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &id_a],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("FIRST_INSTANCE_MARKER"));
    assert!(!stdout.contains("SECOND_INSTANCE_MARKER"));
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &id_b],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("SECOND_INSTANCE_MARKER"));
    assert!(!stdout.contains("FIRST_INSTANCE_MARKER"));

    let short_a = format!("{}:{term_a}", &ipc_a.instance_id().as_str()[..8]);
    let short_b = format!("{}:{term_b}", &ipc_b.instance_id().as_str()[..8]);
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &short_a],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("FIRST_INSTANCE_MARKER"));
    assert!(!stdout.contains("SECOND_INSTANCE_MARKER"));
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &short_b],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("SECOND_INSTANCE_MARKER"));
    assert!(!stdout.contains("FIRST_INSTANCE_MARKER"));

    ipc_a.shutdown();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &id_a],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("stale"), "{stderr}");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &short_a],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("stale"), "{stderr}");
}

#[test]
fn cli_partial_discovery_and_inventory_deadlines_are_bounded_and_explicit() {
    let (_base, root) = runtime_root("app-cli-partial");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let terminal = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.ws
        .shells
        .get_mut(&terminal)
        .unwrap()
        .feed(b"HEALTHY_DURING_PARTIAL\r\n");
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let healthy_id = format!("{}:{terminal}", ipc.instance_id());
    let stalled = stalled_probe_artifact(&root, "zzzz-stalled");
    let mut config = config_for(&root);
    config.discovery_timeout = Duration::from_millis(180);

    let start = Instant::now();
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list"]);
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    let healthy_short = format!("{}:{terminal}", &ipc.instance_id().as_str()[..8]);
    assert!(stdout.contains(&healthy_short), "{stdout}");
    assert!(stderr.contains("discovery incomplete"), "{stderr}");
    assert!(stderr.contains("deadline"), "{stderr}");
    assert!(start.elapsed() < Duration::from_secs(2));

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["incomplete"], true);
    assert_eq!(json["discovery_incomplete"]["reason"], "deadline");
    assert_eq!(json["discovery_incomplete"]["unchecked"], 1);
    assert_eq!(json["terminals"].as_array().unwrap().len(), 1);
    assert_eq!(json["terminals"][0]["id"], healthy_id);
    assert!(stderr.contains("discovery incomplete"), "{stderr}");

    // Name resolution follows the same safety boundary: a bare name or short
    // instance prefix cannot establish uniqueness while discovery is
    // incomplete, while an exact full instance id plus name can.
    let terminal_name = app.terminal_title(terminal).unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &terminal_name],
    );
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("incomplete"), "{stderr}");
    assert!(stderr.contains("cannot be resolved safely"), "{stderr}");
    let short_qualified_name = format!("{}:{terminal_name}", &ipc.instance_id().as_str()[..8]);
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &short_qualified_name],
    );
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("cannot be resolved safely"), "{stderr}");
    let full_qualified_name = format!("{}:{terminal_name}", ipc.instance_id());
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &full_qualified_name],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("HEALTHY_DURING_PARTIAL"), "{stdout}");

    // A short prefix cannot be resolved safely while discovery is incomplete,
    // even when it matches the healthy instance; the full canonical id can.
    let short_capture = format!("{}:{terminal}", &ipc.instance_id().as_str()[..8]);
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &short_capture],
    );
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("incomplete"), "{stderr}");
    assert!(stderr.contains("cannot be resolved safely"), "{stderr}");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &healthy_id],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("HEALTHY_DURING_PARTIAL"), "{stdout}");

    drop(stalled);
    drop(ipc);
    drop(app);

    let (_base, root) = runtime_root("app-cli-inventory-deadline");
    let mut healthy_app = App::new();
    let pane = healthy_app.win.layout.focus();
    let term = spawn_idle_terminal(&mut healthy_app, pane, 80, 24);
    healthy_app
        .ws
        .shells
        .get_mut(&term)
        .unwrap()
        .feed(b"HEALTHY_INVENTORY_MARKER\r\n");
    let mut healthy_ipc = AppIpc::start_in(&root).unwrap();
    let healthy_terminal = format!("{}:{term}", healthy_ipc.instance_id());
    let mut stalled_ipcs = Vec::new();
    let mut stalled_apps = Vec::new();
    for _ in 0..3 {
        stalled_ipcs.push(AppIpc::start_in(&root).unwrap());
        stalled_apps.push(App::new());
    }
    let mut config = config_for(&root);
    config.discovery_timeout = Duration::from_millis(500);
    config.inventory_instance_timeout = Duration::from_millis(120);
    config.inventory_aggregate_timeout = Duration::from_millis(300);

    let start = Instant::now();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut healthy_ipc, &mut healthy_app)],
        &config,
        &["list", "--json"],
    );
    let elapsed = start.elapsed();
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(
        elapsed >= Duration::from_millis(200) && elapsed < Duration::from_millis(900),
        "aggregate inventory deadline was not bounded: {elapsed:?}"
    );
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["incomplete"], true);
    assert_eq!(json["terminals"].as_array().unwrap().len(), 1, "{json}");
    assert_eq!(json["terminals"][0]["id"], healthy_terminal);
    let failures = json["failed_instances"].as_array().unwrap();
    assert_eq!(failures.len(), 3, "{json}");
    assert!(failures.iter().all(|failure| failure["kind"] == "timeout"));
    assert!(stderr.contains("timeout"), "{stderr}");
    let healthy_name = healthy_app.terminal_title(term).unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut healthy_ipc, &mut healthy_app)],
        &config,
        &["capture", &healthy_name],
    );
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("cannot be resolved safely"), "{stderr}");
    assert!(stderr.contains("inventory is incomplete"), "{stderr}");
    drop(stalled_ipcs);
    drop(stalled_apps);
    drop(healthy_ipc);
    drop(healthy_app);
}

#[test]
fn cli_capture_resolves_names_and_all_selector_forms_without_protocol_changes() {
    let (_base, root) = runtime_root("app-cli-names");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let alpha = spawn_idle_terminal(&mut app, pane, 80, 24);
    let beta = spawn_idle_terminal(&mut app, pane, 80, 24);
    let alpha_default = app.terminal_title(alpha).unwrap();
    let beta_default = app.terminal_title(beta).unwrap();
    assert_ne!(alpha_default, beta_default);
    assert_eq!(beta_default, format!("{alpha_default}-2"));
    app.rename_shell(alpha, Some("Alpha".into())).unwrap();
    app.rename_shell(beta, Some("Beta Shell".into())).unwrap();
    assert!(app.rename_shell(beta, Some("Alpha".into())).is_err());
    assert_eq!(app.terminal_title(beta).as_deref(), Some("Beta Shell"));
    app.ws
        .shells
        .get_mut(&alpha)
        .unwrap()
        .feed(b"ALPHA_NAME_MARKER\r\n");
    app.ws
        .shells
        .get_mut(&beta)
        .unwrap()
        .feed(b"BETA_NAME_MARKER\r\n");

    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let instance_text = instance_id.to_string();
    let short = &instance_id.as_str()[..8];
    let alpha_id = format!("{instance_id}:{alpha}");
    let beta_id = format!("{instance_id}:{beta}");
    let config = config_for(&root);

    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list"]);
    assert_eq!(code, 0, "{stderr}");
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    let alpha_line = lines
        .iter()
        .find(|line| line.starts_with("Alpha\t"))
        .unwrap_or_else(|| panic!("missing Alpha row: {stdout}"));
    assert!(
        alpha_line.contains(&format!("\t{short}:{alpha}\trunning\t80x24\tattached(1)")),
        "{alpha_line}"
    );
    let beta_line = lines
        .iter()
        .find(|line| line.starts_with("Beta Shell\t"))
        .unwrap_or_else(|| panic!("missing Beta row: {stdout}"));
    assert!(
        beta_line.contains(&format!("\t{short}:{beta}\trunning\t80x24\tattached(1)")),
        "{beta_line}"
    );

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let listed = json["terminals"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    let alpha_json = listed
        .iter()
        .find(|terminal| terminal["id"] == alpha_id)
        .expect("canonical alpha id in JSON");
    assert_eq!(alpha_json["title"], "Alpha");
    assert!(listed
        .iter()
        .any(|terminal| terminal["id"] == beta_id && terminal["title"] == "Beta Shell"));

    for (selector, expected, unexpected) in [
        ("Alpha", "ALPHA_NAME_MARKER", "BETA_NAME_MARKER"),
        ("Beta Shell", "BETA_NAME_MARKER", "ALPHA_NAME_MARKER"),
    ] {
        let (code, stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["capture", selector]);
        assert_eq!(code, 0, "{selector}: {stderr}");
        assert!(stdout.contains(expected), "{selector}: {stdout}");
        assert!(!stdout.contains(unexpected), "{selector}: {stdout}");
    }

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", "Alpha", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let capture: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(capture["id"], alpha_id);
    assert_eq!(capture["instance_id"], instance_text);
    assert_eq!(capture["terminal"]["title"], "Alpha");

    for selector in [
        format!("{short}:Alpha"),
        format!("{instance_text}:Alpha"),
        alpha_id.clone(),
        format!("{short}:{alpha}"),
    ] {
        let (code, stdout, stderr) = drive_cli(
            &mut [(&mut ipc, &mut app)],
            &config,
            &["capture", &selector],
        );
        assert_eq!(code, 0, "{selector}: {stderr}");
        assert!(stdout.contains("ALPHA_NAME_MARKER"), "{selector}: {stdout}");
        assert!(!stdout.contains("BETA_NAME_MARKER"), "{selector}: {stdout}");
    }
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", &format!("{instance_text}:Beta Shell")],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("BETA_NAME_MARKER"), "{stdout}");
    assert!(!stdout.contains("ALPHA_NAME_MARKER"), "{stdout}");

    for selector in ["No Such Terminal", &format!("{short}:Missing")] {
        let (code, stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["capture", selector]);
        assert_eq!(code, EXIT_STALE, "{selector}: {stderr}");
        assert!(stdout.is_empty(), "{selector}: {stdout}");
        assert!(stderr.contains("does not exist"), "{selector}: {stderr}");
    }
}

#[test]
fn cli_name_capture_rejects_ambiguous_names_and_uses_instance_qualification() {
    let (_base, root) = runtime_root("app-cli-name-ambiguous");
    let mut app_a = App::new();
    let pane_a = app_a.win.layout.focus();
    let term_a = spawn_idle_terminal(&mut app_a, pane_a, 80, 24);
    app_a
        .ws
        .shells
        .get_mut(&term_a)
        .unwrap()
        .feed(b"AMBIGUOUS_FIRST_MARKER\r\n");
    let mut app_b = App::new();
    let pane_b = app_b.win.layout.focus();
    let term_b = spawn_idle_terminal(&mut app_b, pane_b, 80, 24);
    app_b
        .ws
        .shells
        .get_mut(&term_b)
        .unwrap()
        .feed(b"AMBIGUOUS_SECOND_MARKER\r\n");
    let shared_name = app_a.terminal_title(term_a).unwrap();
    assert_eq!(
        app_b.terminal_title(term_b).as_deref(),
        Some(shared_name.as_str())
    );
    let mut ipc_a = AppIpc::start_in(&root).unwrap();
    let mut ipc_b = AppIpc::start_in(&root).unwrap();
    let short_a = ipc_a.instance_id().as_str()[..8].to_owned();
    let full_a = ipc_a.instance_id().to_string();
    let full_b = ipc_b.instance_id().to_string();
    let config = config_for(&root);

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["capture", &shared_name],
    );
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("ambiguous"), "{stderr}");
    assert!(stderr.contains("use <instance_prefix>:<name>"), "{stderr}");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["send", &shared_name, "not-delivered"],
    );
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("ambiguous"), "{stderr}");

    for (selector, expected, unexpected) in [
        (
            format!("{short_a}:{shared_name}"),
            "AMBIGUOUS_FIRST_MARKER",
            "AMBIGUOUS_SECOND_MARKER",
        ),
        (
            format!("{full_b}:{shared_name}"),
            "AMBIGUOUS_SECOND_MARKER",
            "AMBIGUOUS_FIRST_MARKER",
        ),
    ] {
        let (code, stdout, stderr) = drive_cli(
            &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
            &config,
            &["capture", &selector],
        );
        assert_eq!(code, 0, "{selector}: {stderr}");
        assert!(stdout.contains(expected), "{selector}: {stdout}");
        assert!(!stdout.contains(unexpected), "{selector}: {stdout}");
    }

    // A unique name resolves without qualification.
    app_b
        .rename_shell(term_b, Some("Unique Second".into()))
        .unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["capture", "Unique Second"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("AMBIGUOUS_SECOND_MARKER"), "{stdout}");
    assert!(!stdout.contains("AMBIGUOUS_FIRST_MARKER"), "{stdout}");

    // The full canonical IDs remain valid capture selectors.
    let full_id_a = format!("{full_a}:{term_a}");
    let full_id_b = format!("{full_b}:{term_b}");
    for (selector, expected) in [
        (&full_id_a, "AMBIGUOUS_FIRST_MARKER"),
        (&full_id_b, "AMBIGUOUS_SECOND_MARKER"),
    ] {
        let (code, stdout, stderr) = drive_cli(
            &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
            &config,
            &["capture", selector],
        );
        assert_eq!(code, 0, "{selector}: {stderr}");
        assert!(stdout.contains(expected), "{selector}: {stdout}");
    }
}

#[test]
fn app_ipc_skips_cancelled_requests_and_bounds_saturation_work() {
    let (_base, root) = runtime_root("app-ipc-cancel");
    let mut app = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();

    let cancelled = {
        let instance = instance.clone();
        let handle = thread::spawn(move || request_list(&instance, Duration::from_millis(60)));
        let result = handle.join().unwrap();
        assert!(result.is_err(), "short client deadline must fail");
        result
    };
    assert!(cancelled.is_err());
    thread::sleep(Duration::from_millis(80));
    let report = ipc.dispatch_pending(&mut app);
    assert_eq!(report.handled, 0, "cancelled request must be skipped");

    let listed = drive_client(&mut ipc, &mut app, "post-cancel", |instance| {
        request_list(&instance, Duration::from_secs(2)).unwrap()
    });
    assert!(listed.terminals.is_empty());

    let mut handles = Vec::new();
    for _ in 0..MAX_DISPATCH_PER_ITERATION {
        let instance = instance.clone();
        handles.push(thread::spawn(move || {
            request_list(&instance, Duration::from_secs(2)).unwrap()
        }));
    }
    // Let all bounded-connection workers queue their request before one batch.
    let deadline = Instant::now() + Duration::from_secs(2);
    thread::sleep(Duration::from_millis(180));
    let report = ipc.dispatch_pending(&mut app);
    assert_eq!(report.handled, MAX_DISPATCH_PER_ITERATION, "{report:?}");
    assert!(report.saturated);
    let mut completed = report.handled;
    while completed < handles.len() {
        let report = ipc.dispatch_pending(&mut app);
        completed += report.handled;
        assert!(
            Instant::now() < deadline,
            "saturated requests did not complete"
        );
        thread::sleep(Duration::from_millis(2));
    }
    for handle in handles {
        assert!(handle.join().unwrap().terminals.is_empty());
    }
    ipc.shutdown();
}

#[test]
fn app_ipc_idle_responsiveness_startup_failure_and_shutdown() {
    let (_base, root) = runtime_root("app-ipc-idle");
    let mut app = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let result = request_list(&instance, Duration::from_secs(2));
        let _ = tx.send(result);
    });
    let poll = app
        .next_wakeup()
        .map_or(ipc.poll_interval(), |wake| wake.min(ipc.poll_interval()));
    assert_eq!(poll, APP_IPC_POLL_INTERVAL.min(poll));
    let start = Instant::now();
    let mut iterations = 0usize;
    loop {
        ipc.dispatch_pending(&mut app);
        if let Ok(result) = rx.try_recv() {
            assert!(result.is_ok());
            break;
        }
        iterations += 1;
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "idle request stalled"
        );
        thread::sleep(poll);
    }
    let elapsed = start.elapsed();
    handle.join().unwrap();
    assert!(
        elapsed < Duration::from_millis(250),
        "idle latency {elapsed:?}"
    );
    assert!(iterations < 64, "idle loop spun {iterations} times");
    assert!(APP_IPC_POLL_INTERVAL <= Duration::from_millis(50));
    ipc.shutdown();
    assert!(!root.join(ipc.instance_id().to_string()).exists());

    let (_base, base) = short_test_dir("app-ipc-startup-failure");
    let blocker = base.join("not-a-directory");
    fs::write(&blocker, b"blocker").unwrap();
    assert!(AppIpc::start_in(&blocker).is_err());
    let mut still_usable = App::new();
    let _ = still_usable.tick();
    assert!(!still_usable.quit, "IPC startup failure must not exit app");

    let (_base, root) = runtime_root("app-ipc-shutdown");
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let directory = ipc.instance().unwrap().directory().to_path_buf();
    assert!(directory.exists());
    ipc.shutdown();
    assert!(!directory.exists());
    assert!(!ipc.is_active());
    ipc.shutdown();
    drop(ipc);
    let outcome = discover_instances_in(&root, Duration::from_millis(200)).unwrap();
    assert!(outcome.live.is_empty(), "{outcome:?}");
    assert!(outcome.incomplete.is_none(), "{outcome:?}");
}

#[test]
fn cli_argument_parsing_is_strict_and_qualification_is_required() {
    let args = |parts: &[&str]| parts.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        parse_terminal_command(&args(&["list"])).unwrap(),
        TerminalCommand::List { json: false }
    );
    assert_eq!(
        parse_terminal_command(&args(&["list", "--json"])).unwrap(),
        TerminalCommand::List { json: true }
    );
    let id = "0123456789abcdef0123456789abcdef:7";
    assert_eq!(
        parse_terminal_command(&args(&["capture", id])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse(id).unwrap(),
            wait: None,
            json: false
        }
    );
    assert_eq!(
        parse_terminal_command(&args(&["capture", "--json", id])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse(id).unwrap(),
            wait: None,
            json: true
        }
    );
    let short = "01234567:7";
    assert_eq!(
        parse_terminal_command(&args(&["capture", short])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse(short).unwrap(),
            wait: None,
            json: false
        }
    );
    assert_eq!(
        parse_terminal_command(&args(&["capture", "Build shell"])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse("Build shell").unwrap(),
            wait: None,
            json: false
        }
    );
    let qualified_name = "01234567:bash-2";
    assert_eq!(
        parse_terminal_command(&args(&["capture", qualified_name])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse(qualified_name).unwrap(),
            wait: None,
            json: false
        }
    );
    assert_eq!(
        parse_terminal_command(&args(&["--help"])).unwrap(),
        TerminalCommand::Help
    );
    assert_eq!(
        parse_terminal_command(&args(&["capture", id, "--wait", "0.25"])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse(id).unwrap(),
            wait: Some(Duration::from_millis(250)),
            json: false
        }
    );
    assert_eq!(
        parse_terminal_command(&args(&["capture", id, "--wait=0"])).unwrap(),
        TerminalCommand::Capture {
            terminal: TerminalSelector::parse(id).unwrap(),
            wait: Some(Duration::ZERO),
            json: false
        }
    );
    assert_eq!(
        parse_terminal_command(&args(&["run", "Build shell", "echo hi", "--wait", "1.5"])).unwrap(),
        TerminalCommand::Run {
            terminal: TerminalSelector::parse("Build shell").unwrap(),
            text: "echo hi".into(),
            wait: Some(Duration::from_millis(1500)),
            json: false
        }
    );
    assert_eq!(
        parse_terminal_command(&args(&["send", "01234567:7", "text without enter"])).unwrap(),
        TerminalCommand::Send {
            terminal: TerminalSelector::parse("01234567:7").unwrap(),
            text: "text without enter".into(),
            json: false
        }
    );
    for (key, expected) in [
        ("Enter", TerminalKey::Enter),
        ("esc", TerminalKey::Escape),
        ("TAB", TerminalKey::Tab),
        ("Backspace", TerminalKey::Backspace),
        ("Delete", TerminalKey::Delete),
        ("Up", TerminalKey::Up),
        ("ArrowDown", TerminalKey::Down),
        ("left", TerminalKey::Left),
        ("Right", TerminalKey::Right),
        ("Ctrl+C", TerminalKey::CtrlC),
    ] {
        assert_eq!(
            parse_terminal_command(&args(&["key", id, key])).unwrap(),
            TerminalCommand::Key {
                terminal: TerminalSelector::parse(id).unwrap(),
                key: expected,
                json: false
            },
            "key {key}"
        );
    }
    for invalid in [
        vec![],
        vec!["other"],
        vec!["list", "--bad"],
        vec!["list", "--json", "--json"],
        vec!["capture"],
        vec!["capture", "0"],
        vec!["capture", "12345"],
        vec!["capture", id, "extra"],
        vec!["capture", id, "--bad"],
        vec!["capture", "0123456:7"],
        vec!["capture", "0123456:bash"],
        vec!["capture", "01234567:00"],
        vec!["capture", "0123456789ABCDEF0123456789abcdef:7"],
        vec!["capture", id, "--wait"],
        vec!["capture", id, "--wait", "-1"],
        vec!["capture", id, "--wait", "nan"],
        vec!["capture", id, "--wait", "inf"],
        vec!["capture", id, "--wait", "not-a-number"],
        vec!["capture", id, "--wait", "1e300"],
        vec!["run", id],
        vec!["run", id, "text", "extra"],
        vec!["run", id, "text", "--wait", "-0.5"],
        vec!["send", id, "text", "--wait", "1"],
        vec!["send", id, "--wait", "1", "text"],
        vec!["key", id, "ControlC"],
        vec!["key", id],
    ] {
        assert!(
            parse_terminal_command(&args(&invalid)).is_err(),
            "expected parse failure for {invalid:?}"
        );
    }
}

#[test]
fn cli_no_instances_and_no_terminals_are_distinct_failures() {
    let (_base, root) = runtime_root("app-cli-empty");
    let config = config_for(&root);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(&[OsString::from("list")], &config, &mut out, &mut err);
    assert_eq!(code, EXIT_NO_INSTANCES);
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    assert!(String::from_utf8_lossy(&err).contains("no running"));

    let mut app = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list"]);
    assert_eq!(code, EXIT_NO_TERMINALS, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("no terminals"), "{stderr}");
    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, EXIT_NO_TERMINALS, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(json["terminals"].as_array().unwrap().is_empty());
    assert_eq!(json["incomplete"], false);
    assert!(stderr.contains("no terminals"), "{stderr}");
    assert_eq!(EXIT_REQUEST, 9);
}

#[test]
fn concurrent_cli_capture_saturation_reports_accurate_failures_and_recovers() {
    use std::sync::{Arc, Barrier};

    let (_base, root) = runtime_root("app-cli-saturation");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let terminal = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(terminal, Some("Busy Probe".into()))
        .unwrap();
    app.ws
        .shells
        .get_mut(&terminal)
        .unwrap()
        .feed(b"SATURATION_MARKER\r\n");
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let full_id = format!("{}:{terminal}", ipc.instance_id());
    let config = config_for(&root);

    for clients in [4usize, 8, 40] {
        let barrier = Arc::new(Barrier::new(clients + 1));
        let (tx, rx) = mpsc::channel();
        let mut handles = Vec::with_capacity(clients);
        for index in 0..clients {
            let config = config.clone();
            let barrier = Arc::clone(&barrier);
            let tx = tx.clone();
            let selector = if index % 2 == 0 {
                full_id.clone()
            } else {
                "Busy Probe".to_owned()
            };
            handles.push(thread::spawn(move || {
                barrier.wait();
                let argv: Vec<OsString> = vec![OsString::from("capture"), OsString::from(selector)];
                let mut out = Vec::new();
                let mut err = Vec::new();
                let code = run_terminal_cli_with(&argv, &config, &mut out, &mut err);
                let _ = tx.send((
                    code,
                    String::from_utf8_lossy(&out).into_owned(),
                    String::from_utf8_lossy(&err).into_owned(),
                ));
            }));
        }
        drop(tx);
        barrier.wait();
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut results = Vec::with_capacity(clients);
        while results.len() < clients {
            ipc.dispatch_pending(&mut app);
            while let Ok(result) = rx.try_recv() {
                results.push(result);
            }
            assert!(
                Instant::now() < deadline,
                "clients={clients}: only {} of {clients} finished",
                results.len()
            );
            thread::sleep(Duration::from_millis(1));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let mut successes = 0usize;
        let mut busy_or_unavailable = 0usize;
        for (code, stdout, stderr) in results {
            if code == 0 {
                assert!(
                    stdout.contains("SATURATION_MARKER"),
                    "clients={clients}: missing capture marker: {stdout:?}"
                );
                successes += 1;
                continue;
            }
            busy_or_unavailable += 1;
            assert!(
                stdout.is_empty(),
                "clients={clients}: failure wrote to stdout: {stdout:?}"
            );
            assert!(
                matches!(code, EXIT_TIMEOUT | EXIT_REQUEST),
                "clients={clients}: inaccurate failure exit {code}: {stderr}"
            );
            let lower = stderr.to_ascii_lowercase();
            assert!(
                !lower.contains("stale")
                    && !lower.contains("does not exist")
                    && !lower.contains("unknown gevh instance"),
                "clients={clients}: failed transport inferred missing resource: {stderr}"
            );
            assert!(
                lower.contains("busy")
                    || lower.contains("timeout")
                    || lower.contains("deadline")
                    || lower.contains("unavailable")
                    || lower.contains("incomplete")
                    || lower.contains("connection_reset")
                    || lower.contains("connection reset")
                    || lower.contains("closed"),
                "clients={clients}: failure reason is not explicit: {stderr}"
            );
        }
        assert!(
            successes > 0,
            "clients={clients}: expected at least one request to succeed"
        );
        if clients == 4 {
            // Four clients are not four connections: each capture opens
            // sequential probe, inventory and capture connections, and a
            // server slot is released only when its worker drops the
            // connection, which can lag the client's next connect.
            // Transient demand can therefore exceed the cap of 4, and an
            // accurately classified busy/unavailable response (asserted
            // above) is legitimate. A majority must still succeed, so a
            // server rejecting everything would fail here.
            assert!(
                successes > clients / 2,
                "clients=4: only {successes} of {clients} succeeded \
                 ({busy_or_unavailable} busy/unavailable)"
            );
        }
        if clients == 40 {
            assert!(
                busy_or_unavailable > 0,
                "clients=40: excess concurrency never saturated the \
                 connection bound, so saturation was not demonstrated"
            );
        }
        let (code, stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["capture", &full_id]);
        assert_eq!(
            code, 0,
            "immediate recovery after clients={clients}: {stderr}"
        );
        assert!(stdout.contains("SATURATION_MARKER"), "{stdout}");
    }
    ipc.shutdown();
}

fn spawn_input_terminal(app: &mut App, pane: crate::bsp::PaneId) -> ShellId {
    if cfg!(windows) {
        spawn_terminal(
            app,
            pane,
            80,
            24,
            "cmd.exe",
            &["/d", "/c", "echo READY & findstr /r /c:.*"],
        )
    } else {
        spawn_terminal(app, pane, 80, 24, "/bin/sh", &["-c", "echo READY; cat"])
    }
}

#[test]
fn cli_terminal_control_submits_input_and_captures_canonical_delayed_target() {
    let (_base, root) = runtime_root("app-cli-control");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let terminal = spawn_input_terminal(&mut app, pane);
    app.rename_shell(terminal, Some("Control".into())).unwrap();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);
    pump_capture_until(&mut ipc, &mut app, terminal, "READY", "terminal startup");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", "Control", "RUN_ONE"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.is_empty() && stderr.is_empty(),
        "{stdout:?} {stderr:?}"
    );
    pump_capture_until(&mut ipc, &mut app, terminal, "RUN_ONE", "run");

    let wait_started = Instant::now();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", "Control", "--wait", "0.12", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(
        wait_started.elapsed() >= Duration::from_millis(120),
        "capture --wait returned too early"
    );
    let delayed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(delayed["terminal"]["status"], "running");
    assert!(delayed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["text"]
            .as_str()
            .is_some_and(|text| text.contains("RUN_ONE"))));

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["send", "Control", "SEND_PART"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty() && stderr.is_empty());
    pump_capture_until(&mut ipc, &mut app, terminal, "SEND_PART", "send");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["key", "Control", "Enter"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty() && stderr.is_empty());

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["send", "Control", "MULTI1\nMULTI2"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty());
    pump_capture_until(&mut ipc, &mut app, terminal, "MULTI2", "multiline send");

    let (code, _stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["send", "Control", "unsafe\x03text"],
    );
    assert_eq!(code, EXIT_INPUT_REJECTED, "{stderr}");
    assert!(stderr.contains("rejected"), "{stderr}");
    assert!(stderr.contains("control character"), "{stderr}");

    assert!(app.detach_terminal(pane, terminal));
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", "Control", "DETACHED_CLI"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty() && stderr.is_empty());
    pump_capture_until(
        &mut ipc,
        &mut app,
        terminal,
        "DETACHED_CLI",
        "detached cli run",
    );
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", "Control", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let captured: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(captured["terminal"]["status"], "running");
    assert_eq!(captured["terminal"]["placement"]["kind"], "detached");
    assert!(captured["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["text"]
            .as_str()
            .is_some_and(|text| text.contains("DETACHED_CLI"))));
    assert!(app.attach_terminal(terminal));

    // A selector is resolved once: rename the terminal while the CLI is in
    // its delayed capture wait. The delayed capture still targets the same
    // canonical identity, and another CLI request is served during the wait.
    let wait_started = Instant::now();
    let (handle, rx) = spawn_cli(&config, &["run", "Control", "RENAME_WAIT", "--wait", "0.6"]);
    pump_capture_until(
        &mut ipc,
        &mut app,
        terminal,
        "RENAME_WAIT",
        "delayed run input",
    );
    app.rename_shell(terminal, Some("Renamed Control".into()))
        .unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["capture", "Renamed Control", "--json"],
    );
    assert_eq!(code, 0, "concurrent capture during wait: {stderr}");
    assert!(stdout.contains("RENAME_WAIT"), "{stdout}");
    let deadline = Instant::now() + Duration::from_secs(10);
    let result = loop {
        ipc.dispatch_pending(&mut app);
        if let Ok(result) = rx.try_recv() {
            break result;
        }
        assert!(Instant::now() < deadline, "delayed run CLI stalled");
        thread::sleep(Duration::from_millis(2));
    };
    handle.join().unwrap();
    let (code, stdout, stderr) = result;
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("RENAME_WAIT"), "{stdout}");
    assert!(wait_started.elapsed() >= Duration::from_millis(600));

    // Delayed capture failure after confirmed submission is reported as a
    // capture failure, not as an input failure.
    let (handle, rx) = spawn_cli(
        &config,
        &["run", "Renamed Control", "CAPTURE_GONE", "--wait", "0.5"],
    );
    pump_capture_until(
        &mut ipc,
        &mut app,
        terminal,
        "CAPTURE_GONE",
        "delayed capture setup",
    );
    app.terminate_terminal(terminal);
    let deadline = Instant::now() + Duration::from_secs(10);
    let result = loop {
        ipc.dispatch_pending(&mut app);
        if let Ok(result) = rx.try_recv() {
            break result;
        }
        assert!(
            Instant::now() < deadline,
            "delayed capture failure CLI stalled"
        );
        thread::sleep(Duration::from_millis(2));
    };
    handle.join().unwrap();
    let (code, stdout, stderr) = result;
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("was confirmed"), "{stderr}");
    assert!(stderr.contains("delayed capture failed"), "{stderr}");
    assert!(!stderr.contains("rejected input"), "{stderr}");

    // Exited and unavailable terminals reject input explicitly.
    let exited = spawn_exit_terminal(&mut app, pane, "INPUT_EXIT_MARKER");
    wait_for_capture(&mut app, exited, "exited input target", |capture| {
        capture.terminal.status == TerminalStatus::Exited
    });
    let exited_name = app.terminal_title(exited).unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", &exited_name, "nope"],
    );
    assert_eq!(code, EXIT_INPUT_REJECTED, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("rejected input"), "{stderr}");
    assert!(stderr.contains("exited"), "{stderr}");
    let unavailable = app.insert_missing_shell(
        pane,
        PathBuf::from("missing-cli-input"),
        "could not start".into(),
    );
    let unavailable_name = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == unavailable)
        .unwrap()
        .title;
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["send", &unavailable_name, "nope"],
    );
    assert_eq!(code, EXIT_UNAVAILABLE, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("unavailable"), "{stderr}");

    ipc.shutdown();
}

fn count_dir_entries(path: &Path) -> usize {
    fs::read_dir(path)
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn wait_for_status(
    app: &mut App,
    id: ShellId,
    status: TerminalStatus,
    marker: Option<&str>,
    what: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.pump_shells();
        let capture = app.capture_terminal(id).expect("capture for status");
        let marker_ok =
            marker.is_none_or(|marker| capture.rows.iter().any(|row| row.text.contains(marker)));
        if capture.terminal.status == status && marker_ok {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: last capture: {capture:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn cli_terminal_new_and_kill_round_trip_with_external_recording() {
    let (_base, root) = runtime_root("app-cli-new-kill");
    let recordings = crate::temp::TestDir::new("app-cli-new-kill-rec");
    let cwd = recordings.path().join("cwd-new");
    fs::create_dir_all(&cwd).unwrap();
    let mut app = App::new();
    app.set_recording_directory_override(recordings.path().to_path_buf());
    let focus = app.win.layout.focus();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let config = config_for(&root);

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &[
            "new",
            "--name",
            "smoke",
            "--cwd",
            cwd.to_str().unwrap(),
            "--cols",
            "120",
            "--rows",
            "40",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(created["instance_id"], instance_id.to_string());
    assert_eq!(created["name"], "smoke");
    let smoke_id_text = created["id"].as_str().unwrap().to_owned();
    let smoke_id = ShellId::parse_decimal(smoke_id_text.split_once(':').unwrap().1).unwrap();
    assert_eq!(smoke_id_text, format!("{instance_id}:{smoke_id}"));
    assert_eq!(app.win.layout.focus(), focus);
    assert_eq!(app.detached_terminals(), vec![smoke_id]);
    assert_eq!(app.detached_count(), 1);
    let smoke_summary = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == smoke_id)
        .unwrap();
    assert_eq!(smoke_summary.title, "smoke");
    assert_eq!(
        smoke_summary.dimensions,
        Some(TerminalDimensions {
            columns: 120,
            rows: 40
        })
    );
    assert_eq!(smoke_summary.placement, TerminalPlacement::Detached);
    assert_eq!(
        app.ws.shells[&smoke_id]
            .options()
            .working_directory
            .as_deref(),
        Some(cwd.as_path())
    );

    // Explicit name collision is a structured CLI rejection and spawns nothing.
    let shells_before = app.ws.shells.len();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["new", "--name", "smoke"],
    );
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("name_conflict"), "{stderr}");
    assert_eq!(app.ws.shells.len(), shells_before);

    // Omitting geometry uses 160x48; plain output is one canonical id/name line.
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["new", "--name", "plain"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let line = stdout.trim_end();
    assert_eq!(line.lines().count(), 1, "{stdout:?}");
    let (plain_id_text, plain_name) = line.split_once('\t').expect("id<TAB>name");
    assert_eq!(plain_name, "plain");
    let plain_id = ShellId::parse_decimal(plain_id_text.split_once(':').unwrap().1).unwrap();
    assert_eq!(plain_id_text, format!("{instance_id}:{plain_id}"));
    let plain_summary = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == plain_id)
        .unwrap();
    assert_eq!(
        plain_summary.dimensions,
        Some(TerminalDimensions {
            columns: DEFAULT_TERMINAL_COLUMNS,
            rows: DEFAULT_TERMINAL_ROWS
        })
    );

    // Explicit argv executes argv[0] directly with argv[1..] and no shell wrap.
    let direct_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "echo DIRECT_OK"]
    } else {
        vec!["/bin/sh", "-c", "echo DIRECT_OK"]
    };
    let mut args = vec!["new", "--name", "direct", "--json", "--"];
    args.extend(direct_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let direct: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let direct_id =
        ShellId::parse_decimal(direct["id"].as_str().unwrap().split_once(':').unwrap().1).unwrap();
    assert_eq!(
        app.ws.shells[&direct_id].shell_path(),
        Path::new(direct_argv[0])
    );
    assert_eq!(
        app.ws.shells[&direct_id].options().args,
        direct_argv[1..]
            .iter()
            .map(|arg| arg.to_string())
            .collect::<Vec<_>>()
    );
    wait_for_capture(&mut app, direct_id, "direct argv output", |capture| {
        capture
            .rows
            .iter()
            .any(|row| row.text.contains("DIRECT_OK"))
    });

    // Run/send/key input is recorded under origin external.
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", "smoke", "echo SMOKE_OK"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty() && stderr.is_empty());
    pump_capture_until(&mut ipc, &mut app, smoke_id, "SMOKE_OK", "run smoke");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["send", "smoke", "SEND_RECORD"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty() && stderr.is_empty());
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["key", "smoke", "Enter"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.is_empty() && stderr.is_empty());

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let listed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let smoke_json = listed["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|terminal| terminal["id"] == smoke_id_text)
        .expect("smoke listed");
    assert_eq!(smoke_json["title"], "smoke");
    assert_eq!(smoke_json["placement"]["kind"], "detached");
    assert_eq!(smoke_json["dimensions"]["columns"], 120);
    assert_eq!(smoke_json["dimensions"]["rows"], 40);

    let smoke_recording = app.ws.shells[&smoke_id].recording_path().unwrap();
    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", "smoke"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(stdout.trim_end(), smoke_id_text);
    assert!(!app.ws.shells.contains_key(&smoke_id));
    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let listed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(!listed["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .any(|terminal| terminal["id"] == smoke_id_text));
    let records: Vec<serde_json::Value> = fs::read_to_string(&smoke_recording)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let input_origins: Vec<&str> = records
        .iter()
        .filter(|record| record["kind"] == "input" && record["origin"] != "protocol_reply")
        .map(|record| record["origin"].as_str().unwrap())
        .collect();
    assert!(!input_origins.is_empty(), "{records:#?}");
    assert!(
        input_origins.iter().all(|origin| *origin == "external"),
        "IPC input was not recorded as external: {input_origins:?}"
    );
    assert_eq!(records.last().unwrap()["complete"], true);

    // Second kill errors: by name stale selector, by canonical id unknown_terminal.
    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", "smoke"]);
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("does not exist"), "{stderr}");
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["kill", &smoke_id_text],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("unknown_terminal"), "{stderr}");

    // Kill an exited terminal through JSON receipt.
    let exit_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "echo KILL_EXITED_MARKER"]
    } else {
        vec!["/bin/sh", "-c", "echo KILL_EXITED_MARKER"]
    };
    let mut args = vec!["new", "--name", "exited-cli", "--json", "--"];
    args.extend(exit_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let exited: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let exited_id_text = exited["id"].as_str().unwrap().to_owned();
    let exited_id = ShellId::parse_decimal(exited_id_text.split_once(':').unwrap().1).unwrap();
    wait_for_status(
        &mut app,
        exited_id,
        TerminalStatus::Exited,
        Some("KILL_EXITED_MARKER"),
        "exited CLI terminal",
    );
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["kill", "exited-cli", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let killed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(killed["id"], exited_id_text);
    assert_eq!(killed["instance_id"], instance_id.to_string());
    assert!(!app.ws.shells.contains_key(&exited_id));

    // Spawn failure leaves no terminal, name reservation or recording root.
    let live_recordings: Vec<_> = app
        .ws
        .shells
        .values()
        .filter_map(|tab| tab.recording_path())
        .collect();
    crate::pty::recording::wait_for_recording_artifacts(live_recordings);
    let managed = crate::pty::test_home()
        .join(".gev")
        .join("sessions")
        .join("managed");
    let shells_before = app.ws.shells.len();
    let managed_before = count_dir_entries(&managed);
    let recordings_before = count_dir_entries(recordings.path());
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &[
            "new",
            "--name",
            "bad",
            "--cols",
            "120",
            "--rows",
            "40",
            "--",
            "definitely-missing-gevh-new-shell",
        ],
    );
    assert_ne!(code, 0, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("spawn_failed"), "{stderr}");
    assert_eq!(app.ws.shells.len(), shells_before);
    assert_eq!(count_dir_entries(&managed), managed_before);
    assert_eq!(count_dir_entries(recordings.path()), recordings_before);
    assert!(!app.terminal_resource_names(None).contains("bad"));
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &[
            "new",
            "--name",
            "badcwd",
            "--cwd",
            "definitely-missing-gevh-dir",
        ],
    );
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("invalid_working_directory"), "{stderr}");
    assert_eq!(app.ws.shells.len(), shells_before);

    // Clean up remaining detached terminals through the CLI.
    for selector in ["plain", "direct"] {
        let (code, _stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", selector]);
        assert_eq!(code, 0, "{selector}: {stderr}");
    }
    assert!(app.ws.shells.is_empty());
    ipc.shutdown();
}

#[test]
fn cli_terminal_new_rejects_multiple_instances_as_ambiguous() {
    let (_base, root) = runtime_root("app-cli-new-multi");
    let mut app_a = App::new();
    let mut app_b = App::new();
    let mut ipc_a = AppIpc::start_in(&root).unwrap();
    let mut ipc_b = AppIpc::start_in(&root).unwrap();
    let id_a = ipc_a.instance_id().to_string();
    let id_b = ipc_b.instance_id().to_string();
    let config = config_for(&root);
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["new", "--name", "ambiguous-new"],
    );
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("ambiguous"), "{stderr}");
    assert!(stderr.contains(&id_a), "{stderr}");
    assert!(stderr.contains(&id_b), "{stderr}");
    assert!(app_a.ws.shells.is_empty());
    assert!(app_b.ws.shells.is_empty());

    // With exactly one remaining running instance selection is unambiguous.
    ipc_b.shutdown();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a)],
        &config,
        &["new", "--name", "ambiguous-new", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(created["name"], "ambiguous-new");
    let id =
        ShellId::parse_decimal(created["id"].as_str().unwrap().split_once(':').unwrap().1).unwrap();
    app_a.kill_terminal(id).unwrap();
    ipc_a.shutdown();
}

#[test]
fn cli_terminal_new_without_instance_uses_no_instance_diagnostic() {
    let (_base, root) = runtime_root("app-cli-new-empty");
    let config = config_for(&root);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(
        &[
            "new".into(),
            "--name".into(),
            "orphan".into(),
            "--no-auto-start".into(),
        ],
        &config,
        &mut out,
        &mut err,
    );
    assert_eq!(code, EXIT_NO_INSTANCES);
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    let text = String::from_utf8_lossy(&err);
    assert!(text.contains("no running gevh instances"), "{text}");
}

#[test]
fn cli_lists_headless_instances_and_server_stop_cleans_up_descriptor_and_terminals() {
    let (_base, root) = runtime_root("app-cli-headless-stop");
    let recordings = crate::temp::TestDir::new("app-cli-headless-stop-rec");
    let mut app = App::new();
    app.configure_headless_startup();
    app.set_recording_directory_override(recordings.path().to_path_buf());
    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    assert!(ipc.is_headless());
    let instance_id = ipc.instance_id().to_string();
    let descriptor = ipc.instance().unwrap().descriptor().clone();
    assert!(descriptor.headless);
    let descriptor_dir = ipc.instance().unwrap().directory().to_path_buf();
    let config = config_for(&root);

    // Zero terminals still exposes the headless instance marker in plain and JSON list.
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list"]);
    assert_eq!(code, EXIT_NO_TERMINALS, "{stderr}");
    assert!(stdout.contains("headless"), "{stdout:?}");
    assert!(stdout.contains(&instance_id), "{stdout:?}");
    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, EXIT_NO_TERMINALS, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(json["terminals"].as_array().unwrap().is_empty());
    assert_eq!(json["instances"][0]["instance_id"], instance_id);
    assert_eq!(json["instances"][0]["headless"], true);
    assert!(stderr.contains("no terminals"), "{stderr}");

    let sleep_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "ping -n 30 127.0.0.1 >nul"]
    } else {
        vec!["/bin/sh", "-c", "sleep 30"]
    };
    let mut args = vec!["new", "--name", "owned", "--json", "--"];
    args.extend(sleep_argv);
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let owned_id = created["id"].as_str().unwrap().to_owned();
    assert!(app.has_terminals());

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let listed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let terminal = listed["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|terminal| terminal["id"] == owned_id)
        .expect("owned terminal listed");
    assert_eq!(terminal["headless"], true);
    assert_eq!(listed["instances"][0]["headless"], true);

    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list"]);
    assert_eq!(code, 0, "{stderr}");
    let line = stdout.lines().find(|line| line.contains("owned")).unwrap();
    assert!(line.ends_with("\theadless"), "{line:?}");

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["server", "stop"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(stdout.trim_end(), instance_id);
    assert!(app.quit);
    assert!(app.list_terminals().is_empty());
    assert!(!app.has_terminals());
    assert!(!ipc.is_active());
    assert!(ipc.instance().is_none());
    assert!(
        !descriptor_dir.exists(),
        "stop must remove the IPC runtime descriptor directory"
    );

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(
        &[OsString::from("list"), OsString::from("--json")],
        &config,
        &mut out,
        &mut err,
    );
    assert_eq!(code, EXIT_NO_INSTANCES);
    let listed: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert!(listed["terminals"].as_array().unwrap().is_empty());
    assert!(listed.get("instances").is_none(), "{listed}");
    assert!(String::from_utf8_lossy(&err).contains("no running"));
}

#[test]
fn cli_server_stop_rejects_ambiguous_instances_and_accepts_selectors() {
    let (_base, root) = runtime_root("app-cli-server-stop-multi");
    let mut app_a = App::new();
    let mut app_b = App::new();
    let mut ipc_a = AppIpc::start_in(&root).unwrap();
    let mut ipc_b = AppIpc::start_headless_in(&root).unwrap();
    let id_a = ipc_a.instance_id().to_string();
    let id_b = ipc_b.instance_id().to_string();
    let config = config_for(&root);

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["server", "stop"],
    );
    assert_eq!(code, EXIT_USAGE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("ambiguous"), "{stderr}");
    assert!(stderr.contains(&id_a), "{stderr}");
    assert!(stderr.contains(&id_b), "{stderr}");
    assert!(ipc_a.is_active() && ipc_b.is_active());

    let prefix_b = &id_b[..8];
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["server", "stop", prefix_b],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout.trim_end(), id_b);
    assert!(app_b.quit);
    assert!(!ipc_b.is_active());
    assert!(ipc_a.is_active());

    let sleep_argv = if cfg!(windows) {
        vec![
            "cmd.exe".to_string(),
            "/d".to_string(),
            "/c".to_string(),
            "ping -n 30 127.0.0.1 >nul".to_string(),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()]
    };
    app_a
        .create_terminal(crate::TerminalCreateOptions {
            name: Some("owned-a".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: sleep_argv,
        })
        .unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config,
        &["server", "stop", "owned-a", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let stopped: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(stopped["instance_id"], id_a);
    assert!(app_a.quit);
    assert!(app_a.list_terminals().is_empty());
    assert!(!ipc_a.is_active());
}

#[test]
fn cli_list_json_and_wait_propagate_structured_exit_codes() {
    let (_base, root) = runtime_root("app-cli-wait-exit");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let running = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(running, Some("idle".into())).unwrap();
    let exited = if cfg!(windows) {
        spawn_terminal(&mut app, pane, 80, 24, "cmd.exe", &["/d", "/c", "exit 7"])
    } else {
        spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &["-c", "exit 7"])
    };
    app.rename_shell(exited, Some("build".into())).unwrap();
    let exited_capture = wait_for_capture(&mut app, exited, "exit 7 ready", |capture| {
        capture.terminal.exit.is_some()
    });
    let exited_at = exited_capture
        .terminal
        .exit
        .as_ref()
        .expect("exited terminal status")
        .exited_at
        .clone();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().to_string();
    let exited_id = format!("{instance_id}:{exited}");
    let config = config_for(&root);

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let terminated = json["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|terminal| terminal["id"] == exited_id)
        .expect("exited terminal listed");
    assert_eq!(terminated["status"], "exited");
    assert_eq!(terminated["exit_code"], 7);
    assert!(terminated["exit_signal"].is_null());
    assert_eq!(terminated["exited_at"], exited_at);
    let running_id = format!("{instance_id}:{running}");
    let live = json["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|terminal| terminal["id"] == running_id)
        .expect("running terminal listed");
    assert!(live["exit_code"].is_null());
    assert!(live["exit_signal"].is_null());
    assert!(live["exited_at"].is_null());

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["wait", "build"]);
    assert_eq!(code, 7, "{stderr}");
    assert_eq!(stdout, format!("{exited_id}\texited\t7\n"));
    assert!(stderr.is_empty(), "{stderr}");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["wait", "build", "--json", "--timeout", "0"],
    );
    assert_eq!(code, 7, "{stderr}");
    let receipt: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(receipt["id"], exited_id);
    assert_eq!(receipt["status"], "exited");
    assert_eq!(receipt["exit_code"], 7);
    assert!(receipt["exit_signal"].is_null());
    assert_eq!(receipt["exited_at"], exited_at);
    assert!(receipt["waited_ms"].is_u64());

    let started = Instant::now();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["wait", "idle", "--timeout", "0"],
    );
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(stdout.is_empty(), "{stdout:?}");
    assert!(stderr.contains("idle"), "{stderr}");
    assert!(stderr.contains("timeout"), "{stderr}");
    assert!(stderr.contains("0s"), "{stderr}");
    assert!(started.elapsed() < Duration::from_secs(2));
    let still_running = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == running)
        .unwrap();
    assert_eq!(still_running.status, TerminalStatus::Running);
}

#[test]
fn cli_wait_pattern_matches_visible_state_and_reports_exit_before_match() {
    let (_base, root) = runtime_root("app-cli-wait-pattern");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let streaming = if cfg!(windows) {
        spawn_terminal(
            &mut app,
            pane,
            80,
            24,
            "cmd.exe",
            &[
                "/d",
                "/c",
                "ping -n 2 127.0.0.1 >nul & echo PATTERN_READY & ping -n 30 127.0.0.1 >nul",
            ],
        )
    } else {
        spawn_terminal(
            &mut app,
            pane,
            80,
            24,
            "/bin/sh",
            &["-c", "sleep 0.4; printf PATTERN_READY; sleep 30"],
        )
    };
    app.rename_shell(streaming, Some("stream".into())).unwrap();
    let early = if cfg!(windows) {
        spawn_terminal(
            &mut app,
            pane,
            80,
            24,
            "cmd.exe",
            &["/d", "/c", "echo OTHER"],
        )
    } else {
        spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &["-c", "printf OTHER"])
    };
    app.rename_shell(early, Some("early".into())).unwrap();
    let idle = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(idle, Some("pattern-idle".into())).unwrap();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().to_string();
    let streaming_id = format!("{instance_id}:{streaming}");
    let early_id = format!("{instance_id}:{early}");
    let config = config_for(&root);

    let started = Instant::now();
    let (code, stdout, stderr) = drive_cli_pumping(
        &mut ipc,
        &mut app,
        &config,
        &[
            "wait",
            "stream",
            "--pattern",
            "PATTERN_READY",
            "--timeout",
            "8",
        ],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout, format!("{streaming_id}\tmatched\tPATTERN_READY\n"));
    assert!(stderr.is_empty(), "{stderr}");
    if !cfg!(windows) {
        assert!(
            started.elapsed() >= Duration::from_millis(200),
            "pattern matched before delayed output appeared: {:?}",
            started.elapsed()
        );
    }

    let (code, stdout, stderr) = drive_cli_pumping(
        &mut ipc,
        &mut app,
        &config,
        &[
            "wait",
            "stream",
            "--pattern",
            "PATTERN_READY",
            "--timeout",
            "0",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{stderr}");
    let matched: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(matched["id"], streaming_id);
    assert_eq!(matched["status"], "matched");
    assert_eq!(matched["pattern"], "PATTERN_READY");
    assert!(matched["waited_ms"].is_u64());

    let (code, stdout, stderr) = drive_cli_pumping(
        &mut ipc,
        &mut app,
        &config,
        &["wait", "early", "--pattern", "NEVER", "--timeout", "5"],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(
        stdout.starts_with(&format!("{early_id}\texited\t")),
        "exit-before-match must print an exit receipt: {stdout:?}"
    );
    assert!(stderr.contains("exited before pattern"), "{stderr}");

    let started = Instant::now();
    let (code, stdout, stderr) = drive_cli_pumping(
        &mut ipc,
        &mut app,
        &config,
        &[
            "wait",
            "pattern-idle",
            "--pattern",
            "NEVER",
            "--timeout",
            "0.15",
        ],
    );
    assert_eq!(code, EXIT_TIMEOUT, "{stderr}");
    assert!(stdout.is_empty(), "{stdout:?}");
    assert!(stderr.contains("pattern-idle"), "{stderr}");
    assert!(stderr.contains("timeout"), "{stderr}");
    assert!(stderr.contains("NEVER"), "{stderr}");
    assert!(
        started.elapsed() >= Duration::from_millis(100),
        "pattern timeout returned too early: {:?}",
        started.elapsed()
    );
}

#[test]
fn cli_wait_dismissed_or_server_stopped_mid_wait_does_not_hang() {
    let (_base, root) = runtime_root("app-cli-wait-interrupt");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let vanishing = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(vanishing, Some("vanishing".into()))
        .unwrap();
    let staying = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(staying, Some("staying".into())).unwrap();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);

    let (handle, rx) = spawn_cli(&config, &["wait", "vanishing", "--timeout", "5"]);
    let pump_until = Instant::now() + Duration::from_millis(150);
    while Instant::now() < pump_until {
        ipc.dispatch_pending(&mut app);
        app.pump_shells();
        thread::sleep(Duration::from_millis(2));
    }
    app.kill_terminal(vanishing).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let (code, stdout, stderr) = loop {
        ipc.dispatch_pending(&mut app);
        app.pump_shells();
        match rx.try_recv() {
            Ok(result) => break result,
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => panic!("wait client panicked"),
        }
        assert!(
            Instant::now() < deadline,
            "wait hung after terminal dismissal"
        );
        thread::sleep(Duration::from_millis(2));
    };
    handle.join().unwrap();
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout:?}");
    assert!(
        stderr.contains("stale") || stderr.contains("removed") || stderr.contains("dismissed"),
        "{stderr}"
    );

    let (handle, rx) = spawn_cli(&config, &["wait", "staying", "--timeout", "5"]);
    let pump_until = Instant::now() + Duration::from_millis(150);
    while Instant::now() < pump_until {
        ipc.dispatch_pending(&mut app);
        app.pump_shells();
        thread::sleep(Duration::from_millis(2));
    }
    app.terminate_all_terminals();
    ipc.shutdown();
    let (code, stdout, stderr) = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("wait client must return after server stop");
    handle.join().unwrap();
    assert_eq!(code, EXIT_UNAVAILABLE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout:?}");
    assert!(stderr.contains("unavailable"), "{stderr}");
}

#[test]
fn cli_wait_no_instance_and_ambiguous_selector_match_selector_errors() {
    let (_base, root) = runtime_root("app-cli-wait-no-instance");
    let config = config_for(&root);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(
        &[OsString::from("wait"), OsString::from("missing")],
        &config,
        &mut out,
        &mut err,
    );
    assert_eq!(code, EXIT_NO_INSTANCES);
    assert!(out.is_empty(), "{:?}", String::from_utf8(out));
    let text = String::from_utf8(err).unwrap();
    assert!(text.contains("no running gevh instances"), "{text}");
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        0,
        "wait must not create runtime artifacts or auto-start a server"
    );
    let mut capture_out = Vec::new();
    let mut capture_err = Vec::new();
    let capture_code = run_terminal_cli_with(
        &[OsString::from("capture"), OsString::from("missing")],
        &config,
        &mut capture_out,
        &mut capture_err,
    );
    assert_eq!(capture_code, EXIT_NO_INSTANCES);
    assert!(capture_out.is_empty());
    assert_eq!(
        String::from_utf8(capture_err).unwrap(),
        text,
        "wait no-instance behavior must match capture"
    );

    let (_base_multi, root_multi) = runtime_root("app-cli-wait-ambiguous");
    let mut app_a = App::new();
    let mut app_b = App::new();
    let pane_a = app_a.win.layout.focus();
    let pane_b = app_b.win.layout.focus();
    let shell_a = spawn_idle_terminal(&mut app_a, pane_a, 80, 24);
    let shell_b = spawn_idle_terminal(&mut app_b, pane_b, 80, 24);
    app_a.rename_shell(shell_a, Some("dup".into())).unwrap();
    app_b.rename_shell(shell_b, Some("dup".into())).unwrap();
    let mut ipc_a = AppIpc::start_in(&root_multi).unwrap();
    let mut ipc_b = AppIpc::start_in(&root_multi).unwrap();
    let config_multi = config_for(&root_multi);

    let (capture_code, capture_out, capture_err) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config_multi,
        &["capture", "dup"],
    );
    assert_eq!(capture_code, EXIT_USAGE, "{capture_err}");
    assert!(capture_out.is_empty());
    let (wait_code, wait_out, wait_err) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config_multi,
        &["wait", "dup", "--timeout", "0"],
    );
    assert_eq!(wait_code, capture_code, "{wait_err}");
    assert!(wait_out.is_empty(), "{wait_out:?}");
    assert!(capture_err.contains("ambiguous"), "{capture_err}");
    assert!(wait_err.contains("ambiguous"), "{wait_err}");
    assert!(wait_err.contains("dup"), "{wait_err}");
}

#[cfg(unix)]
#[test]
fn cli_wait_signal_death_uses_128_plus_signal_convention() {
    let (_base, root) = runtime_root("app-cli-wait-signal");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let signaled = spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &["-c", "kill -9 $$"]);
    app.rename_shell(signaled, Some("signaled".into())).unwrap();
    let capture = wait_for_capture(&mut app, signaled, "signal death observed", |capture| {
        capture
            .terminal
            .exit
            .as_ref()
            .is_some_and(|exit| exit.signal.is_some())
    });
    let exit = capture.terminal.exit.as_ref().unwrap();
    let number = exit.signal.as_ref().unwrap().number.unwrap();
    let effective = 128 + number;
    assert_eq!(exit.effective_code(), effective);
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().to_string();
    let target = format!("{instance_id}:{signaled}");
    let config = config_for(&root);

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let listed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let terminal = listed["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|terminal| terminal["id"] == target)
        .unwrap();
    assert_eq!(terminal["exit_code"], effective);
    assert!(terminal["exit_signal"]
        .as_str()
        .is_some_and(|signal| signal.contains("SIG")));
    assert!(terminal["exited_at"].is_string());

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["wait", "signaled"]);
    assert_eq!(code, effective as i32, "{stderr}");
    assert!(
        stdout.starts_with(&format!("{target}\texited\t{effective}\tsignal SIG")),
        "{stdout:?}"
    );
    assert!(stderr.is_empty(), "{stderr}");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["wait", "signaled", "--json"],
    );
    assert_eq!(code, effective as i32, "{stderr}");
    let receipt: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(receipt["exit_code"], effective);
    assert!(receipt["exit_signal"]
        .as_str()
        .is_some_and(|signal| signal.contains("SIG")));
}

#[cfg(target_os = "linux")]
#[test]
fn cli_wait_linux_unnamed_and_realtime_signals_keep_number_and_code() {
    for (signal, expected_name, expected_code) in [(16, "SIGSTKFLT", 144), (34, "SIG34", 162)] {
        let (_base, root) = runtime_root(&format!("app-cli-wait-linux-signal-{signal}"));
        let mut app = App::new();
        let pane = app.win.layout.focus();
        let script = format!("kill -{signal} $$");
        let signaled = spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &["-c", script.as_str()]);
        app.rename_shell(signaled, Some("signaled".into())).unwrap();
        let capture = wait_for_capture(
            &mut app,
            signaled,
            "Linux signal death observed",
            |capture| {
                capture
                    .terminal
                    .exit
                    .as_ref()
                    .is_some_and(|exit| exit.signal.is_some())
            },
        );
        let exit = capture.terminal.exit.as_ref().unwrap();
        let recorded = exit.signal.as_ref().unwrap();
        assert_eq!(recorded.name, expected_name, "signal {signal}");
        assert_eq!(recorded.number, Some(signal), "signal {signal}");
        assert_eq!(exit.effective_code(), expected_code, "signal {signal}");

        let mut ipc = AppIpc::start_in(&root).unwrap();
        let instance_id = ipc.instance_id().to_string();
        let target = format!("{instance_id}:{signaled}");
        let config = config_for(&root);

        let (code, stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["wait", "signaled"]);
        assert_eq!(code, expected_code as i32, "{stderr}");
        assert_eq!(
            stdout,
            format!("{target}\texited\t{expected_code}\tsignal {expected_name} ({signal})\n")
        );
        assert!(stderr.is_empty(), "{stderr}");

        let (code, stdout, stderr) = drive_cli(
            &mut [(&mut ipc, &mut app)],
            &config,
            &["wait", "signaled", "--json"],
        );
        assert_eq!(code, expected_code as i32, "{stderr}");
        let receipt: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(receipt["exit_code"], expected_code);
        assert_eq!(
            receipt["exit_signal"],
            format!("{expected_name} ({signal})")
        );
    }
}

fn wait_for_subscriber_count(ipc: &mut AppIpc, app: &mut App, expected: usize, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        ipc.dispatch_pending(app);
        app.pump_shells();
        if ipc.active_subscriber_count() == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: subscriber count {} != {expected}",
            ipc.active_subscriber_count()
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn event_lines(stdout: &str) -> Vec<serde_json::Value> {
    stdout
        .lines()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("invalid NDJSON event line {line:?}: {error}"))
        })
        .collect()
}

#[test]
fn cli_events_snapshot_live_exit_remove_and_server_stopping_order() {
    let (_base, root) = runtime_root("app-cli-events-order");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let a = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(a, Some("a".into())).unwrap();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let config = config_for(&root);

    let (events_handle, events_rx) = spawn_cli(&config, &["events"]);
    wait_for_subscriber_count(&mut ipc, &mut app, 1, "events subscriber registration");

    let (list_code, list_out, list_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(list_code, 0, "{list_err}");
    let listed: serde_json::Value = serde_json::from_str(&list_out).unwrap();

    let exit_argv = if cfg!(windows) {
        vec![
            "cmd.exe".to_string(),
            "/d".into(),
            "/c".into(),
            "exit 7".into(),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), "exit 7".into()]
    };
    let b = app
        .create_terminal(TerminalCreateOptions {
            name: Some("b".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: exit_argv,
        })
        .unwrap()
        .id;

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ipc.dispatch_pending(&mut app);
        app.pump_shells();
        if app.ws.shells.get_mut(&b).is_some_and(|tab| tab.exited()) {
            ipc.dispatch_pending(&mut app);
            break;
        }
        assert!(Instant::now() < deadline, "terminal b never exited");
        thread::sleep(Duration::from_millis(5));
    }

    let (kill_code, kill_out, kill_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", "a"]);
    assert_eq!(kill_code, 0, "{kill_err}");
    assert!(!kill_out.is_empty());

    let (stop_code, _stop_out, stop_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["server", "stop"]);
    assert_eq!(stop_code, 0, "{stop_err}");
    let (events_code, events_out, events_err) = events_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("events client must finish after server stop");
    events_handle.join().unwrap();
    assert_eq!(events_code, 0, "{events_err}");
    assert!(events_err.is_empty(), "{events_err}");

    let events = event_lines(&events_out);
    let types: Vec<&str> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "subscribed",
            "terminal_created",
            "terminal_exited",
            "terminal_exited",
            "terminal_removed",
            "server_stopping",
        ],
        "{events_out}"
    );

    let snapshot = events[0]["terminals"].as_array().unwrap();
    assert_eq!(snapshot.len(), 1, "{}", events[0]);
    assert_eq!(snapshot[0], listed["terminals"][0]);
    assert_eq!(snapshot[0]["title"], "a");

    let created = &events[1];
    assert_eq!(created["terminal_id"], format!("{instance_id}:{b}"));
    assert_eq!(created["title"], "b");
    assert_eq!(created["status"], "running");

    let exited_b = &events[2];
    assert_eq!(exited_b["terminal_id"], format!("{instance_id}:{b}"));
    assert_eq!(exited_b["exit_code"], 7);
    assert!(exited_b["exit_signal"].is_null());
    assert!(exited_b["exited_at"].is_string());

    let exited_a = &events[3];
    assert_eq!(exited_a["terminal_id"], format!("{instance_id}:{a}"));
    assert!(exited_a["exit_code"].is_u64());
    assert!(exited_a["exited_at"].is_string());

    let removed_a = &events[4];
    assert_eq!(removed_a["terminal_id"], format!("{instance_id}:{a}"));
    assert_eq!(removed_a["reason"], "killed");

    let seqs: Vec<u64> = events
        .iter()
        .map(|event| event["seq"].as_u64().expect("event seq"))
        .collect();
    assert!(seqs.windows(2).all(|pair| pair[1] > pair[0]), "{seqs:?}");
    assert!(events.iter().all(|event| {
        event["ts"].as_str().is_some()
            && event["instance_id"] == instance_id.to_string()
            && event["type"].is_string()
    }));

    assert!(!ipc.is_active());
}

#[test]
fn cli_events_already_exited_terminal_removal_emits_only_removed() {
    let (_base, root) = runtime_root("app-cli-events-removed");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let b = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(b, Some("b".into())).unwrap();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let config = config_for(&root);

    let (events_handle, events_rx) = spawn_cli(&config, &["events"]);
    wait_for_subscriber_count(&mut ipc, &mut app, 1, "events subscriber registration");
    app.kill_terminal(b).unwrap();
    ipc.dispatch_pending(&mut app);
    let (stop_code, _, stop_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["server", "stop"]);
    assert_eq!(stop_code, 0, "{stop_err}");
    let (events_code, events_out, events_err) = events_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("events client must finish");
    events_handle.join().unwrap();
    assert_eq!(events_code, 0, "{events_err}");
    let events = event_lines(&events_out);
    let types: Vec<&str> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "subscribed",
            "terminal_exited",
            "terminal_removed",
            "server_stopping"
        ],
        "{events_out}"
    );
    assert_eq!(events[1]["terminal_id"], format!("{instance_id}:{b}"));
    assert_eq!(events[2]["terminal_id"], format!("{instance_id}:{b}"));
    assert_eq!(events[2]["reason"], "killed");
}

#[test]
fn events_idle_deadline_exemption_disconnect_slots_cap_and_requests() {
    let (_base, root) = runtime_root("app-cli-events-caps");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(shell, Some("idle".into())).unwrap();
    let mut ipc =
        AppIpc::start_in_with_connection_deadline(&root, Duration::from_millis(120)).unwrap();
    let config = config_for(&root);

    let stream = drive_client(&mut ipc, &mut app, "initial subscribe", |instance| {
        subscribe_events(&instance, Duration::from_secs(2)).unwrap()
    });
    let (stream, instance_id, first) = stream.into_parts();
    let first_event: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(first_event["type"], "subscribed");
    assert_eq!(first_event["terminals"].as_array().unwrap().len(), 1);

    let sleep_until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < sleep_until {
        ipc.dispatch_pending(&mut app);
        app.pump_shells();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        ipc.active_subscriber_count(),
        1,
        "idle subscription must survive past connection_deadline"
    );

    let idle_argv = if cfg!(windows) {
        vec![
            "cmd.exe".into(),
            "/d".into(),
            "/c".into(),
            "ping -n 30 127.0.0.1 >nul".into(),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()]
    };
    app.create_terminal(TerminalCreateOptions {
        name: Some("after-idle".into()),
        working_directory: None,
        columns: 80,
        rows: 24,
        argv: idle_argv,
    })
    .unwrap();
    ipc.dispatch_pending(&mut app);
    match read_event_stream(&stream, &instance_id, Duration::from_secs(2)) {
        EventStreamRead::Event { event_type, body } => {
            let event: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(event_type, "terminal_created");
            assert_eq!(event["title"], "after-idle");
        }
        EventStreamRead::Closed => panic!("idle subscription was closed by deadline"),
        EventStreamRead::Error(error) => panic!("idle subscription read failed: {error}"),
    }
    drop(stream);
    wait_for_subscriber_count(&mut ipc, &mut app, 0, "disconnect frees slot");

    for cycle in 0..MAX_SUBSCRIBERS + 4 {
        let stream = drive_client(&mut ipc, &mut app, "churn subscribe", move |instance| {
            subscribe_events(&instance, Duration::from_secs(2)).unwrap_or_else(|error| {
                panic!("cycle {cycle}: disconnected slot was not freed promptly: {error}")
            })
        });
        drop(stream);
        let deadline = Instant::now() + Duration::from_millis(800);
        while ipc.active_subscriber_count() != 0 {
            ipc.dispatch_pending(&mut app);
            app.pump_shells();
            assert!(
                Instant::now() < deadline,
                "cycle {cycle}: disconnected subscriber slot was not freed promptly"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    let mut held = Vec::new();
    for index in 0..MAX_SUBSCRIBERS {
        let stream = drive_client(&mut ipc, &mut app, "cap subscribe", move |instance| {
            subscribe_events(&instance, Duration::from_secs(2))
                .unwrap_or_else(|error| panic!("subscriber {index} below cap failed: {error}"))
        });
        held.push(stream);
    }
    assert_eq!(ipc.active_subscriber_count(), MAX_SUBSCRIBERS);
    let busy_code =
        drive_client(
            &mut ipc,
            &mut app,
            "over cap subscribe",
            |instance| match subscribe_events(&instance, Duration::from_secs(2)) {
                Ok(_) => panic!("subscriber above cap unexpectedly succeeded"),
                Err(error) => error.wire_error().map(|wire| wire.code),
            },
        );
    assert_eq!(busy_code, Some(WireErrorCode::Busy));

    let started = Instant::now();
    let (list_code, _out, list_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(list_code, 0, "{list_err}");
    let (capture_code, _capture_out, capture_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["capture", "idle"]);
    assert_eq!(capture_code, 0, "{capture_err}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "ordinary requests stalled behind attached subscribers: {:?}",
        started.elapsed()
    );

    drop(held);
    wait_for_subscriber_count(&mut ipc, &mut app, 0, "drop all subscribers");
}

#[test]
fn cli_events_no_instance_ambiguous_and_instance_prefix_selection() {
    let (_base, root) = runtime_root("app-cli-events-no-instance");
    let config = config_for(&root);
    let (code, out, err) = run_cli_with_events(&config, &["events"]);
    assert_eq!(code, EXIT_NO_INSTANCES, "{err}");
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("no running gevh instances"), "{err}");
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        0,
        "events must not create runtime artifacts or auto-start"
    );

    let (_base_multi, root_multi) = runtime_root("app-cli-events-ambiguous");
    let mut app_a = App::new();
    let mut app_b = App::new();
    let mut ipc_a = AppIpc::start_in(&root_multi).unwrap();
    let mut ipc_b = AppIpc::start_in(&root_multi).unwrap();
    let config_multi = config_for(&root_multi);
    let id_a = ipc_a.instance_id().to_string();
    let id_b = ipc_b.instance_id().to_string();
    let (code, out, err) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config_multi,
        &["events"],
    );
    assert_eq!(code, EXIT_USAGE, "{err}");
    assert!(out.is_empty());
    assert!(err.contains("ambiguous"), "{err}");
    assert!(err.contains(&id_a), "{err}");
    assert!(err.contains(&id_b), "{err}");

    let prefix_a = &id_a[..8];
    let (events_handle, events_rx) = spawn_cli(&config_multi, &["events", "--instance", prefix_a]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while ipc_a.active_subscriber_count() == 0 {
        ipc_a.dispatch_pending(&mut app_a);
        ipc_b.dispatch_pending(&mut app_b);
        assert!(
            Instant::now() < deadline,
            "prefix-selected subscribe did not register"
        );
        thread::sleep(Duration::from_millis(2));
    }
    let (stop_code, _, stop_err) = drive_cli(
        &mut [(&mut ipc_a, &mut app_a), (&mut ipc_b, &mut app_b)],
        &config_multi,
        &["server", "stop", &id_a],
    );
    assert_eq!(stop_code, 0, "{stop_err}");
    let (events_code, events_out, events_err) = events_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("prefix-selected events must finish");
    events_handle.join().unwrap();
    assert_eq!(events_code, 0, "{events_err}");
    let events = event_lines(&events_out);
    assert_eq!(events[0]["type"], "subscribed");
    assert_eq!(events[0]["instance_id"], id_a);
    assert_eq!(events.last().unwrap()["type"], "server_stopping");
    assert_eq!(events.last().unwrap()["instance_id"], id_a);
    assert!(
        ipc_b.is_active(),
        "stopping selected instance must not stop the other"
    );
    drive_cli(
        &mut [(&mut ipc_b, &mut app_b)],
        &config_multi,
        &["server", "stop"],
    );
}

fn run_cli_with_events(config: &CliConfig, args: &[&str]) -> (i32, String, String) {
    let argv: Vec<OsString> = args.iter().map(Into::into).collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_terminal_cli_with(&argv, config, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).expect("utf8 stdout"),
        String::from_utf8(err).expect("utf8 stderr"),
    )
}

#[test]
fn cli_events_concurrent_snapshot_create_has_no_gap_or_duplicate() {
    let (_base, root) = runtime_root("app-cli-events-concurrent");
    let mut app = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);
    let (events_handle, events_rx) = spawn_cli(&config, &["events"]);

    // Let the subscribe request queue in the server without dispatching it,
    // then create a terminal before the app-thread snapshot is taken.
    thread::sleep(Duration::from_millis(80));
    let concurrent = app
        .create_terminal(TerminalCreateOptions {
            name: Some("concurrent".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: if cfg!(windows) {
                vec![
                    "cmd.exe".into(),
                    "/d".into(),
                    "/c".into(),
                    "ping -n 30 127.0.0.1 >nul".into(),
                ]
            } else {
                vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()]
            },
        })
        .unwrap()
        .id;
    wait_for_subscriber_count(
        &mut ipc,
        &mut app,
        1,
        "concurrent subscription registration",
    );
    let (stop_code, _, stop_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["server", "stop"]);
    assert_eq!(stop_code, 0, "{stop_err}");
    let (events_code, events_out, events_err) = events_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("events client must finish");
    events_handle.join().unwrap();
    assert_eq!(events_code, 0, "{events_err}");
    let events = event_lines(&events_out);
    let snapshot = events[0]["terminals"].as_array().unwrap();
    let has_snapshot = snapshot
        .iter()
        .any(|terminal| terminal["title"] == "concurrent");
    let created_events: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| {
            event["type"] == "terminal_created"
                && event["terminal_id"]
                    .as_str()
                    .is_some_and(|id| id.ends_with(&format!(":{concurrent}")))
        })
        .collect();
    assert_eq!(
        created_events.len(),
        if has_snapshot { 0 } else { 1 },
        "snapshot/live must have no gap or duplicate: {events_out}"
    );
    let exited_events = events
        .iter()
        .filter(|event| {
            event["type"] == "terminal_exited"
                && event["terminal_id"]
                    .as_str()
                    .is_some_and(|id| id.ends_with(&format!(":{concurrent}")))
        })
        .count();
    assert_eq!(
        exited_events, 1,
        "server stop exits the live terminal once: {events_out}"
    );
}

#[test]
fn cli_events_natural_exit_then_dismiss_emits_exited_once_before_removed() {
    let (_base, root) = runtime_root("app-cli-events-dismiss-exited");
    let mut app = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().clone();
    let config = config_for(&root);
    let (events_handle, events_rx) = spawn_cli(&config, &["events"]);
    wait_for_subscriber_count(&mut ipc, &mut app, 1, "events subscriber registration");

    let exit_argv = if cfg!(windows) {
        vec!["cmd.exe".into(), "/d".into(), "/c".into(), "exit 7".into()]
    } else {
        vec!["/bin/sh".into(), "-c".into(), "exit 7".into()]
    };
    let target = app
        .create_terminal(TerminalCreateOptions {
            name: Some("done".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: exit_argv,
        })
        .unwrap()
        .id;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ipc.dispatch_pending(&mut app);
        app.pump_shells();
        if app
            .ws
            .shells
            .get_mut(&target)
            .is_some_and(|tab| tab.exited())
        {
            ipc.dispatch_pending(&mut app);
            break;
        }
        assert!(Instant::now() < deadline, "target never exited");
        thread::sleep(Duration::from_millis(5));
    }
    let (kill_code, _, kill_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", "done"]);
    assert_eq!(kill_code, 0, "{kill_err}");
    let (stop_code, _, stop_err) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["server", "stop"]);
    assert_eq!(stop_code, 0, "{stop_err}");
    let (events_code, events_out, events_err) = events_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("events client must finish");
    events_handle.join().unwrap();
    assert_eq!(events_code, 0, "{events_err}");
    let events = event_lines(&events_out);
    let types: Vec<&str> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "subscribed",
            "terminal_created",
            "terminal_exited",
            "terminal_removed",
            "server_stopping"
        ],
        "{events_out}"
    );
    assert_eq!(events[2]["terminal_id"], format!("{instance_id}:{target}"));
    assert_eq!(events[2]["exit_code"], 7);
    assert_eq!(events[3]["terminal_id"], format!("{instance_id}:{target}"));
    assert_eq!(events[3]["reason"], "dismissed");
}

#[test]
fn cli_events_server_dying_without_notice_exits_unavailable() {
    let (_base, root) = runtime_root("app-cli-events-dying");
    let mut app = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);
    let (events_handle, events_rx) = spawn_cli(&config, &["events"]);
    wait_for_subscriber_count(&mut ipc, &mut app, 1, "events subscriber registration");
    // Let the established client read the initial subscribed frame first.
    thread::sleep(Duration::from_millis(100));
    ipc.dispatch_pending(&mut app);
    ipc.shutdown();
    let (events_code, events_out, events_err) = events_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("events client must return when server dies");
    events_handle.join().unwrap();
    assert_eq!(events_code, EXIT_UNAVAILABLE, "{events_err}");
    assert!(
        events_out.contains("\"type\":\"subscribed\""),
        "{events_out:?}"
    );
    assert!(
        events_err.contains("without a server_stopping event"),
        "{events_err}"
    );
}

fn open_screen_stream(
    ipc: &mut AppIpc,
    app: &mut App,
    id: ShellId,
) -> (
    std::sync::Arc<dyn LocalStream>,
    InstanceId,
    serde_json::Value,
) {
    let stream = drive_client(ipc, app, "subscribe to screen", move |instance| {
        let target = QualifiedTerminalId::new(instance.instance_id().clone(), id);
        subscribe_frames(&instance, &target, Duration::from_secs(3)).unwrap()
    });
    let (stream, instance_id, first) = stream.into_parts();
    let subscribed: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(subscribed["type"], "subscribed");
    assert_eq!(subscribed["terminal"]["id"], format!("{instance_id}:{id}"));
    (stream, instance_id, subscribed)
}

fn read_screen_message(
    stream: &std::sync::Arc<dyn LocalStream>,
    instance_id: &InstanceId,
) -> serde_json::Value {
    match read_frame_stream(stream, instance_id, Duration::from_secs(2)) {
        EventStreamRead::Event { body, .. } => serde_json::from_slice(&body).unwrap(),
        EventStreamRead::Error(error) => panic!("screen read failed: {error}"),
        EventStreamRead::Closed => panic!("screen stream closed unexpectedly"),
    }
}

fn screen_text(frame: &serde_json::Value) -> Vec<String> {
    frame["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .filter(|cell| cell["wc"] == false)
                .map(|cell| cell["t"].as_str().unwrap())
                .collect::<String>()
                .trim_end_matches(' ')
                .to_owned()
        })
        .collect()
}

#[test]
fn screen_frames_share_one_initial_and_one_changed_snapshot_per_tick() {
    let (_base, root) = runtime_root("app-screen-frames-ticks");
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let a = spawn_idle_terminal(&mut app, pane, 40, 8);
    let b = spawn_idle_terminal(&mut app, pane, 40, 8);
    thread::sleep(Duration::from_millis(100));
    app.ws
        .shells
        .get_mut(&a)
        .unwrap()
        .feed("héllo 世界 e\u{301}\r\nsecond".as_bytes());
    let capture = app.capture_terminal(a).unwrap();
    let mut ipc =
        AppIpc::start_in_with_connection_deadline(&root, Duration::from_millis(200)).unwrap();

    let (one, instance, subscribed) = open_screen_stream(&mut ipc, &mut app, a);
    let initial = read_screen_message(&one, &instance);
    assert_eq!(initial["type"], "frame");
    assert_eq!(
        initial["seq"].as_u64(),
        subscribed["seq"].as_u64().map(|seq| seq + 1)
    );
    assert_eq!(initial["cols"], 40);
    assert_eq!(initial["rows"], 8);
    assert_eq!(
        initial["cursor"],
        serde_json::json!([capture.cursor.column, capture.cursor.row])
    );
    assert_eq!(
        screen_text(&initial),
        capture
            .rows
            .iter()
            .map(|row| row.text.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(ipc.produced_frames(), 1);

    let (two, _, _) = open_screen_stream(&mut ipc, &mut app, a);
    assert_eq!(read_screen_message(&two, &instance), initial);
    assert_eq!(ipc.produced_frames(), 1);
    let (other, _, _) = open_screen_stream(&mut ipc, &mut app, b);
    assert_eq!(read_screen_message(&other, &instance)["type"], "frame");
    assert_eq!(ipc.produced_frames(), 2);

    // More time than the ordinary request deadline, with many idle ticks.
    let idle_until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < idle_until {
        ipc.publish_terminal_frames(&app);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ipc.active_subscriber_count(), 3);
    assert_eq!(ipc.produced_frames(), 2);

    let tab = app.ws.shells.get_mut(&a).unwrap();
    for chunk in 0..500 {
        tab.feed(format!("\r\nchunk-{chunk}").as_bytes());
    }
    assert_eq!(ipc.produced_frames(), 2);
    ipc.publish_terminal_frames(&app);
    let changed = read_screen_message(&one, &instance);
    assert_eq!(read_screen_message(&two, &instance), changed);
    assert_eq!(
        changed["seq"].as_u64(),
        initial["seq"].as_u64().map(|seq| seq + 1)
    );
    assert!(screen_text(&changed).iter().any(|row| row == "chunk-499"));
    assert_eq!(ipc.produced_frames(), 3);
    assert!(matches!(
        read_frame_stream(&other, &instance, Duration::from_millis(40)),
        EventStreamRead::Error(crate::ipc::ClientError::Io(error)) if error.kind() == std::io::ErrorKind::TimedOut
    ));

    drop((one, two, other));
    wait_for_subscriber_count(&mut ipc, &mut app, 0, "frames disconnect");
    for _ in 0..MAX_SUBSCRIBERS + 2 {
        let (stream, _, _) = open_screen_stream(&mut ipc, &mut app, a);
        assert_eq!(read_screen_message(&stream, &instance)["type"], "frame");
        let produced = ipc.produced_frames();
        ipc.publish_terminal_frames(&app);
        assert!(matches!(
            read_frame_stream(&stream, &instance, Duration::from_millis(20)),
            EventStreamRead::Error(crate::ipc::ClientError::Io(error)) if error.kind() == std::io::ErrorKind::TimedOut
        ));
        assert_eq!(ipc.produced_frames(), produced);
        drop(stream);
        wait_for_subscriber_count(&mut ipc, &mut app, 0, "frames idle churn");
    }
}

#[test]
fn cli_frames_selection_oversize_and_no_instance_errors() {
    let (_base, root) = runtime_root("app-cli-frames-errors");
    let config = config_for(&root);
    let (code, out, err) = run_cli_with_events(&config, &["frames", "missing"]);
    assert_eq!(code, EXIT_NO_INSTANCES, "{err}");
    assert!(out.is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    let mut app = App::new();
    let mut other = App::new();
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let mut other_ipc = AppIpc::start_in(&root).unwrap();
    let id = ipc.instance_id().to_string();
    let other_id = other_ipc.instance_id().to_string();
    let (code, out, err) = drive_cli(
        &mut [(&mut ipc, &mut app), (&mut other_ipc, &mut other)],
        &config,
        &["frames", "missing"],
    );
    assert_eq!(code, EXIT_USAGE, "{err}");
    assert!(out.is_empty());
    assert!(
        err.contains("ambiguous") && err.contains(&id) && err.contains(&other_id),
        "{err}"
    );

    let (code, out, err) = drive_cli(
        &mut [(&mut ipc, &mut app), (&mut other_ipc, &mut other)],
        &config,
        &["frames", "missing", "--instance", &id[..8]],
    );
    assert_eq!(code, EXIT_STALE, "{err}");
    assert!(out.is_empty());
    assert!(
        err.contains("terminal name `missing` does not exist"),
        "{err}"
    );
    drop(other_ipc);

    let pane = app.win.layout.focus();
    let oversized = spawn_idle_terminal(&mut app, pane, 1024, 160);
    let selector = format!("{id}:{oversized}");
    let (code, out, err) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &["frames", &selector]);
    assert_eq!(code, EXIT_REQUEST, "{err}");
    assert!(out.is_empty());
    assert!(err.contains("too_large"), "{err}");
}

#[test]
fn screen_frames_stalled_writer_does_not_delay_list_or_run_during_flood() {
    let (_base, root) = runtime_root("app-screen-frames-backpressure");
    let config = config_for(&root);
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let flood = spawn_idle_terminal(&mut app, pane, 160, 48);
    let control = if cfg!(windows) {
        spawn_terminal(&mut app, pane, 80, 24, "cmd.exe", &["/d", "/q"])
    } else {
        spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &[])
    };
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let (stalled, instance, _) = open_screen_stream(&mut ipc, &mut app, flood);
    assert_eq!(read_screen_message(&stalled, &instance)["type"], "frame");
    let selector = format!("{instance}:{control}");
    let (list, list_result) = spawn_cli(&config, &["list"]);
    let (run, run_result) = spawn_cli(&config, &["run", &selector, "echo STALLED_WRITER_OK"]);
    let start = Instant::now();
    let mut produced = 0;
    while start.elapsed() < Duration::from_millis(700) {
        let tab = app.ws.shells.get_mut(&flood).unwrap();
        for _ in 0..32 {
            tab.feed(b"\r\nstreaming screen output through the emulator");
        }
        ipc.dispatch_pending(&mut app);
        ipc.publish_terminal_frames(&app);
        produced = produced.max(ipc.produced_frames());
        thread::sleep(Duration::from_millis(12));
    }
    for result in [list_result, run_result] {
        let (code, _, err) = result
            .try_recv()
            .expect("request stalled behind the frame writer");
        assert_eq!(code, 0, "{err}");
    }
    list.join().unwrap();
    run.join().unwrap();
    assert!(produced > 1, "flood did not produce a changed frame");
    assert_eq!(
        ipc.active_subscriber_count(),
        0,
        "stalled writer retained its slot"
    );
    drop(stalled);
    wait_for_capture(&mut app, control, "run during screen flood", |capture| {
        capture
            .rows
            .iter()
            .any(|row| row.text.contains("STALLED_WRITER_OK"))
    });
}

#[test]
fn cli_frames_final_screen_precedes_effective_exit() {
    let (_base, root) = runtime_root("app-cli-frames-exit");
    let config = config_for(&root);
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let shell = if cfg!(windows) {
        spawn_terminal(&mut app, pane, 80, 24, "cmd.exe", &["/d", "/q"])
    } else {
        spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &[])
    };
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let target = format!("{}:{shell}", ipc.instance_id());
    let (client, result) = spawn_cli(&config, &["frames", &target]);
    let deadline = Instant::now() + Duration::from_secs(4);
    while ipc.produced_frames() == 0 {
        ipc.dispatch_pending(&mut app);
        ipc.publish_terminal_frames(&app);
        assert!(
            Instant::now() < deadline,
            "initial frame was never produced"
        );
        thread::sleep(Duration::from_millis(2));
    }
    let command = if cfg!(windows) {
        "echo FINAL_MARKER & exit 7"
    } else {
        "printf 'FINAL_%s' MARKER; kill -KILL $$"
    };
    let (code, _, err) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", &target, command],
    );
    assert_eq!(code, 0, "{err}");
    let deadline = Instant::now() + Duration::from_secs(8);
    let (code, out, err) = loop {
        ipc.dispatch_pending(&mut app);
        ipc.publish_terminal_frames(&app);
        if let Ok(result) = result.try_recv() {
            break result;
        }
        assert!(
            Instant::now() < deadline,
            "exit did not close frames stream"
        );
        thread::sleep(Duration::from_millis(5));
    };
    client.join().unwrap();
    assert_eq!(code, 0, "{err}");
    let messages = event_lines(&out);
    assert_eq!(messages[0]["type"], "subscribed");
    assert_eq!(messages[1]["type"], "frame");
    let final_screen = &messages[messages.len() - 2];
    assert_eq!(final_screen["type"], "frame");
    assert!(screen_text(final_screen)
        .iter()
        .any(|line| line.contains("FINAL_MARKER")));
    let exited = messages.last().unwrap();
    assert_eq!(exited["type"], "terminal_exited");
    if cfg!(windows) {
        assert_eq!(exited["exit_code"], 7);
        assert!(exited["exit_signal"].is_null());
    } else {
        assert_eq!(exited["exit_code"], 137);
        assert_eq!(exited["exit_signal"], "SIGKILL (9)");
    }
    assert!(messages
        .windows(2)
        .all(|pair| pair[0]["seq"].as_u64() < pair[1]["seq"].as_u64()));
}

#[test]
fn cli_frames_graceful_and_silent_server_close() {
    for graceful in [true, false] {
        let (_base, root) = runtime_root("app-cli-frames-stop");
        let config = config_for(&root);
        let mut app = App::new();
        let pane = app.win.layout.focus();
        let id = spawn_idle_terminal(&mut app, pane, 40, 8);
        let mut ipc = AppIpc::start_in(&root).unwrap();
        let target = format!("{}:{id}", ipc.instance_id());
        let (client, result) = spawn_cli(&config, &["frames", &target]);
        let deadline = Instant::now() + Duration::from_secs(4);
        while ipc.produced_frames() == 0 {
            ipc.dispatch_pending(&mut app);
            ipc.publish_terminal_frames(&app);
            assert!(
                Instant::now() < deadline,
                "initial frame was never produced"
            );
            thread::sleep(Duration::from_millis(5));
        }
        // The abrupt case needs a fully established stream before dropping transport.
        thread::sleep(Duration::from_millis(50));
        if graceful {
            ipc.shutdown_with_app(&mut app);
        } else {
            ipc.shutdown();
        }
        let (code, out, err) = result.recv_timeout(Duration::from_secs(4)).unwrap();
        client.join().unwrap();
        let messages = event_lines(&out);
        assert_eq!(messages[0]["type"], "subscribed");
        assert_eq!(messages[1]["type"], "frame");
        if graceful {
            assert_eq!(code, 0, "{err}");
            assert_eq!(messages.last().unwrap()["type"], "server_stopping");
        } else {
            assert_eq!(code, EXIT_UNAVAILABLE, "{err}");
            assert!(err.contains("closed without"), "{err}");
        }
    }
}

fn recording_records(path: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn wait_for_recording_kind(path: &Path, what: &str, ready: impl Fn(&[serde_json::Value]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let records = recording_records(path);
        if ready(&records) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: last recording records: {records:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cli_terminal_resize_updates_geometry_and_records_resize_event() {
    let (_base, root) = runtime_root("app-cli-resize");
    let recordings = crate::temp::TestDir::new("app-cli-resize-rec");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.path().to_path_buf());
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let instance_id = ipc.instance_id().to_string();
    let config = config_for(&root);
    let sleep_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "ping -n 30 127.0.0.1 >nul"]
    } else {
        vec!["/bin/sh", "-c", "sleep 30"]
    };
    let mut args = vec![
        "new",
        "--name",
        "resize-smoke",
        "--cols",
        "40",
        "--rows",
        "10",
        "--json",
        "--",
    ];
    args.extend(sleep_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let id_text = created["id"].as_str().unwrap().to_owned();
    let id = ShellId::parse_decimal(id_text.split_once(':').unwrap().1).unwrap();
    assert_eq!(id_text, format!("{instance_id}:{id}"));
    let recording = app.ws.shells[&id].recording_path().unwrap();
    crate::pty::recording::wait_for_recording_artifacts([recording.clone()]);

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &[
            "resize",
            "resize-smoke",
            "--cols",
            "160",
            "--rows",
            "48",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let resized: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(resized["selector"], id_text);
    assert_eq!(resized["id"], id_text);
    assert_eq!(resized["previous"]["columns"], 40);
    assert_eq!(resized["previous"]["rows"], 10);
    assert_eq!(resized["dimensions"]["columns"], 160);
    assert_eq!(resized["dimensions"]["rows"], 48);
    assert_eq!(resized["new"]["columns"], 160);
    assert_eq!(resized["new"]["rows"], 48);

    let (code, stdout, stderr) =
        drive_cli(&mut [(&mut ipc, &mut app)], &config, &["list", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let listed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let terminal = listed["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|terminal| terminal["id"] == id_text)
        .expect("resized terminal listed");
    assert_eq!(terminal["dimensions"]["columns"], 160);
    assert_eq!(terminal["dimensions"]["rows"], 48);

    wait_for_recording_kind(&recording, "resize event recorded", |records| {
        records.iter().any(|record| {
            record["kind"] == "resize" && record["columns"] == 160 && record["rows"] == 48
        })
    });

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["resize", "resize-smoke", "--cols", "100", "--rows", "30"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout.lines().count(), 1, "{stdout:?}");
    assert!(stdout.contains("160x48"), "{stdout}");
    assert!(stdout.contains("100x30"), "{stdout}");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["resize", "missing-terminal", "--cols", "80", "--rows", "24"],
    );
    assert_eq!(code, EXIT_STALE, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");

    let (code, _stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["kill", "resize-smoke"],
    );
    assert_eq!(code, 0, "{stderr}");
    ipc.shutdown();
}

#[test]
fn cli_terminal_transcript_renders_recording_tail_and_exited_retained() {
    let (_base, root) = runtime_root("app-cli-transcript");
    let recordings = crate::temp::TestDir::new("app-cli-transcript-rec");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.path().to_path_buf());
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);
    let print_and_sleep: Vec<&str> = if cfg!(windows) {
        vec![
            "cmd.exe",
            "/d",
            "/c",
            "echo TRANSCRIPT_MARKER & ping -n 30 127.0.0.1 >nul",
        ]
    } else {
        vec!["/bin/sh", "-c", "printf 'TRANSCRIPT_MARKER\\n'; sleep 30"]
    };
    let mut args = vec![
        "new",
        "--name",
        "transcript-smoke",
        "--cols",
        "80",
        "--rows",
        "24",
        "--json",
        "--",
    ];
    args.extend(print_and_sleep.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let id_text = created["id"].as_str().unwrap().to_owned();
    let id = ShellId::parse_decimal(id_text.split_once(':').unwrap().1).unwrap();
    let recording = app.ws.shells[&id].recording_path().unwrap();
    crate::pty::recording::wait_for_recording_artifacts([recording.clone()]);
    pump_capture_until(
        &mut ipc,
        &mut app,
        id,
        "TRANSCRIPT_MARKER",
        "transcript fixture output",
    );
    let (code, _stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["run", "transcript-smoke", "INPUT_MARKER"],
    );
    assert_eq!(code, 0, "{stderr}");
    let (code, _stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &[
            "resize",
            "transcript-smoke",
            "--cols",
            "100",
            "--rows",
            "30",
        ],
    );
    assert_eq!(code, 0, "{stderr}");
    wait_for_recording_kind(&recording, "transcript events flushed", |records| {
        records
            .iter()
            .any(|record| record["kind"] == "output" && record["bytes"].is_string())
            && records
                .iter()
                .any(|record| record["kind"] == "input" && record["origin"] == "external")
            && records.iter().any(|record| {
                record["kind"] == "resize" && record["columns"] == 100 && record["rows"] == 30
            })
    });

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "transcript-smoke"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("TRANSCRIPT_MARKER"), "{stdout}");
    assert!(stdout.contains("[input:external] INPUT_MARKER"), "{stdout}");
    assert!(stdout.contains("[resize 100x30]"), "{stdout}");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "transcript-smoke", "--json"],
    );
    assert_eq!(code, 0, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["state"], "active");
    assert_eq!(json["complete"], false);
    assert!(json["recording_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    let records = json["records"].as_array().unwrap();
    assert!(records.iter().any(|record| {
        record["kind"] == "output"
            && record["text"]
                .as_str()
                .is_some_and(|text| text.contains("TRANSCRIPT_MARKER"))
    }));
    assert!(records.iter().any(|record| {
        record["kind"] == "input"
            && record["origin"] == "external"
            && record["text"]
                .as_str()
                .is_some_and(|text| text.contains("INPUT_MARKER"))
    }));
    assert!(records.iter().any(|record| {
        record["kind"] == "resize" && record["columns"] == 100 && record["rows"] == 30
    }));
    assert!(records.iter().all(|record| record.get("bytes").is_none()));
    assert!(!stdout.contains("\"bytes\""), "{stdout}");

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "transcript-smoke", "--tail", "1"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout.lines().count(), 2, "{stdout:?}");
    assert!(
        stdout.starts_with("[transcript truncated: showing last 1 of "),
        "{stdout}"
    );
    assert!(!stdout.contains("INPUT_MARKER"), "{stdout}");

    {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&recording)
            .unwrap();
        file.write_all(b"{\"seq\":9999,\"kind\":\"output\",\"bytes\":\"")
            .unwrap();
        file.flush().unwrap();
    }
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "transcript-smoke"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("TRANSCRIPT_MARKER"), "{stdout}");
    assert!(stdout.contains("[resize 100x30]"), "{stdout}");

    let exit_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "echo EXITED_TRANSCRIPT_MARKER"]
    } else {
        vec!["/bin/sh", "-c", "printf 'EXITED_TRANSCRIPT_MARKER\\n'"]
    };
    let mut args = vec!["new", "--name", "exited-transcript", "--json", "--"];
    args.extend(exit_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let exited: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let exited_id =
        ShellId::parse_decimal(exited["id"].as_str().unwrap().split_once(':').unwrap().1).unwrap();
    wait_for_status(
        &mut app,
        exited_id,
        TerminalStatus::Exited,
        Some("EXITED_TRANSCRIPT_MARKER"),
        "exited retained transcript fixture",
    );
    let exited_recording = app.ws.shells[&exited_id].recording_path().unwrap();
    wait_for_recording_kind(&exited_recording, "exited output flushed", |records| {
        records
            .iter()
            .any(|record| record["kind"] == "output" && record["bytes"].is_string())
    });
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "exited-transcript"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("EXITED_TRANSCRIPT_MARKER"), "{stdout}");

    for selector in ["transcript-smoke", "exited-transcript"] {
        let (code, _stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", selector]);
        assert_eq!(code, 0, "{selector}: {stderr}");
    }
    ipc.shutdown();
}

#[test]
fn cli_terminal_transcript_reports_truncation_in_plain_and_json() {
    let (_base, root) = runtime_root("app-cli-transcript-truncation");
    let recordings = crate::temp::TestDir::new("app-cli-transcript-truncation-rec");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.path().to_path_buf());
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);
    let exit_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "echo TRUNCATION_FIXTURE"]
    } else {
        vec!["/bin/sh", "-c", "printf 'TRUNCATION_FIXTURE\\n'"]
    };
    let mut args = vec!["new", "--name", "truncation-fixture", "--json", "--"];
    args.extend(exit_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let id =
        ShellId::parse_decimal(created["id"].as_str().unwrap().split_once(':').unwrap().1).unwrap();
    wait_for_status(
        &mut app,
        id,
        TerminalStatus::Exited,
        Some("TRUNCATION_FIXTURE"),
        "truncation fixture exited",
    );
    let recording = app.ws.shells[&id].recording_path().unwrap();
    wait_for_recording_kind(&recording, "truncation fixture output flushed", |records| {
        records.iter().any(|record| {
            record["kind"] == "output"
                && record["bytes"]
                    .as_str()
                    .is_some_and(|bytes| bytes.contains("VFJVTkNBVElPTl9GSVhUVVJF"))
        })
    });
    let fixture = concat!(
        "{\"seq\":1,\"timestamp_unix_ms\":1000,\"kind\":\"output\",\"bytes\":\"YWxwaGEKYmV0YQpnYW1tYQo=\"}\n",
        "{\"seq\":2,\"timestamp_unix_ms\":1001,\"kind\":\"resize\",\"columns\":90,\"rows\":20}\n"
    );
    fs::write(&recording, fixture).unwrap();

    let full_text = "alpha\nbeta\ngamma\n[resize 90x20]\n";
    let marker = "[transcript truncated: showing last 2 of 4 lines]\n";
    let tail_text = "gamma\n[resize 90x20]\n";

    for args in [
        vec!["transcript", "truncation-fixture"],
        vec!["transcript", "truncation-fixture", "--tail", "0"],
        vec!["transcript", "truncation-fixture", "--tail", "4"],
        vec!["transcript", "truncation-fixture", "--tail", "10"],
    ] {
        let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
        assert_eq!(code, 0, "{args:?}: {stderr}");
        assert_eq!(stdout, full_text, "{args:?}");
        assert!(
            !stdout.contains("transcript truncated"),
            "{args:?}: {stdout}"
        );
    }

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "truncation-fixture", "--tail", "2"],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout, format!("{marker}{tail_text}"));
    assert_eq!(stdout.lines().count(), 3, "{stdout:?}");

    for args in [
        vec!["transcript", "truncation-fixture", "--json"],
        vec!["transcript", "truncation-fixture", "--json", "--tail", "0"],
        vec!["transcript", "truncation-fixture", "--json", "--tail", "4"],
    ] {
        let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
        assert_eq!(code, 0, "{args:?}: {stderr}");
        let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(json["truncated"], false, "{args:?}: {stdout}");
        assert_eq!(json["total_lines"], 4, "{args:?}: {stdout}");
        assert_eq!(json["shown_lines"], 4, "{args:?}: {stdout}");
        let records = json["records"].as_array().unwrap();
        assert_eq!(records.len(), 2, "{args:?}: {stdout}");
        assert_eq!(records[0]["text"], "alpha\nbeta\ngamma\n");
        assert_eq!(records[1]["kind"], "resize");
    }

    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "truncation-fixture", "--json", "--tail", "2"],
    );
    assert_eq!(code, 0, "{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["truncated"], true, "{stdout}");
    assert_eq!(json["total_lines"], 4, "{stdout}");
    assert_eq!(json["shown_lines"], 2, "{stdout}");
    let records = json["records"].as_array().unwrap();
    assert_eq!(records.len(), 2, "{stdout}");
    assert_eq!(records[0]["text"], "gamma\n");
    assert_eq!(records[1]["kind"], "resize");

    let (code, _stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["kill", "truncation-fixture"],
    );
    assert_eq!(code, 0, "{stderr}");
    ipc.shutdown();
}

#[test]
fn cli_terminal_transcript_reports_missing_disabled_and_failed_distinctly() {
    let (_base, root) = runtime_root("app-cli-transcript-errors");
    let recordings = crate::temp::TestDir::new("app-cli-transcript-errors-rec");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.path().to_path_buf());
    let mut ipc = AppIpc::start_in(&root).unwrap();
    let config = config_for(&root);
    let sleep_argv: Vec<&str> = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "ping -n 30 127.0.0.1 >nul"]
    } else {
        vec!["/bin/sh", "-c", "sleep 30"]
    };

    // Missing recording metadata (spawned without a recording directory).
    let pane = app.win.layout.focus();
    let missing = spawn_idle_terminal(&mut app, pane, 80, 24);
    app.rename_shell(missing, Some("no-recording".into()))
        .unwrap();
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "no-recording"],
    );
    assert_eq!(code, EXIT_RECORDING_MISSING, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("no recording"), "{stderr}");

    // Disabled recording: both input and output capture off.
    app.set_terminal_input_recording(false);
    app.set_terminal_output_recording(false);
    let mut args = vec!["new", "--name", "disabled-recording", "--json", "--"];
    args.extend(sleep_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("disabled-recording"));
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "disabled-recording"],
    );
    assert_eq!(code, EXIT_RECORDING_DISABLED, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("disabled"), "{stderr}");
    for selector in ["no-recording", "disabled-recording"] {
        let (code, _stdout, stderr) =
            drive_cli(&mut [(&mut ipc, &mut app)], &config, &["kill", selector]);
        assert_eq!(code, 0, "{selector}: {stderr}");
    }
    ipc.shutdown();

    // Failed recording: directory creation blocked by a regular file.
    let (_base2, root2) = runtime_root("app-cli-transcript-failed");
    let blocked = crate::temp::TestDir::new("app-cli-transcript-failed-rec");
    let blocker = blocked.path().join("blocker");
    fs::write(&blocker, b"x").unwrap();
    let mut app = App::new();
    app.set_recording_directory_override(blocker.join("recordings"));
    let mut ipc = AppIpc::start_in(&root2).unwrap();
    let config = config_for(&root2);
    let mut args = vec!["new", "--name", "failed-recording", "--json", "--"];
    args.extend(sleep_argv.iter().copied());
    let (code, stdout, stderr) = drive_cli(&mut [(&mut ipc, &mut app)], &config, &args);
    assert_eq!(code, 0, "{stderr}");
    let created: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let failed_id =
        ShellId::parse_decimal(created["id"].as_str().unwrap().split_once(':').unwrap().1).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.ws.shells[&failed_id]
        .recording_status()
        .is_none_or(|status| status.state != crate::pty::recording::RecordingState::Failed)
    {
        assert!(
            Instant::now() < deadline,
            "recording never entered failed state"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let (code, stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["transcript", "failed-recording"],
    );
    assert_eq!(code, EXIT_RECORDING_FAILED, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("failed"), "{stderr}");
    let (code, _stdout, stderr) = drive_cli(
        &mut [(&mut ipc, &mut app)],
        &config,
        &["kill", "failed-recording"],
    );
    assert_eq!(code, 0, "{stderr}");
    ipc.shutdown();
}
