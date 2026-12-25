use super::*;

// Everything a view decides about how it is shown and inspected. Two of these
// must be equal when only one view was rendered or navigated.
#[derive(Debug, PartialEq)]
struct StateInspection {
    size: Size,
    sel: Option<usize>,
    scroll: usize,
    follow: bool,
    left: usize,
    panned: bool,
    slots: usize,
    anchor: Option<(DetailTarget, usize)>,
    reveal: bool,
    flow: (u16, usize, usize),
}

#[derive(Debug, PartialEq)]
pub(super) struct Inspection {
    pub(super) mode: WallMode,
    pub(super) size: Size,
    pub(super) sel: Option<usize>,
    scroll: usize,
    pub(super) follow: bool,
    left: usize,
    panned: bool,
    slots: usize,
    anchor: Option<(DetailTarget, usize)>,
    reveal: bool,
    flow: (u16, usize, usize),
    states: Vec<(WallMode, StateInspection)>,
}

use crate::bsp::{Dir, PaneId};
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};

pub(super) fn app_with_events(count: usize) -> App {
    let mut app = App::new();
    {
        let demo = app.demo_mut().expect("a fresh workspace runs the demo");
        demo.session = crate::data::Session::generate_stress(count);
        demo.arrived = count;
        demo.clock_ms = demo.session.total_ms;
        for (index, event) in demo.session.events.iter_mut().enumerate() {
            event.title = format!("Brick {index}");
            event.output = (0..48)
                .map(|row| {
                    format!("Brick {index}, context row {row} with wrapping at narrow widths")
                })
                .collect();
        }
    }
    app.view_mut().sel = Some(0);
    app
}

pub(super) fn two_panes(app: &mut App, kind: Kind) -> (PaneId, PaneId) {
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.67).unwrap();
    app.set_kind_in(left, kind);
    app.set_kind_in(right, kind);
    app.win.layout.set_focus(left);
    (left, right)
}

/// The wall body a pane drew: the rectangle its mouse events land in.
pub(super) fn wall_body(app: &App, pane: PaneId) -> Rect {
    app.hits
        .wall_bodies
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, body)| *body)
        .unwrap_or_else(|| panic!("pane {pane} drew no Session wall"))
}

/// The slot and rectangle of the `nth` tile one pane drew, in draw order.
pub(super) fn tile(app: &App, pane: PaneId, nth: usize) -> (usize, Rect) {
    let body = wall_body(app, pane);
    app.hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .nth(nth)
        .copied()
        .unwrap_or_else(|| panic!("pane {pane} drew no Session tile {nth}"))
}

pub(super) fn wheel(app: &mut App, kind: MouseEventKind, pane: PaneId) {
    let body = wall_body(app, pane);
    mouse(app, kind, body.x + 1, body.y + 1);
}

pub(super) fn mode_button_for(app: &App, pane: PaneId, mode: WallMode) -> Rect {
    app.hits
        .mode_buttons
        .iter()
        .find(|(id, _, button_mode)| *id == pane && *button_mode == mode)
        .map(|(_, rect, _)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} drew no {mode:?} mode label"))
}

pub(super) fn mode_button(app: &App, pane: PaneId) -> Rect {
    mode_button_for(app, pane, WallMode::Context)
}

pub(super) fn tab_rect(app: &App, pane: PaneId, kind: Kind) -> Rect {
    let tab = app
        .tab_id_for_kind(pane, kind)
        .unwrap_or_else(|| panic!("pane {pane} has no {kind:?} tab in its strip"));
    app.hits
        .tabs
        .iter()
        .find(|(id, owner, _)| *id == tab && *owner == pane)
        .map(|(_, _, rect)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} drew no {kind:?} tab"))
}

pub(super) fn imported_session() -> crate::session::Session {
    crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap()
}

pub(super) fn inspection(app: &App, id: SessionViewId) -> Inspection {
    let view = app.win.views.get(id);
    let state_inspection = |mode: WallMode| {
        let state = view.state(mode);
        StateInspection {
            size: state.size,
            sel: state.sel,
            scroll: state.scroll,
            follow: state.follow,
            left: state.left,
            panned: state.context_panned,
            slots: state.slots,
            anchor: state.wall_anchor.clone(),
            reveal: state.reveal_mapped,
            flow: (state.flow.width, state.flow.count, state.flow.rows),
        }
    };
    Inspection {
        mode: view.mode,
        size: view.size,
        sel: view.sel,
        scroll: view.scroll,
        follow: view.follow,
        left: view.left,
        panned: view.context_panned,
        slots: view.slots,
        anchor: view.wall_anchor.clone(),
        reveal: view.reveal_mapped,
        flow: (view.flow.width, view.flow.count, view.flow.rows),
        states: WallMode::ALL
            .into_iter()
            .map(|mode| (mode, state_inspection(mode)))
            .collect(),
    }
}

/// Selection, scroll and Follow: what a view remembers about where it is.
pub(super) fn position(app: &App, view: SessionViewId) -> (Option<usize>, usize, bool) {
    let view = app.win.views.get(view);
    (view.sel, view.scroll, view.follow)
}

pub(super) fn identity(app: &App, view: SessionViewId) -> Option<DetailTarget> {
    app.win
        .views
        .get(view)
        .sel
        .filter(|&slot| slot < app.win.views.get(view).slots)
        .map(|slot| app.slot_id(view, slot))
}

pub(super) fn recording(name: &str) -> App {
    App::load_recording("codex", &std::path::Path::new("tests/fixtures").join(name)).unwrap()
}

/// Advance the one shared playback clock to `target`, delivering every batch due by
/// then. Bounded batches mean one call may not carry the whole prefix.
pub(super) fn play_to(app: &mut App, target: Instant) {
    for _ in 0..64 {
        let before = app
            .snapshot()
            .map_or(0, |snapshot| snapshot.raw_records.len());
        app.advance_playback(target);
        let after = app
            .snapshot()
            .map_or(0, |snapshot| snapshot.raw_records.len());
        if after == before {
            break;
        }
    }
}

/// The slots one pane drew tiles for, in draw order.
pub(super) fn drawn_slots(app: &App, pane: PaneId) -> Vec<usize> {
    let body = wall_body(app, pane);
    app.hits
        .blocks
        .iter()
        .filter(|(_, rect)| body.contains((rect.x, rect.y).into()))
        .map(|(slot, _)| *slot)
        .collect()
}

/// The rectangle one pane drew for a specific slot.
pub(super) fn block_for(app: &App, pane: PaneId, slot: usize) -> Rect {
    let body = wall_body(app, pane);
    app.hits
        .blocks
        .iter()
        .find(|(s, rect)| *s == slot && body.contains((rect.x, rect.y).into()))
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("pane {pane} did not draw slot {slot}"))
}

pub(super) fn frame(app: &mut App, terminal: &mut Terminal<TestBackend>) {
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
}

pub(super) fn body_text(app: &App, terminal: &Terminal<TestBackend>, pane: PaneId) -> String {
    let (_, area) = app
        .hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id == pane)
        .unwrap();
    let buffer = terminal.backend().buffer();
    (area.top()..area.bottom())
        .map(|y| {
            (area.left()..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

pub(super) fn key(app: &mut App, code: KeyCode) {
    // Text pages use their own height, even with a different Session height.
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 2);
}

pub(super) fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        2,
    );
}

pub(super) fn click(app: &mut App, area: Rect) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), area.x, area.y);
}

pub(super) fn alt_z(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT), 5);
}
