use super::*;
use crossterm::event::{KeyCode, KeyModifiers};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const SIZE: Geometry = Geometry {
    cols: 100,
    rows: 30,
};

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
    assert!(!renderer.accept_mouse(ScrollDown, first, revision - 1));
    assert!(renderer.accept_mouse(ScrollDown, first, revision));

    assert!(viewer.enqueue(mouse(Down(left), x, y, first, revision)));
    assert!(viewer.enqueue(Input::Resize {
        cols: 120,
        rows: 36
    }));
    renderer.render(&mut app, &viewer, false, false);
    assert_eq!(renderer.gesture, Some(left));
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
