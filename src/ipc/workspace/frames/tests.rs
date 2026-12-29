use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;

use super::super::{Input, Output, Renderer, Viewer};
use super::*;
use crate::ipc::protocol::{self, FrameError, WireRequest, WireResponse, MAX_REQUEST_FRAME_BYTES};
use crate::ipc::tests::runtime_root;
use crate::ipc::transport::{self, LocalStream};
use crate::ipc::{
    request_input, request_list, request_stop, subscribe_events, AppIpc, ClientError,
    DiscoveredInstance, Operation, QualifiedTerminalId, MAX_SUBSCRIBERS,
};
use crate::{App, ShellId, TerminalCreateOptions, TerminalInputAction, TerminalInputOutcome};

const TIMEOUT: Duration = Duration::from_secs(3);
const SIZE: Geometry = Geometry {
    cols: 240,
    rows: 70,
};

#[derive(Deserialize)]
struct Received {
    #[serde(rename = "type")]
    kind: String,
    seq: u64,
    instance_id: Option<InstanceId>,
    cols: Option<u16>,
    rows: Option<u16>,
    frame_id: Option<u64>,
    base_frame_id: Option<u64>,
    hit_revision: Option<u64>,
    cursor: Option<(u16, u16)>,
    lines: Option<Vec<Vec<WorkspaceCell>>>,
    runs: Option<Vec<OwnedRun>>,
    effect_id: Option<u64>,
    after_frame_id: Option<u64>,
    text: Option<String>,
    #[serde(rename = "kind")]
    effect_kind: Option<String>,
}

impl Received {
    fn header(&self) -> FrameHeader {
        FrameHeader {
            frame_id: self.frame_id.unwrap(),
            hit_revision: self.hit_revision.unwrap(),
            cols: self.cols.unwrap(),
            rows: self.rows.unwrap(),
            cursor: self.cursor,
        }
    }

    fn keyframe(mut self) -> Grid {
        assert_eq!(self.kind, "keyframe");
        let header = self.header();
        let lines = self.lines.take().unwrap();
        assert_eq!(lines.len(), usize::from(header.rows));
        Grid::from_keyframe(header, lines).unwrap()
    }
}

fn apply_delta(grid: &mut Grid, mut message: Received) -> bool {
    assert_eq!(message.kind, "delta");
    grid.apply(
        message.base_frame_id.unwrap(),
        message.header(),
        message.runs.take().unwrap(),
    )
}

fn render(id: u64, buffer: Buffer, cursor: Option<(u16, u16)>) -> Render {
    Render {
        frame_id: id,
        hit_revision: 1,
        cursor,
        buffer,
        effects: Vec::new(),
        keyframe: false,
        stopping: false,
        initial: false,
    }
}

fn decode(body: &[u8]) -> Received {
    serde_json::from_slice(body).unwrap()
}

#[test]
fn delta_chain_preserves_cells_cursor_and_wide_boundaries() {
    use ratatui::layout::Rect;

    let mut buffer = Buffer::empty(Rect::new(0, 0, 12, 3));
    buffer.set_string(1, 1, "界", Style::new().fg(Color::Indexed(196)));
    let first = Grid::capture(&render(1, buffer.clone(), None)).unwrap();
    let mut client = decode(&first.keyframe(2).unwrap()).keyframe();

    // Change only a continuation cell's style; both halves must travel.
    buffer[(2, 1)].set_bg(Color::White);
    let second_render = render(2, buffer.clone(), Some((1, 1)));
    let second = Grid::capture(&second_render).unwrap();
    let delta = second
        .encode(3, Some(&first), &second_render)
        .unwrap()
        .unwrap();
    let decoded = decode(&delta);
    let run = &decoded.runs.as_ref().unwrap()[0];
    assert_eq!((run.x, run.y, run.cells.len()), (1, 1, 2));
    assert!(apply_delta(&mut client, decoded));
    assert_eq!(client.lines, second.lines);
    assert_eq!(client.header.cursor, Some((1, 1)));

    // Shift a glyph across the old continuation to include the union of the
    // old and new spans, plus a separate run for a disjoint change.
    buffer[(1, 1)].set_symbol(" ");
    buffer.set_string(2, 1, "語", Style::default());
    buffer.set_string(10, 1, "!", Style::default());
    let third_render = render(3, buffer.clone(), None);
    let third = Grid::capture(&third_render).unwrap();
    let delta = third
        .encode(4, Some(&second), &third_render)
        .unwrap()
        .unwrap();
    let decoded = decode(&delta);
    let runs = decoded.runs.as_ref().unwrap();
    assert_eq!(
        runs.iter()
            .map(|run| (run.x, run.y, run.cells.len()))
            .collect::<Vec<_>>(),
        [(1, 1, 3), (10, 1, 1)]
    );
    assert!(apply_delta(&mut client, decoded));
    assert_eq!(client.lines, third.lines);
    assert_eq!(client.header.cursor, None);

    let fourth_render = render(4, buffer, Some((4, 0)));
    let fourth = Grid::capture(&fourth_render).unwrap();
    let delta = decode(
        &fourth
            .encode(5, Some(&third), &fourth_render)
            .unwrap()
            .unwrap(),
    );
    assert!(delta.runs.as_ref().unwrap().is_empty());
    assert!(apply_delta(&mut client, delta));
    assert_eq!(client.header.cursor, Some((4, 0)));
}

#[test]
fn malformed_delta_does_not_corrupt_the_base() {
    use ratatui::layout::Rect;

    let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 2));
    buffer.set_string(1, 0, "界", Style::default());
    let first = Grid::capture(&render(5, buffer.clone(), None)).unwrap();
    let mut client = decode(&first.keyframe(2).unwrap()).keyframe();
    buffer[(2, 0)].set_bg(Color::White);
    let update = render(6, buffer, None);
    let second = Grid::capture(&update).unwrap();
    let delta = second.encode(3, Some(&first), &update).unwrap().unwrap();

    let mut wrong_base = decode(&delta);
    wrong_base.base_frame_id = Some(4);
    let mut geometry = decode(&delta);
    geometry.rows = Some(1);
    let mut bounds = decode(&delta);
    bounds.runs.as_mut().unwrap()[0].x = 7;
    let mut overlap = decode(&delta);
    overlap
        .runs
        .as_mut()
        .unwrap()
        .push(decode(&delta).runs.unwrap().remove(0));
    let mut half = decode(&delta);
    half.runs.as_mut().unwrap()[0].cells.pop();
    let mut cursor = decode(&delta);
    cursor.cursor = Some((8, 0));
    for malformed in [wrong_base, geometry, bounds, overlap, half, cursor] {
        assert!(!apply_delta(&mut client, malformed));
        assert_eq!(client.frame_id(), 5);
        assert_eq!(client.lines, first.lines);
    }
    assert!(apply_delta(&mut client, decode(&delta)));
    assert_eq!(client.lines, second.lines);
}

#[test]
fn cell_encoding_preserves_colors_modifiers_and_graphemes() {
    use ratatui::layout::Rect;

    let mut buffer = Buffer::empty(Rect::new(0, 0, 4, 1));
    buffer.set_string(
        0,
        0,
        "界",
        Style::new()
            .fg(Color::Rgb(1, 2, 3))
            .bg(Color::Indexed(0))
            .underline_color(Color::LightMagenta)
            .add_modifier(Modifier::all()),
    );
    buffer[(2, 0)].set_symbol("");
    let capture = Grid::capture(&render(1, buffer.clone(), None)).unwrap();
    let round_trip = decode(&capture.keyframe(2).unwrap()).keyframe();
    assert_eq!(capture.lines, round_trip.lines);
    let [leading, trailing, empty, blank] = round_trip.lines[0].as_slice() else {
        unreachable!()
    };
    assert_eq!(
        (
            leading.text.as_str(),
            leading.fg,
            leading.bg,
            leading.underline,
            leading.modifiers
        ),
        (
            "界",
            Color::Rgb(1, 2, 3),
            Color::Indexed(0),
            Color::LightMagenta,
            Modifier::all()
        )
    );
    assert!(leading.wide && trailing.wide_cont);
    assert_eq!((empty.text.as_str(), blank.text.as_str()), ("", " "));
    assert_eq!(blank.fg, Color::Reset);
    buffer[(3, 0)].set_diff_option(CellDiffOption::AlwaysUpdate);
    assert!(Grid::capture(&render(2, buffer, None)).is_err());
}

#[test]
fn workspace_request_is_strict_and_legacy_requests_keep_their_shapes() {
    let instance = InstanceId::generate();
    let request = |text: Option<&str>| WireRequest {
        v: 1,
        instance_id: instance.clone(),
        op: "attach_workspace".into(),
        id: None,
        text: text.map(str::to_owned),
        key: None,
    };
    assert_eq!(
        protocol::validate_request(request(Some(r#"{"cols":240,"rows":70}"#)), &instance).unwrap(),
        Operation::AttachWorkspace {
            cols: 240,
            rows: 70
        }
    );
    for (text, code) in [
        (None, WireErrorCode::BadRequest),
        (Some(r#"{"cols":240}"#), WireErrorCode::BadRequest),
        (
            Some(r#"{"cols":240,"rows":70,"extra":0}"#),
            WireErrorCode::BadRequest,
        ),
        (
            Some(r#"{"cols":0,"rows":70}"#),
            WireErrorCode::InvalidGeometry,
        ),
        (
            Some(r#"{"cols":65535,"rows":70}"#),
            WireErrorCode::InvalidGeometry,
        ),
        (
            Some(r#"{"cols":240,"rows":1000}"#),
            WireErrorCode::InvalidGeometry,
        ),
        (
            Some(r#"{"cols":500,"rows":299}"#),
            WireErrorCode::InvalidGeometry,
        ),
    ] {
        assert_eq!(
            protocol::validate_request(request(text), &instance)
                .unwrap_err()
                .code,
            code
        );
    }
    let terminal = QualifiedTerminalId::new(instance.clone(), ShellId::parse_decimal("1").unwrap());
    let mut invalid = request(Some(r#"{"cols":240,"rows":70}"#));
    invalid.id = Some(terminal.to_string());
    assert_eq!(
        protocol::validate_request(invalid, &instance)
            .unwrap_err()
            .code,
        WireErrorCode::BadRequest
    );
    for (request, wire) in [
        (
            WireRequest::list(&instance),
            format!(r#"{{"v":1,"instance_id":"{instance}","op":"list"}}"#),
        ),
        (
            WireRequest::attach(&terminal),
            format!(r#"{{"v":1,"instance_id":"{instance}","op":"attach","id":"{terminal}"}}"#),
        ),
        (
            WireRequest::subscribe_frames(&terminal),
            format!(
                r#"{{"v":1,"instance_id":"{instance}","op":"subscribe_frames","id":"{terminal}"}}"#
            ),
        ),
    ] {
        assert_eq!(protocol::encode_request(&request).unwrap(), wire.as_bytes());
    }
}

#[test]
fn coalescing_resync_and_overflow_preserve_effect_barriers() {
    use ratatui::layout::Rect;

    let viewer = Viewer::new(SIZE);
    let buffer = Buffer::empty(Rect::new(0, 0, 4, 2));
    let mut effect = render(1, buffer.clone(), None);
    effect.effects.push("first".into());
    viewer.publish(effect);
    viewer.publish(render(2, buffer.clone(), None));
    let mut changed = buffer.clone();
    changed[(0, 0)].set_symbol("!");
    let mut effect = render(3, changed, None);
    effect.effects.push("second".into());
    viewer.publish(effect);
    let Output::Render(first) = viewer.next_output() else {
        panic!("first render missing")
    };
    let Output::Render(newest) = viewer.next_output() else {
        panic!("replacement missing")
    };
    assert_eq!(
        (first.frame_id, first.effects.as_slice()),
        (1, &["first".to_owned()][..])
    );
    assert_eq!(
        (newest.frame_id, newest.effects.as_slice()),
        (3, &["second".to_owned()][..])
    );
    let first = Grid::capture(&first).unwrap();
    let replacement = Grid::capture(&newest).unwrap();
    let keyframe = replacement
        .encode(3, Some(&first), &newest)
        .unwrap()
        .unwrap();
    assert_eq!(decode(&keyframe).keyframe().lines, replacement.lines);
    assert_ne!(first.lines, replacement.lines);
    viewer.publish(render(4, buffer.clone(), None));
    viewer.resync();
    let Output::Render(resync) = viewer.next_output() else {
        panic!("resync render missing")
    };
    assert!(resync.keyframe);

    let mut effect = render(5, buffer.clone(), None);
    effect.effects.push("accepted".into());
    viewer.publish(effect);
    let mut oversized = render(6, buffer, None);
    oversized
        .effects
        .push("x".repeat(MAX_RESPONSE_FRAME_BYTES + 1));
    viewer.publish(oversized);
    let Output::Render(accepted) = viewer.next_output() else {
        panic!("queued effect missing")
    };
    assert_eq!(accepted.effects, ["accepted"]);
    let Output::Error(error) = viewer.next_output() else {
        panic!("overflow was not reported")
    };
    assert_eq!(error.code, WireErrorCode::TooLarge);
}

#[test]
fn renderer_uses_latest_resize_and_tracks_geometry_not_style() {
    let mut app = App::new();
    app.configure_headless_startup();
    let viewer = Viewer::new(SIZE);
    let mut renderer = Renderer::default();
    assert!(viewer.enqueue(super::super::Input::Resize {
        cols: 160,
        rows: 48,
    }));
    assert!(viewer.enqueue(super::super::Input::Resize {
        cols: 120,
        rows: 36,
    }));
    renderer.render(&mut app, &viewer, false, false);
    let Output::Render(initial) = viewer.next_output() else {
        panic!("initial render missing")
    };
    assert_eq!(
        (initial.buffer.area.width, initial.buffer.area.height),
        (240, 70)
    );
    renderer.render(&mut app, &viewer, false, false);
    let Output::Render(resized) = viewer.next_output() else {
        panic!("resize render missing")
    };
    assert!(resized.keyframe);
    assert_eq!(
        (resized.buffer.area.width, resized.buffer.area.height),
        (120, 36)
    );
    assert!(resized.hit_revision > initial.hit_revision);

    app.theme = crate::appearance::Theme::Ocean;
    renderer.render(&mut app, &viewer, true, false);
    let Output::Render(text_update) = viewer.next_output() else {
        panic!("text render missing")
    };
    assert_eq!(text_update.hit_revision, resized.hit_revision);
    assert_ne!(text_update.buffer, resized.buffer);
    renderer.render(&mut app, &viewer, false, false);
    assert!(viewer.mailbox.lock().unwrap().renders.is_empty());
}

fn attach(instance: &DiscoveredInstance, size: Geometry) -> Arc<dyn LocalStream> {
    let stream = transport::connect(instance.endpoint(), Instant::now() + TIMEOUT).unwrap();
    let request = WireRequest {
        v: 1,
        instance_id: instance.instance_id().clone(),
        op: "attach_workspace".into(),
        id: None,
        text: Some(format!(r#"{{"cols":{},"rows":{}}}"#, size.cols, size.rows)),
        key: None,
    };
    send(
        stream.as_ref(),
        &protocol::encode_request(&request).unwrap(),
    );
    stream
}

fn send(stream: &dyn LocalStream, body: &[u8]) {
    protocol::write_frame(
        stream,
        body,
        MAX_REQUEST_FRAME_BYTES,
        Instant::now() + TIMEOUT,
    )
    .unwrap();
}

fn read(stream: &dyn LocalStream) -> Vec<u8> {
    protocol::read_frame(stream, MAX_RESPONSE_FRAME_BYTES, Instant::now() + TIMEOUT).unwrap()
}

fn wire_error(stream: &dyn LocalStream) -> WireErrorCode {
    let error: WireResponse = serde_json::from_slice(&read(stream)).unwrap();
    error.error.unwrap().code
}

#[test]
fn workspace_settings_delta_at_large_geometry() {
    let mut app = App::new();
    app.configure_headless_startup();
    let mut renderer = Renderer::default();
    let viewer = Viewer::new(SIZE);
    renderer.render(&mut app, &viewer, false, false);
    let Output::Render(initial) = viewer.next_output() else {
        panic!("initial frame missing")
    };
    let initial = Grid::capture(&initial).unwrap();
    let mut applied = decode(&initial.keyframe(2).unwrap()).keyframe();
    app.handle_key(
        KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE),
        app.hits.wall.height,
    );
    renderer.render(&mut app, &viewer, true, false);
    let Output::Render(update) = viewer.next_output() else {
        panic!("settings frame missing")
    };
    let current = Grid::capture(&update).unwrap();
    let delta = current.encode(3, Some(&initial), &update).unwrap().unwrap();
    let delta_body = decode(&delta);
    let changed_cells: usize = delta_body
        .runs
        .as_ref()
        .unwrap()
        .iter()
        .map(|run| run.cells.len())
        .sum();
    assert!(apply_delta(&mut applied, delta_body));
    assert_eq!(applied.lines, current.lines);
    assert!(applied.hit_revision() > initial.hit_revision());
    println!(
        "settings overlay at 240x70: {} changed cells, {} B delta, {} B keyframe (JSON bodies)",
        changed_cells,
        delta.len(),
        current.keyframe(3).unwrap().len()
    );
}

#[test]
fn headless_workspace_stream_lifecycle() {
    use super::super::Input;
    // Exercise the lifecycle with frames small enough to fit the transport
    // buffer even if the reader is descheduled. The 240x70 delta contract
    // above runs without a socket or a subscriber write deadline.
    let size = Geometry { cols: 60, rows: 12 };
    let (_base, root) = runtime_root("workspace-stream");
    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let mut app = App::new();
    app.configure_headless_startup();

    let viewer = attach(&instance, size);
    let subscribed = decode(&read(viewer.as_ref()));
    assert_eq!(
        (subscribed.kind.as_str(), subscribed.seq),
        ("subscribed", 1)
    );
    assert_eq!(subscribed.instance_id.as_ref(), Some(ipc.instance_id()));
    assert_eq!((subscribed.cols, subscribed.rows), (Some(60), Some(12)));
    assert_eq!(ipc.active_subscriber_count(), 1);
    let state = ipc.server().workspace_viewer(false).unwrap();
    ipc.render_workspace(&mut app, false);
    let mut grid = decode(&read(viewer.as_ref())).keyframe();

    let busy = attach(&instance, size);
    assert_eq!(wire_error(busy.as_ref()), WireErrorCode::Busy);

    app.handle_key(
        KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE),
        app.hits.wall.height,
    );
    ipc.render_workspace(&mut app, true);
    let changed = decode(&read(viewer.as_ref()));
    assert_eq!(changed.seq, 3);
    assert!(changed.hit_revision.unwrap() > grid.header.hit_revision);
    if changed.kind == "delta" {
        assert!(apply_delta(&mut grid, changed));
    } else {
        grid = changed.keyframe();
    }

    for _ in 0..4 {
        let dirty = app.tick();
        ipc.render_workspace(&mut app, dirty);
    }
    assert!(matches!(
        protocol::read_frame(
            viewer.as_ref(),
            MAX_RESPONSE_FRAME_BYTES,
            Instant::now() + Duration::from_millis(85)
        ),
        Err(FrameError::Deadline)
    ));

    send(viewer.as_ref(), br#"{"type":"resync","have_frame_id":0}"#);
    wait_for(|| state.mailbox.lock().unwrap().resync);
    ipc.render_workspace(&mut app, false);
    let resynced = decode(&read(viewer.as_ref())).keyframe();
    assert_eq!(grid.header.hit_revision, resynced.header.hit_revision);
    assert_eq!(grid.lines, resynced.lines);

    send(viewer.as_ref(), br#"{"type":"resize","cols":54,"rows":13}"#);
    wait_for(|| {
        matches!(
            state.mailbox.lock().unwrap().inputs.back(),
            Some(Input::Resize { .. })
        )
    });
    ipc.render_workspace(&mut app, false);
    let resized = decode(&read(viewer.as_ref())).keyframe();
    assert_eq!((resized.header.cols, resized.header.rows), (54, 13));
    send(viewer.as_ref(), br#"{"type":"detach"}"#);
    wait_for(|| {
        matches!(
            state.mailbox.lock().unwrap().inputs.back(),
            Some(Input::Detach)
        )
    });
    ipc.render_workspace(&mut app, false);
    wait_for(|| ipc.active_subscriber_count() == 0);

    let viewer = attach(&instance, size);
    let subscribed = decode(&read(viewer.as_ref()));
    assert_eq!(
        (subscribed.kind.as_str(), subscribed.seq),
        ("subscribed", 1)
    );
    ipc.render_workspace(&mut app, false);
    let reattached = decode(&read(viewer.as_ref())).keyframe();
    assert!(reattached.frame_id() > resized.frame_id());
    assert_eq!(reattached.lines, resynced.lines);
    let state = ipc.server().workspace_viewer(false).unwrap();
    send(
        viewer.as_ref(),
        br#"{"type":"paste","text":"queued before stop"}"#,
    );
    wait_for(|| {
        matches!(
            state.mailbox.lock().unwrap().inputs.front(),
            Some(Input::Paste { .. })
        )
    });

    app.handle_key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        app.hits.wall.height,
    );
    app.set_kind(crate::app::pane::Kind::Notepad);
    app.handle_paste("copied at shutdown");
    for key in ['a', 'c'] {
        app.handle_key(
            KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL),
            app.hits.wall.height,
        );
    }
    app.open_notepad_search(app.focused_pane());
    thread::scope(|scope| {
        let stop = scope.spawn(|| request_stop(&instance, TIMEOUT));
        let final_wire = scope.spawn(|| {
            let frame = decode(&read(viewer.as_ref()));
            let effect = decode(&read(viewer.as_ref()));
            let stopping = decode(&read(viewer.as_ref()));
            assert_eq!(frame.kind, "keyframe");
            assert_eq!(frame.seq, 3);
            assert!(
                frame.cursor.is_some(),
                "notepad search cursor must come from the frame"
            );
            assert_eq!(
                (effect.kind.as_str(), effect.seq, effect.effect_id),
                ("effect", 4, Some(1))
            );
            assert_eq!(effect.after_frame_id, frame.frame_id);
            assert_eq!(effect.effect_kind.as_deref(), Some("clipboard"));
            assert_eq!(effect.text.as_deref(), Some("copied at shutdown"));
            assert_eq!(
                (stopping.kind.as_str(), stopping.seq),
                ("server_stopping", 5)
            );
        });
        while !app.quit && !stop.is_finished() {
            ipc.dispatch_pending(&mut app);
            thread::sleep(Duration::from_millis(5));
        }
        stop.join().unwrap().unwrap();
        final_wire.join().unwrap();
    });
    assert!(app.quit && !ipc.is_active());
}

fn wait_for(predicate: impl Fn() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !predicate() {
        assert!(Instant::now() < deadline, "condition did not become true");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn workspace_checks_headless_and_slow_viewer_releases_its_slot() {
    let (_base, root) = runtime_root("workspace-admission");
    let tui = AppIpc::start_in(&root).unwrap();
    assert_eq!(
        wire_error(attach(tui.instance().unwrap(), SIZE).as_ref()),
        WireErrorCode::BadRequest
    );
    assert_eq!(tui.active_subscriber_count(), 0);

    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let mut app = App::new();
    app.configure_headless_startup();
    app.set_recording_directory_override(root.join("recordings"));
    let events = thread::scope(|scope| {
        let client = scope.spawn(|| subscribe_events(&instance, TIMEOUT));
        while !client.is_finished() {
            ipc.dispatch_pending(&mut app);
            thread::sleep(Duration::from_millis(1));
        }
        client.join().unwrap().unwrap().into_parts().0
    });
    let slow = attach(&instance, SIZE);
    assert_eq!(decode(&read(slow.as_ref())).kind, "subscribed");
    assert_eq!(ipc.active_subscriber_count(), 2);
    ipc.render_workspace(&mut app, false);
    let argv = if cfg!(windows) {
        vec!["cmd.exe", "/d", "/c", "echo READY & findstr /r /c:.*"]
    } else {
        vec!["/bin/sh", "-c", "echo READY; cat"]
    };
    let terminal = app
        .create_terminal(TerminalCreateOptions {
            name: Some("workspace slow viewer".into()),
            working_directory: Some(root.clone()),
            columns: 80,
            rows: 24,
            argv: argv.into_iter().map(str::to_owned).collect(),
        })
        .unwrap();
    let target = QualifiedTerminalId::new(instance.instance_id().clone(), terminal.id);
    thread::scope(|scope| {
        let list = scope.spawn(|| request_list(&instance, TIMEOUT));
        let run = scope.spawn(|| {
            request_input(
                &instance,
                &target,
                TerminalInputAction::Run {
                    text: "RUN_WHILE_STALLED".into(),
                },
                TIMEOUT,
            )
        });
        while !list.is_finished() || !run.is_finished() {
            ipc.dispatch_pending(&mut app);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            list.join().unwrap().unwrap().terminals[0].qualified_id,
            target
        );
        assert!(matches!(
            run.join().unwrap().unwrap().outcome,
            TerminalInputOutcome::Confirmed { .. }
        ));
    });
    let created = read(events.as_ref());
    assert!(std::str::from_utf8(&created)
        .unwrap()
        .contains("\"type\":\"terminal_created\""));
    wait_for(|| ipc.active_subscriber_count() == 1);
    let fresh = attach(&instance, SIZE);
    assert_eq!(decode(&read(fresh.as_ref())).kind, "subscribed");
    drop(fresh);
    drop(events);
    wait_for(|| ipc.active_subscriber_count() == 0);
    assert_eq!(app.list_terminals()[0].id, terminal.id);
    ipc.shutdown_with_app(&mut app);
    assert!(!instance.directory().exists());
}

#[test]
fn workspace_shares_the_subscriber_limit_with_terminal_events() {
    let (_base, root) = runtime_root("workspace-shared-cap");
    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let mut app = App::new();
    app.configure_headless_startup();
    let mut events = thread::scope(|scope| {
        let subscribe = scope.spawn(|| {
            (0..MAX_SUBSCRIBERS)
                .map(|_| subscribe_events(&instance, TIMEOUT).unwrap())
                .collect::<Vec<_>>()
        });
        while !subscribe.is_finished() {
            ipc.dispatch_pending(&mut app);
            thread::sleep(Duration::from_millis(5));
        }
        subscribe.join().unwrap()
    });
    assert_eq!(
        wire_error(attach(&instance, SIZE).as_ref()),
        WireErrorCode::Busy
    );
    drop(events.pop());
    wait_for(|| ipc.active_subscriber_count() == MAX_SUBSCRIBERS - 1);
    let viewer = attach(&instance, SIZE);
    assert_eq!(decode(&read(viewer.as_ref())).kind, "subscribed");
    assert_eq!(ipc.active_subscriber_count(), MAX_SUBSCRIBERS);
    assert!(matches!(
        subscribe_events(&instance, TIMEOUT),
        Err(ClientError::Protocol(WireError {
            code: WireErrorCode::Busy,
            ..
        }))
    ));
    send(viewer.as_ref(), br#"{"type":"detach"}"#);
    wait_for(|| ipc.active_subscriber_count() == MAX_SUBSCRIBERS - 1);
}

#[test]
fn workspace_geometry_cap_matches_worst_case_cell_and_blank_keyframe() {
    use ratatui::layout::Rect;

    let worst_cell = WorkspaceCell {
        text: "\u{1D400}".into(),
        fg: Color::Rgb(255, 255, 255),
        bg: Color::Rgb(255, 255, 255),
        underline: Color::Rgb(255, 255, 255),
        modifiers: Modifier::all(),
        wide: false,
        wide_cont: false,
    };
    let encoded_worst = serde_json::to_vec(&worst_cell).unwrap();
    assert_eq!(
        encoded_worst.len(),
        MAX_WORKSPACE_CELL_BYTES,
        "{}",
        String::from_utf8_lossy(&encoded_worst)
    );

    let at_cap = Geometry {
        cols: 146,
        rows: 631,
    };
    let over_cap = Geometry {
        cols: 123,
        rows: 749,
    };
    assert_eq!(
        usize::from(at_cap.cols) * usize::from(at_cap.rows),
        MAX_WORKSPACE_CELLS
    );
    assert_eq!(
        usize::from(over_cap.cols) * usize::from(over_cap.rows),
        MAX_WORKSPACE_CELLS + 1
    );

    let instance = InstanceId::generate();
    let request = |size: Geometry| WireRequest {
        v: 1,
        instance_id: instance.clone(),
        op: "attach_workspace".into(),
        id: None,
        text: Some(serde_json::to_string(&size).unwrap()),
        key: None,
    };
    assert_eq!(
        protocol::validate_request(request(at_cap), &instance).unwrap(),
        Operation::AttachWorkspace {
            cols: at_cap.cols,
            rows: at_cap.rows
        }
    );
    assert_eq!(
        protocol::validate_request(request(over_cap), &instance)
            .unwrap_err()
            .code,
        WireErrorCode::InvalidGeometry
    );
    assert_eq!(
        Input::Resize {
            cols: over_cap.cols,
            rows: over_cap.rows
        }
        .validate()
        .unwrap_err()
        .code,
        WireErrorCode::InvalidGeometry
    );

    let render = render(
        1,
        Buffer::empty(Rect::new(0, 0, at_cap.cols, at_cap.rows)),
        None,
    );
    let grid = Grid::capture(&render).unwrap();
    let keyframe = grid.keyframe(2).unwrap();
    assert!(
        keyframe.len() <= MAX_RESPONSE_FRAME_BYTES,
        "blank keyframe at cap is {} bytes",
        keyframe.len()
    );
}
