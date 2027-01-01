use super::*;
use crossterm::event::{KeyCode, KeyModifiers};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::ipc::protocol::{
    self, WireErrorCode, WireRequest, WireResponse, MAX_REQUEST_FRAME_BYTES,
};
use crate::ipc::server::TerminalServer;
use crate::ipc::tests::runtime_root;
use crate::ipc::transport::{self, LocalStream};
use crate::ipc::DiscoveredInstance;
use ratatui::layout::Rect;
use std::sync::Arc;

const SIZE: Geometry = Geometry {
    cols: 100,
    rows: 30,
};
const TIMEOUT: Duration = Duration::from_secs(3);
const WIRE_SIZE: Geometry = Geometry { cols: 60, rows: 12 };

fn raw_workspace(instance: &DiscoveredInstance, size: Geometry) -> Arc<dyn LocalStream> {
    let deadline = Instant::now() + TIMEOUT;
    let stream = transport::connect(instance.endpoint(), deadline).unwrap();
    let request = WireRequest::attach_workspace(
        instance.instance_id(),
        serde_json::to_string(&size).unwrap(),
    );
    protocol::write_frame(
        stream.as_ref(),
        &protocol::encode_request(&request).unwrap(),
        MAX_REQUEST_FRAME_BYTES,
        deadline,
    )
    .unwrap();
    let subscribed = read_output(stream.as_ref());
    assert!(std::str::from_utf8(&subscribed)
        .unwrap()
        .contains("\"type\":\"subscribed\""));
    stream
}

fn read_output(stream: &dyn LocalStream) -> Vec<u8> {
    protocol::read_frame(stream, MAX_RESPONSE_FRAME_BYTES, Instant::now() + TIMEOUT).unwrap()
}

fn send_input(stream: &dyn LocalStream, input: Input) {
    protocol::write_frame(
        stream,
        &serde_json::to_vec(&input).unwrap(),
        attach::MAX_MESSAGE_BYTES,
        Instant::now() + TIMEOUT,
    )
    .unwrap();
}

fn wait_for(condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

#[test]
fn workspace_geometry_cap_admits_limit_and_rejects_cap_plus_one_before_stream_state() {
    let (_base, root) = runtime_root("workspace-geometry-cap");
    let (server, _dispatcher) = TerminalServer::start_headless_in(&root).unwrap();
    let instance = server.instance().unwrap();
    let tracker = server.thread_tracker();
    let baseline = crate::ipc::MAX_TRANSPORT_WORKERS + 2;
    assert!(wait_for(|| tracker.live() == baseline));

    let over_cap = Geometry {
        cols: 123,
        rows: 749,
    };
    assert_eq!(
        usize::from(over_cap.cols) * usize::from(over_cap.rows),
        super::frames::MAX_WORKSPACE_CELLS + 1
    );
    let deadline = Instant::now() + TIMEOUT;
    let stream = transport::connect(instance.endpoint(), deadline).unwrap();
    let request = WireRequest::attach_workspace(
        instance.instance_id(),
        serde_json::to_string(&over_cap).unwrap(),
    );
    protocol::write_frame(
        stream.as_ref(),
        &protocol::encode_request(&request).unwrap(),
        MAX_REQUEST_FRAME_BYTES,
        deadline,
    )
    .unwrap();
    let response: WireResponse = serde_json::from_slice(&read_output(stream.as_ref())).unwrap();
    assert_eq!(response.error.unwrap().code, WireErrorCode::InvalidGeometry);
    assert_eq!(server.active_subscriber_count(), 0);
    assert!(server.workspace_viewer(false).is_none());
    assert!(wait_for(|| tracker.live() == baseline));
    drop(stream);

    let at_cap = Geometry {
        cols: 146,
        rows: 631,
    };
    assert_eq!(
        usize::from(at_cap.cols) * usize::from(at_cap.rows),
        super::frames::MAX_WORKSPACE_CELLS
    );
    let stream = raw_workspace(instance, at_cap);
    assert_eq!(server.active_subscriber_count(), 1);
    assert!(server.workspace_viewer(false).is_some());
    drop(stream);
    assert!(wait_for(|| server.active_subscriber_count() == 0));
    assert!(wait_for(|| tracker.live() == baseline));
    server.shutdown();
    assert_eq!(tracker.live(), 0);
}

#[test]
fn workspace_closed_peer_releases_ordered_detach_without_app_poll() {
    let (_base, root) = runtime_root("workspace-detach-disconnect");
    let (server, _dispatcher) = TerminalServer::start_headless_in(&root).unwrap();
    let tracker = server.thread_tracker();
    let baseline = crate::ipc::MAX_TRANSPORT_WORKERS + 2;
    assert!(wait_for(|| tracker.live() == baseline));
    let instance = server.instance().unwrap();
    let stream = raw_workspace(instance, WIRE_SIZE);
    let viewer = server.workspace_viewer(false).unwrap();
    send_input(
        stream.as_ref(),
        Input::Paste {
            text: "x".repeat(MAX_PASTE_BYTES),
        },
    );
    for _ in 1..MAX_PENDING_INPUTS {
        send_input(
            stream.as_ref(),
            Input::Key {
                event: KeyCode::F(12).into(),
            },
        );
    }
    send_input(stream.as_ref(), Input::Detach);
    assert!(wait_for(|| matches!(
        viewer.mailbox.lock().unwrap().inputs.back(),
        Some(Input::Detach)
    )));
    {
        let queue = viewer.mailbox.lock().unwrap();
        assert_eq!(queue.inputs.len(), MAX_PENDING_INPUTS + 1);
        assert_eq!(queue.paste_bytes, MAX_PASTE_BYTES);
    }

    stream.cancel();
    drop(stream);
    let released = wait_for(|| server.active_subscriber_count() == 0);
    if !released {
        viewer.close();
    }
    assert!(released, "writer remained parked behind an ordered detach");
    assert!(wait_for(|| tracker.live() <= baseline));
    assert!(viewer.mailbox.lock().unwrap().inputs.is_empty());
    let replacement = raw_workspace(instance, WIRE_SIZE);
    let mut app = App::new();
    app.configure_headless_startup();
    let mut renderer = Renderer::default();
    renderer.render(
        &mut app,
        &server.workspace_viewer(false).unwrap(),
        false,
        false,
    );
    assert!(std::str::from_utf8(&read_output(replacement.as_ref()))
        .unwrap()
        .contains("\"type\":\"keyframe\""));
    assert!(!app.settings_open);
    drop(replacement);
    assert!(wait_for(|| server.active_subscriber_count() == 0));
    server.shutdown();
    assert_eq!(tracker.live(), 0);
}

fn fixture_render(id: u64, effects: Vec<String>, stopping: bool) -> Render {
    Render {
        frame_id: id,
        hit_revision: 1,
        cursor: Some((id as u16, 1)),
        buffer: Buffer::empty(Rect::new(0, 0, WIRE_SIZE.cols, WIRE_SIZE.rows)),
        effects,
        keyframe: stopping,
        stopping,
        initial: id == 1,
    }
}

#[test]
fn workspace_disconnect_in_each_stream_phase_releases_the_pair_of_workers() {
    let (_base, root) = runtime_root("workspace-abrupt-phases");
    let (server, _dispatcher) = TerminalServer::start_headless_in(&root).unwrap();
    let instance = server.instance().unwrap();
    let directory = instance.directory().to_owned();
    let tracker = server.thread_tracker();
    let baseline = crate::ipc::MAX_TRANSPORT_WORKERS + 2;
    assert!(wait_for(|| tracker.live() == baseline));

    for phase in ["initial", "delta", "resync", "resize", "backpressure"] {
        let stream = raw_workspace(instance, WIRE_SIZE);
        let viewer = server.workspace_viewer(false).unwrap();
        if phase != "initial" {
            viewer.publish(fixture_render(1, Vec::new(), false));
            assert!(std::str::from_utf8(&read_output(stream.as_ref()))
                .unwrap()
                .contains("\"type\":\"keyframe\""));
        }
        match phase {
            "delta" => {
                viewer.publish(fixture_render(2, vec!["pending clipboard".into()], false));
                // Read the length and delta tag, then drop the peer before
                // the application consumes either the delta or its effect.
                let mut prefix = [0; 19];
                let mut read = 0;
                while read < prefix.len() {
                    let count = stream
                        .read(&mut prefix[read..], Instant::now() + TIMEOUT)
                        .unwrap();
                    assert_ne!(count, 0);
                    read += count;
                }
                assert_eq!(&prefix[4..], br#"{"type":"delta""#);
            }
            "resync" => {
                send_input(stream.as_ref(), Input::Resync { have_frame_id: 0 });
                assert!(wait_for(|| viewer.mailbox.lock().unwrap().resync));
            }
            "resize" => {
                for cols in 60..124 {
                    send_input(stream.as_ref(), Input::Resize { cols, rows: 30 });
                }
                assert!(wait_for(|| matches!(
                    viewer.mailbox.lock().unwrap().inputs.as_slices().0,
                    [Input::Resize {
                        cols: 123,
                        rows: 30
                    }]
                )));
            }
            "backpressure" => {
                for _ in 0..=MAX_PENDING_INPUTS {
                    send_input(
                        stream.as_ref(),
                        Input::Key {
                            event: KeyCode::Char('k').into(),
                        },
                    );
                }
                assert!(wait_for(
                    || viewer.mailbox.lock().unwrap().inputs.len() == MAX_PENDING_INPUTS
                ));
            }
            _ => {}
        }
        drop(stream);
        assert!(
            wait_for(|| server.active_subscriber_count() == 0),
            "{phase}"
        );
        assert!(wait_for(|| tracker.live() == baseline), "{phase}");
        assert!(server.workspace_viewer(false).is_none(), "{phase}");
        assert!(viewer.mailbox.lock().unwrap().inputs.is_empty(), "{phase}");
        assert!(directory.is_dir());
    }

    let replacement = raw_workspace(instance, WIRE_SIZE);
    let viewer = server.workspace_viewer(false).unwrap();
    viewer.publish(fixture_render(1, Vec::new(), false));
    assert!(std::str::from_utf8(&read_output(replacement.as_ref()))
        .unwrap()
        .contains("\"type\":\"keyframe\""));
    // A partial input frame from a peer that remains connected has a
    // transfer deadline independent of idle time.
    protocol::write_all_deadline(replacement.as_ref(), &[0], Instant::now() + TIMEOUT).unwrap();
    assert!(wait_for(|| server.active_subscriber_count() == 0));
    drop(replacement);
    // A direct server shutdown also wakes a reader parked on input space.
    let parked = raw_workspace(instance, WIRE_SIZE);
    let viewer = server.workspace_viewer(false).unwrap();
    for _ in 0..=MAX_PENDING_INPUTS {
        send_input(
            parked.as_ref(),
            Input::Key {
                event: KeyCode::Char('k').into(),
            },
        );
    }
    assert!(wait_for(
        || viewer.mailbox.lock().unwrap().inputs.len() == MAX_PENDING_INPUTS
    ));
    server.shutdown();
    assert_eq!(tracker.live(), 0);
    assert!(!directory.exists());
}

#[test]
fn workspace_shutdown_reserves_final_frame_behind_full_clipboard_queue() {
    let viewer = Viewer::new(WIRE_SIZE);
    for id in 1..=MAX_PENDING_RENDERS as u64 {
        viewer.publish(fixture_render(id, vec![format!("effect {id}")], false));
    }
    let final_id = MAX_PENDING_RENDERS as u64 + 1;
    viewer.publish(fixture_render(final_id, vec!["final effect".into()], true));
    viewer.reader_closed();
    for id in 1..=final_id {
        let Output::Render(render) = viewer.next_output() else {
            panic!("lost frame {id}")
        };
        assert_eq!(render.frame_id, id);
        assert_eq!(render.stopping, id == final_id);
        if id == final_id {
            assert_eq!(render.effects, ["final effect"]);
        } else {
            assert_eq!(render.effects, [format!("effect {id}")]);
        }
    }
    assert!(matches!(viewer.next_output(), Output::Stopping));
}

#[test]
fn workspace_dispatch_yields_with_a_full_queue_and_consumes_detach_in_order() {
    let viewer = Viewer::new(WIRE_SIZE);
    let mut app = App::new();
    app.configure_headless_startup();
    let mut renderer = Renderer::default();
    for _ in 0..MAX_PENDING_INPUTS {
        assert!(viewer.enqueue(Input::Key {
            event: KeyEvent::new_with_kind(
                KeyCode::Char('k'),
                KeyModifiers::NONE,
                KeyEventKind::Release
            ),
        }));
    }
    assert!(viewer.detach());
    renderer.render(&mut app, &viewer, false, false);
    for count in (MAX_INPUTS_PER_POLL..=MAX_PENDING_INPUTS).step_by(MAX_INPUTS_PER_POLL) {
        assert!(
            renderer
                .render(&mut app, &viewer, false, false)
                .more_pending
        );
        assert_eq!(
            viewer.mailbox.lock().unwrap().inputs.len(),
            MAX_PENDING_INPUTS + 1 - count
        );
    }
    assert!(
        !renderer
            .render(&mut app, &viewer, false, false)
            .more_pending
    );
    assert!(matches!(viewer.next_output(), Output::Render(_)));
    assert!(matches!(viewer.next_output(), Output::Closed));
    assert!(!app.quit);
}

fn mouse(
    kind: MouseEventKind,
    column: u16,
    row: u16,
    displayed_frame_id: u64,
    hit_revision: u64,
) -> Input {
    Input::Mouse {
        event: MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        displayed_frame_id,
        hit_revision,
    }
}

#[test]
fn workspace_input_backpressures_and_coalesces_only_adjacent_compatible_events() {
    let viewer = Viewer::new(SIZE);
    for _ in 0..MAX_PENDING_INPUTS {
        assert!(viewer.enqueue(Input::Key {
            event: KeyCode::Char('x').into()
        }));
    }
    thread::scope(|scope| {
        let (done, result) = mpsc::channel();
        let queue = &viewer;
        scope.spawn(move || {
            done.send(queue.enqueue(Input::Paste { text: "end".into() }))
                .unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(30)).is_err());
        for _ in 0..MAX_PENDING_INPUTS {
            assert!(matches!(viewer.pop_input(), Some(Input::Key { .. })));
        }
        assert!(result.recv_timeout(Duration::from_secs(1)).unwrap());
        assert!(matches!(viewer.pop_input(), Some(Input::Paste { text }) if text == "end"));
    });

    let resize = |cols| Input::Resize { cols, rows: 30 };
    let motion = |column, revision| mouse(MouseEventKind::Moved, column, 3, 1, revision);
    for input in [
        resize(105),
        resize(110),
        motion(1, 4),
        motion(2, 4),
        motion(3, 5),
        resize(120),
        motion(4, 5),
        Input::Paste { text: "a".into() },
        motion(5, 5),
    ] {
        assert!(viewer.enqueue(input));
    }
    viewer.detach();
    assert!(matches!(
        viewer.pop_input(),
        Some(Input::Resize { cols: 110, .. })
    ));
    for column in [2, 3] {
        assert!(
            matches!(viewer.pop_input(), Some(Input::Mouse { event, .. }) if event.column == column)
        );
    }
    assert!(matches!(
        viewer.pop_input(),
        Some(Input::Resize { cols: 120, .. })
    ));
    assert!(matches!(viewer.pop_input(), Some(Input::Mouse { event, .. }) if event.column == 4));
    assert!(matches!(viewer.pop_input(), Some(Input::Paste { text }) if text == "a"));
    assert!(matches!(viewer.pop_input(), Some(Input::Mouse { event, .. }) if event.column == 5));
    assert!(matches!(viewer.pop_input(), Some(Input::Detach)));
}

#[test]
fn workspace_mouse_uses_hit_revision_and_pins_drag_through_resize() {
    use MouseEventKind::{Down, Drag, Moved, ScrollDown, Up};
    let left = MouseButton::Left;
    let mut app = App::new();
    app.configure_headless_startup();
    app.split_focused_layout(crate::bsp::Dir::Horizontal, 0.5)
        .unwrap();
    let viewer = Viewer::new(SIZE);
    let mut renderer = Renderer::default();
    renderer.render(&mut app, &viewer, false, false);
    let first = renderer.frame_id;
    let revision = renderer.hit_revision;
    let divider = app.hits.dividers[0];
    let (x, y) = (divider.line.x, divider.line.y + 3);

    // Advance frame ids through style changes while retaining the same mouse
    // projection. Old-frame moves and presses still have current hit targets.
    for theme in [
        crate::appearance::Theme::Ocean,
        crate::appearance::Theme::Slate,
    ] {
        app.theme = theme;
        renderer.render(&mut app, &viewer, true, false);
    }
    assert!(renderer.frame_id > first);
    assert_eq!(renderer.hit_revision, revision);
    for column in 0..1000 {
        assert!(viewer.enqueue(mouse(Moved, column % 100, y, first, revision)));
    }
    assert!(viewer.enqueue(mouse(Drag(left), x + 5, y, first, revision)));
    assert!(viewer.enqueue(mouse(Down(left), x, y, first, revision - 1)));
    assert!(viewer.enqueue(mouse(ScrollDown, x, y, first, revision - 1)));
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(renderer.gesture, None);
    assert_eq!(app.hits.dividers[0].ratio, divider.ratio);
    let scroll = MouseEvent {
        kind: ScrollDown,
        row: y,
        column: x,
        modifiers: KeyModifiers::NONE,
    };
    assert!(!renderer.accept_mouse(scroll, first, revision - 1));
    assert!(renderer.accept_mouse(scroll, first, revision));

    assert!(viewer.enqueue(mouse(Down(left), x, y, first, revision)));
    assert!(viewer.enqueue(Input::Resize {
        cols: 120,
        rows: 36
    }));
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(renderer.gesture.map(|(button, _)| button), Some(left));
    assert!(renderer.hit_revision > revision);
    assert!(viewer.enqueue(mouse(Drag(left), x + 12, y, first, revision)));
    assert!(viewer.enqueue(mouse(Up(left), x + 12, y, first, revision)));
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(renderer.gesture, None);
    let ratio = app.hits.dividers[0].ratio;
    assert!(
        ratio > divider.ratio,
        "pinned drag did not resize the divider"
    );

    assert!(viewer.enqueue(mouse(
        Drag(left),
        x - 10,
        y,
        renderer.frame_id,
        renderer.hit_revision
    )));
    assert!(viewer.enqueue(mouse(
        Up(left),
        x - 10,
        y,
        renderer.frame_id,
        renderer.hit_revision
    )));
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(app.hits.dividers[0].ratio, ratio);
}

#[test]
fn workspace_existing_hit_targets_reject_stale_mouse_after_focus_and_wall_scroll() {
    let mut app =
        App::load_recording("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.set_wall_size(crate::Size::Large);
    let left = app.focused_pane();
    let right = app
        .split_focused_layout(crate::bsp::Dir::Horizontal, 0.45)
        .unwrap();
    app.set_kind_in(right, crate::PaneKind::Wall);
    let viewer = Viewer::new(Geometry {
        cols: 100,
        rows: 16,
    });
    let mut renderer = Renderer::default();
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(app.focused_pane(), right);
    let (frame, revision) = (renderer.frame_id, renderer.hit_revision);
    let left_body = app
        .hits
        .wall_bodies
        .iter()
        .find(|(pane, _)| *pane == left)
        .unwrap()
        .1;
    let right_body = app
        .hits
        .wall_bodies
        .iter()
        .find(|(pane, _)| *pane == right)
        .unwrap()
        .1;
    let click = MouseEventKind::Down(MouseButton::Left);

    assert!(viewer.enqueue(mouse(
        click,
        left_body.x + 2,
        left_body.y + 2,
        frame,
        revision
    )));
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(app.focused_pane(), left);
    assert!(renderer.hit_revision > revision);
    let next = Viewer::new(Geometry {
        cols: 100,
        rows: 16,
    });
    renderer.render(&mut app, &next, false, false);
    assert_eq!(
        renderer.gesture, None,
        "a new viewer inherited the old pressed button"
    );
    assert!(next.enqueue(mouse(
        click,
        right_body.x + 2,
        right_body.y + 2,
        frame,
        revision
    )));
    renderer.render(&mut app, &next, false, false);
    assert_eq!(app.focused_pane(), left);

    let previous = app.hits.blocks.clone();
    let (frame, revision) = (renderer.frame_id, renderer.hit_revision);
    let scroll = app.hits.wall_max_scroll;
    assert!(scroll > app.hits.wall_scroll);
    app.scroll_wall_to(scroll);
    renderer.render(&mut app, &next, true, false);
    assert_eq!(app.hits.wall_scroll, scroll);
    let changed = previous
        .iter()
        .find_map(|(old, before)| {
            app.hits.blocks.iter().find_map(|(new, after)| {
                let overlap = before.intersection(*after).intersection(left_body);
                (old != new && !overlap.is_empty()).then_some(overlap)
            })
        })
        .expect("wall scroll did not change any visible mouse target");
    assert!(renderer.hit_revision > revision);
    assert!(next.enqueue(mouse(click, changed.x, changed.y, frame, revision)));
    assert!(next.enqueue(mouse(
        MouseEventKind::ScrollDown,
        changed.x,
        changed.y,
        frame,
        revision
    )));
    renderer.render(&mut app, &next, false, false);
    assert_eq!(renderer.gesture, None);
    assert_eq!(app.hits.wall_scroll, scroll);
}
