//! L4.3b.2: authoritative gev metadata in the workspace, pickers, bottom
//! status and lightweight enumeration.

use super::workspace::{Lifecycle, LiveBinding, RecordedSession, SessionSummary, StaticSession};
use super::*;
use crate::bsp::Dir;
use crate::session::playback::Playback;
use crate::session::{Session as Snapshot, SessionTitle};
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn snapshot(id: &str, title: SessionTitle) -> Snapshot {
    let mut snapshot =
        crate::session::import("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    snapshot.session_id = Some(id.to_owned());
    snapshot.metadata.title = title;
    snapshot
}

fn snapshot_without_user_fallback(id: &str, title: SessionTitle) -> Snapshot {
    let mut snapshot = snapshot(id, title);
    snapshot.title_fallback = None;
    snapshot
}

fn static_source(snapshot: Snapshot) -> SessionSource {
    SessionSource::Static(StaticSession { snapshot })
}

fn live_source(shell: u64, state: Lifecycle, snapshot: Snapshot) -> SessionSource {
    let mut binding = LiveBinding::waiting(ShellId(shell), "gev");
    binding.state = state;
    binding.installed = Some(snapshot);
    SessionSource::Live(binding)
}

fn summary(entries: &[SessionSummary], id: SessionId) -> &SessionSummary {
    entries
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("session {id} missing from enumeration"))
}

fn bottom_row(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..width)
        .map(|x| buffer[(x, height - 1)].symbol())
        .collect()
}

fn menu_frame(app: &mut App, history: bool) -> String {
    let pane = app.win.layout.focus();
    app.tab_menu = Some((pane, Rect::new(2, 2, 8, 1)));
    if history {
        assert!(app.open_discover_menu());
        app.select_discover_harness(crate::app::Harness::Gev);
    } else {
        app.open_session_menu();
    }
    let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    terminal.backend().to_string()
}

#[test]
fn enumeration_covers_active_detached_and_retained_sessions_with_metadata() {
    let mut ws = Workspace::new();
    let demo = ws.install(SessionSource::Demo(DemoSession::new(Mode::Live)));
    let active = ws.insert_synthetic(live_source(
        1,
        Lifecycle::Following,
        snapshot(
            "native-active-0001",
            SessionTitle::Established("Active talk".into()),
        ),
    ));
    let legacy = ws.insert_synthetic(static_source(snapshot_without_user_fallback(
        "legacy0000000001",
        SessionTitle::Unavailable,
    )));
    let cleared = ws.insert_synthetic(static_source(snapshot_without_user_fallback(
        "cleared00000001",
        SessionTitle::Cleared,
    )));
    let empty = ws.insert_synthetic(live_source(2, Lifecycle::Ended, Snapshot::default()));
    let (playback, recorded_snapshot) =
        Playback::load("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let recorded = ws.insert_synthetic(SessionSource::Recorded(RecordedSession {
        playback,
        installed: Some(recorded_snapshot),
    }));

    let entries = ws.session_summaries();
    let ids: Vec<SessionId> = entries.iter().map(|entry| entry.id).collect();
    assert_eq!(
        ids,
        [demo, active, legacy, cleared, recorded],
        "enumeration includes active and retained records without views, skips empty completed history"
    );
    assert!(entries.iter().all(|entry| entry.id != empty));

    let demo_entry = summary(&entries, demo);
    assert!(demo_entry.demo);
    assert_eq!(demo_entry.harness, "demo");
    assert_eq!(demo_entry.native_id, None);
    assert_eq!(demo_entry.title, SessionTitle::Unavailable);
    assert!(!demo_entry.title.is_available());
    assert_eq!(demo_entry.lifecycle, "idle");
    assert_eq!(demo_entry.recording, None);

    let active_entry = summary(&entries, active);
    assert!(!active_entry.demo);
    assert_eq!(
        active_entry.native_id.as_deref(),
        Some("native-active-0001")
    );
    assert_eq!(active_entry.harness, "gev");
    assert_eq!(
        active_entry.title,
        SessionTitle::Established("Active talk".into())
    );
    assert!(active_entry.title.is_available());
    assert_eq!(active_entry.lifecycle, "following");
    assert_eq!(active_entry.recording, None);

    let legacy_entry = summary(&entries, legacy);
    assert_eq!(
        legacy_entry.title,
        SessionTitle::Unavailable,
        "a legacy recording without title metadata stays unavailable"
    );
    assert!(!legacy_entry.title.is_available());
    assert_eq!(legacy_entry.lifecycle, "loaded");
    assert!(legacy_entry
        .recording
        .as_deref()
        .is_some_and(|path| path.ends_with(Path::new("tests/fixtures/gev/direct/events.jsonl"))));

    let cleared_entry = summary(&entries, cleared);
    assert_eq!(cleared_entry.title, SessionTitle::Cleared);
    assert!(cleared_entry.title.is_available());
    assert_eq!(cleared_entry.title.text(), None);

    let recorded_entry = summary(&entries, recorded);
    assert_eq!(recorded_entry.harness, "codex");
    assert_eq!(recorded_entry.native_id.as_deref(), Some("id1"));
    assert_eq!(recorded_entry.lifecycle, "recorded");
    assert!(recorded_entry
        .recording
        .as_deref()
        .is_some_and(|path| path.ends_with(Path::new("tests/fixtures/codex.jsonl"))));

    // Existing picker filters keep their semantics and carry the same titles.
    assert!(ws
        .active_session_entries()
        .iter()
        .any(|entry| entry.id == active && entry.title == active_entry.title));
    assert!(ws
        .history_session_entries()
        .iter()
        .any(|entry| entry.id == cleared && entry.title == SessionTitle::Cleared));
    assert!(ws.session_entries().iter().any(|entry| entry.id == empty));
}

#[test]
fn concurrent_sessions_keep_independent_titles_and_status_follows_the_session_view() {
    let mut app = App::from_session(snapshot(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
    ));
    let alpha = app.current_session_id();
    let beta = app.ws.insert_synthetic(static_source(snapshot(
        "bbbb333344445555",
        SessionTitle::Established("Beta".into()),
    )));
    app.sync_session(beta);
    // A later registration must not redirect any view or become the metadata
    // source for views inspecting another session.
    let gamma = app.ws.insert_synthetic(static_source(snapshot(
        "cccc555566667777",
        SessionTitle::Established("Gamma".into()),
    )));
    app.sync_session(gamma);

    let summaries = app.ws.session_summaries();
    assert_eq!(
        summary(&summaries, alpha).title,
        SessionTitle::Established("Alpha".into())
    );
    assert_eq!(
        summary(&summaries, beta).title,
        SessionTitle::Established("Beta".into())
    );
    assert_eq!(
        summary(&summaries, gamma).title,
        SessionTitle::Established("Gamma".into())
    );

    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(right, pane::Kind::Wall);
    let right_view = app
        .pane_session_view(right)
        .expect("the new pane has a Session view");
    assert!(app.bind_session_view(right_view, beta));
    assert_eq!(app.ws.default_id(), alpha, "the default target stays alpha");

    app.win.layout.set_focus(left);
    let alpha_row = bottom_row(&mut app, 120, 24);
    assert!(alpha_row.contains("…22223333"), "{alpha_row}");
    assert!(alpha_row.contains("Alpha"), "{alpha_row}");
    assert!(!alpha_row.contains("Beta"), "{alpha_row}");
    assert!(!alpha_row.contains("Gamma"), "{alpha_row}");

    app.win.layout.set_focus(right);
    let beta_row = bottom_row(&mut app, 120, 24);
    assert!(beta_row.contains("…44445555"), "{beta_row}");
    assert!(beta_row.contains("Beta"), "{beta_row}");
    assert!(!beta_row.contains("Alpha"), "{beta_row}");
    assert!(!beta_row.contains("Gamma"), "{beta_row}");
}

#[test]
fn switching_session_tabs_in_one_pane_changes_status_metadata() {
    let mut app = App::from_session(snapshot(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
    ));
    let alpha = app.current_session_id();
    let beta = app.ws.insert_synthetic(static_source(snapshot(
        "bbbb333344445555",
        SessionTitle::Established("Beta".into()),
    )));
    app.sync_session(beta);
    let pane = app.win.layout.focus();
    let views_before: Vec<SessionViewId> = app.win.views.ids().collect();
    app.add_session_tab(pane);
    let beta_view = app
        .win
        .views
        .ids()
        .find(|id| !views_before.contains(id))
        .expect("a second Session tab owns a new view");
    assert!(app.bind_session_view(beta_view, beta));
    let beta_row = bottom_row(&mut app, 120, 24);
    assert!(beta_row.contains("…44445555"), "{beta_row}");
    assert!(beta_row.contains("Beta"), "{beta_row}");
    assert!(!beta_row.contains("Alpha"), "{beta_row}");

    let first_tab = app
        .win
        .tab_strip(pane)
        .unwrap()
        .tabs()
        .iter()
        .find(|tab| matches!(tab.kind(), TabKind::Session(_)) && tab.session_slot() == 0)
        .map(|tab| tab.id())
        .expect("the pane keeps its first Session tab");
    assert!(app.activate_tab(pane, first_tab));
    let alpha_row = bottom_row(&mut app, 120, 24);
    assert!(alpha_row.contains("…22223333"), "{alpha_row}");
    assert!(alpha_row.contains("Alpha"), "{alpha_row}");
    assert!(!alpha_row.contains("Beta"), "{alpha_row}");
    assert_eq!(app.view_session(beta_view), beta);
    assert_eq!(app.view_session(app.view_id(pane, Some(0)).unwrap()), alpha);
}

#[test]
fn closing_the_final_session_view_clears_stale_bottom_status_and_copy_target() {
    use crate::app::test_support::click;
    use crate::bsp::Dir;
    let mut app = App::from_session(snapshot(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
    ));
    let checkout = crate::session::Repository {
        branch: Some("main".into()),
        head: Some("aaaa111122223333444455556666777788889999".into()),
        ..Default::default()
    };
    app.git_repository = Some(checkout);
    let pane = app.win.layout.focus();
    let row = bottom_row(&mut app, 160, 24);
    assert!(row.contains("…22223333") && row.contains("Alpha"), "{row}");
    assert_eq!(app.hits.session_path_buttons.len(), 1);
    let copy_rect = app.hits.session_path_buttons[0].1;
    click(&mut app, copy_rect);
    assert!(app.take_clipboard_copy().is_some());
    app.feedback = None;

    // Closing the active Session tab keeps the fallback Detail tab open, but
    // the pane no longer represents any session.
    app.close_focused_tab();
    assert_eq!(app.kind_in(pane), pane::Kind::Detail);
    assert!(app.inspected_record().is_none());
    let row = bottom_row(&mut app, 160, 24);
    assert!(!row.contains("…22223333"), "{row}");
    assert!(!row.contains("Alpha"), "{row}");
    assert!(row.starts_with("main · aaaa111"), "{row}");
    assert!(
        !row.contains("Ollama") && !row.contains("Provider") && !row.contains("Profile"),
        "{row}"
    );
    assert!(app.hits.session_path_buttons.is_empty());
    click(&mut app, copy_rect);
    assert!(app.take_clipboard_copy().is_none());

    // A second pane still showing another session remains the represented
    // active session after closing an unrelated view.
    let mut app = App::from_session(snapshot(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
    ));
    let alpha = app.current_session_id();
    let left = app.win.layout.focus();
    let right = app.win.layout.split(left, Dir::Horizontal, 0.5).unwrap();
    app.set_kind_in(right, pane::Kind::Wall);
    let right_view = app.pane_session_view(right).unwrap();
    let beta = app.ws.insert_synthetic(static_source(snapshot(
        "bbbb333344445555",
        SessionTitle::Established("Beta".into()),
    )));
    app.sync_session(beta);
    assert!(app.bind_session_view(right_view, beta));
    app.win.layout.set_focus(right);
    let row = bottom_row(&mut app, 160, 24);
    assert!(row.contains("…44445555") && row.contains("Beta"), "{row}");
    assert!(app.remove_session_record(alpha));
    let row = bottom_row(&mut app, 160, 24);
    assert!(row.contains("…44445555") && row.contains("Beta"), "{row}");
    assert!(!row.contains("Alpha"), "{row}");
}

#[test]
fn empty_session_view_and_completed_open_recording_bottom_status() {
    let mut app = App::from_session(snapshot(
        "aaaa111122223333",
        SessionTitle::Established("Alpha".into()),
    ));
    let checkout = crate::session::Repository {
        branch: Some("main".into()),
        head: Some("aaaa111122223333444455556666777788889999".into()),
        ..Default::default()
    };
    app.git_repository = Some(checkout);
    let pane = app.win.layout.focus();
    for kind in [
        pane::Kind::Detail,
        pane::Kind::Answer,
        pane::Kind::System,
        pane::Kind::Changes,
    ] {
        if let Some(tab) = app.tab_id_for_kind(pane, kind) {
            app.remove_tab(pane, tab);
        }
    }
    app.set_kind_in(pane, pane::Kind::Wall);
    app.close_focused_tab();
    assert_eq!(app.kind_in(pane), pane::Kind::Empty);
    assert_eq!(app.pane_session_view(pane), None);
    assert!(app.win.tab_strip(pane).unwrap().tabs().is_empty());
    let row = bottom_row(&mut app, 160, 24);
    assert!(!row.contains("…22223333"), "{row}");
    assert!(!row.contains("Alpha"), "{row}");
    assert!(row.starts_with("main · aaaa111"), "{row}");
    assert!(
        !row.contains("Ollama") && !row.contains("Provider") && !row.contains("Profile"),
        "{row}"
    );

    // Waiting placeholders have nothing loaded or detected yet: the status
    // section stays empty instead of showing "Waiting for recording".
    let mut app = App::new();
    let waiting = app
        .ws
        .insert_synthetic(live_source(7, Lifecycle::Waiting, Snapshot::default()));
    let view = app.view().id();
    assert!(app.bind_session_view(view, waiting));
    let row = bottom_row(&mut app, 160, 24);
    assert!(!row.contains("Waiting for recording"), "{row}");
    assert!(!row.contains("···"), "{row}");

    // A completed recording that is still open keeps its metadata.
    let mut app = App::new();
    let mut binding = LiveBinding::waiting(ShellId(1), "gev");
    binding.state = Lifecycle::Ended;
    binding.status = "Session ended".into();
    binding.installed = Some(snapshot(
        "ended1234567890",
        SessionTitle::Established("Finished talk".into()),
    ));
    let ended = app.ws.insert_synthetic(SessionSource::Live(binding));
    let view = app.view().id();
    assert!(app.bind_session_view(view, ended));
    let row = bottom_row(&mut app, 160, 24);
    assert!(row.contains("…34567890"), "{row}");
    assert!(row.contains("Finished talk"), "{row}");
    assert!(row.contains("Session ended"), "{row}");
    assert!(!row.contains("Waiting for recording"), "{row}");
}

#[test]
fn live_session_status_shows_metadata_and_neutral_missing_title() {
    let mut app = App::new();
    let live = app.ws.insert_synthetic(live_source(
        1,
        Lifecycle::Following,
        snapshot(
            "live-1234567890",
            SessionTitle::Established("Live talk".into()),
        ),
    ));
    let view = app.view().id();
    assert!(app.bind_session_view(view, live));
    let row = bottom_row(&mut app, 160, 24);
    assert!(row.contains("…34567890"), "{row}");
    assert!(row.contains(" · Live talk"), "{row}");

    let cleared = app.ws.insert_synthetic(live_source(
        2,
        Lifecycle::Following,
        snapshot_without_user_fallback("cleared-12345678", SessionTitle::Cleared),
    ));
    assert!(app.bind_session_view(view, cleared));
    let row = bottom_row(&mut app, 160, 24);
    assert!(row.contains("…12345678"), "{row}");
    assert!(row.contains(" · Untitled"), "{row}");
    assert!(!row.contains("null"), "{row}");
}

#[test]
fn pickers_show_current_titles_and_neutral_missing_title_fallback() {
    let mut app = App::new();
    let active = app.ws.insert_synthetic(live_source(
        1,
        Lifecycle::Following,
        snapshot(
            "active123456789",
            SessionTitle::Established("Live title".into()),
        ),
    ));
    let _history = app.ws.insert_synthetic(static_source(snapshot(
        "history12345678",
        SessionTitle::Established("History title".into()),
    )));
    let _legacy = app
        .ws
        .insert_synthetic(static_source(snapshot_without_user_fallback(
            "legacy123456789",
            SessionTitle::Unavailable,
        )));
    assert_eq!(
        app.active_session_entries()
            .iter()
            .find(|entry| entry.id == active)
            .map(|entry| entry.title.clone()),
        Some(SessionTitle::Established("Live title".into()))
    );

    let sessions = menu_frame(&mut app, false);
    assert!(sessions.contains("Live title"), "{sessions}");
    assert!(!sessions.contains("History title"), "{sessions}");
    app.session_menu = None;
    app.tab_menu = None;

    let history_frame = menu_frame(&mut app, true);
    assert!(history_frame.contains("History title"), "{history_frame}");
    assert!(history_frame.contains("Untitled"), "{history_frame}");
    assert!(history_frame.contains("history1"), "{history_frame}");
    assert!(history_frame.contains("legacy12"), "{history_frame}");
    assert!(!history_frame.contains("active12"), "{history_frame}");
    assert!(history_frame.contains("Discover"), "{history_frame}");
}

#[test]
fn native_id_abbreviation_and_narrow_width_status_rendering() {
    let long_title = "A very long conversation title that must only be truncated for rendering";
    let mut app = App::from_session(snapshot(
        "0123456789abcdef",
        SessionTitle::Established(long_title.into()),
    ));
    let full_id = app
        .snapshot()
        .and_then(|snapshot| snapshot.session_id.clone())
        .unwrap();
    assert_eq!(full_id, "0123456789abcdef");

    for width in [120, 100, 80, 60, 40] {
        let row = bottom_row(&mut app, width, 24);
        assert_eq!(row.chars().count(), usize::from(width), "{width}: {row}");
        if width >= 100 {
            assert!(row.contains("…89abcdef"), "{width}: {row}");
            assert!(row.contains("A very"), "{width}: {row}");
            assert!(!row.contains(&full_id), "{width}: {row}");
        }
        if width == 40 {
            assert!(!row.contains(&full_id), "{width}: {row}");
        }
    }
    // The authoritative values remain complete in memory.
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.session_id.as_deref(), Some(full_id.as_str()));
    assert_eq!(
        snapshot.metadata.title,
        SessionTitle::Established(long_title.into())
    );
}
