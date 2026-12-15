//! Ownership tests for `WindowState`: window-local presentation only.
//!
//! These prove the L4.1c.1 boundary — replacing every window-local structure
//! leaves the workspace's session records, snapshots, readers, playback engines
//! and projections intact, and fresh views bind to the same session.

use super::*;
use std::path::Path;

#[test]
fn window_state_owns_presentation_not_session_resources() {
    let mut app = App::load_recording("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    app.open_prompt_workspace();
    let session = app.current_session_id();
    let snapshot = app.snapshot().unwrap() as *const crate::session::Session;
    let playback = app.playback().unwrap() as *const Playback;
    let projection = (app.wall_ids().len(), app.context().count);

    // Drop the layout, panes, tabs, views, Detail/Answer state, focus and zoom
    // all at once. None of it reaches the workspace record.
    app.win = WindowState::new();
    app.sync_session_views();

    assert_eq!(app.session_count(), 1);
    assert_eq!(app.current_session_id(), session);
    assert!(std::ptr::eq(snapshot, app.snapshot().unwrap()));
    assert!(std::ptr::eq(playback, app.playback().unwrap()));
    assert_eq!((app.wall_ids().len(), app.context().count), projection);
    let view = app
        .view_id(0, None)
        .expect("the fresh window allocates a view");
    assert_eq!(app.view_session(view), session);
    assert_eq!(app.view().slots, app.wall_ids().len());
}

#[test]
fn window_allocates_unique_monotonic_tab_ids_and_never_reuses_them() {
    let mut first = WindowState::new();
    let a = first.allocate_tab_id();
    let b = first.allocate_tab_id();
    assert_ne!(a, b);
    assert_eq!(b.value(), a.value() + 1);
    assert_eq!(
        TabId(b.value() + 1).value(),
        b.value() + 1,
        "ids are plain monotonic counters"
    );

    let mut second = WindowState::new();
    assert_eq!(
        second.allocate_tab_id().value(),
        a.value(),
        "the allocator is window-local"
    );

    let mut app = App::new();
    let wall = app.tab_id_for_kind(0, pane::Kind::Wall).unwrap();
    app.add_session_tab(0);
    let extra = app.tab_id_for_kind(0, pane::Kind::SessionTab(1)).unwrap();
    assert!(extra.value() > wall.value());
    assert_ne!(extra, wall);
}

#[test]
fn window_state_replacement_leaves_terminals_and_next_shell_ids_in_the_workspace() {
    let mut app = App::new();
    app.split_focused(crate::bsp::Dir::Horizontal);
    let shell = app.focused_shell_id();
    assert_eq!(app.ws.shells.len(), 1);

    app.win = WindowState::new();
    app.sync_session_views();

    assert!(
        app.ws.shells.contains_key(&shell),
        "the terminal process belongs to the workspace, not the window"
    );
    assert!(!app.ws.shells.get_mut(&shell).unwrap().exited());
    assert!(
        app.win.tabs.values().all(|strip| strip
            .tabs()
            .iter()
            .all(|tab| tab.kind() != TabKind::Shell(shell))),
        "a fresh window receives no implicit terminal placement"
    );
    let fresh = app.insert_missing_shell(
        0,
        std::path::PathBuf::from("missing-after-window-reset"),
        "unavailable".into(),
    );
    assert!(fresh > shell, "ShellIds keep increasing across windows");
}

#[test]
fn window_state_reset_leaves_a_live_reader_owned_by_the_record() {
    use std::time::Duration;

    let mut app = App::new();
    let root = crate::pty::launch_root().unwrap();
    let dir = root.join("window-state-live");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    std::fs::write(
        &path,
        "{\"kind\":\"session_start\",\"session_id\":\"live\"}\n",
    )
    .unwrap();
    app.register(ShellId(0), "gev", path);
    let session = app.current_session_id();

    app.win = WindowState::new();
    app.sync_session_views();

    assert_eq!(app.session_count(), 1);
    assert_eq!(app.current_session_id(), session);
    let live = app.live().expect("the live binding stays on the record");
    assert_eq!(live.state, super::workspace::Lifecycle::Following);
    assert!(live.reader.is_some(), "the reader is not window-owned");
    assert_eq!(app.next_wakeup(), Some(Duration::from_millis(50)));
    let view = app
        .view_id(0, None)
        .expect("the fresh window allocates a view");
    assert_eq!(app.view_session(view), session);

    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
