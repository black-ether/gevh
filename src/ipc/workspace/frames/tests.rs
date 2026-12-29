use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;

use super::super::{Output, Renderer, Viewer};
use super::*;
use crate::ipc::protocol::{self, FrameError, WireRequest, WireResponse, MAX_REQUEST_FRAME_BYTES};
use crate::ipc::tests::runtime_root;
use crate::ipc::transport::{self, LocalStream};
use crate::ipc::{
    request_list, request_stop, subscribe_events, AppIpc, ClientError, DiscoveredInstance,
    Operation, QualifiedTerminalId, MAX_SUBSCRIBERS,
};
use crate::{App, ShellId};

const TIMEOUT: Duration = Duration::from_secs(3);
const SIZE: Geometry = Geometry {
    cols: 240,
    rows: 70,
};

#[derive(Debug, Deserialize)]
struct RunOwned {
    x: u16,
    y: u16,
    cells: Vec<WorkspaceCell>,
}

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
    runs: Option<Vec<RunOwned>>,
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
        assert!(lines
            .iter()
            .all(|row| row.len() == usize::from(header.cols)));
        Grid { header, lines }
    }
}

// Conformance client for the test stream. Reject invalid deltas atomically.
fn apply_delta(grid: &mut Grid, mut message: Received) -> bool {
    assert_eq!(message.kind, "delta");
    let header = message.header();
    if message.base_frame_id != Some(grid.frame_id())
        || header.frame_id <= grid.frame_id()
        || (header.cols, header.rows) != (grid.header.cols, grid.header.rows)
        || header
            .cursor
            .is_some_and(|(x, y)| x >= header.cols || y >= header.rows)
    {
        return false;
    }
    let mut end = (0, 0);
    let runs = message.runs.take().unwrap();
    if runs.is_empty() && grid.header.cursor == header.cursor {
        return false;
    }
    for run in &runs {
        let x = usize::from(run.x);
        let y = usize::from(run.y);
        let right = x + run.cells.len();
        let Some(old) = grid.lines.get(y) else {
            return false;
        };
        if (y, x) < end
            || run.cells.is_empty()
            || right > old.len()
            || old[x].wide_cont
            || run.cells[0].wide_cont
            || old.get(right).is_some_and(|cell| cell.wide_cont)
            || (right < old.len() && run.cells.last().unwrap().wide)
        {
            return false;
        }
        end = (y, right);
    }
    for run in runs {
        let x = usize::from(run.x);
        grid.lines[usize::from(run.y)][x..x + run.cells.len()].clone_from_slice(&run.cells);
    }
    grid.header = header;
    true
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
    for malformed in [wrong_base, geometry, bounds, overlap, half] {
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
        (Some(r#"{"cols":240,"rows":1000}"#), WireErrorCode::TooLarge),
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
    viewer.resize(Geometry {
        cols: 160,
        rows: 48,
    });
    viewer.resize(Geometry {
        cols: 120,
        rows: 36,
    });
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

fn render_until_read(app: &mut App, ipc: &mut AppIpc, stream: &dyn LocalStream) -> Received {
    thread::scope(|scope| {
        let reader = scope.spawn(|| read(stream));
        while !reader.is_finished() {
            ipc.render_workspace(app, false);
            thread::sleep(Duration::from_millis(5));
        }
        decode(&reader.join().unwrap())
    })
}

#[test]
fn headless_workspace_stream_lifecycle() {
    let (_base, root) = runtime_root("workspace-stream");
    let mut ipc = AppIpc::start_headless_in(&root).unwrap();
    let instance = ipc.instance().unwrap().clone();
    let mut app = App::new();
    app.configure_headless_startup();

    let viewer = attach(&instance, SIZE);
    let subscribed = decode(&read(viewer.as_ref()));
    assert_eq!(
        (subscribed.kind.as_str(), subscribed.seq),
        ("subscribed", 1)
    );
    assert_eq!(subscribed.instance_id.as_ref(), Some(ipc.instance_id()));
    assert_eq!((subscribed.cols, subscribed.rows), (Some(240), Some(70)));
    assert_eq!(ipc.active_subscriber_count(), 1);
    ipc.render_workspace(&mut app, false);
    let initial_bytes = read(viewer.as_ref());
    let mut grid = decode(&initial_bytes).keyframe();
    assert_eq!((grid.header.cols, grid.header.rows), (240, 70));

    let busy = attach(&instance, SIZE);
    assert_eq!(wire_error(busy.as_ref()), WireErrorCode::Busy);

    app.handle_key(
        KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE),
        app.hits.wall.height,
    );
    ipc.render_workspace(&mut app, true);
    let delta_bytes = read(viewer.as_ref());
    let delta = decode(&delta_bytes);
    assert_eq!(delta.seq, 3);
    assert!(delta.hit_revision.unwrap() > grid.header.hit_revision);
    let changed_cells: usize = delta
        .runs
        .as_ref()
        .unwrap()
        .iter()
        .map(|run| run.cells.len())
        .sum();
    assert!(apply_delta(&mut grid, delta));
    let same_update_keyframe = grid.keyframe(3).unwrap();
    println!(
        "settings overlay at 240x70: {} changed cells, {} B delta, {} B keyframe (JSON bodies)",
        changed_cells,
        delta_bytes.len(),
        same_update_keyframe.len()
    );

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
    let resynced = render_until_read(&mut app, &mut ipc, viewer.as_ref()).keyframe();
    assert_eq!(grid.header.hit_revision, resynced.header.hit_revision);
    assert_eq!(grid.lines, resynced.lines);

    send(
        viewer.as_ref(),
        br#"{"type":"resize","cols":100,"rows":30}"#,
    );
    let resized = render_until_read(&mut app, &mut ipc, viewer.as_ref()).keyframe();
    assert_eq!((resized.header.cols, resized.header.rows), (100, 30));
    send(viewer.as_ref(), br#"{"type":"detach"}"#);
    wait_for(|| ipc.active_subscriber_count() == 0);

    let viewer = attach(&instance, SIZE);
    let subscribed = decode(&read(viewer.as_ref()));
    assert_eq!(
        (subscribed.kind.as_str(), subscribed.seq),
        ("subscribed", 1)
    );
    ipc.render_workspace(&mut app, false);
    let reattached = decode(&read(viewer.as_ref())).keyframe();
    assert!(reattached.frame_id() > resized.frame_id());
    assert_eq!(reattached.lines, resynced.lines);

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
            assert!(matches!(frame.kind.as_str(), "keyframe" | "delta"));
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
    let slow = attach(&instance, SIZE);
    assert_eq!(decode(&read(slow.as_ref())).kind, "subscribed");
    ipc.render_workspace(&mut app, false);
    thread::scope(|scope| {
        let list = scope.spawn(|| request_list(&instance, TIMEOUT));
        while !list.is_finished() {
            ipc.dispatch_pending(&mut app);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(list.join().unwrap().unwrap().terminals.is_empty());
    });
    wait_for(|| ipc.active_subscriber_count() == 0);
    let fresh = attach(&instance, SIZE);
    assert_eq!(decode(&read(fresh.as_ref())).kind, "subscribed");
    drop(fresh);
    wait_for(|| ipc.active_subscriber_count() == 0);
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
