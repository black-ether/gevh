//! Explicit tab identity, ownership and lifecycle regressions (L4.1c.2).

use super::*;
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn mouse_click(app: &mut App, rect: Rect) {
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );
}

#[test]
fn tab_ids_stay_stable_when_neighboring_tabs_close() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.add_session_tab(pane);
    let wall_id = app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap();
    let extra_id = app
        .tab_id_for_kind(pane, pane::Kind::SessionTab(1))
        .unwrap();
    let detail_id = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    let wall_view = app.view_id(pane, None).unwrap();
    let extra_view = app.view_id(pane, Some(1)).unwrap();

    // Close the Detail neighbor, then reactivate the surviving Session tab.
    app.set_kind_in(pane, pane::Kind::Detail);
    app.close_focused_tab();
    let strip = app.win.tab_strip(pane).unwrap();
    assert!(!strip.contains(detail_id));
    assert!(strip.contains(wall_id));
    assert!(strip.contains(extra_id));
    assert_eq!(app.tab_id_for_kind(pane, pane::Kind::Wall), Some(wall_id));
    assert_eq!(
        app.tab_id_for_kind(pane, pane::Kind::SessionTab(1)),
        Some(extra_id)
    );
    assert_eq!(app.view_id(pane, None), Some(wall_view));
    assert_eq!(app.view_id(pane, Some(1)), Some(extra_view));

    app.set_kind_in(pane, pane::Kind::Wall);
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(wall_id));
}

#[test]
fn closed_tab_id_cannot_resolve_to_a_new_tab() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let session = app.current_session_id();
    let old_tab = app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap();
    let old_view = app.view_id(pane, None).unwrap();

    app.close_focused_tab();
    assert!(!app.win.tab_strip(pane).unwrap().contains(old_tab));
    assert!(!app.win.views.contains(old_view));
    assert_eq!(app.view_id(pane, None), None);
    assert_eq!(app.session_count(), 1);
    assert_eq!(app.current_session_id(), session);

    app.set_kind_in(pane, pane::Kind::Wall);
    let new_tab = app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap();
    let new_view = app.view_id(pane, None).unwrap();
    assert_ne!(new_tab, old_tab, "a closed identity is never reused");
    assert_ne!(
        new_view, old_view,
        "a reopened Session tab has a fresh view"
    );
    assert!(!app.win.tab_strip(pane).unwrap().contains(old_tab));
    assert_eq!(app.view_session(new_view), session);

    // A stale identity cannot activate anything; the active tab stays put.
    let active = app.win.tab_strip(pane).unwrap().active_tab().unwrap().id();
    assert!(!app.activate_tab(pane, old_tab));
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(active));
}

#[test]
fn tab_activation_preserves_independent_session_views() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.add_session_tab(pane);
    let wall_id = app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap();
    let extra_id = app
        .tab_id_for_kind(pane, pane::Kind::SessionTab(1))
        .unwrap();
    let wall_view = app.view_id(pane, None).unwrap();
    let extra_view = app.view_id(pane, Some(1)).unwrap();
    {
        let wall = app.win.views.get_mut(wall_view);
        wall.set_mode(WallMode::Round);
        wall.sel = Some(3);
        wall.scroll = 7;
        wall.size = Size::Large;
    }
    {
        let extra = app.win.views.get_mut(extra_view);
        extra.set_mode(WallMode::Context);
        extra.sel = Some(1);
        extra.scroll = 2;
        extra.size = Size::Micro;
    }

    assert!(app.activate_tab(pane, extra_id));
    assert!(app.activate_tab(pane, wall_id));
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(wall_id));

    // Mouse selection uses the stable hit identity too.
    let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let extra_rect = app
        .hits
        .tabs
        .iter()
        .find(|(id, owner, _)| *id == extra_id && *owner == pane)
        .unwrap()
        .2;
    mouse_click(&mut app, extra_rect);
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(extra_id));

    let wall = app.win.views.get(wall_view);
    assert_eq!(
        (wall.sel, wall.scroll, wall.mode),
        (Some(3), 7, WallMode::Round)
    );
    assert_eq!(wall.size, Size::Large);
    let extra = app.win.views.get(extra_view);
    assert_eq!(
        (extra.sel, extra.scroll, extra.mode),
        (Some(1), 2, WallMode::Context)
    );
    assert_eq!(extra.size, Size::Micro);
}

#[test]
fn closing_a_session_tab_destroys_its_view_not_its_session() {
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let session = app.current_session_id();
    let snapshot = app.snapshot().unwrap() as *const crate::session::Session;
    let playback = app.playback().unwrap() as *const Playback;
    let view = app.view_id(0, None).unwrap();
    let tab = app.tab_id_for_kind(0, pane::Kind::Wall).unwrap();

    app.close_focused_tab();
    assert!(!app.win.tab_strip(0).unwrap().contains(tab));
    assert!(!app.win.views.contains(view));
    assert_eq!(app.session_count(), 1);
    assert_eq!(app.current_session_id(), session);
    assert!(std::ptr::eq(snapshot, app.snapshot().unwrap()));
    assert!(std::ptr::eq(playback, app.playback().unwrap()));

    app.set_kind_in(0, pane::Kind::Wall);
    let reopened = app.view_id(0, None).unwrap();
    assert_ne!(reopened, view);
    assert_eq!(app.view_session(reopened), session);
}

#[test]
fn stale_mouse_tab_hit_cannot_activate_replacement_tab() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let old = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    let rect = app
        .hits
        .tabs
        .iter()
        .find(|(id, owner, _)| *id == old && *owner == pane)
        .unwrap()
        .2;

    app.set_kind_in(pane, pane::Kind::Detail);
    app.close_focused_tab();
    app.set_kind_in(pane, pane::Kind::Detail);
    let replacement = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    assert_ne!(replacement, old);
    app.set_kind_in(pane, pane::Kind::Wall);
    let wall = app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap();

    // The last frame still names the closed tab at the same coordinates where
    // its replacement is now drawn.
    app.hits.tabs = vec![(old, pane, rect)];
    mouse_click(&mut app, rect);
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(wall));
    assert!(app.win.tab_strip(pane).unwrap().contains(replacement));
    assert_eq!(app.kind_in(pane), pane::Kind::Wall);
}

#[test]
fn every_terminal_tab_resolves_its_own_shell_without_mirroring() {
    let mut app = App::new();
    let home = app.win.layout.focus();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let other = app.win.layout.focus();
    let other_shell = app.focused_shell_id();
    app.win.layout.set_focus(home);
    let missing_one = app.insert_missing_shell(
        home,
        std::path::PathBuf::from("missing-one"),
        "unavailable".into(),
    );
    let missing_two = app.insert_missing_shell(
        home,
        std::path::PathBuf::from("missing-two"),
        "unavailable".into(),
    );
    assert_ne!(missing_one, missing_two);

    fn shells_in(app: &App, pane: crate::bsp::PaneId) -> Vec<ShellId> {
        app.win
            .tab_strip(pane)
            .into_iter()
            .flat_map(|strip| strip.tabs().iter())
            .filter_map(|tab| match tab.kind() {
                TabKind::Shell(shell) => Some(shell),
                _ => None,
            })
            .collect()
    }
    assert_eq!(shells_in(&app, home), vec![missing_one, missing_two]);
    assert_eq!(shells_in(&app, other), vec![other_shell]);
    assert_eq!(
        app.ws.missing_shell(missing_one).unwrap().path,
        std::path::PathBuf::from("missing-one")
    );
    assert_eq!(
        app.ws.missing_shell(missing_two).unwrap().path,
        std::path::PathBuf::from("missing-two")
    );
    assert!(app.ws.shells.contains_key(&other_shell));

    for (pane, shell) in [
        (home, missing_one),
        (home, missing_two),
        (other, other_shell),
    ] {
        assert_eq!(
            app.win
                .tabs
                .values()
                .flat_map(|strip| strip.tabs().iter())
                .filter(|tab| tab.kind() == TabKind::Shell(shell))
                .count(),
            1,
            "shell {shell:?} has one explicit placement"
        );
        assert!(app.tab_is_open(pane, pane::Kind::Shell(shell)));
    }

    // Selecting another pane's private terminal cannot mirror its tab.
    app.set_kind_in(home, pane::Kind::Shell(other_shell));
    assert!(!app.tab_is_open(home, pane::Kind::Shell(other_shell)));
    assert_eq!(shells_in(&app, home), vec![missing_one, missing_two]);
    assert_eq!(shells_in(&app, other), vec![other_shell]);
}

#[test]
fn terminal_tabs_reference_shells_and_occupy_one_strip() {
    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let other = app.win.layout.focus();
    let other_shell = app.focused_shell_id();
    let other_tab = app
        .tab_id_for_kind(other, pane::Kind::Shell(other_shell))
        .unwrap();
    let home = 0;
    assert_eq!(
        app.tab_id_for_kind(home, pane::Kind::Shell(other_shell)),
        None,
        "a pane-owned terminal is placed only in the pane that opened it"
    );
    app.win.layout.set_focus(home);
    app.try_open_shell(&crate::shell::executable()).unwrap();
    let home_shell = app.focused_shell_id();
    let home_tab = app
        .tab_id_for_kind(home, pane::Kind::Shell(home_shell))
        .unwrap();
    assert_ne!(home_tab, other_tab);
    for (pane, shell) in [(home, home_shell), (other, other_shell)] {
        assert!(!app.ws.is_shared(shell));
        assert_eq!(
            app.win
                .tabs
                .values()
                .flat_map(|strip| strip.tabs().iter())
                .filter(|tab| tab.kind() == TabKind::Shell(shell))
                .count(),
            1,
            "shell {shell:?} is placed in exactly one pane strip"
        );
        assert!(app
            .tab_id_for_kind(pane, pane::Kind::Shell(shell))
            .is_some());
    }
    let strip = app.win.tab_strip(home).unwrap();
    assert!(strip
        .tab(home_tab)
        .is_some_and(|tab| tab.kind() == TabKind::Shell(home_shell)));
    let strip = app.win.tab_strip(other).unwrap();
    assert!(strip
        .tab(other_tab)
        .is_some_and(|tab| tab.kind() == TabKind::Shell(other_shell)));

    app.close_focused_tab();
    assert!(!app.win.tab_strip(home).unwrap().contains(home_tab));
    assert!(!app.ws.shells.contains_key(&home_shell));
    assert!(app.win.tab_strip(other).unwrap().contains(other_tab));
    assert!(app.ws.shells.contains_key(&other_shell));
    assert!(!app.ws.shells.get_mut(&other_shell).unwrap().exited());
}

#[test]
fn tab_cycling_and_ctrl_g_use_explicit_strip_identity() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    let ids = [
        app.tab_id_for_kind(pane, pane::Kind::Wall).unwrap(),
        app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap(),
        app.tab_id_for_kind(pane, pane::Kind::Answer).unwrap(),
        app.tab_id_for_kind(pane, pane::Kind::System).unwrap(),
        app.tab_id_for_kind(pane, pane::Kind::Changes).unwrap(),
    ];
    let order: Vec<_> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.id())
        .collect();
    assert_eq!(order, ids);

    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL), 5);
    assert_eq!(app.kind(), pane::Kind::Detail);
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(ids[1]));
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL), 5);
    assert_eq!(app.kind(), pane::Kind::Answer);
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL), 5);
    assert_eq!(app.kind(), pane::Kind::Detail);

    app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL), 5);
    assert_eq!(app.kind(), pane::Kind::Wall);
    assert_eq!(app.win.tab_strip(pane).unwrap().active(), Some(ids[0]));
    let order_after: Vec<_> = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .map(|tab| tab.id())
        .collect();
    assert_eq!(order_after, ids, "cycling keeps order and identities");
}

#[test]
fn detail_state_is_keyed_by_tab_identity_and_reopening_starts_fresh() {
    let mut app = App::new();
    let pane = app.win.layout.focus();
    app.set_kind_in(pane, pane::Kind::Detail);
    let first_tab = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    app.detail_view_mut(pane).pinned = Some(DetailTarget::new(
        app.current_session_id(),
        DetailId::Demo(99),
    ));
    app.detail_view_mut(pane).viewport.event = Some(DetailTarget::new(
        app.current_session_id(),
        DetailId::Demo(99),
    ));
    assert!(app.win.details.contains_key(&first_tab));

    app.close_focused_tab();
    assert!(!app.win.details.contains_key(&first_tab));
    app.set_kind_in(pane, pane::Kind::Detail);
    let second_tab = app.tab_id_for_kind(pane, pane::Kind::Detail).unwrap();
    assert_ne!(second_tab, first_tab);
    assert!(!app.win.details.contains_key(&second_tab));
    app.prepare_detail(pane);
    assert!(app.win.details.contains_key(&second_tab));
    assert!(app.detail_view(pane).unwrap().pinned.is_none());
}

#[test]
fn explicit_tab_order_and_active_tab_survive_a_layout_round_trip() {
    let saved = "focus 0\npane 0\n\n0|system|||system,detail,session,answer|0\n";
    let mut app = App::new();
    app.restore_layout(saved).unwrap();
    let strip = app.win.tab_strip(0).unwrap();
    let order: Vec<_> = strip.tabs().iter().map(|tab| tab.legacy_kind()).collect();
    assert_eq!(
        order,
        [
            pane::Kind::System,
            pane::Kind::Detail,
            pane::Kind::Wall,
            pane::Kind::Answer
        ]
    );
    assert_eq!(app.kind_in(0), pane::Kind::System);
    assert_eq!(app.layout_preferences(), saved);
}
