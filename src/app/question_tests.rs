use super::*;
use ratatui::backend::TestBackend;

#[test]
fn simulation_waits_for_a_nonempty_request_and_resets_to_idle() {
    let mut app = App::new();
    assert!(app.events().is_empty());
    assert!(app.next_wakeup().is_none());
    assert!(!app.advance_session(60_000));
    assert_eq!(app.demo_clock(), 0);
    app.set_kind(pane::Kind::System);
    app.handle_paste("   ");
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key(enter, 20);
    assert!(!app.demo().unwrap().started);
    assert!(app.events().is_empty());
    app.handle_paste("Explain this change");
    app.handle_key(enter, 20);
    assert!(app.demo().unwrap().started);
    assert!(app.next_wakeup().is_some());
    assert_eq!(app.events().last().unwrap().kind, data::Kind::Question);
    app.advance_session(15_000);
    assert_eq!(app.events().last().unwrap().kind, data::Kind::Answer);
    app.restart_session(Mode::Live);
    assert!(app.events().is_empty());
    assert!(!app.advance_session(60_000));
    assert!(app.next_wakeup().is_none());
}

#[test]
fn demo_question_stops_context_and_reveals_its_answer() {
    let mut app = App::new();
    app.open_prompt_workspace();
    let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 34)).unwrap();

    app.demo_mut().unwrap().started = true;
    app.advance_session(6499);
    assert_eq!(app.events()[0].status_at(app.demo_clock()), Status::Running);
    assert!(app.answer_event().is_none());

    app.advance_session(1);
    let (prompt, answer) = data::demo_question(0x5EED);
    let _ = app.submit_question(
        prompt.into(),
        Question {
            source: QuestionSource::Demo,
            answer,
        },
    );
    assert_eq!(
        app.events()[0].status_at(app.demo_clock()),
        Status::Cancelled
    );
    assert_eq!(app.events().last().unwrap().kind, data::Kind::Question);
    let event = app.answer_event().unwrap();
    let answer = event.question.as_ref().unwrap();
    assert_eq!(answer.source, QuestionSource::Demo);
    let remaining = event.end_ms() - app.demo_clock();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(terminal
        .backend()
        .to_string()
        .contains("Waiting for a reply"));
    app.advance_session(remaining);
    assert_eq!(app.events().last().unwrap().kind, data::Kind::Answer);
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(terminal.backend().to_string().contains("Prototype answer"));
    assert_eq!(app.kind_in(0), pane::Kind::Wall);
    assert!(app.next_wakeup().is_none());
}

#[test]
fn overlapping_requests_keep_separate_answer_bricks() {
    let mut app = App::new();
    let submit = |app: &mut App, title: &str| {
        app.submit_question(
            title.into(),
            Question {
                source: QuestionSource::User,
                answer: data::prototype_answer(),
            },
        )
        .unwrap()
    };
    let first = submit(&mut app, "First");
    app.advance_session(200);
    let second = submit(&mut app, "Second");
    for request in [first, second] {
        let events = &app.demo().unwrap().session.events;
        let event = &events[request];
        let id = event.id;
        let contexts: Vec<_> = events
            .iter()
            .filter(|event| event.parent == Some(id) && event.kind == data::Kind::Context)
            .collect();
        assert!((9..=15).contains(&contexts.len()));
        assert!(contexts
            .windows(2)
            .all(|pair| pair[0].start_ms < pair[1].start_ms));
        assert!(contexts
            .iter()
            .all(|context| context.start_ms > event.start_ms
                && context.dur_ms > 0
                && context.end_ms() <= event.end_ms()));
    }
    assert_eq!(app.events().last().unwrap().kind, data::Kind::Question);
    app.advance_session(15_000);
    for request in [first, second] {
        let id = app.events()[request].id;
        let answer = app
            .events()
            .iter()
            .position(|event| event.parent == Some(id) && event.kind == data::Kind::Answer)
            .unwrap();
        app.view_mut().sel = Some(answer);
        assert_eq!(app.answer_event().unwrap().id, id);
    }
    assert!(app.next_wakeup().is_none());
}

#[test]
fn ctrl_backspace_deletes_the_previous_request_word_and_encodes_shell_erase() {
    let mut app = App::new();
    app.set_kind(pane::Kind::System);
    app.handle_paste("first café  tail");
    app.prompt.cursor = "first café  ".chars().count();
    let erase_word = KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL);
    app.handle_key(erase_word, 5);
    assert_eq!(app.prompt.text.iter().collect::<String>(), "first tail");
    assert_eq!(app.prompt.cursor, 6);
    app.handle_key(erase_word, 5);
    app.handle_key(erase_word, 5);
    assert_eq!(app.prompt.text.iter().collect::<String>(), "tail");
    assert_eq!(app.prompt.cursor, 0);
}

#[test]
fn system_prompt_adds_a_question_brick_and_keeps_the_editor_open() {
    let mut app = App::new();
    app.set_kind(pane::Kind::System);
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key(enter, 5);
    assert!(app.answer_event().is_none());

    app.handle_paste("What\nchanged?");
    app.handle_key(enter, 5);
    assert!(app.prompt.text.is_empty());
    assert_eq!(app.kind(), pane::Kind::System);
    let event = app.answer_event().unwrap();
    assert_eq!(event.title, "What changed?");
    assert_eq!(event.status_at(app.demo_clock()), Status::Running);
    assert_eq!(
        event.question.as_ref().unwrap().source,
        QuestionSource::User
    );
    assert_eq!(app.events().last().unwrap().id, event.id);
}

#[test]
fn detail_scrollbar_drags_to_both_ends_and_hides_when_content_fits() {
    let mut app = App::new();
    app.open_prompt_workspace();
    app.set_kind(pane::Kind::System);
    app.handle_paste("What changed?");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 5);
    app.advance_session(15_000);
    app.set_kind(pane::Kind::Detail);
    let mut terminal = ratatui::Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();

    let bar = app.hits.detail_scrollbars[0];
    assert_eq!(bar.thumb.y, bar.track.y);
    assert_eq!(
        terminal.backend().buffer()[(bar.thumb.x, bar.thumb.y)].symbol(),
        "█"
    );
    let mut mouse = |kind, column, row| {
        app.handle_mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            5,
        );
    };
    mouse(
        MouseEventKind::Down(MouseButton::Left),
        bar.thumb.x,
        bar.thumb.bottom() - 1,
    );
    mouse(
        MouseEventKind::Drag(MouseButton::Left),
        0,
        bar.track.bottom(),
    );
    assert_eq!(
        app.detail_view(bar.pane).unwrap().viewport.scroll,
        bar.max_scroll
    );
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert_eq!(
        app.hits.detail_scrollbars[0].thumb.bottom(),
        bar.track.bottom()
    );

    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );
    assert_eq!(app.detail_view(bar.pane).unwrap().viewport.scroll, 0);
    app.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        },
        5,
    );
    assert!(app.detail_scroll_drag.is_none());

    let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 100)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    assert!(app.hits.detail_scrollbars.is_empty());
}

#[test]
fn detail_shows_context_and_keeps_the_model_answer_in_a() {
    let mut app = App::new();
    app.open_prompt_workspace();
    app.set_kind(pane::Kind::System);
    app.handle_paste("What changed?");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 5);
    app.advance_session(15_000);
    app.set_kind(pane::Kind::Detail);
    let detail = app.win.layout.focus();
    let mut terminal = ratatui::Terminal::new(TestBackend::new(110, 34)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();

    let (_, rect) = app
        .hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id == detail)
        .unwrap();
    let buffer = terminal.backend().buffer();
    let context = (rect.y..rect.bottom())
        .map(|y| {
            (rect.x..rect.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(context.contains("Model context"));
    assert!(context.contains("User prompt"));
    assert!(context.contains("Edit"));
    assert!(context.contains("Clean"));
    assert!(context.contains("Restore"));
    assert!(!context.contains("Prompt received"));
    assert!(terminal.backend().to_string().contains("Prompt received"));
}
