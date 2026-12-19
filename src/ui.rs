//! Drawing only. Every brick draws itself straight into the frame buffer and records its rect
//! in `hits` so the next mouse event can hit-test against exactly what is on screen.

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, DiscoverHits, Glyphs, Harness, HitRects, Scrollbar, SettingsPage};
use crate::appearance::{tint, BrickWeight, Palette, Tone};
use crate::data::{Io, Status};
use crate::layout::Size;

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.playback_frame = None;
    app.poll_quit_retention();
    app.settle_zoom();
    app.ensure_layout_strips();
    let area = frame.area();
    let palette = app.theme.palette();
    frame
        .buffer_mut()
        .set_style(area, Style::new().fg(Color::White).bg(palette.background));
    let mut hits = HitRects::default();

    if area.width < 40 || area.height < 12 {
        frame.render_widget(
            Paragraph::new("terminal too small — resize to at least 40x12")
                .style(Style::new().fg(Color::Red)),
            area,
        );
        if app.settings_open {
            draw_settings(frame, app);
        }
        if let Some(prompt) = &app.custom_shell {
            draw_custom_shell(frame, prompt, &palette, " Shell executable path ");
        }
        if let Some(prompt) = &app.export_prompt {
            draw_export_prompt(frame, prompt, &palette);
        }
        if app.confirm_quit {
            draw_quit_confirmation(frame, app);
        }
        app.clear_text_selection();
        app.hits = hits;
        return;
    }

    let timeline = app.playback().is_some() && app.show_timeline;
    let repository = app.repo_bar_shown();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(u16::from(app.show_top_bar)),
            Constraint::Min(6), // the BSP tree: wall pane + whatever was split off it
            Constraint::Length(u16::from(app.show_shortcut_hints)),
            Constraint::Length(u16::from(timeline)),
            Constraint::Length(u16::from(repository)),
            Constraint::Length(u16::from(app.show_bottom_bar)),
        ])
        .split(area);

    if app.show_top_bar {
        let button_width = 3.min(chunks[0].width);
        let header = Rect {
            width: chunks[0].width - button_width,
            ..chunks[0]
        };
        draw_header(frame, app, header);
        let button = Rect::new(header.right(), chunks[0].y, button_width, 1);
        frame.render_widget(
            Paragraph::new(" 🗔 ").style(Style::new().fg(palette.accent).bg(palette.surface)),
            button,
        );
        hits.layout_button = Some(button);
    }
    let tree_area = chunks[1];
    hits.tree = Some((tree_area, app.chrome()));

    // Each pane records its own hit rectangles before the dividers are drawn. A zoomed pane is
    // the only pane drawn, so every hit rectangle describes the maximized view.
    let zoomed = app.zoomed();
    for p in app.pane_areas(tree_area) {
        let focused = p.id == app.win.layout.focus();
        draw_pane(frame, app, p.id, p.area, focused, &mut hits);
    }
    // Split lines still exist in the tree; they are simply not on screen while zoomed.
    hits.dividers = match zoomed {
        Some(_) => Vec::new(),
        None => app.win.layout.dividers(tree_area),
    };
    for d in &hits.dividers {
        // The line itself: a dim rule, brighter while it is being dragged.
        let style = Style::new().fg(palette.muted).bg(palette.background);
        frame
            .buffer_mut()
            .set_style(d.line, Style::new().bg(palette.background));
        for x in d.line.x..d.line.x + d.line.width {
            frame.buffer_mut().set_stringn(
                x,
                d.line.y,
                if d.dir == crate::bsp::Dir::Horizontal {
                    "│"
                } else {
                    "─"
                },
                1,
                style,
            );
        }
    }
    if zoomed.is_some() {
        draw_zoom_badge(frame, tree_area, &palette);
    }
    if app.show_shortcut_hints {
        draw_keys(frame, app, chunks[2]);
    }
    if timeline {
        draw_timeline(frame, app, chunks[3], &mut hits);
        app.playback_frame = app.playback().and_then(|p| p.frame_deadline());
    }
    if repository {
        draw_repository_bar(frame, app, chunks[4]);
    }
    if app.show_bottom_bar {
        draw_bottom_bar(frame, app, chunks[5], &mut hits);
    }
    if app.changes.diff.is_some() {
        draw_diff_popup(frame, app, &mut hits);
    }
    if app.settings_open {
        draw_settings(frame, app);
        hits.file_links.clear();
    }
    if let Some((id, anchor)) = app.tab_menu {
        let types = app.tab_types_in(id);
        let session_tab = app.tab_menu_on_session_tab();
        let height = types.len() as u16 + if session_tab { 6 } else { 4 };
        let width = 18;
        let shell_width = 22;
        let x = anchor
            .x
            .min(area.right().saturating_sub(width + shell_width));
        let y = anchor.bottom().min(area.bottom().saturating_sub(height));
        if hits.pane_rects.iter().any(|(pane, _)| *pane == id) {
            let popup = Rect::new(x, y, width, height);
            let mut rows = types
                .iter()
                .enumerate()
                .map(|(i, (label, _))| Line::from(format!(" {} {label}", i + 1)))
                .collect::<Vec<_>>();
            let detach = Line::from(" d Detach");
            rows.push(
                if matches!(app.kind_in(id), crate::app::pane::Kind::Shell(_)) {
                    detach
                } else {
                    detach.style(Style::new().fg(palette.muted))
                },
            );
            rows.push(Line::from(format!(
                " t Detached ({})",
                app.detached_count()
            )));
            if session_tab {
                rows.push(Line::from(format!(
                    " s Sessions ({})",
                    app.active_session_entries().len()
                )));
                rows.push(Line::from(" h Discover"));
            }
            frame.render_widget(Clear, popup);
            frame.render_widget(
                Paragraph::new(rows)
                    .block(Block::bordered().title(" Tab type "))
                    .style(Style::new().fg(Color::White).bg(palette.surface)),
                popup,
            );
            hits.tab_menu = Some(popup);
            let trigger = Rect::new(popup.right() - 4, y + types.len() as u16, 3, 1);
            frame.buffer_mut().set_stringn(
                trigger.x,
                trigger.y,
                if app.shell_menu.is_some() {
                    " ◀ "
                } else {
                    " ▸ "
                },
                trigger.width.into(),
                Style::new().fg(palette.accent).bg(palette.surface),
            );
            hits.shell_menu_trigger = Some(trigger);
            if let Some(menu) = &app.shell_menu {
                let count = (menu.choices.len() + 1).min(usize::from(area.height - 2));
                let first = (menu.selected + 1).saturating_sub(count);
                let height = count as u16 + 2;
                let shell_popup = Rect::new(
                    popup.right(),
                    (trigger.y - 1).min(area.bottom() - height),
                    shell_width,
                    height,
                );
                let rows = menu
                    .choices
                    .iter()
                    .map(|path| crate::shell::label(path))
                    .chain(std::iter::once("Custom…".into()))
                    .enumerate()
                    .skip(first)
                    .take(count)
                    .map(|(index, label)| {
                        let line = Line::from(format!(" {label}"));
                        if index == menu.selected {
                            line.style(Style::new().fg(palette.background).bg(palette.accent))
                        } else {
                            line
                        }
                    })
                    .collect::<Vec<_>>();
                frame.render_widget(Clear, shell_popup);
                frame.render_widget(
                    Paragraph::new(rows)
                        .block(Block::bordered().title(" Detected shells "))
                        .style(Style::new().fg(Color::White).bg(palette.surface)),
                    shell_popup,
                );
                hits.shell_menu = Some((shell_popup, first));
            }
            if app.detached_menu.is_some() {
                let selected = app.detached_menu.as_ref().map_or(0, |menu| menu.selected);
                let entries = app.detached_terminal_entries();
                if !entries.is_empty() {
                    let selected = selected.min(entries.len() - 1);
                    let detached_width = 42u16.min(area.right().saturating_sub(popup.right()));
                    if detached_width >= 10 {
                        let count = entries
                            .len()
                            .min(usize::from(area.height.saturating_sub(2)));
                        let first = (selected + 1).saturating_sub(count);
                        let height = count as u16 + 2;
                        let detached_popup = Rect::new(
                            popup.right(),
                            (y + types.len() as u16 + 1).min(area.bottom().saturating_sub(height)),
                            detached_width,
                            height,
                        );
                        let text_width = usize::from(detached_width.saturating_sub(3));
                        let rows = entries
                            .iter()
                            .skip(first)
                            .take(count)
                            .enumerate()
                            .map(|(offset, (shell, title, status))| {
                                let line = Line::from(trunc(
                                    &format!(" #{shell} {title} · {status}"),
                                    text_width,
                                ));
                                if first + offset == selected {
                                    line.style(
                                        Style::new().fg(palette.background).bg(palette.accent),
                                    )
                                } else {
                                    line
                                }
                            })
                            .collect::<Vec<_>>();
                        frame.render_widget(Clear, detached_popup);
                        frame.render_widget(
                            Paragraph::new(rows)
                                .block(
                                    Block::bordered()
                                        .title(" Detached (Enter attach · x dismiss) "),
                                )
                                .style(Style::new().fg(Color::White).bg(palette.surface)),
                            detached_popup,
                        );
                        for offset in 0..count {
                            frame.buffer_mut().set_stringn(
                                detached_popup.right() - 2,
                                detached_popup.y + 1 + offset as u16,
                                "×",
                                1,
                                Style::new().fg(Color::LightRed).bg(palette.surface),
                            );
                        }
                        hits.detached_menu = Some((detached_popup, first));
                    }
                }
            }
            if app.session_menu.is_some() && app.discover_menu.is_none() {
                let selected = app.session_menu.as_ref().map_or(0, |menu| menu.selected);
                let entries = app.session_menu_entries();
                if !entries.is_empty() {
                    let selected = selected.min(entries.len() - 1);
                    let session_width = 42u16.min(area.right().saturating_sub(popup.right()));
                    if session_width >= 10 {
                        let count = entries
                            .len()
                            .min(usize::from(area.height.saturating_sub(2)));
                        let first = (selected + 1).saturating_sub(count);
                        let height = count as u16 + 2;
                        let session_popup = Rect::new(
                            popup.right(),
                            (y + types.len() as u16 + 2).min(area.bottom().saturating_sub(height)),
                            session_width,
                            height,
                        );
                        let text_width = usize::from(session_width.saturating_sub(3));
                        let rows = entries
                            .iter()
                            .skip(first)
                            .take(count)
                            .enumerate()
                            .map(|(offset, entry)| {
                                let marker = if entry.default { " · default" } else { "" };
                                let title = display_title(&entry.title);
                                let line = Line::from(trunc(
                                    &format!(
                                        " #{} {} · {}{} · {}",
                                        entry.id, entry.harness, entry.status, marker, title
                                    ),
                                    text_width,
                                ));
                                if first + offset == selected {
                                    line.style(
                                        Style::new().fg(palette.background).bg(palette.accent),
                                    )
                                } else {
                                    line
                                }
                            })
                            .collect::<Vec<_>>();
                        frame.render_widget(Clear, session_popup);
                        frame.render_widget(
                            Paragraph::new(rows)
                                .block(
                                    Block::bordered()
                                        .title(" Sessions (bind · u stop · x remove) "),
                                )
                                .style(Style::new().fg(Color::White).bg(palette.surface)),
                            session_popup,
                        );
                        for offset in 0..count {
                            frame.buffer_mut().set_stringn(
                                session_popup.right() - 2,
                                session_popup.y + 1 + offset as u16,
                                "×",
                                1,
                                Style::new().fg(Color::LightRed).bg(palette.surface),
                            );
                        }
                        hits.session_menu = Some((session_popup, first));
                    }
                }
            }
            if let Some(menu) = &app.discover_menu {
                let discover_width = area.width.saturating_sub(2).clamp(10, 78);
                let row_capacity = usize::from(area.height.saturating_sub(6)).max(1);
                let selected = menu.selected.min(menu.matches.len().saturating_sub(1));
                let first = (selected + 1).saturating_sub(row_capacity);
                let visible = menu.matches.len().saturating_sub(first).min(row_capacity);
                let entry_rows = if menu.matches.is_empty() { 1 } else { visible };
                let height = (entry_rows + 5).min(usize::from(area.height)).max(1) as u16;
                let x = if popup.right() + discover_width <= area.right() {
                    popup.right()
                } else {
                    area.right().saturating_sub(discover_width)
                }
                .max(area.x);
                let discover_popup = Rect::new(
                    x,
                    (y + types.len() as u16 + 2).min(area.bottom().saturating_sub(height)),
                    discover_width,
                    height,
                );
                let text_width = usize::from(discover_width.saturating_sub(3));
                // Harness tabs: clickable and keyboard-switchable (Tab/Left/Right).
                let mut tabs_line = vec![Span::raw(" ")];
                let mut harness_tabs = Vec::new();
                let mut tab_x = discover_popup.x + 1;
                for harness in Harness::ALL {
                    let label = format!(" {} ", harness.label());
                    let width = label.chars().count() as u16;
                    let style = if menu.harness == harness {
                        Style::new().fg(palette.background).bg(palette.accent)
                    } else {
                        Style::new().fg(palette.muted)
                    };
                    tabs_line.push(Span::styled(label, style));
                    tabs_line.push(Span::raw(" "));
                    harness_tabs.push((harness, Rect::new(tab_x, discover_popup.y + 1, width, 1)));
                    tab_x += width + 1;
                }
                let error = menu.error();
                let mut filter_text = format!(" Filter: {}", menu.filter);
                if let Some(error) = error {
                    filter_text.push_str(&format!(" · {error}"));
                }
                let filter_line = Line::from(trunc(&filter_text, text_width))
                    .style(Style::new().fg(palette.muted));
                let rows_y = discover_popup.y + 3;
                let entries = menu.entries();
                let mut rows = vec![Line::from(tabs_line), filter_line];
                if menu.matches.is_empty() {
                    let message = error.unwrap_or(if menu.filter.is_empty() {
                        "No entries"
                    } else {
                        "No matching entries"
                    });
                    rows.push(Line::from(trunc(&format!(" {message}"), text_width)));
                } else {
                    for (offset, index) in
                        menu.matches.iter().skip(first).take(entry_rows).enumerate()
                    {
                        let Some(entry) = entries.get(*index) else {
                            continue;
                        };
                        let label = format!(
                            " {} · {} · {}",
                            entry.short_id(),
                            entry.display_title(),
                            entry.date
                        );
                        let line = Line::from(trunc(&label, text_width));
                        if first + offset == selected {
                            rows.push(
                                line.style(Style::new().fg(palette.background).bg(palette.accent)),
                            );
                        } else {
                            rows.push(line);
                        }
                    }
                }
                frame.render_widget(Clear, discover_popup);
                frame.render_widget(
                    Paragraph::new(rows)
                        .block(Block::bordered().title(format!(
                            " Discover ({}) · {} ",
                            menu.matches.len(),
                            menu.harness.label()
                        )))
                        .style(Style::new().fg(Color::White).bg(palette.surface)),
                    discover_popup,
                );
                // Draw clickable action buttons on the popup's action row.
                let actions_y = discover_popup.y + 3 + entry_rows as u16;
                let mut action_x = discover_popup.x + 1;
                let mut push_action =
                    |frame: &mut ratatui::Frame, label: &str, style: Style| -> Rect {
                        let rect = Rect::new(action_x, actions_y, label.chars().count() as u16, 1);
                        frame.buffer_mut().set_stringn(
                            action_x,
                            actions_y,
                            label,
                            label.chars().count(),
                            style,
                        );
                        action_x += label.chars().count() as u16 + 1;
                        rect
                    };
                let button_style = Style::new().fg(palette.accent).bg(palette.surface);
                let inspect = push_action(frame, "Inspect", button_style);
                let follow = push_action(frame, "Follow", button_style);
                let refresh = push_action(frame, "Refresh", button_style);
                hits.discover = Some(DiscoverHits {
                    popup: discover_popup,
                    rows_y,
                    rows_height: entry_rows as u16,
                    first,
                    harness_tabs,
                    inspect: Some(inspect),
                    follow: Some(follow),
                    refresh: Some(refresh),
                });
            }
            hits.file_links.clear();
        }
    }
    if let Some(prompt) = &app.custom_shell {
        draw_custom_shell(frame, prompt, &palette, " Shell executable path ");
        hits.file_links.clear();
    }
    if let Some(prompt) = &app.export_prompt {
        draw_export_prompt(frame, prompt, &palette);
        hits.file_links.clear();
    }
    if app.confirm_quit {
        draw_quit_confirmation(frame, app);
    }
    if let Some(selected) = app.layout_menu {
        let labels = app.layout_labels();
        let count = labels.len().min(usize::from(area.height.saturating_sub(3)));
        let first = (selected + 1).saturating_sub(count);
        let width = 30.min(area.width);
        let popup = Rect::new(area.right() - width, area.y + 1, width, count as u16 + 2);
        let rows = labels
            .iter()
            .enumerate()
            .skip(first)
            .take(count)
            .map(|(i, label)| {
                let line = Line::from(format!(" {label}"));
                if i == selected {
                    line.style(Style::new().fg(palette.background).bg(palette.accent))
                } else {
                    line
                }
            })
            .collect::<Vec<_>>();
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(rows)
                .block(Block::bordered().title(" Layout presets "))
                .style(Style::new().fg(Color::White).bg(palette.surface)),
            popup,
        );
        hits.layout_menu = Some((popup, first));
        hits.file_links.clear();
    }
    if let Some(prompt) = &app.layout_name {
        draw_custom_shell(
            frame,
            prompt,
            &palette,
            " Save layout (existing name replaces) ",
        );
        hits.file_links.clear();
    }
    if let Some(selection) = &mut app.selection {
        if app.settings_open
            || app.tab_menu.is_some()
            || app.layout_menu.is_some()
            || app.layout_name.is_some()
            || app.custom_shell.is_some()
            || app.confirm_quit
            || !hits.text_areas.contains(&selection.area)
            || !selection.render(frame.buffer_mut())
        {
            app.clear_text_selection();
        } else if selection.is_active() && app.osc8 {
            // main reprints OSC 8 links outside ratatui. Carry the selection styling
            // into that pass so it does not overwrite a highlight crossing a link.
            for link in &mut hits.file_links {
                let buf = frame.buffer_mut();
                let mut text = String::new();
                let mut reversed = false;
                let mut x = link.rect.x;
                while x < link.rect.right() {
                    let cell = &buf[(x, link.rect.y)];
                    let next = cell.modifier.contains(Modifier::REVERSED);
                    if next != reversed {
                        text.push_str(if next { "\x1b[7m" } else { "\x1b[27m" });
                        reversed = next;
                    }
                    let symbol = cell.symbol();
                    text.push_str(symbol);
                    x += symbol.width().max(1) as u16;
                }
                if reversed {
                    text.push_str("\x1b[27m");
                }
                if text.contains('\x1b') {
                    link.text = text;
                }
            }
        }
    }
    app.sync_terminal_selection(&hits);
    app.hits = hits;
}

fn draw_custom_shell(
    frame: &mut Frame,
    prompt: &crate::app::CustomShell,
    palette: &Palette,
    title: &str,
) {
    draw_path_prompt(
        frame,
        &prompt.input,
        prompt.error.as_deref(),
        palette,
        title,
    );
}

fn draw_path_prompt(
    frame: &mut Frame,
    input: &crate::app::PromptInput,
    error: Option<&str>,
    palette: &Palette,
    title: &str,
) {
    let screen = frame.area();
    let width = screen.width.min(70);
    let height = screen.height.min(6);
    if width < 3 || height < 3 {
        return;
    }
    let popup = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let style = Style::new().fg(Color::White).bg(palette.surface);
    frame.render_widget(Clear, popup);
    frame.render_widget(Block::bordered().title(title).style(style), popup);
    let field_width = usize::from(width - 2);
    let caret = input.cursor;
    let mut offset = 0;
    let before = input.text[..caret]
        .iter()
        .rev()
        .take_while(|c| {
            let next = offset + c.width().unwrap_or(0);
            if next >= field_width {
                return false;
            }
            offset = next;
            true
        })
        .count();
    let visible: String = input.text[caret - before..].iter().collect();
    let field = Rect::new(popup.x + 1, popup.y + 1, width - 2, 1);
    frame.render_widget(Paragraph::new(visible).style(style), field);
    frame.set_cursor_position((field.x + offset as u16, field.y));
    if height >= 4 {
        let hints = Rect::new(field.x, field.y + 1, field.width, 1);
        frame.render_widget(
            Paragraph::new("Enter to accept · Esc to cancel").style(style.fg(palette.muted)),
            hints,
        );
    }
    if let Some(error) = error {
        let lines = height.saturating_sub(4);
        if lines > 0 {
            frame.render_widget(
                Paragraph::new(error)
                    .style(style.fg(Color::LightRed))
                    .wrap(Wrap { trim: true }),
                Rect::new(field.x, field.y + 2, field.width, lines),
            );
        }
    }
}

fn draw_export_prompt(frame: &mut Frame, prompt: &crate::app::ExportPrompt, palette: &Palette) {
    if prompt.saved.is_none() {
        draw_path_prompt(
            frame,
            &prompt.input,
            prompt.error.as_deref(),
            palette,
            " Export session Markdown ",
        );
        return;
    }
    let screen = frame.area();
    let width = screen.width.min(78);
    let height = screen.height.min(8);
    if width < 3 || height < 3 {
        return;
    }
    let popup = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let style = Style::new().fg(Color::White).bg(palette.surface);
    let saved = prompt.saved.as_deref().unwrap_or_default();
    let text = format!(
        "Saved session export to:
{saved}

Enter/Esc to close"
    );
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(text)
            .block(Block::bordered().title(" Export complete ").style(style))
            .style(style)
            .wrap(Wrap { trim: false }),
        popup,
    );
}

fn draw_quit_confirmation(frame: &mut Frame, app: &mut App) {
    let screen = frame.area();
    let detached = app.detached_running_count();
    let (message, max_width) = if detached > 0 {
        (
            format!(
                "Quit? {detached} detached terminal{} running · Enter/Y yes · N/Esc cancel",
                if detached == 1 { "" } else { "s" }
            ),
            70,
        )
    } else {
        ("Quit? Enter/Y yes · N/Esc cancel".to_owned(), 40)
    };
    let width = screen.width.min(max_width);
    let height = screen.height.min(3);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let palette = app.theme.palette();
    let prompt = Paragraph::new(message).style(Style::new().fg(Color::White).bg(palette.surface));
    frame.render_widget(Clear, area);
    if width >= 40 && height == 3 {
        frame.render_widget(prompt.block(Block::bordered()), area);
    } else {
        frame.render_widget(prompt.wrap(Wrap { trim: true }), area);
    }
}

fn draw_settings(frame: &mut Frame, app: &App) {
    let screen = frame.area();
    let width = screen.width.min(match app.settings_page {
        SettingsPage::Recording => 78,
        _ => 66,
    });
    let height = screen.height.min(match app.settings_page {
        SettingsPage::Shortcuts => 20,
        SettingsPage::Display => 9,
        SettingsPage::Theme => 8,
        SettingsPage::Recording => 8,
        SettingsPage::Session => 15,
        SettingsPage::Monitoring => 8,
        SettingsPage::Editor => 9,
    });
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let palette = app.theme.palette();
    let (title, lines) = match app.settings_page {
        SettingsPage::Shortcuts => shortcut_settings(app, height, &palette),
        SettingsPage::Display => {
            let lines = [
                ("1 Top bar", app.show_top_bar),
                ("2 Bottom bar", app.show_bottom_bar),
                ("3 Shortcut hint bar", app.show_shortcut_hints),
                ("4 Playback timeline", app.show_timeline),
                ("5 Repository bar", app.show_repository_bar),
            ]
            .into_iter()
            .map(|(label, shown)| {
                let state = if shown { "Shown" } else { "Hidden" };
                Line::from(format!(" {label:<22} {state}"))
            })
            .chain(settings_navigation())
            .collect();
            (" Settings / Display ".into(), lines)
        }
        SettingsPage::Theme => {
            let lines = [
                Line::from(format!(" 1 Color theme           {}", app.theme.label())),
                Line::from(vec![
                    Span::raw(" Preview "),
                    Span::styled(" Surface ", Style::new().bg(palette.background)),
                    Span::styled(" Accent ", Style::new().fg(Color::Black).bg(palette.accent)),
                    Span::styled(" Link ", Style::new().fg(palette.link)),
                ]),
            ]
            .into_iter()
            .chain(settings_navigation())
            .collect();
            (" Settings / Theme ".into(), lines)
        }
        SettingsPage::Recording => {
            let row = |label: &str, enabled: bool| {
                let state = if enabled { "Enabled" } else { "Disabled" };
                Line::from(format!(" {label:<24} {state}"))
            };
            let lines = [
                row("1 Record terminal input", app.record_terminal_input),
                row("2 Record terminal output", app.record_terminal_output),
                Line::from(
                    " Recordings may contain sensitive data and are not automatically filtered.",
                ),
            ]
            .into_iter()
            .chain(settings_navigation())
            .collect();
            (" Settings / Terminal Recording ".into(), lines)
        }
        SettingsPage::Session => {
            let colors = &app.session_colors;
            let mut legend = vec![Span::raw(" Fast ")];
            for color in crate::appearance::HEAT {
                legend.push(Span::styled("   ", Style::new().bg(color)));
            }
            legend.extend([
                Span::raw(" Slow   "),
                Span::styled("  ", Style::new().bg(crate::appearance::UNTIMED)),
                Span::raw(" Unknown / uncertain"),
            ]);
            let color_row = |label: &str, name: &str, color: Option<Color>| {
                Line::from(vec![
                    Span::raw(format!(" {label:<21} ")),
                    Span::styled("  ", Style::new().bg(color.unwrap_or(palette.surface))),
                    Span::raw(format!(" {name}")),
                ])
            };
            let lines = [
                color_row(
                    "1 Input context",
                    colors.input.label(),
                    colors.input.color(),
                ),
                Line::from(format!(
                    " {:<21}   {}",
                    "2 Brick text weight",
                    app.brick_weight.label()
                )),
                color_row(
                    "3 Output context",
                    colors.output.label(),
                    colors.output.color(),
                ),
                color_row(
                    "4 Session background",
                    colors.background.label(),
                    colors.background(),
                ),
                color_row(
                    "5 Request bricks",
                    colors.request.label(),
                    colors.request.color(),
                ),
                color_row(
                    "6 Answer bricks",
                    colors.answer.label(),
                    colors.answer.color(),
                ),
                color_row(
                    "7 Selection highlight",
                    colors.selection.label(),
                    Some(if app.snapshot().is_some() {
                        colors.execution_selection()
                    } else {
                        colors.selection.color().unwrap_or(palette.accent)
                    }),
                ),
                Line::from(format!(
                    " {:<24} {:?}",
                    "8 Execution colors", colors.profile
                )),
                Line::from(legend),
                Line::from(" Duration uses neutral selection and may include response estimates."),
            ]
            .into_iter()
            .chain(settings_navigation())
            .collect();
            (" Settings / Session ".into(), lines)
        }
        SettingsPage::Monitoring => {
            let lines = [
                ("1 gev monitoring", app.gev_monitoring_enabled()),
                ("2 Codex monitoring", app.codex_monitoring_enabled()),
            ]
            .into_iter()
            .map(|(label, enabled)| {
                let state = if enabled { "Enabled" } else { "Disabled" };
                Line::from(format!(" {label:<22} {state}"))
            })
            .chain(settings_navigation())
            .collect();
            (" Settings / Monitoring ".into(), lines)
        }
        SettingsPage::Editor => {
            let path_line = match &app.editor_path_edit {
                Some(input) => {
                    let text: String = input.text.iter().collect();
                    let (before, after) = text.split_at(
                        text.char_indices()
                            .nth(input.cursor)
                            .map_or(text.len(), |(index, _)| index),
                    );
                    Line::from(format!(" 2 Editor path  {before}▏{after}"))
                }
                None if app.editor_path.is_empty() => {
                    Line::from(" 2 Editor path  (not set)".to_owned())
                }
                None => Line::from(format!(" 2 Editor path  {}", app.editor_path)),
            };
            let hint = if app.editor_path_edit.is_some() {
                " Type the editor program path · Enter save · Esc cancel"
            } else {
                " Edit button in the diff window opens the file with this"
            };
            let lines = [
                Line::from(format!(" 1 Open files with  {}", app.editor_mode.label())),
                path_line,
                Line::from(hint.to_owned()),
            ]
            .into_iter()
            .chain(settings_navigation())
            .collect();
            (" Settings / Editor ".into(), lines)
        }
    };
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(title)
                    .border_style(Style::new().fg(palette.border)),
            )
            .style(Style::new().fg(Color::White).bg(palette.surface)),
        area,
    );
}

fn settings_navigation() -> [Line<'static>; 2] {
    [
        Line::from(" Number keys change values"),
        Line::from(" Tab/Shift+Tab switch · Esc close"),
    ]
}

fn shortcut_settings<'a>(app: &'a App, height: u16, palette: &Palette) -> (String, Vec<Line<'a>>) {
    let editor = &app.shortcuts;
    let matches = editor.matches();
    let selected = matches.iter().position(|&index| index == editor.selected);
    let visible = height.saturating_sub(6) as usize;
    let start = selected
        .unwrap_or_default()
        .saturating_sub(visible / 2)
        .min(matches.len().saturating_sub(visible));
    let search_cursor = if editor.searching { "▏" } else { "" };
    let mut lines = vec![Line::from(format!(
        " Search: {}{search_cursor}",
        editor.query
    ))];
    for &index in matches.iter().skip(start).take(visible) {
        let binding = &editor.bindings[index];
        let text = format!(" {:<32} {}", binding.label, binding.key.label());
        let style = if index == editor.selected {
            Style::new().fg(Color::Black).bg(palette.accent)
        } else {
            Style::default()
        };
        lines.push(Line::styled(text, style));
    }
    if matches.is_empty() {
        lines.push(Line::from(" No shortcuts found"));
    }
    lines.push(Line::from(if editor.capturing {
        " Press the new shortcut · Esc cancel"
    } else if editor.searching {
        " Enter show results · Esc clear search"
    } else {
        " / Search · ↑/↓ Select · Enter change · Del restore · Esc close"
    }));
    lines.push(Line::from(
        if !editor.searching && !editor.capturing && editor.message.is_empty() {
            " Tab/Shift+Tab switch pages"
        } else {
            editor.message
        },
    ));
    let title = format!(
        " Settings / Keyboard shortcuts ({}/{}) ",
        selected.map_or(0, |position| position + 1),
        matches.len()
    );
    (title, lines)
}

/// Emoji mode goes to a plain black board and drops the block fills entirely: the glyphs carry the
/// whole picture, so the wall is only as wide as the glyphs themselves.
const BOARD_BG_EMOJI: Color = Color::Rgb(0, 0, 0);

fn board_bg(glyphs: Glyphs, surface: Color) -> Color {
    match glyphs {
        Glyphs::Text => surface,
        Glyphs::Emoji => BOARD_BG_EMOJI,
    }
}

/// Ink for the glyph when there is no block behind it (emoji mode).
fn glyph_ink(io: Io, st: Status) -> Color {
    let input = matches!(io, Io::Read);
    match st {
        Status::Failed => Color::Rgb(240, 110, 110),
        Status::Cancelled => Color::Rgb(120, 124, 140),
        Status::Running => Color::Rgb(255, 236, 150),
        _ if input => Color::Rgb(150, 190, 255),
        _ => Color::Rgb(255, 236, 170),
    }
}

fn is_light(color: Color) -> bool {
    match color {
        Color::Rgb(r, g, b) => {
            299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) >= 125_000
        }
        _ => false,
    }
}

/// Block fill. Two families by direction, deliberately close in shade so the board reads as one
/// surface: inputs sit darker, outputs lighter. `t` is 0.0 for the palest and 1.0 for the deepest.
fn block_fill(input: bool, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    if input {
        // dark slate -> deeper navy
        Color::Rgb(lerp(72, 52), lerp(78, 60), lerp(98, 92))
    } else {
        // pale lavender -> warm cream
        Color::Rgb(lerp(206, 232), lerp(203, 228), lerp(224, 198))
    }
}

fn status_color(st: Status) -> Color {
    match st {
        Status::Running => Color::Rgb(120, 180, 255),
        Status::Completed => Color::Rgb(120, 200, 140),
        Status::Unknown | Status::Incomplete => Color::Rgb(236, 190, 100),
        Status::Failed => Color::Rgb(240, 110, 110),
        Status::Cancelled => Color::Rgb(170, 160, 190),
    }
}

fn format_rate(bytes: u64, compact: bool) -> String {
    let units = if compact {
        ["", "K", "M", "G", "T", "P", "E"]
    } else {
        ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]
    };
    let mut rate = bytes as f64;
    let mut unit = units.iter();
    let mut suffix = unit.next().unwrap();
    while rate >= 1024.0 {
        rate /= 1024.0;
        suffix = unit.next().unwrap();
    }
    if compact || bytes < 1024 || rate >= 10.0 {
        format!("{rate:.0}{suffix}")
    } else {
        format!("{rate:.1}{suffix}")
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let metrics = app.system_metrics;
    let usage = |value: Option<u8>| value.map_or("—".into(), |value| format!("{value}%"));
    let width = usize::from(area.width);
    let indicators = |compact| {
        let rates = |value: Option<(u64, u64)>, first_label, second_label| {
            value.map_or("—".into(), |(first, second)| {
                let first = format_rate(first, compact);
                let second = format_rate(second, compact);
                if compact {
                    format!("{first_label}{first}{second_label}{second}/s")
                } else {
                    format!("{first_label}{first}/s {second_label}{second}/s")
                }
            })
        };
        let separator = if compact { " " } else { " · " };
        let usage_space = if compact { "" } else { " " };
        let base = [
            format!("CPU{usage_space}{}", usage(metrics.cpu)),
            format!("RAM{usage_space}{}", usage(metrics.ram)),
            format!("Disk {}", rates(metrics.disk, "R", "W")),
        ]
        .join(separator);
        let network = rates(metrics.network, "↓", "↑");
        let primary = format!("{base}{separator}Net {network}");
        let all = metrics.gpu.map_or_else(
            || primary.clone(),
            |gpu| format!("{base}{separator}GPU{usage_space}{gpu}%{separator}Net {network}"),
        );
        (primary, all)
    };

    let (full, full_with_gpu) = indicators(false);
    let (compact, compact_with_gpu) = indicators(true);
    let text = [&full_with_gpu, &compact_with_gpu, &full, &compact]
        .into_iter()
        .find(|text| text.width() <= width)
        .unwrap_or(&compact);
    let detached = app.detached_count();
    let text = if detached > 0 {
        format!("{text} · {detached} detached")
    } else {
        text.to_owned()
    };
    f.render_widget(Paragraph::new(trunc(&text, width)), area);
}

/// Draws the wall of one Session view and records its scrollable content rectangle.
///
/// Dots and bricks share the same layout and hit rectangles. `view_id` is resolved by
/// the pane that owns this wall, so every number below (mode, size, selection, scroll,
/// pan, geometry) comes from that view and from nothing else.
fn draw_wall_area(
    frame: &mut Frame,
    app: &mut App,
    view_id: crate::session_view::SessionViewId,
    area: Rect,
    hits: &mut HitRects,
) {
    let palette = app.theme.palette();
    let bg = app
        .session_colors
        .background()
        .unwrap_or_else(|| board_bg(app.glyphs, palette.surface));
    frame.buffer_mut().set_style(area, Style::new().bg(bg));
    if area.height == 0 || area.width == 0 {
        return;
    }
    // Reserve one line inside Context only, keeping at least one tile visible.
    let mut area = area;
    let (in_context, size) = {
        let view = app.win.views.get(view_id);
        (view.in_context, view.size)
    };
    let axis =
        in_context && app.slots(app.win.views.get(view_id)) > 0 && area.height > size.tile_h();
    if axis {
        area.height -= 1;
    }
    prepare_wall(app, view_id, area);
    let session = app.view_session_binding(view_id);
    let record = session.and_then(|session| app.ws.get(session));
    let view = app.win.views.get(view_id);
    let window_h = view.wall_window_h(app.win.window_rows, area.height);
    hits.wall_scroll = view.scroll_rows(window_h);
    hits.wall_max_scroll = view.max_scroll(window_h);
    hits.wall = area;

    let tile_h = view.size.tile_h();
    let now = record.map_or(0, |record| record.demo_clock());
    let sel = view.sel;
    let glyphs = app.glyphs;
    let current = record.and_then(|record| record.current_running());
    let animate = app.animate;
    let buf = frame.buffer_mut();
    if record.is_none() {
        let message = if session.is_none() {
            "No active sessions"
        } else {
            "Session unavailable"
        };
        buf.set_stringn(
            area.x,
            area.y,
            message,
            area.width as usize,
            Style::new().fg(palette.muted),
        );
        return;
    }
    if view.in_context && app.slots(view) == 0 {
        buf.set_stringn(
            area.x,
            area.y,
            "No model rounds identified",
            area.width as usize,
            Style::new().fg(palette.muted),
        );
    }
    let pitch = usize::from(view.size.pitch());
    let left = view.left_column();
    if axis {
        let ink = if is_light(bg) {
            palette.background
        } else {
            palette.border
        };
        if let Some(record) = record {
            draw_input_references(buf, &record.projection().context, view, area, ink);
        }
    }
    let margin = view.flow.margin;
    let first = hits.wall_scroll / pitch;
    let height = usize::from(window_h).div_ceil(pitch);
    for n in first..first + height {
        let y = n * pitch;
        let top = area.y + (y - hits.wall_scroll) as u16;
        let bottom = top.saturating_add(tile_h).min(area.bottom());
        let row = view.flow.visible(y, 1);
        if row.is_empty() {
            break;
        }
        if view.in_context {
            // Short rounds can be completely off screen. Keep their numbers.
            let digits = usize::from(margin.saturating_sub(1));
            let ink = if is_light(bg) {
                palette.background
            } else {
                palette.accent
            };
            buf.set_stringn(
                area.x,
                top,
                format!("{:0digits$}", n + 1),
                margin.into(),
                Style::new().fg(ink),
            );
        }
        for block in row.iter().skip(left).take(view.flow.per_row.into()) {
            let ev_idx = block.ev;
            let x = area.x + view.flow.screen_x(block, left).unwrap();
            let vis = Rect::new(x, top, block.w, bottom - top);
            hits.blocks.push((ev_idx, vis));
            let Some(record) = record else {
                continue;
            };
            if let Some(session) = record.snapshot() {
                let tile = if view.in_context {
                    let context = &record.projection().context;
                    let row = &context.rows[n];
                    let round = row.round(session);
                    if let Some(input) = context.input(session, ev_idx) {
                        WallTile {
                            heat: None,
                            group: input.origin,
                            brick: Some(crate::execution::input_brick(input.item)),
                            evidence: Some(input.item.evidence),
                            status: Status::Unknown,
                            expensive: false,
                        }
                    } else {
                        WallTile {
                            heat: None,
                            group: Some(n),
                            brick: None,
                            evidence: None,
                            status: crate::session::semantic::status(row.model(session)).into(),
                            expensive: round
                                .usage
                                .as_ref()
                                .and_then(|u| crate::session::semantic::tokens(u).total)
                                .is_some_and(|n| n > crate::data::EXPENSIVE_TOKENS),
                        }
                    }
                } else {
                    // The geometry and the projection have the same length by
                    // construction; a checked lookup keeps a stale pair harmless.
                    let Some(id) = record.projection().wall_ids.get(ev_idx) else {
                        debug_assert!(false, "wall geometry outlived its projection");
                        continue;
                    };
                    let Some(activity) = session.semantic_activity(id) else {
                        debug_assert!(false, "projected activity is missing");
                        continue;
                    };
                    let Some(&group) = record.projection().wall_groups.get(ev_idx) else {
                        debug_assert!(false, "wall geometry outlived its projection");
                        continue;
                    };
                    WallTile {
                        heat: (app.session_colors.profile
                            == crate::appearance::ColorProfile::Duration)
                            .then(|| {
                                app.session_colors
                                    .thresholds
                                    .color(crate::execution::heat_duration(&activity))
                            }),
                        group: Some(group),
                        brick: crate::execution::brick(&activity.content),
                        evidence: None,
                        status: activity.status.into(),
                        expensive: matches!(&activity.content, crate::session::semantic::Content::Model(m)
                        if m.usage.as_ref().and_then(|u| u.total).is_some_and(|n| n > crate::data::EXPENSIVE_TOKENS)),
                    }
                };
                draw_execution_tile(buf, app, view, &palette, vis, ev_idx, tile, bg);
                continue;
            }
            let Some(ev) = record.events().get(ev_idx) else {
                debug_assert!(false, "demo wall geometry outlived its events");
                continue;
            };
            draw_tile(
                buf,
                ev.io,
                ev.status_at(now),
                vis,
                sel == Some(ev_idx),
                current == Some(ev_idx),
                view.size,
                glyphs,
                animate,
                now,
                &app.tile_glyph_at(view.size, ev, now),
                ev.tokens > crate::data::EXPENSIVE_TOKENS,
                palette.accent,
                app.session_colors.selection.color(),
                bg,
                app.session_colors.brick(ev.kind, ev.io),
                app.brick_weight,
            );
        }
    }
}

/// Lay the wall out at its final width and keep the selection on screen.
///
/// Geometry mutation happens here, before the paint pass reads the view: the renderer
/// never edits a flow while it is indexing it.
///
/// Whether the selection was on screen is a question about this view, so it is answered
/// from this view's own flow. Asking the frame's shared hit rectangles instead would let
/// another pane — which drew earlier and may show the same slot index — pull this wall's
/// parked selection back into view.
fn prepare_wall(app: &mut App, view_id: crate::session_view::SessionViewId, area: Rect) {
    let (reflow, was_visible) = {
        let view = app.win.views.get(view_id);
        let window_h = view.wall_window_h(app.win.window_rows, area.height);
        let was_visible = view.sel.is_some_and(|slot| {
            view.flow.block(slot).is_some_and(|block| {
                let top = view.scroll_rows(window_h);
                block.y >= top
                    && block.y + usize::from(view.size.tile_h()) <= top + usize::from(window_h)
            })
        });
        (
            view.flow.size != view.size || !app.hits.wall_bodies.iter().any(|(_, r)| *r == area),
            was_visible,
        )
    };
    app.refresh_layout(view_id, area.width);
    let window_h = {
        let view = app.win.views.get(view_id);
        view.wall_window_h(app.win.window_rows, area.height)
    };
    let reveal_mapped = std::mem::take(&mut app.win.views.get_mut(view_id).reveal_mapped);
    // Keep a visible selection on screen through reflow, without undoing
    // a manual pan away from it or disengaging Follow.
    let refollow = {
        let view = app.win.views.get(view_id);
        reflow && !view.follow && !(view.in_context && view.context_panned) && was_visible
    };
    if reveal_mapped || refollow {
        app.win.views.get_mut(view_id).ensure_visible(window_h);
    }
}

fn input_label(tokens: u64) -> String {
    match tokens {
        0..=999 => tokens.to_string(),
        1000..=999_999 => format!("{:.1}k", tokens as f64 / 1_000.0),
        _ => format!("{:.1}M", tokens as f64 / 1_000_000.0),
    }
}

/// The arrow, not the edge of the text, is directly below the inference dot.
/// Try the other side of the arrow at edges and keep a cell between labels.
fn draw_input_references(
    buf: &mut Buffer,
    context: &crate::context::Context,
    view: &crate::session_view::SessionView,
    wall: Rect,
    ink: Color,
) {
    let width = usize::from(wall.width);
    let y = wall.bottom();
    let style = Style::new().fg(ink);
    if context.references.is_empty() {
        let label = if width >= 28 {
            "Input tok refs · unavailable"
        } else {
            "In tok —"
        };
        buf.set_stringn(wall.x, y, label, width, style);
        return;
    }
    let mut occupied = Vec::new();
    let fits = |ranges: &[(usize, usize)], x: usize, len: usize| {
        x >= 3
            && x + len <= width
            && ranges
                .iter()
                .all(|&(start, end)| x > end || x + len < start)
    };
    let left = view.left_column();
    for (priority, &(n, tokens)) in context.references.iter().enumerate() {
        let dot = &view.flow.blocks[context.rows[n].dot];
        let Some(x) = view.flow.screen_x(dot, left) else {
            // The first sample is the newest recorded input. Reserve its
            // right-edge label before fitting any secondary arrows.
            if priority == 0 && dot.x / view.size.stride() >= left + usize::from(view.flow.per_row)
            {
                let label = input_label(tokens);
                let gap = usize::from(width > label.len() + 1);
                if let Some(start) = width.checked_sub(label.len() + gap + 1) {
                    occupied.push((start, width));
                    buf.set_string(wall.x + start as u16, y, label, style.bold());
                    buf.set_string(wall.right() - 1, y, "→", style.bold());
                }
            }
            continue;
        };
        let x = usize::from(x + (dot.w - 1) / 2);
        let label = input_label(tokens);
        let len = 1 + label.len();
        let (start, text) = if fits(&occupied, x, len) {
            (x, format!("↑{label}"))
        } else if x >= label.len() && (priority == 0 || fits(&occupied, x - label.len(), len)) {
            (x - label.len(), format!("{label}↑"))
        } else {
            continue;
        };
        occupied.push((start, start + len));
        buf.set_string(wall.x + start as u16, y, text, style.bold());
    }
    // A very narrow pane can fit the latest count without a legend.
    let room = occupied
        .iter()
        .map(|&(start, _)| start.saturating_sub(1))
        .min()
        .unwrap_or(width);
    let legend = match room {
        14.. => "Input tok refs",
        11.. => "In tok refs",
        10 => "In tok ref",
        6.. => "In tok",
        2.. => "In",
        _ => "",
    };
    buf.set_string(wall.x, y, legend, style);
}

struct WallTile {
    heat: Option<Color>,
    group: Option<usize>,
    brick: Option<(crate::data::Kind, Tone)>,
    status: Status,
    expensive: bool,
    evidence: Option<crate::session::Evidence>,
}

#[allow(clippy::too_many_arguments)]
fn draw_execution_tile(
    buf: &mut Buffer,
    app: &App,
    view: &crate::session_view::SessionView,
    palette: &Palette,
    rect: Rect,
    index: usize,
    tile: WallTile,
    bg: Color,
) {
    let color = |tone| {
        if let Some(heat) = tile.heat {
            return heat;
        }
        tile.group.map_or_else(
            || palette.neutral(tone),
            |group| palette.interval(group, tone),
        )
    };
    let selected = view.sel == Some(index);
    let highlight = if tile.heat.is_some() {
        palette.duration_selection()
    } else {
        app.session_colors.execution_selection()
    };
    let status = tile.status;
    let y = rect.y + (rect.height - 1) / 2;
    let mut style = Style::new();
    if app.brick_weight.is_bold(selected) {
        style = style.bold();
    }
    let Some((kind, tone)) = tile.brick else {
        let x = rect.x + (rect.width - 1) / 2;
        let mut ink = color(Tone::Medium);
        if selected && tile.heat.is_some() {
            // Only the dot and any outcome mark occupy the boundary.
            ink = palette.background;
            style = style.bold().bg(highlight);
        } else {
            if selected {
                ink = highlight;
                style = style.bold().underlined();
            }
            if is_light(bg) {
                ink = tint(ink, palette.background, 0.55);
            }
        }
        if tile.expensive {
            style = style.add_modifier(Modifier::RAPID_BLINK | Modifier::UNDERLINED);
        }
        // At one cell combine the boundary and its outcome in one circle.
        let dot = match (rect.width, status) {
            (1, Status::Failed) => "⊗",
            (1, Status::Cancelled) => "⊘",
            (1, Status::Incomplete) => "◌",
            _ => "●",
        };
        buf[(x, y)].set_symbol(dot).set_style(style.fg(ink));
        // Keep the boundary visible even when the request failed or was cancelled.
        let mark = match status {
            Status::Failed => "✗",
            Status::Cancelled => "⊘",
            Status::Incomplete => "…",
            _ => return,
        };
        if x + 1 < rect.right() {
            buf[(x + 1, y)]
                .set_symbol(mark)
                .set_fg(ink)
                .set_bg(style.bg.unwrap_or(bg));
        }
        return;
    };

    let fill = if selected { highlight } else { color(tone) };
    use crate::session::Evidence;
    let glyph = match status {
        _ if tile.evidence == Some(Evidence::Unavailable) => "×".into(),
        Status::Failed | Status::Cancelled | Status::Incomplete => {
            app.status_glyph(view.size, status, 0).into()
        }
        _ => app.kind_glyph(view.size, kind, kind.glyph()),
    };
    let width = (glyph.width() as u16).min(rect.width);
    let x = rect.x + (rect.width - width) / 2;
    let ink = if is_light(fill) {
        palette.background
    } else {
        Color::White
    };
    buf.set_stringn(x, y, glyph, width as usize, style.fg(ink));
    if let Some(mark) = match tile.evidence {
        Some(Evidence::Inferred) => Some("·"),
        Some(Evidence::HashVerified) => Some("✓"),
        _ => None,
    } {
        if x + width < rect.right() {
            buf[(rect.right() - 1, y)].set_symbol(mark).set_fg(ink);
        } else {
            let modifier = if tile.evidence == Some(Evidence::Inferred) {
                Modifier::ITALIC
            } else {
                Modifier::UNDERLINED
            };
            buf[(x, y)].set_style(Style::new().add_modifier(modifier));
        }
    }
    // Apply the fill last, including the continuation cell of wide glyphs.
    buf.set_style(rect, Style::new().bg(fill));
}

/// One synthetic demo block.
///
/// Shade: inputs are dark, outputs light. The shade step inside a family is age/status, never
/// read/write on its own, so the two families stay visually distinct.
/// The live node is the only block with a border (white ring); everything else is borderless.
#[allow(clippy::too_many_arguments)]
fn draw_tile(
    buf: &mut Buffer,
    io: Io,
    st: Status,
    rect: Rect,
    selected: bool,
    is_current: bool,
    size: Size,
    glyphs: Glyphs,
    animate: bool,
    now: u64,
    glyph: &str,
    expensive: bool,
    accent: Color,
    selection_color: Option<Color>,
    board_bg: Color,
    brick_color: Option<Color>,
    weight: BrickWeight,
) {
    let input = matches!(io, Io::Read);
    // Depth within the family: failed reads sit at the deep end, cancelled at the pale end.
    let t = match st {
        Status::Failed => 0.9,
        Status::Cancelled => 0.45,
        Status::Running => {
            if animate && (now / 320).is_multiple_of(2) {
                0.1
            } else {
                0.35
            }
        }
        Status::Completed => 0.2,
        Status::Unknown | Status::Incomplete => 0.55,
    };
    let emoji = glyphs == Glyphs::Emoji;
    let mut fill = if let Some(color) = brick_color {
        tint(color, Color::Rgb(35, 41, 60), t * 0.45)
    } else if emoji {
        board_bg
    } else {
        block_fill(input, t)
    };
    // A compact block has no gutter to ring, so the live node and the selection are marked on the
    // block itself: the live one goes to full-contrast ink, the selected one takes an accent tint.
    // The live node is the one block that flips to near-white, so it is findable in a glance at
    // any size. (At the large size it also gets the gutter ring.)
    let compact_live = is_current && size != Size::Large && !emoji;
    if compact_live {
        fill = brick_color.map_or(Color::Rgb(248, 250, 255), |color| {
            tint(color, Color::Rgb(255, 255, 255), 0.3)
        });
    }
    let custom_selection = selection_color.filter(|_| selected);
    if let Some(highlight) = custom_selection {
        fill = if emoji && brick_color.is_none() {
            highlight
        } else {
            tint(fill, highlight, 0.85)
        };
    } else if selected && (!emoji || brick_color.is_some() || size == Size::Micro) {
        fill = tint(fill, accent, 0.45);
    }
    buf.set_style(rect, Style::new().bg(fill));

    // Glyph: dark ink on the light blocks, light ink on the dark ones.
    let ink = if input {
        Color::Rgb(190, 198, 222)
    } else {
        Color::Rgb(58, 62, 96)
    };
    if rect.width > 0 && rect.height > 0 {
        let gw = match glyphs {
            Glyphs::Text => 1,
            Glyphs::Emoji => UnicodeWidthStr::width(glyph) as u16,
        }
        .min(rect.width);
        // Centre by leftover space rather than dividing by two, so a 1-cell glyph in a 2-cell
        // block sits flush rather than drifting a cell to the right.
        let gx = rect.x + (rect.width - gw) / 2;
        let gy = rect.y + (rect.height - 1) / 2;
        let ink = if brick_color.is_some() || custom_selection.is_some() {
            if is_light(fill) {
                Color::Rgb(20, 22, 30)
            } else {
                Color::White
            }
        } else if emoji && is_light(board_bg) {
            tint(glyph_ink(io, st), Color::Rgb(0, 0, 0), 0.62)
        } else if emoji {
            glyph_ink(io, st)
        } else if compact_live {
            Color::Rgb(38, 42, 62)
        } else {
            ink
        };
        let mut style = Style::new().fg(ink).bg(fill);
        if weight.is_bold(compact_live) {
            style = style.add_modifier(Modifier::BOLD);
        }
        if st == Status::Cancelled && !compact_live {
            style = style.add_modifier(Modifier::DIM);
        }
        // Expensive events: > 10M mock tokens blinks rapidly and underlines, on top of whatever
        // the block already looks like. Blink is a cell attribute, so it costs no extra space.
        if expensive {
            if brick_color.is_none() && custom_selection.is_none() {
                let warning = if emoji && is_light(board_bg) {
                    Color::Rgb(112, 77, 0)
                } else {
                    Color::Rgb(255, 232, 120)
                };
                style = style.fg(warning);
            }
            style = style.add_modifier(Modifier::RAPID_BLINK | Modifier::UNDERLINED);
        }
        // Emoji go in cell by cell, never through `set_stringn`. A 2-cell glyph there wipes its
        // continuation cell with `reset()` — symbol *and* style — which punches a dark notch out
        // of the block. Writing the symbol and then re-applying the fill keeps the block solid.
        if gw > 1 && UnicodeWidthStr::width(glyph) > 1 {
            let mut cx = gx;
            for ch in glyph.chars() {
                if cx >= rect.right() {
                    break;
                }
                buf[(cx, gy)].set_symbol(&ch.to_string()).set_style(style);
                cx += 1;
            }
            for dx in gx..cx {
                buf[(dx, gy)].set_style(Style::new().bg(fill));
            }
        } else {
            buf.set_stringn(gx, gy, glyph, gw as usize, style);
        }
    }
}

/// A real pty tab: blit the emulator's screen cell by cell.
///
/// Cells are written individually rather than through `set_stringn`, for the same reason the emoji
/// blocks are: a wide glyph occupies two cells and `set_stringn` would let the second one be
/// overwritten by the next character. The emulator tells us which cells are wide, so the continuation
/// cell is written as a blank with the same style and skipped over.
fn draw_pty_tab(
    f: &mut Frame,
    tab: &mut crate::pty::PtyTab,
    mut body: Rect,
    bg: Color,
    focused: bool,
    resize: bool,
    palette: Palette,
) -> Option<(Rect, Rect, u16)> {
    // Reserve the gutter even before there is history so output cannot change the PTY width.
    let track = (body.width > 1).then(|| {
        body.width -= 1;
        Rect::new(body.right(), body.y, 1, body.height)
    });
    // Each visible PTY has one sizing view.
    let exited = tab.exited();
    if resize && !exited {
        tab.resize(body.width, body.height);
    }
    let crate::pty::ScreenSnapshot {
        lines,
        cursor,
        scrollback,
        history,
    } = tab.screen_snapshot();
    for (r, line) in lines.iter().enumerate().take(body.height as usize) {
        let y = body.y + r as u16;
        let mut x = body.x;
        for cell in line.iter() {
            if x >= body.right() || (cell.wide && x + 1 >= body.right()) {
                break;
            }
            if cell.wide_cont {
                x += 1;
                continue;
            }
            let mut style = Style::new().fg(cell.fg).add_modifier(cell.modifiers);
            if cell.selected {
                style = style.add_modifier(Modifier::REVERSED);
            }
            if let Some(c) = cell.bg {
                // `Reset` would punch a hole through the panel's own black, so treat it as none.
                if c != Color::Reset {
                    style = style.bg(c);
                } else {
                    style = style.bg(bg);
                }
            } else {
                style = style.bg(bg);
            }
            f.buffer_mut().set_stringn(x, y, &cell.text, 2, style);
            x += if cell.wide { 2 } else { 1 };
        }
    }
    // Fill the rest of the body so old content does not show through.
    for r in lines.len()..body.height as usize {
        let y = body.y + r as u16;
        f.buffer_mut()
            .set_style(Rect::new(body.x, y, body.width, 1), Style::new().bg(bg));
    }
    if exited && scrollback == 0 {
        let msg = tab.exit.as_deref().unwrap_or_default();
        let row = Rect::new(body.x, body.y, body.width, 1);
        f.render_widget(Clear, row);
        f.buffer_mut().set_stringn(
            body.x,
            body.y,
            format!(" {msg}"),
            body.width as usize,
            Style::new().fg(Color::Rgb(240, 110, 110)).bg(bg),
        );
    }
    if focused && !exited {
        if let Some((mut col, row)) =
            cursor.filter(|&(col, row)| col < body.width && row < body.height)
        {
            // Draw the caret in the buffer so host cursor movement during a repaint stays hidden.
            if lines[row as usize][col as usize].wide_cont {
                col = col.saturating_sub(1);
            }
            if !lines[row as usize][col as usize].selected {
                if let Some(cell) = f.buffer_mut().cell_mut((body.x + col, body.y + row)) {
                    cell.modifier.toggle(Modifier::REVERSED);
                }
            }
        }
    }
    track.filter(|_| history > 0).map(|track| {
        let thumb = draw_scrollbar(
            f,
            track,
            history,
            history.saturating_sub(scrollback),
            palette,
            bg,
        );
        (track, thumb, history)
    })
}

fn draw_scrollbar(
    f: &mut Frame,
    track: Rect,
    max_scroll: u16,
    scroll: u16,
    palette: Palette,
    bg: Color,
) -> Rect {
    let viewport = u32::from(track.height);
    let max = u32::from(max_scroll);
    let thumb_height = (viewport * viewport / (viewport + max)).max(1) as u16;
    let travel = u32::from(track.height - thumb_height);
    let offset = ((u32::from(scroll.min(max_scroll)) * travel + max / 2) / max) as u16;
    let thumb = Rect::new(track.x, track.y + offset, 1, thumb_height);
    let buf = f.buffer_mut();
    for row in track.y..track.bottom() {
        let (symbol, color) = if (thumb.y..thumb.bottom()).contains(&row) {
            ("█", palette.accent)
        } else {
            ("│", palette.muted)
        };
        buf.set_string(track.x, row, symbol, Style::new().fg(color).bg(bg));
    }
    thumb
}

/// 12_345_678 -> "12.3M". Tokens are mock data; the point is the order of magnitude.
fn short_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.0}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// `file://` URL for a local path. Forward slashes and percent-encoding of the characters that
/// actually break a URL; plenty of terminals accept the raw path, but a correct URL costs little.
pub(crate) fn file_url(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let norm = if norm.starts_with('/') {
        norm
    } else {
        format!("/{norm}")
    };
    let mut out = String::from("file://");
    for ch in norm.chars() {
        match ch {
            ' ' => out.push_str("%20"),
            '"' => out.push_str("%22"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    out
}

fn shorten(s: &str, max: usize) -> String {
    if UnicodeWidthStr::width(s) <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(3);
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > keep {
            break;
        }
        out.push(ch);
        w += cw;
    }
    format!("…{out}")
}

fn st_label(st: Status) -> &'static str {
    match st {
        Status::Running => "running",
        Status::Completed => "done",
        Status::Unknown => "unknown",
        Status::Incomplete => "incomplete",
        Status::Failed => "failed",
        Status::Cancelled => "cancelled",
    }
}

/// Marks a maximized pane on its top border, so the zoomed view is never mistaken for a
/// single-pane workspace.
fn draw_zoom_badge(f: &mut Frame, area: Rect, palette: &Palette) {
    let label = " ZOOM ";
    let width = UnicodeWidthStr::width(label) as u16;
    if area.width < width + 2 || area.height == 0 {
        return;
    }
    f.buffer_mut().set_stringn(
        area.right() - width - 1,
        area.y,
        label,
        width.into(),
        Style::new()
            .fg(palette.background)
            .bg(palette.accent)
            .add_modifier(Modifier::BOLD),
    );
}

/// Draws one panel pane: its tab strip, then its content. The pane's explicit
/// strip decides what the tab strip highlights, so two panes can show different
/// things at once.
fn draw_pane(
    f: &mut Frame,
    app: &mut App,
    id: crate::bsp::PaneId,
    area: Rect,
    focused: bool,
    hits: &mut HitRects,
) {
    use crate::app::pane::Kind;
    use crate::app::TabKind;

    let palette = app.theme.palette();
    let term_bg = palette.background;
    hits.pane_rects.push((id, area));
    let kind = app.kind_in(id);
    let kind_is_wall = matches!(kind, Kind::Wall | Kind::SessionTab(_));
    if area.height < 2 || area.width < 8 {
        return;
    }

    let pane_bg = if kind_is_wall {
        app.session_colors.background().unwrap_or(palette.surface)
    } else {
        term_bg
    };
    let light_pane = is_light(pane_bg);
    let border_fg = match (light_pane, focused) {
        (true, true) => Color::Rgb(40, 46, 62),
        (true, false) => Color::Rgb(112, 119, 134),
        (false, true) => palette.border,
        (false, false) => palette.raised,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border_fg))
        .style(Style::new().bg(pane_bg));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let view = app.session_view(id);
    if inner.is_empty() {
        return;
    }
    let mut x = inner.x;
    let session_tab_label = |view: crate::session_view::SessionViewId| -> String {
        let compact = match app.win.views.get(view).session {
            None => "—".to_owned(),
            Some(session) => app
                .ws
                .get(session)
                .map_or_else(|| format!("?{session}"), |record| record.tab_label()),
        };
        match inner.width {
            0..=1 => String::new(),
            2..=7 => compact.chars().take(1).collect(),
            8..=11 => compact,
            _ => format!(" {compact} "),
        }
    };
    let session_tabs = app.extra_session_tabs(id);
    let first_extra = match kind {
        Kind::SessionTab(i) => {
            let tabs = session_tabs;
            let position = tabs.iter().position(|&tab| tab == i).unwrap_or(0);
            let width = |slot: usize| -> usize {
                app.win
                    .tab_strip(id)
                    .into_iter()
                    .flat_map(|strip| strip.tabs().iter())
                    .find_map(|tab| match tab.kind() {
                        TabKind::Session(view) if tab.session_slot() == slot => {
                            Some(UnicodeWidthStr::width(session_tab_label(view).as_str()))
                        }
                        _ => None,
                    })
                    .unwrap_or(0)
            };
            // Keep the active extra tab visible by skipping leading extras that
            // do not fit beside it; the slot-0 Session tab and fixed controls
            // keep their old allowance.
            let available = usize::from(inner.width.saturating_sub(13));
            let mut total = 0usize;
            let mut first = position;
            for p in (0..=position).rev() {
                let w = width(tabs[p]);
                if total + w > available && p != position {
                    break;
                }
                total += w;
                first = p;
            }
            first
        }
        _ => 0,
    };
    enum Entry {
        Tab(crate::app::Tab),
        Plus,
    }
    let mut entries = Vec::new();
    let mut saw_primary = false;
    if let Some(strip) = app.win.tab_strip(id) {
        for &tab in strip.tabs() {
            entries.push(Entry::Tab(tab));
            if matches!(tab.kind(), TabKind::Session(_)) && tab.session_slot() == 0 {
                entries.push(Entry::Plus);
                saw_primary = true;
            }
        }
    }
    if !saw_primary {
        entries.insert(0, Entry::Plus);
    }
    let active_tab = app.effective_tab_id(id);
    let imported = app.pane_imported(id);
    let mut extra_position = 0usize;
    for entry in entries {
        match entry {
            Entry::Plus => {
                let label = "+";
                let w = UnicodeWidthStr::width(label) as u16;
                if x + w > inner.right() {
                    break;
                }
                let accent = if light_pane {
                    tint(palette.accent, Color::Rgb(0, 0, 0), 0.62)
                } else {
                    palette.accent
                };
                let style = Style::new().fg(accent).add_modifier(Modifier::BOLD);
                f.buffer_mut()
                    .set_stringn(x, inner.y, label, w as usize, style);
                let rect = Rect::new(x, inner.y, w, 1);
                hits.add_session_tabs.push((id, rect));
                x += w + 1;
            }
            Entry::Tab(tab) => {
                let tab_kind = tab.legacy_kind();
                let label = match tab.kind() {
                    TabKind::Session(view) => {
                        if tab.session_slot() > 0 {
                            let position = extra_position;
                            extra_position += 1;
                            if position < first_extra {
                                continue;
                            }
                        }
                        session_tab_label(view)
                    }
                    TabKind::Detail => " D ".to_owned(),
                    TabKind::Answer => " Feedback ".to_owned(),
                    TabKind::System => " Request ".to_owned(),
                    TabKind::Changes => {
                        let count = app.changes_count();
                        if count > 0 {
                            format!(" \u{f044} {count} ")
                        } else {
                            " Changes ".to_owned()
                        }
                    }
                    TabKind::Shell(shell) => match app.terminal_title(shell) {
                        Some(title) => format!(" {title} "),
                        None => continue,
                    },
                };
                let supported = !imported || !matches!(tab_kind, Kind::Answer | Kind::System);
                if label.is_empty() || !supported {
                    continue;
                }
                let active = Some(tab.id()) == active_tab;
                let w = UnicodeWidthStr::width(label.as_str()) as u16;
                if x + w > inner.right() {
                    break;
                }
                let style = if active {
                    Style::new()
                        .fg(Color::Rgb(20, 22, 30))
                        .bg(palette.border)
                        .add_modifier(Modifier::BOLD)
                } else if tab.kind() == TabKind::Changes && app.changes_count() > 0 {
                    Style::new().fg(CHANGES_ORANGE).add_modifier(Modifier::BOLD)
                } else if light_pane {
                    Style::new().fg(border_fg)
                } else if focused {
                    Style::new().fg(Color::Rgb(150, 158, 178))
                } else {
                    Style::new().fg(Color::Rgb(88, 92, 108))
                };
                f.buffer_mut()
                    .set_stringn(x, inner.y, &label, w as usize, style);
                let rect = Rect::new(x, inner.y, w, 1);
                hits.tabs.push((tab.id(), id, rect));
                let primary = matches!(tab.kind(), TabKind::Session(_)) && tab.session_slot() == 0;
                x += w + u16::from(!primary || inner.width >= 12);
            }
        }
    }
    if kind_is_wall {
        let Some(view) = view else {
            debug_assert!(false, "a Session tab was drawn without a Session view");
            return;
        };
        if app.win.views.get(view).session.is_some() {
            // Use the existing border when tabs occupy the toolbar.
            let free = inner.right().saturating_sub(x);
            let imported = app
                .view_record(view)
                .is_some_and(|record| record.snapshot().is_some());
            let needed = if imported { 11 } else { 5 };
            let y = if free >= needed { inner.y } else { area.y };
            let room = if y == inner.y { free } else { inner.width };
            let ink = if light_pane {
                palette.background
            } else {
                palette.accent
            };
            let size = app.win.views.get(view).size;
            let (w, h, _) = size.dims();
            let label = if room >= needed + 2 {
                format!("− {w}×{h} +")
            } else {
                format!("−{w}×{h}+")
            };
            let width = label.width() as u16;
            let start = inner.right() - width;
            f.buffer_mut()
                .set_stringn(start, y, label, width.into(), Style::new().fg(ink).bold());
            for (x, size) in [(start, size.smaller()), (inner.right() - 1, size.larger())] {
                if let Some(size) = size {
                    hits.size_buttons.push((id, Rect::new(x, y, 1, 1), size));
                } else {
                    f.buffer_mut()[(x, y)].set_fg(palette.muted);
                }
            }
            let controls_left = if y == inner.y { x } else { inner.x };
            let export_space = start.saturating_sub(controls_left).saturating_sub(1);
            let export_label = if export_space >= 7 {
                " Export"
            } else if export_space >= 4 {
                " Exp"
            } else {
                ""
            };
            let export_width = export_label.width() as u16;
            let export_rect = if !export_label.is_empty() && export_space >= export_width {
                let rect = Rect::new(start - 1 - export_width, y, export_width, 1);
                let style = if imported {
                    Style::new().fg(ink).bold()
                } else {
                    Style::new().fg(palette.muted)
                };
                f.buffer_mut().set_stringn(
                    rect.x,
                    rect.y,
                    export_label,
                    export_width.into(),
                    style,
                );
                hits.export_buttons.push((id, rect));
                Some(rect)
            } else {
                None
            };
            if imported {
                let mode_right = export_rect.map_or(start - 1, |rect| rect.x.saturating_sub(1));
                let mode_room = mode_right.saturating_sub(controls_left);
                let (right_edge, y, room) = if mode_room >= 3 {
                    (mode_right, y, mode_room)
                } else {
                    (inner.right(), area.bottom() - 1, inner.width)
                };
                let (left, right) = match room {
                    19.. => ("Execution", "Context"),
                    10.. => ("Exec", "Ctx"),
                    _ => ("E", "C"),
                };
                let width = (left.len() + right.len() + 3) as u16;
                let button = Rect::new(right_edge.saturating_sub(width), y, width, 1);
                let active = Style::new()
                    .fg(if light_pane {
                        palette.background
                    } else {
                        palette.accent
                    })
                    .bold()
                    .underlined();
                let inactive = Style::new().fg(if light_pane {
                    border_fg
                } else {
                    palette.border
                });
                let in_context = app.win.views.get(view).in_context;
                f.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(left, if in_context { inactive } else { active }),
                        Span::styled(" / ", inactive),
                        Span::styled(right, if in_context { active } else { inactive }),
                    ])),
                    button,
                );
                hits.mode_buttons.push((id, button));
            }
        }
    }
    let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    if focused {
        hits.panel = Some(body);
    }
    if body.height == 0 {
        return;
    }
    hits.bodies.push((id, kind, body));
    let content = match kind {
        Kind::Detail => Rect::new(body.x, body.y + 1, body.width, body.height - 1),
        Kind::System => Rect::new(body.x + 2, body.y, body.width - 2, 1),
        Kind::Shell(_) => Rect::new(body.x, body.y, body.width - 1, body.height),
        _ => body,
    };
    match kind {
        Kind::Wall | Kind::SessionTab(_) => {
            let Some(view) = view else {
                debug_assert!(false, "a Session tab was drawn without a Session view");
                return;
            };
            let mut wall_hits = HitRects::default();
            draw_wall_area(f, app, view, body, &mut wall_hits);
            hits.wall_bodies.push((id, wall_hits.wall));
            hits.blocks.extend(wall_hits.blocks);
            if focused || hits.wall.height == 0 {
                hits.wall = wall_hits.wall;
                hits.wall_scroll = wall_hits.wall_scroll;
                hits.wall_max_scroll = wall_hits.wall_max_scroll;
            }
        }
        crate::app::pane::Kind::Detail => draw_detail_tab(f, app, id, body, term_bg, hits),
        crate::app::pane::Kind::Answer => draw_answer(f, app, id, body, term_bg),
        crate::app::pane::Kind::System => draw_system(f, app, body, term_bg, focused),
        crate::app::pane::Kind::Changes => draw_changes(f, app, id, body, term_bg, hits),
        crate::app::pane::Kind::Shell(shell_id) => {
            let resize = focused
                || (app.kind() != kind
                    && !hits
                        .bodies
                        .iter()
                        .any(|&(pane, k, _)| pane != id && k == kind));
            if let Some(tab) = app.ws.shells.get_mut(&shell_id) {
                if let Some((track, thumb, max_scroll)) =
                    draw_pty_tab(f, tab, body, term_bg, focused, resize, palette)
                {
                    hits.shell_scrollbars.push((
                        shell_id,
                        Scrollbar {
                            pane: id,
                            track,
                            thumb,
                            max_scroll,
                        },
                    ));
                }
            } else if let Some(shell) = app.missing_shell(shell_id) {
                // A saved shell that will not start says so here instead of quietly running
                // something else.
                let rows = vec![
                    Line::from(Span::styled(
                        " shell unavailable ",
                        Style::new().fg(Color::Rgb(20, 22, 30)).bg(Color::Red),
                    )),
                    Line::from(Span::styled(
                        format!(" {}", shell.path.display()),
                        Style::new().fg(Color::Rgb(220, 223, 228)),
                    )),
                    Line::from(Span::styled(
                        format!(" {}", shell.error),
                        Style::new().fg(Color::Rgb(160, 166, 178)),
                    )),
                ];
                f.render_widget(Paragraph::new(rows).wrap(Wrap { trim: false }), body);
            }
        }
    }
    if !kind_is_wall
        && kind != Kind::Changes
        && !content.is_empty()
        && !matches!(kind, Kind::Shell(shell) if !app.ws.shells.contains_key(&shell))
    {
        let gutter = hits
            .detail_scrollbars
            .last()
            .filter(|bar| bar.pane == id)
            .map(|bar| bar.track);
        hits.text_areas.push(crate::selection::TextArea {
            pane: id,
            kind,
            rect: content,
            gutter,
        });
    }
}

fn draw_answer(f: &mut Frame, app: &mut App, pane: crate::bsp::PaneId, body: Rect, bg: Color) {
    app.answer_viewport(pane);
    let Some(event) = app.answer_event() else {
        f.render_widget(
            Paragraph::new("Waiting for a question.")
                .style(Style::new().fg(app.theme.palette().muted).bg(bg))
                .wrap(Wrap { trim: false }),
            body,
        );
        return;
    };
    let Some(question) = &event.question else {
        return;
    };
    let source = match question.source {
        crate::data::QuestionSource::Demo => "Demo question",
        crate::data::QuestionSource::User => "Your question",
    };
    let label_style = Style::new().fg(app.theme.palette().link);
    let mut lines = vec![
        Line::styled(source, label_style),
        Line::raw(trunc(&event.title, body.width as usize)),
        Line::default(),
    ];
    if event.status_at(app.answer_clock()) == Status::Running {
        lines.push(Line::raw("Waiting for a reply…"));
    } else {
        lines.push(Line::styled("Prototype answer", label_style));
        lines.extend(crate::answer::render(&question.answer));
    }
    let paragraph = Paragraph::new(lines)
        .style(Style::new().fg(Color::Rgb(224, 229, 242)).bg(bg))
        .wrap(Wrap { trim: false });
    let max_scroll = paragraph
        .line_count(body.width)
        .saturating_sub(body.height as usize);
    let scroll = app.answer_viewport(pane).fit(body.height, max_scroll);
    f.render_widget(paragraph.scroll((scroll, 0)), body);
}

fn draw_system(f: &mut Frame, app: &App, body: Rect, bg: Color, focused: bool) {
    let buf = f.buffer_mut();
    let input_style = Style::new().fg(Color::Rgb(224, 229, 242)).bg(bg);
    let prompt_style = Style::new().fg(app.theme.palette().link).bg(bg);
    let x = body.x + 2;
    let width = body.width.saturating_sub(2) as usize;
    if width == 0 {
        return;
    }
    buf.set_stringn(body.x, body.y, "› ", 2, prompt_style);
    let caret = app.prompt.cursor;
    let mut used = 0;
    let start = app.prompt.text[..caret]
        .iter()
        .rev()
        .take_while(|&&c| {
            used += c.width().unwrap_or(0);
            used < width
        })
        .count();
    let start = caret - start;
    let visible: String = app.prompt.text[start..].iter().collect();
    let placeholder = visible.is_empty();
    let text = if placeholder {
        "Type a question"
    } else {
        visible.as_str()
    };
    let style = if placeholder {
        Style::new().fg(app.theme.palette().muted).bg(bg)
    } else {
        input_style
    };
    buf.set_stringn(x, body.y, text, width, style);
    if focused {
        let col = app.prompt.text[start..caret]
            .iter()
            .map(|c| c.width().unwrap_or(0))
            .sum::<usize>() as u16;
        if let Some(cell) = buf.cell_mut((x + col, body.y)) {
            cell.modifier.insert(Modifier::REVERSED);
        }
    }
    if body.height > 1 {
        buf.set_stringn(
            body.x,
            body.y + 1,
            format!(
                "{} to send",
                app.shortcuts.hint(KeyCode::Enter, KeyModifiers::NONE)
            ),
            body.width as usize,
            Style::new().fg(app.theme.palette().muted),
        );
    }
}

/// The `D` tab shows its bound event and scrollable context.
fn draw_detail_tab(
    f: &mut Frame,
    app: &mut App,
    pane: crate::bsp::PaneId,
    body: Rect,
    bg: Color,
    hits: &mut HitRects,
) {
    let in_context = app.detail_in_context();
    let pinned = app.prepare_detail(pane).pinned.is_some();
    let event_index = app.detail_event_index(pane);
    let detail_session = app.detail_session(pane);
    let (has_snapshot, has_playback, has_live) = detail_session
        .and_then(|session| app.ws.get(session))
        .map_or((false, false, false), |record| {
            (
                record.snapshot().is_some(),
                record.playback().is_some(),
                record.live().is_some(),
            )
        });
    let detail_live = app.detail_view(pane).is_some_and(|view| view.live);
    let palette = app.theme.palette();
    let placeholder_style = key_style(&palette).fg(Color::Rgb(151, 158, 176));
    let pin_label = "";
    let pin_width = (pin_label.width() as u16).min(body.width);
    let button = Rect::new(body.right() - pin_width, body.y, pin_width, 1);
    let pin_style = if pinned {
        key_style(&palette)
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD)
    } else if event_index.is_some() {
        key_style(&palette)
    } else {
        placeholder_style
    };
    if pinned || event_index.is_some() {
        hits.detail_pin_buttons.push((pane, button));
    }
    let mut actions_end = button.x;
    if has_snapshot && body.width >= pin_width + 5 {
        let width = if body.width >= 34 { 6 } else { 4 };
        let live = Rect::new(button.x - width - 1, body.y, width, 1);
        let style = if detail_live {
            key_style(&palette).fg(palette.accent).bold().reversed()
        } else if has_playback || has_live {
            key_style(&palette)
        } else {
            placeholder_style
        };
        if has_playback || has_live {
            hits.live_buttons.push((pane, live));
        }
        f.render_widget(Paragraph::new("Live").centered().style(style), live);
        actions_end = live.x;
    }
    let copy_available = app.detail_copy_available(pane);
    let copy_style = if copy_available {
        key_style(&palette)
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        placeholder_style
    };
    let copy_label = " Copy";
    let copy_width = copy_label.width() as u16;
    let copy_x =
        body.x + (" Edit ".width() + 1 + " Clean ".width() + 1 + " Restore ".width() + 1) as u16;
    let copy_rect = Rect::new(copy_x, body.y, copy_width, 1);
    if copy_x.saturating_add(copy_width) <= actions_end {
        hits.detail_copy_buttons.push((pane, copy_rect));
    }
    let actions = Line::from(vec![
        Span::styled(" Edit ", placeholder_style),
        Span::raw(" "),
        Span::styled(" Clean ", placeholder_style),
        Span::raw(" "),
        Span::styled(" Restore ", placeholder_style),
        Span::raw(" "),
        Span::styled(copy_label, copy_style),
    ]);
    f.render_widget(
        Paragraph::new(actions),
        Rect::new(body.x, body.y, actions_end.saturating_sub(body.x), 1),
    );
    f.render_widget(Paragraph::new(Span::styled(pin_label, pin_style)), button);
    if body.height == 1 {
        app.detail_view_mut(pane).viewport.fit(0, 0);
        return;
    }
    let body = Rect::new(body.x, body.y + 1, body.width, body.height - 1);
    let Some(index) = event_index else {
        if let Some(live) = detail_session
            .and_then(|session| app.ws.get(session))
            .and_then(|record| record.live())
        {
            f.render_widget(
                Paragraph::new(live.status.as_str()).style(placeholder_style),
                body,
            );
            return;
        }
        if has_playback && (pinned || detail_live) {
            let wait = if pinned {
                "Waiting for pinned item"
            } else {
                "Waiting for activity"
            };
            f.render_widget(Paragraph::new(wait).style(placeholder_style), body);
            return;
        }
        if pinned {
            let removed = app
                .detail_view(pane)
                .and_then(|view| view.pinned.as_ref())
                .is_some_and(|target| app.ws.get(target.session).is_none());
            let message = if removed {
                "Session unavailable · pinned item unavailable"
            } else {
                "Pinned input unavailable in this snapshot"
            };
            f.render_widget(Paragraph::new(message), body);
            return;
        }
        f.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    " no event selected",
                    Style::new().fg(Color::Rgb(190, 196, 214)),
                )),
                Line::from(Span::styled(
                    " click a block in the Session",
                    Style::new().fg(app.theme.palette().muted),
                )),
            ])
            .style(Style::new().bg(bg)),
            body,
        );
        return;
    };
    let input = app.detail_input(pane);
    let detail_record = detail_session.and_then(|session| app.ws.get(session));
    let imported = detail_record.and_then(|record| {
        let s = record.snapshot()?;
        let view = match input {
            Some(i) => s.semantic_input(i.model, i.item),
            None => s.semantic_activity(record.projection().wall_ids.get(index)?)?,
        };
        Some((s, view))
    });
    let demo_clock = detail_record.map_or(0, |record| record.demo_clock());
    let demo_io = detail_record
        .and_then(|record| record.events().get(index))
        .map_or("", |event| event.io.label());
    let (id, title, st, tokens, timing, file) = if let Some((_, view)) = &imported {
        use crate::execution;
        (
            index as u64 + 1,
            execution::title(view),
            Status::from(view.status),
            None,
            execution::timing(view, in_context),
            execution::target(&view.content),
        )
    } else {
        let ev = detail_record
            .and_then(|record| record.events().get(index))
            .expect("a resolved demo detail names a live event");
        (
            ev.id,
            ev.title.clone(),
            ev.status_at(demo_clock),
            Some(ev.tokens),
            format!(
                "{:.1}s / {:.1}s  ",
                (demo_clock.saturating_sub(ev.start_ms).min(ev.dur_ms)) as f64 / 1000.0,
                ev.dur_ms as f64 / 1000.0
            ),
            ev.file.clone(),
        )
    };
    let buf = f.buffer_mut();
    let mut x = body.x;
    let y = body.y;

    // Row 1: identity, status, direction, spend, elapsed.
    let spend = tokens.map_or_else(String::new, |n| {
        format!(
            "tokens {}{}  ",
            short_tokens(n),
            if n > crate::data::EXPENSIVE_TOKENS {
                " (!)"
            } else {
                ""
            }
        )
    });
    let state = if let Some(i) = input {
        format!("{:?}  ", i.item.evidence)
    } else if let Some((_, view)) = &imported {
        use crate::session::semantic::Content;
        let label = match (&view.content, st) {
            (Content::Message(_), Status::Unknown) => "recorded",
            (Content::Model(m), Status::Unknown) if m.response_recorded => "Response recorded",
            (Content::Tool(t), Status::Unknown) if !t.results.is_empty() => "Result recorded",
            _ => st_label(st),
        };
        format!("{label}  ")
    } else {
        format!("{} {}  ", st_label(st), demo_io)
    };
    let number = input.map_or_else(
        || format!("#{id} "),
        |i| format!("R{:02}·{} ", i.number, i.index + 1),
    );
    // In split panes, keep the complete timing together below the fixed rows.
    let mut body_timing = None;
    let mut timing = timing;
    let title = if imported.is_some() {
        let available = (body.width as usize).saturating_sub(number.width() + state.width() + 2);
        if !timing.is_empty() && title.width() + timing.width() > available {
            body_timing = Some(std::mem::take(&mut timing));
        }
        let room = if timing.is_empty() {
            available + 2 // The two spaces after the status need no room at the right edge.
        } else {
            available.saturating_sub(timing.width())
        };
        shorten(&title, room.max(10))
    } else {
        title
    };
    let head = [
        (number, Style::new().fg(status_color(st)).bold()),
        (
            format!("{title}  "),
            Style::new().fg(Color::Rgb(235, 238, 246)),
        ),
        (state, Style::new().fg(status_color(st))),
        (
            spend,
            if tokens.is_some_and(|n| n > crate::data::EXPENSIVE_TOKENS) {
                Style::new().fg(Color::Rgb(255, 232, 120)).bold()
            } else {
                Style::new().fg(Color::Rgb(205, 210, 220))
            },
        ),
        (timing, Style::new().fg(palette.muted)),
    ];
    for (text, style) in head {
        if x >= body.right() {
            break;
        }
        let room = body.right().saturating_sub(x) as usize;
        x = buf.set_stringn(x, y, &text, room, style.bg(bg)).0;
    }

    // Row 2: the file link, drawn by hand so it can carry an OSC 8 hyperlink after the frame.
    let expanded = app
        .detail_view(pane)
        .is_some_and(|view| view.viewport.metadata);
    if body.height >= 3 {
        let y2 = y + 1;
        let mut right = body.right();
        if imported.is_some() {
            let key = app.shortcuts.hint(KeyCode::Enter, KeyModifiers::NONE);
            let toggle = format!("{} Metadata [{}]", if expanded { "▾" } else { "▸" }, key);
            let width = (toggle.width() as u16).min(body.width);
            right -= width;
            let rect = Rect::new(right, y2, width, 1);
            hits.metadata_buttons.push((pane, rect));
            buf.set_stringn(
                right,
                y2,
                toggle,
                width as usize,
                Style::new().fg(palette.accent).bg(bg),
            );
            if file.is_none() && right - body.x >= 26 {
                buf.set_string(
                    body.x,
                    y2,
                    "j/k scroll · Home/End",
                    Style::new().fg(palette.muted).bg(bg),
                );
            }
        }
        if imported.is_none() || file.is_some() && right - body.x >= 16 {
            x = buf
                .set_stringn(
                    body.x,
                    y2,
                    "file ",
                    body.width as usize,
                    Style::new().fg(app.theme.palette().muted).bg(bg),
                )
                .0;
            if let Some(path) = &file {
                let room = right.saturating_sub(x + 2) as usize;
                if room >= 8 {
                    let full = path.display().to_string();
                    let text = shorten(&full, room.min(56));
                    if text != "…" {
                        let text_w = UnicodeWidthStr::width(text.as_str()) as u16;
                        buf.set_stringn(
                            x + 1,
                            y2,
                            "↗",
                            1,
                            Style::new().fg(app.theme.palette().link).bg(bg),
                        );
                        buf.set_stringn(
                            x + 2,
                            y2,
                            &text,
                            room,
                            Style::new()
                                .fg(app.theme.palette().link)
                                .bg(bg)
                                .add_modifier(Modifier::UNDERLINED),
                        );
                        hits.file_links.push(crate::app::FileLink {
                            rect: Rect::new(x + 2, y2, text_w, 1),
                            url: file_url(&full),
                            imported_pane: imported.as_ref().map(|_| pane),
                            text,
                        });
                    }
                } else {
                    buf.set_stringn(
                        x,
                        y2,
                        "…",
                        1,
                        Style::new().fg(app.theme.palette().link).bg(bg),
                    );
                }
            } else {
                buf.set_stringn(
                    x,
                    y2,
                    "(none)",
                    body.width.saturating_sub(x - body.x) as usize,
                    Style::new().fg(app.theme.palette().muted).bg(bg),
                );
            }
        }
    }
    // Keep identity and actions visible as long content scrolls.
    let fixed = if imported.is_some() && body.height < 3 {
        body.height.saturating_sub(1)
    } else {
        2
    };
    let out = Rect::new(
        body.x,
        body.y + fixed,
        body.width,
        body.height.saturating_sub(fixed),
    );
    if out.height == 0 {
        app.detail_view_mut(pane).viewport.fit(0, 0);
        return;
    }
    if let Some((s, view)) = imported {
        let mut pending = false;
        let mut progress_row = 0;
        let playback_for_detail = detail_record.and_then(|record| record.playback());
        let mut lines = if let Some(i) = input {
            crate::execution::input_detail(s, i, &view, &palette, expanded, playback_for_detail)
        } else if expanded {
            crate::execution::metadata(s, s.resolve(view.id).unwrap())
        } else {
            let (mut lines, unfinished) = crate::execution::playback_detail(
                s,
                &view,
                &palette,
                playback_for_detail,
                app.win.reveal_rate,
            );
            pending = unfinished;
            if in_context {
                if let Some(round) = s.resolve(view.id).and_then(|a| a.round.as_ref()) {
                    let n = detail_record
                        .and_then(|record| record.projection().wall_groups.get(index))
                        .copied()
                        .unwrap_or(0)
                        + 1;
                    let summary =
                        std::iter::once(format!("Round {n:02} · {} inputs", round.inputs.len()))
                            .chain(
                                round
                                    .gaps
                                    .iter()
                                    .map(|g| format!("Coverage · {}", crate::execution::clean(g))),
                            )
                            .map(|t| Line::styled(t, Style::new().fg(palette.muted)));
                    lines.splice(0..0, summary);
                }
            }
            if let Some(metrics) = body_timing {
                lines.insert(0, Line::styled(metrics, Style::new().fg(palette.muted)));
            }
            if !in_context {
                let color = app
                    .session_colors
                    .thresholds
                    .color(crate::execution::heat_duration(&view));
                let rows = crate::execution::execution_timing(&view);
                progress_row = rows.len();
                let timing = rows.into_iter().enumerate().map(|(i, line)| {
                    Line::styled(
                        line,
                        Style::new().fg(if i == 0 { color } else { palette.muted }),
                    )
                });
                lines.splice(0..0, timing);
            }
            lines
        };
        let wall_count = detail_record.map_or(0, |record| record.projection().wall_ids.len());
        let progress = if let Some(live) = detail_record.and_then(|record| record.live()) {
            vec![format!(
                "Observed · {}/{} · {}s elapsed",
                index + 1,
                wall_count,
                live.seconds
            )]
        } else {
            crate::execution::session_progress(
                playback_for_detail,
                s.resolve(view.id).unwrap(),
                index + 1,
                wall_count,
                out.width.saturating_sub(1),
            )
        };
        lines.splice(
            progress_row..progress_row,
            progress
                .into_iter()
                .map(|line| Line::styled(line, Style::new().fg(palette.muted))),
        );
        if pending {
            if let Some(deadline) = playback_for_detail.and_then(|player| player.frame_deadline()) {
                app.playback_frame = Some(
                    app.playback_frame
                        .map_or(deadline, |current| current.min(deadline)),
                );
            }
        }
        draw_detail_text(
            f,
            (&mut app.detail_view_mut(pane).viewport, palette),
            pane,
            out,
            bg,
            hits,
            lines,
        );
        return;
    }
    let lines: Vec<Line> = {
        let ev = detail_record
            .and_then(|record| record.events().get(index))
            .expect("a resolved demo detail names a live event");
        let mut lines: Vec<Line> = Vec::with_capacity(ev.output.len() + 1);
        lines.push(Line::from(Span::styled(
            format!(
                "Model context · {} lines · j/k scroll · Home/End",
                ev.output.len()
            ),
            Style::new().fg(app.theme.palette().muted).bg(bg),
        )));
        for l in &ev.output {
            lines.push(Line::from(Span::styled(
                l.clone(),
                Style::new().fg(Color::Rgb(198, 204, 218)).bg(bg),
            )));
        }
        lines
    };
    draw_detail_text(
        f,
        (&mut app.detail_view_mut(pane).viewport, palette),
        pane,
        out,
        bg,
        hits,
        lines,
    );
}

fn draw_detail_text(
    f: &mut Frame,
    (viewport_state, palette): (&mut crate::app::TextViewport, Palette),
    pane: crate::bsp::PaneId,
    mut out: Rect,
    bg: Color,
    hits: &mut HitRects,
    lines: Vec<Line>,
) {
    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .style(Style::new().bg(bg));
    let viewport = usize::from(out.height);
    let mut content_height = p.line_count(out.width);
    let show_bar = content_height > viewport && out.width > 1;
    if show_bar {
        out.width -= 1;
        content_height = p.line_count(out.width);
    }
    let max_scroll = content_height.saturating_sub(viewport);
    let scroll = viewport_state.fit(out.height, max_scroll);
    if show_bar && max_scroll > 0 {
        let track = Rect::new(out.right(), out.y, 1, out.height);
        let max_scroll = max_scroll.min(usize::from(u16::MAX)) as u16;
        let thumb = draw_scrollbar(f, track, max_scroll, scroll, palette, bg);
        hits.detail_scrollbars.push(Scrollbar {
            pane,
            track,
            thumb,
            max_scroll,
        });
    }
    f.render_widget(p.scroll((scroll, 0)), out);
}

fn draw_keys(f: &mut Frame, app: &App, area: Rect) {
    use crate::app::pane::Kind;
    use KeyCode::*;

    let ctrl = KeyModifiers::CONTROL;
    let alt = KeyModifiers::ALT;
    let none = KeyModifiers::NONE;
    let hint = |code, modifiers| app.shortcuts.hint(code, modifiers);
    let mut hints = vec![(hint(F(12), none), "Settings")];
    let kind = app.kind_in(app.win.layout.focus());
    if !matches!(kind, Kind::Shell(_)) {
        hints.push((hint(Char('c'), ctrl), "Quit"));
        if app.changes.diff.is_some() {
            hints.push((hint(Esc, none), "Close diff"));
            hints.push((
                format!("{}/{}", hint(Char('j'), none), hint(Char('k'), none)),
                "Scroll",
            ));
            hints.push((hint(Char('v'), none), "Single/side view"));
            hints.push((hint(Char('e'), none), "Edit file"));
        } else if !matches!(kind, Kind::Wall | Kind::SessionTab(_)) {
            hints.push((hint(Esc, none), "Return to Session"));
        }
    }
    if app.can_close_focused_tab() {
        hints.push((hint(Char('w'), alt), "Close tab"));
    }
    match kind {
        Kind::Shell(_) => {}
        Kind::System => hints.push((hint(Enter, none), "Send")),
        Kind::Answer => hints.push((
            format!("{}/{}", hint(PageUp, none), hint(PageDown, none)),
            "Scroll",
        )),
        Kind::Detail => {
            let pinned = app
                .detail_view(app.win.layout.focus())
                .is_some_and(|view| view.pinned.is_some());
            hints.push((hint(Char('p'), none), if pinned { "Unpin" } else { "Pin" }));
        }
        Kind::Wall | Kind::SessionTab(_) => {
            hints.push((hint(Enter, none), "Details"));
        }
        Kind::Changes => {
            hints.push((hint(Enter, none), "Open file"));
            hints.push(("Space".to_owned(), "Open file"));
            hints.push((
                hint(Char('g'), none),
                if app.changes.tree_mode {
                    "Grid view"
                } else {
                    "Tree view"
                },
            ));
            hints.push((
                format!("{}/{}", hint(Char('+'), none), hint(Char('-'), none)),
                "Grid size",
            ));
            hints.push((hint(Char('r'), none), "Refresh"));
        }
    }

    hints.extend([
        (hint(Char('r'), ctrl), "New shell"),
        (hint(Char('g'), ctrl), "Session"),
        (hint(Char('g'), alt), "Changes"),
        (hint(Char('l'), alt), "Vertical split"),
        (hint(Char('j'), alt), "Horizontal split"),
    ]);

    let mut spans = Vec::new();
    let mut remaining = usize::from(area.width);
    for (binding, action) in hints {
        let width = binding.width() + action.width() + 4;
        if width > remaining {
            break;
        }
        remaining -= width;
        spans.push(Span::styled(
            format!(" {binding} "),
            key_style(&app.theme.palette()),
        ));
        spans.push(Span::raw(format!(" {action} ")));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn key_style(palette: &Palette) -> Style {
    Style::new()
        .fg(Color::Rgb(220, 220, 235))
        .bg(palette.raised)
}

fn timeline_clock(at: std::time::Duration, approximate: bool) -> String {
    let seconds = at.as_secs();
    format!(
        "{}{:02}:{:02}:{:02}:{:03}",
        if approximate { "≈" } else { "" },
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        at.subsec_millis()
    )
}

fn timeline_toggle(f: &mut Frame, app: &App, area: Rect, hits: &mut HitRects) -> Rect {
    let rect = Rect::new(area.right() - 3, area.y, 3, 1);
    let arrow = if app.show_timeline { " ▼ " } else { " ▲ " };
    f.render_widget(
        Paragraph::new(arrow).style(key_style(&app.theme.palette())),
        rect,
    );
    hits.timeline_toggle = Some(rect);
    rect
}

fn draw_timeline(f: &mut Frame, app: &App, area: Rect, hits: &mut HitRects) {
    use crate::PlaybackAction::*;
    let player = app.playback().unwrap();
    let speed = player.speed();
    let playing = player.playing();
    let icons = ["", "", "", ""];
    let ascii = app.win.ascii_playback || icons.iter().any(|s| s.width() != 1);
    let icons = if ascii { ["<", ">", "||", "+"] } else { icons };
    let label = if speed == 0.25 {
        "0.25".into()
    } else {
        format!("{speed:.1}")
    };
    let (icon, number, gap) = match area.width {
        100.. => (3, 6, 1),
        70.. => (2, 5, 0),
        _ => (1, 4, 0),
    };
    let middle = if ascii { icon.max(2) } else { icon };
    let width = icon * 2 + middle + number + 4 * gap;
    let palette = app.theme.palette();
    let arrow = timeline_toggle(f, app, area, hits);
    let (total, adjusted) = player.total().unwrap();
    let now = app.timeline_preview().unwrap_or_else(|| player.elapsed());
    let current = timeline_clock(now, player.approximate(now));
    let end = timeline_clock(total, adjusted);
    // Reserve both approximation marks even when the first gap is still ahead.
    // Keep the track and buttons stationary as the clock changes.
    let clock_space = area.width - width - arrow.width - 2;
    let digits = end.width() as u16;
    let (clock, room) = if clock_space >= 2 * digits + 13 {
        (format!("{current} / {end}"), 2 * digits + 3)
    } else {
        (current, digits.min(clock_space - 3))
    };
    let track = Rect::new(area.x, area.y, (area.width / 2).min(clock_space - room), 1);
    hits.timeline_track = Some(track);
    let span = track.width - 1;
    let head = if total.is_zero() {
        span
    } else {
        ((now.as_nanos() * u128::from(span) + total.as_nanos() / 2) / total.as_nanos()) as u16
    };
    let line = Line::from(vec![
        Span::styled("━".repeat(head.into()), Style::new().fg(palette.accent)),
        Span::styled("●", Style::new().fg(Color::Red)),
        Span::styled(
            "─".repeat((span - head).into()),
            Style::new().fg(palette.muted),
        ),
    ]);
    f.render_widget(line, track);
    let mut x = track.right() + 1;
    for (action, text, size, enabled) in [
        (Slower, icons[0], icon, speed > 0.25),
        (Toggle, icons[if playing { 2 } else { 1 }], middle, true),
        (Faster, icons[3], icon, speed < 32.),
        (Reset, label.as_str(), number, true),
    ] {
        let rect = Rect::new(x, area.y, size, 1);
        let mut style = key_style(&palette);
        if enabled {
            hits.playback_buttons.push((action, rect));
            if action == Toggle && playing {
                style = style.fg(palette.accent);
            }
        } else {
            style = style.fg(palette.muted).dim();
        }
        f.render_widget(Paragraph::new(text).centered().style(style), rect);
        x = rect.right() + gap;
    }
    f.render_widget(
        Paragraph::new(clock).centered(),
        Rect::new(x, area.y, arrow.x - x, 1),
    );
}

fn draw_repository_bar(f: &mut Frame, app: &App, area: Rect) {
    let Some(repository) = app.inspected_repository() else {
        return;
    };
    // Codex records only session-start Git facts; gev records repository
    // metadata that is explicitly updated during the session.
    let session_start = app
        .inspected_record()
        .is_some_and(|record| record.harness().eq_ignore_ascii_case("codex"));
    let palette = app.theme.palette();
    let text = repository_bar_text(&repository, usize::from(area.width), session_start);
    f.render_widget(
        Paragraph::new(text).style(Style::new().fg(palette.muted)),
        area,
    );
}

/// Compact recorded repository row. gev shows `name · branch · short-head ·
/// status`; Codex shows only the branch and commit it recorded, labelled `at
/// session start` because those values are never refreshed. The values are the
/// recorded snapshot only and never imply the repository's current on-disk
/// state; narrow widths truncate the presentation only.
fn repository_bar_text(
    repository: &crate::session::Repository,
    width: usize,
    session_start: bool,
) -> String {
    if width == 0 {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(name) = &repository.name {
        parts.push(name.clone());
    }
    if !session_start || repository.branch.is_some() || repository.detached {
        parts.push(repository.branch_label().to_owned());
    }
    match repository.short_head() {
        Some(head) => parts.push(head),
        None if !session_start => parts.push("no commit".to_owned()),
        None => {}
    }
    if session_start {
        parts.push("at session start".to_owned());
    } else {
        parts.push(repository.file_status.state.label().to_owned());
    }
    trunc(&parts.join(" · "), width)
}

fn draw_bottom_bar(f: &mut Frame, app: &App, area: Rect, hits: &mut HitRects) {
    use crate::app::BottomField;
    let palette = app.theme.palette();
    if let Some(feedback) = &app.feedback {
        let color = if feedback.contains("unavailable") || feedback.starts_with("Cannot") {
            Color::LightRed
        } else {
            palette.accent
        };
        f.render_widget(
            Paragraph::new(trunc(feedback, usize::from(area.width))).style(Style::new().fg(color)),
            area,
        );
        return;
    }
    let glyphs = match app.glyphs {
        Glyphs::Text => " text ",
        Glyphs::Emoji => " emoji ",
    };
    f.render_widget(
        Paragraph::new(glyphs).style(Style::new().fg(palette.muted)),
        area,
    );
    let mut x = area.x + glyphs.len() as u16;
    let mut area = area;
    if app.playback().is_some() && !app.show_timeline {
        area.width -= timeline_toggle(f, app, area, hits).width;
    }
    if let Some(message) = app.ws.discovery_error() {
        f.render_widget(Paragraph::new(message), area);
        return;
    }
    let focused_view = app.inspected_view();
    let focused_record = app.inspected_record();
    let position = if let Some(record) = focused_record {
        if let Some(live) = record.live() {
            let harness = record.harness();
            Some(format!(
                "{harness} · {} · {} observed · {}s elapsed",
                live.status,
                record.projection().wall_ids.len(),
                live.seconds
            ))
        } else {
            record.snapshot().map(|_| match focused_view {
                Some(id) => {
                    let view = app.win.views.get(id);
                    format!("{}/{}", view.sel.map_or(0, |i| i + 1), app.slots(view))
                }
                None => "0/0".to_owned(),
            })
        }
    } else {
        None
    };
    let available = area
        .right()
        .saturating_sub(x)
        .saturating_sub(position.as_ref().map_or(0, |p| p.len() as u16));
    for (field, label, short, tiny) in [
        (BottomField::Provider, "Provider", "Prv", "P"),
        (BottomField::Model, "Model", "Mdl", "M"),
        (BottomField::Profile, "Profile", "Prf", "Pf"),
    ] {
        let text = if let Some(status) = &position {
            let text = match available {
                44.. => format!("{label}: -- ▾"),
                32.. => format!("{label} ▾"),
                22.. => format!("{short} ▾"),
                _ => format!("{tiny}▾"),
            };
            if x.saturating_add(text.width() as u16)
                >= area.right().saturating_sub(status.len() as u16)
            {
                break;
            }
            text
        } else {
            let value = field.options()[app.bottom_values[field as usize]];
            if available >= 54 {
                format!(" {label}: {value} ▾ ")
            } else if area.width >= 60 {
                format!("{label}:{value}▾")
            } else if available < 27 {
                format!("{value}▾")
            } else {
                format!(" {value} ▾ ")
            }
        };
        let rect = Rect::new(
            x,
            area.y,
            (text.width() as u16).min(area.right().saturating_sub(x)),
            1,
        );
        f.render_widget(Paragraph::new(text).style(key_style(&palette)), rect);
        hits.bottom_buttons.push((field, rect));
        x = rect.right() + 1;
    }
    if let (Some(record), Some(position)) = (focused_record, position.clone()) {
        if let Some(s) = record.snapshot() {
            let adapter = s.source.split_once(':').map_or("session", |(name, _)| name);
            let count = s.diagnostics.len();
            let free = area.right().saturating_sub(x);
            // A Codex recording carries no title metadata of its own; the
            // conversation title comes from the Codex title index and stays
            // distinct from recorded metadata in the session model.
            let title = if s.metadata.title.is_available() {
                s.metadata.title.clone()
            } else {
                app.ws.index_title(record)
            };
            let meta = match native_id_label(s) {
                Some(id) => format!("{id} · {}", display_title(&title)),
                None => display_title(&title).to_owned(),
            };
            // The status text reports the Session wall the focused pane is showing.
            let in_context = app
                .focused_session_view()
                .is_some_and(|id| app.win.views.get(id).in_context);
            let mode = if in_context { "Context" } else { "Execution" };
            if let Some(live) = record.live() {
                let harness = record.harness();
                let labels = [
                    fit_status(&format!("{position} · "), &meta, "", free),
                    fit_status(&format!("{harness} · {} · ", live.status), &meta, "", free),
                    fit_status(&format!("{} · ", live.status), &meta, "", free),
                ];
                let label = labels.iter().flatten().next().cloned().unwrap_or_else(|| {
                    if position.width() <= usize::from(free) {
                        position.clone()
                    } else {
                        live.status.clone()
                    }
                });
                f.render_widget(
                    Paragraph::new(label.as_str())
                        .right_aligned()
                        .style(Style::new().fg(palette.accent)),
                    Rect::new(x, area.y, free, 1),
                );
                return;
            }
            let labels = [
                fit_status(
                    &format!("{adapter} · "),
                    &meta,
                    &format!(" · {mode} · {position} · read only · {count} diagnostics"),
                    free,
                ),
                fit_status(
                    &format!("{adapter} · "),
                    &meta,
                    &format!(" · {position} · {count} diag"),
                    free,
                ),
                fit_status(
                    &format!("{adapter} · "),
                    &meta,
                    &format!(" {position}"),
                    free,
                ),
                fit_status("", &meta, &format!(" · {position}"), free),
            ];
            let label = labels.iter().flatten().next().cloned().or_else(|| {
                [format!("{adapter} {position}"), position]
                    .into_iter()
                    .find(|label| label.width() <= usize::from(free))
            });
            if let Some(label) = label {
                f.render_widget(
                    Paragraph::new(label.as_str())
                        .right_aligned()
                        .style(Style::new().fg(palette.muted)),
                    Rect::new(x, area.y, free, 1),
                );
            }
        }
    }
    if let Some((field, selected)) = app.bottom_menu {
        let Some((_, anchor)) = hits
            .bottom_buttons
            .iter()
            .find(|(button, _)| *button == field)
        else {
            return;
        };
        let options = app.bottom_options(field);
        let width = 12;
        let height = options.len() as u16 + 2;
        let popup = Rect::new(
            anchor.x.min(area.right().saturating_sub(width)),
            area.y.saturating_sub(height),
            width,
            height,
        );
        let rows: Vec<Line> = options
            .iter()
            .enumerate()
            .map(|(i, option)| {
                Line::styled(
                    format!(" {option}"),
                    if i == selected {
                        key_style(&palette)
                    } else {
                        Style::new().fg(Color::White)
                    },
                )
            })
            .collect();
        f.render_widget(Clear, popup);
        f.render_widget(
            Paragraph::new(rows)
                .block(Block::bordered())
                .style(Style::new().bg(palette.surface)),
            popup,
        );
        hits.bottom_popup = Some(popup);
    }
}

fn display_title(title: &crate::session::SessionTitle) -> &str {
    title.text().unwrap_or("Untitled")
}

/// Fit a status label into `free` columns, truncating only its metadata
/// segment. Returns `None` when the fixed parts leave no useful room.
fn fit_status(prefix: &str, meta: &str, suffix: &str, free: u16) -> Option<String> {
    let base = prefix.width() + suffix.width();
    let free = usize::from(free);
    if base >= free {
        return None;
    }
    let budget = free - base;
    if budget < 4 {
        return None;
    }
    let shown = if meta.width() <= budget {
        meta.to_owned()
    } else {
        trunc(meta, budget)
    };
    Some(format!("{prefix}{shown}{suffix}"))
}

fn native_id_label(snapshot: &crate::session::Session) -> Option<String> {
    snapshot.native_id().map(crate::session::short_session_id)
}

fn trunc(s: &str, max: usize) -> String {
    if UnicodeWidthStr::width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

// ---- Changes tab: modified-file tiles and the side-by-side diff window ----

const CHANGES_ORANGE: Color = Color::Rgb(255, 149, 0);
/// Newly created files, in grid and tree alike; modified stays orange.
const CHANGES_GREEN: Color = Color::Rgb(126, 211, 141);
const FILE_GLYPH: &str = "\u{f044}";

fn centered(f: &mut Frame, area: Rect, line: Line, style: Style) {
    if area.is_empty() {
        return;
    }
    f.render_widget(
        Paragraph::new(line)
            .alignment(ratatui::layout::Alignment::Center)
            .style(style),
        area,
    );
}

fn fmt_size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

fn fmt_ago(modified: std::time::SystemTime) -> String {
    let secs = modified.elapsed().map_or(0, |age| age.as_secs());
    match secs {
        0..=4 => "just now".to_owned(),
        5..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn code_word(code: char) -> &'static str {
    match code {
        ' ' => "clean",
        'M' => "modified",
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'U' => "conflict",
        '?' => "untracked",
        _ => "changed",
    }
}

fn draw_changes(
    f: &mut Frame,
    app: &mut App,
    pane: crate::bsp::PaneId,
    body: Rect,
    bg: Color,
    hits: &mut HitRects,
) {
    let palette = app.theme.palette();
    if body.is_empty() {
        return;
    }
    let snapshot = &app.changes.snapshot;
    let count = snapshot.files.len() + snapshot.truncated;
    let branch = snapshot.branch.as_deref().unwrap_or("");
    let header = format!(
        " {FILE_GLYPH} Changes  ·  {count} modified  ·  {branch}  ·  {}",
        snapshot.root.display()
    );
    // Header controls at the right end: [⇄ tree] switch, plus grid size
    // [−] ●●○○ [+] while the tile grid is showing.
    let level = app.changes.grid_level.min(3);
    let tree_mode = app.changes.tree_mode;
    let controls_w = if tree_mode { 9u16 } else { 27u16 };
    let header_w = body.width.saturating_sub(controls_w + 1);
    f.buffer_mut().set_stringn(
        body.x,
        body.y,
        trunc(&header, usize::from(header_w)),
        usize::from(header_w),
        Style::new().fg(CHANGES_ORANGE).bg(bg).bold(),
    );
    if body.width > controls_w + 8 {
        let switch_label = if tree_mode {
            " ⇄ grid "
        } else {
            " ⇄ tree "
        };
        let switch_rect = Rect::new(body.right() - controls_w, body.y, 8, 1);
        f.buffer_mut().set_stringn(
            switch_rect.x,
            body.y,
            switch_label,
            8,
            Style::new().fg(CHANGES_ORANGE).bg(palette.raised).bold(),
        );
        hits.changes_view_buttons.push((pane, switch_rect));
    }
    if !tree_mode && body.width > controls_w + 8 {
        let cx = body.right() - 17;
        let button = |f: &mut Frame, x: u16, label: &str, enabled: bool| {
            f.buffer_mut().set_stringn(
                x,
                body.y,
                label,
                3,
                Style::new()
                    .fg(if enabled {
                        CHANGES_ORANGE
                    } else {
                        palette.muted
                    })
                    .bg(palette.raised)
                    .bold(),
            );
            Rect::new(x, body.y, 3, 1)
        };
        f.buffer_mut().set_stringn(
            cx,
            body.y,
            "grid ",
            5,
            Style::new().fg(palette.muted).bg(bg),
        );
        let minus = button(f, cx + 5, " − ", level > 0);
        hits.changes_grid_buttons.push((pane, -1, minus));
        let dots: String = (0..4).map(|i| if i <= level { '●' } else { '○' }).collect();
        f.buffer_mut().set_stringn(
            cx + 9,
            body.y,
            &dots,
            4,
            Style::new().fg(CHANGES_ORANGE).bg(bg),
        );
        let plus = button(f, cx + 14, " + ", level < 3);
        hits.changes_grid_buttons.push((pane, 1, plus));
    }
    if body.height < 3 {
        return;
    }
    let area = Rect::new(body.x, body.y + 2, body.width, body.height - 2);

    if let Some(error) = &snapshot.error {
        let lines = vec![
            Line::styled(FILE_GLYPH, Style::new().fg(palette.muted).bold()),
            Line::raw(""),
            Line::styled("No repository to watch", Style::new().bold()),
            Line::styled(
                trunc(error, usize::from(area.width.saturating_sub(4))),
                Style::new().fg(palette.muted),
            ),
            Line::raw(""),
            Line::styled(
                "Launch gevh inside a git repository, open a session from one,",
                Style::new().fg(palette.muted),
            ),
            Line::styled(
                "or set GEVH_CHANGES_REPO to the repository path.",
                Style::new().fg(palette.muted),
            ),
        ];
        f.render_widget(
            Paragraph::new(lines)
                .alignment(ratatui::layout::Alignment::Center)
                .style(Style::new().bg(bg)),
            area,
        );
        return;
    }
    if snapshot.files.is_empty() {
        let mid = Rect::new(
            area.x,
            area.y + area.height / 3,
            area.width,
            3.min(area.height),
        );
        centered(
            f,
            Rect::new(mid.x, mid.y, mid.width, 1),
            Line::styled(FILE_GLYPH, Style::new().fg(palette.muted).bold()),
            Style::new().bg(bg),
        );
        if mid.height > 2 {
            centered(
                f,
                Rect::new(mid.x, mid.y + 2, mid.width, 1),
                Line::styled(
                    if snapshot.root.as_os_str().is_empty() {
                        "Watching for changes…"
                    } else {
                        "Working tree clean"
                    },
                    Style::new().fg(palette.muted),
                ),
                Style::new().bg(bg),
            );
        }
        return;
    }

    if tree_mode {
        draw_changes_tree(f, app, pane, area, bg, hits);
        return;
    }

    // Tile grid: big orange glyph, file name underneath; the grid level
    // (header +/−) steps tile size and how much info each tile shows.
    let (want_w, want_h) = [(14u16, 4u16), (20, 6), (28, 8), (38, 10)][usize::from(level)];
    let tile_w = want_w.min(area.width).max(10.min(area.width));
    let tile_h = want_h.min(area.height);
    let cols = usize::from(((area.width + 1) / (tile_w + 1)).max(1));
    let rows_visible = usize::from(((area.height + 1) / (tile_h + 1)).max(1));
    app.changes.cols = cols;
    let selected = app.selected_changes_index().unwrap_or(0);
    let selected_row = selected / cols;
    if selected_row < app.changes.scroll_rows {
        app.changes.scroll_rows = selected_row;
    } else if selected_row >= app.changes.scroll_rows + rows_visible {
        app.changes.scroll_rows = selected_row + 1 - rows_visible;
    }
    let total_rows = snapshot.files.len().div_ceil(cols);
    app.changes.scroll_rows = app
        .changes
        .scroll_rows
        .min(total_rows.saturating_sub(rows_visible));
    let first_row = app.changes.scroll_rows;
    let selected_path = app.changes.selected.clone();

    for (index, file) in snapshot.files.iter().enumerate() {
        let row = index / cols;
        if row < first_row || row >= first_row + rows_visible {
            continue;
        }
        let col = (index % cols) as u16;
        let tile = Rect::new(
            area.x + col * (tile_w + 1),
            area.y + (row - first_row) as u16 * (tile_h + 1),
            tile_w,
            tile_h,
        );
        if tile.right() > area.right() || tile.bottom() > area.bottom() {
            continue;
        }
        let is_selected = selected_path.as_deref() == Some(file.path.as_str());
        let pop_age = app.changes.popped.get(&file.path).map(|at| at.elapsed());
        let tile_bg = match pop_age {
            Some(age) if age < std::time::Duration::from_millis(300) => Color::Rgb(84, 48, 14),
            Some(_) => Color::Rgb(58, 38, 18),
            None if is_selected => palette.raised,
            None => palette.surface,
        };
        let border = if is_selected || pop_age.is_some() {
            CHANGES_ORANGE
        } else {
            palette.raised
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(border))
            .style(Style::new().bg(tile_bg));
        let inner = block.inner(tile);
        f.render_widget(block, tile);
        hits.changes_tiles.push((pane, index, tile));
        if inner.is_empty() {
            continue;
        }
        let glyph_color = if file.is_new() {
            CHANGES_GREEN
        } else {
            CHANGES_ORANGE
        };
        let name_style = if is_selected {
            Style::new().fg(Color::White).bold()
        } else {
            Style::new().fg(Color::Rgb(220, 223, 228))
        };
        let muted = Style::new().fg(palette.muted);
        let mut status_spans = vec![Span::styled(file.status_label().to_owned(), muted)];
        if file.binary {
            status_spans.push(Span::styled("  binary", muted));
        } else if let (Some(added), Some(deleted)) = (file.additions, file.deletions) {
            status_spans.push(Span::styled(
                format!("  +{added}"),
                Style::new().fg(Color::Rgb(126, 211, 141)),
            ));
            status_spans.push(Span::styled(
                format!(" −{deleted}"),
                Style::new().fg(Color::Rgb(248, 130, 130)),
            ));
        }
        let meta = match (file.size_bytes, file.modified) {
            (Some(size), Some(modified)) => {
                format!("{}  ·  {}", fmt_size(size), fmt_ago(modified))
            }
            _ => "—".to_owned(),
        };
        let detail = match &file.old_path {
            Some(old) => format!("from {old}"),
            None if file.untracked() => "not tracked by git yet".to_owned(),
            None => format!(
                "staged: {}  ·  unstaged: {}",
                code_word(file.index),
                code_word(file.worktree)
            ),
        };
        // Info shown grows with the grid level.
        let lines: Vec<Line> = match level {
            0 => vec![
                Line::styled(FILE_GLYPH, Style::new().fg(glyph_color).bold()),
                Line::styled(
                    trunc(file.file_name(), usize::from(inner.width)),
                    name_style,
                ),
            ],
            1 => vec![
                Line::styled(FILE_GLYPH, Style::new().fg(glyph_color).bold()),
                Line::styled(
                    trunc(file.file_name(), usize::from(inner.width)),
                    name_style,
                ),
                Line::styled(trunc(file.dir(), usize::from(inner.width)), muted),
                Line::from(status_spans),
            ],
            2 => vec![
                Line::styled(FILE_GLYPH, Style::new().fg(glyph_color).bold()),
                Line::styled(
                    trunc(file.file_name(), usize::from(inner.width)),
                    name_style,
                ),
                Line::styled(trunc(file.dir(), usize::from(inner.width)), muted),
                Line::from(status_spans),
                Line::raw(""),
                Line::styled(trunc(&meta, usize::from(inner.width)), muted),
            ],
            _ => vec![
                Line::styled(FILE_GLYPH, Style::new().fg(glyph_color).bold()),
                Line::raw(""),
                Line::styled(
                    trunc(file.file_name(), usize::from(inner.width)),
                    name_style,
                ),
                Line::styled(trunc(&file.path, usize::from(inner.width)), muted),
                Line::from(status_spans),
                Line::raw(""),
                Line::styled(trunc(&meta, usize::from(inner.width)), muted),
                Line::styled(trunc(&detail, usize::from(inner.width)), muted),
            ],
        };
        for (offset, line) in lines.into_iter().enumerate() {
            if offset >= usize::from(inner.height) {
                break;
            }
            centered(
                f,
                Rect::new(inner.x, inner.y + offset as u16, inner.width, 1),
                line,
                Style::new().bg(tile_bg),
            );
        }
    }

    let footer_y = body.bottom() - 1;
    if snapshot.truncated > 0 || total_rows > rows_visible {
        let footer = if snapshot.truncated > 0 {
            format!("…and {} more modified files", snapshot.truncated)
        } else {
            format!(
                "rows {}–{} of {total_rows}  ·  arrows select, Space open, click diff",
                first_row + 1,
                (first_row + rows_visible).min(total_rows)
            )
        };
        f.buffer_mut().set_stringn(
            body.x + 1,
            footer_y,
            trunc(&footer, usize::from(body.width.saturating_sub(2))),
            usize::from(body.width.saturating_sub(2)),
            Style::new().fg(palette.muted).bg(bg),
        );
    }
}

/// The dsa `-c` style tree: root/, ├──/╰── branches, dirs first,
/// single-child chains flattened, files packed in columns with line
/// counts. Only extensions present among modified files are in the tree;
/// new files are green, modified orange (as in the grid), both with
/// +/− counts; same-extension neighbours
/// gray.
fn draw_changes_tree(
    f: &mut Frame,
    app: &mut App,
    pane: crate::bsp::PaneId,
    area: Rect,
    bg: Color,
    hits: &mut HitRects,
) {
    use crate::changes::{TreeFile, TreeNode};
    let palette = app.theme.palette();
    let green = CHANGES_GREEN;
    let red = Color::Rgb(248, 130, 130);
    let count_gray = Color::Rgb(110, 116, 130);
    let guide = Style::new().fg(palette.muted).bg(bg);
    let selected_path = app.changes.selected.clone();

    // One display line: spans plus clickable entries on it
    // (x offset, width, snapshot index if modified, repo-relative path).
    type TreeLine = (Vec<Span<'static>>, Vec<(u16, u16, Option<usize>, String)>);
    type EntryFn<'a> = &'a dyn Fn(&TreeFile, &str) -> (Vec<Span<'static>>, u16);
    let mut lines: Vec<TreeLine> = Vec::new();

    let entry = |file: &TreeFile, display: &str| -> (Vec<Span<'static>>, u16) {
        let is_selected = selected_path.as_deref() == Some(file.path.as_str());
        let pop = app
            .changes
            .popped
            .get(&file.path)
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(900));
        let entry_bg = if pop {
            Color::Rgb(58, 38, 18)
        } else if is_selected {
            palette.raised
        } else {
            bg
        };
        let mut spans = Vec::new();
        match file.modified {
            Some(index) => {
                let name_color = if app
                    .changes
                    .snapshot
                    .files
                    .get(index)
                    .is_some_and(|file| file.is_new())
                {
                    green
                } else {
                    CHANGES_ORANGE
                };
                spans.push(Span::styled(
                    display.to_owned(),
                    Style::new().fg(name_color).bg(entry_bg).bold(),
                ));
                if let Some(changed) = app.changes.snapshot.files.get(index) {
                    if changed.binary {
                        spans.push(Span::styled(
                            " binary",
                            Style::new().fg(count_gray).bg(entry_bg),
                        ));
                    } else if let (Some(added), Some(deleted)) =
                        (changed.additions, changed.deletions)
                    {
                        spans.push(Span::styled(
                            format!(" +{added}"),
                            Style::new().fg(green).bg(entry_bg),
                        ));
                        spans.push(Span::styled(
                            format!(" −{deleted}"),
                            Style::new().fg(red).bg(entry_bg),
                        ));
                    }
                }
            }
            None => spans.push(Span::styled(
                display.to_owned(),
                Style::new().fg(palette.muted).bg(entry_bg),
            )),
        }
        if let Some(count) = file.lines {
            spans.push(Span::styled(
                format!(" {count}L"),
                Style::new().fg(count_gray).bg(entry_bg),
            ));
        }
        let width = spans.iter().map(|span| span.content.width() as u16).sum();
        (spans, width)
    };

    fn flatten(node: &TreeNode) -> (String, &TreeNode) {
        let mut name = node.name.clone();
        let mut end = node;
        while end.files.is_empty() && end.dirs.len() == 1 {
            end = &end.dirs[0];
            name = format!("{name}/{}", end.name);
        }
        (name, end)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect(
        node: &TreeNode,
        prefix: &str,
        avail: u16,
        entry: EntryFn,
        guide: Style,
        dir_style: Style,
        lines: &mut Vec<TreeLine>,
    ) {
        // Children: flattened dirs first, then this node's files as one
        // column-packed group. A flattened dir holding a single file
        // renders as that file, dsa style (`src/app.rs`).
        enum Child<'a> {
            Dir(String, &'a TreeNode),
            Files(Vec<(String, &'a TreeFile)>),
        }
        let mut children: Vec<Child> = Vec::new();
        let mut loose: Vec<(String, &TreeFile)> = Vec::new();
        for dir in &node.dirs {
            let (name, end) = flatten(dir);
            if end.dirs.is_empty() && end.files.len() == 1 {
                let file = &end.files[0];
                let display = format!(
                    "{name}/{}",
                    file.path.rsplit('/').next().unwrap_or(&file.path)
                );
                loose.push((display, file));
            } else {
                children.push(Child::Dir(name, end));
            }
        }
        loose.extend(
            node.files
                .iter()
                .map(|file| {
                    (
                        file.path
                            .rsplit('/')
                            .next()
                            .unwrap_or(&file.path)
                            .to_owned(),
                        file,
                    )
                })
                .collect::<Vec<_>>(),
        );
        if !loose.is_empty() {
            children.push(Child::Files(loose));
        }
        let last = children.len().saturating_sub(1);
        for (index, child) in children.into_iter().enumerate() {
            let branch = if index == last {
                "╰── "
            } else {
                "├── "
            };
            let cont = if index == last { "    " } else { "│   " };
            match child {
                Child::Dir(name, end) => {
                    lines.push((
                        vec![
                            Span::styled(format!("{prefix}{branch}"), guide),
                            Span::styled(format!("{name}/"), dir_style),
                        ],
                        Vec::new(),
                    ));
                    collect(
                        end,
                        &format!("{prefix}{cont}"),
                        avail,
                        entry,
                        guide,
                        dir_style,
                        lines,
                    );
                }
                Child::Files(files) => {
                    let entries: Vec<(Vec<Span<'static>>, u16, Option<usize>, String)> = files
                        .iter()
                        .map(|(display, file)| {
                            let (spans, width) = entry(file, display);
                            (spans, width, file.modified, file.path.clone())
                        })
                        .collect();
                    let cell_w = entries
                        .iter()
                        .map(|(_, width, _, _)| *width)
                        .max()
                        .unwrap_or(0)
                        + 2;
                    let room = avail
                        .saturating_sub((prefix.width() + 4) as u16)
                        .max(cell_w);
                    let cols = usize::from((room / cell_w).max(1));
                    let rows = entries.len().div_ceil(cols);
                    for row in 0..rows {
                        let head = if row == 0 {
                            format!("{prefix}{branch}")
                        } else {
                            format!("{prefix}{cont}")
                        };
                        let mut spans = vec![Span::styled(head.clone(), guide)];
                        let mut clicks = Vec::new();
                        let mut x = head.width() as u16;
                        for col in 0..cols {
                            let at = col * rows + row;
                            if at >= entries.len() {
                                break;
                            }
                            let (entry_spans, width, modified, path) = &entries[at];
                            clicks.push((x, *width, *modified, path.clone()));
                            spans.extend(entry_spans.iter().cloned());
                            let pad = cell_w.saturating_sub(*width);
                            if col + 1 < cols && at + rows < entries.len() {
                                spans.push(Span::raw(" ".repeat(usize::from(pad))));
                            }
                            x += cell_w;
                        }
                        lines.push((spans, clicks));
                    }
                }
            }
        }
    }

    let root_name = app
        .changes
        .snapshot
        .root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    lines.push((
        vec![Span::styled(
            format!("{root_name}/"),
            Style::new().fg(CHANGES_ORANGE).bg(bg).bold(),
        )],
        Vec::new(),
    ));
    let dir_style = Style::new().fg(Color::Rgb(220, 223, 228)).bg(bg).bold();
    // Clone the tree so the entry closure can borrow the app.
    let tree = app.changes.tree.clone();
    collect(&tree, "", area.width, &entry, guide, dir_style, &mut lines);

    let footer = {
        let exts: Vec<String> = app
            .changes
            .tree_extensions
            .iter()
            .map(|ext| {
                if ext.is_empty() {
                    "(no ext)".to_owned()
                } else {
                    format!(".{ext}")
                }
            })
            .collect();
        format!(
            "tree · showing {} · {} of {} files · g grid",
            exts.join(" "),
            app.changes.tree_shown,
            app.changes.tree_total
        )
    };
    let view_h = usize::from(area.height.saturating_sub(1)).max(1);
    // Keep the selected modified file in view.
    if let Some(selected) = &selected_path {
        if let Some(at) = lines.iter().position(|(_, clicks)| {
            clicks.iter().any(|(_, _, index, _)| {
                index.is_some_and(|index| {
                    app.changes
                        .snapshot
                        .files
                        .get(index)
                        .is_some_and(|file| &file.path == selected)
                })
            })
        }) {
            if at < app.changes.tree_scroll {
                app.changes.tree_scroll = at;
            } else if at >= app.changes.tree_scroll + view_h {
                app.changes.tree_scroll = at + 1 - view_h;
            }
        }
    }
    app.changes.tree_scroll = app
        .changes
        .tree_scroll
        .min(lines.len().saturating_sub(view_h));
    let scroll = app.changes.tree_scroll;
    for (offset, (spans, clicks)) in lines.iter().skip(scroll).take(view_h).enumerate() {
        let y = area.y + offset as u16;
        let mut x = area.x;
        for span in spans {
            let width = span.content.width() as u16;
            if x >= area.right() {
                break;
            }
            let room = usize::from(area.right() - x);
            f.buffer_mut()
                .set_stringn(x, y, &span.content, room, span.style);
            x += width;
        }
        for (click_x, click_w, index, path) in clicks {
            let rect = Rect::new(area.x + click_x, y, *click_w, 1);
            match index {
                Some(index) => hits.changes_tiles.push((pane, *index, rect)),
                None => hits.changes_tree_files.push((pane, path.clone(), rect)),
            }
        }
    }
    f.buffer_mut().set_stringn(
        area.x + 1,
        area.bottom() - 1,
        trunc(&footer, usize::from(area.width.saturating_sub(2))),
        usize::from(area.width.saturating_sub(2)),
        Style::new().fg(palette.muted).bg(bg),
    );
}

/// Muted syntax palette, chosen to sit on the red/green row tints
/// without fighting the diff signal; emphasis still overrides it.
fn token_style(token: crate::highlight::Token, base: Style) -> Style {
    use crate::highlight::Token;
    match token {
        Token::Keyword => base.fg(Color::Rgb(147, 165, 235)),
        Token::String => base.fg(Color::Rgb(196, 205, 140)),
        Token::Comment => base.fg(Color::Rgb(130, 138, 150)).italic(),
        Token::Number => base.fg(Color::Rgb(232, 176, 120)),
        Token::Type => base.fg(Color::Rgb(196, 170, 230)),
        Token::Function => base.fg(Color::Rgb(150, 205, 220)),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_diff_side(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    width: u16,
    no: Option<usize>,
    sign: char,
    text: &str,
    emph: Option<(usize, usize)>,
    hl: &[crate::highlight::HlSpan],
    style: Style,
    emph_style: Style,
    h_scroll: usize,
) {
    if width == 0 {
        return;
    }
    buf.set_style(Rect::new(x, y, width, 1), style);
    let gutter = match no {
        Some(no) => format!("{no:>4} {sign} "),
        None => "       ".to_owned(),
    };
    let gutter_w = (gutter.width() as u16).min(width);
    buf.set_stringn(x, y, &gutter, usize::from(gutter_w), style.dim());
    let text_x = x + gutter_w;
    let text_w = width.saturating_sub(gutter_w);
    if text_w == 0 {
        return;
    }
    // Per-char styles: base, syntax color over it, intra-line emphasis
    // over everything. Then draw run-length segments after h_scroll.
    let chars: Vec<char> = text.chars().collect();
    let mut styles = vec![style; chars.len()];
    for &(start, end, token) in hl {
        for slot in styles.iter_mut().take(end.min(chars.len())).skip(start) {
            *slot = token_style(token, style);
        }
    }
    if let Some((start, end)) = emph {
        for slot in styles.iter_mut().take(end.min(chars.len())).skip(start) {
            *slot = emph_style;
        }
    }
    let mut cursor = text_x;
    let mut at = h_scroll;
    while at < chars.len() && cursor < text_x + text_w {
        let run_style = styles[at];
        let mut end = at + 1;
        while end < chars.len() && styles[end] == run_style {
            end += 1;
        }
        let segment: String = chars[at..end].iter().collect();
        let room = usize::from(text_x + text_w - cursor);
        let (next, _) = buf.set_stringn(cursor, y, &segment, room, run_style);
        cursor = next;
        at = end;
    }
}

fn draw_diff_popup(f: &mut Frame, app: &mut App, hits: &mut HitRects) {
    use crate::changes::RowKind;
    let palette = app.theme.palette();
    let area = f.area();
    let width = (area.width * 92 / 100).max(40.min(area.width));
    let height = (area.height * 88 / 100).max(10.min(area.height));
    let popup = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    hits.diff_popup = Some(popup);
    let Some(popup_state) = &app.changes.diff else {
        return;
    };
    let title = format!(
        " {FILE_GLYPH} {} — {} ",
        trunc(
            &popup_state.path,
            usize::from(width.saturating_sub(24)).max(8)
        ),
        popup_state.status
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(CHANGES_ORANGE))
        .style(Style::new().bg(palette.background))
        .title(title)
        .title_bottom(
            Line::from(" Esc close · j/k scroll · h/l pan · v view · e edit · wheel ")
                .right_aligned(),
        );
    let inner = block.inner(popup);
    f.render_widget(Clear, popup);
    f.render_widget(block, popup);
    if inner.height < 2 || inner.width < 8 {
        return;
    }
    let rows = &popup_state.doc.rows;
    let added = rows
        .iter()
        .filter(|row| matches!(row.kind, RowKind::Added | RowKind::Changed))
        .count();
    let removed = rows
        .iter()
        .filter(|row| matches!(row.kind, RowKind::Removed | RowKind::Changed))
        .count();
    let header = format!(
        " {}  ·  HEAD → working tree  ·  +{added} −{removed}",
        app.changes.snapshot.root.display()
    );
    // Header buttons at the right end: [✎ edit] [side-by-side] [single]
    let single = app.changes.diff_single;
    let buttons_w = 33u16;
    let header_w = inner.width.saturating_sub(buttons_w + 1);
    f.buffer_mut().set_stringn(
        inner.x,
        inner.y,
        trunc(&header, usize::from(header_w)),
        usize::from(header_w),
        Style::new().fg(palette.muted).bg(palette.background),
    );
    if inner.width > buttons_w + 16 {
        let bx = inner.right() - buttons_w;
        let edit_rect = Rect::new(bx, inner.y, 8, 1);
        f.buffer_mut().set_stringn(
            edit_rect.x,
            edit_rect.y,
            " ✎ edit ",
            8,
            Style::new().fg(palette.link).bg(palette.raised).bold(),
        );
        hits.diff_edit_button = Some(edit_rect);
        for (offset, label, is_single) in [(9u16, " side-by-side ", false), (24, " single ", true)]
        {
            let active = single == is_single;
            let rect = Rect::new(bx + offset, inner.y, label.len() as u16, 1);
            f.buffer_mut().set_stringn(
                rect.x,
                rect.y,
                label,
                label.len(),
                if active {
                    Style::new()
                        .fg(Color::Rgb(20, 16, 8))
                        .bg(CHANGES_ORANGE)
                        .bold()
                } else {
                    Style::new().fg(palette.muted).bg(palette.raised)
                },
            );
            hits.diff_view_buttons.push((is_single, rect));
        }
    }
    let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);

    let message = if popup_state.doc.binary {
        Some("Binary file — no text diff")
    } else if popup_state.doc.too_large {
        Some("File too large for the prototype diff (1 MiB cap)")
    } else if rows.is_empty() {
        Some("No differences against HEAD")
    } else {
        None
    };
    if let Some(message) = message {
        centered(
            f,
            Rect::new(body.x, body.y + body.height / 3, body.width, 1),
            Line::styled(message, Style::new().fg(palette.muted)),
            Style::new().bg(palette.background),
        );
        return;
    }

    let side_by_side = !app.changes.diff_single && body.width >= 64;
    // Display lines: (row index, which side) — unified mode splits a changed
    // row into its old and new halves.
    #[derive(Clone, Copy, PartialEq)]
    enum Side {
        Both,
        Old,
        New,
    }
    let mut display: Vec<(usize, Side)> = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if side_by_side || row.kind != RowKind::Changed {
            display.push((index, Side::Both));
        } else {
            display.push((index, Side::Old));
            display.push((index, Side::New));
        }
    }
    let view_h = usize::from(body.height);
    let max_scroll = display.len().saturating_sub(view_h);
    if let Some(state) = &mut app.changes.diff {
        state.scroll = state.scroll.min(max_scroll);
        state.h_scroll = state.h_scroll.min(400);
    }
    let (scroll, h_scroll) = app
        .changes
        .diff
        .as_ref()
        .map_or((0, 0), |state| (state.scroll, state.h_scroll));
    let doc = &app.changes.diff.as_ref().unwrap().doc;
    let rows = &doc.rows;
    fn hl_of(
        spans: &[Vec<crate::highlight::HlSpan>],
        no: Option<usize>,
    ) -> &[crate::highlight::HlSpan] {
        no.and_then(|no| spans.get(no - 1))
            .map_or(&[], |line| &line[..])
    }

    let show_bar = display.len() > view_h && body.width > 2;
    let content_w = if show_bar { body.width - 1 } else { body.width };
    let removed_bg = Color::Rgb(58, 26, 30);
    let added_bg = Color::Rgb(22, 46, 30);
    let empty_bg = Color::Rgb(28, 28, 34);
    let ink = Color::Rgb(224, 229, 242);

    for (offset, &(index, side)) in display.iter().skip(scroll).take(view_h).enumerate() {
        let y = body.y + offset as u16;
        let row = &rows[index];
        match row.kind {
            RowKind::Hunk => {
                let style = Style::new().fg(palette.link).bg(palette.raised);
                f.buffer_mut()
                    .set_style(Rect::new(body.x, y, content_w, 1), style);
                f.buffer_mut().set_stringn(
                    body.x + 1,
                    y,
                    trunc(&row.old, usize::from(content_w.saturating_sub(2))),
                    usize::from(content_w.saturating_sub(2)),
                    style,
                );
            }
            RowKind::Separator => {
                centered(
                    f,
                    Rect::new(body.x, y, content_w, 1),
                    Line::styled(row.old.clone(), Style::new().fg(palette.muted)),
                    Style::new().bg(palette.background),
                );
            }
            _ => {
                let old_style = match row.kind {
                    RowKind::Context => Style::new().fg(palette.muted).bg(palette.background),
                    RowKind::Added => Style::new().fg(palette.muted).bg(empty_bg),
                    _ => Style::new().fg(ink).bg(removed_bg),
                };
                let new_style = match row.kind {
                    RowKind::Context => Style::new().fg(palette.muted).bg(palette.background),
                    RowKind::Removed => Style::new().fg(palette.muted).bg(empty_bg),
                    _ => Style::new().fg(ink).bg(added_bg),
                };
                let old_emph = Style::new()
                    .fg(Color::White)
                    .bg(Color::Rgb(122, 40, 48))
                    .bold();
                let new_emph = Style::new()
                    .fg(Color::White)
                    .bg(Color::Rgb(34, 92, 52))
                    .bold();
                let old_sign = if row.kind == RowKind::Context {
                    ' '
                } else {
                    '−'
                };
                let new_sign = if row.kind == RowKind::Context {
                    ' '
                } else {
                    '+'
                };
                if side_by_side {
                    let left_w = (content_w - 1) / 2;
                    let right_x = body.x + left_w + 1;
                    let right_w = content_w - left_w - 1;
                    draw_diff_side(
                        f.buffer_mut(),
                        body.x,
                        y,
                        left_w,
                        row.old_no,
                        old_sign,
                        &row.old,
                        row.old_emph,
                        hl_of(&doc.old_hl, row.old_no),
                        old_style,
                        old_emph,
                        h_scroll,
                    );
                    f.buffer_mut().set_stringn(
                        body.x + left_w,
                        y,
                        "│",
                        1,
                        Style::new().fg(palette.raised).bg(palette.background),
                    );
                    draw_diff_side(
                        f.buffer_mut(),
                        right_x,
                        y,
                        right_w,
                        row.new_no,
                        new_sign,
                        &row.new,
                        row.new_emph,
                        hl_of(&doc.new_hl, row.new_no),
                        new_style,
                        new_emph,
                        h_scroll,
                    );
                } else if side == Side::Old || row.kind == RowKind::Removed {
                    draw_diff_side(
                        f.buffer_mut(),
                        body.x,
                        y,
                        content_w,
                        row.old_no,
                        old_sign,
                        &row.old,
                        row.old_emph,
                        hl_of(&doc.old_hl, row.old_no),
                        old_style,
                        old_emph,
                        h_scroll,
                    );
                } else {
                    draw_diff_side(
                        f.buffer_mut(),
                        body.x,
                        y,
                        content_w,
                        row.new_no,
                        new_sign,
                        &row.new,
                        row.new_emph,
                        hl_of(&doc.new_hl, row.new_no),
                        new_style,
                        new_emph,
                        h_scroll,
                    );
                }
            }
        }
    }
    if show_bar {
        let track = Rect::new(body.right() - 1, body.y, 1, body.height);
        let thumb_h = ((view_h * usize::from(body.height)) / display.len()).max(1) as u16;
        let travel = body.height.saturating_sub(thumb_h);
        let thumb_y = body.y
            + (travel as usize * scroll)
                .checked_div(max_scroll)
                .unwrap_or(0) as u16;
        for y in track.y..track.bottom() {
            let in_thumb = y >= thumb_y && y < thumb_y + thumb_h;
            f.buffer_mut().set_stringn(
                track.x,
                y,
                if in_thumb { "█" } else { "│" },
                1,
                Style::new()
                    .fg(if in_thumb {
                        CHANGES_ORANGE
                    } else {
                        palette.raised
                    })
                    .bg(palette.background),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn duration_preferences() {
        use crate::appearance::{ColorProfile, HEAT, UNTIMED};
        use std::time::Duration;
        let mut app = App::new();
        app.restore_appearance("theme=Ocean");
        assert_eq!(app.session_colors.profile, ColorProfile::Rounds);
        for invalid in [
            "[]",
            "[1,2,3,4,5]",
            "[1,2,3,4,5,6,7]",
            "[0,2,3,4,5,6]",
            "[-1,2,3,4,5,6]",
            "[1,2,3,4,4,6]",
            "[1,2,3,4,6,5]",
            "[1,2,3,4,5,x]",
        ] {
            app.restore_appearance(&format!("duration_thresholds_ms={invalid}"));
            assert_eq!(
                app.session_colors.thresholds.0,
                [500, 2000, 5000, 10000, 15000, 30000]
            );
        }
        app.restore_appearance("duration_thresholds_ms = [1,2,3,4,5,6]");
        app.settings_open = true;
        app.settings_page = SettingsPage::Session;
        let key = crossterm::event::KeyEvent::new(KeyCode::Char('8'), KeyModifiers::NONE);
        app.handle_key(key, 5);
        let mut reopened = App::new();
        reopened.restore_appearance(&app.appearance_preferences());
        app.handle_key(key, 5);
        assert_eq!(app.session_colors.profile, ColorProfile::Rounds);
        assert_eq!(reopened.session_colors.profile, ColorProfile::Duration);
        for bounds in [
            &reopened.session_colors.thresholds,
            &crate::appearance::Thresholds::default(),
        ] {
            assert_eq!(bounds.color(None), UNTIMED);
            assert_eq!(bounds.color(Some(Duration::ZERO)), HEAT[0]);
            for (i, ms) in bounds.0.into_iter().enumerate() {
                let edge = Duration::from_millis(ms);
                assert_eq!(bounds.color(Some(edge)), HEAT[i]);
                assert_eq!(
                    bounds.color(Some(edge + Duration::from_nanos(1))),
                    HEAT[i + 1]
                );
            }
        }
        assert_eq!(reopened.session_colors.thresholds.0, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn duration_selection_and_context() {
        use crate::appearance::ColorProfile;
        let mut app = App::from_session(
            crate::session::import(
                "gev",
                std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
            )
            .unwrap(),
        );
        let mut term = Terminal::new(TestBackend::new(90, 20)).unwrap();
        app.session_colors.profile = ColorProfile::Duration;
        for _ in 0..4 {
            app.theme = app.theme.next();
            for size in Size::ALL {
                app.view_mut().size = size;
                app.view_mut().sel = None;
                term.draw(|f| draw(f, &mut app)).unwrap();
                let plain = term.backend().buffer().clone();
                for index in [0, 1] {
                    app.view_mut().sel = Some(index);
                    term.draw(|f| draw(f, &mut app)).unwrap();
                    let r = app.hits.blocks[index].1;
                    let pos = (r.x + (r.width - 1) / 2, r.y + (r.height - 1) / 2);
                    let cell = &term.backend().buffer()[pos];
                    assert_eq!(cell.symbol(), plain[pos].symbol());
                    let palette = app.theme.palette();
                    assert_eq!(cell.bg, palette.duration_selection());
                    assert_eq!(cell.fg, palette.background);
                    assert_ne!(cell.bg, plain[pos].bg);
                    if index == 0 {
                        assert_eq!(plain[pos].fg, crate::appearance::HEAT[0]);
                        assert_eq!(
                            term.backend().buffer()[(r.x, r.y)].bg,
                            if r.x == pos.0 {
                                cell.bg
                            } else {
                                plain[(r.x, r.y)].bg
                            }
                        );
                    }
                    assert!(!cell.modifier.contains(Modifier::UNDERLINED));
                    assert_eq!(cell.underline_color, Color::Reset);
                    assert_ne!(cell.fg, cell.bg);
                }
            }
        }
        app.toggle_wall();
        term.draw(|f| draw(f, &mut app)).unwrap();
        let context = term.backend().buffer().clone();
        app.session_colors.profile = ColorProfile::Rounds;
        term.draw(|f| draw(f, &mut app)).unwrap();
        assert_eq!(term.backend().buffer(), &context);
    }

    #[test]
    fn duration_selected_dot_keeps_independent_detail_color_and_outcome() {
        let mut reader = crate::session::Ingestor::new(
            "codex",
            std::path::Path::new("tests/fixtures/codex.jsonl"),
        )
        .unwrap();
        for outcome in ["failed", "cancelled"] {
            let row = serde_json::json!({"type":"token_usage_record","payload":{"response_id":outcome,"outcome":outcome,"duration_ms":42,"usage":{}}});
            reader.push(format!("{row}\n").as_bytes());
        }
        let mut app = App::from_session(reader.finish());
        app.restore_appearance("color_profile=Duration");
        app.open_prompt_workspace();
        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        for size in Size::ALL {
            app.view_mut().size = size;
            for (index, micro, mark) in [(0, "⊗", "✗"), (1, "⊘", "⊘")] {
                app.view_mut().sel = Some(index);
                term.draw(|f| draw(f, &mut app)).unwrap();
                let buf = term.backend().buffer();
                let r = app.hits.blocks[index].1;
                let x = r.x + (r.width - 1) / 2;
                assert_eq!(
                    buf[(x, r.y)].symbol(),
                    if size == Size::Micro { micro } else { "●" }
                );
                if size != Size::Micro {
                    assert_eq!(buf[(x + 1, r.y)].symbol(), mark);
                    assert_eq!(
                        buf[(x + 1, r.y)].bg,
                        app.theme.palette().duration_selection()
                    );
                }
                let other = app.hits.blocks[1 - index].1;
                assert_eq!(
                    buf[(other.x + (other.width - 1) / 2, other.y)].fg,
                    crate::appearance::HEAT[0]
                );
                assert!(buf
                    .content
                    .iter()
                    .any(|c| c.symbol() == "D" && c.fg == crate::appearance::HEAT[0]));
            }
        }
    }

    #[test]
    fn imported_interval_contrast_across_themes() {
        use crate::appearance::Theme;
        fn luminance(color: Color) -> f64 {
            let Color::Rgb(r, g, b) = color else {
                panic!("expected RGB")
            };
            let linear = |channel: u8| {
                let c = f64::from(channel) / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        for theme in [Theme::Slate, Theme::Ocean, Theme::Forest, Theme::Plum] {
            let p = theme.palette();
            assert!(
                (luminance(p.duration_selection()) + 0.05) / (luminance(p.background) + 0.05)
                    > 15.0
            );
            for group in 0..5 {
                let tones =
                    [Tone::Input, Tone::Medium, Tone::Output].map(|tone| p.interval(group, tone));
                assert!(tones.into_iter().all(is_light));
                let [dark, mid, light] = tones.map(luminance);
                assert!(dark < mid && mid < light);
                assert!((dark + 0.05) / (luminance(p.background) + 0.05) >= 4.5);
                assert!((mid + 0.05) / (luminance(p.surface) + 0.05) >= 4.5);
                assert_ne!(tones[1], p.interval(group + 1, Tone::Medium));
                assert_eq!(tones[1], p.interval(group + 5, Tone::Medium));
            }
        }
    }

    #[test]
    fn imported_intervals_include_the_dot_and_keep_open_tails() {
        use crate::session::Ingestor;
        use std::path::Path;
        let mut bytes = String::new();
        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
        let mut previous = Vec::new();
        for (line, group, glyph, tone) in [
            (
                r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":"rules"}}"#,
                0,
                "c",
                Tone::Input,
            ),
            (
                r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"start"}}"#,
                0,
                "?",
                Tone::Input,
            ),
            (
                r#"{"type":"token_usage_record","payload":{"response_id":"a","usage":{}}}"#,
                0,
                "●",
                Tone::Medium,
            ),
            (
                r#"{"type":"token_usage_record","payload":{"response_id":"b","usage":{},"outcome":"failed"}}"#,
                1,
                "●",
                Tone::Medium,
            ),
            (
                r#"{"type":"token_usage_record","payload":{"response_id":"c","usage":{},"outcome":"cancelled"}}"#,
                2,
                "●",
                Tone::Medium,
            ),
            (
                r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"next"}}"#,
                3,
                "?",
                Tone::Input,
            ),
        ] {
            bytes.push_str(line);
            bytes.push('\n');
            let mut reader =
                Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
            reader.push(bytes.as_bytes());
            app.install_snapshot(reader.finish());
            app.sync_wall();
            app.view_mut().sel = None;
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let buf = terminal.backend().buffer();
            let cells: Vec<_> = app
                .hits
                .blocks
                .iter()
                .map(|(_, r)| buf[(r.x + 1, r.y)].clone())
                .collect();
            assert_eq!(cells.len(), previous.len() + 1);
            assert!(cells.starts_with(&previous));
            let cell = cells.last().unwrap();
            assert_eq!(cell.symbol(), glyph);
            let palette = app.theme.palette();
            let color = palette.interval(group, tone);
            if glyph == "●" {
                assert_eq!((cell.fg, cell.bg), (color, palette.surface));
                let rect = app.hits.blocks.last().unwrap().1;
                assert_eq!(buf[(rect.x + 2, rect.y)].symbol(), [" ", "✗", "⊘"][group]);
            } else {
                assert_eq!(cell.bg, color);
            }
            previous = cells;
        }
        for size in Size::ALL {
            app.view_mut().size = size;
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            for (i, micro, suffix) in [(3, "⊗", "✗"), (4, "⊘", "⊘")] {
                let r = app.hits.blocks[i].1;
                let x = r.x + (r.width - 1) / 2;
                let buf = terminal.backend().buffer();
                if size == Size::Micro {
                    assert_eq!(buf[(x, r.y)].symbol(), micro);
                } else {
                    assert_eq!(buf[(x, r.y)].symbol(), "●");
                    assert_eq!(buf[(x + 1, r.y)].symbol(), suffix);
                }
            }
        }
    }

    #[test]
    fn imported_wall_colors_survive_reflow_and_scrolling() {
        let session =
            crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
                .unwrap();
        let mut app = App::from_session(session);
        app.view_mut().sel = None;
        let mut render = |width, scroll| {
            app.view_mut().scroll = scroll;
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let buf = terminal.backend().buffer();
            app.hits
                .blocks
                .iter()
                .map(|&(i, rect)| (i, buf[(rect.x + 1, rect.y)].clone()))
                .collect::<Vec<_>>()
        };
        let all = render(108, 0);
        assert_eq!(all.len(), 169);
        assert_eq!(all.iter().filter(|(_, c)| c.symbol() == "●").count(), 42);
        for top in [0, 2, 6, 10] {
            let visible = render(40, top);
            assert_eq!(visible[0].0, top * 12);
            for (i, cell) in visible {
                assert_eq!(cell, all[i].1, "activity {}", i + 1);
            }
        }
    }

    #[test]
    fn imported_dot_selection_leaves_the_slot_background_clear() {
        let session = crate::session::import(
            "gev",
            std::path::Path::new("tests/fixtures/gev/need/events.jsonl"),
        )
        .unwrap();
        let mut app = App::from_session(session);
        let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
        app.restore_appearance("selection=Green\ninput=Lavender\n");
        for size in Size::ALL {
            let glyphs = Glyphs::Emoji;
            app.view_mut().size = size;
            app.glyphs = glyphs;
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let buf = terminal.backend().buffer();
            let rect = app.hits.blocks[0].1;
            let bg = board_bg(glyphs, app.theme.palette().surface);
            for y in rect.top()..rect.bottom() {
                for x in rect.left()..rect.right() {
                    let c = &buf[(x, y)];
                    assert_eq!(c.bg, bg);
                    if (x, y) == (rect.x + (rect.width - 1) / 2, rect.y) {
                        assert_eq!(c.symbol(), "●");
                        assert_eq!(Some(c.fg), app.session_colors.selection.color());
                        assert!(c.modifier.contains(Modifier::UNDERLINED));
                    } else {
                        assert_eq!(c.symbol(), " ");
                    }
                }
            }
            let retrieval = app.hits.blocks[1].1;
            let dot = app.hits.blocks[2].1;
            assert_eq!(
                buf[(retrieval.x, retrieval.y)].bg,
                buf[(dot.x + (dot.width - 1) / 2, dot.y)].fg
            );
        }
    }

    #[test]
    fn imported_model_header_separates_response_outcome_and_coverage() {
        use serde_json::json;
        let mut reader = crate::session::Ingestor::new(
            "codex",
            std::path::Path::new("tests/fixtures/codex.jsonl"),
        )
        .unwrap();
        for row in [
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":"checking","status":"completed"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"one","usage":{"output_tokens":1}}}),
            json!({"type":"token_usage_record","payload":{"response_id":"two","usage":{}}}),
            json!({"type":"token_usage_record","payload":{"response_id":"three","usage":{},"outcome":"failed"}}),
            json!({"type":"token_usage_record","payload":{"response_id":"four","usage":{},"outcome":"completed"}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let mut app = App::from_session(reader.finish());
        app.set_kind(crate::PaneKind::Detail);
        let mut terminal = Terminal::new(TestBackend::new(84, 22)).unwrap();
        for (i, title, body) in [
            (0, "#1 Model inference  Response recorded", "Progress · #2"),
            (1, "#2 Progress  done", "checking"),
            (
                2,
                "#3 Model inference  Response recorded",
                "response items unavailable",
            ),
            (
                3,
                "#4 Model inference  failed",
                "response items unavailable",
            ),
            (4, "#5 Model inference  done", "response items unavailable"),
        ] {
            app.view_mut().sel = Some(i);
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let screen = terminal.backend().to_string();
            assert!(screen.contains(title) && screen.contains(body), "{screen}");
            assert!(!screen.contains(" read") && !screen.contains(" write"));
        }
    }

    #[test]
    fn imported_response_timing_keeps_observations_separate_from_item_bounds() {
        use crate::session::Ingestor;
        use serde_json::json;
        let mut reader =
            Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"timestamp":"2026-01-01T09:00:00.100123+08:00","type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"Question"}}),
            json!({"timestamp":"2026-01-01T01:00:01.500123Z","type":"event_msg","payload":{"type":"item_completed","started_at_ms":1767229201100_u64,"completed_at_ms":1767229201500_u64,"item":{"type":"AgentMessage","id":"answer"}}}),
            json!({"timestamp":"2026-01-01T01:00:01.525123Z","type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"message","role":"assistant","id":"answer","phase":"final_answer","content":"Ready"}}),
            json!({"timestamp":"2026-01-01T01:00:32.029123Z","type":"token_usage_record","payload":{"response_id":"r","usage":{"output_tokens":7}}}),
            json!({"timestamp":"2026-01-01T01:00:33Z","type":"token_usage_record","payload":{"response_id":"next","usage":{}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let mut app = App::from_session(reader.finish());
        for width in [84, 36] {
            let mut terminal = Terminal::new(TestBackend::new(width, 25)).unwrap();
            let mut draw = |app: &mut App, index| {
                app.view_mut().sel = Some(index);
                terminal
                    .draw(|f| {
                        draw_detail_tab(f, app, 0, f.area(), Color::Black, &mut HitRects::default())
                    })
                    .unwrap();
                let screen = terminal
                    .backend()
                    .buffer()
                    .content
                    .chunks(width as usize)
                    .map(|row| {
                        row.iter()
                            .map(|c| c.symbol())
                            .collect::<String>()
                            .trim_end()
                            .to_owned()
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                screen
                    .replace(['█', '│'], " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let model = draw(&mut app, 1);
            for token in [
                "Response · ≈31.929 s",
                "First output observed · ≈1.425 s",
                "30.504 s gap after last output",
                "01:00:00.100 – 01:00:32.029 UTC · Inferred",
            ] {
                assert!(model.contains(token), "{model}");
            }
            assert!(!model.contains("400 ms"));
            assert!(!model.contains("Duration · Unavailable") && !model.contains("accounting"));
            app.detail_view_mut(0).viewport.metadata = true;
            let meta = draw(&mut app, 1);
            assert!(meta.contains("Duration · Unavailable"));
            assert!(meta.contains("Observed · 01:00:01.525 – 01:00:32.029 UTC"));
            assert!(meta.contains("Sampled through history sequence 1"));
            assert!(meta.contains("2026-01-01T09:00:00.100123+08:00"));
            assert!(
                meta.contains("Accounting · line 4")
                    && meta.contains("First projected output · line 3")
            );
            let answer = draw(&mut app, 2);
            assert!(answer.contains("Duration · 400 ms"));
            assert!(!answer.contains("From timestamps"));
            assert!(!answer.contains("Response interval"));
            app.detail_view_mut(0).viewport.metadata = true;
            let bounds = draw(&mut app, 2);
            assert!(
                bounds.contains("Started 2026-01-01 01:00:01.100 UTC")
                    && bounds.contains("Completed 2026-01-01 01:00:01.500 UTC")
            );
            let only_usage = draw(&mut app, 3);
            assert!(only_usage.contains("Duration · Unavailable"));
            assert!(!only_usage.contains("no sampled history"));
            app.detail_view_mut(0).viewport.metadata = true;
            assert!(draw(&mut app, 3).contains("Unavailable · no sampled history"));
            assert!(!only_usage.contains('≈'));
        }
    }

    #[test]
    fn imported_exec_and_shell_keep_independent_metrics_across_resize() {
        use crate::session::Ingestor;
        use serde_json::json;
        let mut reader =
            Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let chunk = json!({"chunk_id":"x","exit_code":1,"output":"first\nsecond","original_token_count":9,"wall_time_seconds":0.042});
        for row in [
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"x","status":"completed","input":"text(await run())"}}),
            json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"x","output":[{"type":"input_text","text":"Script completed\nWall time 1.5 seconds\nOutput:\n"},{"type":"input_text","text":chunk.to_string()}]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"shell","type":"CommandExecution","command":["sh","-c","check"],"aggregated_output":"first\nsecond","exit_code":1,"duration_ms":42}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let mut app = App::from_session(reader.finish());
        for width in [84, 36] {
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            for (index, title) in [(1, "exec  Result recorded"), (2, "Shell command  failed")] {
                app.view_mut().sel = Some(index);
                terminal
                    .draw(|f| {
                        draw_detail_tab(
                            f,
                            &mut app,
                            0,
                            f.area(),
                            Color::Black,
                            &mut HitRects::default(),
                        )
                    })
                    .unwrap();
                let rows = terminal
                    .backend()
                    .buffer()
                    .content
                    .chunks(width as usize)
                    .map(|row| {
                        row.iter()
                            .map(|c| c.symbol())
                            .collect::<String>()
                            .trim_end()
                            .to_owned()
                    })
                    .collect::<Vec<_>>();
                let screen = rows.join("\n");
                assert!(rows[1].contains(title), "{screen}");
                assert!(!rows[1].contains(" ms"));
                assert!(rows[3].starts_with("Duration · "), "{screen}");
                assert!(screen.contains("first\nsecond"), "{screen}");
                assert_eq!(screen.matches("42 ms").count(), 1);
                if index == 1 {
                    assert!(
                        screen
                            .replace('\n', " ")
                            .contains("Duration · ≈1.500 s · Inferred wrapper"),
                        "{screen}"
                    );
                    assert!(screen.contains("Call item · completed"));
                    assert!(screen.contains("Script completed · 1.500 s"));
                    assert!(!screen.contains("Output:") && !screen.contains("Wall time"));
                    assert!(!rows[1].contains("exit") && !screen.contains("exit_code"));
                    assert!(screen.contains("Execution 1 · exit 1 · 42 ms"));
                    assert!(screen.replace('\n', " ").contains("9 original tokens"));
                } else {
                    assert!(screen.contains("$ check"));
                    assert!(rows[3].contains("Duration · 42 ms"));
                    assert!(screen.contains("exit 1"));
                }
            }
        }
    }

    #[test]
    fn imported_detail_links_and_evidence_follow_the_selected_activity() {
        use crate::session::Ingestor;
        use serde_json::json;
        let mut reader =
            Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"shell","type":"CommandExecution","command":["sh","-c","cat ui.rs"],"cwd":"src","parsed_cmd":[{"path":"ui.rs"}],"aggregated_output":"example output","exit_code":0,"status":"completed","duration_ms":42}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"change","type":"FileChange","changes":{"../elsewhere.rs":{"type":"update","unified_diff":"+changed"}}}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let mut app = App::from_session(reader.finish());
        let mut terminal = Terminal::new(TestBackend::new(84, 20)).unwrap();
        let mut render = |app: &mut App| {
            let mut hits = HitRects::default();
            terminal
                .draw(|f| draw_detail_tab(f, app, 0, f.area(), Color::Black, &mut hits))
                .unwrap();
            app.hits = hits;
            terminal
                .backend()
                .buffer()
                .content
                .chunks(84)
                .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let initial = render(&mut app);
        for token in [
            "Shell command",
            "exit 0",
            "42 ms",
            "$ cat ui.rs",
            "Working directory  src",
            "example output",
            "▸ Metadata",
        ] {
            assert!(initial.contains(token), "{initial}");
        }
        assert!(!initial.contains("Raw record"));
        let link = &app.hits.file_links[0];
        assert!(link.url.ends_with("/src/ui.rs"));
        assert_eq!(link.imported_pane, Some(0));
        app.detail_view_mut(0).viewport.metadata = true;
        assert!(render(&mut app).contains("Activity ID"));
        app.view_mut().sel = Some(1);
        let next = render(&mut app);
        assert!(next.contains("+changed") && !next.contains("Activity ID"));
        assert!(app.hits.file_links.is_empty());
    }

    #[test]
    fn imported_workspace_retains_controls_and_status() {
        use crossterm::event::{KeyCode, KeyEvent};
        let s = crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
        let mut app = App::from_session(s);
        app.open_prompt_workspace();
        for width in [120, 80, 60, 40, 24, 12] {
            let mut terminal = Terminal::new(TestBackend::new(width, 18)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let row: String = (0..width)
                .map(|x| terminal.backend().buffer()[(x, 17)].symbol())
                .collect();
            assert!(!row.contains("Ollama") && !row.contains("p1"));
            if width >= 40 {
                assert_eq!(app.hits.bottom_buttons.len(), 3);
                assert!(row.contains("1/169"), "{row}");
            }
            if width >= 60 {
                for name in ["Provider", "Model", "Profile"] {
                    assert!(row.contains(name), "{row}")
                }
            }
            if width == 120 {
                assert!(row.trim_end().ends_with("0 diagnostics"), "{row}");
                let screen = terminal.backend().to_string();
                for name in ["Edit", "Clean", "Restore"] {
                    assert!(screen.contains(name))
                }
                assert!(!screen.contains("Follow · Execution"));
                app.bottom_menu = Some((crate::app::BottomField::Provider, 0));
                terminal.draw(|f| draw(f, &mut app)).unwrap();
                assert!(terminal.backend().to_string().contains("Read only"));
                for code in [KeyCode::Down, KeyCode::Enter] {
                    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 8)
                }
                assert_eq!(app.bottom_values, [0; 3]);
                assert_eq!(app.view().sel, Some(0));
            }
        }
    }

    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn actions_do_not_add_a_status_row_above_bottom_controls() {
        use crossterm::event::KeyEvent;
        for width in [40, 80] {
            let mut app = App::new();
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            // A resize attempt without a split previously generated a status message.
            app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT), 8);
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let pane = app.hits.pane_rects[0].1;
            assert_eq!(pane, Rect::new(0, 1, width, 9));
            let row = |terminal: &Terminal<TestBackend>, y| -> String {
                (0..width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            };
            assert!(row(&terminal, 10).contains("Settings"));
            assert!(row(&terminal, 11).contains("Ollama"));
            assert!(!terminal.backend().to_string().contains("nothing to resize"));
            app.show_bottom_bar = false;
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            assert_eq!(app.hits.pane_rects[0].1.height, 10);
            assert!(app.hits.bottom_buttons.is_empty());
        }
    }

    #[test]
    fn bottom_bar_has_only_glyph_mode_and_three_dropdowns_at_supported_widths() {
        for width in [40, 60, 120] {
            let mut app = App::new();
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let text: String = (0..width)
                .map(|x| terminal.backend().buffer()[(x, 11)].symbol())
                .collect();
            assert!(text.starts_with(" text "));
            for value in ["Ollama", "--", "p1"] {
                assert!(text.contains(value), "{text}");
            }
            for metric in [
                "events", "fps", "frames", "draw", "CPU", "scroll", "wake", "live",
            ] {
                assert!(!text.contains(metric), "{text}");
            }
            assert_eq!(app.hits.bottom_buttons.len(), 3);
            for (_, rect) in &app.hits.bottom_buttons {
                assert!(rect.width > 0 && rect.right() <= width);
            }
            if width >= 60 {
                for label in ["Provider:", "Model:", "Profile:"] {
                    assert!(text.contains(label));
                }
            }
        }
    }

    #[test]
    fn bottom_dropdowns_select_with_mouse_and_keyboard_and_dismiss() {
        use crate::app::BottomField;
        use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        let click = |app: &mut App, x, y| {
            app.handle_mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                8,
            )
        };
        for (index, field) in [
            BottomField::Provider,
            BottomField::Model,
            BottomField::Profile,
        ]
        .into_iter()
        .enumerate()
        {
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let button = app.hits.bottom_buttons[index].1;
            click(&mut app, button.x, button.y);
            assert_eq!(app.bottom_menu, Some((field, 0)));
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let popup = app.hits.bottom_popup.unwrap();
            let last = field.options().len() - 1;
            click(&mut app, popup.x + 1, popup.y + 1 + last as u16);
            assert_eq!(app.bottom_values[index], last);
            assert!(app.bottom_menu.is_none());
            click(&mut app, button.x, button.y);
            for _ in 0..4 {
                app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), 8);
            }
            app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 8);
            app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 8);
            assert_eq!(app.bottom_values[index], 1.min(last));
            click(&mut app, button.x, button.y);
            app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 8);
            assert!(app.bottom_menu.is_none());
            click(&mut app, button.x, button.y);
            click(&mut app, 0, 1);
            assert!(app.bottom_menu.is_none());
        }
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let button = app.hits.bottom_buttons[2].1;
        click(&mut app, button.x, button.y);
        terminal.resize(Rect::new(0, 0, 40, 12)).unwrap();
        terminal.backend_mut().resize(40, 12);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let popup = app.hits.bottom_popup.unwrap();
        assert!(popup.right() <= 40 && popup.bottom() <= 11);
        click(&mut app, popup.x + 1, popup.y + 2);
        assert_eq!(app.bottom_values[2], 1);
        app.show_bottom_bar = false;
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(app.hits.bottom_buttons.is_empty());
        assert!(app.hits.bottom_popup.is_none());
    }

    #[test]
    fn display_settings_toggle_each_bar_and_reclaim_its_row() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let press = |app: &mut App, code| {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
        };

        press(&mut app, KeyCode::F(12));
        press(&mut app, KeyCode::Tab);
        assert!(app.settings_page == SettingsPage::Display);

        for key in ['1', '2', '3'] {
            press(&mut app, KeyCode::Char(key));
        }
        press(&mut app, KeyCode::Esc);
        assert!(!app.settings_open);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert_eq!(app.hits.pane_rects[0].1, Rect::new(0, 0, 80, 24));

        for (key, y, height) in [('1', 1, 23), ('2', 1, 22), ('3', 1, 21)] {
            press(&mut app, KeyCode::F(12));
            press(&mut app, KeyCode::Char(key));
            press(&mut app, KeyCode::Esc);
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            assert_eq!(app.hits.pane_rects[0].1, Rect::new(0, y, 80, height));
        }
    }

    #[test]
    fn theme_and_session_settings_update_the_rendered_wall() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        app.demo_mut().unwrap().arrived = 1; // Seed a context brick for the rendering fixture.
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let initial_background = terminal.backend().buffer()[(79, 0)].bg;
        let (_, context) = app.hits.blocks[0];
        let position = (context.x + 1, context.y);
        let initial_context = terminal.backend().buffer()[position].bg;
        assert_eq!(app.events()[0].kind, crate::data::Kind::Context);

        let press = |app: &mut App, code| {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
        };
        press(&mut app, KeyCode::F(12));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.theme.label(), "Ocean");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Esc);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_ne!(buffer[(79, 0)].bg, initial_background);
        assert_ne!(buffer[position].bg, initial_context);
        assert!(!buffer[position].modifier.contains(Modifier::BOLD));

        press(&mut app, KeyCode::F(12));
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Esc);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().buffer()[position]
            .modifier
            .contains(Modifier::BOLD));
    }

    #[test]
    fn custom_session_background_and_selection_are_visible_in_emoji_mode() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        app.demo_mut().unwrap().arrived = 1; // Seed a context brick for the rendering fixture.
        app.glyphs = Glyphs::Emoji;
        app.view_mut().sel = Some(0);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.handle_key(KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE), 24);
        // Settings pages are Shortcuts, Display, Theme, Session, Monitoring, Recording, Editor.
        for _ in 0..4 {
            app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT), 24);
        }
        for _ in 0..7 {
            app.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE), 24);
        }
        for _ in 0..5 {
            app.handle_key(KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE), 24);
        }
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 24);
        assert_eq!(app.session_colors.background.label(), "White");
        assert_eq!(app.session_colors.selection.label(), "Neon cyan");

        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let (_, brick) = app.hits.blocks[0];
        assert!(!is_light(buffer[(0, 1)].fg));
        assert_eq!(
            buffer[(brick.x, brick.y)].bg,
            app.session_colors.selection.color().unwrap()
        );
        assert_eq!(
            buffer[(app.hits.wall.x, app.hits.wall.bottom() - 1)].bg,
            app.session_colors.background().unwrap()
        );
    }

    #[test]
    fn layout_dropdown_mouse_and_keyboard_survive_resizing() {
        use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let button = app.hits.layout_button.unwrap();
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: button.x + 1,
                row: button.y,
                modifiers: KeyModifiers::NONE,
            },
            20,
        );
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let (menu, _) = app.hits.layout_menu.unwrap();
        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: menu.x + 1,
                row: menu.y + 2,
                modifiers: KeyModifiers::NONE,
            },
            20,
        );
        assert_eq!(app.win.layout.pane_count(), 2);
        assert_eq!(app.win.layout.focus(), 0);
        app.layout_menu = Some(0);
        for (width, height) in [(40, 12), (100, 30)] {
            terminal.resize(Rect::new(0, 0, width, height)).unwrap();
            terminal.backend_mut().resize(width, height);
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let (menu, _) = app.hits.layout_menu.unwrap();
            assert!(menu.right() <= width && menu.bottom() <= height);
        }
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 20);
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 20);
        assert!(app.layout_menu.is_none());
        assert_eq!(app.win.layout.pane_count(), 2);
    }

    #[test]
    fn narrow_screen_shows_metrics_above_the_wall_and_glyph_mode_below() {
        let mut app = App::new();
        app.glyphs = Glyphs::Emoji;
        app.system_metrics = crate::metrics::Metrics {
            cpu: Some(100),
            ram: Some(100),
            gpu: Some(100),
            disk: Some((8, 4)),
            network: Some((2, 1)),
        };

        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let row = |terminal: &Terminal<TestBackend>, y| {
            (0..40)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        assert_eq!(
            row(&terminal, 0).split("🗔").next().unwrap().trim(),
            "CPU100% RAM100% Disk R8W4/s Net ↓2↑1…"
        );
        assert!(row(&terminal, 11).starts_with(" emoji "));

        terminal.resize(Rect::new(0, 0, 100, 12)).unwrap();
        terminal.backend_mut().resize(100, 12);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let header: String = (0..100)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
            .collect();
        assert_eq!(
            header.split("🗔").next().unwrap().trim(),
            "CPU 100% · RAM 100% · Disk R8B/s W4B/s · GPU 100% · Net ↓2B/s ↑1B/s"
        );

        app.glyphs = Glyphs::Text;
        app.system_metrics = crate::metrics::Metrics::default();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(!row(&terminal, 0).contains("GPU"));
        assert!(row(&terminal, 11).starts_with(" text "));
    }
}
