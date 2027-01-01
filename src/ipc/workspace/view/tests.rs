use super::*;
use crate::ipc::cli::{report_attach_outcome, EXIT_OK, EXIT_UNAVAILABLE, EXIT_USAGE};
use crate::ipc::protocol::WireError;
use crate::ipc::tests::runtime_root;
use crate::ipc::workspace::{frames, Render};
use crate::ipc::AppIpc;
use crate::{App, TerminalCreateOptions};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, buffer::Buffer, layout::Rect, style::Color};

const SIZE: Geometry = Geometry {
    cols: 100,
    rows: 32,
};
const TIMEOUT: Duration = Duration::from_secs(4);

fn wire_grid(id: u64, size: Geometry, symbol: &str, cursor: Option<(u16, u16)>) -> (Grid, Render) {
    let mut buffer = Buffer::empty(Rect::new(0, 0, size.cols, size.rows));
    buffer[(1, 0)].set_symbol(symbol).underline_color = Color::LightMagenta;
    let render = Render {
        frame_id: id,
        hit_revision: id,
        cursor,
        buffer,
        effects: Vec::new(),
        keyframe: false,
        stopping: false,
        initial: false,
    };
    (Grid::capture(&render).unwrap(), render)
}

#[test]
fn viewer_recovers_once_and_delivers_effects_after_replacement() {
    let size = Geometry { cols: 5, rows: 2 };
    let (first, render) = wire_grid(1, size, "界", None);
    let mut apply = Apply::new(size);
    let mailbox = Mailbox::default();
    apply.frame(
        "keyframe",
        &first.encode(2, None, &render).unwrap().unwrap(),
        &mailbox,
    );
    assert!(mailbox.take_update().resync.is_none());

    let (second, render) = wire_grid(2, size, "a", Some((1, 0)));
    let delta = second.encode(3, Some(&first), &render).unwrap().unwrap();
    let wrong_base = String::from_utf8(delta.clone())
        .unwrap()
        .replace("\"base_frame_id\":1", "\"base_frame_id\":99");
    apply.frame("delta", wrong_base.as_bytes(), &mailbox);
    assert_eq!(mailbox.take_update().resync, Some(1));
    assert_eq!(apply.frame_id(), 1);
    apply.frame("delta", &delta, &mailbox);
    assert!(mailbox.take_update().resync.is_none());
    assert_eq!(apply.frame_id(), 1);

    let effect = frames::clipboard(4, 1, 2, "first").unwrap();
    apply.effect(&effect, &mailbox).unwrap();
    assert!(mailbox.take_update().effects.is_empty());
    apply.frame(
        "keyframe",
        &second.encode(5, None, &render).unwrap().unwrap(),
        &mailbox,
    );
    apply.effect(&effect, &mailbox).unwrap();

    let (third, render) = wire_grid(3, size, "語", Some((2, 0)));
    let delta = third.encode(6, Some(&second), &render).unwrap().unwrap();
    apply.frame("delta", &delta, &mailbox);
    apply
        .effect(&frames::clipboard(7, 2, 3, "second").unwrap(), &mailbox)
        .unwrap();
    let update = mailbox.take_update();
    assert_eq!(
        update
            .effects
            .iter()
            .map(|e| e.text.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert!(mailbox.take_update().effects.is_empty());
    let grid = update.grid.unwrap();
    assert_eq!(grid.frame_id(), 3);
    let mut full = Terminal::new(TestBackend::new(5, 2)).unwrap();
    let frame = full.draw(|frame| grid.draw(frame)).unwrap();
    assert_eq!(frame.buffer[(1, 0)].symbol(), "語");
    assert_eq!(frame.buffer[(1, 0)].underline_color, Color::LightMagenta);
    let mut clipped = Terminal::new(TestBackend::new(2, 3)).unwrap();
    let frame = clipped.draw(|frame| grid.draw(frame)).unwrap();
    assert_eq!(frame.buffer[(1, 0)].symbol(), " ");
    assert_eq!(frame.buffer[(1, 2)].symbol(), " ");

    let (fourth, render) = wire_grid(4, size, "c", None);
    let malformed = String::from_utf8(fourth.encode(8, Some(&third), &render).unwrap().unwrap())
        .unwrap()
        .replace("\"x\":1", "\"x\":5");
    apply.frame("delta", malformed.as_bytes(), &mailbox);
    assert_eq!(mailbox.take_update().resync, Some(3));
    assert_eq!(apply.frame_id(), 3);
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Input {
    host_message(Event::Key(KeyEvent::new(code, modifiers)), None).unwrap()
}

#[test]
fn workspace_host_consumes_detach_and_forwards_ctrl_c() {
    for key_code in [']', '5', '\u{1d}'] {
        assert!(matches!(
            key(KeyCode::Char(key_code), KeyModifiers::CONTROL),
            Input::Detach
        ));
    }
    assert!(matches!(
        key(KeyCode::Char('c'), KeyModifiers::CONTROL),
        Input::Key { event } if event.code == KeyCode::Char('c')
    ));
}

fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "workspace test condition timed out"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn current_grid(connection: &Connection, mut pump: impl FnMut()) -> Arc<Grid> {
    grid_until(connection, &mut pump, |_| true)
}

fn grid_until(
    connection: &Connection,
    mut pump: impl FnMut(),
    matches: impl Fn(&Grid) -> bool,
) -> Arc<Grid> {
    let mut grid = None;
    until(|| {
        pump();
        let update = connection.mailbox.take_update();
        assert!(update.end.is_none(), "{:?}", update.end);
        grid = update.grid.filter(|grid| matches(grid));
        grid.is_some()
    });
    grid.unwrap()
}

#[test]
fn workspace_client_forwards_input_and_preserves_terminal_on_reattach() {
    let (_base, root) = runtime_root("workspace-client");
    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let mut app = App::new();
    app.configure_headless_startup();
    app.set_recording_directory_override(root.join("recordings"));

    let viewer = Connection::connect(&instance, SIZE, TIMEOUT).unwrap();
    assert!(matches!(
        Connection::connect(&instance, SIZE, TIMEOUT),
        Err(ClientError::Protocol(WireError {
            code: WireErrorCode::Busy,
            ..
        }))
    ));
    viewer
        .send(key(KeyCode::F(12), KeyModifiers::NONE))
        .unwrap();
    ipc.render_workspace(&mut app, false);
    assert!(!app.settings_open, "input must wait for the initial render");
    let initial = current_grid(&viewer, || {});
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.settings_open
    });
    let settings = grid_until(
        &viewer,
        || {},
        |grid| grid.hit_revision() > initial.hit_revision(),
    );
    viewer.send(key(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        !app.settings_open
    });

    // A click changes the active menu, then a wheel reaches that new target.
    let layout = app.hits.layout_button.unwrap();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: layout.x,
        row: layout.y,
        modifiers: KeyModifiers::NONE,
    };
    let grid = grid_until(
        &viewer,
        || {},
        |grid| grid.hit_revision() > settings.hit_revision(),
    );
    viewer
        .send(host_message(Event::Mouse(click), Some(&grid)).unwrap())
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.hits.layout_menu.is_some()
    });
    let menu = current_grid(&viewer, || {});
    assert!(menu.hit_revision() > grid.hit_revision());
    let (menu_rect, _) = app.hits.layout_menu.unwrap();
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: menu_rect.x,
        row: menu_rect.y,
        ..click
    };
    viewer
        .send(host_message(Event::Mouse(wheel), Some(&menu)).unwrap())
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.layout_menu.is_some_and(|first| first > 0)
    });
    viewer.send(key(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    viewer
        .send(Input::Resize {
            cols: 120,
            rows: 36,
        })
        .unwrap();
    let resized = grid_until(
        &viewer,
        || {
            ipc.render_workspace(&mut app, false);
        },
        |grid| {
            grid.geometry()
                == (Geometry {
                    cols: 120,
                    rows: 36,
                })
        },
    );
    assert!(app.hits.layout_menu.is_none());

    let argv = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/q", "/k", "echo WORKSPACE_READY"]
    } else {
        vec!["/bin/sh", "-c", "echo WORKSPACE_READY; exec /bin/sh -i"]
    };
    let terminal = app
        .create_terminal(TerminalCreateOptions {
            name: Some("Workspace input".into()),
            working_directory: Some(root.clone()),
            columns: 100,
            rows: 30,
            argv: argv.into_iter().map(str::to_owned).collect(),
        })
        .unwrap();
    ipc.render_workspace(&mut app, true);
    let available = grid_until(
        &viewer,
        || {},
        |grid| grid.hit_revision() > resized.hit_revision(),
    );
    let indicator = app.hits.detached_indicator.unwrap();
    let click = MouseEvent {
        column: indicator.x,
        row: indicator.y,
        ..click
    };
    viewer
        .send(host_message(Event::Mouse(click), Some(&available)).unwrap())
        .unwrap();
    viewer
        .send(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.kind_is_shell()
    });
    let mut sees_shell_text = |needle: &str| {
        let dirty = app.tick();
        ipc.render_workspace(&mut app, dirty);
        app.capture_terminal(terminal.id)
            .unwrap()
            .rows
            .iter()
            .any(|row| row.text.trim() == needle)
    };
    until(|| sees_shell_text("WORKSPACE_READY"));
    viewer
        .send(key(KeyCode::Char('e'), KeyModifiers::NONE))
        .unwrap();
    viewer
        .send(Input::Paste {
            text: "cho KEY_PASTE".into(),
        })
        .unwrap();
    viewer
        .send(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    until(|| sees_shell_text("KEY_PASTE"));

    viewer.send(Input::Detach).unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        ipc.active_subscriber_count() == 0
    });
    assert_eq!(app.list_terminals()[0].id, terminal.id);
    assert!(app.kind_is_shell());

    let viewer = Connection::connect(&instance, SIZE, TIMEOUT).unwrap();
    let fresh = current_grid(&viewer, || {
        ipc.render_workspace(&mut app, false);
    });
    assert!(fresh.frame_id() > menu.frame_id());
    assert!(app.kind_is_shell());

    assert!(app.kind_is_shell());
    viewer
        .send(key(
            KeyCode::Char('Q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.confirm_quit
    });
    assert_eq!(app.quit_focus, crate::app::QuitChoice::Detach);
    // Cancel closes the popup without changing the workspace.
    viewer
        .send(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        !app.confirm_quit
    });
    assert!(!app.quit);
    assert!(app.ws.shells.contains_key(&terminal.id));
    assert!(!app.ws.shells.get_mut(&terminal.id).unwrap().exited());

    // Detach is the default focus: Enter releases this viewer while the
    // server, terminal process and emulator screen keep running.
    viewer
        .send(key(
            KeyCode::Char('Q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.confirm_quit
    });
    viewer
        .send(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        ipc.active_subscriber_count() == 0
    });
    viewer.mailbox.wait_for_end(TIMEOUT);
    let end = viewer.mailbox.take_update().end;
    assert!(matches!(end, Some(AttachEnd::Detached)), "{end:?}");
    assert_eq!(
        report_attach_outcome(Ok(end), instance.instance_id(), &mut Vec::new()),
        EXIT_OK
    );
    assert!(!app.quit);
    assert!(app.ws.shells.contains_key(&terminal.id));
    assert!(!app.ws.shells.get_mut(&terminal.id).unwrap().exited());
    assert!(app
        .capture_terminal(terminal.id)
        .unwrap()
        .rows
        .iter()
        .any(|row| row.text.contains("KEY_PASTE")));

    let viewer = Connection::connect(&instance, SIZE, TIMEOUT).unwrap();
    let reopened = current_grid(&viewer, || {
        ipc.render_workspace(&mut app, false);
    });
    assert!(reopened.frame_id() > fresh.frame_id());
    assert!(!app.quit);
    assert!(app
        .capture_terminal(terminal.id)
        .unwrap()
        .rows
        .iter()
        .any(|row| row.text.contains("KEY_PASTE")));

    // Close is reachable from the default Detach focus and stops everything.
    assert!(app.kind_is_shell());
    viewer
        .send(key(
            KeyCode::Char('Q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.confirm_quit
    });
    viewer
        .send(key(KeyCode::Right, KeyModifiers::NONE))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.quit_focus == crate::app::QuitChoice::Close
    });
    viewer
        .send(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    until(|| {
        ipc.render_workspace(&mut app, false);
        app.quit
    });
    assert!(app.ws.shells.is_empty());
    ipc.shutdown_with_app(&mut app);
    viewer.mailbox.wait_for_end(TIMEOUT);
    let end = viewer.mailbox.take_update().end;
    assert!(matches!(end, Some(AttachEnd::Stopping)), "{end:?}");
    assert_eq!(
        report_attach_outcome(Ok(end), instance.instance_id(), &mut Vec::new()),
        EXIT_OK
    );
}

#[test]
fn workspace_viewer_reports_structured_error_and_silent_loss() {
    let (_base, root) = runtime_root("workspace-viewer-error");
    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let mut app = App::new();
    app.configure_headless_startup();
    let viewer = Connection::connect(&instance, SIZE, TIMEOUT).unwrap();
    current_grid(&viewer, || {
        ipc.render_workspace(&mut app, false);
    });
    protocol::write_frame(
        viewer.stream.as_ref(),
        br#"{"type":"resize","cols":0,"rows":32}"#,
        MAX_MESSAGE_BYTES,
        Instant::now() + TIMEOUT,
    )
    .unwrap();
    viewer.mailbox.wait_for_end(TIMEOUT);
    let end = viewer.mailbox.take_update().end;
    assert!(matches!(
        end,
        Some(AttachEnd::Error(ClientError::Protocol(WireError {
            code: WireErrorCode::InvalidGeometry,
            ..
        })))
    ));
    assert_eq!(
        report_attach_outcome(Ok(end), instance.instance_id(), &mut Vec::new()),
        EXIT_USAGE
    );
    until(|| ipc.active_subscriber_count() == 0);

    let viewer = Connection::connect(&instance, SIZE, TIMEOUT).unwrap();
    current_grid(&viewer, || {
        ipc.render_workspace(&mut app, false);
    });
    ipc.shutdown();
    viewer.mailbox.wait_for_end(TIMEOUT);
    let end = viewer.mailbox.take_update().end;
    assert!(matches!(end, Some(AttachEnd::Error(ClientError::Io(_)))));
    assert_eq!(
        report_attach_outcome(Ok(end), instance.instance_id(), &mut Vec::new()),
        EXIT_UNAVAILABLE
    );
}
