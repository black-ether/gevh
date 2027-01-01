//! Q4-P6e: pane lifetime is independent of tab and resource lifetime.

use super::test_support::*;
use super::workspace::{SessionSource, StaticSession};
use super::*;
use crate::bsp::Dir;
use crate::selection::{DocPosition, Selection, TextArea};
use crate::session::flow::FlowPlace;
use ratatui::{backend::TestBackend, Terminal};

fn two_static_sessions() -> (App, SessionId, SessionId) {
    let mut app = App::from_session(imported_session());
    let first = app.current_session_id();
    let second = app
        .ws
        .insert_synthetic(SessionSource::Static(StaticSession {
            snapshot: imported_session(),
        }));
    app.sync_session(second);
    (app, first, second)
}

fn detail_pane(app: &mut App, from: crate::bsp::PaneId) -> crate::bsp::PaneId {
    let detail = app.win.layout.split(from, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(detail, pane::Kind::Detail);
    // The following Detail owns no Session view of its own.
    for slot in [pane::Kind::Wall] {
        if let Some(tab) = app.tab_id_for_kind(detail, slot) {
            app.remove_tab(detail, tab);
        }
    }
    detail
}

fn frame_text(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    terminal.backend().to_string()
}

fn detail_selection(app: &mut App, pane: crate::bsp::PaneId) {
    let target = app.detail_id(pane);
    let key = app
        .detail_document_key(pane, false, 60, target)
        .expect("detail document key");
    let area = TextArea {
        pane,
        kind: pane::Kind::Detail,
        rect: Rect::new(0, 0, 60, 12),
        gutter: None,
    };
    let position = DocPosition {
        place: Some(FlowPlace::Session),
        order: 0,
        line: 0,
        char: 0,
    };
    app.selection = Some(Selection::new_detail(area, key, position));
}

#[test]
fn closing_last_terminal_tab_leaves_focusable_empty_pane_and_cleans_pty() {
    let mut app = App::new();
    app.split_focused(Dir::Horizontal);
    let pane = app.win.layout.focus();
    let shell = app.focused_shell_id();
    assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 1);
    assert!(app.can_close_focused_tab());
    app.close_focused_tab();

    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.win.layout.focus(), pane);
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    assert!(!app.ws.shells.contains_key(&shell));
    assert!(app.detached_terminals().is_empty());
    assert!(!app.quit && !app.confirm_quit);
    assert!(!app.can_close_focused_tab());

    // The empty pane still accepts new content without changing focus.
    app.set_kind_in(pane, pane::Kind::Detail);
    assert_eq!(app.win.layout.focus(), pane);
    assert_eq!(app.kind_in(pane), pane::Kind::Detail);
    assert!(app.tab_is_open(pane, pane::Kind::Detail));
}

#[test]
fn closing_last_session_and_detail_tabs_is_supported() {
    for kind in [pane::Kind::Wall, pane::Kind::Detail] {
        let mut app = App::from_session(imported_session());
        let pane = app.win.layout.focus();
        for other in [
            pane::Kind::Wall,
            pane::Kind::Detail,
            pane::Kind::Answer,
            pane::Kind::System,
            pane::Kind::Changes,
        ] {
            if other != kind {
                if let Some(tab) = app.tab_id_for_kind(pane, other) {
                    app.remove_tab(pane, tab);
                }
            }
        }
        app.set_kind_in(pane, kind);
        assert_eq!(app.win.tab_strip(pane).unwrap().tabs().len(), 1);
        assert!(app.can_close_focused_tab());
        app.close_focused_tab();
        assert_eq!(app.win.layout.pane_count(), 1, "{kind:?}");
        assert_eq!(app.kind_in(pane), pane::Kind::Empty, "{kind:?}");
        assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
        assert_eq!(app.win.layout.focus(), pane);
    }
}

#[test]
fn closing_final_session_view_clears_following_detail_state() {
    let mut app = App::from_session(imported_session());
    let session = app.current_session_id();
    let pane = app.win.layout.focus();
    app.view_mut().sel = Some(0);
    let detail = detail_pane(&mut app, pane);
    frame_text(&mut app);
    assert!(app.detail_id(detail).is_some());
    assert!(app.detail_copy_available(detail));
    detail_selection(&mut app, detail);
    app.win.layout.set_focus(pane);

    // Close the final Session view while a following Detail remains open.
    app.close_focused_tab();
    assert_eq!(app.win.layout.pane_count(), 2);
    assert_eq!(app.detail_id(detail), None);
    assert!(app.detail_view(detail).unwrap().pinned.is_none());
    assert_eq!(app.detail_view(detail).unwrap().viewport.event, None);
    assert!(app
        .detail_view(detail)
        .unwrap()
        .viewport
        .search_match
        .is_none());
    assert!(!app.detail_copy_available(detail));
    assert!(app.detail_copy_markdown(detail).is_err());
    assert!(app.selection.is_none());
    assert!(!app.take_selection_copy().is_some());
    let rendered = frame_text(&mut app);
    assert!(!rendered.contains("Brick 0"), "{rendered}");
    assert!(
        app.ws.get(session).is_some(),
        "fallback close retains the record"
    );
}

#[test]
fn closing_final_session_view_clears_pinned_detail_and_search() {
    let mut app = App::from_session(imported_session());
    let session = app.current_session_id();
    let pane = app.win.layout.focus();
    app.view_mut().sel = Some(0);
    let detail = detail_pane(&mut app, pane);
    frame_text(&mut app);
    app.win.layout.set_focus(detail);
    app.toggle_detail_pin(detail);
    let pinned = app
        .detail_view(detail)
        .unwrap()
        .pinned
        .clone()
        .expect("pinned target");
    assert_eq!(pinned.session, session);

    assert!(app.open_session_search());
    app.session_search.as_mut().unwrap().input.text = "fixture".chars().collect();
    app.session_search.as_mut().unwrap().input.cursor = 7;
    app.run_session_search();
    app.close_session_search();
    assert!(app.closed_searches.contains_key(&session));
    assert_eq!(app.detail_view(detail).unwrap().pinned, Some(pinned));

    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, pane::Kind::Wall);
    app.close_focused_tab();

    let pin = app.detail_view(detail).unwrap();
    assert!(pin.pinned.is_none(), "stale pinned target cleared");
    assert_eq!(pin.viewport.event, None);
    assert!(pin.viewport.search_match.is_none());
    assert_eq!(pin.flow.active_round, None);
    assert!(!app.detail_copy_available(detail));
    assert!(app.detail_copy_markdown(detail).is_err());
    assert!(!app.closed_searches.contains_key(&session));
    assert!(app
        .session_search
        .as_ref()
        .is_none_or(|search| search.session != session && search.results.is_empty()));
    let rendered = frame_text(&mut app);
    assert!(!rendered.contains("Brick 0"), "{rendered}");
}

#[test]
fn multiple_views_sharing_a_session_do_not_prematurely_release_it() {
    let mut app = App::from_session(imported_session());
    let session = app.current_session_id();
    let pane = app.win.layout.focus();
    app.view_mut().sel = Some(0);
    app.add_session_tab(pane);
    let extra = app.view_id(pane, Some(1)).unwrap();
    let detail = detail_pane(&mut app, pane);
    frame_text(&mut app);
    app.toggle_detail_pin(detail);
    let pinned = app.detail_view(detail).unwrap().pinned.clone();

    app.win.layout.set_focus(pane);
    app.set_kind_in(pane, pane::Kind::SessionTab(1));
    app.close_focused_tab();
    assert!(app.ws.get(session).is_some());
    assert!(app.win.views.contains(app.view_id(pane, None).unwrap()));
    assert!(!app.win.views.contains(extra));
    assert_eq!(app.detail_view(detail).unwrap().pinned, pinned);
    assert!(app.detail_copy_available(detail));

    // Closing the last remaining view clears dependents.
    app.set_kind_in(pane, pane::Kind::Wall);
    app.close_focused_tab();
    assert!(app.detail_view(detail).unwrap().pinned.is_none());
    assert_eq!(app.detail_id(detail), None);
}

#[test]
fn closing_one_session_keeps_unrelated_session_and_detail_intact() {
    let (mut app, first, second) = two_static_sessions();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(right, pane::Kind::Wall);
    let right_view = app.pane_session_view(right).unwrap();
    app.bind_session_view(right_view, second);
    app.win.session_focus = Some(right_view);
    app.win.views.get_mut(right_view).sel = Some(0);
    let detail = detail_pane(&mut app, right);
    app.win.layout.set_focus(right);
    let pinned = app.detail_id(detail).expect("second session target");
    app.toggle_detail_pin(detail);
    let before = inspection(&app, right_view);
    let copy_before = app.detail_copy_markdown(detail).unwrap();

    app.win.layout.set_focus(left);
    app.set_kind_in(left, pane::Kind::Wall);
    app.close_focused_tab();
    assert!(
        app.ws.get(first).is_some(),
        "fallback close retains unrelated record"
    );
    assert!(app.ws.get(second).is_some());
    assert_eq!(app.view_session_binding(right_view), Some(second));
    assert_eq!(inspection(&app, right_view), before);
    assert_eq!(
        app.detail_view(detail).unwrap().pinned,
        Some(pinned.clone())
    );
    assert_eq!(app.detail_id(detail), Some(pinned));
    assert_eq!(app.detail_copy_markdown(detail).unwrap(), copy_before);
}

#[test]
fn empty_pane_layout_persistence_round_trips_and_remains_compatible() {
    let mut app = App::from_session(imported_session());
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(right, pane::Kind::Wall);
    app.add_session_tab(right);
    // Empty the right pane completely, including its session tab.
    while app
        .win
        .tab_strip(right)
        .is_some_and(|strip| !strip.tabs().is_empty())
    {
        app.win.layout.set_focus(right);
        let tab = app.win.tab_strip(right).unwrap().active_tab().unwrap().id();
        app.remove_tab(right, tab);
    }
    app.win.layout.set_focus(left);
    let saved = app.layout_preferences();
    assert!(
        saved
            .lines()
            .any(|line| line.starts_with(&format!("{right}|empty|")) || line.contains("|empty|")),
        "{saved}"
    );

    let mut reopened = App::new();
    reopened.restore_layout(&saved).unwrap();
    assert_eq!(reopened.win.layout.pane_count(), 2);
    assert_eq!(reopened.kind_in(right), pane::Kind::Empty);
    assert!(reopened.win.tab_strip(right).unwrap().tabs().is_empty());
    assert_eq!(reopened.win.layout.focus(), left);
    assert_eq!(reopened.layout_preferences(), saved);
    reopened.set_kind_in(right, pane::Kind::Detail);
    assert_eq!(reopened.kind_in(right), pane::Kind::Detail);
}

#[test]
fn completed_open_recording_retains_its_content() {
    use super::workspace::{Lifecycle, LiveBinding};
    let mut app = App::new();
    let mut binding = LiveBinding::waiting(ShellId(1), "gev");
    binding.state = Lifecycle::Ended;
    binding.status = "Session ended".into();
    binding.installed = Some(imported_session());
    let session = app.ws.insert_synthetic(SessionSource::Live(binding));
    let view = app.view().id();
    assert!(app.bind_session_view(view, session));
    let pane = app.win.layout.focus();
    app.view_mut().sel = Some(0);
    let detail = detail_pane(&mut app, pane);
    frame_text(&mut app);
    let copy = app.detail_copy_markdown(detail).unwrap();
    assert!(!copy.is_empty());
    // A completed recording whose view remains open keeps inspecting.
    assert!(app.ws.get(session).is_some());
    assert_eq!(app.detail_copy_markdown(detail).unwrap(), copy);
}
