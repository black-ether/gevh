//! Transport-neutral terminal discovery and screen capture operations.

use super::*;
use crate::pty::{PtyTab, RecorderOptions, TextCaptureError};
use portable_pty::CommandBuilder;
use std::path::Path;
use std::time::{Duration, Instant};

fn spawn_terminal(
    app: &mut App,
    pane: crate::bsp::PaneId,
    cols: u16,
    rows: u16,
    shell: &str,
    args: &[&str],
) -> ShellId {
    let mut command = CommandBuilder::new(shell);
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

fn capture_text(capture: &TerminalCapture) -> String {
    capture
        .rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn summary<'a>(terminals: &'a [TerminalSummary], id: ShellId) -> &'a TerminalSummary {
    terminals
        .iter()
        .find(|terminal| terminal.id == id)
        .unwrap_or_else(|| panic!("terminal {id} missing from {terminals:?}"))
}

fn snapshot_rows(tab: &PtyTab) -> Vec<String> {
    tab.screen_snapshot()
        .lines
        .iter()
        .map(|line| {
            let mut row = String::new();
            for cell in line {
                if cell.wide_cont {
                    continue;
                }
                row.push_str(&cell.text);
            }
            row.trim_end().to_owned()
        })
        .collect()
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
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn list_and_capture_cover_resources_and_hide_pending_reservations() {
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
    let exited_marker = "EXITED_MARKER";
    let exited = spawn_exit_terminal(&mut app, second_pane, exited_marker);
    let unavailable = app.insert_missing_shell(
        second_pane,
        std::path::PathBuf::from("missing-shell"),
        "could not start".into(),
    );
    let pending = app.reserve_shell_id();
    app.win
        .pending_shells
        .insert(pending, PendingShell::default());
    assert!(app.shell_resource_exists(pending));

    let exited_capture = wait_for_capture(&mut app, exited, "exited terminal retained", |cap| {
        cap.terminal.status == TerminalStatus::Exited && capture_text(cap).contains(exited_marker)
    });
    assert_eq!(exited_capture.terminal.id, exited);

    let terminals = app.list_terminals();
    assert_eq!(terminals.len(), 5, "{terminals:?}");
    assert_eq!(
        terminals
            .iter()
            .filter(|terminal| terminal.id == shared)
            .count(),
        1,
        "shared resource is listed once"
    );
    assert!(!terminals.iter().any(|terminal| terminal.id == pending));
    assert_eq!(
        app.capture_terminal(pending),
        Err(TerminalAccessError::UnknownTerminal { id: pending })
    );
    assert_eq!(
        terminals
            .iter()
            .map(|terminal| terminal.id)
            .collect::<Vec<_>>(),
        {
            let mut ids = vec![running, detached, shared, exited, unavailable];
            ids.sort();
            ids
        }
    );

    let running_summary = summary(&terminals, running);
    assert_eq!(running_summary.title, "Build");
    assert_eq!(running_summary.status, TerminalStatus::Running);
    assert_eq!(
        running_summary.dimensions,
        Some(TerminalDimensions {
            columns: 80,
            rows: 24
        })
    );
    assert_eq!(
        running_summary.placement,
        TerminalPlacement::Attached { placements: 1 }
    );

    let detached_summary = summary(&terminals, detached);
    assert_eq!(detached_summary.status, TerminalStatus::Running);
    assert_eq!(detached_summary.placement, TerminalPlacement::Detached);
    let detached_capture = app.capture_terminal(detached).unwrap();
    assert_eq!(
        detached_capture.terminal.placement,
        TerminalPlacement::Detached
    );
    assert_eq!(detached_capture.rows.len(), 20);
    assert_eq!(
        app.list_terminals()
            .iter()
            .find(|terminal| terminal.id == detached)
            .unwrap()
            .placement,
        TerminalPlacement::Detached
    );

    let shared_summary = summary(&terminals, shared);
    assert_eq!(shared_summary.status, TerminalStatus::Running);
    assert_eq!(
        shared_summary.placement,
        TerminalPlacement::Attached { placements: 2 }
    );
    let shared_capture = app.capture_terminal(shared).unwrap();
    assert_eq!(
        shared_capture.terminal.placement,
        TerminalPlacement::Attached { placements: 2 }
    );

    let exited_summary = summary(&terminals, exited);
    assert_eq!(exited_summary.status, TerminalStatus::Exited);
    assert_eq!(
        exited_summary.placement,
        TerminalPlacement::Attached { placements: 1 }
    );
    assert_eq!(exited_capture.terminal.status, TerminalStatus::Exited);

    let unavailable_summary = summary(&terminals, unavailable);
    assert_eq!(unavailable_summary.status, TerminalStatus::Unavailable);
    assert_eq!(
        unavailable_summary.title,
        crate::shell::label(Path::new("missing-shell")).into_owned()
    );
    assert_eq!(unavailable_summary.dimensions, None);
    assert_eq!(
        unavailable_summary.placement,
        TerminalPlacement::Attached { placements: 1 }
    );
    assert_eq!(
        app.capture_terminal(unavailable),
        Err(TerminalAccessError::UnavailableTerminal { id: unavailable })
    );

    app.terminate_terminal(running);
    let after_close = app.list_terminals();
    assert!(!after_close.iter().any(|terminal| terminal.id == running));
    assert_eq!(
        app.capture_terminal(running),
        Err(TerminalAccessError::UnknownTerminal { id: running })
    );
}

#[test]
fn resource_names_are_unique_across_categories_and_conflicting_renames_fail() {
    let mut app = App::new();
    let first_pane = app.win.layout.focus();
    let second_pane = app
        .split_focused_layout(crate::bsp::Dir::Horizontal, 0.5)
        .expect("split layout");

    let first = spawn_idle_terminal(&mut app, first_pane, 80, 24);
    let base = app.shell_default_title(first).unwrap();
    assert_eq!(app.terminal_title(first).as_deref(), Some(base.as_str()));
    let second = spawn_idle_terminal(&mut app, first_pane, 80, 24);
    assert_eq!(
        app.terminal_title(second),
        Some(format!("{base}-2")),
        "same shell gets the first unique suffix"
    );
    let third = spawn_idle_terminal(&mut app, second_pane, 80, 24);
    assert_eq!(app.terminal_title(third), Some(format!("{base}-3")));
    assert!(app.detach_terminal(first_pane, second));
    assert_eq!(
        app.terminal_title(second),
        Some(format!("{base}-2")),
        "detaching does not change or release the resource name"
    );

    let exited = spawn_exit_terminal(&mut app, second_pane, "NAME_EXIT_MARKER");
    wait_for_capture(&mut app, exited, "exited name resource", |capture| {
        capture.terminal.status == TerminalStatus::Exited
            && capture.terminal.title == format!("{base}-4")
    });
    let missing_one = app.insert_missing_shell(
        second_pane,
        std::path::PathBuf::from("missing-name"),
        "could not start".into(),
    );
    let missing_two = app.insert_missing_shell(
        second_pane,
        std::path::PathBuf::from("missing-name"),
        "could not start".into(),
    );
    let missing_three = app.insert_missing_shell(
        second_pane,
        std::path::PathBuf::from("missing-name"),
        "could not start".into(),
    );
    assert_eq!(
        app.terminal_title(missing_one).as_deref(),
        Some("missing-name unavailable")
    );
    assert_eq!(
        app.terminal_title(missing_two).as_deref(),
        Some("missing-name-2 unavailable")
    );
    assert_eq!(
        app.terminal_title(missing_three).as_deref(),
        Some("missing-name-3 unavailable")
    );

    app.rename_shell(first, Some("Shared Name".into())).unwrap();
    for other in [second, third, exited, missing_one] {
        let before = app.terminal_title(other).unwrap();
        assert!(
            app.rename_shell(other, Some("Shared Name".into())).is_err(),
            "conflicting rename must be rejected for {other}"
        );
        assert_eq!(app.terminal_title(other).unwrap(), before);
    }
    // Renaming a resource to its own current name is not a conflict.
    app.rename_shell(first, Some("Shared Name".into())).unwrap();

    // Shared placements reference one resource and therefore retain one name.
    let shared = {
        let tab = app.spawn_shell(&crate::shell::executable()).unwrap();
        app.insert_shared_shell(tab)
    };
    app.rename_shell(shared, Some("Shared Resource".into()))
        .unwrap();
    assert_eq!(
        app.win
            .tabs
            .values()
            .flat_map(|strip| strip.tabs().iter())
            .filter(|tab| tab.kind() == TabKind::Shell(shared))
            .count(),
        2
    );
    assert_eq!(
        app.terminal_title(shared).as_deref(),
        Some("Shared Resource")
    );
    assert!(app
        .rename_shell(third, Some("Shared Resource".into()))
        .is_err());

    // Clearing a name assigns a unique default without colliding.
    app.rename_shell(second, None).unwrap();
    assert_eq!(app.terminal_title(second).as_deref(), Some(base.as_str()));
    let listed = app.list_terminals();
    let names: std::collections::HashSet<_> = listed
        .iter()
        .map(|terminal| terminal.title.clone())
        .collect();
    assert_eq!(
        names.len(),
        listed.len(),
        "all resource names unique: {listed:?}"
    );
    let active: std::collections::HashSet<_> = listed
        .iter()
        .filter(|terminal| terminal.status != TerminalStatus::Unavailable)
        .map(|terminal| terminal.id)
        .collect();
    assert_eq!(active.len(), 5);
}

#[test]
fn capture_preserves_live_screen_independent_of_scrollback_selection_dimensions_and_placement() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 40, 8);
    let (live_rows, live_cursor, dimensions, selection_before) = {
        let tab = app.ws.shells.get_mut(&id).unwrap();
        for line in 1..=40 {
            tab.feed(format!("L{line:03}\r\n").as_bytes());
        }
        let live_rows = snapshot_rows(tab);
        let live_cursor = tab.screen_snapshot().cursor.expect("live cursor");
        assert_eq!(live_rows.first().map(String::as_str), Some("L034"));
        assert_eq!(live_rows.get(7).map(String::as_str), Some(""));

        tab.scroll_to(4);
        assert_eq!(tab.screen_snapshot().scrollback, 4);
        tab.begin_selection(0, 0);
        tab.extend_selection(0, 3);
        assert!(tab.finish_selection());
        let selection_before = tab.selection_text().expect("selection text");
        (live_rows, live_cursor, tab.dimensions(), selection_before)
    };
    assert_ne!(
        snapshot_rows(&app.ws.shells[&id])[0],
        live_rows[0],
        "human viewport is scrolled into history"
    );

    let capture = app.capture_terminal(id).expect("capture succeeds");
    assert_eq!(
        capture
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>(),
        live_rows.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(
        capture.terminal.dimensions,
        Some(TerminalDimensions {
            columns: dimensions.0,
            rows: dimensions.1
        })
    );
    assert_eq!(
        (
            capture.cursor.column,
            capture.cursor.row,
            capture.cursor.visible
        ),
        (live_cursor.0, live_cursor.1, true)
    );
    assert!(!capture.alternate);
    assert_eq!(capture.terminal.status, TerminalStatus::Running);
    assert_eq!(
        capture.terminal.placement,
        TerminalPlacement::Attached { placements: 1 }
    );

    let tab = &app.ws.shells[&id];
    assert_eq!(tab.dimensions(), dimensions);
    assert_eq!(tab.screen_snapshot().scrollback, 4);
    assert_eq!(
        tab.selection_text().as_deref(),
        Some(selection_before.as_str())
    );
    assert!(tab.has_selection_state());
    assert!(app.tab_is_open(pane, pane::Kind::Shell(id)));
    assert_eq!(
        app.list_terminals()
            .iter()
            .find(|terminal| terminal.id == id)
            .unwrap()
            .placement,
        TerminalPlacement::Attached { placements: 1 }
    );
}

#[test]
fn capture_while_pty_output_is_arriving_is_coherent_and_does_not_stall_output() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = if cfg!(windows) {
        spawn_terminal(
            &mut app,
            pane,
            80,
            24,
            "cmd.exe",
            &[
                "/d",
                "/c",
                "echo STREAM_1 & ping -n 2 127.0.0.1 >nul & echo STREAM_2 & ping -n 2 127.0.0.1 >nul & echo STREAM_3",
            ],
        )
    } else {
        spawn_terminal(
            &mut app,
            pane,
            80,
            24,
            "/bin/sh",
            &[
                "-c",
                r#"printf 'STREAM_1\n'; sleep 0.2; printf 'STREAM_2\n'; sleep 0.2; printf 'STREAM_3\n'"#,
            ],
        )
    };

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut captures = 0usize;
    let mut saw_partial_running = false;
    let final_capture = loop {
        app.pump_shells();
        let capture = app.capture_terminal(id).expect("streaming capture");
        assert_eq!(capture.rows.len(), 24);
        assert_eq!(
            capture.terminal.dimensions,
            Some(TerminalDimensions {
                columns: 80,
                rows: 24
            })
        );
        let text = capture_text(&capture);
        if capture.terminal.status == TerminalStatus::Running
            && text.contains("STREAM_1")
            && !text.contains("STREAM_3")
        {
            saw_partial_running = true;
        }
        captures += 1;
        if capture.terminal.status == TerminalStatus::Exited && text.contains("STREAM_3") {
            break capture;
        }
        assert!(
            Instant::now() < deadline,
            "streaming output never completed; last capture: {capture:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(captures > 1, "capture did not overlap arriving output");
    assert!(
        saw_partial_running,
        "capture never observed a running partial screen"
    );
    let text = capture_text(&final_capture);
    assert!(
        text.contains("STREAM_1") && text.contains("STREAM_2") && text.contains("STREAM_3"),
        "PTY output was lost while capturing: {text}"
    );
    assert_eq!(final_capture.terminal.status, TerminalStatus::Exited);
}

#[test]
fn capture_errors_preserve_terminal_identity_and_limits() {
    let mut app = App::new();
    let id = app.reserve_shell_id();
    assert_eq!(
        super::terminal_access::capture_error(id, TextCaptureError::EmulatorUnavailable),
        TerminalAccessError::EmulatorUnavailable { id }
    );
    assert_eq!(
        super::terminal_access::capture_error(
            id,
            TextCaptureError::GeometryLimit {
                columns: 10,
                rows: 5,
                max_columns: 8,
                max_rows: 4,
            }
        ),
        TerminalAccessError::CaptureGeometryLimit {
            id,
            columns: 10,
            rows: 5,
            max_columns: 8,
            max_rows: 4,
        }
    );
    assert_eq!(
        super::terminal_access::capture_error(
            id,
            TextCaptureError::CellLimitExceeded {
                columns: 10,
                rows: 5,
                cells: 50,
                max_cells: 32,
            }
        ),
        TerminalAccessError::CaptureWorkLimit {
            id,
            columns: 10,
            rows: 5,
            cells: 50,
            max_cells: 32,
        }
    );
    assert_eq!(
        super::terminal_access::capture_error(
            id,
            TextCaptureError::TextLimitExceeded { limit_bytes: 64 }
        ),
        TerminalAccessError::CaptureTextLimit {
            id,
            limit_bytes: 64,
        }
    );
    assert_eq!(
        super::terminal_access::capture_error(
            id,
            TextCaptureError::AllocationFailed {
                requested_bytes: 12
            }
        ),
        TerminalAccessError::CaptureAllocationFailed {
            id,
            requested_bytes: 12,
        }
    );
}

#[test]
fn capture_running_terminal_tracks_progress_alternate_screen_and_resizing() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 40, 8);

    {
        let tab = app.ws.shells.get_mut(&id).unwrap();
        tab.feed(b"working 10%");
        tab.feed(b"\rworking 55%");
        tab.feed(b"\rworking 100%\x1b[K");
    }
    let progress = app.capture_terminal(id).unwrap();
    assert_eq!(progress.terminal.status, TerminalStatus::Running);
    assert_eq!(progress.rows[0].text, "working 100%");
    assert!(!progress.alternate);

    {
        let tab = app.ws.shells.get_mut(&id).unwrap();
        tab.feed(b"\x1b[?1049h\x1b[HALT VIEW");
    }
    let alternate = app.capture_terminal(id).unwrap();
    assert!(alternate.alternate);
    assert!(capture_text(&alternate).contains("ALT VIEW"));

    {
        let tab = app.ws.shells.get_mut(&id).unwrap();
        tab.feed(b"\x1b[?1049l");
    }
    let restored = app.capture_terminal(id).unwrap();
    assert!(!restored.alternate);
    assert_eq!(restored.rows[0].text, "working 100%");

    app.ws.shells.get_mut(&id).unwrap().resize(50, 10);
    let resized = app.capture_terminal(id).unwrap();
    assert_eq!(
        resized.terminal.dimensions,
        Some(TerminalDimensions {
            columns: 50,
            rows: 10
        })
    );
    assert_eq!(resized.rows.len(), 10);
    assert_eq!(resized.terminal.status, TerminalStatus::Running);
    assert_eq!(
        resized.terminal.placement,
        TerminalPlacement::Attached { placements: 1 }
    );
}

#[test]
fn list_and_capture_report_the_same_effective_dimensions_at_one_column() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 1, 4);
    let listed = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == id)
        .expect("terminal listed");
    let captured = app.capture_terminal(id).expect("capture succeeds");
    assert_eq!(
        listed.dimensions,
        Some(TerminalDimensions {
            columns: 2,
            rows: 4
        })
    );
    assert_eq!(listed.dimensions, captured.terminal.dimensions);
    assert_eq!(captured.rows.len(), 4);

    app.ws.shells.get_mut(&id).unwrap().resize(1, 3);
    let listed = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == id)
        .expect("terminal listed after resize");
    let captured = app
        .capture_terminal(id)
        .expect("capture succeeds after resize");
    assert_eq!(
        listed.dimensions,
        Some(TerminalDimensions {
            columns: 2,
            rows: 3
        })
    );
    assert_eq!(listed.dimensions, captured.terminal.dimensions);
    assert_eq!(captured.rows.len(), 3);
}

#[test]
fn terminal_names_reject_control_and_selector_collision_syntax() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let id = spawn_idle_terminal(&mut app, pane, 80, 24);
    let original = app.terminal_title(id).unwrap();
    for invalid in [
        "",
        "   ",
        "bad\tname",
        "bad\nname",
        "bad\u{1b}name",
        "bad\u{7f}name",
        "123",
        "0",
        "deadbeef:123",
        "a:b",
        "Build: stage",
        "-dash",
    ] {
        let error = app
            .rename_shell(id, Some(invalid.into()))
            .expect_err(&format!("invalid name {invalid:?} must be rejected"));
        assert!(!error.is_empty());
        assert_eq!(app.terminal_title(id).as_deref(), Some(original.as_str()));
    }
    for valid in ["Build shell 2", "Web API", "雪 terminal", "bash-2"] {
        app.rename_shell(id, Some(valid.into())).unwrap();
        assert_eq!(app.terminal_title(id).as_deref(), Some(valid));
        app.rename_shell(id, Some(original.clone())).unwrap();
    }
}

fn wait_input_outcome(pending: &PendingTerminalInput, what: &str) -> TerminalInputOutcome {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(outcome) = pending.outcome() {
            return outcome;
        }
        assert!(Instant::now() < deadline, "{what}: no input outcome");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn spawn_reading_terminal(app: &mut App, pane: crate::bsp::PaneId) -> ShellId {
    if cfg!(windows) {
        spawn_terminal(
            app,
            pane,
            80,
            24,
            "cmd.exe",
            &["/d", "/c", "findstr /r /c:.*"],
        )
    } else {
        spawn_terminal(app, pane, 80, 24, "/bin/sh", &["-c", "cat"])
    }
}

#[test]
fn input_controls_active_detached_hidden_and_rejects_unavailable_targets() {
    let mut app = App::new();
    app.choose_layout(0);
    let pane = app.win.layout.focus();
    let id = spawn_reading_terminal(&mut app, pane);

    let pending = app
        .start_terminal_input(
            id,
            TerminalInputAction::Run {
                text: "ACTIVE_MARKER".into(),
            },
        )
        .unwrap();
    assert_eq!(
        wait_input_outcome(&pending, "active run"),
        TerminalInputOutcome::Confirmed { bytes: 14 }
    );
    let pending = app
        .start_terminal_input(
            id,
            TerminalInputAction::Key {
                key: TerminalKey::Enter,
            },
        )
        .unwrap();
    assert_eq!(
        wait_input_outcome(&pending, "active key"),
        TerminalInputOutcome::Confirmed { bytes: 1 }
    );
    wait_for_capture(&mut app, id, "active input", |capture| {
        capture_text(capture).contains("ACTIVE_MARKER")
    });
    let rejected = app
        .start_terminal_input(
            id,
            TerminalInputAction::Send {
                text: "bad\x03text".into(),
            },
        )
        .err()
        .expect("control character text must be rejected");
    assert!(
        matches!(rejected, TerminalAccessError::InputRejected { .. }),
        "{rejected:?}"
    );

    assert!(app.detach_terminal(pane, id));
    let pending = app
        .start_terminal_input(
            id,
            TerminalInputAction::Run {
                text: "DETACHED_MARKER".into(),
            },
        )
        .unwrap();
    assert!(matches!(
        wait_input_outcome(&pending, "detached input"),
        TerminalInputOutcome::Confirmed { .. }
    ));
    wait_for_capture(&mut app, id, "detached input", |capture| {
        capture_text(capture).contains("DETACHED_MARKER")
    });
    assert_eq!(
        app.list_terminals()
            .into_iter()
            .find(|terminal| terminal.id == id)
            .unwrap()
            .placement,
        TerminalPlacement::Detached
    );
    assert!(app.attach_terminal(id));

    app.choose_layout(1);
    assert_eq!(
        app.list_terminals()
            .into_iter()
            .find(|terminal| terminal.id == id)
            .unwrap()
            .placement,
        TerminalPlacement::Attached { placements: 1 },
        "inactive layout placement still names the terminal"
    );
    let pending = app
        .start_terminal_input(
            id,
            TerminalInputAction::Run {
                text: "HIDDEN_MARKER".into(),
            },
        )
        .unwrap();
    assert!(matches!(
        wait_input_outcome(&pending, "hidden input"),
        TerminalInputOutcome::Confirmed { .. }
    ));
    wait_for_capture(&mut app, id, "hidden input", |capture| {
        capture_text(capture).contains("HIDDEN_MARKER")
    });
    app.choose_layout(0);
    let restored = wait_for_capture(&mut app, id, "restored hidden terminal", |capture| {
        capture_text(capture).contains("HIDDEN_MARKER")
    });
    assert_eq!(restored.terminal.id, id);

    let exited = spawn_exit_terminal(&mut app, pane, "INPUT_EXITED");
    wait_for_capture(&mut app, exited, "exited before input", |capture| {
        capture.terminal.status == TerminalStatus::Exited
    });
    assert_eq!(
        app.start_terminal_input(exited, TerminalInputAction::Send { text: "no".into() })
            .err(),
        Some(TerminalAccessError::ExitedTerminal { id: exited })
    );
    let unavailable = app.insert_missing_shell(
        pane,
        std::path::PathBuf::from("missing-input-shell"),
        "could not start".into(),
    );
    assert_eq!(
        app.start_terminal_input(unavailable, TerminalInputAction::Send { text: "no".into() })
            .err(),
        Some(TerminalAccessError::UnavailableTerminal { id: unavailable })
    );
    let pending_id = app.reserve_shell_id();
    assert_eq!(
        app.start_terminal_input(pending_id, TerminalInputAction::Send { text: "no".into() })
            .err(),
        Some(TerminalAccessError::UnknownTerminal { id: pending_id })
    );
}

fn direct_sleep_argv() -> Vec<String> {
    if cfg!(windows) {
        vec![
            "cmd.exe".into(),
            "/d".into(),
            "/c".into(),
            "ping -n 30 127.0.0.1 >nul".into(),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()]
    }
}

fn direct_print_cwd_and_sleep_argv() -> Vec<String> {
    if cfg!(windows) {
        vec![
            "cmd.exe".into(),
            "/d".into(),
            "/c".into(),
            "cd & ping -n 30 127.0.0.1 >nul".into(),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), "pwd; sleep 30".into()]
    }
}

fn direct_exit_argv(marker: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![
            "cmd.exe".into(),
            "/d".into(),
            "/c".into(),
            format!("echo {marker}"),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), format!("printf {marker}")]
    }
}

fn count_entries(path: &Path) -> usize {
    std::fs::read_dir(path)
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[test]
fn external_creation_is_detached_with_requested_name_geometry_cwd_and_recording() {
    let dir = crate::temp::TestDir::new("external-create");
    let cwd = dir.path().join("cwd-marker-name");
    std::fs::create_dir_all(&cwd).unwrap();
    let recordings = dir.path().join("recordings");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.clone());
    let focus = app.win.layout.focus();
    let creation = app
        .create_terminal(TerminalCreateOptions {
            name: Some("External Smoke".into()),
            working_directory: Some(cwd.clone()),
            columns: 120,
            rows: 40,
            argv: direct_print_cwd_and_sleep_argv(),
        })
        .unwrap();
    assert_eq!(creation.name, "External Smoke");
    assert_eq!(app.win.layout.focus(), focus);
    assert_eq!(app.detached_terminals(), vec![creation.id]);
    assert_eq!(app.detached_count(), 1);
    assert!(!app.shell_placed(creation.id));
    let summary = app
        .list_terminals()
        .into_iter()
        .find(|terminal| terminal.id == creation.id)
        .expect("created terminal listed");
    assert_eq!(summary.title, "External Smoke");
    assert_eq!(summary.status, TerminalStatus::Running);
    assert_eq!(
        summary.dimensions,
        Some(TerminalDimensions {
            columns: 120,
            rows: 40
        })
    );
    assert_eq!(summary.placement, TerminalPlacement::Detached);
    let tab = &app.ws.shells[&creation.id];
    assert_eq!(tab.dimensions(), (120, 40));
    assert_eq!(
        tab.options().working_directory.as_deref(),
        Some(cwd.as_path())
    );
    let expected_program = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    assert_eq!(tab.shell_path(), Path::new(expected_program));
    assert!(tab.recording_path().unwrap().starts_with(&recordings));
    let recording_path = tab.recording_path().unwrap();
    wait_for_capture(
        &mut app,
        creation.id,
        "external shell cwd output",
        |capture| capture_text(capture).contains("cwd-marker-name"),
    );

    let options = app.ws.shells[&creation.id].options().clone();
    assert_eq!(options.args, direct_print_cwd_and_sleep_argv()[1..]);
    assert_eq!(
        app.create_terminal(TerminalCreateOptions {
            name: Some("External Smoke".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        }),
        Err(TerminalAccessError::NameConflict {
            name: "External Smoke".into()
        })
    );

    app.kill_terminal(creation.id).unwrap();
    assert!(app.list_terminals().is_empty());
    let records: Vec<serde_json::Value> = std::fs::read_to_string(&recording_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let start = &records[0];
    assert_eq!(start["kind"], "terminal_start");
    assert_eq!(start["initial_columns"], 120);
    assert_eq!(start["initial_rows"], 40);
    assert!(start["working_directory"]
        .as_str()
        .unwrap()
        .ends_with("cwd-marker-name"));
    assert_eq!(
        start["shell"]["path"],
        if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }
    );
    assert_eq!(
        start["shell"]["argv"],
        serde_json::json!(direct_print_cwd_and_sleep_argv())
    );
    assert_eq!(records.last().unwrap()["complete"], true);
}

#[test]
fn external_creation_validates_and_leaves_nothing_on_spawn_failure() {
    let dir = crate::temp::TestDir::new("external-fail");
    let recordings = dir.path().join("recordings");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.clone());
    let existing = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Taken".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        })
        .unwrap();
    let shells_before = app.ws.shells.len();
    for invalid in ["", "123", "a:b", "-dash", "bad\tname"] {
        assert!(
            matches!(
                app.create_terminal(TerminalCreateOptions {
                    name: Some(invalid.into()),
                    working_directory: None,
                    columns: 80,
                    rows: 24,
                    argv: direct_sleep_argv(),
                }),
                Err(TerminalAccessError::InvalidName { .. })
            ),
            "invalid name accepted: {invalid:?}"
        );
    }
    assert!(matches!(
        app.create_terminal(TerminalCreateOptions {
            name: Some("Taken".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        }),
        Err(TerminalAccessError::NameConflict { .. })
    ));
    assert!(matches!(
        app.create_terminal(TerminalCreateOptions {
            name: Some("Bad Cwd".into()),
            working_directory: Some(dir.path().join("does-not-exist")),
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        }),
        Err(TerminalAccessError::InvalidWorkingDirectory { .. })
    ));
    for (columns, rows) in [(0, 24), (80, 0), (4097, 24), (80, 2049), (4096, 513)] {
        assert!(matches!(
            app.create_terminal(TerminalCreateOptions {
                name: Some("Bad Geometry".into()),
                working_directory: None,
                columns,
                rows,
                argv: direct_sleep_argv(),
            }),
            Err(TerminalAccessError::InvalidGeometry { .. })
        ));
    }
    assert_eq!(app.ws.shells.len(), shells_before);
    assert!(app.ws.missing_shells.is_empty());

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
    let managed_before = count_entries(&managed);
    let recordings_before = count_entries(&recordings);
    let error = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Unused".into()),
            working_directory: None,
            columns: 120,
            rows: 40,
            argv: vec!["definitely-missing-gevh-external-shell".into()],
        })
        .expect_err("bad executable must fail");
    assert!(
        matches!(error, TerminalAccessError::SpawnFailed { .. }),
        "{error:?}"
    );
    assert_eq!(app.ws.shells.len(), shells_before);
    assert!(app.ws.missing_shells.is_empty());
    assert_eq!(count_entries(&managed), managed_before);
    assert_eq!(count_entries(&recordings), recordings_before);
    assert!(!app.terminal_resource_names(None).contains("Unused"));
    // The failed name was not reserved and remains usable.
    let recovered = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Unused".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        })
        .unwrap();
    assert_eq!(recovered.name, "Unused");
    app.kill_terminal(existing.id).unwrap();
    app.kill_terminal(recovered.id).unwrap();
}

#[test]
fn external_creation_resource_limit_leaves_no_root_and_recovers() {
    let scope = crate::pty::registry_scope(1);
    let dir = crate::temp::TestDir::new("external-limit");
    let recordings = dir.path().join("recordings");
    let mut app = App::new();
    app.set_recording_directory_override(recordings.clone());
    let first = app
        .create_terminal(TerminalCreateOptions {
            name: Some("First".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        })
        .unwrap();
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
    let managed_before = count_entries(&managed);
    let recordings_before = count_entries(&recordings);
    let error = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Blocked".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        })
        .expect_err("resource limit must reject external creation");
    assert!(
        matches!(error, TerminalAccessError::SpawnFailed { .. })
            && error
                .to_string()
                .contains("terminal resource limit reached"),
        "{error}"
    );
    assert_eq!(app.ws.shells.len(), 1);
    assert_eq!(count_entries(&managed), managed_before);
    assert_eq!(count_entries(&recordings), recordings_before);
    app.kill_terminal(first.id).unwrap();
    assert!(scope.wait_for_empty(Duration::from_secs(3)));
    let second = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Blocked".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_sleep_argv(),
        })
        .unwrap();
    assert_eq!(second.name, "Blocked");
    app.kill_terminal(second.id).unwrap();
}

#[test]
fn kill_terminates_running_and_exited_terminals_and_rejects_unknown() {
    let mut app = App::new();
    let running = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Kill Running".into()),
            working_directory: None,
            columns: 50,
            rows: 10,
            argv: direct_sleep_argv(),
        })
        .unwrap();
    assert!(app.attach_terminal(running.id));
    assert!(app.shell_placed(running.id));
    assert_eq!(app.kill_terminal(running.id), Ok(running.id));
    assert!(!app.ws.shells.contains_key(&running.id));
    assert!(!app.shell_placed(running.id));
    assert!(!app
        .list_terminals()
        .iter()
        .any(|terminal| terminal.id == running.id));

    let exited = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Kill Exited".into()),
            working_directory: None,
            columns: 80,
            rows: 24,
            argv: direct_exit_argv("KILL_EXIT_MARKER"),
        })
        .unwrap();
    wait_for_capture(&mut app, exited.id, "exited kill target", |capture| {
        capture.terminal.status == TerminalStatus::Exited
            && capture_text(capture).contains("KILL_EXIT_MARKER")
    });
    assert_eq!(app.kill_terminal(exited.id), Ok(exited.id));
    assert!(!app.ws.shells.contains_key(&exited.id));

    let unavailable = app.insert_missing_shell(
        app.win.layout.focus(),
        std::path::PathBuf::from("missing-kill-shell"),
        "could not start".into(),
    );
    assert_eq!(app.kill_terminal(unavailable), Ok(unavailable));
    assert!(!app.ws.missing_shells.contains_key(&unavailable));

    let stale = app.reserve_shell_id();
    assert_eq!(
        app.kill_terminal(stale),
        Err(TerminalAccessError::UnknownTerminal { id: stale })
    );
}

#[test]
fn kill_resolves_pending_input_to_cancelled_or_unknown_and_never_confirmed() {
    let mut app = App::new();
    let created = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Kill Pending".into()),
            working_directory: None,
            columns: 100,
            rows: 30,
            argv: direct_sleep_argv(),
        })
        .unwrap();
    let payload = "x".repeat(8 * 1024 * 1024);
    let in_flight = app
        .start_terminal_input(created.id, TerminalInputAction::Send { text: payload })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if app.ws.shells[&created.id]
            .input_status()
            .in_flight
            .is_some()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "large external input never became in flight"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let queued = app
        .start_terminal_input(
            created.id,
            TerminalInputAction::Send {
                text: "queued-after".into(),
            },
        )
        .unwrap();
    app.kill_terminal(created.id).unwrap();
    let queued_outcome = wait_input_outcome(&queued, "queued input after kill");
    assert_eq!(queued_outcome, TerminalInputOutcome::Cancelled);
    let in_flight_outcome = wait_input_outcome(&in_flight, "in-flight input after kill");
    assert!(
        matches!(in_flight_outcome, TerminalInputOutcome::Unknown { .. }),
        "in-flight input after kill must be unknown, got {in_flight_outcome:?}"
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !matches!(
            in_flight.outcome(),
            Some(TerminalInputOutcome::Confirmed { .. })
        ),
        "in-flight input was confirmed after kill: {:?}",
        in_flight.outcome()
    );
    assert!(!app.ws.shells.contains_key(&created.id));
}

#[test]
fn headless_startup_disables_global_codex_monitoring_and_keeps_gev_monitoring() {
    let root = crate::temp::TestDir::new("headless-startup-monitor");
    let mut app = App::new();
    app.configure_codex_startup(root.path().to_path_buf(), false);
    assert!(app.codex_monitoring_enabled());
    assert!(app.ws.has_codex_watch());

    app.configure_headless_startup();
    assert!(!app.codex_monitoring_enabled());
    assert!(app.gev_monitoring_enabled());
    assert!(!app.ws.has_codex_watch());
    // Even a later non-override startup configuration must stay off.
    app.configure_codex_startup(root.path().to_path_buf(), false);
    assert!(!app.codex_monitoring_enabled());
    assert!(!app.ws.has_codex_watch());
    let _ = std::fs::remove_dir_all(root.path());
}

#[test]
fn terminate_all_terminals_closes_every_resource_and_resolves_pending_input() {
    let mut app = App::new();
    let first = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Terminate All One".into()),
            working_directory: None,
            columns: 100,
            rows: 30,
            argv: direct_sleep_argv(),
        })
        .unwrap();
    app.create_terminal(TerminalCreateOptions {
        name: Some("Terminate All Two".into()),
        working_directory: None,
        columns: 100,
        rows: 30,
        argv: direct_sleep_argv(),
    })
    .unwrap();
    let unavailable = app.insert_missing_shell(
        app.win.layout.focus(),
        std::path::PathBuf::from("missing-terminate-all"),
        "could not start".into(),
    );
    let payload = "x".repeat(8 * 1024 * 1024);
    let in_flight = app
        .start_terminal_input(first.id, TerminalInputAction::Send { text: payload })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if app.ws.shells[&first.id].input_status().in_flight.is_some() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "large external input never became in flight"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let queued = app
        .start_terminal_input(
            first.id,
            TerminalInputAction::Send {
                text: "queued-before-terminate-all".into(),
            },
        )
        .unwrap();
    app.terminate_all_terminals();
    assert_eq!(
        wait_input_outcome(&queued, "queued input after terminate all"),
        TerminalInputOutcome::Cancelled
    );
    let in_flight_outcome = wait_input_outcome(&in_flight, "in-flight input after terminate all");
    assert!(
        matches!(in_flight_outcome, TerminalInputOutcome::Unknown { .. }),
        "in-flight input after terminate all must be unknown, got {in_flight_outcome:?}"
    );
    assert!(app.list_terminals().is_empty());
    assert!(!app.has_terminals());
    assert!(!app.ws.shells.contains_key(&first.id));
    assert!(!app.ws.missing_shells.contains_key(&unavailable));
    assert!(app.ws.missing_shells.is_empty());
    assert!(app.win.pending_shells.is_empty());
}

#[test]
fn structured_exit_status_is_retained_and_absent_while_running() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let running = spawn_idle_terminal(&mut app, pane, 80, 24);
    let running_summary = summary(&app.list_terminals(), running).clone();
    assert_eq!(running_summary.status, TerminalStatus::Running);
    assert!(running_summary.exit.is_none());

    let exited = if cfg!(windows) {
        spawn_terminal(&mut app, pane, 80, 24, "cmd.exe", &["/d", "/c", "exit 7"])
    } else {
        spawn_terminal(&mut app, pane, 80, 24, "/bin/sh", &["-c", "exit 7"])
    };
    let capture = wait_for_capture(&mut app, exited, "exit 7 observed", |capture| {
        capture.terminal.exit.is_some()
    });
    let exit = capture
        .terminal
        .exit
        .clone()
        .expect("capture summary carries structured exit");
    assert_eq!(exit.code, 7);
    assert!(exit.signal.is_none());
    assert_eq!(exit.effective_code(), 7);
    assert!(
        time::OffsetDateTime::parse(
            &exit.exited_at,
            &time::format_description::well_known::Rfc3339
        )
        .is_ok(),
        "invalid exit timestamp {:?}",
        exit.exited_at
    );

    let listed = app.list_terminals();
    let exited_summary = summary(&listed, exited);
    assert_eq!(exited_summary.status, TerminalStatus::Exited);
    assert_eq!(
        exited_summary.exit.as_ref(),
        Some(&exit),
        "list and capture share the first-observation exit record"
    );
    assert!(summary(&listed, running).exit.is_none());

    let unavailable = app.insert_missing_shell(
        pane,
        std::path::PathBuf::from("missing-exit-shell"),
        "could not start".into(),
    );
    let unavailable_summary = summary(&app.list_terminals(), unavailable).clone();
    assert_eq!(unavailable_summary.status, TerminalStatus::Unavailable);
    assert!(unavailable_summary.exit.is_none());
}
