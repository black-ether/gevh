use super::test_support::*;
use super::*;
use crate::appearance::DetailPalette;
use pane::Kind as PaneKind;
use ratatui::{backend::TestBackend, Terminal};

fn split_detail(app: &mut App) -> crate::bsp::PaneId {
    let wall = app.win.layout.focus();
    let detail = app
        .win
        .layout
        .split(wall, crate::bsp::Dir::Horizontal, 0.6)
        .unwrap();
    app.set_kind_in(detail, PaneKind::Detail);
    detail
}

fn find_in_pane(
    app: &App,
    terminal: &Terminal<TestBackend>,
    pane: crate::bsp::PaneId,
    needle: &str,
) -> (u16, u16) {
    let area = app
        .hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, area)| *area)
        .expect("detail pane rect");
    let buffer = terminal.backend().buffer();
    for y in area.top()..area.bottom() {
        let mut row = String::new();
        let mut columns = Vec::new();
        for x in area.left()..area.right() {
            let symbol = buffer[(x, y)].symbol();
            row.push_str(symbol);
            for _ in 0..symbol.chars().count().max(1) {
                columns.push(x);
            }
        }
        if let Some(byte) = row.find(needle) {
            let char_index = row[..byte].chars().count();
            return (columns[char_index], y);
        }
    }
    panic!(
        "{needle:?} not found in detail pane:\n{}",
        body_text(app, terminal, pane)
    );
}

#[test]
fn detail_restyle_uses_fixed_palette_and_keeps_session_summary() {
    let session =
        crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
    let mut app = App::from_session(session);
    app.border_style = crate::appearance::BorderStyle::Vintage;
    let detail = split_detail(&mut app);
    app.view_mut().sel = Some(0);
    let mut terminal = Terminal::new(TestBackend::new(180, 60)).unwrap();
    frame(&mut app, &mut terminal);

    let screen = body_text(&app, &terminal, detail);
    for token in [
        "#1 Turn 01 · Round 01",
        "\u{f007} User",
        "Execution · example_tool",
    ] {
        assert!(screen.contains(token), "{screen}");
    }

    let (x, y) = find_in_pane(&app, &terminal, detail, "#1 Turn 01");
    let cell = &terminal.backend().buffer()[(x, y)];
    assert_eq!(cell.bg, DetailPalette::ROUND_BG);
    assert_eq!(cell.fg, ratatui::style::Color::Rgb(255, 255, 255));
    assert!(cell.modifier.contains(ratatui::style::Modifier::BOLD));
    let banner_right = app
        .hits
        .pane_rects
        .iter()
        .find(|(id, _)| *id == detail)
        .map(|(_, area)| area.right() - 2)
        .unwrap();
    assert_eq!(
        terminal.backend().buffer()[(banner_right, y)].bg,
        DetailPalette::ROUND_BG
    );

    let (duration_x, duration_y) = find_in_pane(&app, &terminal, detail, "7.164 s");
    let duration = &terminal.backend().buffer()[(duration_x, duration_y)];
    assert_eq!(duration.fg, DetailPalette::REFERENCE);
    assert!(duration.modifier.contains(ratatui::style::Modifier::ITALIC));

    let (token_x, token_y) = find_in_pane(&app, &terminal, detail, "21065 input");
    assert_eq!(
        terminal.backend().buffer()[(token_x, token_y)].fg,
        DetailPalette::YELLOW
    );
    let (dot_x, dot_y) = find_in_pane(&app, &terminal, detail, " · 12928");
    assert_eq!(
        terminal.backend().buffer()[(dot_x, dot_y)].fg,
        DetailPalette::DIM
    );

    let (glyph_x, glyph_y) = find_in_pane(&app, &terminal, detail, "\u{f007}");
    assert_eq!(
        terminal.backend().buffer()[(glyph_x, glyph_y)].fg,
        DetailPalette::YELLOW
    );
    let (user_x, user_y) = find_in_pane(&app, &terminal, detail, "example 8");
    let user = &terminal.backend().buffer()[(user_x, user_y)];
    assert_eq!(user.bg, DetailPalette::USER_BG);
    assert_eq!(user.fg, DetailPalette::USER_BODY);

    let (tool_x, tool_y) = find_in_pane(&app, &terminal, detail, "Execution · example_tool");
    let tool = &terminal.backend().buffer()[(tool_x, tool_y)];
    assert_eq!(tool.fg, DetailPalette::PINK);
    assert!(tool.modifier.contains(ratatui::style::Modifier::BOLD));

    let style_at = |terminal: &Terminal<TestBackend>, point: (u16, u16)| {
        let cell = &terminal.backend().buffer()[point];
        (cell.fg, cell.bg, cell.modifier)
    };
    let before_theme = [
        style_at(&terminal, (x, y)),
        style_at(&terminal, (duration_x, duration_y)),
        style_at(&terminal, (user_x, user_y)),
    ];
    app.theme = app.theme.next();
    frame(&mut app, &mut terminal);
    let after_theme = [
        style_at(&terminal, (x, y)),
        style_at(&terminal, (duration_x, duration_y)),
        style_at(&terminal, (user_x, user_y)),
    ];
    assert_eq!(before_theme, after_theme);

    app.detail_settings.flow = true;
    app.view_mut().sel = None;
    frame(&mut app, &mut terminal);
    let screen = body_text(&app, &terminal, detail);
    assert!(screen.contains("codex · Session id1"), "{screen}");
    assert!(
        screen.contains("Started ") && screen.contains("Duration "),
        "{screen}"
    );
    assert!(screen.contains("Session · 42 rounds · 1 turn"), "{screen}");
    assert!(screen.contains("Tokens · "), "{screen}");
    let (badge_x, badge_y) = find_in_pane(&app, &terminal, detail, "codex · Session id1");
    let badge = &terminal.backend().buffer()[(badge_x, badge_y)];
    assert_eq!(badge.bg, DetailPalette::SESSION_BG);
    assert_eq!(badge.fg, ratatui::style::Color::Rgb(255, 255, 255));
    assert!(badge.modifier.contains(ratatui::style::Modifier::BOLD));
    let (tokens_x, tokens_y) = find_in_pane(&app, &terminal, detail, "Tokens · 1949481");
    let digit_x = tokens_x + "Tokens · ".len() as u16;
    assert_eq!(
        terminal.backend().buffer()[(digit_x, tokens_y)].fg,
        DetailPalette::YELLOW
    );
}
