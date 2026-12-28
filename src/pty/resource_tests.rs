//! Focused terminal resource reservation and detached-worker containment tests.

use super::*;
use crate::pty::RecorderOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn temp_dir(label: &str) -> crate::temp::TestDir {
    crate::temp::TestDir::new(label)
}

fn spawn_with(dir: &Path, shell: &Path, command: CommandBuilder) -> io::Result<PtyTab> {
    PtyTab::spawn_command_with_recording(
        80,
        24,
        shell,
        command,
        Some(dir.to_path_buf()),
        RecorderOptions::default(),
    )
}

fn spawn_quick_tab(dir: &Path) -> io::Result<PtyTab> {
    if cfg!(windows) {
        let shell = PathBuf::from("cmd.exe");
        let mut command = CommandBuilder::new(&shell);
        command.args(["/d", "/c", "exit 0"]);
        spawn_with(dir, &shell, command)
    } else {
        let shell = PathBuf::from("/bin/sh");
        let mut command = CommandBuilder::new(&shell);
        command.args(["-c", "exit 0"]);
        spawn_with(dir, &shell, command)
    }
}

fn spawn_sleeping_tab(dir: &Path) -> io::Result<PtyTab> {
    if cfg!(windows) {
        let shell = PathBuf::from("cmd.exe");
        let mut command = CommandBuilder::new(&shell);
        command.args(["/d", "/c", "ping -n 5 127.0.0.1 >nul"]);
        spawn_with(dir, &shell, command)
    } else {
        let shell = PathBuf::from("/bin/sh");
        let mut command = CommandBuilder::new(&shell);
        command.args(["-c", "sleep 5"]);
        spawn_with(dir, &shell, command)
    }
}

fn screen_text(tab: &PtyTab) -> String {
    tab.screen_snapshot()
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

#[test]
fn normal_terminal_lifetime_holds_and_releases_reservation() {
    let scope = registry_scope(32);
    let dir = temp_dir("resources-normal");
    let mut tab = spawn_quick_tab(dir.path()).unwrap();
    let _reservation_id = tab.resource_reservation_id();
    assert_eq!(scope.snapshot().2, 1);

    let deadline = Instant::now() + Duration::from_secs(5);
    while !tab.exited() {
        assert!(Instant::now() < deadline, "quick child did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    if cfg!(windows) {
        thread::sleep(Duration::from_millis(50));
    } else {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !tab.reader_finished() {
            assert!(
                Instant::now() < deadline,
                "reader did not finish after child exit"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    // The input writer remains alive waiting for terminal close, so the
    // reservation stays occupied while the terminal resource still exists.
    assert_eq!(scope.snapshot(), (0, 0, 1));
    drop(tab);
    assert!(
        scope.wait_for_empty(Duration::from_secs(3)),
        "termination did not release reservation: {:?}",
        scope.snapshot()
    );
    assert_eq!(scope.snapshot(), (0, 0, 0));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn writer_thread_spawn_failure_releases_reservation() {
    let scope = registry_scope(32);
    let dir = temp_dir("resources-writer-spawn");
    fail_next_input_writer_spawn();
    let error = spawn_quick_tab(dir.path())
        .err()
        .expect("injected writer spawn failure must fail terminal spawn");
    assert!(
        error
            .to_string()
            .contains("injected input writer thread spawn failure"),
        "{error}"
    );
    assert_eq!(scope.snapshot(), (0, 0, 0));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn reader_thread_spawn_failure_releases_reservation() {
    let scope = registry_scope(32);
    let dir = temp_dir("resources-reader-spawn");
    fail_next_reader_spawn();
    let error = spawn_quick_tab(dir.path())
        .err()
        .expect("injected reader spawn failure must fail terminal spawn");
    assert!(
        error
            .to_string()
            .contains("injected reader thread spawn failure"),
        "{error}"
    );
    assert!(
        scope.wait_for_empty(Duration::from_secs(2)),
        "reader spawn rollback leaked reservation: {:?}",
        scope.snapshot()
    );
    assert_eq!(scope.snapshot(), (0, 0, 0));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn partial_startup_failure_after_writer_start_releases_reservation() {
    let scope = registry_scope(32);
    let dir = temp_dir("resources-child-spawn");
    let shell = PathBuf::from("definitely-missing-gevh-terminal-shell");
    let command = CommandBuilder::new(&shell);
    let error = spawn_with(dir.path(), &shell, command)
        .err()
        .expect("missing child executable must fail spawn");
    assert!(!error.to_string().is_empty());
    assert!(
        scope.wait_for_empty(Duration::from_secs(2)),
        "partial startup rollback leaked reservation: {:?}",
        scope.snapshot()
    );
    assert_eq!(scope.snapshot(), (0, 0, 0));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn terminal_creation_rejected_at_resource_limit_and_recovers_after_release() {
    let scope = registry_scope(1);
    let dir = temp_dir("resources-limit");
    let first = spawn_sleeping_tab(dir.path()).unwrap();
    assert_eq!(scope.snapshot().2, 1);
    let error = spawn_sleeping_tab(dir.path())
        .err()
        .expect("resource limit must reject another terminal");
    let message = error.to_string();
    assert!(
        message.contains("terminal resource limit reached"),
        "{message}"
    );
    assert!(message.contains("1/1"), "{message}");
    assert!(message.contains("readers or input writers"), "{message}");
    drop(first);
    assert!(
        scope.wait_for_empty(Duration::from_secs(3)),
        "termination did not release reservation: {:?}",
        scope.snapshot()
    );
    let second = spawn_sleeping_tab(dir.path()).unwrap();
    assert_eq!(scope.snapshot().2, 1);
    drop(second);
    assert!(scope.wait_for_empty(Duration::from_secs(3)));
    let _ = std::fs::remove_dir_all(dir.path());
}

#[test]
fn detached_reader_retains_reservation_until_descendant_exits() {
    if cfg!(windows) {
        return;
    }
    let scope = registry_scope(32);
    let dir = temp_dir("resources-detached-reader");
    let shell = PathBuf::from("/bin/sh");
    let mut command = CommandBuilder::new(&shell);
    command.args(["-c", "(trap '' HUP; sleep 3) & echo READY; exit 0"]);
    let mut tab = spawn_with(dir.path(), &shell, command).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        tab.pump();
        if screen_text(&tab).contains("READY") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "descendant fixture did not start: {}",
            screen_text(&tab)
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(scope.snapshot().2, 1);
    let reader_was_finished_before_drop = tab.reader_finished();
    let snapshot_before_drop = scope.snapshot();
    let started = Instant::now();
    drop(tab);
    let termination = started.elapsed();
    assert!(
        termination < Duration::from_secs(3),
        "termination blocked behind detached reader for {termination:?}"
    );
    // Platform requirement, verified by probe on Linux: when the PTY session
    // leader exits, the kernel hangs up the terminal and master reads return
    // EIO even while a descendant still holds the slave open, so the reader
    // thread legitimately ends at leader exit and releases the reservation.
    // The retention assertions below therefore apply to non-Linux Unix
    // (e.g. macOS), where master reads block until every slave descriptor
    // closes. Linux still asserts prompt, bounded release below.
    if cfg!(not(target_os = "linux")) {
        assert_eq!(
            scope.snapshot().2,
            1,
            "detached reader must keep the reservation occupied after workspace removal (reader_finished_before_drop={reader_was_finished_before_drop}, before={snapshot_before_drop:?}, after={:?}, termination={termination:?})",
            scope.snapshot()
        );
        assert_eq!(
            scope.snapshot().0,
            1,
            "detached reader must be visible as pending shutdown (reader_finished_before_drop={reader_was_finished_before_drop}, before={snapshot_before_drop:?}, after={:?}, termination={termination:?})",
            scope.snapshot()
        );
    }
    assert!(
        scope.wait_for_empty(Duration::from_secs(10)),
        "detached reader did not eventually release reservation: {:?}",
        scope.snapshot()
    );
    assert_eq!(scope.snapshot(), (0, 0, 0));
    let _ = std::fs::remove_dir_all(dir.path());
}
