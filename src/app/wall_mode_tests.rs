use super::test_support::*;
use super::*;
use pane::Kind;
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn fields(
    app: &App,
    view: SessionViewId,
    mode: WallMode,
) -> (Size, Option<usize>, usize, bool, usize, bool) {
    let state = app.win.views.get(view).state(mode);
    (
        state.size,
        state.sel,
        state.scroll,
        state.follow,
        state.left,
        state.context_panned,
    )
}

#[test]
fn switching_repeatedly_between_modes_keeps_each_modes_inspection_state() {
    let mut app = App::from_session(imported_session());
    let mut terminal = Terminal::new(TestBackend::new(64, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let view = app.view_id(0, None).unwrap();

    {
        let execution = app.win.views.get_mut(view).state_mut(WallMode::Round);
        execution.size = Size::Compact;
        execution.sel = None;
    }
    frame(&mut app, &mut terminal);
    {
        let execution = app.win.views.get_mut(view).state_mut(WallMode::Round);
        execution.scroll = 4;
        execution.follow = false;
    }
    frame(&mut app, &mut terminal);
    app.switch_wall_mode_in(view, WallMode::Context);
    frame(&mut app, &mut terminal);
    {
        let context = app.win.views.get_mut(view).state_mut(WallMode::Context);
        context.size = Size::Large;
        context.sel = None;
        context.scroll = 0;
        context.follow = true;
        let max_left = context
            .flow
            .longest
            .saturating_sub(usize::from(context.flow.per_row));
        context.left = max_left.min(3);
        context.context_panned = context.left > 0;
    }
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(view).state(WallMode::Context).left, 3);
    assert!(
        app.win
            .views
            .get(view)
            .state(WallMode::Context)
            .context_panned
    );

    app.switch_wall_mode_in(view, WallMode::Turn);
    frame(&mut app, &mut terminal);
    {
        let turn = app.win.views.get_mut(view).state_mut(WallMode::Turn);
        turn.size = Size::Micro;
        turn.sel = None;
        turn.scroll = 0;
        turn.follow = false;
    }
    frame(&mut app, &mut terminal);
    app.switch_wall_mode_in(view, WallMode::Execution);
    frame(&mut app, &mut terminal);
    {
        let execution_mode = app.win.views.get_mut(view).state_mut(WallMode::Execution);
        execution_mode.size = Size::Small;
        execution_mode.sel = None;
        execution_mode.scroll = 0;
        execution_mode.follow = true;
    }
    frame(&mut app, &mut terminal);

    let round_before = fields(&app, view, WallMode::Round);
    let context_before = fields(&app, view, WallMode::Context);
    let turn_before = fields(&app, view, WallMode::Turn);
    let execution_before = fields(&app, view, WallMode::Execution);
    assert_eq!(round_before.0, Size::Compact);
    assert_eq!(context_before.0, Size::Large);
    assert_eq!(turn_before.0, Size::Micro);
    assert_eq!(execution_before.0, Size::Small);
    assert_ne!(round_before.3, context_before.3);
    assert_ne!(context_before.3, turn_before.3);
    assert_ne!(turn_before.3, execution_before.3);

    for expected in [
        WallMode::Context,
        WallMode::Turn,
        WallMode::Round,
        WallMode::Execution,
        WallMode::Context,
        WallMode::Turn,
        WallMode::Round,
        WallMode::Execution,
    ] {
        app.toggle_wall_in(view);
        frame(&mut app, &mut terminal);
        assert_eq!(app.win.views.get(view).mode, expected);
        assert_eq!(fields(&app, view, WallMode::Round), round_before);
        assert_eq!(fields(&app, view, WallMode::Context), context_before);
        assert_eq!(fields(&app, view, WallMode::Turn), turn_before);
        assert_eq!(fields(&app, view, WallMode::Execution), execution_before);
        assert_eq!(
            app.win.views.get(view).flow.count,
            app.slots(app.win.views.get(view))
        );
    }
}

#[test]
fn mode_state_is_independent_across_multiple_views_of_one_session() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();
    assert_eq!(
        app.win.views.get(left_view).session,
        app.win.views.get(right_view).session
    );

    app.switch_wall_mode_in(left_view, WallMode::Context);
    frame(&mut app, &mut terminal);
    {
        let view = app.win.views.get_mut(left_view);
        let execution = view.state_mut(WallMode::Round);
        execution.size = Size::Compact;
        execution.sel = None;
        execution.scroll = 0;
        execution.follow = false;
        let context = view.state_mut(WallMode::Context);
        context.size = Size::Large;
        context.sel = None;
        context.scroll = 0;
        context.follow = false;
        context.left = 1;
        context.context_panned = true;
        let turn = view.state_mut(WallMode::Turn);
        turn.size = Size::Micro;
        turn.sel = None;
        turn.scroll = 0;
        turn.follow = false;
        let execution = view.state_mut(WallMode::Execution);
        execution.size = Size::Large;
        execution.sel = None;
        execution.scroll = 0;
        execution.follow = true;
        execution.initialized = true;
    }
    {
        let view = app.win.views.get_mut(right_view);
        let execution = view.state_mut(WallMode::Round);
        execution.size = Size::Micro;
        execution.sel = None;
        execution.scroll = 0;
        execution.follow = true;
        let context = view.state_mut(WallMode::Context);
        context.size = Size::Small;
        context.sel = None;
        context.scroll = 0;
        context.follow = true;
        let turn = view.state_mut(WallMode::Turn);
        turn.size = Size::Small;
        turn.sel = None;
        turn.scroll = 0;
        turn.follow = true;
        let execution = view.state_mut(WallMode::Execution);
        execution.size = Size::Micro;
        execution.sel = None;
        execution.scroll = 0;
        execution.follow = true;
    }
    app.switch_wall_mode_in(left_view, WallMode::Turn);
    app.win
        .views
        .get_mut(left_view)
        .state_mut(WallMode::Turn)
        .sel = None;
    frame(&mut app, &mut terminal);

    let right_before = inspection(&app, right_view);
    let left_execution = fields(&app, left_view, WallMode::Round);
    let left_context = fields(&app, left_view, WallMode::Context);
    let left_turn = fields(&app, left_view, WallMode::Turn);
    let left_execution_mode = fields(&app, left_view, WallMode::Execution);
    assert_ne!(
        left_execution.0,
        app.win.views.get(right_view).state(WallMode::Round).size
    );
    assert_ne!(
        left_context.0,
        app.win.views.get(right_view).state(WallMode::Context).size
    );
    assert_ne!(
        left_turn.0,
        app.win.views.get(right_view).state(WallMode::Turn).size
    );
    assert_ne!(
        left_execution_mode.0,
        app.win
            .views
            .get(right_view)
            .state(WallMode::Execution)
            .size
    );

    for expected in [
        WallMode::Round,
        WallMode::Execution,
        WallMode::Context,
        WallMode::Turn,
    ] {
        app.toggle_wall_in(left_view);
        frame(&mut app, &mut terminal);
        assert_eq!(app.win.views.get(left_view).mode, expected);
        assert_eq!(inspection(&app, right_view), right_before);
        assert_eq!(fields(&app, left_view, WallMode::Round), left_execution);
        assert_eq!(fields(&app, left_view, WallMode::Context), left_context);
        assert_eq!(fields(&app, left_view, WallMode::Turn), left_turn);
        assert_eq!(
            fields(&app, left_view, WallMode::Execution),
            left_execution_mode
        );
    }
}

#[test]
fn selection_mapping_uses_identity_across_repeated_mode_switches() {
    let session =
        crate::session::import("codex", Path::new("tests/fixtures/context-window.jsonl")).unwrap();
    let mut app = App::from_session(session);
    let view = app.view_id(0, None).unwrap();
    let round_two = app
        .wall_ids()
        .iter()
        .position(|id| *id == app.context().rows[1].id)
        .unwrap();
    let dot = app.context().rows[1].dot;
    let input = app.context().rows[1].start + 4;

    app.view_mut().sel = Some(round_two);
    app.switch_wall_mode_in(view, WallMode::Context);
    assert_eq!(app.win.views.get(view).sel, Some(dot));
    let dot_target = app.slot_id_in(view, WallMode::Context, dot);
    assert_eq!(
        dot_target.id,
        DetailId::Imported(app.context().rows[1].id.clone())
    );

    app.view_mut().sel = Some(input);
    app.switch_wall_mode_in(view, WallMode::Round);
    assert_eq!(app.win.views.get(view).sel, Some(round_two));
    assert_eq!(
        app.slot_id_in(view, WallMode::Round, round_two).id,
        DetailId::Imported(app.context().rows[1].id.clone())
    );

    let input_target = app.slot_id_in(view, WallMode::Context, input);
    assert!(matches!(input_target.id, DetailId::Input { .. }));
    for _ in 0..3 {
        app.switch_wall_mode_in(view, WallMode::Context);
        assert_eq!(app.win.views.get(view).sel, Some(input));
        assert_eq!(app.slot_id_in(view, WallMode::Context, input), input_target);
        app.switch_wall_mode_in(view, WallMode::Round);
        assert_eq!(app.win.views.get(view).sel, Some(round_two));
        assert_eq!(
            app.slot_id_in(view, WallMode::Round, round_two).id,
            DetailId::Imported(app.context().rows[1].id.clone())
        );
    }
}

#[test]
fn mode_state_survives_resize_and_playback_seek() {
    let mut app = recording("codex.jsonl");
    let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
    frame(&mut app, &mut terminal);
    let view = app.view_id(0, None).unwrap();
    let t = Instant::now();
    app.control_at(PlaybackAction::Toggle, t);
    play_to(&mut app, t + Duration::from_secs(80));
    frame(&mut app, &mut terminal);
    assert!(app.snapshot().is_some());

    app.switch_wall_mode_in(view, WallMode::Context);
    frame(&mut app, &mut terminal);
    let context_slot = app.context().count - 1;
    let execution_slot = app.wall_ids().len() - 1;
    {
        let view_mut = app.win.views.get_mut(view);
        let context = view_mut.state_mut(WallMode::Context);
        context.size = Size::Large;
        context.sel = Some(context_slot);
        context.scroll = 0;
        context.follow = false;
        let execution = view_mut.state_mut(WallMode::Round);
        execution.size = Size::Compact;
        execution.sel = Some(execution_slot);
        execution.scroll = 0;
        execution.follow = false;
        execution.initialized = true;
    }
    let context_target = app.slot_id_in(view, WallMode::Context, context_slot);
    let execution_target = app.slot_id_in(view, WallMode::Round, execution_slot);
    frame(&mut app, &mut terminal);

    let mut terminal = Terminal::new(TestBackend::new(96, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let body_width = app
        .hits
        .wall_bodies
        .iter()
        .find(|(pane, _)| *pane == 0)
        .expect("one Session wall")
        .1
        .width;
    {
        let view_ref = app.win.views.get(view);
        assert_eq!(view_ref.mode, WallMode::Context);
        assert_eq!(view_ref.state(WallMode::Round).size, Size::Compact);
        assert_eq!(view_ref.state(WallMode::Context).size, Size::Large);
        assert_eq!(view_ref.state(WallMode::Context).flow.width, body_width);
        assert_eq!(
            view_ref.state(WallMode::Context).flow.count,
            view_ref.state(WallMode::Context).slots
        );
        assert_eq!(
            app.slot_id_in(view, WallMode::Context, view_ref.sel.unwrap()),
            context_target
        );
        assert_eq!(
            app.slot_id_in(
                view,
                WallMode::Round,
                view_ref.state(WallMode::Round).sel.unwrap()
            ),
            execution_target
        );
    }

    // Seeking to the end keeps both surviving identities and the per-mode sizes.
    app.seek(Duration::MAX);
    frame(&mut app, &mut terminal);
    {
        let view_ref = app.win.views.get(view);
        assert_eq!(view_ref.mode, WallMode::Context);
        assert_eq!(view_ref.state(WallMode::Round).size, Size::Compact);
        assert_eq!(view_ref.state(WallMode::Context).size, Size::Large);
        assert_eq!(
            app.slot_id_in(view, WallMode::Context, view_ref.sel.unwrap()),
            context_target
        );
        assert_eq!(
            app.slot_id_in(
                view,
                WallMode::Round,
                view_ref.state(WallMode::Round).sel.unwrap()
            ),
            execution_target
        );
    }

    // Seeking back may drop dead identities; the displayed mode clamps its own
    // selection, while the other mode keeps only a surviving identity.
    app.seek(Duration::from_secs(20));
    frame(&mut app, &mut terminal);
    {
        let view_ref = app.win.views.get(view);
        assert_eq!(view_ref.mode, WallMode::Context);
        assert_eq!(view_ref.state(WallMode::Round).size, Size::Compact);
        assert_eq!(view_ref.state(WallMode::Context).size, Size::Large);
        let context_state = view_ref.state(WallMode::Context);
        assert!(context_state
            .sel
            .is_none_or(|slot| slot < context_state.slots));
        if app
            .slot_in_wall(&context_target, WallMode::Context)
            .is_some()
        {
            assert_eq!(
                app.slot_id_in(view, WallMode::Context, context_state.sel.unwrap()),
                context_target
            );
        }
        let execution_state = view_ref.state(WallMode::Round);
        if let Some(slot) = execution_state.sel {
            assert!(slot < execution_state.slots);
            assert_eq!(
                app.slot_id_in(view, WallMode::Round, slot),
                execution_target
            );
        } else {
            assert!(app
                .slot_in_wall(&execution_target, WallMode::Round)
                .is_none());
        }
    }

    app.switch_wall_mode_in(view, WallMode::Round);
    frame(&mut app, &mut terminal);
    let view_ref = app.win.views.get(view);
    assert_eq!(view_ref.mode, WallMode::Round);
    assert_eq!(view_ref.state(WallMode::Round).size, Size::Compact);
    assert_eq!(view_ref.state(WallMode::Context).size, Size::Large);
    assert_eq!(
        view_ref.state(WallMode::Round).flow.count,
        view_ref.state(WallMode::Round).slots
    );
}

#[test]
fn existing_appearance_and_layout_preferences_stay_compatible() {
    let mut app = App::from_session(imported_session());
    app.restore_appearance("theme=Forest\nexecution_size=4x2\ncontext_size=2x1\n");
    let view = app.view_id(0, None).unwrap();
    assert_eq!(
        app.win.views.get(view).state(WallMode::Round).size,
        Size::Large
    );
    assert_eq!(
        app.win.views.get(view).state(WallMode::Context).size,
        Size::Compact
    );
    assert_eq!(app.win.views.get(view).mode, WallMode::Round);

    app.add_session_tab(0);
    let saved_layout = app.layout_preferences();
    assert!(!saved_layout.contains("execution_size"));
    assert!(!saved_layout.contains("context_size"));
    let mut restored = App::from_session(imported_session());
    assert!(restored.restore_layout(&saved_layout).is_some());
    assert_eq!(restored.layout_preferences(), saved_layout);
    restored.restore_appearance("theme=Forest\nexecution_size=4x2\ncontext_size=2x1\n");
    let ids: Vec<_> = restored.win.views.ids().collect();
    assert!(!ids.is_empty());
    for id in ids {
        let view = restored.win.views.get(id);
        assert_eq!(view.mode, WallMode::Round);
        assert_eq!(view.state(WallMode::Round).size, Size::Large);
        assert_eq!(view.state(WallMode::Context).size, Size::Compact);
    }

    let default = restored.default_view_id().unwrap();
    restored
        .win
        .views
        .get_mut(default)
        .set_mode(WallMode::Context);
    let prefs = restored.appearance_preferences();
    assert!(prefs.contains("execution_size=4x2\n"));
    assert!(prefs.contains("context_size=2x1\n"));
    assert!(!prefs.contains("round_size"));
    assert!(!prefs.contains("turn_size"));
}

#[test]
fn wall_modes_display_and_cycle_in_required_order() {
    assert_eq!(
        WallMode::ALL,
        [
            WallMode::Turn,
            WallMode::Round,
            WallMode::Execution,
            WallMode::Context,
        ]
    );
    assert_eq!(WallMode::default(), WallMode::Round);

    let mut app = App::from_session(imported_session());
    let mut terminal = Terminal::new(TestBackend::new(200, 24)).unwrap();
    frame(&mut app, &mut terminal);
    let view = app.view_id(0, None).unwrap();

    let mut labels: Vec<(u16, WallMode)> = app
        .hits
        .mode_buttons
        .iter()
        .filter(|(pane, _, _)| *pane == 0)
        .map(|(_, rect, mode)| (rect.x, *mode))
        .collect();
    labels.sort_unstable_by_key(|(x, _)| *x);
    assert_eq!(
        labels.iter().map(|(_, mode)| *mode).collect::<Vec<_>>(),
        WallMode::ALL,
        "rendered mode labels follow display order"
    );
    let first = mode_button_for(&app, 0, WallMode::Turn);
    let last = mode_button_for(&app, 0, WallMode::Context);
    let row: String = (first.x..last.right())
        .map(|x| terminal.backend().buffer()[(x, first.y)].symbol())
        .collect();
    assert_eq!(row, "Turn / Round / Execution / Context");

    for mode in WallMode::ALL {
        let label = mode_button_for(&app, 0, mode);
        click(&mut app, label);
        frame(&mut app, &mut terminal);
        assert_eq!(
            app.win.views.get(view).mode,
            mode,
            "clicking {mode:?} selects it directly"
        );
        let before = inspection(&app, view);
        click(&mut app, label);
        frame(&mut app, &mut terminal);
        assert_eq!(
            inspection(&app, view),
            before,
            "clicking the selected {mode:?} label changes nothing"
        );
    }
}

#[test]
fn direct_label_selection_preserves_per_view_and_per_mode_state() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(240, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();

    let label = mode_button_for(&app, left, WallMode::Turn);
    click(&mut app, label);
    frame(&mut app, &mut terminal);
    {
        let state = app.win.views.get_mut(left_view).state_mut(WallMode::Turn);
        state.size = Size::Compact;
        state.sel = Some(0);
        state.scroll = 0;
        state.follow = false;
    }
    let label = mode_button_for(&app, right, WallMode::Execution);
    click(&mut app, label);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Turn);
    assert_eq!(app.win.views.get(right_view).mode, WallMode::Execution);
    assert_eq!(
        fields(&app, left_view, WallMode::Round).3,
        app.win.views.get(right_view).state(WallMode::Round).follow
    );

    let left_turn = fields(&app, left_view, WallMode::Turn);
    let right_round = fields(&app, right_view, WallMode::Round);
    let right_execution = fields(&app, right_view, WallMode::Execution);
    let round_label = mode_button_for(&app, left, WallMode::Round);
    click(&mut app, round_label);
    frame(&mut app, &mut terminal);
    let turn_label = mode_button_for(&app, left, WallMode::Turn);
    click(&mut app, turn_label);
    frame(&mut app, &mut terminal);
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Turn);
    assert_eq!(fields(&app, left_view, WallMode::Turn), left_turn);
    assert_eq!(fields(&app, right_view, WallMode::Round), right_round);
    assert_eq!(
        fields(&app, right_view, WallMode::Execution),
        right_execution
    );
    assert_eq!(app.win.views.get(right_view).mode, WallMode::Execution);
}

#[test]
fn number_keys_select_wall_modes_when_a_session_wall_has_focus() {
    let mut app = App::from_session(imported_session());
    let (left, right) = two_panes(&mut app, Kind::Wall);
    let mut terminal = Terminal::new(TestBackend::new(240, 30)).unwrap();
    frame(&mut app, &mut terminal);
    let left_view = app.view_id(left, None).unwrap();
    let right_view = app.view_id(right, None).unwrap();

    app.win.layout.set_focus(left);
    for (digit, mode) in [
        ('1', WallMode::Turn),
        ('2', WallMode::Round),
        ('3', WallMode::Execution),
        ('4', WallMode::Context),
    ] {
        key(&mut app, KeyCode::Char(digit));
        assert_eq!(app.win.views.get(left_view).mode, mode, "key {digit}");
        assert_eq!(app.win.views.get(right_view).mode, WallMode::Round);
    }

    app.win.layout.set_focus(right);
    key(&mut app, KeyCode::Char('3'));
    assert_eq!(app.win.views.get(right_view).mode, WallMode::Execution);
    assert_eq!(app.win.views.get(left_view).mode, WallMode::Context);
    frame(&mut app, &mut terminal);
    let before = inspection(&app, right_view);
    key(&mut app, KeyCode::Char('3'));
    assert_eq!(inspection(&app, right_view), before);
}

#[test]
fn wall_number_shortcuts_are_local_and_conflict_free() {
    use crate::shortcuts::{Scope, Shortcuts};

    let mut shortcuts = Shortcuts::new();
    for digit in ['1', '2', '3', '4'] {
        let key = KeyEvent::new(KeyCode::Char(digit), KeyModifiers::NONE);
        assert!(
            shortcuts.resolve(key, Scope::Local).is_some(),
            "key {digit} is a Local shortcut"
        );
        assert!(shortcuts.resolve(key, Scope::Global).is_none());
        assert!(shortcuts.resolve(key, Scope::Shared).is_none());
        assert!(shortcuts.resolve(key, Scope::Settings).is_none());
        assert!(shortcuts.resolve(key, Scope::Prompt).is_none());
    }
    let preferences = shortcuts.preferences();
    let mut originals: Vec<&str> = preferences
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(original, _)| original)
        .collect();
    let total = originals.len();
    originals.sort_unstable();
    originals.dedup();
    assert_eq!(
        originals.len(),
        total,
        "default shortcuts must not conflict"
    );

    shortcuts.restore_preferences("1 = F5\n");
    let rebound = shortcuts
        .resolve(
            KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE),
            Scope::Local,
        )
        .expect("rebound wall shortcut resolves");
    assert_eq!(rebound.code, KeyCode::Char('1'));
}

#[test]
fn number_keys_do_not_intercept_text_input_or_terminal_focus() {
    // Notepad edits receive the digits and the Session mode stays unchanged.
    let mut app = App::from_session(imported_session());
    let view = app.view_id(0, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    app.add_notepad_tab(0);
    for digit in ['1', '2', '3', '4'] {
        key(&mut app, KeyCode::Char(digit));
    }
    assert_eq!(app.focused_notepad_text().as_deref(), Some("1234"));
    assert_eq!(app.win.views.get(view).mode, WallMode::Execution);

    // Search query fields receive the digits and do not change the wall mode.
    let mut app = App::from_session(imported_session());
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.5)
        .unwrap();
    app.set_kind_in(detail, Kind::Detail);
    app.win.layout.set_focus(wall);
    let wall_view = app.view_id(wall, None).unwrap();
    app.switch_wall_mode_in(wall_view, WallMode::Execution);
    assert!(app.open_session_search());
    assert!(app
        .session_search
        .as_ref()
        .is_some_and(|search| search.focused));
    for digit in ['1', '2', '3', '4'] {
        key(&mut app, KeyCode::Char(digit));
    }
    assert_eq!(
        app.session_search
            .as_ref()
            .unwrap()
            .input
            .text
            .iter()
            .collect::<String>(),
        "1234"
    );
    assert_eq!(app.win.views.get(wall_view).mode, WallMode::Execution);

    // Editable System prompts receive the digits.
    let mut app = App::new();
    app.set_kind(Kind::System);
    for digit in ['1', '2', '3', '4'] {
        key(&mut app, KeyCode::Char(digit));
    }
    assert_eq!(app.prompt.text.iter().collect::<String>(), "1234");

    // A focused terminal consumes the digits instead of the wall shortcut.
    let mut app = App::from_session(imported_session());
    let pane = app.win.layout.focus();
    let view = app.view_id(pane, None).unwrap();
    app.switch_wall_mode_in(view, WallMode::Execution);
    let shell = app.insert_missing_shell(
        pane,
        std::path::PathBuf::from("missing-shell"),
        "unavailable".into(),
    );
    app.set_kind(Kind::Shell(shell));
    for digit in ['1', '2', '3', '4'] {
        key(&mut app, KeyCode::Char(digit));
    }
    assert_eq!(app.kind(), Kind::Shell(shell));
    assert_eq!(app.win.views.get(view).mode, WallMode::Execution);
}
